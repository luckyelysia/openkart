//! Native desktop audio: pack-authored background music and race effects.
//!
//! Asset paths are resolved from the local pack the same way the reference
//! client resolves them: BGM from track metadata (`bgmTheme` / `theme` /
//! folder prefix / `texTheme`) under `sound_/bgm/<theme>`, and race cues from
//! `sound_/fx/etc`, `sound_/fx/kart`, and `sound_/fx/road`. Playback uses
//! `rodio` over the platform default device and degrades to an inert engine
//! when running headless or without an available output device.

use crate::assets::{parse_pack_document, table_attr as node_attr, Client};
use crate::discovery::track_metadata_candidates;
use crate::options::AudioConfig;
use openkart_race_hud::finish::{FinishOutcome, ResultMusic, ResultMusicBank};
use rand::Rng;
use rodio::{
    buffer::SamplesBuffer, mixer::Mixer, DeviceSinkBuilder, MixerDeviceSink, Player, Source,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
};

/// Ordered BGM theme vocabulary used when a track has no explicit `bgmTheme`.
pub const MUSIC_THEMES: &[&str] = &[
    "steam",
    "forest",
    "desert",
    "village",
    "ice",
    "tomb",
    "mine",
    "northeu",
    "factory",
    "pirate",
    "fairy",
    "moonhill",
    "gold",
    "china",
    "castle",
    "nymph",
    "mechanic",
    "xyy",
    "wkc",
    "brodi",
    "park",
    "beach",
    "transFormer",
    "jurassic",
    "world",
    "nemo",
    "sword",
    "god",
    "abyss",
    "camelot",
    "olympos",
    "korea",
    "mabi",
    "maple",
    "fengshen",
];

pub const COUNTDOWN_NUMBER_PATH: &str = "sound_/fx/etc/count_n.flac";
pub const COUNTDOWN_GO_PATH: &str = "sound_/fx/etc/count_go.flac";
pub const LAP_CUE_PATH: &str = "sound_/fx/etc/lab_count.flac";
pub const FINAL_LAP_CUE_PATH: &str = "sound_/fx/etc/final_lab.flac";
pub const FINISH_CUE_PATH: &str = "sound_/fx/etc/race_over.flac";
pub const FINISH_CUE_FALLBACK_PATH: &str = "sound_/fx/etc/ro_count.flac";
pub const MOTOR_SOUND_PATH: &str = "sound_/fx/kart/engine_common/motor.ogg";
pub const DRIFT_SOUND_PATH: &str = "sound_/fx/kart/drift.ogg";
pub const BOOST_SOUND_PATH: &str = "sound_/fx/kart/engine_common/boosterStart.ogg";
pub const SHOCK_SOUND_PATH: &str = "sound_/fx/kart/shock.ogg";
pub const COLLISION_SOUND_PATH: &str = "sound_/fx/kart/crash.ogg";
pub const RESET_SOUND_PATH: &str = "sound_/fx/etc/reset.flac";
pub const ROAD_CONFIG_PATH: &str = "sound_/fx/road/road.bml";

const MOTOR_MIX: f32 = 0.55;
const DRIFT_MIX: f32 = 0.45;
const ROAD_MIX: f32 = 0.65;
const BOOST_MIX: f32 = 0.9;
const COLLISION_MIX: f32 = 0.8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackAudioMetadata {
    pub folder: Option<String>,
    pub theme: Option<String>,
    pub tex_theme: Option<String>,
    pub bgm_theme: Option<String>,
}

impl TrackAudioMetadata {
    /// Read the authored audio fields for `track_id` (matched by ID or folder)
    /// from a decoded track-list document.
    pub fn from_track_list(root: &Value, track_id: &str) -> Self {
        let needle = track_id.trim();
        if needle.is_empty() {
            return Self::default();
        }
        for node in root["children"].as_array().into_iter().flatten() {
            if node["name"].as_str() != Some("track") {
                continue;
            }
            let attr = |key: &str| {
                node_attr(node, key)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            };
            let id = attr("id");
            let folder = attr("folder");
            if [id.as_deref(), folder.as_deref()]
                .into_iter()
                .flatten()
                .any(|value| value.eq_ignore_ascii_case(needle))
            {
                return Self {
                    folder,
                    theme: attr("theme"),
                    tex_theme: attr("texTheme"),
                    bgm_theme: attr("bgmTheme"),
                };
            }
        }
        Self::default()
    }
}

/// A resolved background-music theme and pack path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBgm {
    pub theme: String,
    pub path: String,
}

/// Resolved pack paths for every authored audio category used by a race.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioAssetPaths {
    pub bgm: Option<String>,
    pub bgm_candidates: Vec<String>,
    pub countdown: Option<String>,
    pub go: Option<String>,
    pub lap: Option<String>,
    pub final_lap: Option<String>,
    pub finish: Option<String>,
    pub finish_count: Option<String>,
    pub motor: Option<String>,
    pub drift: Option<String>,
    pub boost: Option<String>,
    pub collision: Option<String>,
    pub shock: Option<String>,
    pub reset: Option<String>,
    pub road_config: Option<String>,
    pub road_sounds: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoadSoundConfig {
    pub name: String,
    pub filename: String,
    pub spacing: bool,
    pub spacing_len: f64,
    pub volume0: f64,
    pub volume100: f64,
}

pub use super::audio_frame::AudioFrame;
/// Discrete one-shot sound cues derived from state transitions.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioEvent {
    CountdownBeep,
    CountdownGo,
    Lap,
    FinalLap,
    Finish,
    RoomCrossing { first: bool },
    FinishCount,
    DriftStart,
    DriftStop,
    ResultMusic(FinishOutcome),
    WrongWay(bool),
    Landing { strength: f64 },
    Collision { strength: f64, time_ms: u32 },
    SteeringCollision { gain: f64 },
    Retry,
    Reset,
}

/// Pure transition planner shared by the desktop engine and unit tests.
#[derive(Debug, Clone, Default)]
pub struct AudioDirector {
    race_generation: Option<u32>,
    prev_countdown_step: u32,
    prev_lap: u32,
    prev_finished: bool,
    result_played: bool,
    last_finish_count: Option<u32>,
    prev_drifting: bool,
    wrong_way_since: Option<f64>,
    go_played: bool,
}

impl AudioDirector {
    /// Emit a single reset cue while keeping race-level progress tracking.
    pub fn force_reset(&mut self) -> Vec<AudioEvent> {
        self.prev_drifting = false;
        self.wrong_way_since = None;
        vec![AudioEvent::Reset]
    }

