//! Ranked school races. Only the local kart accepts inputs. The resident
//! scenario fleet shares its route kernel and the full seven-second countdown.
use super::*;
use crate::{
    assets::{table_attr as attr, Client},
    discovery::PaintTable,
    item_media::{Purpose, RaceItems},
    item_tables::ItemTables,
    session::{Observation, DISTANCES},
    story::items::{Stats, StoryItems},
    AssetKind, HeadlessSession, RolloutFrame,
};
use openkart_rules::{
    lesson::items::Attack,
    race_items::{Cast, Draws, Item},
    scenario_ai::{
        ActorSource, Configuration, ScenarioObservation, ScenarioRequest, ScenarioResponse,
        SchoolCast,
    },
};
use serde_json::Value;

pub(super) fn matches(step: u8, row: &Value) -> bool {
    let (id, track, time, cube) = match step {
        15 => ("4", "village_L04_05", "20000", Some("emp")),
        22 => ("13", "village_C110", "47500", Some("rocket")),
        26 => ("12", "village_C116", "40500", None),
        _ => return false,
    };
    attr(row, "id") == Some(id)
        && attr(row, "track") == Some(track)
        && attr(row, "time") == Some(time)
        && attr(row, "wrongWayOff") == Some("TRUE")
        && attr(row, "showTimeUI") == Some("FALSE")
        && attr(row, "cubeItem") == cube
        && [
            "itemslot0",
            "itemslot1",
            "itemSlotCnt",
            "nonLimitItem",
            "speed",
            "lap",
            "startTutoScene",
        ]
        .iter()
        .all(|key| attr(row, key).is_none())
}

const COUNTDOWN_MS: u32 = 7000;
const SUPPORT: &[(usize, &str)] = &[(4, "event:swaterbomb"), (12, "event:ufo")];
const TRAPS: &[(usize, &str)] = &[
    (1, "event:trap1"),
    (23, "event:trap2"),
    (35, "event:boostAI1"),
    (41, "event:banana1"),
    (42, "boostAI2"),
    (48, "event:trap3"),
    (52, "event:boostAI1"),
    (56, "event:trap4"),
];

pub(crate) fn scripted(surface: &str) -> bool {
    SUPPORT
        .iter()
        .chain(TRAPS)
        .any(|(_, name)| *name == surface)
}

pub(super) struct Field {
    pub(super) roster: Roster,
    race: PreparedRace,
    step: u8,
    limit: u32,
    session: HeadlessSession,
    fleet: u32,
    origin: u32,
    actors: Vec<ScenarioObservation>,
    #[cfg(feature = "desktop")]
    models: Vec<Value>,
    pub(super) items: StoryItems,
    prizes: Vec<Item>,
    stats: Stats,
    previous: Action,
}

fn seats(step: u8) -> &'static [u8] {
    match step {
        15 => &[6, 1, 2, 3],
        22 => &[3, 1],
        26 => &[3, 0, 1, 2],
        _ => unreachable!(),
    }
}

fn start(
    race: &mut PreparedRace,
    step: u8,
) -> Result<(HeadlessSession, u32, Vec<ScenarioObservation>), String> {
    // The release phase restamps the NPC clock before each update.
    // Motion begins when the countdown enters the next phase.
    start_with_lead(race, step, if step == 15 { 2000 } else { 3000 })
}

fn start_with_lead(
    race: &mut PreparedRace,
    step: u8,
    lead_ms: i32,
) -> Result<(HeadlessSession, u32, Vec<ScenarioObservation>), String> {
    let grid = seats(step);
    let mut s = race.session_for_grid(grid[0], &mut [])?;
    let track = s.story_track.take().ok_or("Missing school course")?;
    let (sections, events): (_, &[(usize, &str)]) = match step {
        15 => (18, SUPPORT),
        22 => (56, &[]),
        26 => (61, TRAPS),
        _ => unreachable!(),
    };
    if track.sections.len() != sections
        || track
            .sections
            .iter()
            .enumerate()
            .filter(|(_, tag)| !tag.is_empty())
            .map(|(i, s)| (i, s.as_str()))
            .ne(events.iter().copied())
    {
        return Err("Unexpected ranked school route".into());
    }
    let drivers = grid[1..]
        .iter()
        .enumerate()
        .map(|(i, &slot)| {
            let partner = step != 22 && i == 0;
            ActorSource {
                speed: if partner { 52. } else { 55. },
                accel: 20.,
                start_tick: lead_ms,
                start_slot: Some(slot.into()),
                team: u32::from(!partner),
                mass: 100.,
                half_width: 0.8,
                half_length: 1.,
                ex: false,
                path_override: None,
            }
        })
        .collect();
    let fleet = s
        .engine
        .story_fleet_create(Configuration {
            drivers,
            total_laps: 1,
            start: track.start,
            paths: Default::default(),
            moving_roads: track.moving_roads,
            obstacles: track.obstacles,
            road_surfaces: track.road_surfaces,
            surfaces: track.surfaces,
            exam: format!("school-{step}"),
        })
        .map_err(|e| e.to_string())?;
    s.story_items_active = true;
    s.story_fleet = Some(fleet);
    s.item_parameters
        .as_mut()
        .map_err(|e| e.to_string())?
        .capacity = 2;
    s.advance(0., &[])?;
    s.last.slot_count = 2;
    let ScenarioResponse::School { actors, .. } = s
        .engine
        .story_fleet_command(
            fleet,
            ScenarioRequest::school_tick(
                s.last.time_ms as u32,
                s.last.time_ms as u32 + COUNTDOWN_MS,
                false,
                false,
            ),
        )
        .map_err(|e| e.to_string())?
    else {
        return Err("Missing ranked school grid".into());
    };
    Ok((s, fleet, actors))
}

