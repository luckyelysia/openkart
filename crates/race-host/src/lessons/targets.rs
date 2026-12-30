//! One school driver and authored stationary item recipients. Only the driver
//! runs physics and crosses gates. The shared item clock owns aim and impact.
use super::*;
#[cfg(feature = "desktop")]
use crate::item_media::ItemMedia;
use crate::{
    assets::{table_attr as attr, Client},
    item_media::{Purpose, RaceItems},
    item_tables::ItemTables,
};
use openkart_resources::{parse_track, AssetGraph};
use openkart_rules::{
    lesson::targets::{Drill, Script},
    race_items::{self as game, Draws},
};
use serde::Deserialize;
use serde_json::Value;

pub(super) fn select(step: u8, row: &Value) -> Option<Drill> {
    let (drill, track, model) = match (step, attr(row, "id")?) {
        (4, "3") => (Drill::Missile, "village_C005", Some("target2")),
        (5, "2") => (Drill::Magnet, "village_C107", Some("iron")),
        (11, "2") => (Drill::Water, "village_C108", None),
        (20, "11") => (Drill::Series, "village_L04_02", Some("target2")),
        _ => return None,
    };
    (attr(row, "step")?.parse::<u8>().ok()? == step
        && attr(row, "track")? == track
        && attr(row, "time")?.parse::<u32>().ok()? == drill.limit_ms()
        && attr(row, "lap").unwrap_or("1") == "1"
        && attr(row, "speed").is_none()
        && attr(row, "itemSlotCnt")? == "1"
        && attr(row, "itemslot0") == drill.slot().map(Item::name)
        && attr(row, "itemslot1").is_none()
        && attr(row, "targetName") == model
        && attr(row, "targetArrow") == (drill != Drill::Magnet).then_some("TRUE")
        && attr(row, "goalArrow")
            == matches!(drill, Drill::Magnet | Drill::Water).then_some("TRUE")
        && attr(row, "cubeItem") == (drill == Drill::Series).then_some("rocket")
        && attr(row, "nonLimitItem") == drill.unlimited().then_some("TRUE")
        && attr(row, "startTutoScene") == drill.prompt())
    .then_some(drill)
}

pub(super) fn p2626(key: Id, row: &Value) -> Option<Drill> {
    let get = |name| attr(row, name);
    let Id::School(step) = key else { return None };
    let (drill, track, model) = match (step, get("id")?) {
        (20, "11") => (Drill::P2626Series, "village_L04_02", Some("target2")),
        (4, "3") => (Drill::P2626Missile, "village_C005", Some("target2")),
        (5, "2") => (Drill::P2626Magnet, "village_C107", Some("iron")),
        (11, "2") => (Drill::P2626Water, "village_C108", None),
        _ => return None,
    };
    let missile = matches!(drill, Drill::P2626Missile | Drill::P2626Series);
    (get("step")? == step.to_string()
        && get("track")? == track
        && get("time")? == drill.limit_ms().to_string()
        && get("itemSlotCnt")? == "1"
        && get("itemslot0") == drill.slot().map(Item::name)
        && get("cubeItem") == (drill == Drill::P2626Series).then_some("rocket")
        && get("targetName") == model
        && get("targetArrow") == (drill != Drill::P2626Magnet).then_some("true")
        && get("goalArrow") == (!missile).then_some("true")
        && get("wrongWayOff") == missile.then_some("true")
        && get("hideMiniMap") == missile.then_some("true")
        && get("showTimeUI")? == "false"
        && get("nonLimitItem") == drill.unlimited().then_some("true")
        && get("startTutoScene") == drill.prompt()
        && ["speed", "lap", "itemslot1", "itemslot2", "oneTime"]
            .iter()
            .all(|k| get(k).is_none()))
    .then_some(drill)
}