    pub fn frame(&mut self, frame: &AudioFrame) -> Vec<AudioEvent> {
        let mut events = Vec::new();
        if self
            .race_generation
            .is_some_and(|generation| generation != frame.race_generation)
        {
            *self = Self::default();
            events.push(AudioEvent::Retry);
        }
        self.race_generation = Some(frame.race_generation);
        let retrying = events
            .iter()
            .any(|event| matches!(event, AudioEvent::Retry));
        if frame.reset && !retrying {
            events.extend(self.force_reset());
        }
        if frame.wrong_way_since != self.wrong_way_since {
            events.push(AudioEvent::WrongWay(frame.wrong_way_since.is_some()));
            self.wrong_way_since = frame.wrong_way_since;
        }
        // The lifecycle uses step 1 for preparation and steps 2–4 for 3/2/1.
        // Step 4 is retained when the race is released into phase 2.
        if frame.phase == 1
            && (2..=4).contains(&frame.countdown_step)
            && frame.countdown_step > self.prev_countdown_step
        {
            events.push(AudioEvent::CountdownBeep);
        }
        if frame.phase == 2 && frame.countdown_step == 4 && !self.go_played {
            events.push(AudioEvent::CountdownGo);
            self.go_played = true;
        }
        if !frame.finished && !frame.paused && frame.phase == 2 {
            if let Some(second) = frame.finish_count_second {
                // Late joins and dropped updates play only the current beat.
                if self.last_finish_count.is_none_or(|last| second > last) {
                    events.push(AudioEvent::FinishCount);
                    self.last_finish_count = Some(second);
                }
            }
        }
        if frame.finished && !self.prev_finished && !frame.retired {
            events.push(
                frame
                    .room_first_crossing
                    .map_or(AudioEvent::Finish, |first| AudioEvent::RoomCrossing {
                        first,
                    }),
            );
        }
        // Teams may settle several seconds after this car crossed the line.
        if frame.finished && !self.result_played {
            if let Some(outcome) = frame.finish_outcome {
                self.result_played = true;
                events.push(AudioEvent::ResultMusic(outcome));
            }
        }
        if frame.lap > self.prev_lap && frame.lap > 1 && !frame.finished {
            if frame.total_laps > 0 && frame.lap >= frame.total_laps {
                events.push(AudioEvent::FinalLap);
            } else {
                events.push(AudioEvent::Lap);
            }
        }
        if !frame.reset && frame.phase < 4 {
            if frame.drifting != self.prev_drifting {
                events.push(if frame.drifting {
                    AudioEvent::DriftStart
                } else {
                    AudioEvent::DriftStop
                });
            }
            if let Some(strength) = frame.landing_strength {
                events.push(AudioEvent::Landing { strength });
            }
            if frame.collision > 0.0 {
                events.push(AudioEvent::Collision {
                    strength: frame.collision,
                    time_ms: frame.time_ms,
                });
            }
            if frame.steering_collision > 0.0 {
                events.push(AudioEvent::SteeringCollision {
                    gain: frame.steering_collision,
                });
            }
        }
        self.prev_countdown_step = frame.countdown_step;
        self.prev_lap = frame.lap;
        self.prev_finished = frame.finished;
        self.prev_drifting = frame.drifting && !frame.reset && frame.phase < 4;
        events
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioStatus {
    Active,
    Disabled,
    Headless,
    Stopped,
    Unavailable(String),
    Degraded {
        assets: Vec<String>,
        device: Option<String>,
    },
}

/// Native audio engine with graceful degradation on every failure path.
pub struct AudioEngine {
    config: AudioConfig,
    director: AudioDirector,
    output: Option<AudioOutput>,
    status: AudioStatus,
    missing_optional: Vec<String>,
    course: Option<course::CoursePlayback>,
}

impl AudioEngine {
    pub fn headless(config: AudioConfig) -> Self {
        Self {
            config,
            director: AudioDirector::default(),
            output: None,
            status: AudioStatus::Headless,
            missing_optional: Vec::new(),
            course: None,
        }
    }

    pub(crate) fn open(bank: Option<AudioBank>, track_id: &str, config: AudioConfig) -> Self {
        match bank {
            Some(bank) => Self::from_bank(bank, track_id, config, open_output),
            None => Self::headless(config),
        }
    }

    fn from_bank(
        mut bank: AudioBank,
        track_id: &str,
        config: AudioConfig,
        open: impl FnOnce(AudioBank) -> Result<AudioOutput, String>,
    ) -> Self {
        bank.validate_minimum(&config, track_id);
        Self::from_prepared_bank(bank, config, open)
    }

    pub(crate) fn open_replay(bank: AudioBank) -> Self {
        Self::from_prepared_bank(bank, AudioConfig::default(), open_output)
    }

    pub(crate) fn reset_replay(&mut self) {
        self.director = AudioDirector::default();
        if let Some(output) = &mut self.output {
            output.set_paused(true);
            output.stop_race_loops();
        }
    }

    fn from_prepared_bank(
        mut bank: AudioBank,
        config: AudioConfig,
        open: impl FnOnce(AudioBank) -> Result<AudioOutput, String>,
    ) -> Self {
        let issues = std::mem::take(&mut bank.issues);
        let missing_optional = std::mem::take(&mut bank.missing_optional);
        let (output, device_error) = if bank.has_audio() {
            match open(bank) {
                Ok(mut output) => {
                    output.apply_config(&config);
                    (Some(output), None)
                }
                Err(err) => (None, Some(err)),
            }
        } else {
            (None, None)
        };
        let status = match (issues.is_empty(), device_error) {
            (true, None) => AudioStatus::Active,
            (true, Some(err)) => AudioStatus::Unavailable(err),
            (false, device) => AudioStatus::Degraded {
                assets: issues,
                device,
            },
        };
        Self {
            config,
            director: AudioDirector::default(),
            output,
            status,
            missing_optional,
            course: None,
        }
    }

    pub(crate) fn load_pet_cues(&mut self, client: &mut Client<'_>, folder: &str) {
        let Some(output) = &mut self.output else {
            return;
        };
        let prefix = format!("sound_/pet/{folder}/");
        let entries = match client.entries_with_prefix(&prefix) {
            Ok(entries) => entries,
            Err(err) => {
                self.missing_optional.push(format!("{prefix}: {err}"));
                return;
            }
        };
        // Archive checksum of the UTF-8 filename stem used by the jump action.
        const JUMP_STEM: u32 = 1_512_115_003;
        let path = entries.iter().find(|path| {
            path.rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".ogg"))
                .is_some_and(|stem| openkart_archive::checksum(stem.as_bytes(), 0) == JUMP_STEM)
        });
        if let Some(clip) =
            path.and_then(|path| load_clip(client, path, &mut self.missing_optional))
        {
            output.bank.clips.insert(ClipKind::PetJump, clip);
        }
    }

    pub(crate) fn play_pet_cues(&mut self, cues: &[u32]) {
        if let Some(output) = &mut self.output {
            output.play_pet_cues(cues, self.config.fx_gain());
        }
    }

