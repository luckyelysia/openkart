//! Local lessons. The caller supplies a private directory per rider.
//! The grid owns simulation, lap crossings and time. No room mode is registered.
mod catalog;
mod devil;
mod items;
pub mod outrun;
mod progress;
pub(crate) mod ranked;
mod school_cubes;
mod school_items;
mod swap;
mod targets;
use crate::{
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    host::TimedInputEdge,
    item_media::kart_pose,
    item_motion::MotionBank,
    session::{Action, Observation, DISTANCES},
    InputEdge, PreparedRace, RaceCheckpoint, RaceOptions, Region, WorldSession,
};
pub use catalog::{list, Course, Id, Kind, Tutorial};
use openkart_race_engine::{GridCheckpoint, StaticGrid};
use openkart_rules::lesson::{
    course::{CourseDecision, CourseFrame},
    items::Exercise,
    Lesson, LessonAction, LessonObservation, LessonProfile, LicenseObjective,
    LicenseObjectiveObservation,
};
use openkart_rules::race_items::{
    Action as ItemAction, Cast, Item, ItemParameters, ItemState, Racer,
};
use openkart_simulation::race_driver::ItemReaction;
pub use progress::{Progress, ProgressSource, ProgressStore};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub passed: bool,
    pub elapsed_ms: u32,
}

#[derive(Default)]
struct Attempt {
    driving: Option<Lesson>,
    drive_camera: bool,
    locked: bool,
    previous: Action,
    hint: Option<&'static str>,
    hint_section: Option<(u32, f64)>,
    changed: bool,
    booster_used: bool,
    result: Option<Verdict>,
}

impl Attempt {
    fn new(course: &Course) -> Self {
        let driving = (course.kind == Kind::Driving).then(|| {
            Lesson::new(match course.key {
                Id::Exam(_) | Id::School(0) => LessonProfile::Classic,
                Id::School(_) => LessonProfile::P3563,
            })
        });
        Self {
            locked: driving.is_some(),
            driving,
            ..Default::default()
        }
    }