pub(super) fn exam(id: u8, row: &Value) -> Option<Drill> {
    let (drill, track, model) = match (id, attr(row, "id")?) {
        (0x04, "0x04") => (Drill::ExamMissile, "village_C005", Some("target2")),
        (0x11, "0x11") => (Drill::ExamWater, "village_C108", None),
        (0x14, "0x14") => (Drill::ExamMagnet, "village_C107", Some("iron")),
        (0x17, "0x17") => (Drill::ExamPair, "factory_C001", None),
        (0x31, "0x31") => (Drill::ExamSeries, "village_L04_02", None),
        _ => return None,
    };
    (attr(row, "type")? == "1"
        && attr(row, "track")? == track
        && attr(row, "time")?.parse::<u32>().ok()? == drill.limit_ms()
        && attr(row, "cubeItem") == drill.series().then_some("rocket")
        && attr(row, "itemSlotCnt") == (!drill.series()).then_some("1")
        && attr(row, "itemslot0") == drill.slot().map(Item::name)
        && attr(row, "targetName") == model
        && attr(row, "wrongWayOff") == matches!(id, 4 | 0x31).then_some("true")
        && attr(row, "targetArrow") == matches!(id, 4 | 0x11 | 0x17).then_some("true")
        && attr(row, "goalArrow") == matches!(id, 0x11 | 0x14).then_some("true")
        && attr(row, "oneTime") == (id == 0x17).then_some("true")
        && [
            "step",
            "speed",
            "lap",
            "itemslot1",
            "itemslot2",
            "nonLimitItem",
            "startTutoScene",
        ]
        .iter()
        .all(|k| attr(row, k).is_none()))
    .then_some(drill)
}

pub(super) fn classic(id: u8, row: &Value) -> Option<Drill> {
    let (drill, track, model) = match (id, attr(row, "id")?) {
        (3, "3") => (Drill::ClassicMissile, "village_C005", Some("target2")),
        (5, "5") => (Drill::ClassicWater, "village_C108", None),
        (8, "8") => (Drill::ClassicMagnet, "village_C107", Some("iron")),
        _ => return None,
    };
    let missile = drill == Drill::ClassicMissile;
    (attr(row, "type")? == "1"
        && attr(row, "track")? == track
        && attr(row, "time")?.parse::<u32>().ok()? == drill.limit_ms()
        && attr(row, "itemSlotCnt")? == "1"
        && attr(row, "itemslot0")? == drill.slot()?.name()
        && attr(row, "targetName") == model
        && attr(row, "targetArrow") == (drill != Drill::ClassicMagnet).then_some("true")
        && attr(row, "goalArrow") == (!missile).then_some("true")
        && attr(row, "wrongWayOff") == missile.then_some("true")
        && attr(row, "hideMiniMap") == missile.then_some("true")
        && attr(row, "showTimeUI") == missile.then_some("false")
        && attr(row, "nonLimitItem") == drill.unlimited().then_some("true")
        && attr(row, "startTutoScene") == drill.prompt()
        && [
            "step",
            "speed",
            "lap",
            "itemslot1",
            "itemslot2",
            "cubeItem",
            "oneTime",
        ]
        .iter()
        .all(|k| attr(row, k).is_none()))
    .then_some(drill)
}

pub(super) struct Target {
    pos: game::Point,
    anchor: [f64; 16],
}

impl Target {
    pub(super) fn at_driver(f: &crate::RolloutFrame) -> Self {
        Self {
            pos: f.position,
            anchor: kart_pose(f.position, f.right, f.forward, f.up),
        }
    }

