use super::{Action, Env, PreparedRace, Status, Step, WIDTH};
use std::alloc::Layout;
use std::sync::{
    mpsc::{sync_channel, Receiver, RecvError, SyncSender, TryRecvError},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};

/// Borrowed until the next mutable operation on the batch.
pub struct Batch<'a> {
    pub observations: &'a [f32],
    pub statuses: &'a [Status],
}

pub struct VecEnv {
    workers: Vec<Worker>,
    limit: u32,
    rows: Vec<f32>,
    statuses: Vec<Status>,
    needs_rebuild: Option<String>,
}

#[derive(Clone, Copy)]
enum Command {
    Step(u32),
    Reset(u32),
    ResetDone(u32),
    ResetAt(usize, u32),
}

// A fixed chunk travels back and forth without allocating on each step.
// Only the worker owns the worlds, including during construction and drop.
struct Chunk {
    actions: Vec<Action>,
    steps: Vec<Step>,
}

struct Worker {
    start: usize,
    send: SyncSender<Option<(Command, Chunk)>>,
    receive: Receiver<Result<Chunk, String>>,
    chunk: Option<Chunk>,
    thread: Option<JoinHandle<()>>,
}

const STOPPED: &str = "training worker stopped";

// Keep a short handoff in userspace when collecting consecutive batches.
// Always park for policy inference, idle clients or oversubscribed workers.
fn receive_briefly<T>(rx: &Receiver<T>) -> Result<T, RecvError> {
    for _ in 0..128 {
        match rx.try_recv() {
            Ok(value) => return Ok(value),
            Err(TryRecvError::Disconnected) => return Err(RecvError),
            Err(TryRecvError::Empty) => std::hint::spin_loop(),
        }
    }
    rx.recv()
}

