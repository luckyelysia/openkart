//! Item pack assembly and presentation shared by races and missions.
//! Callers supply the draw pool and any mission-specific gear and targets.
#[cfg(any(feature = "desktop", test))]
use crate::assets::read_pack_document;
use crate::assets::{rows, table_attr as attr, Client};
#[cfg(test)]
use crate::item_tables::draw;
use crate::item_tables::{
    self,
    definition::{self, Profile},
    model_path, number, table, ItemTables, RiderTable, UnresolvedRewards,
};
#[cfg(test)]
use crate::{
    assets::{document, required, token},
    RacePack, Region,
};
use openkart_rules::item_presentation::{
    identity_mat4, place_world_matrix,
    projectile::{item_cube_anchor, mat4_set_position},
};
use openkart_rules::race_items::{Draws, Item, ItemRules, ItemView, STORY_SEATS};
#[cfg(test)]
use openkart_rules::{
    item_presentation::{FlightKind, ItemFlightState},
    race_items::{self as game, slot_icon, Action, ItemState, Racer},
};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
#[cfg(test)]
use std::path::Path;

#[cfg(feature = "desktop")]
mod action_cursor;
mod audio;
mod gear;
#[cfg(test)]
mod icons;
#[cfg(test)]
mod sweep;
mod visuals;
use visuals::Visual;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

type Point = [f64; 3];
const SOUND_WINDOW_MS: u32 = 250;
pub(crate) struct Cube {
    pub pos: Point,
    pub ready: u32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Story,
    Grid,
    #[cfg(feature = "desktop")]
    Display,
}

/// Pack assembly. A grid takes the rules and motion, a display takes only media.
pub(crate) struct RaceItems {
    purpose: Purpose,
    pub rules: ItemRules,
    pub media: ItemMedia,
    pub motion: crate::item_motion::MotionBank,
    pool: Vec<String>,
    unresolved_rewards: UnresolvedRewards,
}

#[derive(Default)]
pub(crate) struct ItemMedia {
    cloud_alpha: Option<f32>,
    #[cfg(feature = "desktop")]
    pub animal_icon: Option<u16>,
    #[cfg(feature = "desktop")]
    pub opening_slot: bool,
    #[cfg(any(feature = "desktop", test))]
    repaint_owners: u16,
    #[cfg(feature = "desktop")]
    pub water_textures: BTreeSet<String>,
    pub teams: bool,
    story: bool,
    explicit_fly_actions: bool,
    pub(crate) ordinary_p3563_room_display: bool,
    last_action: [u64; STORY_SEATS],
    balloon_state: [Option<u32>; STORY_SEATS],
    released: [Vec<u32>; STORY_SEATS],
    pub cubes: Vec<Cube>,
    pub story_single_use_cubes: bool,
    pub targets: Vec<bool>,
    #[cfg(feature = "desktop")]
    pub suppress_rear_warning: bool,
    // Effect anchors can occupy extra slots after the actual drivers.
    #[cfg(feature = "desktop")]
    pub inset_driver_count: Option<usize>,
    pub positions: Vec<Point>,
    pub view: ItemView,
    pub poses: Vec<[f64; 16]>,
    visuals: BTreeMap<String, Visual>,
    /// Listener in starting grid order. For spectators this can change without
    /// remounting actors or granting a driver's personal HUD.
    pub focus: usize,
    pub spectator: bool,
    last_sound: Option<u64>,
    pub models: BTreeMap<String, String>,
    pub sounds: BTreeMap<String, String>,
    pub cues: Vec<String>,
    cube_ms: u32,
}

impl ItemMedia {
    pub(crate) fn driver_slot(&self) -> Option<usize> {
        (!self.spectator).then_some(self.focus)
    }

    pub(crate) fn hides_vehicle(&self, slot: usize) -> bool {
        match self.driver_slot() {
            Some(local) => self.view.hidden(local, slot),
            None => self.view.invisible(slot),
        }
    }
}