    pub(super) fn read(row: &Value) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        struct Pose {
            position: [f64; 3],
            basis: [[f64; 3]; 3],
            scale: [f64; 3],
        }
        let pose = Pose::deserialize(&row["transform"]).map_err(|e| e.to_string())?;
        let [x, y, z] = pose.position;
        // ToDummy serializes matrix rows. The item and scene anchors both
        // consume columns, so copying each row into a column turns the target away.
        let anchor =
            openkart_resources::affine_math::authored_local(pose.basis, pose.position, pose.scale);
        if !anchor.iter().all(|v| v.is_finite()) {
            return Err("Invalid target pose".into());
        }
        Ok(Self {
            pos: [x, z, -y],
            anchor,
        })
    }

    pub(super) fn racer(&self, index: usize, active: bool) -> Racer {
        Racer {
            slot: (index + 1) as u8,
            team: None,
            pos: self.pos,
            anchor: self.anchor,
            distance: 0.,
            finish_ms: None,
            active,
            pressed: false,
            booster_ready: false,
            held: false,
            cancel: false,
            parameters: ItemParameters::STORY_NPC,
            balloon: None,
        }
    }
}

struct Layout {
    targets: Vec<Target>,
    magnet_cube: Option<usize>,
}

impl Layout {
    fn read(graph: &AssetGraph, drill: Drill) -> Result<Self, String> {
        let mut dummies = std::collections::BTreeMap::new();
        let mut cubes = Vec::new();
        for id in graph
            .root_course()
            .ok_or("Missing school course")?
            .placement_ids()
        {
            let row = graph.object(id).ok_or("Missing school placement")?;
            if row["kind"] == "ToDummy" {
                let name = row["name"].as_str().ok_or("Missing dummy name")?;
                if (name.starts_with("target") || name == "iron")
                    && dummies.insert(name, Target::read(row)?).is_some()
                {
                    return Err("Duplicate school target".into());
                }
            } else if row["kind"] == "ToItemCube" {
                cubes.push(
                    row["instanceOrdinal"]
                        .as_u64()
                        .ok_or("Missing cube ordinal")?,
                );
            }
        }
        let mut targets = Vec::new();
        let series = drill.series();
        let names: &[_] = if drill == Drill::ExamPair {
            &["target_scaver", "target_brodi"]
        } else if series {
            &[
                "target0", "target1", "target2", "target3", "target4", "iron",
            ]
        } else {
            &["target0"]
        };
        for &name in names {
            targets.push(dummies.remove(name).ok_or("Missing school target")?);
        }
        let ordinals: &[u64] = if drill == Drill::ExamPair {
            &[1, 2, 3, 4, 5, 6, 7, 8]
        } else if series {
            &[1, 2, 3, 4, 5, 6]
        } else {
            &[]
        };
        if !dummies.is_empty() || cubes != ordinals {
            return Err("Unexpected school target or cube layout".into());
        }
        Ok(Self {
            targets,
            magnet_cube: cubes
                .iter()
                .position(|&ordinal| ordinal == 5 && drill != Drill::ExamPair),
        })
    }
}

pub(super) struct Field {
    pub(super) roster: Roster,
    pub(super) grid: StaticGrid,
    initial: GridCheckpoint,
    layout: Layout,
    #[cfg(feature = "desktop")]
    models: Vec<String>,
    cubes: Option<school_cubes::Cubes>,
    drill: Drill,
    bank: RaceItems,
    parameters: ItemParameters,
    items: ItemState,
    script: Script,
    previous: Action,
}

fn inventory(drill: Drill, bank: &RaceItems) -> ItemState {
    let mut items = ItemState::new(bank.rules.karts.len(), bank.rules.cubes.len(), 0);
    items.ordered_rocket_targets = drill == Drill::Series;
    items.cars[0].slot = drill.slot();
    items
}

