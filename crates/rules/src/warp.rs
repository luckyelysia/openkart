use crate::wire::{err, number_or_zero, text_or_empty, tick};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
struct WarpVector {
    x: f64,
    y: f64,
    z: f64,
}

impl From<[f64; 3]> for WarpVector {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Self { x, y, z }
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
pub struct WarpFrame {
    position: WarpVector,
    forward: WarpVector,
    up: WarpVector,
}

impl WarpFrame {
    pub fn from_words([x, y, z, fx, fy, fz, ux, uy, uz]: [f64; 9]) -> Self {
        Self {
            position: [x, y, z].into(),
            forward: [fx, fy, fz].into(),
            up: [ux, uy, uz].into(),
        }
    }

    pub fn words(self) -> [f64; 9] {
        let Self {
            position,
            forward,
            up,
        } = self;
        [
            position.x, position.y, position.z, forward.x, forward.y, forward.z, up.x, up.y, up.z,
        ]
        .map(|value| if value.is_finite() { value } else { 0. })
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
enum WarpAdjustment {
    Enabled(bool),
    Number(f64),
}

impl WarpAdjustment {
    fn enabled(&self) -> bool {
        match *self {
            Self::Enabled(value) => value,
            Self::Number(value) => value != 0.,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    in_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_time: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_fov_adjust: Option<WarpAdjustment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    out_fov_base: Option<f64>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum WarpAction {
    Teleport {
        frame: Option<WarpFrame>,
        #[serde(rename = "clearMotion")]
        clear_motion: bool,
    },
    StartWarpPresentation,
    FreezeCamera,
    ResetDriveCamera,
    FinishWarpPresentation,
    FinishWarpLetterbox,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Warp {
    pub phase: u32,
    pub start_ms: u32,
    // A null frame on the legacy command still starts the timeline.
    pub destination: Option<Option<WarpFrame>>,
    pub config: Option<WarpSettings>,
    pub fairy_fov_factor_value: f32,
    pub fairy_camera_reset_pending: bool,
    pub warp_finish_notified: bool,
    #[serde(skip)]
    pub follow_reset_pending: bool,
}
pub enum WarpCommand {
    Reset,
    Enter {
        frame: Option<WarpFrame>,
        now: u32,
        config: Option<WarpSettings>,
    },
    IgnoreEnter,
    Tick(u32),
    View(u32),
}

impl WarpCommand {
    pub fn from_wire(command: &Value, idle: bool) -> Result<Self, String> {
        let now = tick(number_or_zero(&command["time"]));
        match text_or_empty(&command["op"]) {
            "reset" => Ok(Self::Reset),
            "enter" if text_or_empty(&command["tag"]) == "warpnext:in:next" && idle => {
                Ok(Self::Enter {
                    frame: serde::Deserialize::deserialize(&command["frame"]).map_err(err)?,
                    now,
                    config: serde::Deserialize::deserialize(&command["config"]).map_err(err)?,
                })
            }
            "enter" => Ok(Self::IgnoreEnter),
            "tick" => Ok(Self::Tick(now)),
            "view" => Ok(Self::View(now)),
            _ => Err(err("Unknown warp command")),
        }
    }
}

#[derive(Serialize)]
pub struct WarpView {
    pub ratio: f64,
    visible: bool,
    pub blocks: bool,
    fov: Option<f32>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum WarpReply {
    Actions(Vec<WarpAction>),
    View(WarpView),
}

impl Warp {
    pub fn reset(&mut self) {
        *self = Self {
            fairy_fov_factor_value: 1.,
            ..Default::default()
        };
    }

    pub fn enter(
        &mut self,
        frame: Option<WarpFrame>,
        now: u32,
        config: Option<WarpSettings>,
    ) -> Vec<WarpAction> {
        if self.phase != 0 {
            return Vec::new();
        }
        self.start_ms = now;
        self.destination = Some(frame);
        let fairy = config
            .as_ref()
            .is_some_and(|value| value.in_type.as_deref() == Some("fairy"));
        self.config = config;
        if fairy {
            self.phase = 6;
            self.fairy_camera_reset_pending = true;
            vec![WarpAction::Teleport {
                frame,
                clear_motion: false,
            }]
        } else {
            self.phase = 1;
            vec![WarpAction::StartWarpPresentation]
        }
    }

    pub fn tick(&mut self, now: u32) -> Vec<WarpAction> {
        let Some(frame) = self.destination else {
            return Vec::new();
        };
        let elapsed = now.wrapping_sub(self.start_ms);
        let mut out = Vec::new();
        if self.phase == 6 {
            if let Some(config) = &self.config {
                if config.out_type.as_deref() == Some("fairy") {
                    if elapsed as f64 > config.out_time.unwrap_or(0.) {
                        self.reset();
                    } else {
                        if config
                            .out_fov_adjust
                            .as_ref()
                            .is_some_and(WarpAdjustment::enabled)
                        {
                            let factor =
                                (elapsed as f32 as f64 / config.out_fov_base.unwrap_or(0.)) as f32;
                            self.fairy_fov_factor_value =
                                if factor.is_finite() { factor } else { 1. };
                        }
                        if self.fairy_camera_reset_pending {
                            self.fairy_camera_reset_pending = false;
                            self.follow_reset_pending = true;
                            out.push(WarpAction::ResetDriveCamera);
                        }
                    }
                }
            }
        } else if self.phase == 1 && elapsed >= 500 {
            self.phase = 2;
            out.push(WarpAction::FreezeCamera);
        } else if self.phase == 2 && elapsed >= 2500 {
            self.phase = 3;
        } else if self.phase == 3 && elapsed >= 3000 {
            self.phase = 4;
            out.push(WarpAction::Teleport {
                frame,
                clear_motion: true,
            });
        } else if self.phase == 4 {
            if elapsed >= 4000 && !self.warp_finish_notified {
                self.warp_finish_notified = true;
                out.push(WarpAction::FinishWarpPresentation);
            }
            if elapsed >= 4375 {
                self.reset();
                out.push(WarpAction::FinishWarpLetterbox);
            }
        }
        out
    }

    pub fn apply(&mut self, command: WarpCommand) -> WarpReply {
        match command {
            WarpCommand::Reset => {
                self.reset();
                WarpReply::Actions(Vec::new())
            }
            WarpCommand::Enter { frame, now, config } => {
                WarpReply::Actions(self.enter(frame, now, config))
            }
            WarpCommand::IgnoreEnter => WarpReply::Actions(Vec::new()),
            WarpCommand::Tick(now) => WarpReply::Actions(self.tick(now)),
            WarpCommand::View(now) => WarpReply::View(self.view(now)),
        }
    }

    pub fn view(&self, now: u32) -> WarpView {
        let elapsed = now.wrapping_sub(self.start_ms);
        let ratio = if self.phase < 1 || self.phase > 4 {
            0.
        } else if elapsed < 375 {
            elapsed as f64 / 375.
        } else if elapsed < 4000 {
            1.
        } else if elapsed < 4375 {
            1. - (elapsed - 4000) as f64 / 375.
        } else {
            0.
        };
        WarpView {
            ratio,
            visible: self.phase != 1 || elapsed >= 500 || elapsed % 200 < 100,
            blocks: (1..=4).contains(&self.phase),
            fov: (self.phase == 6).then_some(self.fairy_fov_factor_value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn wire(warp: &mut Warp, command: Value) -> Value {
        let command = WarpCommand::from_wire(&command, warp.phase == 0).unwrap();
        serde_json::to_value(warp.apply(command)).unwrap()
    }

    #[test]
    fn fairy_wire_fov_falls_back_only_for_nonfinite_results() {
        for (base, adjust, at_zero, at_400) in [
            (None, true, 1., 1.),
            (Some(0.), true, 1., 1.),
            (Some(1e-37), true, 0., 1.),
            (Some(800.), false, 1., 1.),
            (Some(800.), true, 0., 0.5),
            (Some(-800.), true, 0., -0.5),
        ] {
            let mut warp = Warp::default();
            warp.reset();
            let mut config = json!({
                "inType":"fairy", "outType":"fairy", "outTime":1000, "outFovAdjust":adjust
            });
            if let Some(base) = base {
                config["outFovBase"] = json!(base);
            }
            let enter = json!({
                "op":"enter", "tag":"warpnext:in:next", "time":5000, "config":config,
                "frame":{"position":{"x":1,"y":2,"z":3}, "forward":{"x":0,"y":1,"z":0},
                         "up":{"x":0,"y":0,"z":1}}
            });
            let actions = wire(&mut warp, enter);
            assert_eq!(actions[0]["kind"], "teleport");
            assert_eq!(actions[0]["clearMotion"], false);
            for (time, expected) in [(5000, at_zero), (5400, at_400)] {
                wire(&mut warp, json!({"op":"tick", "time":time}));
                assert_eq!(warp.fairy_fov_factor_value, expected);
                let view = wire(&mut warp, json!({"op":"view", "time":time}));
                assert_eq!(view["fov"], json!(expected));
            }
        }
    }

    #[test]
    fn fairy_resets_camera_once_per_entry_and_expires_after_out_time() {
        let mut warp = Warp::default();
        for (base, duration, end_fov) in [
            (None, 1000, 1.),
            (Some(800.), 1000, 1.25),
            // Elapsed time rounds to f32 before division, unlike the base.
            (Some(16_777_217.), 16_777_217, 0.99999994),
        ] {
            let end = 5000 + duration;
            let config = WarpSettings {
                in_type: Some("fairy".into()),
                out_type: Some("fairy".into()),
                out_time: Some(duration as f64),
                out_fov_adjust: Some(WarpAdjustment::Number(1.)),
                out_fov_base: base,
            };
            warp.enter(None, 5000, Some(config));
            assert!(matches!(
                warp.tick(5400).as_slice(),
                [WarpAction::ResetDriveCamera]
            ));
            assert!(std::mem::take(&mut warp.follow_reset_pending));
            assert!(warp.tick(end).is_empty());
            assert!(!warp.follow_reset_pending);
            assert_eq!(warp.view(end).fov, Some(end_fov));
            assert!(warp.tick(end + 1).is_empty());
            assert_eq!(warp.phase, 0);
            assert_eq!(warp.view(end + 1).fov, None);
            assert_eq!(warp.fairy_fov_factor_value, 1.);
        }
    }

    #[test]
    fn ordinary_warp_still_clears_motion_without_fairy_fov() {
        let mut warp = Warp::default();
        let start = warp.enter(Some(WarpFrame::default()), 0, None);
        assert!(matches!(
            start.as_slice(),
            [WarpAction::StartWarpPresentation]
        ));
        let freeze = warp.tick(500);
        assert!(matches!(freeze.as_slice(), [WarpAction::FreezeCamera]));
        assert!(warp.tick(2500).is_empty());
        let actions = warp.tick(3000);
        assert!(matches!(
            actions.as_slice(),
            [WarpAction::Teleport {
                frame: Some(_),
                clear_motion: true
            }]
        ));
        assert_eq!(warp.view(3000).fov, None);
        assert!(!warp.follow_reset_pending);
    }
}