impl Field {
    pub(super) fn load(
        mut race: PreparedRace,
        data: &Path,
        course: &Course,
    ) -> Result<Self, String> {
        let Id::School(step @ (15 | 22 | 26)) = course.key else {
            return Err("Unknown ranked school".into());
        };
        let mut client = Client::open_with_region(data, Region::Cn)?;
        if !client.is_p3563() || course.legacy_pack.is_some() || course.laps != 1 {
            return Err("Invalid ranked school pack".into());
        }
        let grid = seats(step);
        let mut roster = Roster::new(
            RaceId(1),
            grid.iter()
                .enumerate()
                .map(|(i, &slot)| Entry {
                    participant: ParticipantId(i as u64 + 1),
                    vehicle: VehicleId(i as u64 + 1),
                    slot,
                })
                .collect(),
        )?;
        let team = step != 22;
        if team {
            let teams = roster
                .entries()
                .iter()
                .map(|e| if e.participant.0 <= 2 { 1 } else { 2 })
                .collect();
            roster = roster.with_teams(teams)?;
        }
        let mut karts = vec![race
            .0
            .loadout
            .kart_item_id
            .ok_or("Missing local school kart")?];
        let paints = PaintTable::load(&mut client);
        #[cfg(feature = "desktop")]
        let mut models = Vec::new();
        for i in 1..grid.len() {
            let (kart, character, color) = match (step, i) {
                (22, 1) => (9, 9, 1),
                (_, 1) => (9, 3, 2),
                (_, 2) => (64, 9, 1),
                (15, 3) => (64, 5, 6),
                (26, 3) => (64, 18, 6),
                _ => unreachable!(),
            };
            let model = paints
                .actor_name(AssetKind::Kart, u32::from(kart))
                .ok_or("Unknown school kart")?;
            let rider = paints
                .actor_name(AssetKind::Character, character)
                .ok_or("Unknown school rider")?;
            paints.by_color_id(color).ok_or("Unknown school paint")?;
            client.read_kart(model)?;
            client.read_character(rider)?;
            karts.push(kart);
            #[cfg(feature = "desktop")]
            models.push(serde_json::json!({
                "equipment": { "kart": kart, "character": character, "kartPaint": color }
            }));
        }
        let graph = openkart_resources::parse_track(&client.read_track(&course.track)?.bytes)?;
        let mut prizes = Vec::new();
        for id in graph
            .root_course()
            .ok_or("Missing school course")?
            .placement_ids()
        {
            let row = graph.object(id).ok_or("Missing school placement")?;
            if row["kind"] != "ToItemCube" {
                continue;
            }
            let ordinal = row["instanceOrdinal"]
                .as_u64()
                .ok_or("Missing cube ordinal")?;
            if ordinal != prizes.len() as u64 + 1 {
                return Err("Unexpected school cube order".into());
            }
            prizes.push(match (step, ordinal) {
                (15, 1..=5) | (26, 2) => Item::Angel,
                (15, _) => Item::Emp,
                (26, 3) => Item::WaterBomb,
                _ => Item::Rocket,
            });
        }
        let (count, pool): (_, &[_]) = match step {
            15 => (10, &[Item::Angel, Item::Emp, Item::TimeBomb, Item::Ufo]),
            22 => (2, &[Item::Rocket]),
            26 => (
                5,
                &[
                    Item::Rocket,
                    Item::Angel,
                    Item::WaterBomb,
                    Item::Mine,
                    Item::Banana,
                ],
            ),
            _ => unreachable!(),
        };
        if prizes.len() != count {
            return Err("Unexpected school cube count".into());
        }
        let tables = ItemTables::load(
            &mut client,
            &course.track,
            if team { "ItemTeam" } else { "ItemIndi" },
            None,
        )?;
        let names = pool.iter().map(|i| i.name().to_owned()).collect();
        let (mut bank, _) = RaceItems::from_tables(
            &mut client,
            &course.track,
            karts,
            team,
            Purpose::Grid,
            tables,
            (names, Draws::list(&[])),
        )?;
        // Stage prizes are fixed independently of kart conversions.
        bank.rules.bonuses.clear();
        bank.load_gear(&mut client)?;
        if step == 26
            && bank
                .rules
                .defs
                .get(Item::Rocket.name())
                .and_then(|d| d.small_ms)
                != Some(1000)
        {
            return Err("Unexpected school rocket duration".into());
        }
        bank.equip(race.0.loadout.rider, grid.len())?;
        let mut items = StoryItems::new(bank);
        items.prepare(&graph)?;
        items.school = true;
        items.game.assign_fixed_prizes(&prizes)?;
        let (session, fleet, actors) = start(&mut race, step)?;
        Ok(Self {
            roster,
            race,
            step,
            origin: session.last.time_ms as u32,
            limit: course.limit_ms.ok_or("Missing school limit")?,
            session,
            fleet,
            actors,
            #[cfg(feature = "desktop")]
            models,
            items,
            prizes,
            stats: Stats::default(),
            previous: Action::default(),
        })
    }