impl Field {
    pub(super) fn load(race: &mut PreparedRace, course: &Course) -> Result<Self, String> {
        let path = race
            .0
            .legacy()?
            .pack
            .directory
            .as_deref()
            .ok_or("Missing school pack")?;
        let mut client = Client::open_with_region(path, Region::Cn)?;
        let legacy = course.legacy_pack.is_some();
        let (path, tag) = match course.key {
            Id::Exam(_) if client.is_p872() => ("track_/common/challenge.bml", "challenge"),
            Id::School(_)
                if legacy
                    && client.legacy_time_attack().map(|p| p.records) == course.legacy_pack =>
            {
                ("etc/riderSchool/riderSchool@cn.bml", "item")
            }
            Id::School(_)
                if !legacy
                    && course.p2626
                    && client.is_p2626()
                    && course.speed == Some(crate::SpeedGrade::S2) =>
            {
                ("etc_/riderSchool/riderSchool@cn.xml", "item")
            }
            Id::School(_) if !legacy && !course.p2626 && client.is_p3563() => {
                ("etc_/riderSchool/riderSchool@cn.xml", "item")
            }
            _ => return Err("Unsupported target lesson pack".into()),
        };
        let table = crate::assets::document(&mut client, path)?;
        let (row, drill) = crate::assets::rows(&table, tag)
            .find_map(|row| {
                let drill = match course.key {
                    Id::Exam(id) => exam(id, row),
                    Id::School(id) if legacy => classic(id, row),
                    Id::School(_) if course.p2626 => p2626(course.key, row),
                    Id::School(step) => select(step, row),
                }?;
                Some((row, drill))
            })
            .ok_or("Unexpected target lesson")?;
        if race.0.ids[0] != course.track
            || attr(row, "track") != Some(course.track.as_str())
            || course.laps != 1
            || race.0.laps != 1
            || course.limit_ms != Some(drill.limit_ms())
            || course.start_hint.as_deref() != drill.prompt()
        {
            return Err("Target lesson changed".into());
        }
        let graph = parse_track(&client.read_track(&course.track)?.bytes)?;
        let layout = Layout::read(&graph, drill)?;
        let model = attr(row, "targetName").unwrap_or("target");
        let is_exam = matches!(course.key, Id::Exam(_));
        let stage = if is_exam {
            "challengeItem"
        } else {
            "riderSchoolItem"
        };
        let models: &[_] = match drill {
            Drill::ExamPair => &["scaver", "brodi"],
            Drill::Series | Drill::ExamSeries | Drill::P2626Series => &[model, "iron"],
            _ => &[model],
        };
        let models: Vec<_> = models
            .iter()
            .map(|name| format!("stage_/{stage}/{name}.1s"))
            .collect();
        for path in &models {
            let file = client
                .find_exact(path)?
                .ok_or("Missing school target model")?;
            let scene = parse_track(&file.bytes)?;
            if scene
                .root_id()
                .and_then(|id| scene.track_node_view(id))
                .is_none()
            {
                return Err("Invalid target scene".into());
            }
        }
        if let Some(name) = drill.prompt() {
            let file = client
                .find_exact(&format!("stage_/common/action/{name}.1s"))?
                .ok_or("Missing school target prompt")?;
            parse_track(&file.bytes)?;
        }
        let tables = ItemTables::load(&mut client, &course.track, "ItemIndi", None)?;
        let pool = match drill.slot() {
            Some(item) => vec![item.name().to_owned()],
            None if drill == Drill::ExamPair => vec![Item::Rocket.name().to_owned()],
            None => vec![
                Item::Rocket.name().to_owned(),
                Item::Magnet.name().to_owned(),
            ],
        };
        // Fixed lesson prizes and static recipients have no kart conversions.
        let (mut bank, _) = RaceItems::from_tables(
            &mut client,
            &course.track,
            vec![0; layout.targets.len() + 1],
            false,
            Purpose::Grid,
            tables,
            (pool, Draws::list(&["rocket".into()])),
        )?;
        bank.rules.bonuses.clear();
        bank.load_gear(&mut client)?;
        bank.prepare(&graph)?;
        // A stationary target must never consume a cube. The magnetic box
        // must also have a unique contact region for the single driver.
        for (i, &p) in bank.rules.cubes.iter().enumerate() {
            if layout
                .targets
                .iter()
                .any(|t| game::diff(p, t.pos) <= bank.rules.radius.powi(2))
                || layout.magnet_cube.is_some()
                    && bank.rules.cubes[..i]
                        .iter()
                        .any(|&q| game::diff(p, q) <= (2. * bank.rules.radius).powi(2))
            {
                return Err("Overlapping school cube contacts".into());
            }
        }
        if matches!(
            drill,
            Drill::ClassicMissile | Drill::ExamMissile | Drill::P2626Missile | Drill::P2626Series
        ) && bank.rules.defs.get(Item::Rocket.name()).map(|d| d.use_ms) != Some(1500)
        {
            return Err("Unexpected school rocket duration".into());
        }
        if matches!(
            drill,
            Drill::ClassicMagnet | Drill::ExamMagnet | Drill::P2626Magnet | Drill::P2626Series
        ) && bank.rules.defs.get(Item::Magnet.name()).map(|d| d.use_ms) != Some(3000)
        {
            return Err("Unexpected school magnet duration".into());
        }
        if matches!(
            drill,
            Drill::Water | Drill::ClassicWater | Drill::ExamWater | Drill::P2626Water
        ) {
            let water = bank
                .rules
                .defs
                .get(Item::WaterBomb.name())
                .ok_or("Missing school water bomb")?;
            if (water.use_ms, water.life("set"), water.radius) != (1000, 1000, 10.)
                || (drill == Drill::P2626Water && water.affect_ms != 2000)
            {
                return Err("Unexpected school water bomb".into());
            }
        }
        let roster = driver_roster()?;
        let session = race.session_for_grid(0, &mut [])?;
        if course.p2626 || legacy || is_exam && drill != Drill::ExamSeries {
            let expected: &[&str] = match drill {
                Drill::ClassicMissile | Drill::ExamMissile | Drill::P2626Missile => &[""; 2],
                Drill::ClassicWater | Drill::ExamWater | Drill::P2626Water => {
                    &["", "", "event:waterbomb", "", "", ""]
                }
                Drill::ClassicMagnet | Drill::ExamMagnet | Drill::P2626Magnet => &[""; 5],
                Drill::P2626Series => &[""; 15],
                Drill::ExamPair => &[""; 7],
                _ => return Err("Unexpected classic school target".into()),
            };
            let surfaces = race
                .0
                .legacy()?
                .preparation
                .as_ref()
                .and_then(|p| p.lesson_surfaces())
                .ok_or("Missing target lesson route")?;
            if surfaces.ne(expected.iter().copied()) {
                return Err("Unexpected target lesson route".into());
            }
        }
        let cubes = if drill == Drill::P2626Series {
            let mut prizes = [Item::Rocket; 6];
            prizes[layout.magnet_cube.ok_or("Missing school magnet cube")?] = Item::Magnet;
            Some(school_cubes::Cubes::take(&mut bank, &prizes)?)
        } else {
            None
        };
        let mut parameters = session.item_parameters?;
        // Only the multi-target exams omit the single-slot override.
        parameters.capacity = if is_exam && drill.series() { 2 } else { 1 };
        let (grid, initial) = prime_grid(
            session,
            GridMode::Dynamic,
            course.uses_item_start(),
            &roster,
            &mut bank.motion,
        )?;
        Ok(Self {
            roster,
            grid,
            initial,
            layout,
            #[cfg(feature = "desktop")]
            models,
            cubes,
            drill,
            items: inventory(drill, &bank),
            bank,
            parameters,
            script: Script::new(drill),
            previous: Action::default(),
        })
    }

