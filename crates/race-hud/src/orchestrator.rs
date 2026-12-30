//! DOM-free race HUD state machine and node patch planner. The host marshals
//! resource loading and UI tree application; every layout decision, text
//! transition, visibility toggle and overlay state change belongs here.

use crate::display::{adaptive_offsets, DisplayLayout, Rect};
use crate::finish::{FinishFrame, FinishNodes, FinishStage};
use crate::format::{
    classic_rank_digit, format_classic_time, format_race_time, format_speed_text, mq_speed_text,
    rank_suffix_code,
};
use crate::slots::{
    disabled_blink_highlight, slot_icon_asset, slot_layouts_with, SlotDefinitions, SlotIcon,
    SlotLayout, SlotStyle,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudStyle {
    Classic,
    Modern,
}

impl HudStyle {
    pub const fn from_modern_layout(modern: bool) -> Self {
        if modern {
            Self::Modern
        } else {
            Self::Classic
        }
    }

    pub const fn slot_style(self) -> SlotStyle {
        match self {
            Self::Classic => SlotStyle::Classic,
            Self::Modern => SlotStyle::Modern,
        }
    }
}

/// Whole-race results reported by the race lifecycle for this competition.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaceResults {
    pub finish_ms: f64,
    pub whole_race_best_ms: f64,
}

/// Frame inputs consumed by the shared HUD orchestrator. These are plain
/// values projected from the resident race session; no renderer types leak in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudInput {
    pub phase: u32,
    pub countdown_start_ms: Option<f64>,
    pub elapsed_ms: f64,
    pub best_lap_ms: f64,
    pub results: Option<RaceResults>,
    pub lap: u32,
    pub total_laps: u32,
    pub speed_kmh: f64,
    pub gauge_ratio: f64,
    pub slots: [f64; 3],
    pub slot_disabled: [bool; 3],
    pub slot_lock: Option<crate::slots::SlotLockOverlay>,
    pub gauge_full: bool,
    pub slot_reordered: bool,
    /// Projected inventories can commit a swap several steps before a draw.
    pub slot_reorder_start_ms: Option<u32>,
    pub slot_window_start_ms: f64,
    pub slot_count: usize,
    pub rank: u32,
    pub ghost_lap: Option<u32>,
    pub ghost_distance: Option<f64>,
    pub ghost_finished: bool,
    pub time_ms: f64,
    pub finished: bool,
}

impl Default for HudInput {
    fn default() -> Self {
        Self {
            phase: 0,
            countdown_start_ms: None,
            elapsed_ms: 0.0,
            best_lap_ms: 0.0,
            results: None,
            lap: 1,
            total_laps: 1,
            speed_kmh: 0.0,
            gauge_ratio: 0.0,
            slots: [-1.0; 3],
            slot_disabled: [false; 3],
            slot_lock: None,
            gauge_full: false,
            slot_reordered: false,
            slot_reorder_start_ms: None,
            slot_window_start_ms: -1.,
            slot_count: 2,
            rank: 1,
            ghost_lap: None,
            ghost_distance: None,
            ghost_finished: false,
            time_ms: 0.0,
            finished: false,
        }
    }
}

/// Existing pack UI nodes patched by the orchestrator.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PackNodes {
    pub lap: Option<u32>,
    pub total_lap: Option<u32>,
    pub time: [Option<u32>; 3],
    pub best: [Option<u32>; 3],
    pub speed_text: Option<u32>,
    pub speed_hand: Option<u32>,
    pub mq_gauge: Option<u32>,
    pub classic_rank: Option<u32>,
    pub finish_panel: Option<u32>,
    pub result_panel: Option<u32>,
    pub result_times: Option<u32>,
    pub new_record: Option<u32>,
    pub result_time: [Option<u32>; 3],
    pub result_best: [Option<u32>; 3],
}

impl PackNodes {
    pub fn finish_nodes(&self) -> FinishNodes {
        FinishNodes {
            banner: self.finish_panel,
            panel: self.result_panel,
            times: self.result_times,
            record: self.new_record,
            time: self.result_time,
            best: self.result_best,
        }
    }
}

/// Authored node IDs for the lap display and the min/sec/fraction digits.
#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveTimingNodes {
    pub lap: Option<u32>,
    pub total_lap: Option<u32>,
    pub lap_pair: bool,
    pub time: [Option<u32>; 3],
    pub best: [Option<u32>; 3],
}

