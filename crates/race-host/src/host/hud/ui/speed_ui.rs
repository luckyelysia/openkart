//! Visibility of the live speed-race instruments. Keep the normal HUD running
//! so restoring it shows current ranks, slot contents and teammate gauges.
use super::*;
use openkart_race_hud::document::row_attr;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Full,
    Compact,
    Hidden,
}

enum Show {
    Full,
    Compact,
    Both,
}

struct Control {
    id: u32,
    show: Show,
    visible: bool,
}

#[derive(Default)]
pub(in crate::host::hud) struct Bindings {
    mode: Mode,
    compact_at: Option<u32>,
    hidden_at: Option<u32>,
    controls: Vec<Control>,
    hints: [Option<u32>; 2],
}

impl Bindings {
    pub(super) fn bind(source: &Value) -> Self {
        let mut state = Self::default();
        let Some(nodes) = source["nodes"].as_array() else {
            return state;
        };
        let by_id = |id: &Value| nodes.iter().find(|row| row["id"] == *id);
        for node in nodes {
            let Some(id) = node["id"].as_u64().map(|v| v as u32) else {
                continue;
            };
            let name = row_attr(node, "name").unwrap_or_default();
            let show = match name {
                "rankboard" | "digit" => {
                    // Rank numbers and lap count stay in the compact view.
                    for child in node["children"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(by_id)
                    {
                        let key = row_attr(child, "name");
                        if (name == "rankboard" && key != Some("ranklist"))
                            || (name == "digit" && matches!(key, Some("timeinfo" | "bestinfo")))
                        {
                            if let Some(id) = child["id"].as_u64() {
                                state.controls.push(Control {
                                    id: id as u32,
                                    show: Show::Full,
                                    visible: row_attr(child, "visible") != Some("false"),
                                });
                            }
                        }
                    }
                    Show::Both
                }
                "openkartSlotsGroup" | "openkartChanger" | "dashboard" | "tachometer"
                | "mqBoost" | "mqBoostTeam" => Show::Both,
                "riderBG_1" | "riderBG_line1" => Show::Compact,
                "riderBG_0" | "riderBG_line0" | "minimap" | "stressMirror" | "cutEffect"
                | "cutEffect2" => Show::Full,
                _ if name.starts_with("openkartRiderName")
                    || row_attr(node, "rankExceedSlot").is_some() =>
                {
                    Show::Full
                }
                room_notice::COMPACT | room_notice::HIDDEN => {
                    state.hints[usize::from(name == room_notice::HIDDEN)] = Some(id);
                    continue;
                }
                _ => continue,
            };
            state.controls.push(Control {
                id,
                show,
                visible: row_attr(node, "visible") != Some("false"),
            });
        }
        state
    }

    pub(super) fn cycle(&mut self, now: u32) {
        self.mode = match self.mode {
            Mode::Full => Mode::Compact,
            Mode::Compact => Mode::Hidden,
            Mode::Hidden => Mode::Full,
        };
        match self.mode {
            Mode::Compact => self.compact_at = Some(now),
            Mode::Hidden => self.hidden_at = Some(now),
            Mode::Full => self.hidden_at = None,
        }
    }

    pub(in crate::host::hud) fn reduced(&self) -> bool {
        self.mode != Mode::Full
    }

    pub(in crate::host::hud) fn hidden(&self) -> bool {
        self.mode == Mode::Hidden
    }

    pub(super) fn patch(
        &mut self,
        now: u32,
        reset: bool,
        layout: &DisplayLayout,
        pending: &mut HashMap<(u32, &'static str), String>,
    ) {
        if reset {
            self.mode = Mode::Full;
            self.compact_at = None;
            self.hidden_at = None;
        }
        // The compact notice uses the normal message queue. The hidden
        // view has a separate short-lived label and hides the queue.
        let compact_age = self.compact_at.map(|at| now.wrapping_sub(at));
        let hidden_age = self.hidden_at.map(|at| now.wrapping_sub(at));
        for (index, &hint) in self.hints.iter().enumerate() {
            let Some(id) = hint else { continue };
            let visible = if index == 0 {
                self.mode != Mode::Hidden && compact_age.is_some_and(|age| age < 5000)
            } else {
                self.mode == Mode::Hidden && hidden_age.is_some_and(|age| age < 3000)
            };
            if index == 0 && visible {
                let left = 5000 - compact_age.unwrap();
                let alpha = left.min(500) * 255 / 500;
                pending.insert((id, "hudOpacity"), (f64::from(alpha) / 255.).to_string());
            }
            pending.insert((id, "visible"), visible.to_string());
            if visible {
                let left = (layout.canvas_width / 15.).floor();
                let top = layout.canvas_height - (layout.canvas_height / 15.).floor();
                pending.insert(
                    (id, "windowRect"),
                    format!("{left} {top} {} {}", left + 300., top + 20.),
                );
            }
        }
        for control in &mut self.controls {
            let key = (control.id, "visible");
            if let Some(update) = pending.get(&key) {
                control.visible = update == "true";
            }
            let visible = match control.show {
                Show::Full => control.visible && self.mode == Mode::Full,
                Show::Both => control.visible && self.mode != Mode::Hidden,
                Show::Compact => self.mode == Mode::Compact,
            };
            pending.insert(key, visible.to_string());
        }
    }
}

impl HudRenderer {
    pub(crate) fn cycle_speed_ui(&mut self, now: u32) {
        if let Some(ui) = self.ui.as_mut().and_then(|hud| hud.speed_ui.as_mut()) {
            ui.cycle(now);
        }
    }
    pub(crate) fn reduced_speed_ui(&self) -> bool {
        self.ui
            .as_ref()
            .and_then(|hud| hud.speed_ui.as_ref())
            .is_some_and(Bindings::reduced)
    }
}