// Archive and decoder errors may include host paths. Only carry the failure
// category past the lookup boundary and identify sources by pack labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResourceIssue {
    Missing,
    ReadError,
    Corrupt,
    Incompatible(&'static str),
    SceneError,
}

pub(crate) fn resource<T>(result: Result<Option<T>, String>) -> Result<T, ResourceIssue> {
    result
        .map_err(|_| ResourceIssue::ReadError)?
        .ok_or(ResourceIssue::Missing)
}

pub(crate) fn label(value: &str) -> &str {
    if !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        value
    } else {
        "<invalid>"
    }
}

impl std::fmt::Display for ResourceIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("missing"),
            Self::ReadError => f.write_str("read-error"),
            Self::Corrupt => f.write_str("corrupt"),
            Self::Incompatible(reason) => write!(f, "incompatible reason={reason}"),
            Self::SceneError => f.write_str("scene-error"),
        }
    }
}

impl ResourceIssue {
    pub(crate) fn message(self, source: &str, stage: &str, fallback: &str) -> String {
        format!("item resource source={source} stage={stage} cause={self} fallback={fallback}")
    }

    fn new_warning(self, source: &str, stage: &str, fallback: &str) -> Option<String> {
        // Repeated placements and display rebuilds can share a resource.
        static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
        let message = self.message(source, stage, fallback);
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        seen.insert(message.clone()).then_some(message)
    }

    pub(crate) fn warn(self, source: &str, stage: &str, fallback: &str) {
        if let Some(message) = self.new_warning(source, stage, fallback) {
            eprintln!("{message}");
        }
    }
}

#[test]
fn resource_warnings_deduplicate_by_source_stage_cause_and_fallback() {
    let read = resource::<()>(Err("/private/test/pack: failed".into())).unwrap_err();
    assert_eq!(read, ResourceIssue::ReadError);
    let warn =
        |issue: ResourceIssue, fallback| issue.new_warning("test-item", "item.bml", fallback);
    assert_eq!(
        warn(read, "none").unwrap(),
        "item resource source=test-item stage=item.bml cause=read-error fallback=none"
    );
    assert!(warn(read, "none").is_none());
    assert!(warn(read, "alternate").is_some());
    assert!(warn(ResourceIssue::Missing, "none").is_some());
    assert!(warn(ResourceIssue::Corrupt, "none").is_some());
    assert!(warn(ResourceIssue::Incompatible("item-type"), "none").is_some());
    assert_eq!(label("/private/test/pack"), "<invalid>");
    assert_eq!(label(r"C:\private\test\pack"), "<invalid>");
}

fn anchor([x, y, z]: Point, now: u32) -> [f64; 16] {
    place_world_matrix(item_cube_anchor([x, -z, y], now.into()))
}
pub(crate) fn matrix([x, y, z]: Point) -> [f64; 16] {
    let mut m = identity_mat4();
    mat4_set_position(&mut m, [x, -z, y]);
    m
}
pub(crate) fn kart_pose(
    [x, y, z]: Point,
    [rx, ry, rz]: Point,
    [fx, fy, fz]: Point,
    [ux, uy, uz]: Point,
) -> [f64; 16] {
    openkart_simulation::race_driver::Driver::kart_anchor_from_client(
        [x, -z, y],
        [[rx, -rz, ry], [-fx, fz, -fy], [ux, -uz, uy]],
        false,
    )
}

impl ItemMedia {
    pub(crate) fn release(&mut self, slot: usize) {
        self.released[slot].push(15);
    }

    // A display rebuild belongs to the same feed. A new race starts with a
    // new feed, and a local Retry starts with reset().
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn resume_from(&mut self, previous: &mut Self) {
        self.last_action = previous.last_action;
        self.last_sound = previous.last_sound;
        self.released = std::mem::take(&mut previous.released);
    }

    pub(crate) fn reset(&mut self) {
        for c in &mut self.cubes {
            c.ready = 0
        }

        self.balloon_state = [Some(0); STORY_SEATS];
        self.released.iter_mut().for_each(Vec::clear);
        self.positions[0] = [0.; 3];
        self.targets.fill(true);
        self.last_action.fill(0);
        self.last_sound = None;
        self.view = ItemView::default();
        self.cues.clear();
    }
}

