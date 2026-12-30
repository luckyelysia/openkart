//! A lesson owns one fixed-step grid. Scripted attacks enter its ordinary item
//! resolver, which applies reactions to the same drivers that crossed the gates.
use super::*;
use crate::{
    assets::Client,
    item_media::{kart_pose, Purpose, RaceItems},
    item_tables::ItemTables,
    session::{Observation, DISTANCES},
};
use openkart_race_engine::{GridCheckpoint, StaticGrid};
use openkart_rules::{
    item_presentation::ItemFlightState,
    lesson::items::{Attack, Rider, Script},
    race_items::{self as game, Cast, Draws, Item, ItemParameters, ItemState, Racer},
};
use openkart_simulation::race_driver::ItemReaction;

pub(super) struct Field {
    pub(super) grid: StaticGrid,
    initial: GridCheckpoint,
    pub(super) roster: Roster,
    exercise: Exercise,
    limit: u32,
    exam: bool,
    school_laps: Option<u32>,
    bank: RaceItems,
    parameters: ItemParameters,
    route: Vec<Option<&'static str>>,
    launcher: [f64; 16],
    stage_actor: Option<Racer>,
    wave: Vec<[f64; 3]>,
    state: State,
}

struct State {
    script: Script,
    items: ItemState,
    previous: [Action; 4],
    serial: u64,
}

impl State {
    fn new(exercise: Exercise, roster: &Roster, cubes: usize, stage_actor: bool) -> Self {
        let ids = roster
            .entries()
            .iter()
            .map(|e| e.vehicle.0)
            .chain(stage_actor.then_some(0));
        let mut items = ItemState::for_grid(ids, cubes, 0);
        items.cars[0].slot = match exercise {
            Exercise::Shield => Some(Item::Shield),
            Exercise::Booster => Some(Item::Booster),
            _ => None,
        };
        Self {
            items,
            script: Script::new(exercise),
            previous: Default::default(),
            serial: 0,
        }
    }
}

fn check_route<'a>(
    exercise: Exercise,
    legacy: bool,
    surfaces: impl Iterator<Item = &'a str>,
) -> Result<Vec<Option<&'static str>>, String> {
    let route: Vec<_> = surfaces
        .enumerate()
        .map(|(i, surface)| {
            if exercise == Exercise::Pickup && !legacy && i == 3 {
                // This is a driving hint, never a cube grant.
                return (surface == "event:booster")
                    .then_some(None)
                    .ok_or("Missing booster hint");
            }
            if surface.is_empty() {
                return Ok(None);
            }
            item_tag(surface)
                .map(Some)
                .ok_or("Unknown item lesson surface")
        })
        .collect::<Result<_, _>>()?;
    // These linear courses number their gates in section order.
    let sections = match exercise {
        Exercise::Pickup if !legacy => 6,
        Exercise::Pickup | Exercise::Shield => 5,
        Exercise::Booster => 2,
        Exercise::Escape => 10,
        Exercise::Team => 18,
    };
    let events = route
        .iter()
        .enumerate()
        .filter_map(|(i, tag)| Some((i as u32, (*tag)?)));
    if route.len() != sections || events.ne(exercise.route().iter().copied()) {
        return Err("Unexpected item lesson route".into());
    }
    Ok(route)
}

pub(super) fn attack_deadlines(
    start: u32,
    use_ms: u32,
    affect_ms: u32,
) -> Result<(u32, u32), &'static str> {
    let impact = start
        .checked_add(use_ms)
        .ok_or("Item phase deadline overflow")?;
    let end = impact
        .checked_add(affect_ms)
        .ok_or("Item phase deadline overflow")?;
    Ok((impact, end))
}

fn rider(roster: &Roster, index: usize) -> Result<Rider, &'static str> {
    let entry = roster.entries().get(index).ok_or("Unknown lesson rider")?;
    if entry.participant == DRIVER {
        return Ok(Rider::Local);
    }
    let teams = roster.teams().ok_or("Missing lesson teams")?;
    let local = roster.index(roster.race(), DRIVER)?;
    Ok(if teams[local] == teams[index] {
        Rider::Partner
    } else {
        Rider::Rival
    })
}

