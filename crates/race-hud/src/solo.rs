//! Lifetime and wire inputs for a bound ordinary solo HUD.
use crate::{
    dashboard::Dashboard,
    finish::FinishNodes,
    orchestrator::{retained_sample_needs_reset, AttributeKind, MapPass, NodePatch},
    presentation::{HudPresentation, HudPresentationNodes},
    rank, tachometer, DisplayLayout, HudGroup, HudInput, HudStyle, OverlayNodes, PackNodes,
    RaceHud, Rect, SlotDefinitions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pack: PackNodes,
    #[serde(default)]
    overlay: OverlayNodes,
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    slot_definitions: Option<SlotDefinitions>,
    #[serde(default)]
    combined_lap: bool,
    #[serde(default)]
    dashboard: Option<DashboardBinding>,
    #[serde(default)]
    independent_boost: IndependentBoost,
    rank_board: Option<rank::Board>,
    rank_local: Option<LocalRankBinding>,
    nine_boost: Option<RetainedBoostBinding>,
    rewind_overview: Option<u32>,
    scoped_minimap: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    node: u32,
    rect: Rect,
    anchor: Option<Anchor>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Anchor {
    Left,
    Center,
    Minimap,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DashboardBinding {
    template: String,
    source: Value,
    #[serde(default)]
    geometry: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalRankBinding {
    row: u32,
    authored_visible: bool,
    ancestors_visible: Option<bool>,
    portrait_rect: Option<[f64; 4]>,
    anchor_group: Option<u32>,
}

impl LocalRankBinding {
    fn validate(&self, groups: &[Group], board: Option<&rank::Board>) -> Result<(), String> {
        if self
            .portrait_rect
            .is_some_and(|rect| !crate::rider_portrait::valid_rect(rect))
            || self
                .anchor_group
                .is_some_and(|node| !groups.iter().any(|group| group.node == node))
            || board.is_some_and(|board| !board.is_local_row(self.row))
        {
            return Err("Invalid ordinary local rank row binding".into());
        }
        Ok(())
    }

    fn add_signals(
        &self,
        signals: &mut Value,
        hud: &RaceHud,
        screen: bool,
        rank: Option<&rank::BoardFrame>,
    ) {
        let visible = crate::rider_portrait::visible(
            screen && self.ancestors_visible.unwrap_or(true),
            rank.is_some() || self.authored_visible,
        );
        signals["localRowVisible"] = visible.into();
        if let Some(mut rect) = self.portrait_rect.filter(|_| visible) {
            rect[0] += self
                .anchor_group
                .map_or(0., |node| hud.horizontal_offset(node));
            rect[1] += rank.map_or(0., |rank| rank.local_y);
            signals["portraitRect"] = json!(rect);
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetainedBoostBinding {
    template: Option<String>,
    source: Value,
    geometry: Vec<f64>,
}

impl RetainedBoostBinding {
    fn build(&self) -> Result<crate::retained_boost::RetainedNineBoost, String> {
        use crate::retained_boost::{RetainedNineBoost, NINE_SOLO_TEMPLATE};
        let template = self.template.as_deref().unwrap_or(NINE_SOLO_TEMPLATE);
        RetainedNineBoost::bind_template(&self.source, template, &self.geometry)?
            .ok_or_else(|| format!("{template}: missing retained boost nodes"))
    }
}

impl Binding {
    /// Check node identities against the actual retained tree before accepting
    /// this binding. Dashboard source rows use that same ID space.
    pub fn validate_nodes(
        &self,
        hud: HudPresentationNodes,
        finish: FinishNodes,
        contains: impl Fn(u32) -> bool,
    ) -> Result<(), String> {
        let p = &self.pack;
        let ids = [
            p.lap,
            p.total_lap,
            p.speed_text,
            p.speed_hand,
            p.mq_gauge,
            p.classic_rank,
            finish.banner,
            finish.panel,
            finish.times,
            finish.record,
            hud.screen,
            hud.pause,
            hud.cancel,
            hud.countdown,
            self.overlay.countdown,
            self.overlay
                .slot_background
                .map(|background| background.node),
            self.overlay.rank_number,
            self.overlay.rank_suffix,
            self.rewind_overview,
            self.rank_local.as_ref().map(|binding| binding.row),
        ]
        .into_iter()
        .chain(p.time)
        .chain(p.best)
        .chain(finish.time)
        .chain(finish.best)
        .flatten()
        .chain(self.overlay.slot_frames.iter().copied())
        .chain(self.overlay.slot_icons.iter().flat_map(|icons| {
            [
                icons.item6,
                icons.item14,
                icons.item_disabled6,
                icons.item_disabled14,
            ]
            .into_iter()
            .flatten()
            .chain(icons.extra_items.values().copied())
        }))
        .chain(self.groups.iter().map(|group| group.node))
        .chain(self.rank_board.iter().flat_map(rank::Board::nodes));
        for id in ids {
            if !contains(id) {
                return Err(format!("HUD node {id} is outside the retained tree"));
            }
        }
        if let Some(dashboard) = &self.dashboard {
            let nodes = dashboard.source["nodes"]
                .as_array()
                .ok_or("Missing dashboard rows")?;
            if !nodes.iter().any(|node| {
                crate::document::row_attr(node, "hudSourceTemplate") == Some(&dashboard.template)
            }) {
                return Err("No retained nodes for the selected dashboard template".into());
            }
            for node in nodes {
                let id = node["id"]
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or("Invalid dashboard node ID")?;
                if !contains(id) {
                    return Err(format!("Dashboard node {id} is outside the retained tree"));
                }
            }
        }
        if let Some(binding) = &self.nine_boost {
            for id in binding.build()?.nodes() {
                if !contains(id) {
                    return Err(format!("HUD node {id} is outside the retained tree"));
                }
            }
        }
        Ok(())
    }

    fn build(
        &self,
        style: HudStyle,
        hud_nodes: HudPresentationNodes,
        finish: FinishNodes,
    ) -> Result<RaceHud, String> {
        let mut pack = self.pack.clone();
        pack.finish_panel = finish.banner;
        pack.result_panel = finish.panel;
        pack.result_times = finish.times;
        pack.new_record = finish.record;
        pack.result_time = finish.time;
        pack.result_best = finish.best;
        let mut overlay = self.overlay.clone();
        if let Some(background) = overlay.slot_background {
            if style.slot_style() != crate::SlotStyle::Classic
                || !background.valid()
                || overlay.slot_frames.contains(&background.node)
                || overlay
                    .slot_icons
                    .iter()
                    .any(|icons| icons.all().contains(&Some(background.node)))
            {
                return Err("Invalid classic slot background binding".into());
            }
        }
        if let Some(countdown) = hud_nodes.countdown {
            overlay.countdown = Some(countdown);
        }
        let groups = self
            .groups
            .iter()
            .map(|group| HudGroup {
                node: group.node,
                authored_rect: group.rect,
                anchor: group.anchor.map(|anchor| match anchor {
                    Anchor::Left => "left",
                    Anchor::Center => "center",
                    Anchor::Minimap => "minimap",
                }),
            })
            .collect();
        let mut hud = RaceHud::new(style, pack, overlay, groups);
        hud.set_combined_lap(self.combined_lap);
        if let Some(slots) = self.slot_definitions {
            hud.slot_definitions = slots;
        }
        if let Some(dashboard) = &self.dashboard {
            hud.bind_dashboard(
                Dashboard::bind(
                    &dashboard.source,
                    Some(&dashboard.template),
                    &dashboard.geometry,
                )?
                .ok_or("Missing HUD dashboard binding")?,
            );
        }
        if let Some(binding) = &self.nine_boost {
            if hud.dashboard_owns_boost() {
                return Err("Nine boost conflicts with a dashboard-owned gauge".into());
            }
            hud.bind_retained_boost(binding.build()?);
        }
        Ok(hud)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Metrics {
    physical_size: [u32; 2],
    logical_size: [f64; 2],
    scale_factor: f64,
    adaptive: bool,
    surface: Option<crate::display::HudSurface>,
}

impl Metrics {
    fn layout(&self) -> Result<DisplayLayout, String> {
        if self.physical_size.contains(&0)
            || !self
                .logical_size
                .iter()
                .all(|&value| value.is_finite() && value > 0.)
            || !self.scale_factor.is_finite()
            || self.scale_factor <= 0.
        {
            return Err("Invalid solo HUD viewport".into());
        }
        if let Some(surface) = self.surface {
            return surface.layout(self.physical_size, self.logical_size, self.adaptive);
        }
        Ok(DisplayLayout::from_metrics(
            self.physical_size,
            self.scale_factor,
            self.logical_size,
            self.adaptive,
        ))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    lap: u32,
    total_laps: u32,
    best_lap_ms: f64,
    speed_kmh: f64,
    gauge_ratio: f64,
    gauge_full: bool,
    slots: [f64; 3],
    slot_disabled: [bool; 3],
    slot_count: usize,
    slot_reordered: bool,
    slot_window_start_ms: f64,
    dashboard: Option<tachometer::Input>,
    ghost_rank: Option<rank::Observation>,
}

/// The captured sample clock and the host's visual playback clock.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoricalFrame {
    pub time_ms: f64,
    pub animation_time_ms: f64,
}

impl HistoricalFrame {
    pub fn validate(self) -> Result<Self, String> {
        let range = 0.0..=f64::from(u32::MAX);
        if !range.contains(&self.time_ms) || !range.contains(&self.animation_time_ms) {
            return Err("Invalid historical race clocks".into());
        }
        Ok(self)
    }
}

impl Observation {
    pub fn touch_nitro_slots(&self) -> [bool; 3] {
        crate::touch::nitro_slots(
            self.slots
                .into_iter()
                .zip(self.slot_disabled)
                .take(self.slot_count),
        )
    }

    fn input(&self, presentation: HudPresentation, rank: Option<&rank::BoardFrame>) -> HudInput {
        HudInput {
            lap: self.lap,
            total_laps: self.total_laps,
            best_lap_ms: self.best_lap_ms,
            speed_kmh: self.speed_kmh,
            gauge_ratio: self.gauge_ratio,
            gauge_full: self.gauge_full,
            slots: self.slots,
            slot_disabled: self.slot_disabled,
            slot_count: self.slot_count,
            slot_reordered: self.slot_reordered,
            slot_window_start_ms: self.slot_window_start_ms,
            finished: presentation.finish.is_some(),
            rank: rank.map_or(1, |rank| rank.local_rank),
            ..HudInput::default()
        }
    }
}

/// The adapter registers where an independently loaded gauge draws.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
enum IndependentBoost {
    #[default]
    Scene,
    Retained,
    None,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
enum BoostUpdate {
    LiveScene,
    HistoricalScene,
    LiveRetained,
    HistoricalRetained,
}

#[derive(Clone, Copy)]
enum PresentationSample {
    Live,
    Historical,
}

impl PresentationSample {
    fn boost_update(self, independent: IndependentBoost, dashboard: bool) -> Option<BoostUpdate> {
        if dashboard {
            return None;
        }
        Some(match (independent, self) {
            (IndependentBoost::None, _) => return None,
            (IndependentBoost::Scene, Self::Live) => BoostUpdate::LiveScene,
            (IndependentBoost::Scene, Self::Historical) => BoostUpdate::HistoricalScene,
            (IndependentBoost::Retained, Self::Live) => BoostUpdate::LiveRetained,
            (IndependentBoost::Retained, Self::Historical) => BoostUpdate::HistoricalRetained,
        })
    }
}

pub struct FramePlan {
    pub patch: Value,
    pub signals: Value,
    boost_update: Option<BoostUpdate>,
}

struct MinimapPlan {
    scoped: bool,
    reset: bool,
}

impl FramePlan {
    pub fn uses_boost_overlay(&self) -> bool {
        matches!(
            self.boost_update,
            Some(BoostUpdate::LiveScene | BoostUpdate::HistoricalScene)
        )
    }

    fn from_hud(
        hud: &RaceHud,
        mut plan: crate::orchestrator::HudFramePlan,
        sample: PresentationSample,
        independent_boost: IndependentBoost,
        panel_time_ms: Option<u32>,
        reset_panels: bool,
        minimap: MinimapPlan,
        rank: Option<rank::BoardFrame>,
        rewind_overview: Option<(u32, bool)>,
        local_rank: Option<(&LocalRankBinding, bool)>,
    ) -> Result<Self, String> {
        let dashboard_owns_boost = hud.dashboard_owns_boost();
        let retained_boost = hud.has_retained_boost();
        let boost_update =
            sample.boost_update(independent_boost, dashboard_owns_boost || retained_boost);
        if let Some((node, visible)) = rewind_overview {
            plan.patches.push(NodePatch {
                node,
                kind: AttributeKind::Visible,
                value: visible.to_string(),
            });
        }
        let mut signals = json!({
            "panelPlays": plan.dashboard_plays,
            "panelTimeMs": panel_time_ms,
            "paintPlayPanels": matches!(sample, PresentationSample::Live),
            "minimapPass": MapPass::for_bounds(minimap.scoped, plan.minimap_rect.is_some()),
            "minimapRect": plan.minimap_rect,
            "resetMinimap": minimap.reset,
            "boost": {
                "dashboardOwned": dashboard_owns_boost,
                "ratio": plan.gauge_ratio,
                "full": plan.request_gauge_full && !retained_boost,
                "update": boost_update,
            },
            "resetPanels": reset_panels,
        });
        if let Some((binding, screen)) = local_rank {
            binding.add_signals(&mut signals, hud, screen, rank.as_ref());
        }
        let motions = if let Some(rank) = rank {
            signals["localRank"] = rank.local_rank.into();
            plan.patches.extend(rank.patches);
            rank.motions
        } else {
            Vec::new()
        };
        Ok(Self {
            patch: crate::presentation::native_ui_patch_with_motion(
                plan.patches,
                plan.horizontal_offsets,
                motions,
            ),
            signals,
            boost_update,
        })
    }
}

struct Preview {
    hud: RaceHud,
    frame: HistoricalFrame,
    generation: u32,
    dashboard_sample: Option<tachometer::Input>,
    rank_layout: rank::BoardLayout,
}

/// The actual race entity owns this adapter. Bind again when the NativeUI
/// identity or declared template bindings change.
pub struct SoloRaceHud {
    // The bound template is already decoded. Resets only copy its initial
    // HUD state, even when the scrub cursor moves back on every frame.
    seed: RaceHud,
    requires_dashboard: bool,
    nodes: HudPresentationNodes,
    hud: RaceHud,
    sample: Option<[u32; 2]>,
    panel_time_ms: Option<u32>,
    preview: Option<Preview>,
    rank_board: Option<rank::Board>,
    rank_layout: rank::BoardLayout,
    rank_local: Option<LocalRankBinding>,
    rewind_overview: Option<u32>,
    independent_boost: IndependentBoost,
    scoped_minimap: bool,
}

impl SoloRaceHud {
    pub fn dashboard_panel_paint(&self, node: u32) -> Option<crate::dashboard::PanelPaint> {
        self.hud.dashboard_panel_paint(node)
    }

    /// Resolve the retained overview only for the main HUD sample just planned.
    pub fn rewind_overview_for(
        &self,
        generation: u32,
        historical: Option<HistoricalFrame>,
    ) -> Result<Option<u32>, &'static str> {
        let Some(node) = self.rewind_overview else {
            return Ok(None);
        };
        let planned = self
            .preview
            .as_ref()
            .map(|preview| (preview.generation, preview.frame));
        if planned != historical.map(|frame| (generation, frame))
            || self.sample.is_none() && planned.is_none()
            || historical.is_none() && self.sample.is_some_and(|sample| sample[0] != generation)
        {
            return Err("Rewind overview requires the current bound HUD sample");
        }
        Ok(Some(node))
    }

    pub fn new(
        binding: Binding,
        style: HudStyle,
        nodes: HudPresentationNodes,
        finish: FinishNodes,
    ) -> Result<Self, String> {
        let hud = binding.build(style, nodes, finish)?;
        if let Some(board) = &binding.rank_board {
            board.validate()?;
        }
        if let Some(local) = &binding.rank_local {
            local.validate(&binding.groups, binding.rank_board.as_ref())?;
        }
        let scoped_minimap = binding.scoped_minimap.unwrap_or_else(|| {
            binding
                .groups
                .iter()
                .any(|group| matches!(group.anchor, Some(Anchor::Minimap)))
        });
        Ok(Self {
            seed: hud.clone(),
            requires_dashboard: binding.dashboard.is_some(),
            nodes,
            hud,
            sample: None,
            panel_time_ms: None,
            preview: None,
            rank_board: binding.rank_board,
            rank_layout: rank::BoardLayout::default(),
            rank_local: binding.rank_local,
            rewind_overview: binding.rewind_overview,
            independent_boost: binding.independent_boost,
            scoped_minimap,
        })
    }

    fn minimap_plan(&self, generation: u32, historical: bool, time: f64) -> MinimapPlan {
        // Both timelines draw into one minimap scene. Its selected sample
        // clock is truncated by the renderer and independent of panel playback.
        let previous = if let Some(preview) = &self.preview {
            Some((preview.generation, true, preview.frame.time_ms))
        } else {
            self.sample
                .zip(self.hud.last_presentation_time())
                .map(|([generation, _], time)| (generation, false, time))
        };
        MinimapPlan {
            scoped: self.scoped_minimap,
            reset: previous.is_some_and(|(prior_generation, prior_historical, prior_time)| {
                prior_generation != generation
                    || retained_sample_needs_reset(
                        (prior_historical, prior_time.trunc()),
                        (historical, time.trunc()),
                    )
            }),
        }
    }

    pub fn plan(
        &mut self,
        revision: [u32; 2],
        presentation: HudPresentation,
        metrics: &Metrics,
        observation: Observation,
        refresh: bool,
    ) -> Result<FramePlan, String> {
        let layout = metrics.layout()?;
        if self.requires_dashboard && observation.dashboard.is_none() {
            return Err("Missing admitted dashboard observation".into());
        }
        let returned_live = self.preview.is_some();
        let restarted = self.sample.is_some_and(|sample| sample[0] != revision[0]);
        let minimap = self.minimap_plan(revision[0], false, presentation.timing.time_ms);
        if restarted {
            self.hud = self.seed.clone();
            self.panel_time_ms = None;
            self.rank_layout = rank::BoardLayout::default();
        }
        if refresh || restarted || returned_live {
            self.hud.invalidate_patches();
        }
        let new_sample = self.sample != Some(revision);
        // Cancel and restore may both deliver another revision before the
        // next driving frame. Its edges belong to a sample already shown.
        let emit_edges = new_sample && !presentation.timing.paused && !returned_live;
        let dashboard = observation
            .dashboard
            .as_ref()
            .filter(|_| emit_edges || self.panel_time_ms.is_none());
        let rank = plan_rank(
            self.rank_board.as_ref(),
            &mut self.rank_layout,
            &observation,
            presentation.timing.time_ms,
            presentation.timing.time_ms,
            refresh || returned_live,
        )?;
        let plan = self.hud.plan_solo_sampled(
            observation.input(presentation, rank.as_ref()),
            dashboard,
            &layout,
            presentation,
            self.nodes,
            emit_edges,
        )?;
        if let Some(dashboard) = dashboard {
            self.panel_time_ms = Some(dashboard.frame_tick_ms);
        }
        let reset_panels = self.sample.is_none() || restarted;
        self.sample = Some(revision);
        self.preview = None;
        let overview = self
            .rewind_overview
            .filter(|_| reset_panels || refresh || returned_live)
            .map(|node| (node, false));
        FramePlan::from_hud(
            &self.hud,
            plan,
            PresentationSample::Live,
            self.independent_boost,
            self.panel_time_ms,
            reset_panels,
            minimap,
            rank,
            overview,
            self.rank_local
                .as_ref()
                .map(|row| (row, presentation.screen_visible)),
        )
    }

    pub fn plan_historical(
        &mut self,
        generation: u32,
        frame: HistoricalFrame,
        presentation: HudPresentation,
        metrics: &Metrics,
        mut observation: Observation,
        refresh: bool,
    ) -> Result<FramePlan, String> {
        let frame = frame.validate()?;
        let layout = metrics.layout()?;
        if self.requires_dashboard && observation.dashboard.is_none() {
            return Err("Missing historical dashboard observation".into());
        }
        let minimap = self.minimap_plan(generation, true, frame.time_ms);

        // Dashboard state uses the selected timeline. The panel clock is the
        // separate playback clock, which can rebase at a scrub landing.
        let reset = self.preview.as_ref().is_none_or(|preview| {
            preview.generation != generation
                || frame.time_ms < preview.frame.time_ms
                || frame.animation_time_ms < preview.frame.animation_time_ms
        });
        if reset {
            // The dashboard resets when selected time goes backward. Seats
            // use the playback clock and only reset when that clock rebases.
            let rank_layout = self
                .preview
                .take()
                .filter(|preview| {
                    preview.generation == generation
                        && frame.animation_time_ms >= preview.frame.animation_time_ms
                })
                .map(|preview| preview.rank_layout)
                .unwrap_or_default();
            self.preview = Some(Preview {
                hud: self.seed.clone(),
                frame,
                generation,
                dashboard_sample: None,
                rank_layout,
            });
        }
        let preview = self.preview.as_mut().expect("historical HUD owner");
        if reset || refresh {
            preview.hud.invalidate_patches();
        }
        if let Some(dashboard) = &mut observation.dashboard {
            dashboard.frame_tick_ms = frame.time_ms as u32;
            dashboard.drain = None;
        }
        let sample_dashboard = preview.dashboard_sample != observation.dashboard;
        let rank = plan_rank(
            self.rank_board.as_ref(),
            &mut preview.rank_layout,
            &observation,
            frame.time_ms,
            frame.animation_time_ms,
            refresh,
        )?;
        let plan = preview.hud.plan_solo_sampled(
            observation.input(presentation, rank.as_ref()),
            observation.dashboard.as_ref().filter(|_| sample_dashboard),
            &layout,
            presentation,
            self.nodes,
            false,
        )?;
        preview.frame = frame;
        preview.dashboard_sample = observation.dashboard;
        FramePlan::from_hud(
            &preview.hud,
            plan,
            PresentationSample::Historical,
            self.independent_boost,
            Some(frame.animation_time_ms as u32),
            reset,
            minimap,
            rank,
            self.rewind_overview
                .filter(|_| reset || refresh)
                .map(|node| (node, true)),
            self.rank_local
                .as_ref()
                .map(|row| (row, presentation.screen_visible)),
        )
    }
}

fn plan_rank(
    board: Option<&rank::Board>,
    layout: &mut rank::BoardLayout,
    observation: &Observation,
    sample_time: f64,
    layout_time: f64,
    refresh: bool,
) -> Result<Option<rank::BoardFrame>, String> {
    match (board, observation.ghost_rank.as_ref()) {
        (Some(board), Some(observation)) => board
            .plan(layout, observation, sample_time, layout_time, refresh)
            .map(Some),
        (None, None) => Ok(None),
        _ => Err("Ghost rank samples require the bound roster on each frame".into()),
    }
}

#[cfg(test)]
mod tests;