impl RaceItems {
    #[cfg(test)]
    pub(crate) fn field(
        c: &mut Client<'_>,
        track: &str,
        kart: &str,
        n: usize,
        boxes: &[Point],
        teams: bool,
    ) -> Result<Self, String> {
        let id = crate::host::bootstrap::kart_item_identity(c, kart)?
            .ok_or("missing kart item identity")?
            .0;
        Self::field_for_kart(c, track, id, n, boxes, teams, Purpose::Story)
    }
    #[cfg(test)]
    pub(crate) fn field_for_kart(
        c: &mut Client<'_>,
        track: &str,
        id: u16,
        n: usize,
        boxes: &[Point],
        teams: bool,
        purpose: Purpose,
    ) -> Result<Self, String> {
        Self::field_for_grid(c, track, vec![id; n], boxes, teams, purpose)
    }
    #[cfg(test)]
    pub(crate) fn field_for_grid(
        c: &mut Client<'_>,
        track: &str,
        karts: Vec<u16>,
        boxes: &[Point],
        teams: bool,
        purpose: Purpose,
    ) -> Result<Self, String> {
        Self::field_with_openings(c, track, karts, boxes, teams, purpose, &[])
    }

    pub(crate) fn field_with_openings(
        c: &mut Client<'_>,
        track: &str,
        karts: Vec<u16>,
        boxes: &[Point],
        teams: bool,
        purpose: Purpose,
        openings: &[Option<Item>],
    ) -> Result<Self, String> {
        let mut bank = Self::for_field(c, track, karts, teams, purpose, openings)?;
        if boxes.is_empty() {
            let asset = c.read_track(track)?;
            bank.prepare(&openkart_resources::parse_track(&asset.bytes)?)?;
        } else {
            bank.place(boxes.to_vec());
        }
        Ok(bank)
    }

    fn for_field(
        c: &mut Client<'_>,
        track: &str,
        karts: Vec<u16>,
        teams: bool,
        purpose: Purpose,
        openings: &[Option<Item>],
    ) -> Result<Self, String> {
        let game_type = if teams { "ItemTeam" } else { "ItemIndi" };
        // A selected grant belongs to one seat, even when two drivers use the same kart.
        let openings = if purpose == Purpose::Story {
            &[][..]
        } else {
            openings
        };
        let fallback: Vec<_> = karts
            .iter()
            .enumerate()
            .filter_map(|(i, &id)| openings.get(i).copied().flatten().is_none().then_some(id))
            .collect();
        let mut tables = ItemTables::load(
            c,
            track,
            game_type,
            (purpose != Purpose::Story).then_some(&fallback),
        )?;
        tables.focus_opening = openings.first().copied().flatten().is_some();
        let mut pool = item_tables::field_pool(c, teams)?;
        // Extend resource dependencies only. Cube draws remain independent.
        pool.0
            .extend(openings.iter().flatten().map(|item| item.name().to_owned()));
        let (mut bank, _) = Self::from_tables(c, track, karts, teams, purpose, tables, pool)?;
        // Lesson displays also use from_tables, but only a room display
        // consumes the ordinary grid's receiver events here.
        #[cfg(feature = "desktop")]
        {
            bank.media.ordinary_p3563_room_display = purpose == Purpose::Display
                && c.is_p3563()
                && bank.rules.mode == openkart_rules::race_items::ItemMode::Ordinary;
        }
        bank.load_gear(c)?;
        Ok(bank)
    }