impl Worker {
    fn new(
        race: Arc<Mutex<PreparedRace>>,
        start: usize,
        len: usize,
        limit: u32,
    ) -> Result<Self, String> {
        let (send, requests) = sync_channel::<Option<(Command, Chunk)>>(1);
        let (replies, receive) = sync_channel(1);
        let thread = thread::Builder::new()
            .name(format!("kart-{start}"))
            .spawn(move || {
                let build = || -> Result<Vec<Env>, String> {
                    // The archive reader is shared only while bootstrapping.
                    let mut race = race.lock().map_err(|_| "training loader failed")?;
                    (0..len)
                        .map(|_| Env::from_session(race.rollout()?, limit))
                        .collect()
                };
                let mut envs = match build() {
                    Ok(envs) => envs,
                    Err(e) => {
                        let _ = replies.send(Err(e));
                        return;
                    }
                };
                drop(race);
                let initial = Chunk {
                    actions: vec![Action::default(); len],
                    steps: envs.iter().map(Env::last).collect(),
                };
                if replies.send(Ok(initial)).is_err() {
                    return;
                }
                while let Ok(Some((command, mut chunk))) = receive_briefly(&requests) {
                    let result = envs.iter_mut().enumerate().try_for_each(|(i, env)| {
                        let index = start + i;
                        chunk.steps[i] = match command {
                            Command::Step(n) => env.step_repeat(chunk.actions[i], n),
                            Command::ResetDone(_) if !env.last().status.done() => return Ok(()),
                            Command::ResetAt(target, _) if target != index => return Ok(()),
                            Command::Reset(ticks)
                            | Command::ResetDone(ticks)
                            | Command::ResetAt(_, ticks) => env.reset_with_preroll(ticks),
                        }
                        .map_err(|e| format!("environment {index}: {e}"))?;
                        Ok::<(), String>(())
                    });
                    if replies.send(result.map(|_| chunk)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            start,
            send,
            receive,
            chunk: None,
            thread: Some(thread),
        })
    }

    fn dispatch(&mut self, command: Command, actions: &[Action]) -> Result<(), String> {
        let stopped = || format!("environment {}: {STOPPED}", self.start);
        let mut chunk = self.chunk.take().ok_or_else(stopped)?;
        if !actions.is_empty() {
            let end = self.start + chunk.actions.len();
            chunk.actions.copy_from_slice(&actions[self.start..end]);
        }
        self.send
            .send(Some((command, chunk)))
            .map_err(|_| stopped())
    }

    fn collect(&mut self) -> Result<(), String> {
        self.chunk = Some(
            receive_briefly(&self.receive)
                .map_err(|_| format!("environment {}: {STOPPED}", self.start))??,
        );
        Ok(())
    }

    fn publish(&self, rows: &mut [f32], statuses: &mut [Status]) {
        let chunk = self.chunk.as_ref().expect("collected chunk");
        for (i, step) in chunk.steps.iter().enumerate() {
            let index = self.start + i;
            rows[index * WIDTH..(index + 1) * WIDTH].copy_from_slice(&step.observation.row());
            statuses[index] = step.status;
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.send.send(None);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl VecEnv {
    pub fn new(
        race: PreparedRace,
        count: usize,
        limit: u32,
        threads: usize,
    ) -> Result<Self, String> {
        if count == 0 || threads == 0 || limit == 0 {
            return Err("count, threads and limit must be positive".into());
        }
        let row_len = count.checked_mul(WIDTH).ok_or("batch too large")?;
        Layout::array::<f32>(row_len).map_err(|_| "batch too large")?;
        Layout::array::<Status>(count).map_err(|_| "batch too large")?;

        let mut rows = Vec::new();
        let mut statuses = Vec::new();
        rows.try_reserve_exact(row_len)
            .map_err(|_| "batch observation allocation failed")?;
        statuses
            .try_reserve_exact(count)
            .map_err(|_| "batch status allocation failed")?;
        rows.resize(row_len, 0.);
        statuses.resize(count, Status::default());

        let race = Arc::new(Mutex::new(race));
        let mut workers = Vec::new();
        let threads = threads.min(count);
        let mut start = 0;
        for i in 0..threads {
            let len = count / threads + usize::from(i < count % threads);
            let mut worker = Worker::new(race.clone(), start, len, limit)?;
            worker.collect()?;
            worker.publish(&mut rows, &mut statuses);
            workers.push(worker);
            start += len;
        }
        Ok(Self {
            workers,
            limit,
            rows,
            statuses,
            needs_rebuild: None,
        })
    }

    /// Worker failure is terminal, even for resets of unaffected rows.
    pub fn needs_rebuild(&self) -> bool {
        self.needs_rebuild.is_some()
    }

    /// The last complete publication, including after a worker failure.
    pub fn last(&self) -> Batch<'_> {
        Batch {
            observations: &self.rows,
            statuses: &self.statuses,
        }
    }

    pub fn reset_at(&mut self, index: usize) -> Result<Step, String> {
        self.reset_at_with_preroll(index, 0)
    }

    pub fn reset_at_with_preroll(&mut self, index: usize, ticks: u32) -> Result<Step, String> {
        self.ensure_ready()?;
        if index >= self.statuses.len() || ticks >= self.limit {
            return Err("invalid environment index".into());
        }
        let i = self.workers.partition_point(|w| w.start <= index) - 1;
        self.dispatch(i..i + 1, Command::ResetAt(index, ticks), &[])?;
        let worker = &self.workers[i];
        Ok(worker.chunk.as_ref().expect("collected chunk").steps[index - worker.start])
    }

    pub fn reset(&mut self) -> Result<Batch<'_>, String> {
        self.reset_with_preroll(0)
    }

    pub fn reset_with_preroll(&mut self, ticks: u32) -> Result<Batch<'_>, String> {
        self.apply(Command::Reset(ticks), &[])
    }

    /// Reset all finished rows in one dispatch. Active rows retain their last step.
    pub fn reset_done(&mut self, ticks: u32) -> Result<Batch<'_>, String> {
        self.apply(Command::ResetDone(ticks), &[])
    }

    pub fn step(&mut self, actions: &[Action]) -> Result<Batch<'_>, String> {
        self.step_repeat(actions, 1)
    }