    fn update(
        &mut self,
        course: &Course,
        sample: &crate::RolloutFrame,
        driver: LessonObservation,
    ) -> Result<Vec<LessonAction>, String> {
        // Both modern schools score the current stage tick and completed
        // route count. The race's interpolated line time is independent.
        let (now, complete) = if course.p3563_driving() {
            // Skipping the intro countdown does not move the scoring origin.
            ((sample.time_ms - 7000.).max(0.), false)
        } else if course.p2626 || course.p3563_school() {
            (sample.elapsed_ms, sample.lap > course.laps)
        } else {
            (
                sample.finish_ms.unwrap_or(sample.elapsed_ms),
                sample.finish_ms.is_some(),
            )
        };
        let frame = CourseFrame {
            left_course: driver.left_course,
            has_lesson: self.driving.is_some(),
            now_ms: now as u32,
            limit_ms: course.limit_ms.unwrap_or_default().into(),
            checkpoint_complete: complete,
            ..Default::default()
        };
        let objective = match course.kind {
            Kind::Driving | Kind::Timed => None,
            Kind::ChangeItem => Some(LicenseObjective::item_change()),
            Kind::SpeedBoosterUse => Some(LicenseObjective::speed_booster_use()),
            _ => return Err("Missing lesson simulation".into()),
        };
        let mut cues = Vec::new();
        // The P2626 gate is judged before this update's item input.
        // Only an accepted use on an earlier racing tick can satisfy it.
        let speed_booster_used = if course.p2626 && course.kind == Kind::SpeedBoosterUse {
            let prior = self.booster_used;
            self.booster_used |= sample.phase == 2 && sample.result_booster_count > 0;
            prior
        } else {
            sample.result_booster_count > 0
        };
        match frame.decide(
            objective.as_ref(),
            LicenseObjectiveObservation {
                item_changed: self.changed,
                speed_booster_used,
                ..Default::default()
            },
        )? {
            CourseDecision::Continue => {}
            CourseDecision::Finish { passed, elapsed_ms } => {
                self.result = Some(Verdict { passed, elapsed_ms })
            }
            CourseDecision::AdvanceLesson { elapsed_ms } => {
                let lesson = self.driving.as_mut().ok_or("Missing driving lesson")?;
                // P3563 runner zero enters its script without waiting for GO.
                // The prompts run from entry, independent of the scoring origin.
                let script_ms = if course.p3563_driving() {
                    sample.time_ms as u32
                } else {
                    elapsed_ms
                };
                cues = lesson.advance(script_ms, &driver);
                for cue in &cues {
                    match cue {
                        LessonAction::DriveCamera => self.drive_camera = true,
                        LessonAction::SetMotionLock { locked } => self.locked = *locked,
                        LessonAction::ObjectiveComplete => {
                            self.result = Some(Verdict {
                                passed: true,
                                elapsed_ms,
                            })
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(cues)
    }
}

enum Simulation {
    Solo {
        world: Box<WorldSession>,
        initial: Box<RaceCheckpoint>,
        opponent: Option<Box<outrun::Attempt>>,
    },
    Items(Box<items::Field>),
    SchoolItems(Box<school_items::Field>),
    Swap(Box<swap::Field>),
    Targets(Box<targets::Field>),
    Ranked(Box<ranked::Field>),
}

pub struct Session {
    hints: Vec<Option<&'static str>>,
    course: Course,
    simulation: Simulation,
    attempt: Attempt,
    store: Box<dyn ProgressStore>,
    progress: Progress,
}

pub struct Frame {
    pub driver: openkart_race_engine::RolloutFrame,
    pub cues: Vec<LessonAction>,
    pub verdict: Option<Verdict>,
}

const DRIVER: ParticipantId = ParticipantId(1);

fn driver_roster() -> Result<Roster, &'static str> {
    driver_roster_at(0)
}

fn driver_roster_at(slot: u8) -> Result<Roster, &'static str> {
    Roster::new(
        RaceId(1),
        vec![Entry {
            participant: DRIVER,
            vehicle: VehicleId(1),
            slot,
        }],
    )
}

enum GridMode {
    Static,
    Dynamic,
}

impl GridMode {
    fn initial_scene(&self, session: &crate::HeadlessSession) -> Option<(u32, [f64; 36])> {
        if !matches!(self, Self::Dynamic)
            || !session.step_track_scene
            || session.track_scene_nodes == 0
        {
            return None;
        }
        let packet = crate::host::session::track_scene_packet(
            session.track_scene_nodes,
            0.,
            session.last.position,
        );
        Some((session.track_scene, packet))
    }
}

// Keep all throttle edges, even a press and release in one step. The
// other controls still use the lesson's held state and item tap policy.
fn timed_controls(
    forward: &[TimedInputEdge],
    changes: &[InputEdge],
    now: f64,
) -> Vec<TimedInputEdge> {
    forward
        .iter()
        .copied()
        .chain(
            changes
                .iter()
                .filter(|e| e.action != crate::action::FORWARD)
                .map(|e| TimedInputEdge {
                    action: e.action,
                    down: e.down,
                    event_at_ms: now,
                }),
        )
        .collect()
}

fn driving_input(
    race: RaceId,
    participant: ParticipantId,
    step: u64,
    action: Action,
    changes: &[InputEdge],
    timed: &[TimedInputEdge],
) -> Result<StepInput, &'static str> {
    if participant == DRIVER && !timed.is_empty() {
        let edges = timed_controls(timed, changes, step as f64 * f64::from(crate::TICK_MS));
        StepInput::from_timed_edges(race, participant, step, action, &edges)
    } else {
        StepInput::from_edges(race, participant, step, step, action, changes)
    }
}

// The grid latches key edges even when the lesson has ended before the line.
// Release only the local driver's controls, without advancing the item resolver.
#[cfg(feature = "desktop")]
fn coast_grid(
    grid: &mut StaticGrid,
    roster: &Roster,
    previous: &mut Action,
    item_keys: bool,
) -> Result<(), String> {
    let step = u64::from(grid.revision().simulation);
    let mut edges = [InputEdge::default(); 8];
    let neutral = Action::default();
    let input = driving_input(
        roster.race(),
        DRIVER,
        step,
        neutral,
        neutral.edges(*previous, &mut edges),
        &[],
    )?;
    let mut frame = input.frame().clone();
    if item_keys {
        frame
            .edges
            .retain(|e| !crate::action::uses_item(e.action as u32));
    }
    let mut passive = frame.clone();
    passive.edges.clear();
    let local = roster.index(roster.race(), DRIVER)?;
    grid.advance((0..grid.frames().len()).map(|i| if i == local { &frame } else { &passive }))?;
    *previous = neutral;
    Ok(())
}

// Both single-driver grids need one committed countdown pose for retry.
fn initial_input(roster: &Roster) -> Result<StepInput, &'static str> {
    StepInput::from_edges(roster.race(), DRIVER, 0, 0, Action::default(), &[])
}

fn prime_grid(
    session: crate::HeadlessSession,
    mode: GridMode,
    item_start: bool,
    roster: &Roster,
    motion: &mut MotionBank,
) -> Result<(StaticGrid, GridCheckpoint), String> {
    let scene = mode.initial_scene(&session);
    let mut grid = session
        .engine
        .into_course_grid(session.session, session.race, &[], &[0], scene)
        .map_err(|e| e.to_string())?;
    if item_start {
        grid.configure_item_start(session.item_start)?;
    }
    motion.install(&mut grid)?;
    let neutral = initial_input(roster)?;
    grid.advance(std::iter::once(neutral.frame()))?;
    let initial = grid.checkpoint()?;
    Ok((grid, initial))
}

impl Simulation {
    fn solo(race: &mut PreparedRace, opponent: Option<outrun::OutRun>) -> Result<Self, String> {
        // The scene also reserves the recording's start slot. The projected
        // driver must use the same free slot on the very first tick and on retry.
        let attempt = opponent
            .as_ref()
            .map(|run| run.start().map(Box::new))
            .transpose()?;
        if let Some(run) = opponent {
            race.0.ghost = crate::host::ghost::status_for_playback("outrun".into(), run.playback());
            race.0.ghost_playback = Some(run.into_playback());
        }
        let slot = race.0.start_slot();
        let mut world = race.world_session(
            driver_roster_at(slot)?,
            Policy {
                ahead: 0,
                hold_steps: 1,
            },
            None,
        )?;
        world.bind_school_resources(race)?;
        world.advance(&[initial_input(world.roster())?])?;
        let initial = world.checkpoint()?;
        Ok(Self::Solo {
            world: Box::new(world),
            initial: Box::new(initial),
            opponent: attempt,
        })
    }

