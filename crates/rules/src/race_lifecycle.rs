//! Multiplayer countdown, finish, and result publication rules.
use crate::wire::{boolean_or_nonzero, err, number_or_zero, text_or_empty, tick};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lifecycle {
    pub state: u32,
    pub start_at_ms: u32,
    pub finished_elapsed_ms: u32,
    pub finish_signal_at_ms: u32,
    pub race_over_at_ms: u32,
    pub countdown_step: u32,
    pub raceover_shown: bool,
    pub last_announced_lap: u32,
    #[serde(default)]
    pub pending_finish_effect: bool,
}
pub enum LifecycleCommand {
    Reset,
    Timing {
        time: u32,
        signal: TimingSignal,
        finish_window_active: bool,
    },
    Authoritative {
        elapsed_ms: f64,
    },
    Update {
        time: u32,
        progress: f64,
        total: f64,
        result_roster_ready: bool,
    },
}

pub enum TimingSignal {
    Start,
    Finish,
    RaceOver,
}

impl LifecycleCommand {
    pub fn from_wire(command: &Value) -> Result<Self, String> {
        match text_or_empty(&command["op"]) {
            "reset" => Ok(Self::Reset),
            "timing" => Ok(Self::Timing {
                time: tick(number_or_zero(&command["atMs"]))
                    .wrapping_sub(tick(number_or_zero(&command["offset"]))),
                signal: match number_or_zero(&command["kind"]) as u32 {
                    1 => TimingSignal::Start,
                    3 => TimingSignal::Finish,
                    _ => TimingSignal::RaceOver,
                },
                finish_window_active: boolean_or_nonzero(&command["finishWindowActive"]),
            }),
            "authoritative" => Ok(Self::Authoritative {
                elapsed_ms: number_or_zero(&command["elapsedMs"]),
            }),
            "update" => Ok(Self::Update {
                time: tick(number_or_zero(&command["nowMs"])),
                progress: number_or_zero(&command["routeProgress"]),
                total: number_or_zero(&command["routeTotal"]),
                result_roster_ready: boolean_or_nonzero(&command["resultRosterReady"]),
            }),
            _ => Err(err("Unknown multiplayer lifecycle command")),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinishOutcome {
    Finish,
    Winner,
}

#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
pub enum LifecycleTimestamp {
    Relative(u32),
    Host(f64),
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum LifecycleAction {
    FinishEffect {
        at_ms: LifecycleTimestamp,
    },
    ForcedFinish,
    AuthoritativeFinish {
        elapsed_ms: f64,
        outcome: FinishOutcome,
    },
    SwitchSurroundCamera,
    FinalLap,
    Lap {
        value: f64,
    },
    NaturalFinish {
        elapsed_ms: u32,
        outcome: FinishOutcome,
    },
    Raceover {
        at_ms: LifecycleTimestamp,
    },
    PublishResult,
    PrepareCountdown,
    StartEffect {
        at_ms: LifecycleTimestamp,
    },
    SwitchDriveCamera,
    Countdown {
        step: u32,
    },
    ReleaseRace {
        start_at_ms: LifecycleTimestamp,
    },
    CountGo,
}

impl LifecycleAction {
    pub fn use_host_clock(&mut self, origin: f64) {
        let timestamp = match self {
            Self::FinishEffect { at_ms }
            | Self::Raceover { at_ms }
            | Self::StartEffect { at_ms } => at_ms,
            Self::ReleaseRace { start_at_ms } => start_at_ms,
            _ => return,
        };
        if let LifecycleTimestamp::Relative(time) = *timestamp {
            *timestamp = LifecycleTimestamp::Host(f64::from(time) + origin);
        }
    }
}

impl Lifecycle {
    pub fn apply(
        &mut self,
        command: LifecycleCommand,
    ) -> Result<Vec<LifecycleAction>, &'static str> {
        let mut out = vec![];
        match command {
            LifecycleCommand::Reset => {
                *self = Self {
                    last_announced_lap: 1,
                    ..Default::default()
                };
            }
            LifecycleCommand::Timing {
                time,
                signal,
                finish_window_active,
            } => match signal {
                TimingSignal::Start => {
                    self.start_at_ms = time;
                    if self.state == 0 {
                        self.state = 1;
                    }
                }
                TimingSignal::Finish => {
                    self.finish_signal_at_ms = time;
                    self.pending_finish_effect = finish_window_active && self.state == 1;
                    if finish_window_active && self.state == 2 {
                        out.push(LifecycleAction::FinishEffect {
                            at_ms: LifecycleTimestamp::Relative(time),
                        });
                    }
                }
                TimingSignal::RaceOver => {
                    self.race_over_at_ms = time;
                    self.pending_finish_effect = false;
                    if self.state == 2 || self.state == 1 {
                        self.state = 3;
                        out.push(LifecycleAction::ForcedFinish);
                    }
                }
            },
            LifecycleCommand::Authoritative {
                elapsed_ms: elapsed,
            } => {
                if elapsed < 0. || elapsed > u32::MAX as f64 || elapsed.fract() != 0. {
                    return Err("Invalid authoritative finish time.");
                }
                if self.state != 5 {
                    self.finished_elapsed_ms = elapsed as u32;
                    if self.state != 3 {
                        self.state = 3;
                        out.push(LifecycleAction::AuthoritativeFinish {
                            elapsed_ms: elapsed,
                            outcome: FinishOutcome::Finish,
                        });
                        out.push(LifecycleAction::SwitchSurroundCamera);
                    }
                }
            }
            LifecycleCommand::Update {
                time,
                progress,
                total,
                result_roster_ready,
            } => match self.state {
                1 => {
                    out = self.countdown(time);
                }
                2 => {
                    if progress > self.last_announced_lap as f64 && progress <= total {
                        self.last_announced_lap = progress as u32;
                        out.push(if progress == total {
                            LifecycleAction::FinalLap
                        } else {
                            LifecycleAction::Lap { value: progress }
                        });
                    } else if self.countdown_step == 4
                        && time >= self.start_at_ms
                        && progress > total
                    {
                        self.finished_elapsed_ms = time.wrapping_sub(self.start_at_ms);
                        self.state = 3;
                        out.push(LifecycleAction::NaturalFinish {
                            elapsed_ms: self.finished_elapsed_ms,
                            outcome: if self.finish_signal_at_ms != 0 {
                                FinishOutcome::Finish
                            } else {
                                FinishOutcome::Winner
                            },
                        });
                        out.push(LifecycleAction::SwitchSurroundCamera);
                    }
                }
                3 => {
                    if self.race_over_at_ms != 0 && time >= self.race_over_at_ms {
                        if !self.raceover_shown {
                            out.push(LifecycleAction::Raceover {
                                at_ms: LifecycleTimestamp::Relative(self.race_over_at_ms),
                            });
                            self.race_over_at_ms = self.race_over_at_ms.wrapping_add(3000);
                            self.raceover_shown = true;
                        } else if result_roster_ready {
                            self.state = 5;
                            out.push(LifecycleAction::PublishResult);
                        }
                    }
                }
                5 => out.push(LifecycleAction::PublishResult),
                _ => {}
            },
        }
        Ok(out)
    }
    fn countdown(&mut self, time: u32) -> Vec<LifecycleAction> {
        let offset = match self.countdown_step {
            0 => 6000,
            1 => 3000,
            2 => 2000,
            3 => 1000,
            4 => 0,
            _ => return vec![],
        };
        if time < self.start_at_ms.wrapping_sub(offset) {
            return vec![];
        }
        let step = self.countdown_step;
        self.countdown_step = (step + 1).min(4);
        match step {
            0 => vec![LifecycleAction::PrepareCountdown],
            1 => vec![
                LifecycleAction::StartEffect {
                    at_ms: LifecycleTimestamp::Relative(self.start_at_ms.wrapping_sub(3000)),
                },
                LifecycleAction::SwitchDriveCamera,
                LifecycleAction::Countdown { step: 1 },
            ],
            2 => vec![LifecycleAction::Countdown { step: 2 }],
            3 => vec![LifecycleAction::Countdown { step: 3 }],
            _ => {
                self.state = 2;
                let mut out = vec![
                    LifecycleAction::ReleaseRace {
                        start_at_ms: LifecycleTimestamp::Relative(self.start_at_ms),
                    },
                    LifecycleAction::CountGo,
                ];
                if self.pending_finish_effect {
                    out.push(LifecycleAction::FinishEffect {
                        at_ms: LifecycleTimestamp::Relative(self.finish_signal_at_ms),
                    });
                }
                self.pending_finish_effect = false;
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use TimingSignal::*;

    #[derive(Default)]
    struct Race {
        typed: Lifecycle,
        wire: Lifecycle,
    }

    impl Race {
        fn step(&mut self, command: LifecycleCommand, input: Value) -> Value {
            let actions = self.typed.apply(command).unwrap();
            let decoded = LifecycleCommand::from_wire(&input).unwrap();
            let relative = json!(self.wire.apply(decoded).unwrap());
            assert_eq!(json!(actions), relative);
            assert_eq!(json!(self.typed), json!(self.wire));
            for mut action in actions {
                let mut expected = json!(action);
                for key in ["atMs", "startAtMs"] {
                    if let Some(ms) = expected[key].as_u64() {
                        expected[key] = json!(ms as f64 + 123.5);
                    }
                }
                for _ in 0..2 {
                    action.use_host_clock(123.5);
                    assert_eq!(json!(action), expected);
                }
            }
            relative
        }

        fn timing(&mut self, time: u32, signal: TimingSignal) -> Value {
            let (kind, active) = match signal {
                Start => (1, false),
                Finish => (3, true),
                RaceOver => (4, false),
            };
            self.step(
                LifecycleCommand::Timing {
                    time,
                    signal,
                    finish_window_active: active,
                },
                json!({"op":"timing","kind":kind,"atMs":time + 50,"offset":50,
                       "finishWindowActive":active}),
            )
        }

        fn update(&mut self, time: u32, ready: bool) -> Value {
            self.step(
                LifecycleCommand::Update {
                    time,
                    progress: 1.,
                    total: 3.,
                    result_roster_ready: ready,
                },
                json!({"op":"update","nowMs":time,"routeProgress":1,"routeTotal":3,
                       "resultRosterReady":ready}),
            )
        }

        fn reset(&mut self) {
            let mut fresh = Lifecycle::default();
            fresh.apply(LifecycleCommand::Reset).unwrap();
            let actions = self.step(LifecycleCommand::Reset, json!({"op":"reset"}));
            assert_eq!(actions, json!([]));
            assert_eq!(json!(self.typed), json!(fresh));
            assert_eq!(self.typed.last_announced_lap, 1);
        }

        fn started() -> Self {
            let mut race = Self::default();
            race.reset();
            assert_eq!(race.timing(10000, Start), json!([]));
            race
        }
    }

    fn countdown() -> [(u32, Value); 4] {
        let start = json!([{"kind":"start-effect","atMs":7000},
                           {"kind":"switch-drive-camera"},{"kind":"countdown","step":1}]);
        [
            (4000, json!([{"kind":"prepare-countdown"}])),
            (7000, start),
            (8000, json!([{"kind":"countdown","step":2}])),
            (9000, json!([{"kind":"countdown","step":3}])),
        ]
    }

    #[test]
    fn countdown_boundaries_release_saved_finish_once() {
        let mut race = Race::started();
        for (time, expected) in countdown() {
            assert_eq!(race.update(time - 1, false), json!([]));
            assert_eq!(race.update(time, false), expected);
            assert_eq!(race.update(time, false), json!([]));
        }
        assert_eq!(race.timing(9500, Finish), json!([]));
        race.wire = serde_json::from_value(json!(race.wire)).unwrap();
        assert_eq!(race.update(9999, false), json!([]));
        assert_eq!(
            race.update(10000, false),
            json!([{"kind":"release-race","startAtMs":10000},{"kind":"count-go"},
                   {"kind":"finish-effect","atMs":9500}])
        );
        assert!(!race.typed.pending_finish_effect);
        assert_eq!(race.update(10000, false), json!([]));
        assert_eq!(race.update(10001, false), json!([]));
        let late = race.timing(10002, Finish);
        assert_eq!(late, json!([{"kind":"finish-effect","atMs":10002}]));
        race.reset();
    }

    #[test]
    fn legacy_snapshot_catches_up_one_step_per_update() {
        let mut race = Race::started();
        assert_eq!(race.timing(9500, Finish), json!([]));
        let mut legacy = json!(race.typed);
        let fields = legacy.as_object_mut().unwrap();
        assert_eq!(fields.remove("pendingFinishEffect"), Some(json!(true)));
        race.wire = serde_json::from_value(legacy).unwrap();
        race.typed.pending_finish_effect = false;
        for (_, expected) in countdown() {
            assert_eq!(race.update(10001, false), expected);
        }
        assert_eq!(
            race.update(10001, false),
            json!([{"kind":"release-race","startAtMs":10000},{"kind":"count-go"}])
        );
        assert_eq!(race.update(10001, false), json!([]));
    }

    #[test]
    fn race_over_cancels_finish_and_waits_for_delay_and_roster() {
        for ready_at in [14000, 14002] {
            let mut race = Race::started();
            assert_eq!(race.timing(9500, Finish), json!([]));
            assert!(race.typed.pending_finish_effect);
            let forced = race.timing(11000, RaceOver);
            assert_eq!(forced, json!([{"kind":"forced-finish"}]));
            assert!(!race.typed.pending_finish_effect);
            assert_eq!(race.update(10999, true), json!([]));
            let shown = race.update(11000, true);
            assert_eq!(shown, json!([{"kind":"raceover","atMs":11000}]));
            assert_eq!(race.update(11000, true), json!([]));
            assert_eq!(race.update(13999, true), json!([]));
            for time in 14000..ready_at {
                assert_eq!(race.update(time, false), json!([]));
            }
            let publish = json!([{"kind":"publish-result"}]);
            assert_eq!(race.update(ready_at, true), publish);
            assert_eq!(race.update(ready_at, false), publish);
            race.reset();
        }
    }

    #[test]
    fn invalid_authoritative_times_leave_pending_finish_intact() {
        let mut race = Race::started();
        assert_eq!(race.timing(9500, Finish), json!([]));
        let before = json!(race.typed);
        for elapsed_ms in [-1., 0.5, u32::MAX as f64 + 1., f64::NAN, f64::INFINITY] {
            let invalid = LifecycleCommand::Authoritative { elapsed_ms };
            let error = Some("Invalid authoritative finish time.");
            assert_eq!(race.typed.apply(invalid).err(), error);
            assert_eq!(json!(race.typed), before);
            if elapsed_ms.is_finite() {
                let input = json!({"op":"authoritative","elapsedMs":elapsed_ms});
                let decoded = LifecycleCommand::from_wire(&input).unwrap();
                assert_eq!(race.wire.apply(decoded).err(), error);
                assert_eq!(json!(race.wire), before);
            }
        }
        race.reset();
    }
}
