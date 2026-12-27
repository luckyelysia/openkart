//! KSV recording state belongs to this App, optionally consumed by its Driver.
use crate::actor_math::{f, quat};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
use openkart_simulation::app_runtime::number_word;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

type Stamp = [f64; 9];
pub type SharedRecorder = Arc<Mutex<Recorder>>;
pub type BoundRecorder = Weak<Mutex<Recorder>>;
const LIMIT: usize = 65536;
#[derive(Clone)]
struct Metadata {
    ceiling: f64,
    started: bool,
    stopped: bool,
    finish_elapsed_ms: Option<f64>,
    base: f64,
    next: f64,
    previous_time: f64,
    previous: Option<Stamp>,
}
#[derive(Clone, Copy)]
struct Frame {
    sequence: u64,
    stamp: Stamp,
}
pub struct Recorder {
    state: Metadata,
    frames: Vec<Frame>,
    // Belongs to the recorder, never rewound by a snapshot, import or reseed.
    last_sequence: u64,
}
#[derive(Clone)]
pub struct PracticeRecording {
    owner: BoundRecorder,
    state: Metadata,
    length: usize,
    // finish_frame can replace the last sample in an otherwise append-only prefix.
    tail: Option<Frame>,
    durable: Option<Vec<Frame>>,
}
impl PracticeRecording {
    fn checked_prefix<'a>(&self, frames: &'a [Frame]) -> Result<&'a [Frame], &'static str> {
        // A surviving frame still has its original predecessors. Regrowing a
        // discarded prefix assigns a new sequence even for identical samples.
        frames
            .get(..self.length)
            .filter(|prefix| {
                prefix.last().map(|frame| frame.sequence) == self.tail.map(|frame| frame.sequence)
            })
            .ok_or("Practice recorder prefix was discarded")
    }

    fn restore_tail(&self, prefix: &mut [Frame]) {
        if let (Some(last), Some(saved)) = (prefix.last_mut(), self.tail) {
            *last = saved;
        }
    }
}
#[cfg(feature = "desktop")]
pub fn practice_metadata(snapshot: &PracticeRecording) -> serde_json::Value {
    let s = &snapshot.state;
    serde_json::json!({"zCeiling":s.ceiling,"started":s.started,"stopped":s.stopped,"baseTime":s.base,"nextGrid":s.next,"previousTime":s.previous_time,"length":snapshot.length,"previous":s.previous.map(|p|serde_json::json!({"timeMs":p[0],"x":p[1],"y":p[2],"z":p[3],"w":p[4],"qx":p[5],"qy":p[6],"qz":p[7],"status":p[8]}))})
}
pub fn capture_practice(bound: &BoundRecorder) -> Result<PracticeRecording, &'static str> {
    let owner = bound.upgrade().ok_or("Stale practice recorder")?;
    let recorder = owner.lock().map_err(|_| "Busy practice recorder")?;
    Ok(PracticeRecording {
        owner: bound.clone(),
        state: recorder.state.clone(),
        length: recorder.frames.len(),
        tail: recorder.frames.last().copied(),
        durable: None,
    })
}
pub fn retain_practice(snapshot: &PracticeRecording) -> Result<PracticeRecording, &'static str> {
    if snapshot.durable.is_some() {
        return Ok(snapshot.clone());
    }
    let owner = snapshot.owner.upgrade().ok_or("Stale practice recorder")?;
    let recorder = owner.lock().map_err(|_| "Busy practice recorder")?;
    let mut prefix = snapshot.checked_prefix(&recorder.frames)?.to_vec();
    snapshot.restore_tail(&mut prefix);
    let mut retained = snapshot.clone();
    retained.durable = Some(prefix);
    Ok(retained)
}
fn with_validated_practice(
    bound: &BoundRecorder,
    snapshot: &PracticeRecording,
    apply: impl FnOnce(&mut Recorder),
) -> Result<(), &'static str> {
    if !bound.ptr_eq(&snapshot.owner) {
        return Err("Foreign practice recorder");
    }
    let owner = bound.upgrade().ok_or("Stale practice recorder")?;
    let mut recorder = owner.lock().map_err(|_| "Busy practice recorder")?;
    if snapshot.durable.is_none() {
        snapshot.checked_prefix(&recorder.frames)?;
    }
    apply(&mut recorder);
    Ok(())
}
pub fn validate_practice(
    bound: &BoundRecorder,
    snapshot: &PracticeRecording,
) -> Result<(), &'static str> {
    with_validated_practice(bound, snapshot, |_| {})
}
pub fn restore_practice(
    bound: &BoundRecorder,
    snapshot: &PracticeRecording,
) -> Result<(), &'static str> {
    with_validated_practice(bound, snapshot, |recorder| {
        if let Some(frames) = &snapshot.durable {
            recorder.frames.clone_from(frames);
        } else {
            recorder.frames.truncate(snapshot.length);
            snapshot.restore_tail(&mut recorder.frames);
        }
        recorder.state = snapshot.state.clone();
    })
}
#[derive(Resource, Default)]
struct Recorders {
    next: u32,
    entries: BTreeMap<u32, SharedRecorder>,
}
fn fail(s: &'static str) -> RuntimeError {
    RuntimeError::message(s)
}
fn stamp(a: &[f64]) -> Result<Stamp, &'static str> {
    if a.len() != 9 || a.iter().any(|v| !v.is_finite()) {
        return Err("Invalid KSV stamp");
    }
    Ok(a.try_into().unwrap())
}
impl Recorder {
    fn new(ceiling: f64) -> Self {
        Self {
            state: Metadata {
                ceiling,
                started: false,
                stopped: false,
                finish_elapsed_ms: None,
                base: 0.,
                next: 0.,
                previous_time: 0.,
                previous: None,
            },
            frames: Vec::new(),
            last_sequence: 0,
        }
    }
    fn push(&mut self, stamp: Stamp) -> Result<(), &'static str> {
        if self.frames.len() >= LIMIT {
            return Err("KSV stamp budget");
        }
        let sequence = self
            .last_sequence
            .checked_add(1)
            .ok_or("KSV frame identity exhausted")?;
        self.frames.push(Frame { sequence, stamp });
        self.last_sequence = sequence;
        Ok(())
    }
    fn begin(&mut self, mut value: Stamp) -> Result<(), &'static str> {
        value[0] = 0.;
        value[8] = 0.;
        self.push(value)
    }
    fn update(&mut self, value: Stamp) -> Result<bool, &'static str> {
        let s = &mut self.state;
        if s.stopped || s.finish_elapsed_ms.is_some() {
            return Ok(false);
        }
        if self.frames.len() >= LIMIT {
            s.stopped = true;
            return Ok(false);
        }
        if !s.started {
            let mut seed = value;
            seed[0] = 0.;
            self.push(seed)?;
            let s = &mut self.state;
            s.started = true;
            s.base = value[0];
            s.next = value[0];
            s.previous_time = value[0];
            s.previous = Some(value);
            return Ok(true);
        }
        if value[0] - s.next < 100. {
            s.previous_time = value[0];
            s.previous = Some(value);
            return Ok(false);
        }
        let next = s.next + ((value[0] - s.next) / 100.).floor() * 100.;
        let previous = s.previous.ok_or("KSV recorder missing previous pose")?;
        let elapsed = value[0] - s.previous_time;
        let amount = if elapsed <= 0. {
            1.
        } else {
            f(f(next - s.previous_time) / f(elapsed))
        };
        let mut pose = interpolate(previous, value, amount);
        pose[0] = next - s.base;
        self.push(pose)?;
        let s = &mut self.state;
        s.next = next;
        // Original KSV advances the cursor to the emitted grid while retaining
        // the last pre-grid pose. Keep this state/byte contract across skipped
        // grids; changing resampling semantics requires separate behavior work.
        s.previous_time = next;
        Ok(true)
    }
    fn finish_frame(
        &mut self,
        mut value: Stamp,
        finish_elapsed_ms: f64,
    ) -> Result<(), &'static str> {
        if self.state.finish_elapsed_ms.is_some() || self.state.stopped || !self.state.started {
            return Ok(());
        }
        if finish_elapsed_ms <= 0. || !finish_elapsed_ms.is_finite() {
            return Err("Invalid KSV finish time");
        }
        value[0] -= self.state.base;
        if self
            .frames
            .last()
            .is_some_and(|last| value[0] < last.stamp[0])
        {
            return Err("KSV finish precedes the latest recorded sample");
        }
        if let Some(last) = self
            .frames
            .last_mut()
            .filter(|last| last.stamp[0] == value[0])
        {
            last.stamp = value;
        } else if self.frames.len() < LIMIT {
            self.push(value)?;
        }
        self.state.finish_elapsed_ms = Some(finish_elapsed_ms);
        Ok(())
    }

    fn completion(&self) -> Vec<f64> {
        if let Some(elapsed) = self.state.finish_elapsed_ms {
            vec![1., elapsed]
        } else if self.state.stopped {
            vec![2.]
        } else {
            vec![0.]
        }
    }

    fn metadata(&self) -> Vec<f64> {
        let s = &self.state;
        let mut out = vec![
            s.ceiling,
            s.started as u8 as f64,
            s.stopped as u8 as f64,
            s.base,
            s.next,
            s.previous_time,
            self.frames.len() as f64,
            s.previous.is_some() as u8 as f64,
        ];
        out.extend(s.previous.unwrap_or([0.; 9]));
        out
    }
    fn parsed_metadata(values: &[f64]) -> Result<(Metadata, usize), &'static str> {
        if values.len() != 17
            || values.iter().any(|v| !v.is_finite())
            || [1, 2, 7].iter().any(|&i| ![0., 1.].contains(&values[i]))
            || values[6] < 0.
            || values[6] > LIMIT as f64
            || values[6].fract() != 0.
        {
            return Err("Invalid KSV metadata");
        }
        Ok((
            Metadata {
                ceiling: values[0],
                started: values[1] != 0.,
                stopped: values[2] != 0.,
                finish_elapsed_ms: None,
                base: values[3],
                next: values[4],
                previous_time: values[5],
                previous: if values[7] == 0. {
                    None
                } else {
                    Some(values[8..].try_into().unwrap())
                },
            },
            values[6] as usize,
        ))
    }
}
// Reuse the existing ordered f32 polynomial
// and original position rounding, rather than glam/slerp/FMA. NOT_MEASURED;
// replacing them needs KSV-byte, antipodal/near-zero/threshold and CPU A/B.
fn interpolate(a: Stamp, b: Stamp, t: f64) -> Stamp {
    let mut qa = [a[5], a[6], a[7], a[4]];
    let qb = [b[5], b[6], b[7], b[4]];
    if crate::actor_math::dot(qb, qa) < 0. {
        qa = qa.map(|v| -v);
    }
    let q = quat(qa, qb, t);
    let mut out = b;
    for i in 1..4 {
        out[i] = f(f(f(b[i] - a[i]) * t) + a[i]);
    }
    out[4] = q[3];
    out[5..8].copy_from_slice(&q[..3]);
    out
}
fn encoded(s: Stamp, ceiling: f64) -> Stamp {
    let clamp = |x: f64, lo: f64, hi: f64| {
        let v = f(x);
        if v > hi {
            f(hi)
        } else if v < lo {
            f(lo)
        } else {
            v
        }
    };
    let mut out = s;
    out[0] = (number_word(s[0]) as f64 / 100.).trunc();
    out[1] = f(clamp(s[1], -3000., 3000.) * 10.).trunc();
    out[2] = f(clamp(s[2], -3000., 3000.) * 10.).trunc();
    out[3] = f(f(clamp(s[3], -10., ceiling) - 590.) * 50.).trunc();
    for i in 4..8 {
        out[i] = f(f(s[i]) * 10000.).trunc();
    }
    out[8] = (number_word(s[8]) & 65535) as f64;
    out
}
pub fn bound(world: &World, id: u32) -> Result<BoundRecorder, RuntimeError> {
    let records = world
        .get_resource::<Recorders>()
        .ok_or_else(|| fail("Stale KSV recorder"))?;
    let value = records
        .entries
        .get(&id)
        .ok_or_else(|| fail("Stale KSV recorder"))?;
    Ok(Arc::downgrade(value))
}
pub fn command(
    world: &mut World,
    id: u32,
    op: u32,
    values: &[f64],
) -> Result<Vec<f64>, RuntimeError> {
    if values.len() > 17 + LIMIT * 9 || (op != 10 && values.iter().any(|v| !v.is_finite())) {
        return Err(fail("Invalid KSV request"));
    }
    if op == 9 && id == 0 && values.is_empty() {
        return Ok(world
            .get_resource::<Recorders>()
            .map(|r| {
                vec![
                    r.entries.len() as f64,
                    r.entries
                        .values()
                        .map(|v| v.lock().map(|v| v.frames.len()).unwrap_or(0))
                        .sum::<usize>() as f64,
                ]
            })
            .unwrap_or_else(|| vec![0., 0.]));
    }
    if op == 0 {
        if id != 0 || values.len() != 1 {
            return Err(fail("Invalid KSV configuration"));
        }
        world.init_resource::<Recorders>();
        let mut records = world.resource_mut::<Recorders>();
        if records.entries.len() >= 128 {
            return Err(fail("KSV owner budget"));
        }
        let next = records
            .next
            .checked_add(1)
            .ok_or_else(|| fail("KSV identity exhausted"))?;
        records.next = next;
        records
            .entries
            .insert(next, Arc::new(Mutex::new(Recorder::new(values[0]))));
        return Ok(vec![next as f64]);
    }
    if op == 8 {
        if !values.is_empty() {
            return Err(fail("Invalid KSV release"));
        }
        let removed = world
            .get_resource_mut::<Recorders>()
            .and_then(|mut r| r.entries.remove(&id));
        if removed.is_none() {
            return Err(fail("Stale KSV recorder"));
        }
        return Ok(vec![]);
    }
    let handle = world
        .get_resource::<Recorders>()
        .and_then(|r| r.entries.get(&id))
        .cloned()
        .ok_or_else(|| fail("Stale KSV recorder"))?;
    let mut r = handle.lock().map_err(|_| fail("KSV state poisoned"))?;
    let result = (|| -> Result<Vec<f64>, &'static str> {
        match op {
            1 => {
                r.begin(stamp(values)?)?;
                Ok(vec![])
            }
            2 => Ok(vec![r.update(stamp(values)?)? as u8 as f64]),
            10 => {
                let (&start, frames) = values.split_first().ok_or("Invalid KSV frame batch")?;
                let (rows, tail) = frames.as_chunks::<13>();
                if !tail.is_empty() || rows.len() > 4096 || ![0., 1.].contains(&start) {
                    return Err("Invalid KSV frame batch");
                }
                for row in rows {
                    if row[0].is_nan()
                        || row[0] == f64::INFINITY
                        || row[1..8].iter().any(|v| !v.is_finite())
                        || [9, 10, 11].iter().any(|i| ![0., 1.].contains(&row[*i]))
                    {
                        return Err("Invalid recorded KSV frame");
                    }
                }
                let sample = |row: &[f64]| {
                    let state = if row[8].is_finite()
                        && row[8] >= 0.
                        && row[8] <= u32::MAX as f64
                        && row[8].fract() == 0.
                    {
                        row[8] as u32
                    } else {
                        u32::MAX
                    };
                    let status = openkart_simulation::app_runtime::runtime_status(
                        state,
                        row[9] != 0.,
                        row[10] != 0.,
                        (row[11] != 0.).then_some(row[12]),
                    );
                    [
                        if row[0] <= 0. { 0. } else { row[0] },
                        row[1],
                        -row[3],
                        row[2],
                        row[4],
                        row[5],
                        row[6],
                        row[7],
                        status as f64,
                    ]
                };
                if start != 0. && !rows.is_empty() {
                    r.begin(sample(&rows[0]))?;
                }
                let mut captured = 0.;
                for row in rows {
                    captured += r.update(sample(row))? as u8 as f64;
                }
                Ok(vec![captured])
            }
            11 if values.is_empty() => Ok(r.completion()),
            3..=5 => {
                if !values.is_empty() {
                    return Err("Invalid KSV snapshot request");
                }
                if op == 3 {
                    return Ok(r.metadata());
                }
                Ok(r.frames
                    .iter()
                    .flat_map(|frame| {
                        if op == 4 {
                            frame.stamp
                        } else {
                            encoded(frame.stamp, r.state.ceiling)
                        }
                    })
                    .collect())
            }
            6 => {
                let (state, len) = Recorder::parsed_metadata(values)?;
                if len > r.frames.len() {
                    return Err("The replay rewind target was discarded");
                }
                r.frames.truncate(len);
                r.state = state;
                Ok(vec![])
            }
            7 => {
                let meta = values.get(..17).ok_or("Invalid KSV restore")?;
                let (state, len) = Recorder::parsed_metadata(meta)?;
                if values.len() != 17 + len * 9 {
                    return Err("Invalid KSV restore length");
                }
                // Wire stamps carry no recorder-local identities.
                let mut imported = Recorder {
                    state,
                    frames: Vec::with_capacity(len),
                    last_sequence: r.last_sequence,
                };
                for row in values[17..].as_chunks::<9>().0 {
                    imported.push(stamp(row)?)?;
                }
                *r = imported;
                Ok(vec![])
            }
            _ => Err("Unknown KSV operation"),
        }
    })();
    result.map_err(fail)
}
pub fn seed(bound: &BoundRecorder, sample: Stamp) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        let mut r = r.lock().map_err(|_| "KSV state poisoned")?;
        let mut seeded = Recorder::new(r.state.ceiling);
        seeded.last_sequence = r.last_sequence;
        seeded.begin(sample)?;
        *r = seeded;
    }
    Ok(())
}
pub fn advance(bound: &BoundRecorder, sample: Stamp) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        r.lock().map_err(|_| "KSV state poisoned")?.update(sample)?;
    }
    Ok(())
}

