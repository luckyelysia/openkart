//! Single-rider school item grid. A swap spends an attempt card only after
//! both live slots have been exchanged. Item use goes through the race resolver.
use super::*;
use crate::{
    assets::{table_attr as attr, Client},
    item_media::{kart_pose, Purpose, RaceItems},
    item_tables::ItemTables,
    session::{Observation, DISTANCES},
};
use openkart_race_engine::{GridCheckpoint, StaticGrid};
use openkart_rules::magnet::{Magnet, MagnetBody, MagnetPeer};
use openkart_rules::race_items::{self as game, Draws, Item, ItemParameters, ItemState, Racer};
use openkart_simulation::race_driver::ItemReaction;
use serde_json::Value;

pub(super) fn matches(step: u8, row: &Value) -> bool {
    step == 8
        && attr(row, "id") == Some("8")
        && attr(row, "track") == Some("village_C107")
        && attr(row, "time") == Some("5400")
        && attr(row, "lap") == Some("1")
        && attr(row, "itemslot0") == Some("timeBomb")
        && attr(row, "itemslot1") == Some("magnet")
        && attr(row, "oneTime") == Some("TRUE")
        && attr(row, "targetName") == Some("iron")
        && [
            "itemSlotCnt",
            "itemslot2",
            "cubeItem",
            "nonLimitItem",
            "speed",
        ]
        .iter()
        .all(|key| attr(row, key).is_none())
}

const CARDS: u8 = 5;

#[derive(Clone)]
enum Task {
    Swap { reserve: Option<Item>, cards: u8 },
    Devil(devil::Script),
}

struct State {
    task: Task,
    items: ItemState,
    previous: Action,
    magnet: Magnet,
}

impl State {
    fn new(task: Task, opening: Option<Item>) -> Self {
        let mut items = ItemState::for_grid([1], 0, 0);
        items.cars[0].slot = opening;
        Self {
            task,
            items,
            previous: Action::default(),
            magnet: Magnet::default(),
        }
    }

    fn reorder(&mut self, active: bool, capacity: usize, step: u64) {
        let Task::Swap { reserve, cards } = &mut self.task else {
            return;
        };
        let (slots, disabled) = self.items.presentation().slots[0];
        let car = &mut self.items.cars[0];
        if active
            && capacity >= 2
            && *cards != 0
            && car.hit_until <= step
            && slots[0] >= 0.
            && !disabled[0]
            && !disabled[1]
            && reserve.is_some()
            && car.slot != *reserve
        {
            std::mem::swap(&mut car.slot, reserve);
            *cards -= 1;
        }
    }

    fn magnet_input(
        &mut self,
        f: &crate::RolloutFrame,
        peers: &[MagnetPeer],
        active: bool,
        pressed: bool,
        held: bool,
    ) -> Result<bool, &'static str> {
        if peers.is_empty() {
            return Ok(false);
        }
        if !active {
            self.magnet.cancel(f.time_ms);
            return Ok(false);
        }
        let mut body = [0.; 15];
        body[..3].copy_from_slice(&f.position);
        body[9..12].copy_from_slice(&f.right);
        body[12..].copy_from_slice(&f.forward);
        let aim = MagnetBody::from_words(&body);
        let start = pressed && self.items.cars[0].slot == Some(Item::Magnet);
        if start || (self.magnet.aiming() && !held) {
            if self
                .magnet
                .press(f.time_ms, aim, peers, active, held, start)?
                && start
            {
                self.items.cars[0].slot = None;
            }
        } else {
            self.magnet.update(f.time_ms, aim, peers);
        }
        Ok(start)
    }

    fn verdict(
        &self,
        driver: &crate::RolloutFrame,
        limit: u32,
        left: bool,
        exam: bool,
    ) -> Result<Option<Verdict>, &'static str> {
        let mut observation = LicenseObjectiveObservation::default();
        let objective = match &self.task {
            Task::Swap { cards, .. } => {
                observation.slots_reordered = *cards < CARDS;
                Some(LicenseObjective::slot_reorder())
            }
            Task::Devil(script) if script.timed() => None,
            Task::Devil(script) => {
                observation.devil_encountered = script.encountered();
                Some(LicenseObjective::devil_encounter())
            }
        };
        let frame = CourseFrame {
            left_course: left || driver.left_course,
            // The classic stage samples its update clock even if the route
            // already recorded an earlier crossing in the same update.
            now_ms: match &self.task {
                _ if exam => driver.elapsed_ms,
                Task::Devil(script) if script.classic_clock() => driver.elapsed_ms,
                _ => driver.finish_ms.unwrap_or(driver.elapsed_ms),
            } as u32,
            limit_ms: limit.into(),
            checkpoint_complete: driver.finish_ms.is_some(),
            ..Default::default()
        };
        match frame.decide(objective.as_ref(), observation)? {
            CourseDecision::Finish { passed, elapsed_ms } => {
                Ok(Some(Verdict { passed, elapsed_ms }))
            }
            CourseDecision::Continue => Ok(None),
            CourseDecision::AdvanceLesson { .. } => Err("Unexpected driving lesson"),
        }
    }
}

pub(super) struct Field {
    pub(super) roster: Roster,
    grid: StaticGrid,
    initial: GridCheckpoint,
    task: Task,
    opening: Option<Item>,
    iron: Option<MagnetPeer>,
    bank: RaceItems,
    parameters: ItemParameters,
    limit: u32,
    exam: bool,
    state: State,
}