    fn retry(&mut self) -> Result<(), String> {
        match self {
            Self::Solo {
                world,
                initial,
                opponent,
            } => {
                world.restore(initial)?;
                if let Some(run) = opponent {
                    run.retry()?;
                }
                Ok(())
            }
            Self::Items(field) => field.retry(),
            Self::SchoolItems(field) => field.retry(),
            Self::Swap(field) => field.retry(),
            Self::Targets(field) => field.retry(),
            Self::Ranked(field) => field.retry(),
        }
    }
}

fn driver_racer(f: &crate::RolloutFrame, parameters: ItemParameters) -> Racer {
    Racer {
        slot: 0,
        team: None,
        pos: f.position,
        anchor: kart_pose(f.position, f.right, f.forward, f.up),
        distance: f.continuous_distance,
        finish_ms: f.finish_ms,
        active: false,
        pressed: false,
        booster_ready: f.item_booster_ready,
        held: false,
        cancel: false,
        parameters,
        balloon: None,
    }
}

fn impact(motion: &MotionBank, cast: &Cast, now: u32) -> (usize, ItemReaction) {
    (
        cast.target,
        motion.command(cast.item, cast.phase, now, cast.end.saturating_sub(now)),
    )
}

// Reset roads and low falls request recovery. Only the committed primary
// retirement surface ends a modern school attempt. Keep the coarse contact
// latch for earlier packs and license exams.
fn course_retirement(driver: &crate::RolloutFrame, modern_school: bool) -> bool {
    if modern_school {
        driver.retire_contact == Some(true)
    } else {
        driver.left_course
    }
}

// Stationary actors can receive hits, but only the driver has a grid body.
fn driver_reactions(
    actions: Vec<ItemAction>,
    items: &ItemState,
    motion: &MotionBank,
    now: u32,
    missing: &'static str,
    mut other: impl FnMut(ItemAction) -> Result<ItemReaction, &'static str>,
) -> Result<Vec<(usize, ItemReaction)>, &'static str> {
    let mut reactions = Vec::new();
    for action in actions {
        if let ItemAction::Impact(index) = action {
            let cast = items.casts.get(index).ok_or(missing)?;
            if cast.target == 0 {
                reactions.push(impact(motion, cast, now));
            }
        } else {
            reactions.push((0, other(action)?));
        }
    }
    Ok(reactions)
}

fn item_driver(
    mut driver: crate::RolloutFrame,
    capacity: usize,
    items: &ItemState,
    reserve: Option<Item>,
) -> crate::RolloutFrame {
    driver.slot_count = capacity as u32;
    (driver.slots, driver.slot_disabled) = items.presentation().slots[0];
    if let Some(item) = reserve {
        driver.slots[1] = item.slot_id().into();
        driver.slot_disabled[1] = driver.slot_disabled[0];
    }
    driver
}

fn observe_driver(
    roster: &Roster,
    participant: ParticipantId,
    driver: crate::RolloutFrame,
    grid: &mut StaticGrid,
) -> Result<Observation, String> {
    let index = roster.index(roster.race(), participant)?;
    Ok(Observation::project(
        &driver,
        grid.sample_ahead(index, DISTANCES)?,
    ))
}

pub(crate) fn action_name(surface: &str) -> Option<&'static str> {
    // Track admission asks for a registered consumer. Item tags only dispatch
    // to the course script. They must never be displayed as driving prompts.
    item_tag(surface).or_else(|| driving_hint(surface))
}