    pub(super) fn retry(&mut self) -> Result<(), String> {
        self.grid.restore(&self.initial)?;
        if let Some(cubes) = &mut self.cubes {
            cubes.reset();
        }
        self.previous = Action::default();
        self.items = inventory(self.drill, &self.bank);
        self.script = Script::new(self.drill);
        Ok(())
    }

    pub(super) fn driver(&self) -> crate::RolloutFrame {
        item_driver(
            self.grid.frames()[0],
            self.parameters.capacity,
            &self.items,
            None,
        )
    }

    pub(super) fn observe(&mut self, participant: ParticipantId) -> Result<Observation, String> {
        observe_driver(&self.roster, participant, self.driver(), &mut self.grid)
    }

    #[cfg(feature = "desktop")]
    pub(super) fn advance_finish(&mut self) -> Result<crate::RolloutFrame, String> {
        super::coast_grid(&mut self.grid, &self.roster, &mut self.previous, true)?;
        Ok(self.driver())
    }

    pub(super) fn advance(
        &mut self,
        action: Action,
        left: bool,
        timed: &[TimedInputEdge],
    ) -> Result<Frame, String> {
        let step = u64::from(self.grid.revision().simulation);
        let mut edges = [InputEdge::default(); 8];
        let input = driving_input(
            self.roster.race(),
            DRIVER,
            step,
            action,
            action.edges(self.previous, &mut edges),
            timed,
        )?;
        let mut frame = input.frame().clone();
        let mut pressed = false;
        let slot_uses_item = matches!(
            self.drill,
            Drill::ClassicMissile | Drill::ClassicWater | Drill::ClassicMagnet | Drill::ExamSeries
        );
        frame.edges.retain(|edge| {
            let use_item = crate::action::uses_item(edge.action as u32);
            pressed |= use_item
                && edge.down != 0.
                && (slot_uses_item || edge.action as u32 == crate::action::BOOST);
            !use_item
        });
        let mut pulling = false;
        let water_hit = matches!(self.drill, Drill::Water | Drill::P2626Water)
            && self.items.cars[1].hit_until != 0;
        self.grid.advance_with_item_routes(
            std::iter::once(&frame),
            [true; 8],
            |frames, eligible, offset, _, route| {
                let f = frames[0];
                let now = f.time_ms as u32;
                let mut actors = Vec::with_capacity(self.layout.targets.len() + 1);
                let active = eligible[0]
                    && (!self.drill.p2626()
                        || (f.phase == 2
                            && f.elapsed_ms as u32 <= self.drill.limit_ms()
                            && !left
                            && !f.left_course
                            && !f.reset_kart_action
                            && (self.drill == Drill::P2626Missile || f.lap <= 1)));
                actors.push(Racer {
                    active,
                    pressed,
                    held: action.boost || (slot_uses_item && action.swap),
                    cancel: frame.cancel,
                    ..driver_racer(&f, self.parameters)
                });
                actors.extend(
                    self.layout
                        .targets
                        .iter()
                        .enumerate()
                        .map(|(i, t)| t.racer(i, !self.script.removed(i))),
                );
                let rules = &mut self.bank.rules;
                if let Some(j) = self.layout.magnet_cube.filter(|_| self.cubes.is_none()) {
                    // Only one mobile claimant. The resolver still owns actual
                    // pickup, cooldown, full slots and same-frame input order.
                    let prize = if game::diff(f.position, rules.cubes[j]) <= rules.radius.powi(2) {
                        Item::Magnet
                    } else {
                        Item::Rocket
                    };
                    if rules.draws.names().next().map(String::as_str) != Some(prize.name()) {
                        rules.draws = Draws::list(&[prize.name().to_owned()]);
                    }
                }
                let actions = self
                    .items
                    .tick_story_course(rules, &actors, now, step, offset, route)?;
                if let Some(cubes) = &mut self.cubes {
                    cubes.update(
                        now,
                        actors[0].active.then_some(f.position),
                        &mut self.items.cars[0].slot,
                    );
                }
                driver_reactions(
                    actions,
                    &self.items,
                    &self.bank.motion,
                    now,
                    "Missing lesson impact",
                    |action| match action {
                        ItemAction::Pull(0, force) => {
                            pulling = true;
                            Ok(ItemReaction::Pull { force })
                        }
                        _ => Err("Unexpected target lesson reaction"),
                    },
                )
            },
        )?;
        self.previous = action;
        if water_hit && self.items.cars[1].hit_until == 0 {
            self.script.target_recovered();
        }
        if self.drill.unlimited() {
            self.items.cars[0].slot = self.drill.slot();
        }
        let driver = self.driver();
        let mut cues = Vec::new();
        if driver.phase >= 2 {
            if let Some(name) = self.script.start() {
                cues.push(LessonAction::ShowAction {
                    name,
                    at_ms: driver.time_ms as u32,
                });
            }
        }
        let school = matches!(
            self.drill,
            Drill::Missile | Drill::Magnet | Drill::Water | Drill::Series
        );
        let finished = if self.drill.p2626() || school {
            driver.lap > 1
        } else {
            driver.finish_ms.is_some()
        };
        let elapsed_ms = driver.elapsed_ms as u32;
        let verdict = self
            .script
            .advance(
                finished,
                elapsed_ms,
                left || course_retirement(&driver, school),
                if driver.phase >= 2 {
                    &self.items.events
                } else {
                    &[]
                },
                pulling,
            )
            .map(|passed| Verdict { passed, elapsed_ms });
        Ok(Frame {
            driver,
            cues,
            verdict,
        })
    }
}