    pub fn step_repeat(&mut self, actions: &[Action], repeat: u32) -> Result<Batch<'_>, String> {
        self.apply(Command::Step(repeat), actions)
    }

    fn ensure_ready(&self) -> Result<(), String> {
        match &self.needs_rebuild {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn apply(&mut self, command: Command, actions: &[Action]) -> Result<Batch<'_>, String> {
        self.ensure_ready()?;
        if matches!(command, Command::Step(n) if actions.len() != self.statuses.len() || n == 0) {
            return Err("provide one action per environment and positive repeat".into());
        }
        if matches!(command, Command::Reset(n) | Command::ResetDone(n) if n >= self.limit) {
            return Err("preroll must be shorter than the episode".into());
        }
        self.dispatch(0..self.workers.len(), command, actions)?;
        Ok(self.last())
    }

    fn dispatch(
        &mut self,
        range: std::ops::Range<usize>,
        command: Command,
        actions: &[Action],
    ) -> Result<(), String> {
        let workers = &mut self.workers[range];
        let mut sent = 0;
        let mut send_error = None;
        for worker in &mut *workers {
            if let Err(e) = worker.dispatch(command, actions) {
                send_error = Some(e);
                break;
            }
            sent += 1;
        }
        // Drain every accepted command. Earlier chunks take precedence over
        // a later send failure, regardless of the order workers finished in.
        let mut first_error = None;
        for worker in &mut workers[..sent] {
            if let Err(e) = worker.collect() {
                first_error.get_or_insert(e);
            }
        }
        if let Some(e) = first_error.or(send_error) {
            let message = format!("{e} (rebuild VecEnv before continuing)");
            self.needs_rebuild = Some(message.clone());
            return Err(message);
        }
        for worker in workers {
            worker.publish(&mut self.rows, &mut self.statuses);
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn fixture_batch(count: usize) -> Result<VecEnv, String> {
        let (_tmp, src) = crate::training_fixture();
        let race = PreparedRace::load_content(&src, "ring", "box", "pilot", Some(2))?;
        VecEnv::new(race, count, 10, 2)
    }

    #[test]
    fn as11_rejects_oversized_observation_layout() {
        let count = isize::MAX as usize / (WIDTH * std::mem::size_of::<f32>()) + 1;
        assert_eq!(
            fixture_batch(count).err().as_deref(),
            Some("batch too large")
        );
    }

    #[test]
    fn as11_rejects_observation_count_overflow() {
        assert_eq!(
            fixture_batch(usize::MAX).err().as_deref(),
            Some("batch too large")
        );
    }

    #[test]
    fn as11_three_rows_across_two_workers() -> Result<(), String> {
        let mut batch = fixture_batch(3)?;
        assert_eq!(batch.last().observations.len(), 3 * WIDTH);
        assert_eq!(batch.last().statuses, &[Status::default(); 3]);
        let rows = batch.step(&[Action::default(); 3])?;
        assert!(rows.statuses.iter().all(|s| s.ticks == 1));
        Ok(())
    }

    #[test]
    fn second_chunk_failure_drains_replies_and_requires_rebuild() -> Result<(), String> {
        let (_tmp, src) = crate::training_fixture();
        let load = || PreparedRace::load_content(&src, "ring", "box", "pilot", Some(2));
        let mut batch = VecEnv::new(load()?, 3, 500, 3)?;
        let drive = [Action::from_mask(1); 3];
        assert!(batch.step_repeat(&drive, 0).is_err());
        assert!(batch.reset_at(3).is_err());
        assert!(!batch.needs_rebuild());

        // Give only the middle worker a shorter episode so the same valid
        // dispatch succeeds on both sides of the failing chunk.
        let mut middle = Worker::new(Arc::new(Mutex::new(load()?)), 1, 1, 300)?;
        middle.collect()?;
        batch.workers[1] = middle;
        let before = batch.step_repeat(&drive, 250)?;
        let rows = before.observations.to_vec();
        let statuses = before.statuses.to_vec();
        let error = batch.reset_with_preroll(300).err().unwrap();
        assert!(error.contains("environment 1: preroll must be shorter than the episode"));
        assert!(error.contains("rebuild VecEnv"));
        assert!(batch.needs_rebuild());
        for i in [0, 2] {
            assert_eq!(
                batch.workers[i].chunk.as_ref().unwrap().steps[0]
                    .status
                    .ticks,
                300
            );
        }
        assert_eq!(batch.last().observations, rows);
        assert_eq!(batch.last().statuses, statuses);
        assert_eq!(batch.step(&drive).err().unwrap(), error);
        assert_eq!(batch.reset().err().unwrap(), error);
        assert_eq!(batch.reset_done(0).err().unwrap(), error);
        assert_eq!(batch.reset_at(0).unwrap_err(), error);
        Ok(())
    }

    #[test]
    fn disconnected_worker_drains_previous_sends() -> Result<(), String> {
        let (_tmp, src) = crate::training_fixture();
        let race = PreparedRace::load_content(&src, "ring", "box", "pilot", Some(2))?;
        let mut batch = VecEnv::new(race, 2, 10, 2)?;
        let stopped = &mut batch.workers[1];
        stopped.send.send(None).unwrap();
        stopped.thread.take().unwrap().join().unwrap();
        let error = batch.step(&[Action::default(); 2]).err().unwrap();
        assert!(error.contains("environment 1: training worker stopped"));
        assert!(batch.needs_rebuild());
        assert!(batch.workers[0].chunk.is_some());
        assert_eq!(batch.last().statuses[0].ticks, 0);
        Ok(())
    }
}