    pub(crate) fn load_observed_motors<'a>(
        &mut self,
        client: &mut Client<'_>,
        peer_engines: impl IntoIterator<Item = &'a str>,
    ) {
        let Some(output) = &mut self.output else {
            return;
        };
        let entries = match client.entries_with_prefix("sound_/fx/kart") {
            Ok(entries) => entries,
            Err(error) => {
                output
                    .bank
                    .issues
                    .push(format!("Observed motor sounds: {error}"));
                return;
            }
        };
        let mut clips = BTreeMap::new();
        for (index, engine) in peer_engines.into_iter().enumerate() {
            let Some(path) = find_engine_motor(&entries, engine) else {
                continue;
            };
            let clip = clips
                .entry(path)
                .or_insert_with_key(|path| load_clip(client, path, &mut output.bank.issues));
            if let Some(clip) = clip {
                output.observed_motors.insert(index + 1, clip.clone());
            }
        }
    }

    pub(crate) fn load_story_cues(
        &mut self,
        client: &mut Client<'_>,
        mission: &crate::story::Mission,
    ) {
        if let Some(output) = &mut self.output {
            if client.is_p3563() && mission.report.kind == "AiKart" {
                // The scenario requests the named cue even in a numbered bank.
                if let ResultMusic::Exact { path } = FinishOutcome::MissedTarget
                    .cue(ResultMusicBank::Classic)
                    .music
                {
                    if let Some(clip) = load_clip(client, path, &mut self.missing_optional) {
                        output.bank.clips.insert(ClipKind::Lose, clip);
                    }
                }
            }
            if mission.checkpoint.is_some() {
                if let Some(clip) = load_clip(
                    client,
                    "sound_/fx/etc/mission_count.ogg",
                    &mut self.missing_optional,
                ) {
                    output
                        .bank
                        .map_clips
                        .insert(crate::story::CHECKPOINT_CUE, clip);
                }
            }
        }
        if let Some(items) = &mission.items {
            self.load_item_cues(client, &items.bank.media);
        }
    }

    pub(crate) fn load_item_cues(
        &mut self,
        client: &mut Client<'_>,
        items: &crate::item_media::ItemMedia,
    ) {
        if let Some(output) = &mut self.output {
            // The approaching siren is independent of the driver's Use cue.
            // Both variants use the same spatial sample outside the cue index.
            if items.sounds.contains_key("siren") || items.sounds.contains_key("sirenShield-siren")
            {
                if let Some(path) = resolve_optional_siren_path(
                    super::map_items::sound(client, "siren", "siren"),
                    &mut self.missing_optional,
                    |message| eprintln!("{message}"),
                ) {
                    if let Some(clip) = load_clip(client, &path, &mut self.missing_optional) {
                        output.bank.clips.insert(ClipKind::NearbySiren, clip);
                    }
                }
            }
            // Shared entries (notably flight/warning and full/reduced
            // impacts) retain separate cue IDs but only decode once.
            let mut decoded = BTreeMap::new();
            for (i, path) in items.sounds.values().enumerate() {
                let clip = decoded
                    .entry(path)
                    .or_insert_with(|| load_clip(client, path, &mut self.missing_optional));
                if let Some(clip) = clip {
                    if path.eq_ignore_ascii_case("sound_/fx/item/magnet/using.ogg") {
                        output.bank.clips.insert(ClipKind::Magnet, clip.clone());
                    } else {
                        output
                            .bank
                            .map_clips
                            .insert((u32::MAX, i as u32), clip.clone());
                    }
                }
            }
        }
    }
    pub(crate) fn load_map_item_cues(
        &mut self,
        client: &mut Client<'_>,
        items: &[super::map_items::MapItemPresentation],
    ) {
        let Some(output) = &mut self.output else {
            return;
        };
        let mut decoded = BTreeMap::new();
        for (index, item) in items.iter().enumerate() {
            for (phase, path) in item
                .phase_sounds
                .iter()
                .map(|(&phase, path)| (phase, path))
                .chain(item.fired_sound.iter().map(|path| (0, path)))
            {
                let clip = decoded
                    .entry(path)
                    .or_insert_with(|| load_clip(client, path, &mut self.missing_optional));
                if let Some(clip) = clip {
                    output
                        .bank
                        .map_clips
                        .insert((index as u32, phase), clip.clone());
                }
            }
        }
    }

    pub(crate) fn play_map_item_cues(&mut self, phase: u32, cues: &[(u32, u32)]) {
        if phase >= 4 || self.config.fx_gain() == 0. {
            return;
        }
        if let Some(output) = &mut self.output {
            for id in cues {
                if let Some(clip) = output.bank.map_clips.get(id) {
                    output
                        .one_shots
                        .push(new_clip_player(&output.mixer, clip, 1.));
                }
            }
        }
    }

    pub fn status(&self) -> &AudioStatus {
        &self.status
    }

    pub fn missing_optional_assets(&self) -> &[String] {
        &self.missing_optional
    }

    pub fn config(&self) -> &AudioConfig {
        &self.config
    }

    pub(crate) fn set_config(&mut self, config: AudioConfig) {
        self.config = config;
        if let Some(output) = &mut self.output {
            output.apply_config(&self.config);
        }
    }

    /// True only when a real output device is open and ready.
    pub fn has_output(&self) -> bool {
        self.output.is_some()
    }

    pub fn result_music_complete(&self) -> bool {
        self.output
            .as_ref()
            .filter(|output| output.playing_result_music)
            .and_then(|output| output.bgm.as_ref())
            .is_none_or(Player::empty)
    }

    pub fn update(&mut self, frame: &AudioFrame) {
        if self.output.is_none() {
            return;
        }
        let Some(output) = self.output.as_mut() else {
            return;
        };
        if frame.paused {
            output.set_paused(true);
            return;
        }
        output.set_paused(false);
        if frame.phase >= 4 {
            output.stop_race_loops();
        } else {
            output.update_frame(frame, &self.config);
        }
        for event in self.director.frame(frame) {
            output.play_event(&event, &self.config);
        }
        // A retry can discover a corrupt track after the initial bank validation.
        if !output.bank.issues.is_empty() {
            let mut issues = std::mem::take(&mut output.bank.issues);
            eprintln!("audio degraded: {}", issues.join("; "));
            if let AudioStatus::Degraded { assets, .. } = &mut self.status {
                assets.append(&mut issues);
            } else {
                self.status = AudioStatus::Degraded {
                    assets: issues,
                    device: None,
                };
            }
        }
        if !frame.reset && frame.phase < 4 {
            output.update_propulsion(frame, 1.0);
            output.states.update(frame, &output.mixer, &output.bank);
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if paused {
            if let Some(course) = &mut self.course {
                course.stop_sources();
            }
        }
        if let Some(output) = self.output.as_mut() {
            output.set_paused(paused);
        }
    }

    pub fn reset(&mut self) {
        if self.output.is_none() {
            return;
        }
        let events = self.director.force_reset();
        if let Some(output) = self.output.as_mut() {
            output.set_paused(false);
            for event in events {
                output.play_event(&event, &self.config);
            }
        }
    }

    pub fn stop(&mut self) {
        self.course = None;
        if let Some(mut output) = self.output.take() {
            output.stop();
        }
        if self.status != AudioStatus::Headless && self.status != AudioStatus::Disabled {
            self.status = AudioStatus::Stopped;
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ClipKind {
    Draft,
    SlipStream,
    Transforming,
    Pressed,
    Magnet,
    NearbySiren,
    PetJump,
    Countdown,
    Go,
    Lap,
    FinalLap,
    Finish,
    RoomWinner,
    RoomFinish,
    FinishCount,
    Motor,
    Drift,
    Boost(u32),
    DualReady,
    DualBoost,
    Charger,
    Exceed,
    WrongWay,
    Win,
    Lose,
    Collision,
    Shock,
    Reset,
}

// The desktop releases the pack archives after loading. Keep compressed bytes
// until this track wins a draw, then replace them with the reusable PCM.
enum BgmTrack {
    Encoded(Vec<u8>),
    Ready(SamplesBuffer),
}

#[derive(Default)]
pub(crate) struct AudioBank {
    bgm: Vec<(String, BgmTrack)>,
    selected_bgm: Option<usize>,
    clips: BTreeMap<ClipKind, SamplesBuffer>,
    road_configs: Vec<RoadSoundConfig>,
    road_clips: BTreeMap<String, SamplesBuffer>,
    map_clips: BTreeMap<(u32, u32), SamplesBuffer>,
    issues: Vec<String>,
    missing_optional: Vec<String>,
}

// Only owned data crosses the thread boundary. The scene keeps exclusive
// access to Client and the output device is opened after a successful load.
#[derive(Default)]
pub(crate) struct EncodedBank {
    bank: AudioBank,
    clips: Vec<(ClipKind, String, Vec<u8>)>,
    roads: Vec<(String, String, Vec<u8>)>,
}

impl EncodedBank {
    pub(crate) fn read(client: &mut Client<'_>, track_id: &str, engine: &str, grade: u16) -> Self {
        let mut bank = AudioBank::default();
        let booster_delivery = !["castle_I01", "nymph_I01", "nymph_I02"].contains(&track_id);
        let metadata = load_track_metadata(client, track_id, &mut bank.issues);
        let mut entries = Vec::new();
        for prefix in [
            "sound_/bgm",
            "sound_/fx/kart",
            "sound_/fx/etc",
            "sound_/fx/road",
        ] {
            match client.entries_with_prefix(prefix) {
                Ok(found) => entries.extend(found),
                Err(err) => bank
                    .issues
                    .push(format!("{prefix}: enumerate audio: {err}")),
            }
        }
        let mut paths = resolve_audio_paths(&entries, track_id, &metadata);
        paths.motor = find_engine_motor(&entries, engine);
        if let Some(path) = paths.road_config.as_deref() {
            if let Some(bytes) = read_audio(client, path, &mut bank.issues) {
                match parse_road_sound_config(&bytes) {
                    Ok(configs) => bank.road_configs = configs,
                    Err(err) => bank.issues.push(format!("{path}: {err}")),
                }
            }
        }
        if paths.road_config.is_none() {
            bank.missing_optional.push(ROAD_CONFIG_PATH.into());
        }
        for (path, fallback) in [
            (&paths.lap, LAP_CUE_PATH),
            (&paths.final_lap, FINAL_LAP_CUE_PATH),
            (&paths.drift, DRIFT_SOUND_PATH),
            (&paths.boost, BOOST_SOUND_PATH),
            (&paths.collision, COLLISION_SOUND_PATH),
            (&paths.shock, SHOCK_SOUND_PATH),
            (&paths.reset, RESET_SOUND_PATH),
        ] {
            if path.is_none() {
                bank.missing_optional.push(fallback.into());
            }
        }
        paths.road_sounds = resolve_road_sound_paths(&entries, &bank.road_configs);
        for path in paths.bgm_candidates {
            if let Some(bytes) = read_audio(client, &path, &mut bank.issues) {
                bank.bgm.push((path, BgmTrack::Encoded(bytes)));
            }
        }
        let modern = client.modern_layout().unwrap_or_else(|err| {
            bank.issues.push(format!("result music layout: {err}"));
            false
        });
        let mut clips = Vec::new();
        let original_room = client.is_p3563();
        let mut queue = |kind, path: Option<&str>| {
            if let Some(path) = path {
                if let Some(bytes) = read_audio(client, path, &mut bank.issues) {
                    clips.push((kind, path.to_owned(), bytes));
                }
            }
        };
        for (kind, path) in [
            (ClipKind::Countdown, paths.countdown.as_deref()),
            (ClipKind::Go, paths.go.as_deref()),
            (ClipKind::Lap, paths.lap.as_deref()),
            (ClipKind::FinalLap, paths.final_lap.as_deref()),
            (ClipKind::Finish, paths.finish.as_deref()),
            (ClipKind::FinishCount, paths.finish_count.as_deref()),
            (ClipKind::Motor, paths.motor.as_deref()),
            (ClipKind::Drift, paths.drift.as_deref()),
            (
                ClipKind::WrongWay,
                find_fixed(
                    &entries,
                    &["sound_/fx/etc/wrongway.flac", "sound_/fx/etc/wrongway.ogg"],
                )
                .as_deref(),
            ),
            (ClipKind::Collision, paths.collision.as_deref()),
            (ClipKind::Shock, paths.shock.as_deref()),
            (ClipKind::Reset, paths.reset.as_deref()),
        ] {
            queue(kind, path);
        }
        if original_room {
            queue(ClipKind::RoomWinner, Some("sound_/bgm/main/game_win.ogg"));
            queue(ClipKind::RoomFinish, Some("sound_/bgm/main/game_end.ogg"));
        }
        for (kind, path) in state_audio_paths(&entries, engine) {
            queue(kind, path.as_deref());
        }
        for (kind, _, path) in vehicle_audio_paths(
            &entries,
            engine,
            grade,
            booster_delivery,
            paths.boost.as_deref(),
        ) {
            queue(kind, path.as_deref());
        }
        for (outcome, kind) in [
            (FinishOutcome::BeatTarget, ClipKind::Win),
            (FinishOutcome::MissedTarget, ClipKind::Lose),
        ] {
            if let Some(path) = result_music_path(&entries, modern, outcome, &mut bank.issues) {
                if let Some(bytes) = read_audio(client, &path, &mut bank.issues) {
                    clips.push((kind, path, bytes));
                }
            }
        }
        let mut roads = Vec::new();
        for config in &bank.road_configs {
            if let Some(path) = paths.road_sounds.get(&config.name) {
                if let Some(bytes) = read_audio(client, path, &mut bank.issues) {
                    roads.push((config.name.clone(), path.clone(), bytes));
                }
            } else {
                bank.missing_optional
                    .push(format!("sound_/fx/road/{}", config.filename));
            }
        }
        Self { bank, clips, roads }
    }

    fn decode(self) -> AudioBank {
        let mut bank = self.bank;
        bank.shuffle_bgm();
        for (kind, path, bytes) in self.clips {
            if let Some(clip) = decode_bank_clip(&path, bytes, &mut bank.issues) {
                bank.clips.insert(kind, clip);
            }
        }
        for (name, path, bytes) in self.roads {
            if let Some(clip) = decode_bank_clip(&path, bytes, &mut bank.issues) {
                bank.road_clips.insert(name, clip);
            }
        }
        bank
    }

    pub(crate) fn decode_during<T>(
        encoded: Option<Self>,
        build: impl FnOnce() -> Result<T, String>,
    ) -> Result<(T, Option<AudioBank>), String> {
        let Some(encoded) = encoded else {
            return build().map(|scene| (scene, None));
        };
        // One scoped worker per candidate. Even a failed scene build joins it
        // before the renderer is returned for cancellation or another entry.
        std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("race-audio".into())
                .spawn_scoped(scope, move || encoded.decode())
                .map_err(|err| format!("start audio decoder: {err}"))?;
            let scene = build();
            let bank = worker
                .join()
                .map_err(|_| "audio decoder panicked".to_owned());
            Ok((scene?, Some(bank?)))
        })
    }
}

impl AudioBank {
    pub(crate) fn replay_vehicle(client: &mut Client<'_>, engine: &str, grade: u16) -> Self {
        let mut bank = Self::default();
        let entries = match client.entries_with_prefix("sound_/fx/kart") {
            Ok(entries) => entries,
            Err(err) => {
                bank.issues
                    .push(format!("enumerate replay vehicle audio: {err}"));
                return bank;
            }
        };
        let common_boost = find_fixed(
            &entries,
            &[BOOST_SOUND_PATH, "sound_/fx/kart/engine_common/booster.ogg"],
        );
        let paths = [
            (ClipKind::Motor, find_engine_motor(&entries, engine)),
            (ClipKind::Drift, find_fixed(&entries, &[DRIFT_SOUND_PATH])),
        ]
        .into_iter()
        .chain(
            vehicle_audio_paths(&entries, engine, grade, false, common_boost.as_deref())
                .filter(|(kind, _, _)| !matches!(kind, ClipKind::DualReady | ClipKind::Charger))
                .map(|(kind, _, path)| (kind, path)),
        );
        for (kind, path) in paths {
            if let Some(clip) = path.and_then(|path| load_clip(client, &path, &mut bank.issues)) {
                bank.clips.insert(kind, clip);
            }
        }
        bank
    }

    pub(crate) fn replay_engine_pcm(pcm: &openkart_content::Pcm) -> Self {
        let mut bank = Self::default();
        if let (Ok(channels), Ok(rate)) = (u16::from(pcm.channels).try_into(), pcm.rate.try_into())
        {
            let samples = pcm
                .samples
                .iter()
                .map(|v| f32::from(*v) / 32768.)
                .collect::<Vec<_>>();
            bank.clips
                .insert(ClipKind::Motor, SamplesBuffer::new(channels, rate, samples));
        }
        bank
    }

    fn shuffle_bgm(&mut self) {
        self.select_bgm(|count| rand::rng().random_range(0..count));
    }

    fn select_bgm(&mut self, mut draw: impl FnMut(usize) -> usize) {
        self.selected_bgm = None;
        while !self.bgm.is_empty() {
            let index = draw(self.bgm.len());
            let (path, track) = &mut self.bgm[index];
            if let BgmTrack::Encoded(bytes) = track {
                let Some(clip) = decode_bank_clip(path, std::mem::take(bytes), &mut self.issues)
                else {
                    // Redraw from the remaining pool and never retry a broken asset.
                    self.bgm.swap_remove(index);
                    continue;
                };
                *track = BgmTrack::Ready(clip);
            }
            self.selected_bgm = Some(index);
            break;
        }
    }

    fn current_bgm(&self) -> Option<&SamplesBuffer> {
        match &self.bgm[self.selected_bgm?].1 {
            BgmTrack::Ready(clip) => Some(clip),
            BgmTrack::Encoded(_) => None,
        }
    }

    fn validate_minimum(&mut self, config: &AudioConfig, track: &str) {
        if config.bgm_gain() > 0.0 && self.bgm.is_empty() {
            self.issues
                .push(format!("sound_/bgm: no playable music for {track}"));
        }
        if config.fx_gain() > 0.0 {
            for (kind, path) in [
                (ClipKind::Countdown, COUNTDOWN_NUMBER_PATH),
                (ClipKind::Go, COUNTDOWN_GO_PATH),
                (ClipKind::Finish, FINISH_CUE_PATH),
                (ClipKind::Motor, MOTOR_SOUND_PATH),
            ] {
                if self.clip(kind).is_none() {
                    self.issues
                        .push(format!("{path}: required race cue or loop unavailable"));
                }
            }
        }
    }

    fn has_audio(&self) -> bool {
        !(self.bgm.is_empty() && self.clips.is_empty() && self.road_clips.is_empty())
    }

    fn clip(&self, kind: ClipKind) -> Option<&SamplesBuffer> {
        self.clips.get(&kind)
    }

    fn road_config(&self, name: &str) -> Option<&RoadSoundConfig> {
        self.road_configs.iter().find(|config| config.name == name)
    }
}

fn read_audio(client: &mut Client<'_>, path: &str, issues: &mut Vec<String>) -> Option<Vec<u8>> {
    match client.find(path) {
        Ok(Some(bytes)) => Some(bytes),
        Ok(None) => {
            issues.push(format!("{path}: listed audio asset is missing"));
            None
        }
        Err(err) => {
            issues.push(format!("{path}: read audio: {err}"));
            None
        }
    }
}

mod course;
mod decode;
use decode::decode_clip;

#[cfg(test)]
pub(super) fn equipment_motor(
    client: &mut Client<'_>,
    entries: &[String],
    engine: &str,
) -> Option<String> {
    let path = find_engine_motor(entries, engine)?;
    load_clip(client, &path, &mut Vec::new())?;
    Some(path)
}

fn load_clip(
    client: &mut Client<'_>,
    path: &str,
    issues: &mut Vec<String>,
) -> Option<SamplesBuffer> {
    let bytes = read_audio(client, path, issues)?;
    decode_bank_clip(path, bytes, issues)
}

fn resolve_optional_siren_path(
    path: Result<String, String>,
    issues: &mut Vec<String>,
    mut diagnose: impl FnMut(&str),
) -> Option<String> {
    match path {
        Ok(path) => Some(path),
        Err(error) => {
            let message = format!("optional audio asset unavailable: siren: {error}");
            issues.push(message.clone());
            diagnose(&message);
            None
        }
    }
}

fn decode_bank_clip(path: &str, bytes: Vec<u8>, issues: &mut Vec<String>) -> Option<SamplesBuffer> {
    match decode_clip(path, bytes) {
        Ok(clip) => Some(clip),
        Err(err) => {
            issues.push(err);
            None
        }
    }
}

#[derive(Default)]
struct StateVoices {
    focus: usize,
    draft_active: bool,
    vehicle: BTreeMap<ClipKind, Player>,
    magnets: BTreeMap<(usize, u64, usize), Player>,
    sirens: [Option<(Player, Arc<AtomicU32>)>; 2],
}

impl StateVoices {
    fn stop(&mut self) {
        self.draft_active = false;
        self.stop_voices();
    }

    fn stop_voices(&mut self) {
        for voice in self.vehicle.values().chain(self.magnets.values()) {
            voice.stop();
        }
        self.vehicle.clear();
        self.magnets.clear();
        for (voice, _) in std::mem::take(&mut self.sirens).into_iter().flatten() {
            voice.stop();
        }
    }

    fn update(&mut self, frame: &AudioFrame, mixer: &Mixer, bank: &AudioBank) {
        if self.focus != frame.focus {
            self.stop();
            self.focus = frame.focus;
        }
        // Play once on a new burst and let the clip finish after the state ends.
        let previous_burst = std::mem::replace(&mut self.draft_active, frame.draft_active);
        if frame.draft_active && !previous_burst {
            if let Some(clip) = bank.clip(ClipKind::Draft) {
                if let Some(voice) = self
                    .vehicle
                    .insert(ClipKind::Draft, new_clip_player(mixer, clip, 1.))
                {
                    voice.stop();
                }
            }
        } else if !frame.draft_active
            && self
                .vehicle
                .get(&ClipKind::Draft)
                .is_some_and(Player::empty)
        {
            self.vehicle.remove(&ClipKind::Draft);
        }

        // Only the charge cue loops. Keep completed one-shots until their
        // state ends. Pressed clamps both gain bounds to 1.4.
        for (kind, active, gain) in [
            (ClipKind::SlipStream, frame.slipstream_charging, 1.),
            (ClipKind::Transforming, frame.transforming, 1.),
            (ClipKind::Pressed, frame.pressed, 1.4),
        ] {
            if !active {
                if let Some(voice) = self.vehicle.remove(&kind) {
                    voice.stop();
                }
            } else if let Some(clip) = bank.clip(kind) {
                self.vehicle.entry(kind).or_insert_with(|| {
                    let voice = if kind == ClipKind::SlipStream {
                        new_loop_player(mixer, clip)
                    } else {
                        new_clip_player(mixer, clip, gain)
                    };
                    voice.set_volume(gain);
                    voice
                });
            }
        }
        if let Some(clip) = bank.clip(ClipKind::NearbySiren) {
            for (slot, state) in self.sirens.iter_mut().zip(frame.sirens) {
                if let Some((gain, pan)) = state {
                    let (voice, control) = slot.get_or_insert_with(|| {
                        let control = Arc::new(AtomicU32::new(pan.to_bits()));
                        let voice = Player::connect_new(mixer);
                        voice.set_volume(gain);
                        voice.append(course::panned(
                            clip.clone().repeat_infinite(),
                            control.clone(),
                        ));
                        (voice, control)
                    });
                    control.store(pan.to_bits(), Ordering::Relaxed);
                    voice.set_volume(gain);
                } else if let Some((voice, _)) = slot.take() {
                    voice.stop();
                }
            }
        }
        self.magnets.retain(|key, voice| {
            let locked = frame.magnets.contains(key);
            if !locked {
                voice.stop();
            }
            locked
        });
        // B5B993 passes 0xC (no loop). B5B9DD stops a short cast early.
        if let Some(clip) = bank.clip(ClipKind::Magnet) {
            for &key in &frame.magnets {
                self.magnets
                    .entry(key)
                    .or_insert_with(|| new_clip_player(mixer, clip, 1.));
            }
        }
    }
}

struct AudioOutput {
    states: StateVoices,
    mixer: Mixer,
    music_mixer: Mixer,
    fx_bus: Option<Player>,
    _device: Option<MixerDeviceSink>,
    one_shots: Vec<Player>,
    countdown_one_shots: Vec<Player>,
    pet: Option<Player>,
    finish: Option<Player>,
    wrong_way: Option<Player>,
    shock: Option<Player>,
    collision: Option<Player>,
    last_collision: Option<u32>,
    boost: Option<Player>,
    boost_state: u32,
    dual: Option<Player>,
    dual_mode: u8,
    dual_state: u32,
    charger: Option<Player>,
    charger_active: bool,
    exceed: Option<Player>,
    exceed_active: bool,
    bank: AudioBank,
    bgm: Option<Player>,
    playing_result_music: bool,
    motor: Option<Player>,
    observed_motors: BTreeMap<usize, SamplesBuffer>,
    observed_motor_slot: Option<usize>,
    drift: Option<Player>,
    road: Option<Player>,
    road_name: Option<String>,
    road_spacing_elapsed_ms: f64,
    road_spacing_last_time_ms: Option<u32>,
    paused: bool,
}

impl AudioOutput {
    fn new(mixer: Mixer, device: Option<MixerDeviceSink>, bank: AudioBank) -> Self {
        let music_mixer = mixer.clone();
        let (mixer, fx_bus) = if let Some(device) = &device {
            let config = device.config();
            let (fx_mixer, bus) =
                fx_bus(&music_mixer, config.channel_count(), config.sample_rate());
            (fx_mixer, Some(bus))
        } else {
            (mixer, None)
        };
        let bgm = bank
            .current_bgm()
            .map(|clip| new_loop_player(&music_mixer, clip));
        let motor = bank
            .clip(ClipKind::Motor)
            .map(|clip| new_loop_player(&mixer, clip));
        Self {
            mixer,
            music_mixer,
            states: StateVoices::default(),
            fx_bus,
            _device: device,
            bank,
            bgm,
            playing_result_music: false,
            motor,
            observed_motors: BTreeMap::new(),
            observed_motor_slot: None,
            drift: None,
            road: None,
            road_name: None,
            road_spacing_elapsed_ms: 0.0,
            road_spacing_last_time_ms: None,
            paused: false,
            one_shots: Vec::new(),
            countdown_one_shots: Vec::new(),
            pet: None,
            finish: None,
            wrong_way: None,
            shock: None,
            collision: None,
            last_collision: None,
            boost: None,
            boost_state: 0,
            dual: None,
            dual_mode: 0,
            dual_state: 0,
            charger: None,
            charger_active: false,
            exceed: None,
            exceed_active: false,
        }
    }

    fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if paused {
            self.states.stop_voices();
            stop_player(&mut self.pet);
            for voice in self.countdown_one_shots.drain(..) {
                voice.stop();
            }
        }
        for player in self.race_players(std::iter::empty()) {
            if paused {
                player.pause();
            } else {
                player.play();
            }
        }
    }

    fn race_players<'a>(
        &'a self,
        extra_voices: impl Iterator<Item = &'a Player>,
    ) -> impl Iterator<Item = &'a Player> {
        self.motor
            .iter()
            .chain(&self.drift)
            .chain(&self.road)
            .chain(&self.one_shots)
            .chain(extra_voices)
            .chain(&self.finish)
            .chain(&self.wrong_way)
            .chain(&self.shock)
            .chain(&self.collision)
            .chain(&self.boost)
            .chain(&self.dual)
            .chain(&self.charger)
            .chain(&self.exceed)
    }

    fn apply_config(&mut self, config: &AudioConfig) {
        if let Some(bus) = &self.fx_bus {
            bus.set_volume(config.fx_gain());
        }
        if let Some(player) = &self.bgm {
            player.set_volume(config.bgm_gain());
        }
        if !config.road_sound_enabled() {
            stop_player(&mut self.road);
            self.road_name = None;
        }
    }

    fn update_frame(&mut self, frame: &AudioFrame, config: &AudioConfig) {
        self.one_shots.retain(|player| !player.empty());
        self.countdown_one_shots.retain(|player| !player.empty());
        let observed = frame.spectating.then_some(frame.focus);
        if self.observed_motor_slot != observed {
            stop_player(&mut self.motor);
            self.observed_motor_slot = observed;
            // Clear the previous car's sustained boost and pending state transitions.
            stop_player(&mut self.boost);
            self.boost_state = 0;
        }
        if self.motor.is_none() {
            let clip = match observed {
                Some(seat) if seat > 0 => self.observed_motors.get(&seat),
                _ => self.bank.clip(ClipKind::Motor),
            };
            self.motor = clip.map(|clip| new_loop_player(&self.mixer, clip));
        }
        if let Some(player) = &self.motor {
            let speed = frame.speed.max(0.0);
            let pitch = if speed < 128.0 {
                speed * 0.01171875 + 0.25
            } else {
                1.5
            };
            let volume = if speed < 64.0 {
                speed * 0.01171875 + 0.25
            } else {
                1.0
            };
            player.set_speed(pitch.clamp(0.25, 1.5) as f32);
            player.set_volume((volume as f32 * MOTOR_MIX).clamp(0.0, 1.0));
        }
        if let Some(player) = &self.drift {
            player.set_volume(DRIFT_MIX);
        }
        self.update_road(frame, config, 1.0);
    }

    fn update_road(&mut self, frame: &AudioFrame, config: &AudioConfig, fx: f32) {
        let wanted = if config.road_sound_enabled() && fx > 0.0 {
            frame.road_sound.as_deref()
        } else {
            None
        };
        let entering = self.road_name.as_deref() != wanted;
        if entering {
            if let Some(player) = self.road.take() {
                player.stop();
            }
            self.road_name = wanted.map(str::to_owned);
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
        }
        let Some(name) = wanted else {
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            return;
        };
        let Some(configured) = self.bank.road_config(name) else {
            stop_player(&mut self.road);
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            return;
        };
        let Some(clip) = self.bank.road_clips.get(name) else {
            stop_player(&mut self.road);
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            return;
        };
        let level = road_volume_level(configured, frame.speed.max(0.0));
        let gain = (level as f32 * fx * ROAD_MIX).clamp(0.0, 1.0);
        if configured.spacing {
            let delta_ms = self
                .road_spacing_last_time_ms
                .replace(frame.time_ms)
                .map(|previous| frame.time_ms.wrapping_sub(previous) as f64)
                .unwrap_or(0.0);
            if let Some(player) = self.road.as_ref() {
                player.set_volume(gain);
                if player.empty() {
                    stop_player(&mut self.road);
                    self.road_spacing_elapsed_ms = 0.0;
                }
                return;
            }
            self.road_spacing_elapsed_ms += delta_ms;
            if entering
                || self.road_spacing_elapsed_ms >= road_spacing_interval_ms(clip, frame.speed)
            {
                self.road = Some(new_clip_player(&self.mixer, clip, gain));
                self.road_spacing_elapsed_ms = 0.0;
            }
        } else {
            self.road_spacing_elapsed_ms = 0.0;
            self.road_spacing_last_time_ms = Some(frame.time_ms);
            if self.road.is_none() {
                self.road = Some(new_loop_player(&self.mixer, clip));
            }
            if let Some(player) = &self.road {
                player.set_volume(gain);
            }
        }
    }

    fn update_propulsion(&mut self, frame: &AudioFrame, gain: f32) {
        let state = frame.boost_state;
        let dual = frame.dual_boost;
        if state != self.boost_state || dual != self.dual_state {
            // Nitro variants share a single one-shot. A dual boost keeps an
            // existing nitro slot (even after EOF), but cannot start one.
            let keep_nitro = matches!(self.boost_state, 3..=11)
                && matches!(state, 3..=11)
                && self.boost.is_some();
            if state != self.boost_state && !keep_nitro {
                stop_player(&mut self.boost);
                let cue = if matches!(state, 3..=9) { 3 } else { state };
                self.boost = self.voice(ClipKind::Boost(cue), gain * BOOST_MIX);
            }
            if state == 10 && self.dual_mode != 3 {
                stop_player(&mut self.dual);
                self.dual = self.voice(ClipKind::DualBoost, gain * BOOST_MIX);
                self.dual_mode = if self.dual.is_some() { 3 } else { 0 };
            } else if state != 10 {
                if self.dual_mode == 3 {
                    stop_player(&mut self.dual);
                    self.dual_mode = 0;
                }
                if dual == 6 && self.dual_mode == 0 {
                    self.dual = self.voice(ClipKind::DualReady, gain * BOOST_MIX);
                    self.dual_mode = u8::from(self.dual.is_some());
                }
            }
            self.boost_state = state;
            self.dual_state = dual;
        }
        if frame.charger != self.charger_active {
            stop_player(&mut self.charger);
            self.charger = frame
                .charger
                .then(|| self.voice(ClipKind::Charger, gain * BOOST_MIX))
                .flatten();
            self.charger_active = frame.charger;
        }
        if frame.exceed != self.exceed_active {
            stop_player(&mut self.exceed);
            self.exceed = frame
                .exceed
                .then(|| self.voice(ClipKind::Exceed, gain * BOOST_MIX))
                .flatten();
            self.exceed_active = frame.exceed;
        }
    }

    fn clear_feedback(&mut self) {
        self.states.stop();
        for slot in [
            &mut self.drift,
            &mut self.boost,
            &mut self.dual,
            &mut self.charger,
            &mut self.exceed,
            &mut self.shock,
            &mut self.collision,
            &mut self.wrong_way,
        ] {
            stop_player(slot);
        }
        self.boost_state = 0;
        self.dual_state = 0;
        self.dual_mode = 0;
        self.charger_active = false;
        self.exceed_active = false;
    }

    fn play_event(&mut self, event: &AudioEvent, config: &AudioConfig) {
        let fx = if config.fx_gain() > 0.0 { 1.0 } else { 0.0 };
        match *event {
            AudioEvent::Retry => {
                self.clear_feedback();
                stop_player(&mut self.road);
                stop_player(&mut self.motor);
                self.road_name = None;
                self.road_spacing_elapsed_ms = 0.0;
                self.road_spacing_last_time_ms = None;
                self.last_collision = None;
                stop_player(&mut self.bgm);
                self.playing_result_music = false;
                stop_player(&mut self.pet);
                stop_player(&mut self.finish);
                for voice in self.one_shots.drain(..) {
                    voice.stop();
                }
                for voice in self.countdown_one_shots.drain(..) {
                    voice.stop();
                }
                self.bank.shuffle_bgm();
                self.bgm = self.bank.current_bgm().map(|clip| {
                    let player = new_loop_player(&self.music_mixer, clip);
                    player.set_volume(config.bgm_gain());
                    player
                });
            }
            AudioEvent::ResultMusic(outcome) => {
                let kind = match outcome {
                    FinishOutcome::BeatTarget => ClipKind::Win,
                    FinishOutcome::MissedTarget => ClipKind::Lose,
                };
                stop_player(&mut self.bgm);
                self.playing_result_music = true;
                self.bgm = self
                    .bank
                    .clip(kind)
                    .map(|clip| new_clip_player(&self.music_mixer, clip, config.bgm_gain()));
            }
            AudioEvent::CountdownBeep => self.play_clip(ClipKind::Countdown, fx),
            AudioEvent::CountdownGo => self.play_clip(ClipKind::Go, fx),
            AudioEvent::Lap => self.play_clip(ClipKind::Lap, fx),
            AudioEvent::FinalLap => self.play_clip(ClipKind::FinalLap, fx),
            AudioEvent::Finish => self.play_clip(ClipKind::Finish, fx),
            AudioEvent::RoomCrossing { first } => {
                let kind = if first {
                    ClipKind::RoomWinner
                } else {
                    ClipKind::RoomFinish
                };
                if let Some(clip) = self.bank.clip(kind) {
                    stop_player(&mut self.bgm);
                    self.bgm = Some(new_clip_player(&self.music_mixer, clip, config.bgm_gain()));
                } else {
                    self.play_clip(ClipKind::Finish, fx);
                }
            }
            AudioEvent::FinishCount => self.play_clip(ClipKind::FinishCount, fx),
            AudioEvent::WrongWay(active) => {
                stop_player(&mut self.wrong_way);
                if active {
                    self.wrong_way = self.voice(ClipKind::WrongWay, fx);
                }
            }
            AudioEvent::Landing { strength } => {
                if self.shock.as_ref().is_none_or(Player::empty) {
                    let gain = (strength * 0.04).clamp(0.1, 1.0) as f32 * fx;
                    self.shock = self.voice(ClipKind::Shock, gain);
                }
            }
            AudioEvent::Collision { strength, time_ms } => {
                if self.collision.as_ref().is_none_or(Player::empty)
                    && self
                        .last_collision
                        .is_none_or(|last| time_ms.wrapping_sub(last) > 2000)
                {
                    let gain = (strength * 0.1).clamp(0.1, 1.0) as f32 * fx * COLLISION_MIX;
                    self.collision = self.voice(ClipKind::Collision, gain);
                    if self.collision.is_some() {
                        self.last_collision = Some(time_ms);
                    }
                }
            }
            AudioEvent::SteeringCollision { gain } => {
                if fx > 0.0 {
                    stop_player(&mut self.motor);
                    self.play_clip(ClipKind::Collision, gain as f32 * fx * COLLISION_MIX);
                }
            }
            AudioEvent::Reset => {
                self.clear_feedback();
                self.play_clip(ClipKind::Reset, fx);
            }
            AudioEvent::DriftStart => {
                stop_player(&mut self.drift);
                self.drift = self
                    .bank
                    .clip(ClipKind::Drift)
                    .map(|clip| new_loop_player(&self.mixer, clip));
                if let Some(player) = &self.drift {
                    player.set_volume(DRIFT_MIX);
                }
            }
            AudioEvent::DriftStop => stop_player(&mut self.drift),
        }
    }

    fn stop_race_loops(&mut self) {
        stop_player(&mut self.motor);
        stop_player(&mut self.road);
        self.road_name = None;
        self.road_spacing_elapsed_ms = 0.0;
        self.road_spacing_last_time_ms = None;
        self.clear_feedback();
    }

    fn voice(&self, kind: ClipKind, gain: f32) -> Option<Player> {
        if gain <= 0.0 {
            return None;
        }
        self.bank
            .clip(kind)
            .map(|clip| new_clip_player(&self.mixer, clip, gain))
    }

    fn play_pet_cues(&mut self, cues: &[u32], gain: f32) {
        // Each rider drains [generation, serial, cue] once. Shared pets use
        // the same clip, so mix simultaneous jumps as one voice.
        // Idle voices have a separate enable flag outside solo racing.
        if cues.chunks_exact(3).any(|cue| cue[2] == 1) {
            stop_player(&mut self.pet);
            self.pet = self.voice(ClipKind::PetJump, gain);
        }
    }

    fn play_clip(&mut self, kind: ClipKind, gain: f32) {
        if let Some(player) = self.voice(kind, gain) {
            if kind == ClipKind::Finish {
                self.finish = Some(player);
            } else if matches!(
                kind,
                ClipKind::Countdown | ClipKind::Go | ClipKind::FinishCount
            ) {
                self.countdown_one_shots.push(player);
            } else {
                self.one_shots.push(player);
            }
        }
    }

    fn stop(&mut self) {
        self.states.stop();
        let extra_voices = self.pet.iter().chain(&self.countdown_one_shots);
        for player in self.bgm.iter().chain(self.race_players(extra_voices)) {
            player.stop();
        }
    }
}