/// The slot exercises share the magnet drill's stationary post and layout.
#[cfg(feature = "desktop")]
pub(super) fn mount_magnet(
    client: &mut Client<'_>,
    track: &str,
    media: &mut ItemMedia,
) -> Result<(), String> {
    let graph = parse_track(&client.read_track(track)?.bytes)?;
    let layout = Layout::read(&graph, Drill::Magnet)?;
    let target = &layout.targets[0];
    media
        .models
        .insert("target".into(), "stage_/riderSchoolItem/iron.1s".into());
    media.targets = vec![true];
    media.positions = vec![[0.; 3], target.pos];
    media.poses = vec![crate::item_media::matrix([0.; 3]), target.anchor];
    Ok(())
}

#[cfg(feature = "desktop")]
impl Field {
    pub(super) fn media(&self, client: &mut Client<'_>, track: &str) -> Result<ItemMedia, String> {
        let mut media = self.bank.lesson_media(client, track)?;
        media.models.insert("target".into(), self.models[0].clone());
        let series = self.drill == Drill::Series;
        if series {
            media
                .models
                .insert("school-iron".into(), self.models[1].clone());
        }
        // These are fixed recipients in resolver order, never extra drivers.
        // Reuse the exact transforms that control aim, pull and impact.
        let targets = &self.layout.targets;
        media.targets = vec![true; targets.len() - usize::from(series)];
        for (i, target) in targets.iter().enumerate() {
            media.positions[i + 1] = target.pos;
            media.poses[i + 1] = target.anchor;
        }
        Ok(media)
    }

