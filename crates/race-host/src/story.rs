//! Local scenario selection. Story records never enter the time-trial leaderboard.
use crate::{
    assets::{document, required, rows, table_attr as attr, token, Client},
    host::ghost::GhostPlayback,
    host::{ghost::GhostSampler, RaceEngine},
    NativeSession, RacePack, Region,
};
use openkart_race_hud::finish::FinishOutcome;
mod admission;
mod audit;
pub(crate) mod devil;
pub(crate) mod errata;
#[cfg(feature = "desktop")]
pub(crate) mod hud;
pub(crate) mod items;
pub(crate) mod pilot;
pub use audit::audit;
#[cfg(test)]
mod outcomes;
mod path;
mod pursuit;
mod zone;
#[cfg(feature = "desktop")]
pub(crate) const CHECKPOINT_CUE: (u32, u32) = (u32::MAX, u32::MAX);

use openkart_rules::ai::{Path as AiPath, Point, V};
use openkart_rules::lifecycle_rules::{
    checkpoint::{Checkpoint, CheckpointKind, CheckpointSurface},
    knockout::{Knockout, KnockoutMode},
};
use openkart_rules::scenario_ai::{
    ActorSource, Configuration, ScenarioObservation, ScenarioRequest, Start,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

fn track_asset(track: &str, p2626: bool) -> String {
    if let Some(base) = track
        .strip_suffix("_crz")
        .filter(|base| p2626 && crate::assets::p2626_crazy_course(base))
    {
        return format!("{base}:track_crz");
    }
    match track.strip_suffix("_rvs") {
        Some(base) => format!("{base}:track_rvs"),
        None => track.to_string(),
    }
}
fn ai_paths(c: &mut Client<'_>, track: &str) -> Result<Vec<AiPath>, String> {
    let bytes: Vec<_> = track.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let hash = match openkart_archive::checksum(&bytes, 0) {
        0 => 1,
        u32::MAX => 2,
        v => v,
    };
    let mut paths = Vec::new();
    for i in 1..=32 {
        let key = format!("track_/common/aiPath/{track}_{i}.kap");
        let Some(file) = c.find_exact(&key)? else {
            break;
        };
        let path = openkart_resources::ai::decode_path(&file.bytes, hash)
            .map_err(|e| format!("{key}: {e}"))?;
        if !AiPath::POINT_COUNT.contains(&path.points.len()) {
            return Err(format!("invalid AI path {key}"));
        }
        paths.push(AiPath {
            points: path
                .points
                .into_iter()
                .map(|p| Point {
                    position: V::read(&p.position),
                    direction: V::read(&p.direction),
                })
                .collect(),
            lap_markers: path.lap_markers,
        });
    }
    if paths.is_empty() || paths.len() == 32 {
        return Err(format!("missing or excessive AI paths for {track}"));
    }
    Ok(paths)
}

pub(crate) fn root(client: &Client<'_>) -> String {
    format!("zeta_/{}/scenario", client.region().to_ascii_lowercase())
}

// A step's menu metadata can omit difficulties. Read the selected definition.
fn definition_kind(step: &Value) -> Result<Option<&'static str>, String> {
    // A drive definition alone cannot distinguish StayZone from TimeAttack.
    let kind = required(step, "type")?;
    Ok(match kind {
        "1" | "3" | "15" => None,
        "4" if attr(step, "mode") == Some("multi") => None,
        "4" => {
            return Err(format!(
                "unsupported story type 4 mode {:?}",
                attr(step, "mode")
            ));
        }
        "31" => Some("knockout"),
        "32" => Some("checkPoint"),
        "34" | "35" => Some("aiKart"),
        "30" | "36" | "37" => Some("drive"),
        _ => return Err(format!("unsupported story type {kind:?}")),
    })
}

fn game_speed(doc: &Value) -> Option<&str> {
    rows(doc, "BaseParam")
        .next()
        .and_then(|row| attr(row, "gameSpeed"))
        .filter(|s| !s.is_empty())
}

// gameSpeed is a protocol channel, distinct from the license-era levelSpec.
fn story_speed(raw: &str, legacy_series: bool) -> Result<crate::SpeedGrade, String> {
    let selector = raw
        .parse::<u8>()
        .map_err(|_| format!("invalid gameSpeed {raw:?}"))?;
    crate::SpeedGrade::ALL
        .into_iter()
        .find(|grade| {
            if legacy_series {
                grade.historical_s_selector() == Some(selector)
            } else {
                grade.available_in(true) && grade.speed_type() == selector
            }
        })
        .ok_or_else(|| format!("unsupported gameSpeed {raw:?}"))
}

fn mission_mode(doc: &Value) -> Result<&Value, String> {
    doc["children"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] != "BaseParam"))
        .ok_or_else(|| "missing story mode".into())
}

/// Chapter queries expose all difficulty decisions in `admissions`. Only
/// admitted difficulties get a launch selector in the `levels` list.
pub fn list(dir: &Path, region: Region, chapter: Option<&str>) -> Result<Vec<Value>, String> {
    if let Some(ch) = chapter {
        token(ch)?;
        let (mut pack, catalog) = RacePack::discover(dir, region, &mut |_| {})?;
        return admission::Checks::default().chapter(&mut pack, &catalog, ch);
    }
    let mut c = Client::open_with_region(dir, region)?;
    let base = root(&c);
    let doc = document(&mut c, &format!("{base}/scenario.bml"))?;
    rows(&doc, "Chapter")
        .map(|r| {
            let id = token(required(r, "name")?)?;
            Ok(json!({
                "id": id, "title": attr(r,"title"), "goal": attr(r,"howToClear"),
                "type":attr(r,"type"), "synopsis":attr(r,"synopsis"), "levels":[],
                "querySelector": format!("list:{id}")
            }))
        })
        .collect()
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zone: Option<zone::Status>,
    pub mission: String,
    pub title: String,
    pub goal: String,
    pub kind: String,
    pub limit_ms: Option<u32>,
    pub collisions: u32,
    pub opponents: usize,
    pub ai_paths: usize,
    pub lead_m: Option<f64>,
    pub passed: Option<bool>,
    pub reason: Option<&'static str>,
    pub distance_m: Option<f64>,
    pub collision_limit: Option<u32>,
    pub checkpoint_speed: Option<[f64; 2]>,
    pub checkpoints: u32,
    pub retired: Vec<usize>,
    pub finish_ms: Option<u32>,
    /// Signed elapsed time from the common start for a successful pursuit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_since_base_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<items::Stats>,
}
pub(crate) struct StoryTrack {
    pub sections: Vec<String>,
    pub sequences: Vec<Option<u32>>,
    pub start: Start,
    pub surfaces: Vec<String>,
    pub road_surfaces: Vec<String>,
    pub moving_roads: Vec<u32>,
    pub obstacles: Vec<u32>,
}