fn fx_bus(
    output: &Mixer,
    channels: rodio::ChannelCount,
    rate: rodio::SampleRate,
) -> (Mixer, Player) {
    let (mixer, source) = rodio::mixer::mixer(channels, rate);
    // A MixerSource ends when empty. Keep it connected between effects.
    mixer.add(rodio::source::Zero::new(channels, rate));
    let bus = Player::connect_new(output);
    bus.append(source);
    (mixer, bus)
}

fn open_output(bank: AudioBank) -> Result<AudioOutput, String> {
    let mut opened = catch_unwind(AssertUnwindSafe(DeviceSinkBuilder::open_default_sink))
        .map_err(|_| "audio device initialisation failed".to_owned())?
        .map_err(|err| err.to_string())?;
    opened.log_on_drop(false);
    Ok(AudioOutput::new(opened.mixer().clone(), Some(opened), bank))
}

fn stop_player(slot: &mut Option<Player>) {
    if let Some(player) = slot.take() {
        player.stop();
    }
}

fn new_clip_player(mixer: &Mixer, clip: &SamplesBuffer, gain: f32) -> Player {
    let player = Player::connect_new(mixer);
    player.set_volume(gain.min(1.0));
    player.append(clip.clone());
    player
}

fn new_loop_player(mixer: &Mixer, clip: &SamplesBuffer) -> Player {
    let player = Player::connect_new(mixer);
    player.append(clip.clone().repeat_infinite());
    player.set_volume(0.0);
    player
}