impl Field {
    pub(super) fn load(
        race: &mut PreparedRace,
        data: &Path,
        course: &Course,
    ) -> Result<Self, String> {
        let mut client = Client::open_with_region(data, Region::Cn)?;
        let legacy = course.legacy_pack.is_some();
        let exam = matches!(course.key, Id::Exam(_));
        if client.legacy_time_attack().map(|p| p.records) != course.legacy_pack
            || client.is_p872() != exam
            || (!legacy && !exam && !client.is_p3563())
            || course.laps != 1
            || race.0.laps != 1
            || race.0.ids[0] != course.track
        {
            return Err("Unsupported school item pack".into());
        }
        let (step, opening, pool): (u8, _, &[Item]) =
            match (course.key, course.track.as_str(), course.limit_ms) {
                (Id::School(10), "village_L03_02", Some(15000)) if legacy => {
                    (10, None, &[Item::Devil])
                }
                _ if legacy => return Err("Unexpected classic school item course".into()),
                (Id::Exam(0x16), "village_C107", Some(8000)) => {
                    (8, Some(Item::TimeBomb), &[Item::TimeBomb, Item::Magnet])
                }
                (Id::Exam(0x21), "village_L03_02", Some(18000)) => (10, None, &[Item::Devil]),
                (Id::Exam(0x41), "village_C114", Some(44000)) => {
                    (0x41, None, &[Item::Devil, Item::Cloud])
                }
                (Id::School(8), "village_C107", Some(5400)) => {
                    (8, Some(Item::TimeBomb), &[Item::TimeBomb, Item::Magnet])
                }
                (Id::School(14), "village_L03_02", Some(12000)) => (14, None, &[Item::Devil]),
                (Id::School(25), "village_C114", Some(39500)) => {
                    (25, Some(Item::Booster), &[Item::Devil, Item::Booster])
                }
                _ => return Err("Unexpected school item course".into()),
            };
        let roster = Roster::new(
            RaceId(1),
            vec![Entry {
                participant: DRIVER,
                vehicle: VehicleId(1),
                slot: 0,
            }],
        )?;
        let session = race.session_for_grid(0, &mut [])?;
        let surfaces = race
            .0
            .legacy()?
            .preparation
            .as_ref()
            .and_then(|p| p.lesson_surfaces())
            .ok_or("Missing school item route")?;
        let mut parameters = session.item_parameters?;
        if exam {
            parameters.capacity = 2;
        }
        let kart = race
            .0
            .loadout
            .kart_item_id
            .ok_or("Missing lesson kart identity")?;
        let tables = ItemTables::load(&mut client, &course.track, "ItemIndi", None)?;
        let names = pool.iter().map(|item| item.name().to_owned()).collect();
        let (mut bank, _) = RaceItems::from_tables(
            &mut client,
            &course.track,
            vec![kart],
            false,
            Purpose::Grid,
            tables,
            (names, Draws::list(&[])),
        )?;
        bank.load_gear(&mut client)?;
        bank.equip(race.0.loadout.rider, 1)?;
        let mut iron = None;
        let task = if step == 8 {
            if surfaces.ne([""; 5]) || parameters.capacity < 2 {
                return Err("Invalid swap route or capacity".into());
            }
            // The shared magnet controller uses a three-second pull.
            if bank.rules.defs.get(Item::Magnet.name()).map(|d| d.use_ms) != Some(3000) {
                return Err("Unexpected school magnet duration".into());
            }
            let graph = openkart_resources::parse_track(&client.read_track(&course.track)?.bytes)?;
            let targets = openkart_resources::track_admission::story_targets(&graph)?;
            let [point] = targets.as_slice() else {
                return Err("Expected one iron target".into());
            };
            iron = Some(MagnetPeer::new("iron".into(), *point));
            Task::Swap {
                reserve: Some(Item::Magnet),
                cards: CARDS,
            }
        } else {
            if step == 25 {
                parameters.capacity = 1;
            }
            let definition = bank
                .rules
                .defs
                .get(Item::Devil.name())
                .ok_or("Missing devil definition")?;
            Task::Devil(if step == 0x41 {
                devil::Script::l1(surfaces, definition)?
            } else {
                devil::Script::load(step, surfaces, definition)?
            })
        };
        let mut grid = session
            .engine
            .into_static_grid(session.session, session.race, &[])
            .map_err(|e| e.to_string())?;
        // L1 keeps speed-mode charging and controls during scripted attacks.
        if step != 0x41 {
            grid.configure_item_start(session.item_start)?;
        }
        bank.motion.install(&mut grid)?;
        let neutral = StepInput::from_edges(roster.race(), DRIVER, 0, 0, Action::default(), &[])?;
        grid.advance(std::iter::once(neutral.frame()))?;
        let initial = grid.checkpoint()?;
        Ok(Self {
            roster,
            grid,
            initial,
            opening,
            parameters,
            bank,
            iron,
            limit: course.limit_ms.ok_or("Missing school time")?,
            exam,
            state: State::new(task.clone(), opening),
            task,
        })
    }

    pub(super) fn retry(&mut self) -> Result<(), String> {
        self.grid.restore(&self.initial)?;
        self.state = State::new(self.task.clone(), self.opening);
        Ok(())
    }