    pub(crate) fn from_tables(
        c: &mut Client<'_>,
        track: &str,
        karts: Vec<u16>,
        teams: bool,
        purpose: Purpose,
        tables: ItemTables,
        (pool, draws): (Vec<String>, Draws),
    ) -> Result<(Self, RiderTable), String> {
        let ItemTables {
            mode,
            bonuses,
            accessories,
            unresolved_rewards,
            focus_opening: _focus_opening,
        } = tables;
        if pool.is_empty() {
            return Err("empty story item pool".into());
        }
        let defs = BTreeMap::new();
        let mut models = BTreeMap::new();
        let mut sounds = BTreeMap::new();
        #[cfg(feature = "desktop")]
        let opening_slot = purpose == Purpose::Display
            && (_focus_opening
                || karts
                    .first()
                    .and_then(|id| bonuses.get(id))
                    .is_some_and(|b| !b.opening.is_empty()));
        #[cfg(feature = "desktop")]
        if opening_slot {
            // The middle of the numbered cue name is localized.
            let mut clips = c
                .entries_with_prefix("sound_/fx/charger")?
                .into_iter()
                .filter(|p| p.starts_with("sound_/fx/charger/05_") && p.ends_with("_Large.ogg"));
            if let (Some(path), None) = (clips.next(), clips.next()) {
                sounds.insert("opening-slot".into(), path);
            }
        }
        let cube = table(c, "itemCube")?;
        let (radius, cube_ms, eaten) = item_tables::cube_parameters(&cube)?;
        if purpose != Purpose::Grid {
            let prefix = track.split('_').next().unwrap_or_default();
            let region = c.region().to_ascii_lowercase();
            // A registered course theme overrides the folder prefix. Texture
            // lists and music themes are independent of the item cube.
            let theme = if purpose == Purpose::Story && c.is_p2626() {
                c.p2626_track_theme(track)?.unwrap_or(prefix)
            } else {
                prefix
            }
            .to_owned();
            for locale in [&region, "zz"] {
                let path = format!("item/itemCube/{theme}/{locale}/itemCube.1s");
                if c.find_exact(&path)?.is_some() {
                    models.insert("cube".into(), path);
                    break;
                }
            }
            if let Some(p) = model_path(c, "itemCube", eaten, &["fired"]) {
                models.insert("eaten".into(), p);
            }
            if let Some(p) = audio::row_sound(c, "itemCube", eaten) {
                sounds.insert("eaten".into(), p);
            }
        }
        let mut balloon_lives = [0; 2];
        if let Ok(t) = table(c, "balloon") {
            for (i, state) in item_tables::balloon_states(&t).into_iter().enumerate() {
                if let Some(r) = state {
                    balloon_lives[i] = number(r, "life").unwrap_or_default();
                    if purpose == Purpose::Grid {
                        continue;
                    }
                    if let Some(p) = audio::row_sound(c, "balloon", r) {
                        sounds.insert(format!("balloon-{i}"), p);
                    }
                }
            }
        }
        let n = karts.len();
        let ordinary_p3563 = purpose != Purpose::Story
            && mode == openkart_rules::race_items::ItemMode::Ordinary
            && c.is_p3563();
        let result = Self {
            purpose,
            pool,
            unresolved_rewards,
            motion: Default::default(),
            rules: ItemRules {
                mode,
                ordinary_p3563,
                // Only ordinary solo and team races in these packs go straight to a hit.
                siren_kart_roll: purpose == Purpose::Story
                    || !(c.is_p1141_to_p1616() || c.is_p2626()),
                balloon: None,
                balloon_lives,
                bonuses,
                karts,
                gear: vec![Default::default(); n],
                draws,
                defs,
                cube_ms,
                radius,
                cubes: vec![],
            },
            media: ItemMedia {
                #[cfg(feature = "desktop")]
                opening_slot,
                teams,
                story: purpose == Purpose::Story,
                #[cfg(feature = "desktop")]
                suppress_rear_warning: purpose == Purpose::Story && c.is_p3563(),
                explicit_fly_actions: ordinary_p3563,
                models,
                sounds,
                cube_ms,
                #[cfg(feature = "desktop")]
                inset_driver_count: Some(n),
                poses: vec![identity_mat4(); n],
                positions: vec![[0.; 3]; n],
                ..Default::default()
            },
        };
        Ok((result, accessories))
    }

    #[cfg(test)]
    pub(crate) fn pool(&self) -> &[String] {
        &self.pool
    }