fn road_spacing_interval_ms(clip: &SamplesBuffer, speed: f64) -> f64 {
    // The reference host uses `clip length * 5 / speed`; `spacingLen` is
    // parsed from road.bml but was not consumed by that implementation.
    let interval_seconds = if speed < 1.0 {
        1_048_576.0 / f64::from(clip.sample_rate().get())
    } else {
        clip.total_duration()
            .map(|duration| duration.as_secs_f64() * 5.0 / speed)
            .unwrap_or(0.0)
    };
    interval_seconds * 1_000.0
}

fn canonical_path(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_owned()
}

// Resolve each outcome independently. A directory listing is not a
// preference order, so never pick the first of several numbered cues.
fn result_music_path(
    entries: &[String],
    modern: bool,
    outcome: FinishOutcome,
    issues: &mut Vec<String>,
) -> Option<String> {
    use ResultMusicBank::{Classic, Numbered};
    let order = if modern {
        [Numbered, Classic]
    } else {
        [Classic, Numbered]
    };
    for (index, bank) in order.into_iter().enumerate() {
        let music = outcome.cue(bank).music;
        let mut matches = entries
            .iter()
            .map(|p| canonical_path(p))
            .filter(|path| match music {
                ResultMusic::Exact { path: expected } => path.eq_ignore_ascii_case(expected),
                ResultMusic::Numbered {
                    directory,
                    prefix,
                    extension,
                } => path.rsplit_once('/').is_some_and(|(dir, name)| {
                    dir.eq_ignore_ascii_case(directory)
                        && name.starts_with(prefix)
                        && name
                            .rsplit_once('.')
                            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(extension))
                }),
            });
        if let Some(path) = matches.next() {
            if matches.next().is_some() {
                issues.push(format!("result music {outcome:?}: ambiguous {music:?}"));
                continue;
            }
            if index > 0 {
                issues.push(format!(
                    "result music {outcome:?}: {:?} unavailable, using {path}",
                    order[0]
                ));
            }
            return Some(path);
        }
    }
    issues.push(format!(
        "result music {outcome:?}: no unique numbered or classic cue in sound_/bgm/main"
    ));
    None
}