/// Start native race sampling on the GO frame. The initial pose was seeded
/// when the recorder was bound during countdown, and the 100 ms grid is
/// anchored to the race clock even if the first step lands just after GO.
pub fn advance_from_start(
    bound: &BoundRecorder,
    sample: Stamp,
    start_time: f64,
) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        let mut r = r.lock().map_err(|_| "KSV state poisoned")?;
        if !r.state.started {
            r.state.started = true;
            r.state.base = start_time;
            r.state.next = start_time;
            r.state.previous_time = sample[0];
            r.state.previous = Some(sample);
        }
        r.update(sample)?;
    }
    Ok(())
}

/// Record the final pose exactly once, when the native race owns a finish time.
pub fn finish(bound: &BoundRecorder, sample: Stamp, elapsed_ms: f64) -> Result<(), &'static str> {
    if let Some(r) = bound.upgrade() {
        r.lock()
            .map_err(|_| "KSV state poisoned")?
            .finish_frame(sample, elapsed_ms)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(time: f64) -> Stamp {
        [time, time / 1000., 0., 0., 1., 0., 0., 0., 0.]
    }

    fn recording(world: &mut World) -> (u32, BoundRecorder) {
        let id = command(world, 0, 0, &[1500.]).unwrap()[0] as u32;
        (id, bound(world, id).unwrap())
    }

    #[test]
    fn frame_batch_checks_layout_and_all_rows_before_recording() {
        let mut world = World::new();
        let (id, _) = recording(&mut world);
        let before = command(&mut world, id, 3, &[]).unwrap();
        let mut batch = vec![0.; 1 + 4097 * 13];
        batch[0] = 1.;
        assert!(command(&mut world, id, 10, &[]).is_err());
        assert_eq!(command(&mut world, id, 10, &batch[..1]).unwrap(), [0.]);
        assert!(command(&mut world, id, 10, &batch[..15]).is_err());
        assert!(command(&mut world, id, 10, &batch).is_err());

        batch.truncate(1 + 4096 * 13);
        let last = 1 + 4095 * 13;
        batch[last] = f64::NAN;
        assert!(command(&mut world, id, 10, &batch).is_err());
        assert_eq!(command(&mut world, id, 3, &[]).unwrap(), before);

        batch[last] = 100.;
        assert_eq!(command(&mut world, id, 10, &batch).unwrap(), [2.]);
    }

    fn continue_and_export(world: &mut World, id: u32) -> Vec<u8> {
        let owner = bound(world, id).unwrap();
        advance(&owner, pose(200.)).unwrap();
        finish(&owner, pose(250.), 250.).unwrap();
        assert_eq!(command(world, id, 11, &[]).unwrap(), [1., 250.]);
        let words = command(world, id, 5, &[]).unwrap();
        assert_eq!(words.len(), 4 * 9);
        let stamps: Vec<_> = words
            .chunks_exact(9)
            .map(|s| {
                serde_json::json!({
                    "time": s[0], "x": s[1], "y": s[2], "z": s[3], "w": s[4],
                    "qx": s[5], "qy": s[6], "qz": s[7], "status": s[8],
                })
            })
            .collect();
        let record = serde_json::json!({ "stamps": stamps });
        let bytes = openkart_replay::ksv::command(3, &[1500.], &record.to_string()).unwrap();
        serde_json::from_value(bytes).unwrap()
    }

    fn check_same_time_finish(retain: bool) {
        let mut world = World::new();
        let (control_id, control) = recording(&mut world);
        let (id, owner) = recording(&mut world);
        let empty = capture_practice(&owner).unwrap();
        for recorder in [&control, &owner] {
            advance(recorder, pose(0.)).unwrap();
            advance(recorder, pose(100.)).unwrap();
        }
        let snapshot = capture_practice(&owner).unwrap();
        assert!(snapshot.durable.is_none());
        let original = command(&mut world, id, 4, &[]).unwrap();
        assert_eq!(original.len(), 2 * 9);
        let mut terminal = pose(100.);
        terminal[1] = 42.;
        terminal[8] = 7.;
        finish(&owner, terminal, 100.).unwrap();
        assert!(command(&mut world, id, 4, &[]).unwrap()[9..] == terminal);
        assert_eq!(command(&mut world, id, 11, &[]).unwrap(), [1., 100.]);
        let target = if retain {
            let durable = retain_practice(&snapshot).unwrap();
            restore_practice(&owner, &empty).unwrap();
            assert!(command(&mut world, id, 4, &[]).unwrap().is_empty());
            retain_practice(&durable).unwrap()
        } else {
            snapshot
        };
        restore_practice(&owner, &target).unwrap();
        assert!(command(&mut world, id, 4, &[]).unwrap() == original);
        assert_eq!(command(&mut world, id, 11, &[]).unwrap(), [0.]);
        assert!(continue_and_export(&mut world, id) == continue_and_export(&mut world, control_id));
    }

    #[test]
    fn practice_restores_tail_replaced_by_same_time_finish() {
        check_same_time_finish(false);
    }

    #[test]
    fn practice_retained_after_same_time_finish_preserves_original_tail() {
        check_same_time_finish(true);
    }

    fn check_regrown_prefix(retain: bool) {
        let mut world = World::new();
        let (id, owner) = recording(&mut world);
        advance(&owner, pose(0.)).unwrap();
        let start = capture_practice(&owner).unwrap();
        advance(&owner, pose(100.)).unwrap();
        advance(&owner, pose(200.)).unwrap();
        let discarded = capture_practice(&owner).unwrap();
        restore_practice(&owner, &start).unwrap();
        advance(&owner, pose(300.)).unwrap();
        advance(&owner, pose(400.)).unwrap();
        let metadata = command(&mut world, id, 3, &[]).unwrap();
        let stamps = command(&mut world, id, 4, &[]).unwrap();
        if retain {
            assert!(retain_practice(&discarded).is_err());
        } else {
            assert!(restore_practice(&owner, &discarded).is_err());
        }
        assert!(validate_practice(&owner, &discarded).is_err());
        assert_eq!(command(&mut world, id, 3, &[]).unwrap(), metadata);
        assert_eq!(command(&mut world, id, 4, &[]).unwrap(), stamps);
        assert_eq!(command(&mut world, id, 11, &[]).unwrap(), [0.]);
        advance(&owner, pose(500.)).unwrap();
        let frames = command(&mut world, id, 4, &[]).unwrap();
        let times: Vec<_> = frames.chunks_exact(9).map(|frame| frame[0]).collect();
        assert_eq!(times, [0., 300., 400., 500.]);
    }

    #[test]
    fn practice_restore_rejects_regrown_prefix() {
        check_regrown_prefix(false);
    }

    #[test]
    fn practice_retain_rejects_regrown_prefix() {
        check_regrown_prefix(true);
    }

    #[test]
    fn durable_restore_preserves_frame_identity_without_rewinding_the_sequence() {
        let mut world = World::new();
        let (id, owner) = recording(&mut world);
        advance(&owner, pose(0.)).unwrap();
        let original = capture_practice(&owner).unwrap();
        let durable = retain_practice(&original).unwrap();
        advance(&owner, pose(100.)).unwrap();
        let discarded = capture_practice(&owner).unwrap();
        let stamps = command(&mut world, id, 4, &[]).unwrap();

        restore_practice(&owner, &durable).unwrap();
        advance(&owner, pose(100.)).unwrap();
        assert_eq!(command(&mut world, id, 4, &[]).unwrap(), stamps);
        validate_practice(&owner, &original).unwrap();
        assert!(retain_practice(&discarded).is_err());
        assert!(restore_practice(&owner, &discarded).is_err());
    }

    #[test]
    fn reseed_and_wire_import_assign_fresh_identities_to_identical_frames() {
        let mut world = World::new();
        let (id, owner) = recording(&mut world);
        seed(&owner, pose(0.)).unwrap();
        let original = capture_practice(&owner).unwrap();
        seed(&owner, pose(0.)).unwrap();
        assert!(validate_practice(&owner, &original).is_err());

        let reseeded = capture_practice(&owner).unwrap();
        let mut wire = command(&mut world, id, 3, &[]).unwrap();
        assert_eq!(wire.len(), 17);
        wire.extend(command(&mut world, id, 4, &[]).unwrap());
        assert_eq!(wire.len(), 17 + 9);
        command(&mut world, id, 7, &wire).unwrap();
        assert_eq!(command(&mut world, id, 4, &[]).unwrap(), pose(0.));
        for stale in [&original, &reseeded] {
            assert!(retain_practice(stale).is_err());
            assert!(restore_practice(&owner, stale).is_err());
        }
    }

    #[test]
    fn practice_truncates_appends_and_rejects_foreign_or_discarded_prefix_atomically() {
        let mut world = World::new();
        let (id, owner) = recording(&mut world);
        let (_, other) = recording(&mut world);
        let foreign = capture_practice(&other).unwrap();
        advance(&owner, pose(0.)).unwrap();
        let start = capture_practice(&owner).unwrap();
        advance(&owner, pose(100.)).unwrap();
        advance(&owner, pose(200.)).unwrap();
        let later = capture_practice(&owner).unwrap();
        finish(&owner, pose(250.), 250.).unwrap();
        restore_practice(&owner, &start).unwrap();
        assert!(command(&mut world, id, 4, &[]).unwrap() == pose(0.));
        assert_eq!(command(&mut world, id, 11, &[]).unwrap(), [0.]);
        finish(&owner, pose(50.), 50.).unwrap();
        assert!(retain_practice(&later).is_err());
        let metadata = command(&mut world, id, 3, &[]).unwrap();
        let stamps = command(&mut world, id, 4, &[]).unwrap();
        assert_eq!(metadata.len(), 17);
        let retained_foreign = retain_practice(&foreign).unwrap();
        for invalid in [&foreign, &retained_foreign, &later] {
            assert!(validate_practice(&owner, invalid).is_err());
            assert!(restore_practice(&owner, invalid).is_err());
            assert!(command(&mut world, id, 3, &[]).unwrap() == metadata);
            assert!(command(&mut world, id, 4, &[]).unwrap() == stamps);
            assert_eq!(command(&mut world, id, 11, &[]).unwrap(), [1., 50.]);
        }
    }

    #[test]
    fn completion_accepts_long_races_and_a_rounded_terminal_sample() {
        let mut recorder = Recorder::new(1500.);
        recorder.update(pose(7000.)).unwrap();
        recorder.update(pose(7300.)).unwrap();
        assert_eq!(recorder.completion(), [0.]);
        recorder.finish_frame(pose(7350.), 350.).unwrap();
        assert_eq!(recorder.completion(), [1., 350.]);
        recorder.update(pose(7800.)).unwrap();
        assert_eq!(recorder.frames.last().unwrap().stamp[0], 350.);

        let mut recorder = Recorder::new(1500.);
        recorder.update(pose(7000.)).unwrap();
        recorder.update(pose(607000.)).unwrap();
        recorder.finish_frame(pose(607150.), 600100.).unwrap();
        assert_eq!(recorder.completion(), [1., 600100.]);
        assert_eq!(recorder.frames.len(), 3);
    }

    #[test]
    fn stamp_limit_stops_ghost_capture_without_failing_the_race() {
        let mut recorder = Recorder::new(1500.);
        recorder.state.started = true;
        for _ in 0..LIMIT {
            recorder.push(pose(0.)).unwrap();
        }
        assert!(!recorder.update(pose(100.)).unwrap());
        assert_eq!(recorder.completion(), [2.]);
    }
}