    #[cfg(test)]
    pub(crate) fn load_all_gear(&mut self, c: &mut Client<'_>) -> Result<(), String> {
        self.pool.extend(draw::read(c, "team2")?.names().cloned());
        self.rules.karts = self.rules.bonuses.keys().copied().collect();
        self.load_gear(c)
    }

    pub(crate) fn load_gear(&mut self, c: &mut Client<'_>) -> Result<(), String> {
        #[cfg(feature = "desktop")]
        if let Some(&kart) = self
            .rules
            .karts
            .first()
            .filter(|_| self.purpose != Purpose::Grid)
        {
            self.media.animal_icon = gear::animal_icon(c, kart)?;
        }
        let needed = item_tables::reachable(
            &self.pool,
            self.rules
                .karts
                .iter()
                .filter_map(|id| self.rules.bonuses.get(id)),
        );
        #[cfg(feature = "fixture-injection")]
        let needed = {
            // Inventory grants can name an item outside this mission's draw pool.
            let mut needed = needed;
            if let Ok(script) = std::env::var("OPENKART_CAPTURE_ITEMS") {
                for row in script.split(',') {
                    if let Some(name) = row.split(':').nth(2) {
                        if let Ok(item) = serde_json::from_value::<Item>(serde_json::json!(name)) {
                            needed.insert(item.name().into());
                            for kart in &self.rules.karts {
                                if let Some((timer, _)) =
                                    self.rules.bonuses.get(kart).and_then(|b| b.fly_timer(item))
                                {
                                    needed.insert(timer.name().into());
                                }
                            }
                        }
                    }
                }
            }
            needed
        };
        self.unresolved_rewards.check(&self.rules.karts, &needed)?;
        self.load_items(c, needed.into_iter().collect())
    }

    pub(crate) fn load_items(
        &mut self,
        c: &mut Client<'_>,
        required: Vec<String>,
    ) -> Result<(), String> {
        let media = self.purpose != Purpose::Grid;
        let guard = media.then(|| visuals::guard_model(c)).flatten();
        for name in required {
            if self.rules.defs.contains_key(&name)
                || matches!(name.as_str(), "booster" | "animalBooster")
            {
                continue;
            }
            let docs = definition::sources(c, &name)?;
            let profiles: Vec<_> = docs
                .iter()
                .map(|(root, index, doc)| Profile::new(root, *index, doc))
                .collect();
            let def = definition::parse(&name, &profiles)?;
            if matches!(self.purpose, Purpose::Story | Purpose::Grid) {
                // Only the attached fly bomb replaces the main reaction.
                // A magnet's additional shield has no victim motion.
                let source = if name == "waterbombFly" {
                    profiles.last()
                } else {
                    profiles.first()
                }
                .ok_or_else(|| format!("{name}: missing hit profile"))?;
                self.motion
                    .0
                    .insert(name.clone(), crate::item_motion::Reactions::load(c, source));
            }
            if media {
                for profile in &profiles {
                    audio::bind(
                        c,
                        &mut self.media.sounds,
                        &name,
                        profile,
                        self.media.ordinary_p3563_room_display,
                    );
                    self.media.bind_models(c, &name, profile, self.purpose);
                }
                self.media.finish_models(
                    c,
                    &name,
                    profiles[0].root,
                    def.life("small") != 0,
                    guard.as_deref(),
                );
            }
            self.rules.defs.insert(name, def);
        }
        Ok(())
    }

    pub fn select_kart(&mut self, c: &mut Client<'_>, id: u16) -> Result<(), String> {
        self.rules.karts[0] = id;
        self.load_gear(c)
    }
    pub fn prepare(&mut self, g: &openkart_resources::AssetGraph) -> Result<(), String> {
        self.place(openkart_resources::track_admission::story_cubes(g).map_err(|e| e.to_string())?);
        Ok(())
    }
    fn place(&mut self, points: Vec<Point>) {
        if self.purpose != Purpose::Grid {
            self.media.cubes = points.iter().map(|&pos| Cube { pos, ready: 0 }).collect();
        }
        self.rules.cubes = points;
    }
}