struct StoryFleet {
    drivers: Vec<ActorSource>,
    paths: Arc<[AiPath]>,
}

impl StoryFleet {
    fn configuration(&self, track: &StoryTrack, total_laps: u32) -> Configuration {
        Configuration {
            drivers: self.drivers.clone(),
            total_laps,
            start: track.start.clone(),
            paths: Arc::clone(&self.paths),
            moving_roads: track.moving_roads.clone(),
            obstacles: track.obstacles.clone(),
            road_surfaces: track.road_surfaces.clone(),
            surfaces: track.surfaces.clone(),
            exam: String::new(),
        }
    }
}

/// Render-only selectors, kept out of the fleet and item configuration.
#[cfg(feature = "desktop")]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct NpcAppearance {
    pub uniform: Option<std::num::NonZeroU16>,
    pub mini: bool,
    pub balloon: Option<std::num::NonZeroU16>,
}

#[cfg(feature = "desktop")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum NpcVisuals {
    Disabled,
    Rider,
    RiderAndEx,
    RiderAndBalloon,
}

#[cfg(feature = "desktop")]
impl NpcVisuals {
    fn for_client(client: &Client<'_>) -> Self {
        if client.pack_region() != "cn" || client.region() != "cn" {
            return Self::Disabled;
        }
        if client.is_p2626() {
            Self::RiderAndBalloon
        } else if client.is_p3563() {
            Self::RiderAndEx
        } else if client.is_p872() || client.legacy_time_attack().is_some() {
            Self::Rider
        } else {
            Self::Disabled
        }
    }
}

#[cfg(feature = "desktop")]
fn npc_appearances(
    visuals: NpcVisuals,
    step: &Value,
    mode: &Value,
    level: &Value,
) -> Vec<NpcAppearance> {
    let supported = match attr(step, "type") {
        Some("34") => visuals != NpcVisuals::Disabled,
        Some("35") => visuals == NpcVisuals::RiderAndEx,
        _ => false,
    };
    if !supported || mode["name"] != "AiKart" {
        return Vec::new();
    }
    let mini = attr(mode, "miniNpc") == Some("true");
    rows(level, "AiKart")
        .map(|seat| NpcAppearance {
            mini,
            balloon: if visuals == NpcVisuals::RiderAndBalloon {
                attr(seat, "balloonId").and_then(|s| s.parse().ok())
            } else {
                None
            },
            uniform: attr(seat, "uniformId").and_then(|s| s.parse().ok()),
        })
        .collect()
}

#[cfg_attr(test, derive(Default))]
pub struct Mission {
    #[cfg(feature = "desktop")]
    pub(crate) npc_appearances: Vec<NpcAppearance>,
    pub test_drive: bool,
    pub test_idle: bool,
    pub(crate) pilot_cap: f64,
    #[cfg(feature = "desktop")]
    pub(crate) hide_minimap: bool,
    #[cfg(feature = "desktop")]
    pub(crate) screen_image: bool,
    check_wrong_way: bool,
    devil: Option<(u32, u32)>,
    zone: Option<zone::Zone>,
    pub(crate) checkpoint: Option<Checkpoint>,
    initial_limit: Option<u32>,
    knockout: Option<Knockout>,
    rivals: Vec<GhostSampler>,
    pub(crate) actors: Vec<Value>,
    #[cfg(feature = "desktop")]
    pub(crate) hud_drivers: Vec<hud::Driver>,
    #[cfg(feature = "desktop")]
    pub(crate) nine_seat_hud: bool,
    pub(crate) rider_results: Vec<(u32, FinishOutcome)>,
    pub speed: Option<crate::SpeedGrade>,
    // Only a pack-authored drive definition can grant this selection.
    p2626_s4_kart: Option<u16>,
    last_tick: Option<(u32, u32)>,
    pub report: Report,
    pub track: String,
    track_issue: Option<(String, String)>,
    pub laps: u32,
    pub kart: Option<u16>,
    pub character: Option<u16>,
    pub(crate) opponent: Option<GhostPlayback>,
    pursuit: Option<pursuit::StoryPursuit>,

    fleet: Option<StoryFleet>,
    pub(crate) items: Option<items::StoryItems>,
}

/// Return the driving stop for this step and the latched mission verdict.
/// Judge the crossing even on a finished frame. A redraw retains the verdict
/// without emitting a second early stop.
pub(super) fn post_step<E: RaceEngine>(
    mission: Option<&mut Mission>,
    session: &mut NativeSession<E>,
) -> Result<(bool, Option<bool>), String> {
    let Some(mission) = mission else {
        return Ok((session.last.finished, None));
    };
    let finished = mission.update(session)? || session.last.finished;
    Ok((finished, mission.report.passed))
}

impl Mission {
    /// Pin the initial route choices before the fixture creates its fleet.
    #[cfg(all(feature = "desktop", feature = "fixture-injection"))]
    pub(crate) fn set_fixture_paths(&mut self, paths: &[usize]) -> Result<(), String> {
        let fleet = self.fleet.as_mut().ok_or("Missing fixture fleet")?;
        if paths.len() != fleet.drivers.len()
            || paths.iter().any(|&i| i >= fleet.paths.len())
            || fleet.drivers.iter().any(|d| d.path_override.is_none())
        {
            return Err("Expected one valid Ex path per opponent".into());
        }
        for (driver, &path) in fleet.drivers.iter_mut().zip(paths) {
            driver.path_override = Some(path);
        }
        Ok(())
    }

    /// Resolve authored speeds separately from the pack's selectable grades.
    pub fn resolve_speed(
        &self,
        catalog: &crate::Catalog,
        requested: Option<crate::SpeedGrade>,
    ) -> Result<crate::SpeedGrade, String> {
        if self.p2626_s4_kart.is_some() && self.speed == Some(crate::SpeedGrade::S4) {
            return Ok(crate::SpeedGrade::S4);
        }
        catalog.resolve_speed(self.speed.or(requested).map(|grade| grade.as_str()))
    }