impl LiveTimingNodes {
    pub fn patches(self, input: &HudInput, style: HudStyle, early: bool) -> Vec<NodePatch> {
        let mut patches = Vec::new();
        let mut text = |node: Option<u32>, value: String| {
            if let Some(node) = node {
                patches.push(NodePatch {
                    node,
                    kind: AttributeKind::Text,
                    value,
                });
            }
        };
        let total = input.total_laps.max(1);
        let lap = if input.finished {
            total
        } else {
            input.lap.clamp(1, total)
        };
        let lap_text = if self.lap_pair {
            format!("{lap}/{total}")
        } else {
            lap.to_string()
        };
        text(self.lap, lap_text);
        if !self.lap_pair {
            text(
                self.total_lap,
                if early {
                    format!(" {total}")
                } else {
                    total.to_string()
                },
            );
        }
        let format = match style {
            HudStyle::Classic => format_classic_time,
            HudStyle::Modern => format_race_time,
        };
        for (node, digit) in self
            .time
            .into_iter()
            .zip(format(input.elapsed_ms))
            .chain(self.best.into_iter().zip(format(input.best_lap_ms)))
        {
            text(node, digit);
        }
        patches
    }
}

#[cfg(test)]
#[test]
fn live_timing_binding_supports_combined_classic_laps_and_the_accepted_clock() {
    let nodes: LiveTimingNodes = serde_json::from_value(serde_json::json!({
        "lap": 1, "totalLap": 2, "lapPair": true, "time": [3, 4, 5], "best": [6, 7, 8]
    }))
    .unwrap();
    let input = HudInput {
        lap: 2,
        total_laps: 3,
        elapsed_ms: 64_520.,
        best_lap_ms: 31_230.,
        ..Default::default()
    };
    let patch =
        crate::presentation::native_ui_patch(nodes.patches(&input, HudStyle::Classic, false));
    let rows = patch["nodes"].as_array().unwrap();
    assert_eq!(rows[0]["attrsPatch"]["text"], "2/3");
    assert!(rows.iter().all(|row| row["id"] != 2));
    assert_eq!(
        rows[2]["attrsPatch"]["text"],
        format_classic_time(input.elapsed_ms)[1]
    );
    assert_eq!(
        rows[6]["attrsPatch"]["text"],
        format_classic_time(input.best_lap_ms)[2]
    );
}

/// Icon node handles for one top-left booster/item slot.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SlotIconNodes {
    pub locks: [Option<u32>; 3],
    pub item6: Option<u32>,
    pub item14: Option<u32>,
    pub item_disabled6: Option<u32>,
    pub item_disabled14: Option<u32>,
    #[serde(default)]
    pub extra_items: BTreeMap<i32, u32>,
}

impl SlotIconNodes {
    fn for_icon(&self, icon: SlotIcon) -> Option<u32> {
        match icon {
            SlotIcon::None => None,
            SlotIcon::Item(6) => self.item6,
            SlotIcon::Item(14) => self.item14,
            SlotIcon::Item(-6) => self.item_disabled6,
            SlotIcon::Item(-14) => self.item_disabled14,
            SlotIcon::Item(id) => self.extra_items.get(&id).copied(),
        }
    }

    pub(crate) fn all(&self) -> Vec<Option<u32>> {
        let mut nodes = vec![
            self.item6,
            self.item14,
            self.item_disabled6,
            self.item_disabled14,
        ];
        nodes.extend(self.extra_items.values().copied().map(Some));
        nodes
    }
}

/// Overlay nodes injected by the host for slots, countdown, and modern rank.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct OverlayNodes {
    pub slot_frames: Vec<u32>,
    pub slot_icons: Vec<SlotIconNodes>,
    pub slot_background: Option<SlotBackground>,
    pub countdown: Option<u32>,
    pub rank_number: Option<u32>,
    pub rank_suffix: Option<u32>,
}

/// Authored backing for a custom classic slot row. The host supplies the
/// retained picture ID and dimensions of the selected texture.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SlotBackground {
    pub node: u32,
    pub width: f64,
    pub height: f64,
    pub offset: [f64; 2],
}

impl SlotBackground {
    pub(crate) fn valid(self) -> bool {
        [self.width, self.height]
            .into_iter()
            .all(|extent| extent.is_finite() && extent > 0.)
            && self.offset.into_iter().all(f64::is_finite)
    }
}

