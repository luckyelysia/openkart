//! Select the complete per-vehicle boost policy before the admission digest.
use super::{json_f64, json_switch, ItemMode, RaceMode, StartBoost, Value};
use openkart_simulation::race_driver::{BoostPolicy, HitRecoveryProfile};

pub(super) fn driving_mode(
    mode: RaceMode,
    ranked: bool,
    story: Option<ItemMode>,
) -> Option<ItemMode> {
    story.or_else(|| (ranked || mode.is_item()).then_some(ItemMode::Ordinary))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BoostParameters {
    pub(super) item_start: StartBoost,
    speed_start: StartBoost,
    normal: f64,
    item: f64,
    extended: bool,
    more: bool,
}

impl BoostParameters {
    pub(super) fn from_spec(spec: &Value) -> Self {
        let normal = json_f64(&spec["boostAccelFactor"], 0.);
        let forward = json_f64(&spec["forwardAccel"], 2150.);
        Self {
            item_start: StartBoost {
                duration_ms: json_f64(&spec["startBoosterTimeItem"], 1000.),
                forward_accel: json_f64(&spec["startForwardAccelItem"], forward),
            },
            speed_start: StartBoost {
                duration_ms: json_f64(&spec["startBoosterTimeSpeed"], 1000.),
                forward_accel: json_f64(&spec["startForwardAccelSpeed"], forward),
            },
            normal,
            item: json_f64(&spec["boostAccelFactorOnlyItem"], normal),
            extended: json_switch(&spec["useExtendedAfterBooster"], 0.) != 0.,
            more: json_switch(&spec["useExtendedAfterBoosterMore"], 0.) != 0.,
        }
    }

    pub(super) fn resolve(self, mode: Option<ItemMode>, mapped: &Value) -> BoostPolicy {
        // Transform acceleration is independent of the normal booster.
        let acceleration = match mode {
            Some(ItemMode::Ordinary) => self.item,
            Some(ItemMode::CrossoverIndi) => self.normal.max(self.item),
            Some(ItemMode::DeathMatchTeam) | None => self.normal,
        };
        let hit = if mode.is_some() {
            openkart_rules::race_items::recovery::hit_recovery_profile(
                mapped["itemRecoveryProfile"].as_str(),
                mapped["p872Physics"].as_bool().unwrap_or(false),
                self.extended,
            )
        } else {
            HitRecoveryProfile::Late
        };
        BoostPolicy::Vehicle {
            start: if mode.is_some() {
                self.item_start
            } else {
                self.speed_start
            },
            acceleration,
            recovery_grade: if self.more {
                2
            } else {
                u8::from(self.extended)
            },
            hit,
        }
    }
}

#[test]
fn late_item_start_changes_only_the_two_launch_words() {
    use openkart_rules::race_items::recovery::landing_boost;
    use serde_json::json;
    let mapped = json!({"itemRecoveryProfile":"mid"});
    let (_, grades) = landing_boost(44, Some(1000)).unwrap();
    for item in [Some(1.25), Some(2.), None] {
        let mut spec = json!({
            "startForwardAccelSpeed":2500, "startBoosterTimeSpeed":800,
            "startForwardAccelItem":3000, "startBoosterTimeItem":1200,
            "boostAccelFactor":1.75, "useExtendedAfterBoosterMore":1
        });
        if let Some(factor) = item {
            spec["boostAccelFactorOnlyItem"] = json!(factor);
        }
        let row = BoostParameters::from_spec(&spec);
        let special = item.unwrap_or(1.75_f64);
        for (mode, factor) in [
            (None, 1.75),
            (Some(ItemMode::Ordinary), special),
            (Some(ItemMode::CrossoverIndi), special.max(1.75)),
            (Some(ItemMode::DeathMatchTeam), 1.75),
        ] {
            let mut values = [0.; 512];
            row.resolve(mode, &mapped).write(&mut values);
            assert_eq!(
                [values[269], values[355], values[356]],
                [factor, 2., if mode.is_some() { 2. } else { 0. }]
            );
            let mut expected = values;
            expected[267] = 3000.;
            expected[312] = 1200.;
            BoostPolicy::ItemStartOnly(row.item_start).write(&mut values);
            assert_eq!(values.map(f64::to_bits), expected.map(f64::to_bits));
            assert_eq!(grades.accepts(&values), mode.is_none());
        }
    }
}