fn find_fixed(entries: &[String], candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        let wanted = canonical_path(candidate);
        if let Some(found) = entries
            .iter()
            .find(|path| canonical_path(path).eq_ignore_ascii_case(&wanted))
        {
            return Some(canonical_path(found));
        }
    }
    None
}

fn valid_theme(theme: &str) -> Option<String> {
    let trimmed = theme.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn theme_prefix(folder: &str) -> Option<&'static str> {
    let lower = folder.to_ascii_lowercase();
    MUSIC_THEMES
        .iter()
        .find(|theme| lower.starts_with(&theme.to_ascii_lowercase()))
        .copied()
}

fn theme_from_texture(texture: &str) -> Option<&'static str> {
    texture.split('|').find_map(|part| {
        let part = part.trim();
        MUSIC_THEMES
            .iter()
            .find(|theme| theme.eq_ignore_ascii_case(part))
            .copied()
    })
}

/// Resolve the BGM theme from track metadata using the reference precedence:
/// `bgmTheme`, `theme`, folder/id prefix, then the first `texTheme` entry.
pub fn resolve_track_theme(track_id: &str, metadata: &TrackAudioMetadata) -> Option<String> {
    let folder = metadata
        .folder
        .as_deref()
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
        .unwrap_or(track_id);
    let explicit = metadata
        .bgm_theme
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(valid_theme)
        .or_else(|| {
            metadata
                .theme
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .and_then(valid_theme)
        });
    if explicit.is_some() {
        return explicit;
    }
    if let Some(theme) = theme_prefix(folder).or_else(|| theme_prefix(track_id)) {
        return Some(theme.to_owned());
    }
    metadata
        .tex_theme
        .as_deref()
        .and_then(theme_from_texture)
        .map(str::to_owned)
}