    /// Load a prepared mission without exposing its fixed speed to standalone races.
    pub fn load_race(
        self,
        pack: RacePack,
        kart: &str,
        character: &str,
        options: crate::RaceOptions,
        equipment: crate::RaceEquipmentSelection,
        p872_stock_path: Option<&Path>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<crate::Race, String> {
        let purpose = self.p2626_s4_kart.map_or(
            crate::LegacySelection::Standalone,
            crate::LegacySelection::StoryS4,
        );
        let mut race = crate::Race::load_selection(
            pack,
            &self.track,
            kart,
            character,
            options,
            Some(equipment),
            p872_stock_path,
            progress,
            purpose,
            None,
        )?;
        race.attach_story(self)?;
        Ok(race)
    }

    /// Set the StayZone target sequence before attaching the mission.
    /// Each restart draws the next target. Other missions ignore this seed.
    pub fn set_zone_seed(&mut self, seed: u64) {
        if let Some(zone) = &mut self.zone {
            zone.set_seed(seed);
        }
    }

    /// Complete admission against the launch catalog, including the authored
    /// course, fixed equipment, opponents and stage-specific track features.
    pub fn resolve_track(&self, catalog: &crate::Catalog) -> Result<String, String> {
        let (folder, stem) = self.track.split_once(':').unwrap_or((&self.track, "track"));
        if !catalog
            .entries(crate::AssetKind::Track)
            .iter()
            .any(|a| a.id.eq_ignore_ascii_case(folder))
        {
            return Err(format!(
                "story {} requires the missing track model {folder}/{stem}.1s",
                self.report.mission
            ));
        }
        let track = catalog.resolve(crate::AssetKind::Track, &self.track)?;
        self.check_assets(catalog)?;
        Ok(track)
    }
    pub(crate) fn prepare(&mut self, graph: &openkart_resources::AssetGraph) -> Result<(), String> {
        if let Some(zone) = &mut self.zone {
            zone.bind(graph)?;
        }
        if let Some(items) = &mut self.items {
            items.prepare(graph)?;
        }
        Ok(())
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn restart(&mut self) -> Result<(), String> {
        self.last_tick = None;
        self.hud_drivers.fill(hud::Driver::default());
        self.rider_results.clear();
        if let Some(z) = &mut self.zone {
            z.reset();
            self.report.zone = None;
        }
        self.report.reset_progress(self.initial_limit);
        for r in &mut self.rivals {
            r.reset()?
        }
        if let Some(k) = &mut self.knockout {
            k.reset();
        }
        if let Some(cp) = &mut self.checkpoint {
            cp.reset();
        }
        self.report.collisions = 0;
        if let Some(items) = &mut self.items {
            items.reset();
            self.report.items = Some(Default::default());
        }
        self.report.lead_m = None;
        if let Some(pursuit) = &mut self.pursuit {
            pursuit.reset()?
        }
        Ok(())
    }
    pub(crate) fn update<E: RaceEngine>(
        &mut self,
        session: &mut NativeSession<E>,
    ) -> Result<bool, String> {
        // The desktop prompt and the wrong-way sound share this observation.
        if !self.check_wrong_way {
            session.last.wrong_way_since = None;
        }
        let tick = (
            session.last.revision.generation,
            session.last.revision.simulation,
        );
        if self.last_tick.replace(tick) == Some(tick) {
            return Ok(false);
        }
        let obs = &session.last.clone();
        if let Some(items) = self.items.as_ref().filter(|i| i.attack) {
            if obs.elapsed_ms <= 0.
                || self.report.passed.is_some()
                || self.report.expired(obs.elapsed_ms)
            {
                items.publish_slot(session, self.report.items.as_mut().unwrap());
            }
            session.story_items_active = true;
        }
        let time = obs.results.map_or(obs.elapsed_ms, |r| r.finish_ms);
        if self.report.passed.is_some() {
            return Ok(false);
        }
        if let Some(pursuit) = &mut self.pursuit {
            return pursuit.update(session, &mut self.report, time);
        }
        if time <= 0. && (self.fleet.is_none() || session.story_fleet.is_some()) {
            return Ok(false);
        }
        // Check the previous deadline before a gate can grant additional time.
        if self.report.expired(time) {
            if self.fleet.is_some() && !self.actors.is_empty() {
                self.rider_results.push((1, FinishOutcome::BeatTarget));
            }
            self.report.resolve(time, obs.finished, false, None);
            return Ok(!obs.finished);
        }
        if let Some((delay, duration)) = self.devil {
            let tag = session
                .story_track
                .as_ref()
                .and_then(|track| track.sections.get(obs.section as usize))
                .map(String::as_str)
                .unwrap_or("");
            session
                .story_steering
                .get_or_insert_with(Default::default)
                .observe(tag, time as u32, delay, duration);
        }
        let mut end = None;
        if let Some(fleet) = &self.fleet {
            let id = match session.story_fleet {
                Some(i) => i,
                None => {
                    let track = session.story_track.as_ref().ok_or("Missing story track")?;
                    let i = session
                        .engine
                        .story_fleet_create(fleet.configuration(track, self.laps))
                        .map_err(|e| e.to_string())?;
                    session.story_fleet = Some(i);
                    session.story_items_active = self.items.is_some();
                    i
                }
            };
            {
                // Local reset protection does not suspend the other racers.
                let racing = obs.phase == 2 && !obs.finished && time > 0.;
                let (eligible, interaction) = if obs.finished || obs.reset_kart_action {
                    (false, false)
                } else {
                    session
                        .engine
                        .story_interaction(session.session, session.race)
                        .map_err(|e| e.to_string())?
                };
                let opponents = session
                    .engine
                    .story_fleet_command(
                        id,
                        ScenarioRequest::story_tick(time as u32, racing, interaction),
                    )
                    .map_err(|e| e.to_string())?
                    .into_observations()?;
                #[cfg(feature = "desktop")]
                for (driver, o) in self.hud_drivers.iter_mut().zip(&opponents) {
                    driver.distance = o.route.distance;
                    driver.marker = self
                        .nine_seat_hud
                        .then(|| hud::marker(o.position, &o.body.matrix));
                }
                // The stage checks the local crossing after the entire fleet.
                // A simultaneous finish supersedes the provisional NPC win,
                // never an earlier verdict or an expired mission deadline.
                if !obs.finished {
                    for (i, o) in opponents.iter().enumerate() {
                        if o.route.lap > self.laps as f64 {
                            self.rider_results
                                .push((i as u32 + 1, FinishOutcome::BeatTarget));
                            end = Some((false, "opponentFinished"));
                        }
                    }
                }
                if let Some(items) = &mut self.items {
                    items.step(
                        session,
                        id,
                        &opponents,
                        eligible,
                        self.report.items.as_mut().unwrap(),
                    )?;
                }
                self.report.lead_m = opponents
                    .iter()
                    .map(|o| (obs.continuous_distance - o.route.distance) / 8.)
                    .reduce(f64::min);
            }
        }
        if time <= 0. {
            return Ok(false);
        }
        if let Some(items) = self.items.as_mut().filter(|i| i.attack) {
            items.attack_step(session, self.report.items.as_mut().unwrap())?;
        }
        if let Some(zone) = &mut self.zone {
            self.report.zone = Some(zone.update(obs.position, time));
        }
        if let Some(cp) = &mut self.checkpoint {
            let sections = &session
                .story_track
                .as_ref()
                .ok_or("Missing checkpoint surfaces")?
                .sections;
            if !cp.is_bound() {
                cp.bind(sections.iter().map(String::as_str))?;
            }
            let tag = sections
                .get(obs.section as usize)
                .map_or("", String::as_str);
            if tag.starts_with("checkPoint") {
                let target = cp.next_speed();
                cp.surface(CheckpointSurface {
                    tag,
                    lap: obs.lap.into(),
                    speed: Some(obs.speed_kmh),
                    elapsed: Some(time.trunc()),
                })?;
                if cp.passed() > self.report.checkpoints {
                    // The success sound belongs to the gate crossing, never the timer.
                    #[cfg(feature = "desktop")]
                    if !cp.failed() {
                        session.last.map_audio_cues.push(CHECKPOINT_CUE);
                    }
                    self.report.checkpoint_speed = target.map(|t| [obs.speed_kmh.trunc(), t]);
                }
                self.report.checkpoints = cp.passed();
                self.report.limit_ms = self.initial_limit.map(|n| n.saturating_add(cp.bonus_ms()));
                if cp.failed() {
                    end = Some((false, "speedBelowTarget"))
                } else if cp.complete() {
                    end = Some((true, "allSpeedGates"))
                }
            }
        }
        if let Some(ko) = &mut self.knockout {
            let mut progress = Vec::with_capacity(self.rivals.len() + 1);
            progress.push((obs.lap as f64, obs.continuous_distance));
            for (i, r) in self.rivals.iter_mut().enumerate() {
                let route = route_progress(session, i, r, time)?;
                progress.push((route[1], route[4]));
            }
            ko.update_from_progress(&progress)?;
            self.report.retired.clear();
            self.report.retired.extend_from_slice(ko.retired());
            if ko.failed() {
                end = Some((false, "eliminated"))
            } else if ko.complete() {
                end = Some((true, "survived"))
            }
        }
        if self.report.collision_limit.is_some() {
            self.report.collisions = session
                .engine
                .driving_events(session.session)
                .map_err(|e| e.to_string())?
                .1;
        }
        let missing_gate = self.checkpoint.as_ref().is_some_and(|cp| !cp.all_passed());
        self.report.resolve(time, obs.finished, missing_gate, end);
        if self.fleet.is_some() && self.report.passed == Some(true) {
            self.rider_results.extend(
                (1..=self.actors.len() as u32).map(|slot| (slot, FinishOutcome::MissedTarget)),
            );
        }
        Ok(self.report.passed.is_some() && !obs.finished)
    }
}
fn mission_limit(raw: Option<&str>) -> Result<Option<u32>, String> {
    Ok(raw
        .map(str::parse::<u32>)
        .transpose()
        .map_err(|_| "invalid story timeLimit")?
        .filter(|&ms| ms != 0))
}
impl Report {
    #[cfg(feature = "desktop")]
    fn reset_progress(&mut self, initial_limit: Option<u32>) {
        self.passed = None;
        self.reason = None;
        self.distance_m = None;
        self.checkpoint_speed = None;
        self.finish_ms = None;
        self.finish_since_base_ms = None;
        self.retired.clear();
        self.checkpoints = 0;
        self.limit_ms = initial_limit;
    }

    fn expired(&self, time: f64) -> bool {
        self.limit_ms.is_some_and(|limit| time > f64::from(limit))
    }

    // The same crossing can end a lap and violate an objective. Evaluate the
    // objective before accepting an ordinary finish, then latch the verdict.
    fn resolve(
        &mut self,
        time: f64,
        finished: bool,
        missing_gate: bool,
        event: Option<(bool, &'static str)>,
    ) {
        if self.passed.is_some() {
            return;
        }
        let result = if self.expired(time) {
            (false, "timeout")
        } else if self
            .collision_limit
            .is_some_and(|limit| limit > 0 && self.collisions >= limit)
        {
            (false, "collisionLimit")
        } else if let Some(result) = event {
            result
        } else if let Some(z) = &self.zone {
            if z.cleared {
                (true, "heldZone")
            } else if finished {
                (false, "zoneNotHeld")
            } else {
                return;
            }
        } else if !finished {
            return;
        } else if missing_gate {
            (false, "missedGate")
        } else if self.items.as_ref().is_some_and(|i| i.destroyed < i.targets) {
            (false, "remainingTargets")
        } else {
            (true, "finishLine")
        };
        self.record(result.0, result.1, time.round() as u32);
    }

    fn record(&mut self, passed: bool, reason: &'static str, time: u32) {
        self.passed = Some(passed);
        self.reason = Some(reason);
        self.finish_ms = Some(time);
    }
}

impl RacePack {
    /// Both a mission and a player can select a stock vehicle by row.
    /// Only drop the redundant selector when stock lookup returns the same ID.
    pub fn prepare_story_loadout(
        &mut self,
        m: &mut Mission,
        kart: &str,
        equipment: &mut crate::RaceEquipmentSelection,
    ) -> Result<(), String> {
        self.prepare_story_kart(m, kart)?;
        let Some(id) = equipment
            .kart_item_id
            .filter(|id| m.kart.is_none_or(|fixed| fixed == *id))
        else {
            return Ok(());
        };
        let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
        if client.is_p2626() && equipment.uses_explicit_build() {
            let mut stock = equipment.clone();
            stock.kart_item_id = None;
            let model = crate::assets::kart_model_id(kart);
            if !stock.uses_explicit_build()
                && crate::host::bootstrap::kart_item_identity(client, model)?
                    .is_some_and(|row| row.0 == id)
            {
                equipment.kart_item_id = None;
            }
        }
        Ok(())
    }

    pub fn prepare_story_kart(&mut self, m: &mut Mission, kart: &str) -> Result<(), String> {
        if let Some(items) = &mut m.items {
            let model = crate::assets::kart_model_id(kart);
            let registered = self.registered_kart(model)?;
            let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
            // As in equipment resolution, prefer the graded registration.
            // Several ungraded items can share one model. A fixed story row
            // must survive that aliasing and still prove ownership.
            let id = match (registered, m.kart) {
                (Some((id, _)), _) => id,
                (None, Some(fixed)) => {
                    crate::host::race_equipment::validate_kart_id(client, model, fixed)?;
                    fixed
                }
                (None, None) => {
                    crate::host::bootstrap::kart_item_identity(client, model)?
                        .ok_or_else(|| format!("unknown story kart {kart}"))?
                        .0
                }
            };
            items.bank.select_kart(client, id)?;
        }
        Ok(())
    }
    /// Load the scenario definition. Call [Mission::resolve_track] with the
    /// selected catalog before assembling the player's loadout.
    pub fn story_mission(&mut self, id: &str) -> Result<Mission, String> {
        self.load_story(id, &mut admission::Checks::default())
    }

    fn load_story(&mut self, id: &str, checks: &mut admission::Checks) -> Result<Mission, String> {
        let mut parts = id.split(':');
        let chapter = token(parts.next().unwrap_or_default())?;
        let step = token(parts.next().ok_or("use --story CHAPTER:STEP[:LEVEL]")?)?;
        let level = token(parts.next().unwrap_or("0"))?;
        if parts.next().is_some() {
            return Err("unexpected story arguments".into());
        }
        let c = self.prepared.as_mut().ok_or("race pack already consumed")?;
        let base = format!("{}/{chapter}", root(c));
        let steps = document(c, &format!("{base}/scenarioSteps.bml"))?;
        let node = rows(&steps, "Step")
            .find(|r| attr(r, "id") == Some(step))
            .ok_or("story step missing")?;
        let path = definition_kind(node)?.ok_or_else(|| admission::multiplayer(chapter, step))?;
        let stage = token(required(node, "readyStage")?)?;
        let folder = format!("{base}/{stage}");
        let drive = document(c, &format!("{folder}/{path}.bml"))?;
        let mode = mission_mode(&drive)?;
        let kind = mode["name"].as_str().ok_or("invalid mission type")?;
        let row = rows(mode, "LevelContent")
            .find(|r| attr(r, "level") == Some(level))
            .ok_or("story level missing")?;
        let get = |name: &str| attr(row, name).or_else(|| attr(mode, name));
        let num = |name: &str| {
            get(name)
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| format!("invalid story {name}"))
        };
        let fixed = |flag, key| -> Result<Option<u16>, String> {
            if get(flag) == Some("true") && get(key) != Some("0") {
                Ok(Some(
                    num(key)?.try_into().map_err(|_| "invalid story actor")?,
                ))
            } else {
                Ok(None)
            }
        };
        let track = token(get("track").ok_or("missing story track")?)?.to_owned();
        let laps = num("laps")?;
        let mut opponent = None;
        let mut pursuit = None;
        let limit_ms = match kind {
            "TimeAttack"
            | "MaxSpeed"
            | "Delivery"
            | "ItemAttack"
            | "ItemAttackCheckPoint"
            | "AiKart" => mission_limit(get("timeLimit"))?,
            "Shadow" | "Tracing" | "Escape" | "KnockOut" => {
                let name = required(row, "ksv")?;
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                {
                    return Err("invalid recording filename".into());
                }
                let file = c
                    .find_exact(&format!("{folder}/{name}.ksv"))?
                    .ok_or("missing story KSV")?;
                let mut ghost = GhostPlayback::from_ksv_bytes(&file.bytes)?;
                let legacy_village =
                    errata::legacy_village(chapter, step, name, &track, ghost.track());
                if !legacy_village && ghost.track() != track {
                    return Err(format!(
                        "story recording mismatch: expected {track}, got {} ({} ms)",
                        ghost.track(),
                        ghost.best_time_ms()
                    ));
                }
                let offset = story_start_offset(kind, get("startOffset"))?;
                ghost.story_offset(offset);
                if matches!(kind, "Shadow" | "Tracing" | "Escape") && c.is_p872() {
                    if matches!(kind, "Tracing" | "Escape") {
                        ghost.retain_first_story_driver();
                    }
                    apply_p872_opponent_preset(&mut ghost, get)?;
                }
                let (limit, rules) = recording_objective(kind, &ghost, offset, || num("distance"))?;
                pursuit = rules;
                opponent = Some(ghost);
                limit
            }
            _ => return Err(format!("{kind} requires a separate story objective")),
        };
        let fleet = if kind == "AiKart" {
            let ex = attr(node, "type") == Some("35");
            let count = rows(row, "AiKart").count();
            let capacity = admission::fleet_size(count);
            // A per-load test opt-in cannot leak into public selection or the audit cache.
            #[cfg(all(test, feature = "desktop"))]
            let capacity = if checks.nine_seat_pilot
                && count == 8
                && matches!(id, "chapter_item:24:0" | "chapter_item:22:0")
                && attr(node, "type") == Some("34")
                && c.is_p2626()
                && c.pack_region() == "cn"
                && c.region() == "cn"
            {
                Ok(())
            } else {
                capacity
            };
            capacity?;
            let mut drivers = rows(row, "AiKart")
                .enumerate()
                .map(|(i, r)| {
                    let n = |key: &str| {
                        required(r, key)?
                            .parse::<f64>()
                            .map_err(|_| format!("invalid opponent {key}"))
                    };
                    Ok(ActorSource {
                        path_override: None,
                        ex,
                        speed: n("speed")?,
                        accel: n("accel")?,
                        start_tick: if attr(r, "startTick").unwrap_or("").is_empty() {
                            0
                        } else {
                            n("startTick")? as i32
                        },
                        start_slot: Some(i + 1),
                        team: 0,
                        mass: 100.,
                        half_width: 0.8,
                        half_length: 1.,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let paths = if ex { ai_paths(c, &track)? } else { vec![] };
            if ex && c.is_p3563() {
                let mut cursor = None;
                for (driver, entry) in drivers.iter_mut().zip(rows(row, "AiKart")) {
                    let authored = attr(entry, "aiPath")
                        .filter(|s| !s.is_empty())
                        .unwrap_or("0")
                        .parse::<u32>()
                        .map_err(|_| "invalid opponent aiPath")?;
                    let draw = if authored == 0 {
                        rand::random::<u16>() >> 1
                    } else {
                        0
                    };
                    driver.path_override =
                        Some(path::select(&mut cursor, paths.len(), authored, draw));
                }
            }
            Some(StoryFleet {
                drivers,
                paths: paths.into(),
            })
        } else {
            None
        };
        let mut rivals = Vec::new();
        let knockout = if kind == "KnockOut" {
            let g = opponent.as_ref().ok_or("missing knockout recording")?;
            for (words, _) in g.drivers() {
                rivals.push(GhostSampler::new(words, g.time_offset_ms())?)
            }
            let mode = match get("type").unwrap_or("lap") {
                "lap" => KnockoutMode::Lap,
                "rank" => KnockoutMode::Rank,
                _ => return Err("Invalid knockout configuration".into()),
            };
            Some(Knockout::new(mode, rivals.len() + 1, laps)?)
        } else {
            None
        };
        let mut pilot_cap: f64 = 150.;
        let checkpoint = if path == "checkPoint"
            || kind == "ItemAttackCheckPoint" && get("timeValue").is_some()
        {
            let (mode, key) = match kind {
                "MaxSpeed" => (CheckpointKind::MaxSpeed, "speedValue"),
                "TimeAttack" | "ItemAttackCheckPoint" => (CheckpointKind::TimeAttack, "timeValue"),
                _ => return Err("Invalid checkpoint configuration".into()),
            };
            let values = get(key)
                .ok_or("checkpoint values missing")?
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.parse::<u32>().map_err(|_| "invalid checkpoint target"))
                .collect::<Result<Vec<_>, _>>()?;
            if mode == CheckpointKind::MaxSpeed {
                pilot_cap =
                    pilot_cap.max(f64::from(*values.iter().max().ok_or("no speed targets")?) + 5.);
            }
            Some(Checkpoint::new(mode, laps, values)?)
        } else {
            None
        };
        let items = items::source(kind, mode, row)
            .map(|source| items::StoryItems::load(c, source, &track))
            .transpose()?;
        let report = Report {
            zone: None,
            items: items.as_ref().map(|_| items::Stats::default()),
            ai_paths: fleet.as_ref().map_or(0, |f| f.paths.len()),
            opponents: fleet.as_ref().map_or_else(
                || opponent.as_ref().map_or(0, |g| g.drivers().len()),
                |f| f.drivers.len(),
            ),
            lead_m: None,
            collisions: 0,
            mission: id.into(),
            title: required(node, "title")?.into(),
            goal: attr(node, "howToClear")
                .unwrap_or_default()
                .replace('|', " "),
            kind: if attr(node, "type") == Some("37") {
                "StayZone".into()
            } else if path == "checkPoint" {
                format!("Checkpoint{kind}")
            } else {
                kind.into()
            },
            checkpoints: 0,
            retired: vec![],
            finish_ms: None,
            finish_since_base_ms: None,
            limit_ms,
            passed: None,
            reason: None,
            distance_m: None,
            checkpoint_speed: None,
            collision_limit: if kind == "Delivery" {
                get("collision")
                    .map(|s| s.parse().map_err(|_| "invalid collision limit"))
                    .transpose()?
            } else {
                None
            },
        };
        let speed = game_speed(&drive)
            .map(|raw| story_speed(raw, c.legacy_time_attack().is_some()))
            .transpose()
            .map_err(|e| format!("{chapter}:{step}:{level}: {e}"))?;
        let actors: Vec<_> = rows(row, "AiKart")
            .map(|r| {
                let field = |key: &str| attr(r, key).and_then(|s| s.parse::<u32>().ok());
                json!({"name":attr(r,"characterName"),"equipment":{
                    "kart":field("kartId"),
                    "character":field("characterId"),
                    "kartPaint":field("colorId"),
                    "characterColor":field("dyeId")
                }})
            })
            .collect();
        let devil = if track == errata::DEVIL_TRACK {
            let def = document(c, "item/devil/item.bml")?;
            let life = |key: &str| {
                rows(&def, "state")
                    .find(|r| attr(r, "name") == Some(key))
                    .and_then(|r| attr(r, "life"))
                    .and_then(|s| s.parse::<u32>().ok())
                    .ok_or("missing steering effect lifetime")
            };
            Some((life("Preaffect")?, life("Affect")?))
        } else {
            None
        };
        let check_wrong_way = rows(&drive, "BaseParam")
            .next()
            .and_then(|n| attr(n, "checkWrongway"))
            != Some("false");
        let kart = fixed("isFixedKart", "fixedKartId")?;
        let p2626_s4_kart = kart.filter(|_| {
            c.is_p2626()
                && kind == "TimeAttack"
                && speed == Some(crate::SpeedGrade::S4)
                && rows(&drive, "BaseParam")
                    .next()
                    .is_some_and(|base| attr(base, "levelSpec").is_none())
        });
        let mut mission = Mission {
            #[cfg(feature = "desktop")]
            npc_appearances: npc_appearances(NpcVisuals::for_client(c), node, mode, row),
            #[cfg(feature = "desktop")]
            hide_minimap: get("isMinimapHide") == Some("true"),
            #[cfg(feature = "desktop")]
            screen_image: get("isShowScreenImg") == Some("true"),
            check_wrong_way,
            devil,
            test_drive: false,
            test_idle: false,
            pilot_cap,
            pursuit,
            zone: (attr(node, "type") == Some("37")).then(zone::Zone::default),
            checkpoint,
            initial_limit: limit_ms,
            knockout,
            rivals,
            #[cfg(feature = "desktop")]
            hud_drivers: vec![hud::Driver::default(); actors.len()],
            #[cfg(feature = "desktop")]
            nine_seat_hud: c.is_p2626() && attr(node, "type") == Some("34") && actors.len() == 8,
            rider_results: Vec::new(),
            actors,
            last_tick: None,
            speed,
            report,
            items,
            fleet,
            track: track_asset(&track, c.is_p2626()),
            track_issue: None,
            laps,
            kart,
            p2626_s4_kart,
            character: fixed("isFixedChar", "fixedCharId")?,
            opponent,
        };
        // Check the authored geometry once, but report missing catalog assets first.
        mission.track_issue = checks
            .validate_track(c, &mission)
            .err()
            .map(|e| (mission.track.clone(), e));
        Ok(mission)
    }
}

fn story_start_offset(kind: &str, raw: Option<&str>) -> Result<i32, String> {
    // Shadow starts both cars together, even when the level supplies startOffset.
    if kind == "Shadow" {
        return Ok(0);
    }
    raw.unwrap_or("0")
        .parse()
        .map_err(|_| "invalid opponent offset".into())
}

fn valid_deadline(time: i64) -> Result<u32, String> {
    u32::try_from(time)
        .ok()
        .filter(|t| *t > 0)
        .ok_or_else(|| "invalid opponent deadline".into())
}

fn apply_p872_opponent_preset<'a>(
    ghost: &mut GhostPlayback,
    get: impl Fn(&str) -> Option<&'a str>,
) -> Result<(), String> {
    let id = |field| {
        get(field)
            .map(str::parse::<u16>)
            .transpose()
            .map_err(|_| format!("invalid story opponent {field}"))
    };
    let (kart, character, kart_paint, uniform) = (
        id("kartId")?,
        id("characterId")?,
        id("colorId")?,
        id("uniformId")?,
    );
    if [kart, character, kart_paint, uniform]
        .iter()
        .any(Option::is_some)
    {
        ghost.apply_story_opponent_preset(kart, character, kart_paint, uniform.unwrap_or(0));
    }
    Ok(())
}

fn recording_objective(
    kind: &str,
    ghost: &GhostPlayback,
    offset: i32,
    distance: impl FnOnce() -> Result<u32, String>,
) -> Result<(Option<u32>, Option<pursuit::StoryPursuit>), String> {
    use openkart_rules::lifecycle_rules::pursuit::{Mode, Pursuit};

    if kind == "KnockOut" {
        return Ok((None, None));
    }
    let duration =
        u32::try_from(ghost.best_time_ms()).map_err(|_| "invalid opponent recording duration")?;
    if kind == "Shadow" {
        return Ok(((duration != 0).then_some(duration), None));
    }
    let mode = if kind == "Tracing" {
        Mode::Tracing
    } else {
        Mode::Escape
    };
    let rules = Pursuit::new(mode, distance()?, offset, duration);
    let limit = rules.limit_ms().map(valid_deadline).transpose()?;
    Ok((
        limit,
        Some(pursuit::StoryPursuit::new(rules, ghost.sampler()?)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_step_judges_the_finish_and_only_stops_early_once() -> Result<(), String> {
        let mut session = NativeSession::new(
            openkart_race_engine::HeadlessRaceHost::new(),
            0,
            0,
            1,
            [0.; 3],
            0,
            0,
            false,
            vec![],
        );
        for (finished, elapsed_ms, passed, reason) in [
            (true, 1000., true, "finishLine"),
            (true, 1001., false, "timeout"),
            (false, 1001., false, "timeout"),
        ] {
            let mut mission = Mission::default();
            mission.report.limit_ms = Some(1000);
            session.last.elapsed_ms = 999.;
            session.last.finished = false;
            assert_eq!(post_step(Some(&mut mission), &mut session)?, (false, None));

            session.last.revision.simulation += 1;
            session.last.elapsed_ms = elapsed_ms;
            session.last.finished = finished;
            assert_eq!(post_step(None, &mut session)?, (finished, None));
            assert_eq!(
                post_step(Some(&mut mission), &mut session)?,
                (true, Some(passed))
            );
            assert_eq!(mission.report.reason, Some(reason));
            // A redraw keeps the verdict, but only a real finish stays stopped.
            assert_eq!(
                post_step(Some(&mut mission), &mut session)?,
                (finished, Some(passed))
            );
            session.last.revision.simulation += 1;
            session.last.elapsed_ms = 1002.;
            session.last.finished = true;
            assert_eq!(
                post_step(Some(&mut mission), &mut session)?,
                (true, Some(passed))
            );
            assert_eq!(mission.report.finish_ms, Some(elapsed_ms as u32));
        }
        Ok(())
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn story_appearance_uses_only_the_selected_roster() {
        let step = |kind: &str| json!({"attributes":[{"name":"type","value":kind}]});
        let mode = json!({"name":"AiKart","attributes":[
            {"name":"miniNpc","value":"true"},
            {"name":"fixedUniformId","value":"17"},{"name":"uniformId","value":"18"}
        ]});
        let level = json!({"children":[
            {"name":"AiKart","attributes":[{"name":"uniformId","value":"12"}]},
            {"name":"AiKart","attributes":[{"name":"uniformId","value":"0"},{"name":"balloonId","value":"0"}]},
            {"name":"AiKart","attributes":[{"name":"balloonId","value":"31"}]},
            {"name":"Other","attributes":[{"name":"uniformId","value":"42"}]},
            {"name":"AiKart","attributes":[{"name":"uniformId","value":"12"}]}
        ]});
        let selected = npc_appearances(NpcVisuals::RiderAndBalloon, &step("34"), &mode, &level);
        assert_eq!(
            selected
                .iter()
                .map(|a| a.uniform.map(u16::from))
                .collect::<Vec<_>>(),
            [Some(12), None, None, Some(12)]
        );
        assert_eq!(
            selected
                .iter()
                .map(|a| a.balloon.map(u16::from))
                .collect::<Vec<_>>(),
            [None, None, Some(31), None]
        );
        assert!(selected.iter().all(|a| a.mini));
        let riders = npc_appearances(NpcVisuals::Rider, &step("34"), &mode, &level);
        assert_eq!(riders.len(), selected.len());
        for (rider, decorated) in riders.iter().zip(&selected) {
            assert_eq!(rider.uniform, decorated.uniform);
            assert!(rider.mini);
            assert_eq!(rider.balloon, None);
        }
        assert!(npc_appearances(
            NpcVisuals::RiderAndBalloon,
            &step("34"),
            &json!({"name":"AiKart"}),
            &level
        )
        .iter()
        .all(|a| !a.mini));
        assert!(npc_appearances(NpcVisuals::Disabled, &step("34"), &mode, &level).is_empty());
        assert!(
            npc_appearances(NpcVisuals::RiderAndBalloon, &step("35"), &mode, &level).is_empty()
        );
        assert!(npc_appearances(NpcVisuals::Rider, &step("35"), &mode, &level).is_empty());
        for kind in ["34", "35"] {
            assert_eq!(
                npc_appearances(NpcVisuals::RiderAndEx, &step(kind), &mode, &level),
                riders
            );
        }
        assert!(npc_appearances(
            NpcVisuals::RiderAndBalloon,
            &step("34"),
            &json!({"name":"Shadow"}),
            &level
        )
        .is_empty());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn story_riders_keep_default_seats_and_ignore_player_and_level_overrides() {
        let step = json!({"attributes":[{"name":"type","value":"34"}]});
        let mode = json!({"name":"AiKart","attributes":[
            {"name":"isFixedChar","value":"true"},{"name":"fixedUniformId","value":"45"}
        ]});
        let seats = ["-1", "0", "25", "65536", "25"].map(|value| {
            json!({
                "name":"AiKart","attributes":[{"name":"uniformId","value":value},
                    {"name":"miniNpc","value":"true"},{"name":"balloonId","value":"4"}]
            })
        });
        let level = json!({"attributes":[{"name":"miniNpc","value":"true"}],"children":seats});
        let riders = npc_appearances(NpcVisuals::Rider, &step, &mode, &level);
        assert_eq!(
            riders
                .iter()
                .map(|r| r.uniform.map(u16::from))
                .collect::<Vec<_>>(),
            [None, None, Some(25), None, Some(25)]
        );
        assert!(riders.iter().all(|r| !r.mini && r.balloon.is_none()));
    }

    #[test]
    fn story_channels_do_not_alias_license_grades() {
        use crate::SpeedGrade::*;
        for (raw, grade) in [("0", S1), ("1", S2), ("2", S3)] {
            assert_eq!(story_speed(raw, true), Ok(grade));
            assert_eq!(story_speed(raw, false), Ok(grade));
        }
        assert!(story_speed("3", true).is_err());
        assert!(story_speed("bad", true).is_err());
        assert_eq!(story_speed("7", false), Ok(Standard));
    }

    #[test]
    fn only_shadow_ignores_the_configured_start_offset() {
        for raw in [None, Some("-3000"), Some("2000"), Some("invalid")] {
            assert_eq!(story_start_offset("Shadow", raw).unwrap(), 0);
        }
        for kind in ["Tracing", "Escape", "KnockOut"] {
            assert_eq!(story_start_offset(kind, None).unwrap(), 0);
            assert_eq!(story_start_offset(kind, Some("-3000")).unwrap(), -3000);
            assert_eq!(story_start_offset(kind, Some("2000")).unwrap(), 2000);
            assert!(story_start_offset(kind, Some("invalid")).is_err());
        }
    }

    #[test]
    fn story_definition_kinds() {
        for (kind, expected) in [
            ("1", None),
            ("15", None),
            ("31", Some("knockout")),
            ("35", Some("aiKart")),
            ("30", Some("drive")),
            ("36", Some("drive")),
            ("37", Some("drive")),
        ] {
            assert_eq!(
                definition_kind(&json!({"attributes":[{"name":"type","value":kind}]})),
                Ok(expected)
            );
        }
        assert_eq!(
            definition_kind(&json!({"attributes":[
                {"name":"type","value":"4"}, {"name":"mode","value":"multi"}
            ]})),
            Ok(None)
        );
        for mode in [None, Some("single")] {
            let mut attributes = vec![json!({"name":"type","value":"4"})];
            if let Some(mode) = mode {
                attributes.push(json!({"name":"mode","value":mode}));
            }
            assert!(definition_kind(&json!({"attributes":attributes})).is_err());
        }
        assert!(definition_kind(&json!({"attributes":[
            {"name":"type","value":"999"}
        ]}))
        .is_err());
    }

    #[test]
    fn missing_step_type_cannot_default_to_a_drive_mission() {
        let step = json!({"name":"Step","attributes":[
            {"name":"id","value":"1"}, {"name":"readyStage","value":"stage"}
        ]});
        assert_eq!(
            definition_kind(&step),
            Err("story field type missing".into())
        );
    }

    #[test]
    fn scenario_paths_reject_traversal() {
        for s in ["", "..", "../item", "a:b", "a/b", r"a\b"] {
            assert!(token(s).is_err())
        }
        assert!(token("Castle_Episode1").is_ok());
    }
    #[test]
    fn story_clock_ignores_post_finish_frames() {
        let mut p = crate::host::ghost::synthetic_ksv(
            "village_R05",
            10000,
            &[(0, 0, 0, 0), (70, 0, 0, 0), (200, 100, 0, 0)],
        )
        .unwrap();
        p.story_offset(2000);
        assert_eq!(p.time_offset_ms(), 9000.);
        let mut sampler = p.sampler().unwrap();
        let position = sampler.sample(0.).unwrap().position;
        sampler.sample(1000.).unwrap();
        sampler.reset().unwrap();
        assert_eq!(position, sampler.sample(0.).unwrap().position);
    }

    #[test]
    fn story_zero_duration_recordings_enter_without_a_deadline() {
        let ghost =
            crate::host::ghost::synthetic_ksv("village_R05", 0, &[(0, 0, 0, 0), (100, 50, 0, 0)])
                .unwrap();
        for (kind, offset) in [("Shadow", 0), ("Tracing", 2000), ("Escape", -1350)] {
            let (limit, pursuit) = recording_objective(kind, &ghost, offset, || Ok(20))
                .unwrap_or_else(|error| {
                    panic!("{kind} rejected a zero-duration recording: {error}")
                });
            assert_eq!(limit, None, "{kind}");
            if kind != "Shadow" {
                let pursuit = pursuit.unwrap();
                assert_eq!(pursuit.rules.start_offset_ms(), offset);
                assert_eq!(pursuit.rules.limit_ms(), None);
            }
        }
    }
}

fn route_progress<E: RaceEngine>(
    session: &mut NativeSession<E>,
    index: usize,
    sampler: &mut GhostSampler,
    time: f64,
) -> Result<[f64; 9], String> {
    let (pose, route) = match session.story_routes.get(index).copied() {
        Some(pair) => pair,
        None => {
            let pose = session
                .engine
                .ghost_owner_create(&sampler.words)
                .map_err(|e| e.to_string())?;
            let sections = &session
                .story_track
                .as_ref()
                .ok_or("Missing story track")?
                .sections;
            let route = session
                .engine
                .ghost_route_owner_create(session.session, sections)
                .map_err(|e| e.to_string())?;
            session.story_routes.push((pose, route));
            let [x, y, z] = sampler.sample(0.)?.position;
            session
                .engine
                .ghost_owner_sample(pose, sampler.effective_time_ms(0.))
                .map_err(|e| e.to_string())?;
            session
                .engine
                .ghost_route_owner_seed(route, [x, z, -y], pose)
                .map_err(|e| e.to_string())?;
            (pose, route)
        }
    };
    let clock = sampler.effective_time_ms(time);
    session
        .engine
        .ghost_owner_sample(pose, clock)
        .map_err(|e| e.to_string())?;
    let progress = session
        .engine
        .ghost_route_owner_sample(route, clock)
        .map_err(|e| e.to_string())?;
    Ok(progress)
}

#[cfg(test)]
fn first_npc(
    s: &mut crate::HeadlessSession,
    cmd: ScenarioRequest,
) -> Result<ScenarioObservation, String> {
    s.engine
        .story_fleet_command(s.story_fleet.unwrap(), cmd)
        .map_err(|e| e.to_string())?
        .into_observations()?
        .into_iter()
        .next()
        .ok_or_else(|| "Missing story NPC".into())
}