fn item_tag(surface: &str) -> Option<&'static str> {
    match surface {
        "event:waterbomb" => Some("waterbomb"),
        "event:waterfly" => Some("waterfly"),
        "event:swaterbomb" => Some("swaterbomb"),
        "event:ufo" => Some("ufo"),
        _ => devil::tag(surface),
    }
}

fn driving_hint(surface: &str) -> Option<&'static str> {
    Some(match surface.strip_prefix("event:")? {
        "turnLeft" => "\u{c88c}\u{d68c}\u{c804}",
        "turnRight" => "\u{c6b0}\u{d68c}\u{c804}",
        "slow" | "slowRight" => "\u{c2ac}\u{b85c}\u{c6b0}",
        "driftLeft" => "\u{c88c}\u{b4dc}\u{b9ac}\u{d504}\u{d2b8}",
        "driftRight" => "\u{c6b0}\u{b4dc}\u{b9ac}\u{d504}\u{d2b8}",
        "booster" => "\u{bd80}\u{c2a4}\u{d130}\u{c544}\u{c774}\u{cf58}",
        _ => return None,
    })
}

impl Course {
    /// Some older catalogs implement in-race goals only.
    pub fn saves_progress(&self) -> bool {
        !self.p2626
    }

    pub(crate) fn p3563_school(&self) -> bool {
        !self.p2626 && self.legacy_pack.is_none() && matches!(self.key, Id::School(_))
    }

    // Modern item, card and target drills keep the speed launch.
    // Ranked and scripted reversal sessions select their own policies.
    fn uses_item_start(&self) -> bool {
        !self.p3563_school()
    }

    pub(crate) fn p3563_driving(&self) -> bool {
        self.p3563_school() && self.kind == Kind::Driving
    }

    fn p3563_speed_lesson(&self) -> bool {
        self.p3563_school() && matches!(self.kind, Kind::Timed | Kind::SpeedBoosterUse)
    }

    fn hint(&self, surface: &str) -> Option<&'static str> {
        if !self.p2626 && !self.p3563_speed_lesson() {
            return driving_hint(surface);
        }
        // These courses share scene keys. Registration alone (e.g. slowRight)
        // does not imply a corresponding scene on the route.
        match surface {
            "event:turnLeft" | "event:turnRight" | "event:slow" => driving_hint(surface),
            "event:driftLeft" => Some("\u{c88c}\u{b4dc}\u{b9bd}"),
            "event:driftRight" => Some("\u{c6b0}\u{b4dc}\u{b9bd}"),
            "event:booster" => Some("\u{c544}\u{c774}\u{d15c}"),
            _ => None,
        }
    }

    pub(crate) fn prepare(
        &self,
        data: &Path,
        kart: &str,
        character: &str,
    ) -> Result<PreparedRace, String> {
        let mut options = RaceOptions::new(self.laps);
        if let Some(speed) = self.speed {
            options.speed = speed;
        } else if let Id::Exam(id) = self.key {
            use crate::SpeedGrade;
            options.speed = match id >> 4 {
                0 => SpeedGrade::Rookie,
                1 => SpeedGrade::Beginner,
                2 => SpeedGrade::L3,
                3 => SpeedGrade::L2,
                4 => SpeedGrade::L1,
                _ => return Err("Unknown exam speed group".into()),
            };
        }
        let mut race = PreparedRace::load(data, &self.track, kart, character, options, Region::Cn)?;
        if let crate::RaceSource::Legacy(pack) = &mut race.0.source {
            // The practice model has no shop row. Keep the course identity
            // for both inventory and driving, without retagging a CLI override.
            if self.school_kart.as_deref() == Some(kart) {
                if let Some(id) = self.school_kart_id {
                    race.0.loadout.kart_item_id = Some(id);
                    pack.kart_identity = Some((id, kart.to_owned()));
                }
            }
            let preparation = pack
                .preparation
                .as_mut()
                .ok_or("Missing lesson preparation")?;
            preparation.lesson_hints = true;
            // The speed stage owns the inventory. Its introductory script
            // has slots but skips the full-gauge award.
            if self.p3563_driving() || self.p3563_speed_lesson() {
                preparation.school_speed_inventory = Some((
                    self.school_item_slots.unwrap_or(2),
                    self.p3563_speed_lesson(),
                ));
            }
            preparation.ranked_lesson = self.kind == Kind::Ranked;
        }
        Ok(race)
    }
}

impl Session {
    pub fn enter(
        data: &Path,
        directory: &Path,
        key: Id,
        kart: &str,
        character: &str,
    ) -> Result<Self, String> {
        Self::prepare_session(data, directory, key, kart, character).map(|(session, _)| session)
    }

