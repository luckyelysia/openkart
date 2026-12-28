use crate::{race_lifecycle::INITIAL_EFFECTIVE_TIME_MS, BevyRenderer, RuntimeError};
use openkart_race_hud::presentation::{
    native_ui_patch, HudPresentation, HudPresentationNodes, HudTiming, ObserverView, PauseMenuInput,
};
use openkart_race_hud::{
    commands::{overlay_layers, retained_layers, HudLayer},
    enchant_intro,
    finish::{FinishFrame, FinishNodes, FinishStage, ResultMusicBank},
    orchestrator::LiveTimingNodes,
    solo::HistoricalFrame,
    touch::{nitro_slots, MinimapGeometry, TouchControlGate, TouchControlInput, TouchDriveObservation, TouchHud},
    touch_start::StartArtwork,
    HudInput, HudStyle,
};
use openkart_resources::{asset_graph::SceneSettings, parameters::RacePetClock};


mod drift;
mod menu;
mod rewind_main;
pub(crate) mod solo_hud;
mod world;
pub use world::{WorldDraw, WorldMode};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TouchRequest {
    minimap: Option<MinimapGeometry>,
    controls: Option<TouchControlInput>,
    #[serde(rename = "startArtwork")]
    start_artwork: Option<StartArtwork>,
    #[serde(default)]
    editing: bool,
}

#[derive(bevy::prelude::Component)]
struct BoundTouchStartArtwork(StartArtwork);

#[derive(Clone, Default, bevy::prelude::Component)]
struct BoundEnchantIntro(enchant_intro::EnchantIntro);

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FrameCapabilities {
    pub surface_ready: bool,
    /// The world target admits the native D16-to-D32 resolve.
    pub depth_resolve: bool,
    /// This device can split a D32 world without copying it.
    pub direct_outlines: bool,
    pub boost_blur: bool,
    pub fxaa: bool,
    pub smaa: bool,
    pub outlines: bool,
    pub rewind_trail: bool,
    pub rewind_feedback: bool,
    pub hud_depth: bool,
    pub race_hud: bool,
    pub packed_pause_menu: bool,
    pub action_windows: bool,
    pub warp_bars: bool,
    pub finish_bars: bool,
    pub native_ui: bool,
}

impl FrameCapabilities {
    fn supports_antialiasing(self, method: Antialiasing) -> bool {
        match method {
            Antialiasing::Off => false,
            Antialiasing::Fxaa => self.fxaa,
            Antialiasing::Smaa => self.smaa,
        }
    }