impl Field {
    #[cfg(feature = "desktop")]
    pub(super) fn media(
        &self,
        client: &mut Client<'_>,
        track: &str,
    ) -> Result<crate::item_media::ItemMedia, String> {
        let mut media = self.bank.lesson_media(client, track)?;
        if let Some(actor) = &self.stage_actor {
            // Like a fixed target, the invisible launcher is neither a racer
            // nor a rear-view opponent. Keep its own pose for attached effects.
            media.positions[1] = actor.pos;
            media.poses[1] = actor.anchor;
        }
        Ok(media)
    }

    #[cfg(feature = "desktop")]
    pub(super) fn item_view(&self) -> game::ItemView {
        self.state.items.presentation()
    }

    pub(super) fn load(
        race: &mut PreparedRace,
        data: &Path,
        course: &Course,
        exercise: Exercise,
    ) -> Result<Self, String> {
        let team = exercise == Exercise::Team;
        let exam = matches!(course.key, Id::Exam(_));
        let count = if team { 4 } else { 1 };
        let entries = (0..count)
            .map(|slot| Entry {
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
                slot,
            })
            .collect();
        let mut roster = Roster::new(RaceId(1), entries)?;
        if team {
            roster = roster.with_teams(vec![1, 1, 2, 2])?;
        }
        let mut extra: Vec<_> = (1..count).map(|slot| (slot, [0.; 3])).collect();
        let session = race.session_for_grid(0, &mut extra)?;
        let surfaces = race
            .0
            .legacy()?
            .preparation
            .as_ref()
            .and_then(|p| p.lesson_surfaces())
            .ok_or("Missing item lesson route")?;
        let route = check_route(exercise, course.legacy_pack.is_some() || exam, surfaces)?;
        let escape_exam = exam && exercise == Exercise::Escape;
        let mut parameters = session.item_parameters?;
        if matches!(
            exercise,
            Exercise::Pickup | Exercise::Booster | Exercise::Shield
        ) {
            parameters.capacity = 1;
        } else if escape_exam {
            parameters.capacity = 2;
        }
        let mut grid = session
            .engine
            .into_static_grid(
                session.session,
                session.race,
                &extra.into_iter().map(|(_, p)| p).collect::<Vec<_>>(),
            )
            .map_err(|e| e.to_string())?;
        if course.uses_item_start() {
            grid.configure_item_start(session.item_start)?;
        }
        let mut client = Client::open_with_region(data, Region::Cn)?;
        if client.is_p872() != exam
            || client.legacy_time_attack().map(|pack| pack.records) != course.legacy_pack
        {
            return Err("Item lesson pack changed".into());
        }
        let tables = ItemTables::load(
            &mut client,
            &course.track,
            if team { "ItemTeam" } else { "ItemIndi" },
            None,
        )?;
        let pool: &[Item] = match exercise {
            Exercise::Pickup | Exercise::Booster => &[Item::Booster],
            Exercise::Escape => &[Item::WaterBomb, Item::WaterFly],
            Exercise::Shield => &[Item::WaterFly, Item::Shield],
            Exercise::Team => &[Item::TimeBomb, Item::Ufo, Item::Emp],
        };
        let names = pool.iter().map(|i| i.name().to_owned()).collect();
        let kart = race
            .0
            .loadout
            .kart_item_id
            .ok_or("Missing lesson kart identity")?;
        let draws = match exercise {
            Exercise::Pickup => Draws::list(&[Item::Booster.name().to_owned()]),
            Exercise::Team => Draws::list(&[Item::Emp.name().to_owned()]),
            _ => Draws::list(&[]),
        };
        let scripted =
            course.p3563_school() && matches!(exercise, Exercise::Escape | Exercise::Shield);
        let mut karts = vec![kart; count as usize];
        if scripted {
            karts.push(0);
        }
        let (mut bank, _) = RaceItems::from_tables(
            &mut client,
            &course.track,
            karts,
            team,
            Purpose::Grid,
            tables,
            (names, draws),
        )?;
        if exercise == Exercise::Pickup {
            // The school fixes the cube prize independently of kart conversions.
            if let Some(bonus) = bank.rules.bonuses.get_mut(&kart) {
                bonus.transforms.remove(Item::Booster.name());
            }
        }
        bank.load_gear(&mut client)?;
        bank.equip(race.0.loadout.rider, count as usize)?;
        if team || exercise == Exercise::Pickup || escape_exam {
            let asset = client.read_track(&course.track)?;
            bank.prepare(&openkart_resources::parse_track(&asset.bytes)?)?;
            let count = bank.rules.cubes.len();
            if (team && count == 0)
                || (exercise == Exercise::Pickup && count != 5)
                || (escape_exam && count != 0)
            {
                return Err("Unexpected item lesson cubes".into());
            }
        }
        bank.motion.install(&mut grid)?;
        let neutral = StepInput::from_edges(roster.race(), DRIVER, 0, 0, Action::default(), &[])?;
        grid.advance(std::iter::repeat_n(neutral.frame(), count as usize))?;
        let initial = grid.checkpoint()?;
        // The launcher keeps the original pose. Sample once, before any
        // driver input can move the origin of the five route distances.
        let f = grid.frames()[0];
        let launcher = kart_pose(f.position, f.right, f.forward, f.up);
        let wave = if exercise == Exercise::Escape {
            grid.sample_ahead(0, [100., 120., 140., 160., 180.])?
                .into_iter()
                .map(|p| p.ok_or("Missing lesson bomb destination"))
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        let stage_actor = scripted.then(|| targets::Target::at_driver(&f).racer(0, false));
        let state = State::new(exercise, &roster, bank.rules.cubes.len(), scripted);
        Ok(Self {
            grid,
            initial,
            roster,
            exercise,
            exam,
            school_laps: course.p3563_school().then_some(course.laps),
            limit: course.limit_ms.ok_or("Missing lesson limit")?,
            bank,
            parameters,
            route,
            launcher,
            stage_actor,
            wave,
            state,
        })
    }

    pub(super) fn retry(&mut self) -> Result<(), String> {
        self.grid.restore(&self.initial)?;
        self.state = State::new(
            self.exercise,
            &self.roster,
            self.bank.rules.cubes.len(),
            self.stage_actor.is_some(),
        );
        Ok(())
    }

    pub(super) fn observe(&mut self, participant: ParticipantId) -> Result<Observation, String> {
        let index = self.roster.index(self.roster.race(), participant)?;
        let points = self.grid.sample_ahead(index, DISTANCES)?;
        Ok(Observation::project(&self.driver(index), points))
    }

    fn driver(&self, index: usize) -> crate::RolloutFrame {
        let mut driver = self.grid.frames()[index];
        driver.slot_count = self.parameters.capacity as u32;
        (driver.slots, driver.slot_disabled) = self.state.items.presentation().slots[index];
        driver
    }

    #[cfg(feature = "desktop")]
    pub(super) fn advance_finish(&mut self) -> Result<crate::RolloutFrame, String> {
        let local = self.roster.index(self.roster.race(), DRIVER)?;
        super::coast_grid(
            &mut self.grid,
            &self.roster,
            &mut self.state.previous[local],
            true,
        )?;
        Ok(self.driver(local))
    }

    pub(super) fn advance(
        &mut self,
        local: Action,
        left: bool,
        timed: &[TimedInputEdge],
    ) -> Result<Frame, String> {
        let mut controls = [Action::default(); 4];
        controls[self.roster.index(self.roster.race(), DRIVER)?] = local;
        let step = u64::from(self.grid.revision().simulation);
        let mut inputs = Vec::with_capacity(self.roster.entries().len());
        let mut pressed = [false; 4];
        // Only legacy school grids accept the slot key as a use button.
        let slot_uses_item = !self.exam && self.school_laps.is_none();
        for (i, entry) in self.roster.entries().iter().enumerate() {
            let mut edges = [InputEdge::default(); 8];
            let action = controls[i];
            let input = driving_input(
                self.roster.race(),
                entry.participant,
                step,
                action,
                action.edges(self.state.previous[i], &mut edges),
                timed,
            )?;
            let mut frame = input.frame().clone();
            frame.edges.retain(|e| {
                let use_item = crate::action::uses_item(e.action as u32);
                pressed[i] |= use_item
                    && e.down != 0.
                    && (slot_uses_item || e.action as u32 == crate::action::BOOST);
                !use_item
            });
            inputs.push(frame);
        }
        let items = &mut self.state.items;
        self.grid.advance_with_item_routes(
            inputs.iter(),
            [true; 8],
            |frames, eligible, offset, stunned, route| {
                let now = frames[0].time_ms as u32;
                for c in &mut items.casts {
                    let life = c.end.saturating_sub(c.impact);
                    if c.is_anchored_hit()
                        && !stunned[c.target]
                        && c.item.hit_motion_ms(c.phase, life) == life
                    {
                        c.end = c.end.min(now);
                    }
                }
                let mut cars = frames
                    .iter()
                    .enumerate()
                    .map(|(i, f)| Racer {
                        slot: self.roster.entries()[i].slot,
                        team: self.roster.teams().map(|teams| teams[i]),
                        pos: f.position,
                        anchor: kart_pose(f.position, f.right, f.forward, f.up),
                        distance: f.continuous_distance,
                        finish_ms: f.finish_ms,
                        active: eligible[i],
                        pressed: pressed[i],
                        booster_ready: f.item_booster_ready,
                        held: controls[i].boost || (slot_uses_item && controls[i].swap),
                        cancel: false,
                        parameters: self.parameters,
                        balloon: None,
                    })
                    .collect::<Vec<_>>();
                if let Some(actor) = &self.stage_actor {
                    cars.push(Racer { ..*actor });
                }
                let actions =
                    items.tick_story_course(&self.bank.rules, &cars, now, step, offset, route)?;
                actions
                    .into_iter()
                    .map(|action| {
                        if let game::Action::Boost(i, life_ms) = action {
                            return Ok((i, ItemReaction::Boost { life_ms }));
                        }
                        let game::Action::Impact(index) = action else {
                            return Err("Unexpected school item reaction");
                        };
                        let c = items.casts.get(index).ok_or("Missing school impact")?;
                        Ok((
                            c.target,
                            self.bank.motion.command(
                                c.item,
                                c.phase,
                                frames[c.target].time_ms as u32,
                                c.end.saturating_sub(now),
                            ),
                        ))
                    })
                    .collect()
            },
        )?;
        self.state.previous = controls;
        let mut cues = Vec::new();
        let driver = self.driver(0);
        if driver.phase >= 2 {
            self.consume(driver.time_ms as u32, &mut cues)?;
        }
        let elapsed_ms = driver.elapsed_ms as u32;
        let verdict = self
            .state
            .script
            .verdict(
                self.school_laps
                    .map_or(driver.finish_ms.is_some(), |laps| driver.lap > laps),
                elapsed_ms,
                self.limit,
                left || course_retirement(&driver, self.school_laps.is_some()),
            )
            .map(|passed| Verdict { passed, elapsed_ms });
        Ok(Frame {
            driver,
            cues,
            verdict,
        })
    }

    fn consume(&mut self, now: u32, cues: &mut Vec<LessonAction>) -> Result<(), String> {
        // Each receipt belongs to this committed tick. A retry restores the
        // grid and item clock together, including both event cursors.
        for gate in self.grid.gate_events() {
            let index = self
                .roster
                .entries()
                .iter()
                .position(|e| e.slot == gate.slot)
                .ok_or("Unknown gate owner")?;
            let actor = rider(&self.roster, index)?;
            if gate.pass.finish {
                let place = gate
                    .rank
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("Missing goal rank")?;
                self.state.script.goal(actor, place);
            }
            let Some(tag) = self
                .route
                .get(gate.pass.gate as usize)
                .ok_or("Unknown lesson gate")?
            else {
                continue;
            };
            let Some(attack) = self.state.script.enter(actor, tag) else {
                continue;
            };
            let target = if self.exercise == Exercise::Team {
                index
            } else {
                self.roster.index(self.roster.race(), DRIVER)?
            };
            let mut launch = |item: Item, start: u32, pos: [f64; 3]| -> Result<(), &'static str> {
                let d = self
                    .bank
                    .rules
                    .defs
                    .get(item.name())
                    .ok_or("Missing school attack definition")?;
                let (impact, end) = attack_deadlines(start, d.use_ms, d.affect_ms)?;
                // The school launcher stays on the grid. Only the target follows the driver.
                let fixed_fly = item == Item::WaterFly
                    && (self.school_laps.is_some()
                        || self.exam && self.exercise == Exercise::Escape);
                let flight = item
                    .flight()
                    .map(|kind| {
                        let [x, y, z] = pos;
                        let mut flight = ItemFlightState::new(
                            kind,
                            start.into(),
                            d.use_ms.into(),
                            self.launcher,
                            (item == Item::WaterBomb).then_some([x, -z, y]),
                        )?;
                        // The driver owns the receipt but is only the target of the fly.
                        if fixed_fly {
                            flight.fix_source();
                        }
                        Ok::<_, &'static str>(flight)
                    })
                    .transpose()?;
                // Reserve the high half of the event ordinal for stage casts.
                let id = gate.id | (1 << 31) | ((self.state.items.casts.len() as u64) << 16);
                self.state.items.casts.push(Cast {
                    id,
                    item,
                    start,
                    impact,
                    end,
                    from: if fixed_fly {
                        [self.launcher[12], self.launcher[14], -self.launcher[13]]
                    } else {
                        pos
                    },
                    target,
                    owner: self
                        .stage_actor
                        .as_ref()
                        .map_or(target, |actor| actor.slot as usize),
                    launched: false,
                    warned: false,
                    hit: false,
                    phase: "hit",
                    contacts: 0,
                    siren_guarded: 0,
                    flight,
                    impact_anchor: None,
                    headband_pending: false,
                    owner_trigger_at: None,
                    mine_up: None,
                    mine_launch: None,
                    banana_pose: None,
                    cloud: None,
                });
                Ok(())
            };
            let pos = self.grid.frames()[target].position;
            match attack {
                Attack::Wave => {
                    for (i, &point) in self.wave.iter().enumerate() {
                        let start = now
                            .checked_sub(400)
                            .and_then(|first| first.checked_add(100 * i as u32))
                            .ok_or("Invalid school wave start")?;
                        launch(Item::WaterBomb, start, point)?;
                    }
                }
                Attack::Fly => launch(Item::WaterFly, now, pos)?,
                Attack::TimedBomb => launch(Item::TimeBomb, now, pos)?,
                Attack::Ufo => launch(Item::Ufo, now, pos)?,
            }
            if let Some(name) = attack.prompt(self.exercise) {
                cues.push(LessonAction::ShowAction { name, at_ms: now });
            }
        }
        for event in &self.state.items.events {
            // Scripted attacks report the recipient to the lesson. The
            // projectile, sound and release gesture retain their true owner.
            let slot = if self
                .stage_actor
                .as_ref()
                .is_some_and(|actor| actor.slot == event.owner)
            {
                event.target
            } else {
                event.owner
            };
            let index = self
                .roster
                .entries()
                .iter()
                .position(|e| e.slot == slot)
                .ok_or("Unknown item owner")?;
            if let Some(name) =
                self.state
                    .script
                    .item(rider(&self.roster, index)?, event.item, event.outcome)
            {
                cues.push(LessonAction::ShowAction { name, at_ms: now });
            }
        }
        // A blocked projectile alone does not identify the defense. Only the
        // consumed shield itself enters guard. History also retains old cues.
        for phase in &self.state.items.history.events {
            if phase.serial <= self.state.serial {
                continue;
            }
            self.state.serial = phase.serial;
            if phase.item == Some(Item::Shield)
                && phase.phase == "guard"
                && self.exercise == Exercise::Shield
            {
                self.state
                    .script
                    .hit(rider(&self.roster, phase.owner)?, Item::Shield);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