    // Keep the prepared assets for the desktop. Both the grid and the scene
    // consume this selection, including the identical school recording.
    pub(crate) fn prepare_session(
        data: &Path,
        source: impl Into<ProgressSource>,
        key: Id,
        kart: &str,
        character: &str,
    ) -> Result<(Self, Option<PreparedRace>), String> {
        let (courses, opponent) = catalog::load(data, Some(key))?;
        let course = courses
            .into_iter()
            .find(|c| c.key == key)
            .ok_or("Unknown course for this pack")?;
        if course.kind == Kind::Unsupported {
            return Err("Unsupported course objective".into());
        }
        let store = source.into().0;
        let progress = if course.p2626 {
            Progress::default()
        } else {
            store.load()?
        };
        let mut race = course.prepare(data, kart, character)?;
        let start = |course: Course, simulation, hints| Self {
            hints,
            attempt: Attempt::new(&course),
            course,
            simulation,
            store,
            progress,
        };
        if course.kind == Kind::Ranked {
            let ranked = Simulation::Ranked(Box::new(ranked::Field::load(race, data, &course)?));
            return Ok((start(course, ranked, Vec::new()), None));
        }
        let school_items = match course.kind {
            Kind::Swap | Kind::ChangeItem => course.p2626 || course.p3563_school(),
            Kind::Devil | Kind::Items(Exercise::Pickup | Exercise::Shield) => course.p2626,
            _ => false,
        };
        let simulation = match course.kind {
            _ if school_items => Simulation::SchoolItems(Box::new(school_items::Field::load(
                &mut race, data, &course,
            )?)),
            Kind::Items(exercise) => Simulation::Items(Box::new(items::Field::load(
                &mut race, data, &course, exercise,
            )?)),
            Kind::Swap | Kind::Devil => {
                Simulation::Swap(Box::new(swap::Field::load(&mut race, data, &course)?))
            }
            Kind::Targets => {
                Simulation::Targets(Box::new(targets::Field::load(&mut race, &course)?))
            }
            _ => Simulation::solo(&mut race, opponent)?,
        };
        let hints = if !(course.p2626 && course.kind == Kind::ChangeItem)
            && matches!(
                course.kind,
                Kind::Driving
                    | Kind::Timed
                    | Kind::SpeedBoosterUse
                    | Kind::ChangeItem
                    | Kind::Items(Exercise::Pickup)
            ) {
            race.0
                .legacy()?
                .preparation
                .as_ref()
                .and_then(|p| p.lesson_surfaces())
                .ok_or("Missing lesson route")?
                .map(|surface| {
                    if item_tag(surface).is_some() {
                        Err("Unexpected item script on a driving course")
                    } else {
                        Ok(course.hint(surface))
                    }
                })
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        Ok((start(course, simulation, hints), Some(race)))
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn route_actions(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.hints.iter().flatten().copied()
    }

    pub fn course(&self) -> &Course {
        &self.course
    }
    pub fn progress(&self) -> &Progress {
        &self.progress
    }
    pub fn verdict(&self) -> Option<Verdict> {
        self.attempt.result
    }
    /// Remaining slot swaps. Replacement cards belong to the change lesson.
    pub fn cards(&self) -> Option<u8> {
        match &self.simulation {
            Simulation::Swap(field) => field.cards(),
            Simulation::SchoolItems(field) => field.cards(),
            _ => None,
        }
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn reorder_start_ms(&self) -> Option<u32> {
        match &self.simulation {
            Simulation::SchoolItems(field) => field.reorder_start_ms(),
            _ => None,
        }
    }

    /// A used item can leave the slot empty while its card count is still visible.
    #[cfg(feature = "desktop")]
    pub(crate) fn changer_count(&self) -> Option<u8> {
        match &self.simulation {
            Simulation::SchoolItems(field) => field.changer_count(),
            _ => None,
        }
    }

    /// Single active slot and remaining replacement cards for the change lesson.
    pub fn inventory(&self) -> Option<(&'static str, u8)> {
        if let Simulation::SchoolItems(field) = &self.simulation {
            return field.inventory();
        }
        (self.course.kind == Kind::ChangeItem).then_some(if self.attempt.changed {
            ("magnet", 0)
        } else {
            ("timeBomb", 1)
        })
    }

    pub fn retry(&mut self) -> Result<(), String> {
        // Clear inputs, hints and the verdict only after the entire simulation rewinds.
        self.simulation.retry()?;
        self.attempt = Attempt::new(&self.course);
        Ok(())
    }

    /// Retry persistence without replaying a simulation step after an I/O error.
    pub fn save(&mut self) -> Result<(), String> {
        if let Some(Verdict {
            passed: true,
            elapsed_ms,
        }) = self.verdict()
        {
            self.progress = self.store.complete(&self.course, elapsed_ms)?;
        }
        Ok(())
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn load_item_media(
        &mut self,
        client: &mut crate::assets::Client<'_>,
    ) -> Result<Option<crate::item_media::ItemMedia>, String> {
        if !client.is_p3563() {
            return Ok(None);
        }
        let track = &self.course.track;
        let mut media = match &self.simulation {
            Simulation::Items(field) => field.media(client, track)?,
            Simulation::Ranked(field) => field.items.bank.lesson_media(client, track)?,
            Simulation::SchoolItems(field)
                if matches!(self.course.kind, Kind::Swap | Kind::ChangeItem) =>
            {
                let mut media = field.bank.lesson_media(client, track)?;
                targets::mount_magnet(client, track, &mut media)?;
                media
            }
            Simulation::Targets(field) => {
                let mut media = field.media(client, track)?;
                self.project_items(&mut media, &field.driver())?;
                media
            }
            _ => return Ok(None),
        };
        media.suppress_rear_warning = self.course.p3563_school();
        media.inset_driver_count = Some(self.roster().entries().len());
        Ok(Some(media))
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn project_items(
        &mut self,
        media: &mut crate::item_media::ItemMedia,
        driver: &crate::RolloutFrame,
    ) -> Result<(), String> {
        let view = match &mut self.simulation {
            Simulation::Items(field) => field.item_view(),
            Simulation::SchoolItems(field) => {
                let mut view = field.item_view();
                // The school owns the reserve slot outside the item resolver.
                view.slots[0] = (driver.slots, driver.slot_disabled);
                view
            }
            Simulation::Ranked(field) => {
                let source = &field.items.bank.media;
                media.positions.clone_from(&source.positions);
                media.poses.clone_from(&source.poses);
                source.view.clone()
            }
            Simulation::Targets(field) => field.item_view(media, driver.time_ms as u32)?,
            _ => return Ok(()),
        };
        media.positions[0] = driver.position;
        media.poses[0] = kart_pose(driver.position, driver.right, driver.forward, driver.up);
        let now = view.now;
        media.accept_view(view, now);
        Ok(())
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn display_pose(
        &mut self,
        age_ms: u32,
    ) -> Result<Option<crate::RolloutFrame>, String> {
        if age_ms > 0
            && age_ms < crate::TICK_MS
            && self.course.p3563_school()
            && self.verdict().is_none()
        {
            if let Simulation::Solo { world, .. } = &mut self.simulation {
                return world.display_pose(age_ms);
            }
        }
        Ok(None)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn projects_finish_items(&self) -> bool {
        self.course.kind != Kind::Devil
            && matches!(
                self.simulation,
                Simulation::Targets(_) | Simulation::SchoolItems(_)
            )
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn devil_view(&self) -> Option<openkart_rules::race_items::ItemView> {
        if self.course.kind != Kind::Devil {
            return None;
        }
        match &self.simulation {
            Simulation::Swap(field) => Some(field.item_view()),
            Simulation::SchoolItems(field) => Some(field.item_view()),
            _ => None,
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn lock_driver_motion(&mut self) -> Result<(), String> {
        let grid = match &mut self.simulation {
            Simulation::Solo { world, .. } => return world.set_driver_motion_lock(true),
            Simulation::Ranked(field) => return field.lock_driver_motion(),
            Simulation::Items(field) => &mut field.grid,
            Simulation::SchoolItems(field) => &mut field.grid,
            Simulation::Swap(field) => &mut field.grid,
            Simulation::Targets(field) => &mut field.grid,
        };
        Ok(grid.lock_primary_motion()?)
    }

    /// Continue the driver's motion after a verdict, even in drills without
    /// a finish line. Skip objectives, prizes and progress writes.
    #[cfg(feature = "desktop")]
    pub(crate) fn advance_finish(&mut self) -> Result<crate::RolloutFrame, String> {
        match &mut self.simulation {
            Simulation::Solo { world, .. } => {
                let step = u64::from(world.steps());
                let mut edges = [InputEdge::default(); 8];
                let neutral = Action::default();
                let input = driving_input(
                    world.roster().race(),
                    DRIVER,
                    step,
                    neutral,
                    neutral.edges(self.attempt.previous, &mut edges),
                    &[],
                )?;
                let mut driver = world.advance(&[input])?[0];
                self.attempt.previous = neutral;
                if let Some(slots) = self.course.school_item_slots {
                    driver.slot_count = slots;
                }
                Ok(driver)
            }
            Simulation::Ranked(field) => field.advance_finish(),
            Simulation::Items(field) => field.advance_finish(),
            Simulation::SchoolItems(field) => field.advance_finish(),
            Simulation::Targets(field) => field.advance_finish(),
            Simulation::Swap(field) => field.advance_finish(),
        }
    }

    /// The local grid supplies its own boundary contact on each committed frame.
    #[cfg(feature = "desktop")]
    pub(crate) fn advance_local(
        &mut self,
        action: Action,
        change_pressed: bool,
    ) -> Result<Frame, String> {
        self.advance(action, change_pressed, false)
    }

    /// Participant identities in the same order as the driving controls.
    pub fn roster(&self) -> &Roster {
        match &self.simulation {
            Simulation::Solo { world, .. } => world.roster(),
            Simulation::Items(field) => &field.roster,
            Simulation::SchoolItems(field) => &field.roster,
            Simulation::Swap(field) => &field.roster,
            Simulation::Targets(field) => &field.roster,
            Simulation::Ranked(field) => &field.roster,
        }
    }

    pub fn observe(
        &mut self,
        participant: ParticipantId,
    ) -> Result<crate::session::Observation, String> {
        match &mut self.simulation {
            Simulation::Solo { world, .. } => world.observe(participant),
            Simulation::Items(field) => field.observe(participant),
            Simulation::SchoolItems(field) => field.observe(participant),
            Simulation::Swap(field) => field.observe(participant),
            Simulation::Targets(field) => field.observe(participant),
            Simulation::Ranked(field) => field.observe(participant),
        }
    }

    /// change_pressed is the item-change edge, distinct from the slot-swap button.
    /// For OutRun, left_course reports caller withdrawal. The grid reports
    /// boundary violations separately on the committed driver frame.
    /// Other lessons treat either signal as an immediate departure.
    pub fn advance(
        &mut self,
        action: Action,
        change_pressed: bool,
        left_course: bool,
    ) -> Result<Frame, String> {
        self.advance_at(action, change_pressed, left_course, &[])
    }

    pub(crate) fn advance_at(
        &mut self,
        action: Action,
        change_pressed: bool,
        left_course: bool,
        timed: &[TimedInputEdge],
    ) -> Result<Frame, String> {
        if self.verdict().is_some() {
            return Err("Lesson finished".into());
        }
        let timed = if self.attempt.locked { &[][..] } else { timed };
        let action = if self.attempt.locked {
            Action::default()
        } else {
            action
        };
        let frame = match &mut self.simulation {
            Simulation::Items(field) => field.advance(action, left_course, timed)?,
            Simulation::SchoolItems(field) => {
                field.advance(action, change_pressed, left_course, timed)?
            }
            Simulation::Swap(field) => field.advance(action, left_course, timed)?,
            Simulation::Targets(field) => field.advance(action, left_course, timed)?,
            Simulation::Ranked(field) => field.advance(action, left_course, timed)?,
            Simulation::Solo { world, .. } => {
                let step = u64::from(world.steps());
                let mut edges = [InputEdge::default(); 8];
                let input = driving_input(
                    world.roster().race(),
                    DRIVER,
                    step,
                    action,
                    action.edges(self.attempt.previous, &mut edges),
                    timed,
                )?;
                let driver = world.advance(&[input])?[0];
                return self.accept_driver(driver, action, change_pressed, left_course);
            }
        };
        self.attempt.result = frame.verdict;
        let route_hint = frame.driver.phase >= 2 && !self.hints.is_empty();
        self.commit_frame(frame.driver, frame.cues, route_hint)
    }

    fn route_hint(&mut self, driver: &crate::RolloutFrame, cues: &mut Vec<LessonAction>) {
        let at = |section: u32| self.hints.get(section as usize).copied().flatten();
        let mut hint = at(driver.section);
        let mut crossed = false;
        if self.verdict().is_some() {
            hint = None;
        } else if self.course.p3563_speed_lesson() {
            // Forward entry and backward exit cross the same prompt boundary.
            // Committed section distance changes at gates, independent of facing.
            let current = (driver.section, driver.completed_distance);
            if let Some((previous, distance)) = self.attempt.hint_section.replace(current) {
                if previous == driver.section {
                    return;
                }
                let old = at(previous);
                crossed = old != hint;
                if driver.completed_distance < distance {
                    hint = old;
                }
            }
        }
        if hint != self.attempt.hint || (crossed && hint.is_some()) {
            self.attempt.hint = hint;
            cues.push(match hint {
                Some(name) => LessonAction::ShowAction {
                    name,
                    at_ms: driver.time_ms as u32,
                },
                None => LessonAction::ClearActions,
            });
        }
    }

    fn accept_driver(
        &mut self,
        driver: crate::RolloutFrame,
        action: Action,
        change_pressed: bool,
        left_course: bool,
    ) -> Result<Frame, String> {
        let boundary = course_retirement(&driver, self.course.p3563_school());
        self.attempt.previous = action;
        if let Simulation::Solo {
            opponent: Some(run),
            ..
        } = &mut self.simulation
        {
            // The replay judge also checks the grid's own boundary and terminal phase.
            run.advance(&driver, left_course)?;
            self.attempt.result = run.verdict();
        } else if self.course.p3563_driving() || driver.phase >= 2 || boundary || left_course {
            if driver.phase == 2 && change_pressed && self.course.kind == Kind::ChangeItem {
                self.attempt.changed = true;
            }
            let speed = driver
                .velocity
                .iter()
                .zip(driver.forward)
                .map(|(v, f)| v * f)
                .sum();
            let obs = LessonObservation::from_driver(
                boundary || left_course,
                action.forward,
                action.brake,
                speed,
                f64::from(action.left as u8) - f64::from(action.right as u8),
            );
            let was_locked = self.attempt.locked;
            let cues = self.attempt.update(&self.course, &driver, obs)?;
            // Neutral input alone lets the kart coast between exercises.
            if was_locked != self.attempt.locked {
                if let Simulation::Solo { world, .. } = &mut self.simulation {
                    world.set_driver_motion_lock(self.attempt.locked)?;
                }
            }
            return self.commit_frame(driver, cues, self.course.kind != Kind::Driving);
        }
        self.commit_frame(driver, Vec::new(), false)
    }

    fn commit_frame(
        &mut self,
        mut driver: crate::RolloutFrame,
        mut cues: Vec<LessonAction>,
        route_hint: bool,
    ) -> Result<Frame, String> {
        if self.course.p3563_driving() {
            // The introductory lesson owns the camera until its first
            // prompt. Suppress the grid's shared 3-2-1 and GO.
            driver.countdown_start_ms = None;
            driver.countdown_step = 0;
            driver.camera_mode = u32::from(self.attempt.drive_camera);
        }
        if matches!(self.simulation, Simulation::Solo { .. }) {
            if let Some(slots) = self.course.school_item_slots {
                driver.slot_count = slots;
            }
        }
        if self.course.wrong_way_off {
            driver.wrong_way = false;
        }
        if route_hint {
            self.route_hint(&driver, &mut cues);
        }
        self.save()?;
        Ok(Frame {
            driver,
            cues,
            verdict: self.verdict(),
        })
    }
}

#[cfg(test)]
mod tests;

#[test]
fn only_dynamic_grids_seed_an_active_scene_at_spawn() {
    let spawn = [4., 5., 6.];
    let mut session = crate::HeadlessSession::new(
        crate::HeadlessRaceHost::new(),
        1,
        2,
        1,
        spawn,
        3,
        7,
        true,
        Vec::new(),
    );
    assert_eq!(GridMode::Static.initial_scene(&session), None);
    assert_eq!(
        GridMode::Dynamic.initial_scene(&session),
        Some((3, crate::host::session::track_scene_packet(7, 0., spawn)))
    );
    session.step_track_scene = false;
    assert_eq!(GridMode::Dynamic.initial_scene(&session), None);
    session.step_track_scene = true;
    session.track_scene_nodes = 0;
    assert_eq!(GridMode::Dynamic.initial_scene(&session), None);
}

#[cfg(unix)]
#[test]
fn single_driver_retry_replays_the_first_input_after_one_countdown_frame() -> Result<(), String> {
    let (_dir, path) = crate::world_session::content::fixture();
    let mut race = PreparedRace::load_content(&path, "ring", "box", "pilot", None)?;
    let roster = driver_roster()?;
    let (mut grid, initial) = prime_grid(
        race.session_for_grid(0, &mut [])?,
        GridMode::Static,
        false,
        &roster,
        &mut MotionBank::default(),
    )?;
    let mut solo = Simulation::solo(&mut race, None)?;
    let forward = Action {
        forward: true,
        ..Default::default()
    };
    let edges = &mut [InputEdge::default(); 8];
    let press = forward.edges(Action::default(), edges);
    let input = StepInput::from_edges(roster.race(), DRIVER, 1, 1, forward, press)?;
    for _ in 0..2 {
        let Simulation::Solo { world, .. } = &mut solo else {
            unreachable!()
        };
        assert_eq!(world.steps(), 1);
        assert_eq!(grid.revision().simulation, 1);
        grid.advance(std::iter::once(input.frame()))?;
        assert_eq!(world.advance(std::slice::from_ref(&input))?, grid.frames());
        grid.restore(&initial)?;
        solo.retry()?;
    }
    Ok(())
}
