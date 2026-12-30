//! Optional local keyboard/display adapter. Simulation never waits for stdin.
use super::*;
use std::{io, sync::mpsc};

#[cfg(test)]
mod projection_tests;

// Neither a pasted line nor the underlying I/O message is safe to echo.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ConsoleError {
    Read(io::ErrorKind),
    Eof,
    InvalidMask,
}

impl std::fmt::Display for ConsoleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(kind) => write!(f, "keyboard read failed ({kind:?})"),
            Self::Eof => f.write_str("keyboard input ended (EOF)"),
            Self::InvalidMask => f.write_str("invalid keyboard mask (expected 0-255)"),
        }
    }
}

impl std::error::Error for ConsoleError {}

/// A checkpoint request is a momentary action, not a ninth held key.
pub(super) enum Transition {
    Held(u8),
    Reset,
    ConsoleError(ConsoleError),
}

fn forward_console(
    mut lines: impl Iterator<Item = io::Result<String>>,
    tx: mpsc::SyncSender<Transition>,
) {
    let error = loop {
        let line = match lines.next() {
            Some(Ok(line)) => line,
            Some(Err(e)) => break ConsoleError::Read(e.kind()),
            None => break ConsoleError::Eof,
        };
        let Ok(mask) = line.parse() else {
            break ConsoleError::InvalidMask;
        };
        if tx.send(Transition::Held(mask)).is_err() {
            return;
        }
    };
    // Queue the failure after any valid masks, even when the channel is full.
    let _ = tx.send(Transition::ConsoleError(error));
}

pub(super) struct Display {
    keys: Option<mpsc::Receiver<Transition>>,
    action: Action,
    pub(super) output: Option<native::FrameSink>,
    pub(super) steering: Option<f32>,
    grid: Option<Authority>,
    saw_pickup_prefix: bool,
    held: [u8; 8],
    guesses: BTreeMap<u32, [f64; 3]>,
}

impl Display {
    pub fn new(p: &PreparedRace, grid: Authority, keyboard: bool) -> Outcome<Self> {
        println!(
            "course={}",
            serde_json::to_string(&p.course_lines().ok_or("missing course")?)?
        );
        let keys = keyboard.then(|| {
            let (tx, rx) = mpsc::sync_channel(64);
            std::thread::spawn(move || forward_console(io::stdin().lines(), tx));
            rx
        });
        Self::open(grid, keys, None)
    }
    pub fn native(grid: Authority, output: native::Output) -> Outcome<Self> {
        let count = grid.manifest().roster.entries().len();
        let boxes = grid.items().map(|items| items.ready.len());
        let teams = grid.manifest().roster.teams().map(<[u8]>::to_vec);
        Self::open(
            grid,
            Some(output.keys),
            Some(native::FrameSink::new(output.frames, count, boxes, teams)),
        )
    }
    fn open(
        mut grid: Authority,
        keys: Option<mpsc::Receiver<Transition>>,
        output: Option<native::FrameSink>,
    ) -> Outcome<Self> {
        let m = grid.manifest().clone();
        record::start_loaded(&mut grid, &m)?;
        Ok(Self {
            output,
            keys,
            action: Action::default(),
            steering: None,
            grid: Some(grid),
            saw_pickup_prefix: false,
            held: [0; 8],
            guesses: BTreeMap::new(),
        })
    }

    pub fn control(
        &mut self,
        bot: Action,
        previous: Action,
        live: bool,
    ) -> Outcome<(Action, Controls)> {
        let mut buf = [InputEdge::default(); 8];
        let Some(keys) = &self.keys else {
            return Ok((
                bot,
                Controls::from_edges(bot, bot.edges(previous, &mut buf))?,
            ));
        };
        // Consume at most one full key transition per generated step so a
        // press and release between display refreshes cannot cancel out.
        if live {
            match keys.try_recv() {
                Ok(Transition::Reset) => {
                    let mut edges = self.action.edges(previous, &mut buf).to_vec();
                    edges.extend([true, false].map(|down| InputEdge {
                        action: action::RESET,
                        down,
                    }));
                    return Ok((self.action, Controls::from_edges(self.action, &edges)?));
                }
                Ok(Transition::Held(mask)) => {
                    self.action = Action::from_mask(mask);
                    if self.output.is_none() {
                        println!("key={mask}");
                    }
                }
                Ok(Transition::ConsoleError(error)) => return Err(error.into()),
                Err(mpsc::TryRecvError::Empty) => (),
                Err(mpsc::TryRecvError::Disconnected) => return Err("keyboard disconnected".into()),
            }
        }
        Ok((
            self.action,
            Controls::from_edges(self.action, self.action.edges(previous, &mut buf))?,
        ))
    }