    pub(super) fn cards(&self) -> Option<u8> {
        match self.state.task {
            Task::Swap { cards, .. } => Some(cards),
            Task::Devil(_) => None,
        }
    }

    #[cfg(feature = "desktop")]
    pub(super) fn devil_view(&self) -> game::ItemView {
        self.state.items.presentation()
    }

    fn driver(&self) -> crate::RolloutFrame {
        let mut driver = self.grid.frames()[0];
        if matches!(&self.task, Task::Devil(script) if script.timed()) {
            return driver;
        }
        driver.slot_count = self.parameters.capacity as u32;
        (driver.slots, driver.slot_disabled) = self.state.items.presentation().slots[0];
        if let Task::Swap {
            reserve: Some(item),
            ..
        } = self.state.task
        {
            driver.slots[1] = item.slot_id().into();
            driver.slot_disabled[1] = driver.slot_disabled[0];
        }
        driver
    }

    pub(super) fn observe(&mut self, participant: ParticipantId) -> Result<Observation, String> {
        let index = self.roster.index(self.roster.race(), participant)?;
        Ok(Observation::project(
            &self.driver(),
            self.grid.sample_ahead(index, DISTANCES)?,
        ))
    }

    pub(super) fn advance(&mut self, action: Action, left: bool) -> Result<Frame, String> {
        let step = u64::from(self.grid.revision().simulation);
        let mut edges = [InputEdge::default(); 8];
        let changes = action.edges(self.state.previous, &mut edges);
        let pressed = |key| changes.iter().any(|e| e.action == key && e.down);
        let swap = pressed(crate::action::SWAP_SLOT);
        let use_item = pressed(crate::action::BOOST);
        let input = StepInput::from_edges(self.roster.race(), DRIVER, step, step, action, changes)?;
        let mut frame = input.frame().clone();
        let speed = matches!(&self.task, Task::Devil(script) if script.timed());
        if !speed {
            frame
                .edges
                .retain(|e| !crate::action::uses_item(e.action as u32));
        }
        let mut cloud_frame = None;
        let state = &mut self.state;
        self.grid.advance_with_item_routes(
            std::iter::once(&frame),
            [true; 8],
            |frames, eligible, offset, stunned, route| {
                let f = &frames[0];
                let now = f.time_ms as u32;
                if f.section == 25
                    && matches!(&state.task, Task::Devil(script) if script.cloud_pending())
                {
                    cloud_frame = Some(route.cloud_frame(0)?);
                }
                let active = eligible[0]
                    && !stunned[0]
                    && f.phase == 2
                    && !f.reset_kart_action
                    && !f.left_course
                    && !left;
                if swap {
                    state.reorder(active, self.parameters.capacity, step);
                }
                // The iron post has no grid seat. Aim at its authored pose and
                // apply the same force as a magnet against a moving kart.
                let peers = self.iron.as_slice();
                let magnet = state.magnet_input(f, peers, active, use_item, action.boost)?;
                let car = Racer {
                    slot: 0,
                    team: None,
                    pos: f.position,
                    anchor: kart_pose(f.position, f.right, f.forward, f.up),
                    distance: f.continuous_distance,
                    finish_ms: f.finish_ms,
                    active,
                    pressed: !speed && use_item && !magnet,
                    booster_ready: f.item_booster_ready,
                    held: action.boost,
                    cancel: false,
                    parameters: self.parameters,
                    balloon: None,
                };
                let items = &mut state.items;
                let actions =
                    items.tick_story_course(&self.bank.rules, &[car], now, step, offset, route)?;
                if let Task::Swap { reserve, .. } = &mut state.task {
                    if items.cars[0].slot.is_none() {
                        items.cars[0].slot = reserve.take();
                    }
                }
                let mut reactions = Vec::new();
                if let Some(target) = state.magnet.target_position(peers) {
                    let force = openkart_simulation::app_runtime::magnet_force(f.position, target);
                    reactions.push((0, ItemReaction::Pull { force }));
                }
                for action in actions {
                    reactions.push(match action {
                        game::Action::Boost(i, life_ms) => (i, ItemReaction::Boost { life_ms }),
                        game::Action::Impact(i) => {
                            let c = items.casts.get(i).ok_or("Missing school impact")?;
                            (
                                c.target,
                                self.bank.motion.command(
                                    c.item,
                                    c.phase,
                                    now,
                                    c.end.saturating_sub(now),
                                ),
                            )
                        }
                        _ => return Err("Unexpected school item action"),
                    });
                }
                Ok(reactions)
            },
        )?;
        state.previous = action;
        let driver = self.grid.frames()[0];
        if let Task::Devil(script) = &mut state.task {
            for gate in self.grid.gate_events() {
                if let Some(cast) = script.enter(gate, &driver) {
                    state.items.casts.push(cast);
                }
                if script.cloud_pending() && gate.pass.gate == 25 {
                    let definition = self
                        .bank
                        .rules
                        .defs
                        .get(Item::Cloud.name())
                        .ok_or("Missing challenge cloud")?;
                    if let Some(cast) = script.cloud(
                        gate,
                        driver.time_ms as u32,
                        cloud_frame.ok_or("Missing challenge cloud frame")?,
                        definition,
                    )? {
                        state.items.casts.push(cast);
                    }
                }
            }
        }
        let verdict = state.verdict(&driver, self.limit, left, self.exam)?;
        Ok(Frame {
            driver: self.driver(),
            cues: Vec::new(),
            verdict,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::{document, rows};

    fn load(step: u8, dir: &Path, kart: &str) -> Result<Session, String> {
        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let mut client = Client::open_with_region(&data, Region::Cn)?;
        let doc = document(&mut client, "etc_/riderSchool/riderSchool@cn.xml")?;
        let key = step.to_string();
        let row = rows(&doc, "item")
            .find(|r| attr(r, "step") == Some(&key))
            .unwrap();
        assert_eq!(matches(step, row), step == 8);
        assert_eq!(devil::matches(step, row), step != 8);
        Session::enter(&data, dir, Id::School(step), kart, "dao")
    }

    fn field(s: &Session) -> &Field {
        let Simulation::Swap(f) = &s.simulation else {
            panic!("missing school item field")
        };
        f
    }

    #[test]
    fn swap_needs_two_distinct_ready_slots_and_a_live_driver() {
        for (active, capacity, front, second, blocked) in [
            (false, 2, Some(Item::TimeBomb), Some(Item::Magnet), false),
            (true, 1, Some(Item::TimeBomb), Some(Item::Magnet), false),
            (true, 2, None, Some(Item::Magnet), false),
            (true, 2, Some(Item::TimeBomb), None, false),
            (true, 2, Some(Item::Magnet), Some(Item::Magnet), false),
            (true, 2, Some(Item::TimeBomb), Some(Item::Magnet), true),
        ] {
            let mut s = State::new(
                Task::Swap {
                    reserve: second,
                    cards: CARDS,
                },
                front,
            );
            s.items.cars[0].hit_until = u64::from(blocked);
            s.reorder(active, capacity, 0);
            assert_eq!(s.items.cars[0].slot, front);
            assert!(matches!(s.task, Task::Swap {cards: CARDS, reserve} if reserve == second));
        }
    }

    #[test]
    #[ignore = "requires P3563 CN school pack"]
    fn cards_stop_at_zero_and_retry_reopens_the_slots() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut s = load(8, dir.path(), "paragonV1")?;
        for tick in 1..240 {
            let press = tick >= 220 && tick % 2 == 0;
            let f = s.advance(
                Action {
                    swap: press,
                    ..Default::default()
                },
                false,
                false,
            )?;
            let used = ((tick as u8).saturating_sub(219)).div_ceil(2).min(5);
            assert_eq!(s.cards(), Some(5 - used));
            assert_eq!(f.driver.slots[0], if used % 2 == 0 { 13. } else { 5. });
            assert_eq!(f.verdict, None);
        }
        s.retry()?;
        assert_eq!(s.cards(), Some(5));
        assert_eq!(field(&s).driver().slots, [13., 5., -1.]);
        Ok(())
    }

    #[test]
    #[ignore = "requires P3563 CN school pack"]
    fn held_swap_requires_a_fresh_racing_edge_and_a_goal() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut s = load(8, dir.path(), "paragonV1")?;
        for (press, pull) in [(false, false), (true, false), (true, true)] {
            s.retry()?;
            assert_eq!(s.cards(), Some(5));
            assert_eq!(s.observe(DRIVER)?.slots, [13., 5., -1.]);
            let mut result = None;
            for tick in 1..560 {
                let x = s.observe(DRIVER)?.ahead[2].unwrap_or_default()[0];
                let action = Action {
                    forward: tick >= 186,
                    left: x > 3.,
                    right: x < -3.,
                    swap: tick < 210 || (press && tick >= 220),
                    boost: pull && tick == 230,
                    ..Default::default()
                };
                // A replacement-card press is never a slot reorder.
                let f = s.advance(action, tick == 215, false)?;
                assert_eq!(s.inventory(), None);
                let swapped = press && tick >= 220;
                assert_eq!(s.cards(), Some(if swapped { 4 } else { 5 }));
                assert_eq!(
                    f.driver.slots,
                    if pull && tick >= 230 {
                        [13., -1., -1.]
                    } else if swapped {
                        [5., 13., -1.]
                    } else {
                        [13., 5., -1.]
                    }
                );
                if let Some(v) = f.verdict {
                    assert_eq!(
                        f.driver.finish_ms.is_some(),
                        pull,
                        "{v:?} {:?}",
                        f.driver.position
                    );
                    assert_eq!(v.elapsed_ms <= 5400, pull);
                    result = Some(v.passed);
                    break;
                }
            }
            assert_eq!(result, Some(press && pull));
            assert_eq!(
                Progress::read(dir.path())
                    .unwrap()
                    .completion_ms(s.course())
                    .is_some(),
                press && pull
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires P3563 CN school pack"]
    fn retry_during_reversal_replays_the_original_approach() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut s = load(14, dir.path(), "paragonV1")?;
        let mut approach = Vec::new();
        for tick in 1..800 {
            let x = s.observe(DRIVER)?.ahead[2].unwrap_or_default()[0];
            let action = Action {
                forward: tick >= 186,
                left: x > 5.,
                right: x < -5.,
                ..Default::default()
            };
            let f = s.advance(action, false, false)?;
            approach.push((action, f.driver.position, f.driver.forward));
            if field(&s).state.items.casts.iter().any(|c| c.phase == "hit") {
                s.retry()?;
                assert!(field(&s).state.items.casts.is_empty());
                assert!(matches!(&field(&s).state.task, Task::Devil(s) if !s.encountered()));
                for (input, position, forward) in approach {
                    let driver = s.advance(input, false, false)?.driver;
                    assert_eq!((driver.position, driver.forward), (position, forward));
                }
                assert!(field(&s).state.items.casts.iter().any(|c| c.phase == "hit"));
                return Ok(());
            }
        }
        panic!("No reversal on the single-gate approach")
    }

    #[test]
    #[ignore = "requires P3563 CN school pack"]
    fn drive_devil_routes() -> Result<(), String> {
        for (step, kart, pass) in [
            (14, "paragonV1", true),
            (25, "paragonV1", false),
            (25, "skunaV1", true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut s = load(step, dir.path(), kart)?;
            let opening = if step == 25 { 6. } else { -1. };
            assert_eq!(s.observe(DRIVER)?.slots[0], opening);
            let mut spent = false;
            let mut starts = Vec::new();
            let mut hits = Vec::new();
            let mut result = None;
            for tick in 1..2800 {
                let o = s.observe(DRIVER)?;
                let near = o.ahead[2].unwrap_or_default()[0];
                let x = if step == 25 {
                    near + (o.ahead[3].unwrap_or_default()[0] - near) * 5. / 50.
                } else {
                    near
                };
                let inverted = field(&s).state.items.casts.iter().any(|c| c.phase == "hit");
                // Take the bends at reduced speed, then steer around the
                // obstacles on the long straight before the uphill finish.
                let (speed, tolerance, offset) = match (step, pass, o.section) {
                    (14, _, _) => (f32::INFINITY, 5., 0.),
                    (25, false, 0..=18) => (160., 3.3, 0.),
                    (25, false, _) => (f32::INFINITY, 3.3, 0.),
                    (_, _, 0..=4) => (184., 1.8, 0.),
                    (_, _, 5..=12) => (156., 1.8, 0.),
                    (_, _, 13..=15) => (178., 1.8, 0.),
                    (_, _, 16..=21) => (f32::INFINITY, 1.5, -4.),
                    (_, _, 22..=24) => (f32::INFINITY, 1.5, -2.),
                    (_, _, 25..=31) => (f32::INFINITY, 1.5, -6.),
                    _ => (f32::INFINITY, 1.5, 0.),
                };
                let steer = if inverted { -(x + offset) } else { x + offset };
                let action = Action {
                    forward: tick >= 186 && o.speed_kmh < speed,
                    brake: o.speed_kmh > speed + 4.,
                    boost: !spent && step == 25 && o.section >= 21 && tick > 400 && tick % 8 == 0,
                    left: steer > tolerance,
                    right: steer < -tolerance,
                    ..Default::default()
                };
                let f = s.advance(action, false, false)?;
                let field = field(&s);
                let now = f.driver.time_ms as u32;
                if step == 25 && !spent && f.driver.slots[0] < 0. {
                    assert!(action.boost);
                    assert_ne!(f.driver.booster_state, 0);
                    spent = true;
                }
                for c in &field.state.items.casts {
                    if c.item != Item::Devil {
                        continue;
                    }
                    if c.start == now {
                        starts.push(now);
                        assert_eq!(c.phase, "pre");
                        assert_eq!(c.end, now + 1000);
                        assert!(matches!(&field.state.task, Task::Devil(s) if s.encountered()));
                        assert_eq!(f.verdict, None);
                        // Even the first encounter suffices at a timely goal.
                        let at_limit = crate::RolloutFrame {
                            finish_ms: Some(field.limit.into()),
                            ..f.driver
                        };
                        assert_eq!(
                            field.state.verdict(&at_limit, field.limit, false, false)?,
                            Some(Verdict {
                                passed: true,
                                elapsed_ms: field.limit
                            })
                        );
                    }
                    if now >= c.start + 1000 {
                        assert_eq!(
                            (c.phase, c.impact, c.end),
                            ("hit", c.start + 1000, c.start + 4000)
                        );
                        if hits.last() != Some(&c.start) {
                            hits.push(c.start);
                        }
                    }
                }
                for &start in &starts {
                    let stage = field
                        .state
                        .items
                        .casts
                        .iter()
                        .find(|c| c.start == start && c.item == Item::Devil);
                    let expected = match now - start {
                        0..1000 => Some("pre"),
                        1000..4000 => Some("hit"),
                        _ => None,
                    };
                    assert_eq!(stage.map(|c| c.phase), expected);
                }
                if let Some(v) = f.verdict {
                    assert_eq!(f.driver.finish_ms.is_some(), pass);
                    assert_eq!(v.elapsed_ms <= field.limit, pass);
                    eprintln!(
                        "step={step} kart={kart} finish={:?} {v:?}",
                        f.driver.finish_ms
                    );
                    result = Some(v.passed);
                    break;
                }
            }
            assert_eq!(starts.len(), if step == 14 { 1 } else { 3 });
            assert_eq!(hits, starts);
            assert_eq!(spent, step == 25);
            assert_eq!(result, Some(pass));
            assert_eq!(s.verdict().map(|v| v.passed), result);
            assert_eq!(
                Progress::read(dir.path())
                    .unwrap()
                    .completion_ms(s.course())
                    .is_some(),
                pass
            );
            s.retry()?;
            assert!(field(&s).state.items.casts.is_empty());
            assert!(matches!(&field(&s).state.task, Task::Devil(s) if !s.encountered()));
            assert_eq!(s.observe(DRIVER)?.slots[0], opening);
        }
        Ok(())
    }

    // Sample a copy of the actual gate cast at exact millisecond boundaries.
    // The driving tests below never insert a cast or alter the grid clock.
    fn check_classic_clock(f: &Field, driver: &crate::RolloutFrame) -> Result<(), String> {
        let car = Racer {
            slot: 0,
            team: None,
            pos: driver.position,
            anchor: kart_pose(driver.position, driver.right, driver.forward, driver.up),
            distance: driver.continuous_distance,
            finish_ms: None,
            active: true,
            pressed: false,
            booster_ready: false,
            held: false,
            cancel: false,
            parameters: f.parameters,
            balloon: None,
        };
        let mut items = f.state.items.clone();
        let start = items.casts[0].start;
        let field = [car];
        for offset in [999, 1000, 1001, 5999, 6000, 6001] {
            let now = start + offset;
            let effects = items.tick(&f.bank.rules, &field, now, items.step + 1, 0, |_, _| {
                Err("unexpected route query")
            })?;
            let phase = match offset {
                0..1000 => Some("pre"),
                1000..6000 => Some("hit"),
                _ => None,
            };
            assert_eq!(items.casts.first().map(|c| c.phase), phase);
            if offset == 1000 {
                assert!(matches!(effects.as_slice(), [game::Action::Impact(0)]));
                let c = &items.casts[0];
                assert_eq!((c.impact, c.end), (now, start + 6000));
                let reaction = f.bank.motion.command(c.item, c.phase, now, c.end - now);
                assert!(matches!(
                    reaction,
                    ItemReaction::Reverse { longitudinal: false, until } if until == start + 6000
                ));
            } else {
                assert!(effects.is_empty());
            }
        }
        Ok(())
    }

    fn classic_steer(s: &mut Session, tick: u32, compensate: bool) -> Result<Action, String> {
        let o = s.observe(DRIVER)?;
        let inverted = field(s).state.items.casts.iter().any(|c| c.phase == "hit");
        let x = o.ahead[2].unwrap_or_default()[0] * if compensate && inverted { -1. } else { 1. };
        Ok(Action {
            forward: tick >= 186,
            left: x > 5.,
            right: x < -5.,
            ..Default::default()
        })
    }

    #[test]
    #[ignore = "requires three classic CN school packs"]
    fn classic_devil_drives() -> Result<(), String> {
        for version in [1141, 1243, 1616] {
            let dir = tempfile::tempdir().unwrap();
            let data =
                PathBuf::from(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap());
            let mut s = Session::enter(&data, dir.path(), Id::School(10), "solid5", "bazzi")?;
            assert_eq!(s.roster().entries().len(), 1);
            let initial = s.observe(DRIVER)?.position;
            // Abandon a live reversal, then replay the same approach.
            let mut approach = Vec::new();
            for tick in 1..800 {
                let action = classic_steer(&mut s, tick, false)?;
                let d = s.advance(action, false, false)?.driver;
                approach.push((d.position, d.forward));
                if field(&s).state.items.casts.iter().any(|c| c.phase == "hit") {
                    break;
                }
            }
            assert!(field(&s).state.items.casts.iter().any(|c| c.phase == "hit"));
            for compensate in [false, true] {
                s.retry()?;
                assert_eq!(s.observe(DRIVER)?.position, initial);
                assert_eq!(
                    field(&s).state.items,
                    State::new(field(&s).task.clone(), None).items
                );
                assert!(
                    matches!(&field(&s).state.task, Task::Devil(script) if !script.encountered())
                );
                let mut start = None;
                let mut reacted = false;
                for tick in 1..1250 {
                    let action = classic_steer(&mut s, tick, compensate)?;
                    let frame = s.advance(action, false, false)?;
                    if let Some(pose) = approach.get(tick as usize - 1) {
                        assert_eq!((frame.driver.position, frame.driver.forward), *pose);
                    }
                    let f = field(&s);
                    let driver = frame.driver;
                    assert!(frame.cues.is_empty());
                    assert_eq!(driver.slots, [-1.; 3]);
                    let now = driver.time_ms as u32;
                    if let Some(gate) = f.grid.gate_events().iter().find(|g| g.pass.gate == 2) {
                        assert_eq!(gate.slot, 0);
                        assert!(start.replace(now).is_none());
                        assert_eq!(frame.verdict, None);
                        check_classic_clock(f, &driver)?;
                        let mut control = State::new(f.task.clone(), None);
                        let Task::Devil(script) = &mut control.task else {
                            unreachable!()
                        };
                        assert!(script
                            .enter(&crate::GateEvent { slot: 1, ..*gate }, &driver)
                            .is_none());
                        let goal = crate::RolloutFrame {
                            finish_ms: Some(driver.elapsed_ms),
                            ..driver
                        };
                        assert!(
                            !control
                                .verdict(&goal, f.limit, false, false)?
                                .unwrap()
                                .passed
                        );
                        let Task::Devil(mut duplicate) = f.state.task.clone() else {
                            unreachable!()
                        };
                        assert!(duplicate.enter(gate, &driver).is_none());
                    }
                    if let Some(t) = start {
                        let expected = match now - t {
                            0..1000 => Some("pre"),
                            1000..6000 => Some("hit"),
                            _ => None,
                        };
                        assert_eq!(f.state.items.casts.len(), usize::from(expected.is_some()));
                        if let Some(c) = f.state.items.casts.first() {
                            assert_eq!(
                                (c.item, c.owner, c.target, c.start),
                                (Item::Devil, 0, 0, t)
                            );
                            assert_eq!(Some(c.phase), expected);
                            if c.phase == "hit" {
                                reacted = true;
                                assert_eq!((c.impact, c.end), (t + 1000, t + 6000));
                            }
                        }
                    }
                    if let Some(v) = frame.verdict {
                        eprintln!(
                            "P{version} school=10 compensate={compensate} T={start:?} G={:?} {v:?}",
                            driver.finish_ms
                        );
                        assert_eq!(driver.finish_ms.is_some(), compensate);
                        assert_eq!(v.passed, compensate);
                        assert!(reacted);
                        if compensate {
                            for ms in [f.limit - 1, f.limit, f.limit + 1] {
                                // G is already set. Only this update's elapsed clock changes.
                                let sample = crate::RolloutFrame {
                                    elapsed_ms: ms.into(),
                                    ..driver
                                };
                                assert_eq!(
                                    f.state.verdict(&sample, f.limit, false, false)?,
                                    Some(Verdict {
                                        passed: ms <= f.limit,
                                        elapsed_ms: ms
                                    })
                                );
                            }
                            assert!(
                                !f.state
                                    .verdict(&driver, f.limit, true, false)?
                                    .unwrap()
                                    .passed
                            );
                        }
                        break;
                    }
                }
                let v = s.verdict().expect("missing devil verdict");
                assert_eq!(
                    Progress::read(dir.path())
                        .unwrap()
                        .completion_ms(s.course()),
                    compensate.then_some(v.elapsed_ms)
                );
            }
            s.retry()?;
            assert!(field(&s).state.items.casts.is_empty());
            assert!(matches!(&field(&s).state.task, Task::Devil(script) if !script.encountered()));

            // Controlled resistance, separate from both unmodified drives.
            // Blocking the effect must not undo the local gate objective.
            let Simulation::Swap(f) = &mut s.simulation else {
                unreachable!()
            };
            f.bank.rules.gear[0].pet_devil = Some(100);
            let mut blocked = false;
            for tick in 1..1250 {
                let action = classic_steer(&mut s, tick, false)?;
                let frame = s.advance(action, false, false)?;
                let effects = &field(&s).state.items;
                blocked |= effects
                    .events
                    .iter()
                    .any(|e| e.item == Item::Devil && e.outcome == game::Outcome::Blocked);
                assert!(!effects.casts.iter().any(|c| c.phase == "hit"));
                if frame.verdict.is_some() {
                    break;
                }
            }
            assert!(blocked);
            assert!(s.verdict().unwrap().passed);
        }
        Ok(())
    }

    fn exam(id: u8, dir: &Path, kart: &str) -> Result<Session, String> {
        let data = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
        Session::enter(data.as_ref(), dir, Id::Exam(id), kart, "dao")
    }

    #[test]
    #[ignore = "requires P872 and isolated ghost storage"]
    fn l1_scripted_attacks_keep_speed_start_on_retry() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut session = exam(0x41, dir.path(), "burst6")?;
        let data = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
        let mut speed = session
            .course
            .prepare(data.as_ref(), "burst6", "dao")?
            .session()?;
        let values = speed
            .engine
            .simulation_read(speed.session, 1, 0, 0, 0, 357)
            .map_err(|e| e.to_string())?;
        let expected = [267, 312, 269, 355, 356].map(|i| values[i]);
        assert_ne!(
            [expected[0], expected[1]],
            [speed.item_start.forward_accel, speed.item_start.duration_ms]
        );
        for retry in [false, true] {
            if retry {
                session.retry()?;
            }
            let Simulation::Swap(field) = &mut session.simulation else {
                unreachable!()
            };
            assert_eq!(field.grid.boost_words_fixture(0)?, expected);
        }
        Ok(())
    }

    fn exam_boundaries(
        f: &Field,
        driver: &crate::RolloutFrame,
        earned: bool,
    ) -> Result<(), String> {
        let limit = f.limit;
        for ms in [limit - 1, limit, limit + 1] {
            let sample = crate::RolloutFrame {
                elapsed_ms: ms.into(),
                finish_ms: Some(ms.into()),
                ..*driver
            };
            assert_eq!(
                f.state.verdict(&sample, limit, false, true)?,
                Some(Verdict {
                    passed: earned && ms <= limit,
                    elapsed_ms: ms
                })
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires CN exam pack"]
    fn exam_swap_requires_an_available_pair() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut s = exam(0x16, dir.path(), "practiceR4")?;
        for (spend, swap) in [(false, false), (true, true), (false, true)] {
            s.retry()?;
            assert_eq!(s.cards(), Some(5));
            assert_eq!(&s.observe(DRIVER)?.slots[..2], &[13., 5.]);
            assert_eq!(field(&s).state.previous, Action::default());
            assert!(field(&s).state.items.casts.is_empty());
            let valid = swap && !spend;
            for tick in 1..800 {
                let mut a = classic_steer(&mut s, tick, false)?;
                a.swap = tick < 200 || (swap && (240..260).contains(&tick));
                a.boost = spend && tick == 210;
                let frame = s.advance(a, false, false)?;
                assert!(frame.cues.is_empty());
                assert_eq!(frame.driver.slot_count, 2);
                assert_eq!(s.cards(), Some(if valid && tick >= 240 { 4 } else { 5 }));
                if tick == 240 {
                    let slots = &frame.driver.slots[..2];
                    if spend {
                        assert_eq!(slots, &[5., -1.]);
                    } else if swap {
                        assert_eq!(slots, &[5., 13.]);
                    } else {
                        assert_eq!(slots, &[13., 5.]);
                    }
                }
                if let Some(v) = frame.verdict {
                    eprintln!(
                        "exam 16 spend={spend} swap={swap} G={:?} {v:?}",
                        frame.driver.finish_ms
                    );
                    assert_eq!(v.passed, valid);
                    if !spend {
                        assert!(frame.driver.finish_ms.is_some());
                    }
                    exam_boundaries(field(&s), &frame.driver, valid)?;
                    break;
                }
            }
            assert_eq!(s.verdict().unwrap().passed, valid);
            assert_eq!(s.progress().completion_ms(s.course()).is_some(), valid);
        }
        s.retry()?;
        assert_eq!(s.cards(), Some(5));
        assert_eq!(&s.observe(DRIVER)?.slots[..2], &[13., 5.]);
        Ok(())
    }

    #[test]
    #[ignore = "requires CN exam pack"]
    fn exam_reversal_drives() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        for (id, kart) in [(0x21, "practiceR4"), (0x41, "burst6")] {
            let mut s = exam(id, dir.path(), kart)?;
            let l1 = id == 0x41;
            for compensate in [false, true] {
                s.retry()?;
                let f = field(&s);
                assert_eq!(f.grid.revision().simulation, 1);
                assert_eq!(f.state.previous, Action::default());
                assert!(f.state.items.casts.is_empty());
                assert!(
                    matches!(&f.state.task,Task::Devil(d) if !d.encountered() && d.cloud_pending()==l1)
                );
                exam_boundaries(f, &f.driver(), l1)?;
                let mut starts = Vec::new();
                let mut hits = Vec::new();
                let mut cloud = Vec::new();
                for tick in 1..3100 {
                    let o = s.observe(DRIVER)?;
                    let reversed = field(&s)
                        .state
                        .items
                        .casts
                        .iter()
                        .any(|c| c.item == Item::Devil && c.phase == "hit");
                    let (speed, tolerance, offset) = if l1 {
                        // Slow for the bends, then line up with the ramp.
                        let offset = match o.section {
                            16..=21 => -5.,
                            22..=24 => -3.,
                            25..=32 => -6.,
                            _ => -1.,
                        };
                        (if o.section < 16 { 155. } else { 300. }, 2., offset)
                    } else {
                        (f32::INFINITY, 5., 0.)
                    };
                    let x = (o.ahead[2].unwrap_or_default()[0] + offset)
                        * if compensate && reversed { -1. } else { 1. };
                    let a = Action {
                        forward: tick >= 186 && o.speed_kmh < speed,
                        brake: o.speed_kmh > speed + 4.,
                        left: x > tolerance,
                        right: x < -tolerance,
                        ..Default::default()
                    };
                    let frame = s.advance(a, false, false)?;
                    let f = field(&s);
                    let now = frame.driver.time_ms as u32;
                    assert!(frame.cues.is_empty());
                    for c in &f.state.items.casts {
                        if c.item == Item::Devil && c.start == now {
                            assert_eq!(c.phase, "pre");
                            starts.push(c.start);
                            check_classic_clock(f, &frame.driver)?;
                        }
                        if c.item == Item::Cloud {
                            if c.start == now {
                                assert_eq!(frame.driver.section, 25);
                                let d = game::diff(c.from, frame.driver.position).sqrt();
                                assert!((69. ..71.).contains(&d));
                            }
                            if cloud.last() != Some(&c.phase) {
                                cloud.push(c.phase);
                            }
                        }
                    }
                    for e in &f.state.items.events {
                        if e.item == Item::Devil {
                            assert_eq!(e.outcome, game::Outcome::Hit);
                            let c = f
                                .state
                                .items
                                .casts
                                .iter()
                                .find(|c| c.item == Item::Devil)
                                .unwrap();
                            assert_eq!((c.impact, c.end), (c.start + 1000, c.start + 6000));
                            hits.push(c.start);
                        }
                    }
                    if let Some(v) = frame.verdict {
                        eprintln!("exam {id:x} compensate={compensate} starts={starts:?} cloud={cloud:?} {v:?}");
                        assert_eq!(v.passed, compensate);
                        assert_eq!(frame.driver.finish_ms.is_some(), compensate);
                        assert_eq!(hits, starts);
                        assert_eq!(hits.len(), if l1 && compensate { 2 } else { 1 });
                        if l1 && compensate {
                            assert_eq!(cloud, ["hit", "set", "disappear"]);
                        } else {
                            assert!(cloud.is_empty());
                        }
                        if compensate {
                            exam_boundaries(f, &frame.driver, true)?;
                        }
                        break;
                    }
                }
                assert_eq!(s.verdict().unwrap().passed, compensate);
                assert_eq!(s.progress().completion_ms(s.course()).is_some(), compensate);
            }
            s.retry()?;
            assert!(field(&s).state.items.casts.is_empty());
            assert!(
                matches!(&field(&s).state.task,Task::Devil(d) if !d.encountered() && d.cloud_pending()==l1)
            );
        }
        Ok(())
    }
}