/// Top-level HUD group used for adaptive widescreen anchoring.
#[derive(Clone, Copy, Debug)]
pub struct HudGroup {
    pub node: u32,
    pub authored_rect: Rect,
    pub anchor: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AttributeKind {
    Text,
    TextColor2,
    Visible,
    UvRect,
    WindowRect,
    DefaultValue,
    ControlStartMs,
    FillX,
    FillY,
    OffsetX,
    Opacity,
    BlinkFrame,
    SkipPaint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodePatch {
    pub node: u32,
    pub kind: AttributeKind,
    pub value: String,
}

impl NodePatch {
    pub fn attribute_name(&self) -> &'static str {
        match self.kind {
            AttributeKind::Text => "text",
            AttributeKind::TextColor2 => "textColor2",
            AttributeKind::Visible => "visible",
            AttributeKind::UvRect => "uvRect",
            AttributeKind::WindowRect => "windowRect",
            AttributeKind::DefaultValue => "defaultVal",
            AttributeKind::ControlStartMs => "nativeControlStartMs",
            AttributeKind::FillX => "hudFillX",
            AttributeKind::FillY => "hudFillY",
            AttributeKind::OffsetX => "hudOffsetX",
            AttributeKind::Opacity => "hudOpacity",
            AttributeKind::BlinkFrame => "hudBlink",
            AttributeKind::SkipPaint => "hudSkipPaint",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudFramePlan {
    pub dashboard_plays: Vec<crate::dashboard::PanelPlay>,
    pub patches: Vec<NodePatch>,
    pub horizontal_offsets: Vec<(u32, f64)>,
    /// Renderer-native scene signals for the boost gauge owner.
    pub request_gauge_full: bool,
    pub gauge_ratio: f64,
    pub slot_layouts: Vec<SlotLayout>,
    pub minimap_rect: Option<[f64; 4]>,
}

// Preserve authored patch order, including aliases. Only visibility is cached:
// an active icon can move on every frame during a slot swap.
#[derive(Clone)]
struct IconRow {
    nodes: Vec<u32>,
    active: Option<u32>,
    initialized: bool,
}

impl IconRow {
    fn new(icons: &SlotIconNodes) -> Self {
        Self {
            nodes: icons.all().into_iter().flatten().collect(),
            active: None,
            initialized: false,
        }
    }
}

/// Stateful HUD orchestrator. Diffs emitted patches against the last accepted
/// values so hosts can marshal only real node edits.
#[derive(Clone)]
pub struct RaceHud {
    style: HudStyle,
    dashboard: Option<crate::dashboard::Dashboard>,
    retained_boost: Option<crate::retained_boost::RetainedNineBoost>,
    dashboard_patches: Vec<NodePatch>,
    lap_pair: bool,
    time_trial_panel: bool,
    rank_number_limit: Option<u32>,
    pub slot_definitions: SlotDefinitions,
    pub slot_style: SlotStyle,
    pack: PackNodes,
    overlay: OverlayNodes,
    icon_rows: Vec<IconRow>,
    groups: Vec<HudGroup>,
    cache: BTreeMap<(u32, AttributeKind), String>,
    last_gauge_ratio: f64,
    last_horizontal: BTreeMap<u32, f64>,
    reorder_start: Option<f64>,
    last_presentation_time: Option<f64>,
}

impl RaceHud {
    pub fn new(
        style: HudStyle,
        pack: PackNodes,
        overlay: OverlayNodes,
        groups: Vec<HudGroup>,
    ) -> Self {
        Self {
            style,
            dashboard: None,
            retained_boost: None,
            dashboard_patches: Vec::new(),
            lap_pair: false,
            time_trial_panel: true,
            rank_number_limit: None,
            slot_definitions: style.slot_style().definitions(),
            slot_style: style.slot_style(),
            pack,
            icon_rows: overlay.slot_icons.iter().map(IconRow::new).collect(),
            overlay,
            groups,
            cache: BTreeMap::new(),
            last_gauge_ratio: 0.35,
            last_horizontal: BTreeMap::new(),
            reorder_start: None,
            last_presentation_time: None,
        }
    }

    pub fn style(&self) -> HudStyle {
        self.style
    }

    pub fn reset(&mut self) {
        if let Some(boost) = &mut self.retained_boost {
            boost.reset();
        }
        if let Some(dashboard) = &mut self.dashboard {
            dashboard.reset();
        }
        self.dashboard_patches.clear();
        self.clear_patch_cache();
        self.last_gauge_ratio = 0.35;
        self.last_horizontal.clear();
        self.reorder_start = None;
        self.last_presentation_time = None;
    }

    fn clear_patch_cache(&mut self) {
        self.cache.clear();
        for row in &mut self.icon_rows {
            row.initialized = false;
        }
    }

    fn push(
        &mut self,
        patches: &mut Vec<NodePatch>,
        node: Option<u32>,
        kind: AttributeKind,
        value: String,
    ) {
        let Some(node) = node else {
            return;
        };
        let key = (node, kind);
        if self.cache.get(&key).map(String::as_str) == Some(value.as_str()) {
            return;
        }
        // A pack can bind the same node to multiple slots or other HUD controls.
        if kind == AttributeKind::Visible {
            for row in &mut self.icon_rows {
                if row.initialized && row.nodes.contains(&node) {
                    row.initialized = false;
                }
            }
        }
        self.cache.insert(key, value.clone());
        patches.push(NodePatch { node, kind, value });
    }

    fn update_icons(
        &mut self,
        patches: &mut Vec<NodePatch>,
        index: usize,
        icon: Option<(u32, Rect)>,
    ) {
        let Some(row) = self.icon_rows.get(index) else {
            return;
        };
        let active = icon.map(|(node, _)| node);
        let previous = row.active;
        let full = !row.initialized;
        if !full && previous == active {
            if let Some((node, rect)) = icon {
                self.push(
                    patches,
                    Some(node),
                    AttributeKind::WindowRect,
                    Self::rect_edges(rect),
                );
            }
            return;
        }
        for i in 0..row.nodes.len() {
            let node = self.icon_rows[index].nodes[i];
            let visible = active == Some(node);
            if !full && !visible && previous != Some(node) {
                continue;
            }
            self.push(
                patches,
                Some(node),
                AttributeKind::Visible,
                visible.to_string(),
            );
            if let Some((_, rect)) = icon.filter(|_| visible) {
                self.push(
                    patches,
                    Some(node),
                    AttributeKind::WindowRect,
                    Self::rect_edges(rect),
                );
            }
        }
        self.icon_rows[index].active = active;
        self.icon_rows[index].initialized = true;
    }

    fn rect_edges(rect: Rect) -> String {
        format!(
            "{} {} {} {}",
            rect.x,
            rect.y,
            rect.x + rect.width,
            rect.y + rect.height
        )
    }

    fn uv_edges(rect: Rect) -> String {
        format!(
            "{} {} {} {}",
            rect.x,
            rect.y,
            rect.x + rect.width,
            rect.y + rect.height
        )
    }

    /// Timing-only documents have their own NativeUI owner. Reuse the same
    /// patch cache and formatting as the full race plan without driving scenes.
    pub fn timing_patches(
        &mut self,
        input: &HudInput,
        show_result: bool,
        early: bool,
    ) -> Vec<NodePatch> {
        let mut patches = Vec::new();
        let nodes = LiveTimingNodes {
            lap: self.pack.lap,
            total_lap: self.pack.total_lap,
            time: self.pack.time,
            best: self.pack.best,
            lap_pair: self.lap_pair,
        };
        for patch in nodes.patches(input, self.style, early) {
            self.push(&mut patches, Some(patch.node), patch.kind, patch.value);
        }
        let format_time = match self.style {
            HudStyle::Classic => format_classic_time,
            HudStyle::Modern => format_race_time,
        };
        if let Some(results) = input.results.filter(|_| show_result) {
            for (i, time) in format_time(results.finish_ms).into_iter().enumerate() {
                self.push(
                    &mut patches,
                    self.pack.result_time[i],
                    AttributeKind::Text,
                    time,
                );
            }
            let result_best = format_time(results.whole_race_best_ms);
            for (i, time) in result_best.into_iter().enumerate() {
                self.push(
                    &mut patches,
                    self.pack.result_best[i],
                    AttributeKind::Text,
                    time,
                );
            }
        }
        patches
    }

    /// Limit only the personal place badge. The roster still receives every rank.
    pub fn set_rank_number_limit(&mut self, limit: u32) {
        self.rank_number_limit = Some(limit);
    }

    pub fn set_combined_lap(&mut self, combined: bool) {
        self.lap_pair = combined;
    }

    /// Keep finish times available for standings even when the course
    /// displays only the finish action.
    pub fn set_time_trial_panel(&mut self, visible: bool) {
        self.time_trial_panel = visible;
    }

    pub(crate) fn invalidate_patches(&mut self) {
        self.clear_patch_cache();
        self.last_horizontal = self
            .groups
            .iter()
            .map(|group| (group.node, f64::NAN))
            .collect();
    }

    pub fn bind_dashboard(&mut self, dashboard: crate::dashboard::Dashboard) {
        self.dashboard = Some(dashboard);
    }

    pub fn dashboard_panel_paint(&self, node: u32) -> Option<crate::dashboard::PanelPaint> {
        self.dashboard.as_ref()?.panel_paint(node)
    }

    pub fn bind_retained_boost(&mut self, boost: crate::retained_boost::RetainedNineBoost) {
        self.retained_boost = Some(boost);
    }

    pub fn has_retained_boost(&self) -> bool {
        self.retained_boost.is_some()
    }

    pub(crate) fn horizontal_offset(&self, node: u32) -> f64 {
        self.last_horizontal.get(&node).copied().unwrap_or(0.)
    }

    pub(crate) fn last_presentation_time(&self) -> Option<f64> {
        self.last_presentation_time
    }

    pub fn dashboard_owns_boost(&self) -> bool {
        self.dashboard
            .as_ref()
            .is_some_and(crate::dashboard::Dashboard::owns_boost)
    }

    /// Plan a local solo display. The authored dashboard, when admitted,
    /// owns the speed digits and gauge instead of the generic pack nodes.
    pub fn plan_solo_presented(
        &mut self,
        input: HudInput,
        dashboard_input: &crate::tachometer::Input,
        layout: &DisplayLayout,
        presentation: crate::presentation::HudPresentation,
        nodes: crate::presentation::HudPresentationNodes,
    ) -> Result<HudFramePlan, String> {
        self.plan_solo_sampled(
            input,
            Some(dashboard_input),
            layout,
            presentation,
            nodes,
            true,
        )
    }

    pub fn plan_solo_sampled(
        &mut self,
        input: HudInput,
        dashboard_input: Option<&crate::tachometer::Input>,
        layout: &DisplayLayout,
        presentation: crate::presentation::HudPresentation,
        nodes: crate::presentation::HudPresentationNodes,
        emit_edges: bool,
    ) -> Result<HudFramePlan, String> {
        // A corrected live sample belongs to a step we already presented.
        // Leave animation history at the last committed sample. Paused initial
        // draws and resets still need the complete dashboard.
        let mut sample = dashboard_input;
        if !emit_edges && !presentation.timing.paused && !self.dashboard_patches.is_empty() {
            if let Some((dashboard, correction)) = self.dashboard.as_ref().zip(sample.take()) {
                dashboard.correct_readout(correction, &mut self.dashboard_patches)?;
            }
        }
        self.plan_solo_frame(input, sample, layout, presentation, nodes, emit_edges)
    }

    pub(crate) fn plan_solo_frame(
        &mut self,
        mut input: HudInput,
        dashboard_input: Option<&crate::tachometer::Input>,
        layout: &DisplayLayout,
        presentation: crate::presentation::HudPresentation,
        nodes: crate::presentation::HudPresentationNodes,
        emit_edges: bool,
    ) -> Result<HudFramePlan, String> {
        input.gauge_full &= emit_edges;
        if !emit_edges {
            input.slot_reordered = false;
        }
        let ratio = input.gauge_ratio;
        // Pending drift charge contributes to the fill. Only inventory settlement pulses the solo HUD.
        let mut plan = self.plan_presented_frame(input, layout, presentation, nodes, false)?;
        if let Some(boost) = &mut self.retained_boost {
            let tick = dashboard_input.map_or(presentation.timing.time_ms as u32, |sample| {
                sample.frame_tick_ms
            });
            let patches = boost.patches(tick, ratio, plan.request_gauge_full)?;
            for patch in patches {
                self.push(&mut plan.patches, Some(patch.node), patch.kind, patch.value);
            }
        }
        if let Some((dashboard, sample)) = self.dashboard.as_mut().zip(dashboard_input) {
            let (patches, plays) = dashboard.plan(sample, plan.request_gauge_full)?;
            self.dashboard_patches = patches;
            if emit_edges {
                plan.dashboard_plays = dashboard.bind_plays(plays)?;
            }
        }
        if let Some(dashboard) = &mut self.dashboard {
            let visibility = dashboard.screen_visibility_patches(presentation.screen_visible);
            for patch in visibility {
                self.push(&mut plan.patches, Some(patch.node), patch.kind, patch.value);
            }
        }
        let patches = std::mem::take(&mut self.dashboard_patches);
        for patch in &patches {
            self.push(
                &mut plan.patches,
                Some(patch.node),
                patch.kind,
                patch.value.clone(),
            );
        }
        self.dashboard_patches = patches;
        Ok(plan)
    }

    pub fn plan_presented(
        &mut self,
        input: HudInput,
        layout: &DisplayLayout,
        presentation: crate::presentation::HudPresentation,
        nodes: crate::presentation::HudPresentationNodes,
    ) -> Result<HudFramePlan, String> {
        self.plan_presented_frame(input, layout, presentation, nodes, true)
    }

    fn plan_presented_frame(
        &mut self,
        mut input: HudInput,
        layout: &DisplayLayout,
        presentation: crate::presentation::HudPresentation,
        mut nodes: crate::presentation::HudPresentationNodes,
        allow_gauge_ratio_pulse: bool,
    ) -> Result<HudFramePlan, String> {
        input.time_ms = presentation.timing.time_ms;
        if self
            .last_presentation_time
            .is_some_and(|time| input.time_ms < time)
        {
            self.reset();
        }
        input.elapsed_ms = presentation.timing.elapsed_ms;
        input.phase = presentation.timing.phase;
        input.countdown_start_ms = presentation.countdown_start_ms();
        let mut plan =
            self.plan_with_finish(&input, layout, presentation.finish, allow_gauge_ratio_pulse)?;
        // The common HUD plan writes its own countdown ControlWindow.
        nodes.countdown = None;
        for patch in presentation.patches(nodes) {
            self.push(&mut plan.patches, Some(patch.node), patch.kind, patch.value);
        }
        if presentation.pause_menu_visible {
            self.push(
                &mut plan.patches,
                nodes.pause,
                AttributeKind::WindowRect,
                format!("0 0 {} {}", layout.canvas_width, layout.canvas_height),
            );
        }
        self.last_presentation_time = Some(input.time_ms);
        Ok(plan)
    }

    pub fn plan(
        &mut self,
        input: &HudInput,
        layout: &DisplayLayout,
    ) -> Result<HudFramePlan, String> {
        self.plan_with_finish(input, layout, None, true)
    }

    fn plan_with_finish(
        &mut self,
        input: &HudInput,
        layout: &DisplayLayout,
        finish: Option<FinishFrame>,
        allow_gauge_ratio_pulse: bool,
    ) -> Result<HudFramePlan, String> {
        let mut patches = Vec::new();
        let mut finish = finish.unwrap_or(FinishFrame {
            stage: FinishStage::from_race(input.finished, input.phase),
            finish_at_ms: None,
            results: input.results,
            record_at_ms: None,
            lifecycle_complete: false,
        });
        if !self.time_trial_panel {
            finish.results = None;
        }
        for patch in finish.patches(self.pack.finish_nodes(), self.style) {
            self.push(&mut patches, Some(patch.node), patch.kind, patch.value);
        }
        patches.extend(self.timing_patches(input, false, false));
        // Speedometer family.
        if self.dashboard.is_none() {
            match self.style {
                HudStyle::Classic => {
                    self.push(
                        &mut patches,
                        self.pack.speed_text,
                        AttributeKind::Text,
                        format_speed_text(input.speed_kmh),
                    );
                    if let Some(node) = self.pack.speed_hand {
                        self.push(
                            &mut patches,
                            Some(node),
                            AttributeKind::DefaultValue,
                            format!("{}", input.speed_kmh),
                        );
                    }
                }
                HudStyle::Modern => {
                    let (speed, gauge) = mq_speed_text(input.speed_kmh);
                    self.push(
                        &mut patches,
                        self.pack.speed_text,
                        AttributeKind::Text,
                        speed,
                    );
                    self.push(&mut patches, self.pack.mq_gauge, AttributeKind::Text, gauge);
                }
            }
        }
        // Classic rank board stores rank-1 in an authored digit atlas.
        if let Some(node) = self.pack.classic_rank {
            self.push(
                &mut patches,
                Some(node),
                AttributeKind::Text,
                classic_rank_digit(input.rank),
            );
        }
        let rank = input.rank.max(1);
        let show_rank = self.rank_number_limit.is_none_or(|limit| rank <= limit);
        if self.rank_number_limit.is_some() {
            self.push(
                &mut patches,
                self.overlay.rank_number,
                AttributeKind::Visible,
                show_rank.to_string(),
            );
        }
        // Outside the badge range both text fields retain their previous glyphs.
        if show_rank {
            if let Some(node) = self.overlay.rank_number {
                self.push(
                    &mut patches,
                    Some(node),
                    AttributeKind::Text,
                    rank.to_string(),
                );
            }
            if let Some(node) = self.overlay.rank_suffix {
                self.push(
                    &mut patches,
                    Some(node),
                    AttributeKind::Text,
                    rank_suffix_code(rank).to_owned(),
                );
            }
        }
        if let Some(start) = input.countdown_start_ms {
            self.push(
                &mut patches,
                self.overlay.countdown,
                AttributeKind::ControlStartMs,
                start.to_string(),
            );
        }
        self.push(
            &mut patches,
            self.overlay.countdown,
            AttributeKind::Visible,
            input.countdown_start_ms.is_some().to_string(),
        );
        // Top-left nitro/item slots.
        let slot_count = if self.overlay.slot_background.is_some() {
            input.slot_count.min(3)
        } else {
            input.slot_count.clamp(1, 3)
        };
        if input.slot_reordered {
            self.reorder_start = Some(input.time_ms);
        }
        let progress = input
            .slot_reorder_start_ms
            .map(f64::from)
            .or(self.reorder_start)
            .map(|start| (input.time_ms - start) / f64::from(crate::slots::REORDER_MS))
            .filter(|v| (0.0..=1.0).contains(v));
        let layouts =
            slot_layouts_with(self.slot_style, self.slot_definitions, slot_count, progress);
        if let Some(background) = self.overlay.slot_background {
            // The backing starts at the leftmost slot, whose classic index
            // is count - 1. Reordering only changes the icon rectangles.
            let frame = layouts.last().map(|layout| layout.frame);
            self.push(
                &mut patches,
                Some(background.node),
                AttributeKind::Visible,
                frame.is_some().to_string(),
            );
            if let Some(frame) = frame {
                let [dx, dy] = background.offset;
                let rect = Rect::new(
                    frame.x + dx,
                    frame.y + dy,
                    background.width,
                    background.height,
                );
                self.push(
                    &mut patches,
                    Some(background.node),
                    AttributeKind::WindowRect,
                    Self::rect_edges(rect),
                );
            }
        }
        let blink = disabled_blink_highlight(input.time_ms, input.slot_window_start_ms);
        for index in 0..self.overlay.slot_frames.len() {
            self.push(
                &mut patches,
                Some(self.overlay.slot_frames[index]),
                AttributeKind::Visible,
                (index < slot_count).to_string(),
            );
            if let Some(row) = self.overlay.slot_icons.get(index) {
                let active = input
                    .slot_lock
                    .filter(|lock| index < slot_count && lock.covered[index] && lock.opacity != 0);
                for (face, node) in row.locks.into_iter().enumerate() {
                    let Some(node) = node else { continue };
                    let lock = active.filter(|lock| lock.art as usize == face);
                    self.push(
                        &mut patches,
                        Some(node),
                        AttributeKind::Visible,
                        lock.is_some().to_string(),
                    );
                    if let Some(lock) = lock {
                        self.push(
                            &mut patches,
                            Some(node),
                            AttributeKind::WindowRect,
                            Self::rect_edges(layouts[index].frame),
                        );
                        self.push(
                            &mut patches,
                            Some(node),
                            AttributeKind::Opacity,
                            (f64::from(lock.opacity) / 255.).to_string(),
                        );
                    }
                }
            }
            if index >= slot_count {
                self.update_icons(&mut patches, index, None);
            }
        }
        for (index, layout) in layouts.iter().enumerate() {
            if let Some(&frame_node) = self.overlay.slot_frames.get(index) {
                self.push(
                    &mut patches,
                    Some(frame_node),
                    AttributeKind::WindowRect,
                    Self::rect_edges(layout.frame),
                );
                self.push(
                    &mut patches,
                    Some(frame_node),
                    AttributeKind::UvRect,
                    Self::uv_edges(layout.uv_pixels),
                );
            }
            let item = input.slots.get(index).copied().unwrap_or(-1.0);
            // Keep the inventory face underneath the overlay, even on blink-off frames.
            let disabled = input.slot_lock.is_none()
                && input.slot_disabled.get(index).copied().unwrap_or(false);
            let icon = if self.style == HudStyle::Modern && disabled && matches!(item, 6. | 14.) {
                // A converted team booster alternates on the shared HUD clock.
                // Its lock window controls eligibility, not the blink phase.
                let highlight = if item == 14.
                    && input.slot_window_start_ms.is_finite()
                    && input.slot_window_start_ms >= 0.
                {
                    disabled_blink_highlight(input.time_ms, 0.)
                } else {
                    blink
                };
                SlotIcon::Item(if highlight { 14 } else { 6 })
            } else {
                slot_icon_asset(item, disabled, blink)
            };
            if let Some(nodes) = self.overlay.slot_icons.get(index) {
                let active = nodes.for_icon(icon);
                self.update_icons(&mut patches, index, active.map(|node| (node, layout.icon)));
            }
        }
        // Gauge pulse signal for renderer-native boost scenes.
        let ratio = if input.gauge_ratio.is_finite() {
            input.gauge_ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let request_gauge_full = input.gauge_full
            || (allow_gauge_ratio_pulse && ratio >= 0.999 && self.last_gauge_ratio < 0.999);
        self.last_gauge_ratio = ratio;
        // Adaptive top-level anchoring.
        let group_rects: Vec<(Rect, Option<&str>)> = self
            .groups
            .iter()
            .map(|group| (group.authored_rect, group.anchor))
            .collect();
        let offsets = adaptive_offsets(&group_rects, layout)?;
        let mut horizontal_offsets = Vec::new();
        if layout.adaptive {
            for (group, offset) in self.groups.iter().zip(offsets) {
                let previous = self.last_horizontal.get(&group.node).copied();
                if previous != Some(offset) {
                    self.last_horizontal.insert(group.node, offset);
                    horizontal_offsets.push((group.node, offset));
                }
            }
        } else if !self.last_horizontal.is_empty() {
            let previous = std::mem::take(&mut self.last_horizontal);
            horizontal_offsets.extend(previous.into_keys().map(|node| (node, 0.0)));
        }
        let minimap_rect = self
            .groups
            .iter()
            .find(|group| {
                // The host marks the minimap group with its authored bounds;
                // projection below uses that same authored rect.
                group.anchor == Some("minimap")
            })
            .map(|group| {
                let offset = self.horizontal_offset(group.node);
                layout.project_rect(group.authored_rect, offset)
            });
        Ok(HudFramePlan {
            dashboard_plays: Vec::new(),
            patches,
            horizontal_offsets,
            request_gauge_full,
            gauge_ratio: ratio,
            slot_layouts: layouts,
            minimap_rect,
        })
    }
}

/// A retained document already binds its live speedometer, slots and gauge to
/// the renderer. Captured frames must bypass those bindings and live inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotPass {
    ModernBoost,
    ModernItem,
    Hidden,
    Panels,
    Bound,
}
#[derive(Clone, Copy, Debug)]
pub struct RetainedDocument {
    pub modern_slots: bool,
    pub hidden: bool,
    pub custom_art: bool,
    pub item_race: bool,
    pub scoped_map: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct RetainedPlan {
    pub reset: bool,
    pub slots: SlotPass,
    pub live_inventory: bool,
    pub live_boost: bool,
    pub blink: bool,
}
impl RetainedDocument {
    pub fn plan(
        self,
        previous: Option<(bool, f64)>,
        historical: bool,
        time: f64,
        window_start: f64,
        disabled: bool,
    ) -> RetainedPlan {
        use SlotPass::*;
        let slots = match self {
            Self {
                modern_slots: true,
                item_race: true,
                ..
            } => ModernItem,
            Self {
                modern_slots: true, ..
            } => ModernBoost,
            Self { hidden: true, .. } => Hidden,
            _ if self.item_race || self.custom_art => Panels,
            _ => Bound,
        };
        RetainedPlan {
            reset: previous
                .is_some_and(|previous| retained_sample_needs_reset(previous, (historical, time))),
            slots,
            live_inventory: !historical && !matches!(slots, ModernBoost | Hidden),
            live_boost: !historical,
            blink: window_start >= 0. && disabled,
        }
    }
}

pub(crate) fn retained_sample_needs_reset(
    (past_historical, past_time): (bool, f64),
    (historical, time): (bool, f64),
) -> bool {
    past_historical != historical || time < past_time
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MapPass {
    Skip,
    Window,
    Viewport,
}
impl MapPass {
    pub(crate) fn for_bounds(scoped: bool, bounds_available: bool) -> Self {
        match (scoped, bounds_available) {
            (true, true) => Self::Window,
            (true, false) => Self::Skip,
            (false, _) => Self::Viewport,
        }
    }
}
impl RetainedDocument {
    pub fn map_pass(self, bounds_available: bool) -> MapPass {
        MapPass::for_bounds(self.scoped_map, bounds_available)
    }
    pub fn pickup_texture(item: Option<u32>) -> String {
        item.map(|id| format!("itemd{id}")).unwrap_or_default()
    }
}

#[test]
fn retained_rewind_never_reads_live_items_or_boost() {
    let doc = RetainedDocument {
        modern_slots: true,
        hidden: false,
        custom_art: false,
        item_race: true,
        scoped_map: true,
    };
    let plan = doc.plan(Some((false, 10.)), true, 20., 0., true);
    assert!(plan.reset && plan.blink && !plan.live_inventory && !plan.live_boost);
    assert_eq!(plan.slots, SlotPass::ModernItem);
    assert!(doc.plan(Some((true, 20.)), true, 10., -1., false).reset);
    assert_eq!(doc.map_pass(false), MapPass::Skip);
    assert_eq!(doc.map_pass(true), MapPass::Window);
    assert_eq!(RetainedDocument::pickup_texture(Some(0)), "itemd0");
}

#[cfg(test)]
mod tests;