    fn apply(&mut self, step: u32, reloading: u8, commands: &[Option<Controls>]) -> Outcome<()> {
        let Some(a) = self.grid.as_mut() else {
            return Ok(());
        };
        let m = a.manifest();
        let race = m.roster.race();
        if a.steps() != step || m.roster.entries().len() != commands.len() {
            return Err("prediction history gap".into());
        }
        let mut inputs = vec![];
        for (i, c) in commands.iter().enumerate() {
            if let Some(c) = c {
                inputs.push(c.input(
                    race,
                    m.roster.entries()[i].participant,
                    step,
                    self.held[i],
                )?);
            }
        }
        for (i, row) in a
            .advance_reconnecting(race, u64::from(step) + 1, &inputs, reloading)?
            .iter()
            .enumerate()
        {
            self.held[i] = row.held;
        }
        Ok(())
    }

    pub fn applied(&mut self, seat: u8, step: u32, reloading: u8, commands: &[Option<Controls>]) {
        // A tap may start and end between two snapshots. For the keyboard
        // diagnostic, report the room's accepted changes before local replay.
        if self.keys.is_some() && self.output.is_none() && seat != 0 {
            if let Some(Some(c)) = commands.get(usize::from(seat - 1)) {
                // A repeated hold can restore a timed-out input. Only an
                // actual edge in the accepted command confirms a key event.
                if !c.1.is_empty() {
                    println!("accepted={}", c.0);
                }
            }
        }
        if let Err(e) = self.apply(step, reloading, commands) {
            self.disable(&e.to_string());
        }
    }

    fn disable(&mut self, reason: &str) {
        if self.grid.take().is_some() {
            eprintln!("using authoritative display: {reason}");
        }
        if let Some(output) = &mut self.output {
            output.clear_forecast();
        }
        self.guesses.clear();
        self.steering = None;
    }

    pub fn baseline(&mut self, s: &NetworkSnapshot, seat: u8) -> Outcome<()> {
        if let Some(output) = &mut self.output {
            output.baseline(s, seat)?;
        } else {
            println!("view={}", serde_json::to_string(s)?);
        }
        self.saw_pickup_prefix |= s
            .world
            .as_ref()
            .and_then(|w| w.items.as_ref())
            .is_some_and(|items| items.view.pickup_prefix.is_some());
        if seat == 0 {
            return Ok(());
        }
        let i = usize::from(seat - 1);
        if let Some(pos) = self.guesses.remove(&s.end) {
            let d = pos
                .iter()
                .zip(s.state.position)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
                .sqrt();
            if self.output.is_none() {
                println!("correction={d}");
            }
        }
        self.guesses.retain(|&end, _| end > s.end);
        if let Some(a) = &self.grid {
            if a.steps() != s.end
                || State::from(&a.frames()[i]) != s.state
                || s.frames
                    .get(i)
                    .is_some_and(|frame| frame.small_boost_ready != a.frames()[i].small_boost_ready)
                || s.frames.iter().zip(a.frames()).any(|(remote, local)| {
                    remote.draft != local.draft
                        || TeamNitroState::for_frame(remote) != TeamNitroState::for_frame(local)
                })
                || !self.matches_world(World::capture(a), s.world.as_ref())
            {
                self.disable("baseline mismatch or late join");
            }
        }
        Ok(())
    }

    fn matches_world(&self, mut local: World, remote: Option<&World>) -> bool {
        let Some(remote) = remote else { return false };
        if &local == remote {
            return true;
        }
        // Older hosts omit the optional earlier notice panels. Strip only
        // that field from this temporary capture until the host sends it.
        if !self.saw_pickup_prefix {
            if let (Some(ours), Some(theirs)) = (&mut local.items, &remote.items) {
                if theirs.view.pickup_prefix.is_none() && ours.view.pickup_prefix.take().is_some() {
                    return &local == remote;
                }
            }
        }
        false
    }