fn select_theme_bgms(entries: &[String], theme: &str) -> Vec<String> {
    let Some(theme) = valid_theme(theme) else {
        return Vec::new();
    };
    let prefix = format!("sound_/bgm/{}/", theme.to_ascii_lowercase());
    let mut paths: Vec<String> = entries
        .iter()
        .filter(|path| {
            let lower = canonical_path(path).to_ascii_lowercase();
            lower.starts_with(&prefix)
                && lower.ends_with(".ogg")
                && !lower[prefix.len()..].contains('/')
        })
        .map(|path| canonical_path(path))
        .collect();
    paths.sort_by_key(|path| path.to_ascii_lowercase());
    paths.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    paths
}

/// Resolve all available BGM files in `<theme>` and `<theme>2` as one pool.
pub fn resolve_bgm_candidates(
    entries: &[String],
    track_id: &str,
    metadata: &TrackAudioMetadata,
) -> Vec<ResolvedBgm> {
    let Some(theme) = resolve_track_theme(track_id, metadata) else {
        return Vec::new();
    };
    [theme.clone(), format!("{theme}2")]
        .into_iter()
        .flat_map(|candidate| {
            select_theme_bgms(entries, &candidate)
                .into_iter()
                .map(move |path| ResolvedBgm {
                    theme: candidate.clone(),
                    path,
                })
        })
        .collect()
}