    pub(super) fn item_view(
        &mut self,
        media: &mut ItemMedia,
        now: u32,
    ) -> Result<game::ItemView, String> {
        let mut view = self.items.presentation();
        // A successful hit can end the exercise on this very tick. The
        // objective is frozen but its already started effects still age.
        view.now = now;
        view.active.retain(|row| now < row.until);
        for (i, visible) in media.targets.iter_mut().enumerate() {
            *visible = !self.script.removed(i);
            media.poses[i + 1] = self.layout.targets[i].anchor;
        }
        for row in &view.active {
            let Some(index) = row
                .target
                .checked_sub(1)
                .filter(|&i| i < media.targets.len())
            else {
                continue;
            };
            if !matches!(row.phase.as_str(), "hit" | "small" | "sub") {
                continue;
            }
            let ItemReaction::Hit {
                motion: Some((scene, node)),
                life_ms,
                ..
            } = self.bank.motion.command(
                row.item,
                &row.phase,
                row.at,
                row.until.saturating_sub(row.at),
            )
            else {
                continue;
            };
            let age = now.saturating_sub(row.at);
            if age < life_ms {
                let sample = self.grid.sample_item_motion(scene, node, age)?;
                media.poses[row.target] = openkart_simulation::app_runtime::matrix_multiply(
                    self.layout.targets[index].anchor,
                    sample,
                );
                media.targets[index] = true;
            }
        }
        Ok(view)
    }
}

#[cfg(test)]
mod tests;