    pub(super) fn retry(&mut self) -> Result<(), String> {
        (self.session, self.fleet, self.actors) = start(&mut self.race, self.step)?;
        self.origin = self.session.last.time_ms as u32;
        self.items.reset();
        self.items.game.assign_fixed_prizes(&self.prizes)?;
        self.stats = Stats::default();
        self.previous = Action::default();
        Ok(())
    }

    fn driver(&mut self) -> Result<RolloutFrame, String> {
        let s = &mut self.session;
        let (drifting, crashes) = s
            .engine
            .driving_events(s.session)
            .map_err(|e| e.to_string())?;
        let mut frame = s.last.driving_frame(drifting, crashes);
        #[cfg(feature = "desktop")]
        s.engine
            .project_driver_pose(s.session, s.race, &mut frame)
            .map_err(|e| e.to_string())?;
        frame.left_course = s.engine.left_course(s.session).map_err(|e| e.to_string())?;
        frame.retire_contact = s
            .engine
            .retire_contact(s.session)
            .map_err(|e| e.to_string())?;
        frame.small_boost_ready = s.last.small_boost_ready.unwrap_or_default();
        Ok(frame)
    }

    pub(super) fn observe(&mut self, id: ParticipantId) -> Result<Observation, String> {
        self.roster.index(self.roster.race(), id)?;
        if id == DRIVER {
            let frame = self.driver()?;
            let s = &mut self.session;
            let points = s
                .engine
                .sample_ahead(s.session, DISTANCES)
                .map_err(|e| e.to_string())?;
            return Ok(Observation::project(&frame, points));
        }
        let s = &mut self.session;
        let mut frame = RolloutFrame {
            phase: s.last.phase,
            elapsed_ms: s.last.elapsed_ms,
            ..Default::default()
        };
        let npc = &self.actors[id.0 as usize - 2];
        let convert = |[x, y, z]: [f64; 3]| [x, z, -y];
        frame.position = convert(npc.position.values());
        frame.velocity = convert(npc.velocity.values());
        frame.right = convert(npc.rotation[0].values());
        frame.forward = convert(npc.rotation[1].values()).map(|n| -n);
        frame.up = convert(npc.rotation[2].values());
        frame.continuous_distance = npc.route.distance;
        frame.speed_kmh = npc.speed * 3.6;
        frame.wheel_contact = npc.grounded;
        frame.lap = npc.route.lap as u32;
        frame.section = npc.route.section();
        frame.finish_ms = (npc.route.lap > 1.).then_some(frame.elapsed_ms);
        frame.slots = [-1.; 3];
        let mut points = [None; DISTANCES.len()];
        for (point, d) in points.iter_mut().zip(DISTANCES) {
            let [x, y, z, ..] = s
                .engine
                .story_item_frame(s.session, s.race, npc.route_actor, d)
                .map_err(|e| e.to_string())?;
            *point = Some([x, y, z]);
        }
        Ok(Observation::project(&frame, points))
    }