/// Resolve every fixed BGM/SFX pack path from a list of pack entry paths.
/// Road-surface clips are resolved separately once `road.bml` is parsed.
pub fn resolve_audio_paths(
    entries: &[String],
    track_id: &str,
    metadata: &TrackAudioMetadata,
) -> AudioAssetPaths {
    let bgm_candidates: Vec<String> = resolve_bgm_candidates(entries, track_id, metadata)
        .into_iter()
        .map(|bgm| bgm.path)
        .collect();
    AudioAssetPaths {
        bgm: bgm_candidates.first().cloned(),
        bgm_candidates,
        countdown: find_fixed(
            entries,
            &[COUNTDOWN_NUMBER_PATH, "sound_/fx/etc/count_n.ogg"],
        ),
        go: find_fixed(entries, &[COUNTDOWN_GO_PATH, "sound_/fx/etc/count_go.ogg"]),
        lap: find_fixed(entries, &[LAP_CUE_PATH, "sound_/fx/etc/lab_count.ogg"]),
        final_lap: find_fixed(
            entries,
            &[FINAL_LAP_CUE_PATH, "sound_/fx/etc/final_lab.ogg"],
        ),
        finish_count: find_fixed(
            entries,
            &[FINISH_CUE_FALLBACK_PATH, "sound_/fx/etc/ro_count.ogg"],
        ),
        finish: find_fixed(
            entries,
            &[
                FINISH_CUE_PATH,
                FINISH_CUE_FALLBACK_PATH,
                "sound_/fx/etc/race_over.ogg",
                "sound_/fx/etc/ro_count.ogg",
            ],
        ),
        motor: find_fixed(entries, &[MOTOR_SOUND_PATH]),
        drift: find_fixed(entries, &[DRIFT_SOUND_PATH]),
        boost: find_fixed(
            entries,
            &[BOOST_SOUND_PATH, "sound_/fx/kart/engine_common/booster.ogg"],
        ),
        shock: find_fixed(entries, &[SHOCK_SOUND_PATH]),
        collision: find_fixed(
            entries,
            &[COLLISION_SOUND_PATH, "sound_/fx/kart/collide.ogg"],
        ),
        reset: find_fixed(entries, &[RESET_SOUND_PATH, "sound_/fx/etc/reset.ogg"]),
        road_config: find_fixed(entries, &[ROAD_CONFIG_PATH, "sound_/fx/road/road.xml"]),
        road_sounds: BTreeMap::new(),
    }
}

fn state_audio_paths(entries: &[String], engine: &str) -> [(ClipKind, Option<String>); 4] {
    [
        (
            ClipKind::Draft,
            find_fixed(entries, &["sound_/fx/kart/draft.ogg"]),
        ),
        (
            ClipKind::SlipStream,
            find_fixed(entries, &["sound_/fx/kart/slipStream.ogg"]),
        ),
        (
            ClipKind::Pressed,
            find_fixed(entries, &["sound_/fx/kart/pressed.ogg"]),
        ),
        (
            ClipKind::Transforming,
            find_fixed(
                entries,
                &[
                    &format!("sound_/fx/kart/engine_{engine}/transforming.ogg"),
                    "sound_/fx/kart/transforming.ogg",
                ],
            ),
        ),
    ]
}

fn vehicle_audio_paths<'a>(
    entries: &'a [String],
    engine: &'a str,
    grade: u16,
    booster_delivery: bool,
    boost_fallback: Option<&'a str>,
) -> impl Iterator<Item = (ClipKind, &'static str, Option<String>)> + use<'a> {
    let engine_path = move |name: &str| format!("sound_/fx/kart/engine_{engine}/{name}.ogg");
    let common_path = |name: &str| format!("sound_/fx/kart/engine_common/{name}.ogg");
    let effects = [
        (ClipKind::Boost(1), "boosterStart", true),
        (ClipKind::Boost(2), "boosterDrift", true),
        (ClipKind::Boost(3), "booster", true),
        (ClipKind::Boost(13), "boosterZone", true),
        (ClipKind::Boost(14), "boosterJumpZone", true),
        (ClipKind::Boost(15), "boosterDelivery", booster_delivery),
        (ClipKind::Boost(18), "boosterPlay", true),
        (ClipKind::DualReady, "dualBoosterReady", grade >= 7),
        (ClipKind::DualBoost, "dualBooster", grade >= 7),
        (ClipKind::Charger, "charger", grade == 9),
        (ClipKind::Exceed, "exceed", grade >= 8),
    ];
    effects
        .into_iter()
        .filter(|(_, _, enabled)| *enabled)
        .map(move |(kind, name, _)| {
            let selected =
                find_fixed(entries, &[&engine_path(name), &common_path(name)]).or_else(|| {
                    (kind == ClipKind::Boost(1))
                        .then(|| boost_fallback.map(str::to_owned))
                        .flatten()
                });
            (kind, name, selected)
        })
}

#[cfg(test)]
pub(super) fn vehicle_audio_snapshot(
    entries: &[String],
    engine: &str,
    grade: u16,
) -> impl Iterator<Item = (&'static str, Option<String>)> {
    let fallback = find_fixed(
        entries,
        &[BOOST_SOUND_PATH, "sound_/fx/kart/engine_common/booster.ogg"],
    );
    std::iter::once(("motor", find_engine_motor(entries, engine)))
        .chain(
            vehicle_audio_paths(entries, engine, grade, true, fallback.as_deref())
                .map(|(_, name, path)| (name, path)),
        )
        .collect::<Vec<_>>()
        .into_iter()
}

#[cfg(test)]
pub(super) fn verify_vehicle_audio(client: &mut Client<'_>, path: &str) -> Result<(), String> {
    let mut issues = Vec::new();
    load_clip(client, path, &mut issues)
        .map(|_| ())
        .ok_or_else(|| format!("{path}: {}", issues.join(", ")))
}

fn find_engine_motor(entries: &[String], engine: &str) -> Option<String> {
    let engine = engine.trim();
    let specific = (!engine.is_empty()
        && !engine.eq_ignore_ascii_case("common")
        && !engine.contains('/')
        && !engine.contains('\\')
        && !engine.contains(".."))
    .then(|| format!("sound_/fx/kart/engine_{engine}/motor.ogg"));
    specific
        .as_deref()
        .and_then(|path| find_fixed(entries, &[path]))
        .or_else(|| find_fixed(entries, &[MOTOR_SOUND_PATH]))
}

/// Parse authored `road.bml`/XML bytes into road sound descriptors.
pub fn parse_road_sound_config(bytes: &[u8]) -> Result<Vec<RoadSoundConfig>, String> {
    let root = parse_pack_document(bytes)
        .ok_or_else(|| "road sound configuration could not be decoded".to_owned())?;
    parse_road_sound_root(&root)
}

/// Parse the decoded road sound document root.
pub fn parse_road_sound_root(root: &Value) -> Result<Vec<RoadSoundConfig>, String> {
    if root["name"].as_str() != Some("road") {
        return Err(format!(
            "road sound root {} is not road",
            root["name"].as_str().unwrap_or("")
        ));
    }
    let mut out = Vec::new();
    for node in root["children"]
        .as_array()
        .ok_or_else(|| "road sound children are invalid".to_owned())?
    {
        if node["name"].as_str() != Some("sound") {
            return Err(format!(
                "road sound child {} is not sound",
                node["name"].as_str().unwrap_or("")
            ));
        }
        let required = |name: &str| {
            node_attr(node, name)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| format!("road sound {name} is missing"))
        };
        let number = |name: &str, fallback: f64| -> Result<f64, String> {
            match node_attr(node, name) {
                None => Ok(fallback),
                Some(text) => text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| format!("road sound {name} is not finite")),
            }
        };
        let name = required("name")?;
        let filename = required("filename")?;
        if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
            return Err(format!("road sound filename {filename} is unsafe"));
        }
        let spacing = match node_attr(node, "spacing").unwrap_or("false") {
            "true" => true,
            "false" => false,
            _ => return Err("road sound spacing is not bool".into()),
        };
        out.push(RoadSoundConfig {
            name,
            filename,
            spacing,
            spacing_len: number("spacingLen", 5.0)?,
            volume0: number("volume0", 0.0)?,
            volume100: number("volume100", 1.0)?,
        });
    }
    Ok(out)
}

/// Resolve descriptor filenames against pack entries under `sound_/fx/road/`.
pub fn resolve_road_sound_paths(
    entries: &[String],
    configs: &[RoadSoundConfig],
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for config in configs {
        for extension in ["flac", "ogg", "wav"] {
            let wanted = format!("sound_/fx/road/{}.{}", config.filename, extension);
            if let Some(found) = find_fixed(entries, &[&wanted]) {
                out.insert(config.name.clone(), found);
                break;
            }
        }
    }
    out
}

fn road_volume_level(config: &RoadSoundConfig, speed: f64) -> f64 {
    let speed = if speed.is_finite() {
        speed.max(0.0)
    } else {
        0.0
    };
    if speed >= config.volume0 {
        if speed < config.volume100 {
            if config.volume100 > config.volume0 {
                (speed - config.volume0) / (config.volume100 - config.volume0)
            } else {
                1.0
            }
        } else {
            1.0
        }
    } else {
        0.0
    }
}

pub(super) fn load_track_metadata(
    client: &mut Client<'_>,
    track_id: &str,
    issues: &mut Vec<String>,
) -> TrackAudioMetadata {
    for candidate in track_metadata_candidates() {
        let bytes = match client.find(&candidate) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(err) => {
                issues.push(format!("{candidate}: read track audio metadata: {err}"));
                continue;
            }
        };
        let Some(root) = parse_pack_document(&bytes) else {
            issues.push(format!("{candidate}: invalid track audio metadata"));
            continue;
        };
        let metadata = TrackAudioMetadata::from_track_list(&root, track_id);
        if metadata != TrackAudioMetadata::default() {
            return metadata;
        }
    }
    TrackAudioMetadata::default()
}

#[cfg(test)]
mod tests;