    fn classic_world(self, depth16: bool, method: Antialiasing) -> WorldDraw {
        WorldDraw::plan(
            depth16,
            self.outlines && self.supports_antialiasing(method),
            self.direct_outlines,
            self.depth_resolve,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FrameSettings {
    pub boost_blur: bool,
    pub antialiasing: Antialiasing,
    // Base HUD visibility requested by the UI owner before the current Warp.
    pub hud_screen_visible: bool,
    pub pause: PauseMenuInput,
    /// A host mission can end before the local lap counter finishes.
    /// Advance presentation only, leaving the race observation and records alone.
    #[serde(skip)]
    pub story_result: Option<(u32, openkart_race_hud::finish::FinishOutcome)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FrameStage {
    Ready,
    Driving,
    Finish,
    Results,
    Paused,
}

impl FrameStage {
    pub(crate) fn from_phase(phase: u32) -> Result<Self, RuntimeError> {
        Ok(match phase {
            0 | 1 => Self::Ready,
            2 => Self::Driving,
            3 => Self::Finish,
            4 => Self::Results,
            5 => Self::Paused,
            _ => return Err(RuntimeError::message("Invalid normal-race display phase")),
        })
    }

    pub(crate) fn from_multiplayer(phase: u32) -> Result<Self, RuntimeError> {
        match phase {
            5 => Ok(Self::Results),
            0..=3 => Self::from_phase(phase),
            _ => Err(RuntimeError::message(
                "Invalid multiplayer race display phase",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionWindows {
    Hidden,
    Visible,
    WrongWayOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "pass"
)]
pub enum FramePass {
    Clear,
    World {
        depth_resolve: bool,
    },
    BoostBlur,
    RewindTrail,
    RewindFeedback,
    Antialiasing {
        method: Antialiasing,
    },
    Outlines,
    ClearHudDepth,
    Hud {
        instruments: bool,
        actions: ActionWindows,
    },
    WarpBars {
        height: u32,
    },
    FinishBars {
        height: u32,
    },
    NativeUi {
        race_screen: bool,
    },
    Present,
}

impl FramePass {
    /// Encode the native world passes on a Port target. Other passes have an
    /// existing content encoder and consume the same plan in order.
    pub fn port_row(self, target: u32, view: u32, [width, height]: [u32; 2]) -> Option<[u32; 40]> {
        use crate::render::port::PostProcess;
        let mut row = [0; 40];
        match self {
            Self::Clear => row[..8].copy_from_slice(&[0, target, 3, 0, 0, 0, width, height]),
            Self::World { depth_resolve } => {
                row[..3].copy_from_slice(&[if depth_resolve { 21 } else { 6 }, target, view]);
            }
            Self::BoostBlur => row[..3].copy_from_slice(&[20, target, view]),
            Self::Antialiasing { method } => {
                let kind = match method {
                    Antialiasing::Off => return None,
                    Antialiasing::Fxaa => PostProcess::FXAA_ROW,
                    Antialiasing::Smaa => PostProcess::SMAA_ROW,
                };
                row[..6].copy_from_slice(&[kind, target, 0, 0, width, height]);
            }
            Self::ClearHudDepth => {
                row[..8].copy_from_slice(&[0, target, 2, 0, 0, 0, width, height])
            }
            _ => return None,
        }
        Some(row)
    }
}

/// Write shared race letterbox bars using the existing NativeUI quad path.
pub fn append_warp_bars(
    target: u32,
    white_image: u32,
    size: [u32; 2],
    height: u32,
    commands: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
) -> Result<(), RuntimeError> {
    if height == 0 || height > size[1] / 2 || bytes.len() % 8 != 0 {
        return Err(RuntimeError::message(
            "Invalid race bar geometry or byte arena",
        ));
    }
    let [width, full_height] = size.map(f64::from);
    let height = f64::from(height);
    let offset = u32::try_from(bytes.len())
        .map_err(|_| RuntimeError::message("Race frame byte arena exhausted"))?;
    for top in [0., full_height - height] {
        let quad = openkart_native_ui::quads::encode(
            [0., top, width, height],
            [1., 0., 0., 1., 0., 0.],
            [0., 0., 1., 1.],
            [0., 0., 0., 1.],
            [0., 0., width, full_height],
        )
        .ok_or_else(|| RuntimeError::message("Invalid race bar quad"))?;
        bytes.extend_from_slice(&quad);
    }
    let mut row = [0u32; 40];
    row[..5].copy_from_slice(&[12, target, white_image, 2, offset]);
    commands.extend_from_slice(&row);
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalRaceFrame {
    pub stage: FrameStage,
    pub hud: HudPresentation,
    pub passes: Vec<FramePass>,
    pub hud_layers: Vec<HudLayer>,
    /// The ordinary classic resident draw. Drift publishes the same draw
    /// descriptor with its PBR frame observations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub world: Option<WorldDraw>,
}

/// Use the published driver's clock with the ordinary frame planner. A
/// projected result cannot claim a local best or write a time for a DNF.
fn projected_display(
    frame: &crate::RolloutFrame,
    finish_at_ms: Option<f64>,
    observer: Option<ObserverView>,
) -> Result<(FrameStage, HudTiming, Option<FinishFrame>), RuntimeError> {
    use openkart_race_hud::presentation::{CountdownDisplay, COUNTDOWN_MS};
    let phase = observer.map_or(frame.phase, |view| view.phase(frame.phase));
    let stage = FrameStage::from_phase(phase)?;
    let timing = HudTiming {
        phase,
        time_ms: frame.time_ms,
        elapsed_ms: frame.elapsed_ms,
        paused: stage == FrameStage::Paused,
        resetting: observer.is_none()
            && frame.rider.map_or(frame.reset_kart_action, |pose| pose.resetting),
        countdown: CountdownDisplay::from_lifecycle(
            phase,
            frame.countdown_step,
            frame.countdown_start_ms.map_or(0., |t| t + COUNTDOWN_MS),
            frame.time_ms,
        ),
    };
    let finish = matches!(stage, FrameStage::Finish | FrameStage::Results).then(|| {
        presented_finish(
            phase,
            finish_at_ms.filter(|_| observer.is_none()),
            frame.finish_ms.filter(|_| observer.is_none()),
        )
    });
    Ok((stage, timing, finish))
}

// Both a projected driver and a mission ending between crossings use the
// ordinary result panel without writing a time-trial record.
fn presented_finish(phase: u32, start: Option<f64>, elapsed: Option<f64>) -> FinishFrame {
    let stage = FinishStage::from_race(true, phase);
    FinishFrame {
        stage,
        finish_at_ms: start,
        results: elapsed
            .filter(|_| stage == FinishStage::Results)
            .map(|finish_ms| openkart_race_hud::orchestrator::RaceResults {
                finish_ms,
                whole_race_best_ms: finish_ms,
            }),
        record_at_ms: None,
        lifecycle_complete: stage == FinishStage::Results,
    }
}

impl NormalRaceFrame {
    /// HUD timing for another driver on the same accepted local step.
    pub fn driver_hud(frame: &crate::RolloutFrame) -> Result<HudPresentation, RuntimeError> {
        let (_, timing, finish) = projected_display(frame, None, None)?;
        Ok(HudPresentation::new(timing, true, Default::default()).with_finish(finish))
    }

    fn from_resident(
        world: &bevy::prelude::World,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        mut capabilities: FrameCapabilities,
        settings: FrameSettings,
        historical: Option<HistoricalFrame>,
    ) -> Result<Self, RuntimeError> {
        crate::simulation::validate(world, session)?;
        let model = crate::world_scene::get_model(world, view)
            .filter(|model| model.session == session)
            .ok_or_else(|| RuntimeError::message("Foreign or stale normal-race view"))?;
        let life = crate::race_lifecycle::read(world, session, race)
            .ok_or_else(|| RuntimeError::message("Foreign or stale normal-race lifecycle"))?;
        let classic = if life.is_ordinary_solo()
            && model.instance.drift_pbr.is_none()
            && capabilities.surface_ready
        {
            let draw = capabilities.classic_world(model.instance.depth16, settings.antialiasing);
            capabilities.depth_resolve = draw.depth_resolve;
            capabilities.outlines = draw.split_outlines;
            Some(draw)
        } else {
            None
        };
        let sample = model.instance.projection.as_ref();
        let mut frame = if let Some(p) = sample.filter(|_| historical.is_none()) {
            let observer = p.observer.as_ref().map(|(view, _)| *view);
            let (stage, timing, finish) = projected_display(&p.primary, p.finish_at_ms, observer)?;
            Self::plan(stage, None, height, capabilities, settings, timing, finish)
        } else {
            Self::from_lifecycle(life, race_time, height, capabilities, settings, historical)?
        };
        frame.world = classic;
        Ok(frame)
    }

    /// Feed the live pet from the same countdown and local animation clock as
    /// the ordinary world. Both restart at the lifecycle's effective origin.
    pub fn pet_clock(&self, generation: u32, countdown_step: u32) -> RacePetClock {
        let timing = self.hud.timing;
        RacePetClock {
            generation,
            phase: timing.phase,
            countdown_step,
            countdown_start_ms: timing
                .countdown
                .control_start_ms
                .map(|start| (start - INITIAL_EFFECTIVE_TIME_MS).max(0.) as u32),
        }
    }

    /// Sample the authored world clock from the accepted race observation.
    /// Fixed-step hosts may supply a bounded remainder for running frames.
    pub fn world_time_ms(&self, remainder_ms: f64) -> f64 {
        let interpolate = matches!(self.stage, FrameStage::Ready | FrameStage::Driving)
            && !self.hud.timing.paused
            && self.hud.finish.is_none();
        let remainder = if interpolate { remainder_ms } else { 0. };
        self.hud.timing.time_ms + remainder - INITIAL_EFFECTIVE_TIME_MS
    }

    fn touch_hud(
        &self,
        world: &mut bevy::prelude::World,
        slots: Option<[bool; 3]>,
        request: &TouchRequest,
        gate: TouchControlGate,
    ) -> Result<TouchHud, RuntimeError> {
        let read_controls = request.controls.is_some() && !gate.rewinding;
        let (slots, live) = match slots {
            Some(slots) if !read_controls => (slots, None),
            _ => crate::physics_observation::read(world, |physics| {
                let slots = match slots {
                    Some(slots) => slots,
                    None => {
                        let slots = physics.slots()?;
                        nitro_slots(
                            slots
                                .items
                                .iter()
                                .copied()
                                .zip(slots.disabled.iter().map(|disabled| *disabled != 0.)),
                        )
                    }
                };
                let live = read_controls.then(|| {
                    let feedback = physics.driving_feedback();
                    TouchDriveObservation {
                        small_boost_ready: feedback.small_boost_ready,
                        secondary: feedback
                            .secondary_supported
                            .then_some((feedback.secondary_charge, feedback.secondary_active)),
                    }
                });
                Ok((slots, live))
            })
            .map_err(RuntimeError::message)?,
        };
        let minimap = request
            .minimap
            .filter(|_| self.hud_layers.contains(&HudLayer::Minimap))
            .and_then(MinimapGeometry::layout);
        let touch = TouchHud::new(self.hud.timing, slots, minimap);
        Ok(match request.controls {
            Some(input) => touch.with_controls(self.hud.timing, input, gate, live),
            None => touch,
        })
    }

    fn from_lifecycle(
        life: &crate::race_lifecycle::Lifecycle,
        race_time: u32,
        height: u32,
        capabilities: FrameCapabilities,
        mut settings: FrameSettings,
        historical: Option<HistoricalFrame>,
    ) -> Result<Self, RuntimeError> {
        let (stage, warp, timing, finish) = if let Some(historical) = historical {
            settings.pause.suppressed = true;
            let timing = life.historical_hud_timing(historical.time_ms)?;
            (FrameStage::from_phase(timing.phase)?, None, timing, None)
        } else if let Some((age, outcome)) = settings.story_result {
            let (_, _, mut timing) = life.frame_display(race_time)?;
            let start = timing.time_ms;
            timing.time_ms += f64::from(age);
            let passed = outcome == openkart_race_hud::finish::FinishOutcome::BeatTarget;
            timing.phase = if passed && age > 3000 { 4 } else { 3 };
            timing.paused = false;
            timing.resetting = false;
            timing.countdown = Default::default();
            let finish = presented_finish(
                timing.phase,
                Some(start),
                passed.then_some(timing.elapsed_ms),
            );
            (
                FrameStage::from_phase(timing.phase)?,
                None,
                timing,
                Some(finish),
            )
        } else {
            let (stage, warp, timing) = life.frame_display(race_time)?;
            (stage, warp, timing, life.ordinary_finish_frame())
        };
        Ok(Self::plan(
            stage, warp, height, capabilities, settings, timing, finish,
        ))
    }

    fn plan(
        stage: FrameStage,
        warp: Option<openkart_rules::warp::WarpView>,
        height: u32,
        capabilities: FrameCapabilities,
        settings: FrameSettings,
        timing: HudTiming,
        finish: Option<FinishFrame>,
    ) -> Self {
        let mut passes = Vec::new();
        let warp_hidden = warp.as_ref().is_some_and(|state| state.blocks);
        let hud = HudPresentation::new(
            timing,
            settings.hud_screen_visible && !warp_hidden,
            settings.pause,
        )
        .with_finish(finish);
        if !capabilities.surface_ready {
            return Self { stage, hud, passes, hud_layers: Vec::new(), world: None };
        }
        let race_screen = hud.screen_visible;

        passes.extend([
            FramePass::Clear,
            FramePass::World {
                depth_resolve: capabilities.depth_resolve,
            },
        ]);
        // The native blur must sample the base view before the rewind trail's
        // ordered view barrier can submit it.
        if settings.boost_blur && capabilities.boost_blur {
            passes.push(FramePass::BoostBlur);
        }
        if capabilities.rewind_trail && matches!(stage, FrameStage::Driving | FrameStage::Paused) {
            passes.push(FramePass::RewindTrail);
        }
        if capabilities.rewind_feedback && matches!(stage, FrameStage::Driving | FrameStage::Paused)
        {
            passes.push(FramePass::RewindFeedback);
        }
        let method = settings.antialiasing;
        if capabilities.supports_antialiasing(method) {
            passes.push(FramePass::Antialiasing { method });
        }
        if capabilities.outlines {
            passes.push(FramePass::Outlines);
        }
        let instruments = capabilities.race_hud && race_screen;
        let actions = match (capabilities.action_windows, warp_hidden) {
            (true, false) => ActionWindows::Visible,
            (true, true) => ActionWindows::WrongWayOnly,
            (false, _) => ActionWindows::Hidden,
        };
        let packed_pause_menu = capabilities.packed_pause_menu && hud.pause_menu_visible;
        if instruments
            || actions != ActionWindows::Hidden
            || packed_pause_menu
            || capabilities.race_hud && finish.is_some()
        {
            if capabilities.hud_depth {
                passes.push(FramePass::ClearHudDepth);
            }
            passes.push(FramePass::Hud {
                instruments,
                actions,
            });
        }
        if let Some(warp) = warp.filter(|_| capabilities.warp_bars) {
            let height =
                openkart_race_hud::finish::letterbox_height(height.into(), warp.ratio * 375.)
                    as u32;
            if height > 0 {
                passes.push(FramePass::WarpBars { height });
            }
        }
        if let Some(start) = finish.and_then(|frame| frame.finish_at_ms).filter(|_| capabilities.finish_bars) {
            let height = openkart_race_hud::finish::letterbox_height(
                height.into(), timing.time_ms - start,
            ) as u32;
            if height > 0 {
                passes.push(FramePass::FinishBars { height });
            }
        }
        if capabilities.native_ui {
            passes.push(FramePass::NativeUi { race_screen });
        }
        passes.push(FramePass::Present);
        let hud_layers = overlay_layers(
            instruments,
            capabilities.race_hud &&
                finish.is_some_and(|frame| frame.stage == FinishStage::Finish),
            actions == ActionWindows::Visible
                && matches!(stage, FrameStage::Ready | FrameStage::Driving | FrameStage::Paused),
        );
        Self { stage, hud, passes, hud_layers, world: None }
    }
}

/// Authored world projection, clear and fog settings.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceWorldLook {
    pub camera_far: f64,
    pub clear_color: [f32; 4],
    pub fog: Option<[f64; 7]>,
}
impl RaceWorldLook {
    pub const SKYDOME_NAME: &str = "skydome.1s";
    /// Authored Z-up to race Y-up, with the original 1:100 scale and the
    /// camera-centered flag. The native world still owns per-frame placement.
    pub const SKYDOME_PARENT: [f64; 17] = [
        0.01, 0., 0., 0.,
        0., 0., -0.01, 0.,
        0., 0.01, 0., 0.,
        0., 0., 0., 1.,
        1.,
    ];

    pub fn from_scene(settings: &SceneSettings) -> Self {
        let camera_far = settings
            .camera_far
            .filter(|v| v.is_finite() && *v > 10.)
            .unwrap_or(300.);
        let mut clear_color = [0.52, 0.72, 0.94, 1.];
        let fog = settings.fog.as_ref().and_then(|fog| {
            let [r, g, b] = [fog.r, fog.g, fog.b].map(|value| (value / 255.).clamp(0., 1.));
            clear_color = [r as f32, g as f32, b as f32, 1.];
            let values = [
                fog.mode,
                r,
                g,
                b,
                fog.start.unwrap_or(0.5) * camera_far,
                fog.end.unwrap_or(1.) * camera_far,
                (fog.density.unwrap_or(1.) / camera_far).max(0.),
            ];
            Self::valid_fog(&values).then_some(values)
        });
        Self {
            camera_far,
            clear_color,
            fog,
        }
    }

    pub(crate) fn valid_fog(values: &[f64; 7]) -> bool {
        values.iter().all(|v| v.is_finite())
            && [0., 1., 2., 3.].contains(&values[0])
            && (values[0] != 3. || values[5] > values[4])
            && values[6] >= 0.
    }

    pub fn skydome_variant(
        source: &crate::resources::ResourceAsset,
    ) -> Result<crate::resources::ResourceAsset, RuntimeError> {
        let manifest: serde_json::Value = serde_json::from_str(&source.scene_requirements()?)
            .map_err(|err| RuntimeError::message(&err.to_string()))?;
        source.scene_variant(&serde_json::json!({
            "roots": [manifest["rootObject"]],
            "depthDisabled": true,
            "invisible": [],
            "matrixOnly": [],
            "alpha": [],
            "z": [],
            "poses": [],
        }).to_string())
    }
}

impl BevyRenderer {
    /// Resolve an ordinary race menu intent against the resident
    /// lifecycle. This read leaves the actual transition to the existing API.
    pub fn normal_race_pause_command(
        &mut self,
        session: u32,
        race: u32,
        intent: openkart_race_hud::presentation::PauseIntent,
    ) -> Result<Option<openkart_race_hud::presentation::PauseCommand>, RuntimeError> {
        let world = self.main_world()?;
        crate::simulation::validate(&world, session)?;
        let life = crate::race_lifecycle::read(&world, session, race)
            .ok_or_else(|| RuntimeError::message("Foreign or stale normal-race lifecycle"))?;
        #[cfg(not(target_arch = "wasm32"))]
        let field_running = crate::race_lifecycle::race_entity(&world, session, race)
            .and_then(|entity| world.get::<crate::race_lifecycle::closed::grid::RaceField>(entity))
            .is_some_and(|field| field.has_unfinished_field());
        #[cfg(target_arch = "wasm32")]
        let field_running = false;
        Ok(life.pause_command(intent, field_running))
    }

    /// String/JSON adapter for WASM host bindings.
    pub fn normal_race_pause_command_json(
        &mut self,
        session: u32,
        race: u32,
        intent: &str,
    ) -> Result<String, RuntimeError> {
        if intent.trim_start().starts_with('{') {
            let request = serde_json::from_str::<menu::Request>(intent)
                .map_err(|err| RuntimeError::message(&format!("Invalid ordinary menu request: {err}")))?;
            let mut world = self.main_world()?;
            let decision = menu::update(&mut world, session, race,
                |state, generation, phase, resume_phase| state.decide(generation, phase, resume_phase, request))?;
            return serde_json::to_string(&decision).map_err(|err| RuntimeError::message(&err.to_string()));
        }
        let intent = serde_json::from_value(serde_json::Value::String(intent.to_owned()))
            .map_err(|_| RuntimeError::message("Invalid race pause intent"))?;
        let command = self.normal_race_pause_command(session, race, intent)?;
        serde_json::to_string(&command).map_err(|err| RuntimeError::message(&err.to_string()))
    }

    /// Read the current ordinary race owner without advancing time or consuming
    /// any actions. Use the effective observation time for single-player or
    /// the multiplayer session's `time` in its host-clock domain.
    pub fn normal_race_frame(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        capabilities: FrameCapabilities,
        settings: FrameSettings,
    ) -> Result<NormalRaceFrame, RuntimeError> {
        self.plan_normal_race_frame(
            session, race, view, race_time, height, capabilities, settings, None,
        )
    }

    fn plan_normal_race_frame(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        capabilities: FrameCapabilities,
        settings: FrameSettings,
        historical: Option<HistoricalFrame>,
    ) -> Result<NormalRaceFrame, RuntimeError> {
        let world = self.main_world()?;
        NormalRaceFrame::from_resident(
            &world, session, race, view, race_time, height, capabilities, settings, historical,
        )
    }

    /// Browser bridge can request and consume the same ordered, named passes.
    /// Pass `historical: {timeMs, animationTimeMs}` to project a captured
    /// driving frame while the ordinary race's live clock is paused.
    /// Supplying authored node IDs includes a directly applicable `hudPatch`.
    /// Ordinary solo touch controls can request `touchHud` on the same frame.
    /// An admitted Drift view can request `driftWorld: {samplePosition: [x,z]}`
    /// with the current live or captured historical car position.
    pub fn normal_race_frame_json(
        &mut self,
        session: u32,
        race: u32,
        view: u32,
        race_time: u32,
        height: u32,
        request: &str,
    ) -> Result<String, RuntimeError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct LiveTiming {
            nodes: LiveTimingNodes,
            lap: u32,
            total_laps: u32,
            best_lap_ms: f64,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum HudBarriers {
            Count(u16),
            Snapshot {
                version: u32,
                #[serde(rename = "wallTimeMs")]
                wall_time_ms: f64,
                #[serde(rename = "rewindOverview")]
                rewind_overview: Option<openkart_race_hud::rewind_overview::RewindOverviewInput>,
            },
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Request {
            capabilities: FrameCapabilities,
            settings: FrameSettings,
            menu: Option<menu::Context>,
            #[serde(rename = "hudNodes")]
            hud_nodes: Option<HudPresentationNodes>,
            #[serde(rename = "finishNodes")]
            finish_nodes: Option<FinishNodes>,
            #[serde(rename = "finishCue")]
            finish_cue: Option<ResultMusicBank>,
            #[serde(rename = "enchantIntro")]
            enchant_intro: Option<Vec<enchant_intro::Row>>,
            #[serde(default, rename = "classicTiming")]
            classic_timing: bool,
            #[serde(rename = "hudBarriers")]
            hud_barriers: Option<HudBarriers>,
            #[serde(rename = "liveTiming")]
            live_timing: Option<LiveTiming>,
            #[serde(rename = "soloHud")]
            solo_hud: Option<solo_hud::Request>,
            #[serde(rename = "touchHud")]
            touch_hud: Option<TouchRequest>,
            historical: Option<HistoricalFrame>,
            #[serde(rename = "driftWorld")]
            drift_world: Option<drift::FrameRequest>,
            #[serde(rename = "rewindMain")]
            rewind_main: Option<rewind_main::Request>,
        }
        let request: Request = serde_json::from_str(request).map_err(|err| {
            RuntimeError::message(&format!("Invalid normal-race frame request: {err}"))
        })?;
        let historical = request
            .historical
            .map(HistoricalFrame::validate)
            .transpose()
            .map_err(|err| RuntimeError::message(&err))?;
        let mut capabilities = request.capabilities;
        let drift_world = if let Some(drift_request) = request.drift_world {
            let world = self.main_world()?;
            let plan = drift::frame(
                &world,
                session,
                race,
                view,
                request.settings.antialiasing,
                capabilities.direct_outlines,
                drift_request,
            )?;
            capabilities.depth_resolve = plan.depth_resolve();
            Some(plan)
        } else {
            None
        };
        let rewinding = historical.is_some()
            || request.rewind_main.as_ref().is_some_and(rewind_main::Request::blocks_touch)
            || request.menu.is_some_and(|context| context.rewind != menu::Rewind::None);
        let mut settings = request.settings;
        let menu = if let Some(mut context) = request.menu {
            context.surface_ready &= capabilities.surface_ready;
            if rewinding && context.rewind == menu::Rewind::None {
                context.rewind = menu::Rewind::Animating;
            }
            let mut world = self.main_world()?;
            let plan = menu::update(&mut world, session, race,
                |state, generation, phase, _| state.view(generation, phase, context))?;
            settings.pause = plan.pause;
            Some(plan)
        } else {
            None
        };
        let mut frame = self.plan_normal_race_frame(
            session,
            race,
            view,
            race_time,
            height,
            capabilities,
            settings,
            historical,
        )?;
        let (rewind_main, solo_hud) = if let Some(input) = request.rewind_main {
            let world = self.main_world()?;
            let (entity, motion, plan) = rewind_main::plan(&world, session, race, &frame, historical, input)?;
            frame.passes.retain(|pass| plan.retain_pass(pass));
            let hud = request.solo_hud.map(|hud| hud.select_observation(historical)).transpose()?;
            (Some((entity, motion, plan)), hud)
        } else {
            (None, request.solo_hud)
        };
        let mut output =
            serde_json::to_value(&frame).map_err(|err| RuntimeError::message(&err.to_string()))?;
        if let Some(menu) = menu {
            output["menu"] = serde_json::json!(menu);
        }
        if let Some(drift_world) = drift_world {
            output["driftWorld"] = serde_json::json!(drift_world);
        }
        if let Some(historical) = historical {
            output["historical"] = serde_json::json!(historical);
        }
        if let Some(bank) = request.finish_cue.filter(|_| historical.is_none()) {
            let world = self.main_world()?;
            let outcome = crate::race_lifecycle::read(&world, session, race)
                .and_then(|life| life.ordinary_finish_outcome());
            output["finishCue"] = serde_json::json!(outcome.map(|outcome| outcome.cue(bank)));
        }
        let enchant_intro = if let Some(rows) = request.enchant_intro.filter(|_| !rewinding && !frame.passes.is_empty()) {
            let world = self.main_world()?;
            if !crate::race_lifecycle::read(&world, session, race).is_some_and(|life| life.is_ordinary_solo()) {
                return Err(RuntimeError::message("Enchant intro requires an ordinary solo race"));
            }
            let entity = crate::race_lifecycle::race_entity(&world, session, race)
                .ok_or_else(|| RuntimeError::message("Foreign or stale enchant intro owner"))?;
            let generation = crate::engine_frame::revision(&world, session, race)?.generation;
            let mut state = world.get::<BoundEnchantIntro>(entity).cloned().unwrap_or_default();
            let timing = frame.hud.timing;
            let plan = state.0.plan(generation, &rows, timing.time_ms.trunc(), timing.countdown.control_start_ms)
                .map_err(RuntimeError::message)?;
            Some((entity, state, plan))
        } else {
            None
        };
        let mut bound_artwork = None;
        if let Some(mut touch) = request.touch_hud {
            let mut world = self.main_world()?;
            if !crate::race_lifecycle::read(&world, session, race)
                .is_some_and(|life| life.is_ordinary_solo())
            {
                return Err(RuntimeError::message(
                    "Touch HUD requires an ordinary solo race",
                ));
            }
            let slots = solo_hud.as_ref().map(solo_hud::Request::touch_nitro_slots)
                .or_else(|| historical.is_some().then_some([false; 3]));
            let gate = TouchControlGate {
                surface_ready: !frame.passes.is_empty(),
                finish_menu: settings.pause.finish_menu,
                rewinding,
                settings_open: menu.is_some_and(|plan| plan.settings_id.is_some()),
            };
            let mut hud = frame.touch_hud(&mut world, slots, &touch, gate)?;
            if touch.controls.is_some() {
                let entity = crate::race_lifecycle::race_entity(&world, session, race)
                    .ok_or_else(|| RuntimeError::message("Foreign or stale touch artwork owner"))?;
                let artwork = touch.start_artwork.as_ref().or_else(|| {
                    world.get::<BoundTouchStartArtwork>(entity).map(|bound| &bound.0)
                });
                if let Some(artwork) = artwork {
                    hud.sample_start_artwork(artwork, touch.editing && gate.settings_open);
                }
                bound_artwork = touch.start_artwork
                    .take()
                    .map(|artwork| (entity, BoundTouchStartArtwork(artwork)));
            } else if touch.start_artwork.is_some() {
                return Err(RuntimeError::message("Touch artwork requires the shared touch controls"));
            }
            output["touchHud"] = serde_json::json!(hud);
        }
        if let Some(solo) = solo_hud {
            if request.live_timing.is_some() {
                return Err(RuntimeError::message("soloHud already owns live timing"));
            }
            let mut world = self.main_world()?;
            if let Some(plan) = solo_hud::plan(
                &mut world,
                session,
                race,
                &frame,
                solo.with_historical(historical),
                request.classic_timing,
                request.hud_nodes,
                request.finish_nodes,
            )? {
                if !plan.uses_boost_overlay() {
                    output["hudLayers"] = serde_json::json!(frame.hud_layers.iter()
                        .filter(|layer| **layer != HudLayer::Boost).collect::<Vec<_>>());
                }
                output["hudPatch"] = plan.patch;
                output["soloHud"] = plan.signals;
            }
        } else if request.hud_nodes.is_some() || request.finish_nodes.is_some() || request.live_timing.is_some() {
            let mut patches = request
                .hud_nodes
                .map_or_else(Vec::new, |nodes| frame.hud.patches(nodes));
            let style = HudStyle::from_modern_layout(!request.classic_timing);
            if let Some(nodes) = request.finish_nodes {
                patches.extend(frame.hud.finish.unwrap_or_default().patches(nodes, style));
            }
            if let Some(timing) = request.live_timing {
                patches.extend(timing.nodes.patches(&HudInput {
                    lap: timing.lap,
                    total_laps: timing.total_laps,
                    best_lap_ms: timing.best_lap_ms,
                    elapsed_ms: frame.hud.timing.elapsed_ms,
                    finished: frame.hud.finish.is_some(),
                    ..HudInput::default()
                }, style, false));
            }
            output["hudPatch"] = native_ui_patch(patches);
        }
        if let Some(barriers) = request.hud_barriers {
            let ready = frame.passes.iter().any(|pass| matches!(pass, FramePass::NativeUi { .. }));
            match barriers {
                HudBarriers::Count(count) if ready => {
                    output["retainedHudLayers"] = serde_json::json!(retained_layers(count.into()).collect::<Vec<_>>());
                }
                HudBarriers::Snapshot { version, wall_time_ms, rewind_overview } if ready => {
                    let mut world = self.main_world()?;
                    let (layers, reset) = solo_hud::paint_order(
                        &mut world, session, race, version, wall_time_ms, historical, rewind_overview.as_ref(),
                    )?;
                    output["retainedHudLayers"] = serde_json::json!(layers);
                    if reset {
                        output["rewindOverviewReset"] = true.into();
                    }
                }
                _ => {
                    let mut world = self.main_world()?;
                    if solo_hud::hide_overview(&mut world, session, race) {
                        output["rewindOverviewReset"] = true.into();
                    }
                    output["retainedHudLayers"] = serde_json::json!([]);
                }
            }
        }
        if let Some((entity, motion, plan)) = rewind_main {
            self.main_world()?.entity_mut(entity).insert(motion);
            output["rewindMain"] = serde_json::json!(plan);
        }
        if let Some((entity, artwork)) = bound_artwork {
            self.main_world()?.entity_mut(entity).insert(artwork);
        }
        if let Some((entity, state, plan)) = enchant_intro {
            self.main_world()?.entity_mut(entity).insert(state);
            output["enchantIntro"] = serde_json::json!(plan);
        }
        Ok(output.to_string())
    }
}

#[cfg(test)]
#[path = "desktop/tests.rs"]
mod tests;