    fn launch(&mut self, now: u32, casts: Vec<SchoolCast>) -> Result<Vec<LessonAction>, String> {
        let mut cues = vec![];
        for (index, cast) in casts.into_iter().enumerate() {
            let item = cast.item;
            let d = self
                .items
                .bank
                .rules
                .defs
                .get(item.name())
                .ok_or("Missing school attack")?;
            let (impact, end) = items::attack_deadlines(now, d.use_ms, d.affect_ms)?;
            self.items.game.casts.push(Cast {
                id: (u64::from(now) << 32) | (1 << 31) | index as u64,
                item,
                start: now,
                impact,
                end,
                from: cast.position,
                target: 1,
                owner: 1,
                launched: false,
                warned: false,
                hit: false,
                phase: "hit",
                contacts: 0,
                siren_guarded: 0,
                flight: None,
                impact_anchor: None,
                headband_pending: false,
                owner_trigger_at: None,
                mine_up: (item == Item::Mine).then_some(self.actors[0].item_up),
                mine_launch: None,
                banana_pose: None,
                cloud: None,
            });
            let attack = match item {
                Item::Ufo => Attack::Ufo,
                Item::TimeBomb => Attack::TimedBomb,
                _ => continue,
            };
            if let Some(name) = attack.prompt(Exercise::Team) {
                cues.push(LessonAction::ShowAction { name, at_ms: now });
            }
        }
        Ok(cues)
    }

    fn advance_driver(&mut self, action: Action, timed: &[TimedInputEdge]) -> Result<u32, String> {
        let mut edges = [InputEdge::default(); 8];
        let s = &mut self.session;
        let now = s.last.time_ms as u32 + crate::TICK_MS;
        let at = f64::from(now - self.origin);
        if timed.is_empty() {
            s.advance(at, action.edges(self.previous, &mut edges))?;
        } else {
            let edges = timed_controls(timed, action.edges(self.previous, &mut edges), at);
            s.advance_timed(at, &edges)?;
        }
        self.previous = action;
        Ok(now)
    }

    #[cfg(feature = "desktop")]
    pub(super) fn lock_driver_motion(&mut self) -> Result<(), String> {
        let s = &mut self.session;
        s.engine
            .lock_driver_motion(s.session, s.race)
            .map_err(|e| e.to_string())
    }

    #[cfg(feature = "desktop")]
    pub(super) fn advance_finish(&mut self) -> Result<RolloutFrame, String> {
        self.advance_driver(Action::default(), &[])?;
        self.driver()
    }

    pub(super) fn advance(
        &mut self,
        action: Action,
        left: bool,
        timed: &[TimedInputEdge],
    ) -> Result<Frame, String> {
        let now = self.advance_driver(action, timed)?;
        let s = &mut self.session;
        let racing = s.last.phase >= 2;
        let (eligible, interaction) = if racing && !s.last.finished && !s.last.reset_kart_action {
            s.engine
                .story_interaction(s.session, s.race)
                .map_err(|e| e.to_string())?
        } else {
            (false, false)
        };
        let ScenarioResponse::School {
            actors,
            casts,
            info,
        } = s
            .engine
            .story_fleet_command(
                self.fleet,
                ScenarioRequest::school_tick(now, self.origin + COUNTDOWN_MS, racing, interaction),
            )
            .map_err(|e| e.to_string())?
        else {
            return Err("Missing school standings".into());
        };
        self.actors = actors;
        let cues = self.launch(now, casts)?;
        self.items.step(
            &mut self.session,
            self.fleet,
            &self.actors,
            eligible,
            &mut self.stats,
        )?;
        let driver = self.driver()?;
        let verdict = judge(&driver, self.limit, left, info.goals_met, info.failed)?;
        Ok(Frame {
            driver,
            cues,
            verdict,
        })
    }
}

fn judge(
    driver: &RolloutFrame,
    limit: u32,
    left: bool,
    won: bool,
    lost: bool,
) -> Result<Option<Verdict>, String> {
    let frame = CourseFrame {
        left_course: left || super::course_retirement(driver, true),
        // Standings and timeout must refer to the same fleet tick.
        now_ms: driver.elapsed_ms as u32,
        limit_ms: limit.into(),
        checkpoint_complete: won,
        ai_failed: lost,
        ..Default::default()
    };
    Ok(match frame.decide(None, Default::default())? {
        CourseDecision::Finish { passed, elapsed_ms } => Some(Verdict { passed, elapsed_ms }),
        _ => None,
    })
}

#[cfg(feature = "desktop")]
impl Session {
    pub(crate) fn school_actors(&self) -> &[Value] {
        match &self.simulation {
            Simulation::Ranked(field) => &field.models,
            _ => &[],
        }
    }

    pub(crate) fn sample_school_fleet(
        &mut self,
        drivers: &mut [crate::story::hud::Driver],
    ) -> Result<Option<Vec<[f64; 64]>>, String> {
        let Simulation::Ranked(field) = &mut self.simulation else {
            return Ok(None);
        };
        for (driver, actor) in drivers.iter_mut().zip(&field.actors) {
            driver.distance = actor.route.distance;
            driver.marker = Some(crate::story::hud::marker(
                actor.position,
                &actor.body.matrix,
            ));
        }
        field
            .session
            .engine
            .story_fleet_inputs(
                field.fleet,
                field.session.last.time_ms as u32,
                field.actors.len(),
            )
            .map(Some)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
pub(super) mod tests;