    pub fn forecast(&mut self, driver: &FollowDriver, seat: u8) -> Outcome<()> {
        let Some(a) = self.grid.as_mut() else {
            return Ok(());
        };
        let id = ParticipantId(seat.into());
        if a.phase() == Phase::Settling || a.is_dnf(id)? || a.steps() >= driver.next {
            return Ok(());
        }
        let start = a.steps();
        let mut prior = self.held[usize::from(seat - 1)];
        let mut inputs = vec![];
        for t in start..driver.next {
            // Forecast held controls for opponents and replay all local
            // commands, including steps older than the four-packet window.
            let mut row = vec![];
            for (i, entry) in a.manifest().roster.entries().iter().enumerate() {
                if a.is_dnf(entry.participant)? {
                    continue;
                }
                let local = entry.participant == id;
                let before = if local { prior } else { self.held[i] };
                let hold = Controls(before, vec![]);
                let c = if local {
                    driver.pending.get(&t).unwrap_or(&hold)
                } else {
                    &hold
                };
                row.push(c.input(a.manifest().roster.race(), entry.participant, t, before)?);
                if local {
                    prior = c.0;
                }
            }
            inputs.push(row);
        }
        match a.forecast(&inputs, id) {
            Ok((frames, target)) => {
                self.steering = target;
                for (i, f) in frames.iter().enumerate() {
                    self.guesses.insert(start + i as u32 + 1, f.position);
                }
                if let Some(f) = frames.last() {
                    if let Some(output) = &mut self.output {
                        output.forecast(seat, driver.next, &frames);
                    } else {
                        println!("pose={}", serde_json::to_string(&(f.position, f.forward))?);
                    }
                }
            }
            Err(e) => self.disable(&e),
        }
        Ok(())
    }
}

#[cfg(test)]
fn test_keyboard() -> (mpsc::SyncSender<Transition>, Display) {
    let (tx, keys) = mpsc::sync_channel(4);
    let display = Display {
        keys: Some(keys),
        action: Action::default(),
        output: None,
        steering: None,
        grid: None,
        saw_pickup_prefix: false,
        held: [0; 8],
        guesses: BTreeMap::new(),
    };
    (tx, display)
}

#[test]
fn console_reports_typed_errors_after_queued_masks_without_echoing_input() -> Outcome<()> {
    let kind = io::ErrorKind::PermissionDenied;
    for (last, expected) in [
        (None, ConsoleError::Eof),
        (
            Some(Err(io::Error::new(kind, "private-token"))),
            ConsoleError::Read(kind),
        ),
        (Some(Ok("private-token".into())), ConsoleError::InvalidMask),
        (Some(Ok("256".into())), ConsoleError::InvalidMask),
        (Some(Ok(String::new())), ConsoleError::InvalidMask),
    ] {
        let (tx, mut display) = test_keyboard();
        forward_console(
            [Ok("255".into()), Ok("0".into())].into_iter().chain(last),
            tx,
        );
        let mut mask = |live| {
            display
                .control(Action::default(), Action::default(), live)
                .map(|(_, controls)| controls.0)
        };
        assert_eq!(mask(false)?, 0);
        assert_eq!(mask(true)?, 255);
        assert_eq!(mask(true)?, 0);
        let error = mask(true).unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&expected));
        assert!(!error.to_string().contains("private-token"));
        assert_eq!(mask(true).unwrap_err().to_string(), "keyboard disconnected");
    }
    Ok(())
}

#[test]
fn reset_tap_survives_a_lost_packet_without_changing_held_controls() -> Outcome<()> {
    let race = RaceId(7);
    let id = ParticipantId(1);
    let roster = Roster::new(
        race,
        vec![Entry {
            participant: id,
            vehicle: VehicleId(1),
            slot: 0,
        }],
    )?;
    let mut seat = Seat::new(&roster, id, POLICY)?;
    let (tx, mut display) = test_keyboard();
    let mut driver = FollowDriver::default();
    assert!(tx.try_send(Transition::Held(1)).is_ok());
    assert!(tx.try_send(Transition::Reset).is_ok());
    assert!(driver.update(0, 0, 2, 0., false, Some(&mut display))?);
    let lost = driver.commands.packet(race, id.0)?;
    assert!(driver.update(0, 0, 3, 0., false, Some(&mut display))?);
    let retry = driver.commands.packet(race, id.0)?;
    assert!(seat.receive(&retry));
    assert!(!seat.receive(&retry));
    assert!(!seat.receive(&lost));
    let mut taps = Vec::new();
    for step in 0..3 {
        let row = seat.due()?.unwrap();
        assert_eq!(row.held, 1);
        for edge in &row.frame().edges {
            if edge.action as u32 == action::RESET {
                taps.push((step, edge.down != 0.));
            }
        }
        seat.commit();
    }
    assert_eq!(taps, [(1, true), (1, false)]);
    assert!(!seat.receive(&lost));
    Ok(())
}

#[cfg(test)]
mod notices;
