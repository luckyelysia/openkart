use crate::{is_unicode_space, parse_decimal_number, rounded, Result};
use serde_json::{json, Map, Value};

pub fn start_acceleration(factor: f64, accel: f64) -> f64 {
    if factor == 0. {
        return accel;
    }
    let offset = if factor == 1.65 {
        -158.679
    } else if factor == 1.7 {
        -171.212
    } else if factor == 1.8 {
        -191.644
    } else if factor == 1.85 {
        -204.276
    } else if factor == 1.9 {
        -211.547
    } else if factor == 2.1 {
        -240.324
    } else {
        -58.8 * factor * factor
    };
    rounded(accel * factor + offset)
}

pub fn body_spec(
    attributes: &Value,
    fields: &Value,
    speed_only: bool,
    shared_start_time: bool,
) -> Result<Value> {
    let mode = if shared_start_time {
        BodyMode::SharedStartTime
    } else {
        BodyMode::Standard
    };
    assemble_body_spec(attributes, fields, speed_only, mode)
}

/// Launcher composes its authored f32 body and channel values separately.
/// A missing BodyParam uses the KartSpec constructor, while missing attributes
/// in a present BodyParam use the per-attribute defaults.
pub(crate) fn launcher_body_spec(
    attributes: &Value,
    fields: &Value,
    speed_only: bool,
    body_missing: bool,
) -> Result<Value> {
    let mode = if body_missing {
        BodyMode::LauncherConstructor
    } else {
        BodyMode::Launcher
    };
    assemble_body_spec(attributes, fields, speed_only, mode)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyMode {
    Standard,
    SharedStartTime,
    Launcher,
    LauncherConstructor,
}

impl BodyMode {
    fn default(self, name: &str, regular: f64) -> f64 {
        if self == Self::LauncherConstructor {
            launcher_constructor_default(name).unwrap_or(regular)
        } else {
            regular
        }
    }

    fn add(self, base: f64, body: f64) -> f64 {
        match self {
            Self::Launcher | Self::LauncherConstructor => rounded(rounded(base) + rounded(body)),
            Self::Standard | Self::SharedStartTime => rounded(base + body),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BooleanAttribute {
    Missing,
    Invalid,
    Value(bool),
}

fn parse_boolean(value: Option<&Value>) -> BooleanAttribute {
    let Some(value) = value else {
        return BooleanAttribute::Missing;
    };
    match value.as_str().map(str::trim) {
        Some(text) if text.eq_ignore_ascii_case("true") => BooleanAttribute::Value(true),
        Some(text) if text.eq_ignore_ascii_case("false") => BooleanAttribute::Value(false),
        _ => BooleanAttribute::Invalid,
    }
}

struct BodyAttributes<'a> {
    values: &'a [Value],
    mode: BodyMode,
}

impl<'a> BodyAttributes<'a> {
    fn new(attributes: &'a Value, mode: BodyMode) -> Result<Self> {
        let values = attributes
            .as_array()
            .ok_or("invalid BodyParam attributes")?;
        Ok(Self { values, mode })
    }

    // Aliases differing only by case use the first entry in source order.
    fn raw_attr(&self, name: &str) -> Option<&Value> {
        self.values
            .iter()
            .find(|a| {
                a["name"]
                    .as_str()
                    .is_some_and(|key| key.eq_ignore_ascii_case(name))
            })
            .map(|a| &a["value"])
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.raw_attr(name).and_then(Value::as_str)
    }

    fn optional_number(&self, name: &str) -> Result<Option<f64>> {
        self.attr(name)
            .filter(|v| !v.trim_matches(is_unicode_space).is_empty())
            .map(|text| finite_number(name, text))
            .transpose()
    }

    fn number(&self, name: &str, fallback: f64) -> Result<f64> {
        Ok(self
            .optional_number(name)?
            .unwrap_or_else(|| self.mode.default(name, fallback)))
    }

    fn boolean(&self, name: &str, fallback: f64) -> f64 {
        match parse_boolean(self.raw_attr(name)) {
            BooleanAttribute::Value(value) => f64::from(value),
            BooleanAttribute::Missing | BooleanAttribute::Invalid => {
                self.mode.default(name, fallback)
            }
        }
    }

    fn boolean_or_number(&self, name: &str, fallback: f64) -> Result<f64> {
        match self
            .attr(name)
            .map(|text| text.trim_matches(is_unicode_space))
        {
            None | Some("") => Ok(self.mode.default(name, fallback)),
            Some(text) if text.eq_ignore_ascii_case("true") => Ok(1.),
            Some(text) if text.eq_ignore_ascii_case("false") => Ok(0.),
            Some(text) => finite_number(name, text),
        }
    }

    fn start_factors(&self) -> Result<[f64; 2]> {
        Ok([
            self.number("StartForwardAccelFactorItem", 0.)?,
            self.number("StartForwardAccelFactorSpeed", 0.)?,
        ])
    }
}

fn finite_number(name: &str, text: &str) -> Result<f64> {
    parse_decimal_number(text)
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("BodyParam {name} is not finite"))
}

fn speed_field(fields: &Value, name: &str) -> Result<f64> {
    fields[name]
        .as_f64()
        .ok_or_else(|| format!("missing speed baseline {name}"))
}

pub fn launcher_start_factors(attributes: &Value) -> Result<[f64; 2]> {
    BodyAttributes::new(attributes, BodyMode::Launcher)?.start_factors()
}

fn assemble_body_spec(
    attributes: &Value,
    fields: &Value,
    speed_only: bool,
    mode: BodyMode,
) -> Result<Value> {
    let attrs = BodyAttributes::new(attributes, mode)?;
    let mut out = Map::new();
    insert_body_factors(&mut out, &attrs)?;
    insert_body_options(&mut out, &attrs)?;
    insert_driving_fields(&mut out, &attrs, fields, speed_only)?;
    insert_booster_times(&mut out, &attrs, fields)?;

    let forward = out["forwardAccel"].as_f64().unwrap();
    let factors = attrs.start_factors()?;
    out.insert(
        "startForwardAccelItem".into(),
        start_acceleration(factors[0], forward).into(),
    );
    out.insert(
        "startForwardAccelSpeed".into(),
        start_acceleration(factors[1], forward).into(),
    );
    out.insert(
        "partsLocks".into(),
        json!([
            "PartsEngineLock",
            "PartsWheelLock",
            "PartsSteeringLock",
            "PartsBoosterLock",
            "PartsCoatingLock",
            "PartsTailLampLock"
        ]
        .map(|name| attrs.boolean(name, 0.))),
    );
    insert_gauge_fields(&mut out, &attrs)?;
    for name in [
        "footprintExtent0",
        "footprintExtent1",
        "startItemTableId",
        "startItemId",
        "startItemUid",
    ] {
        out.insert(name.into(), 0.into());
    }
    out.insert(
        "partsBoosterEffectLock".into(),
        attrs.boolean("PartsBoosterEffectLock", 0.).into(),
    );
    Ok(Value::Object(out))
}

fn insert_body_factors(out: &mut Map<String, Value>, attrs: &BodyAttributes<'_>) -> Result<()> {
    // Evaluate authored numbers in f64 and round each assignment to f32 at its
    // authored step so driving specifications stay stable across platforms.
    for (name, fallback) in [
        ("draftMulAccelFactor", 1.),
        ("driftBoostMulAccelFactor", 1.),
        ("chargeBoostBySpeed", 0.),
        ("antiCollideBalance", 1.),
        ("dualMulAccelFactor", 1.1),
        ("dualTransLowSpeed", 100.),
        ("chargeInstAccelGaugeByBoost", 0.02),
        ("chargeInstAccelGaugeByGrip", 0.02),
        ("chargeInstAccelGaugeByWall", 0.2),
        ("instAccelFactor", 1.25),
        ("instAccelGaugeMinVelBound", 200.),
        ("instAccelGaugeMinVelLoss", 50.),
        ("wallCollGaugeMaxVelLoss", 200.),
        ("wallCollGaugeMinVelBound", 200.),
        ("wallCollGaugeMinVelLoss", 50.),
        // These three additive fields have no verified consumer in the solo launcher.
        ("chargeInstAccelGaugeByWallAdded", 0.),
        ("chargeInstAccelGaugeByBoostAdded", 0.),
        ("chargeBoostBySpeedAdded", 0.),
        ("driftGaugeFactor", 0.),
        ("chargeAntiCollideBalance", 1.),
    ] {
        out.insert(name.into(), rounded(attrs.number(name, fallback)?).into());
    }
    // Keep an absent override distinct from an authored 1.5. The normal
    // multiplier still has to be composed with the selected channel.
    if let Some(factor) = attrs.optional_number("BoostAccelFactorOnlyItem")? {
        out.insert("boostAccelFactorOnlyItem".into(), rounded(factor).into());
    }
    out.insert(
        "driftGaguePreservePercent".into(),
        rounded(attrs.number("DriftGaguePreservePercent", 0.)?).into(),
    );
    Ok(())
}

fn insert_body_options(out: &mut Map<String, Value>, attrs: &BodyAttributes<'_>) -> Result<()> {
    for (name, fallback) in [
        ("draftTick", 0.),
        ("driftBoostTick", 0.),
        ("speedSlotCapacity", 2.),
        ("itemSlotCapacity", 2.),
        ("specialSlotCapacity", 1.),
        ("dualBoosterTickMin", 40.),
        ("dualBoosterTickMax", 60.),
        ("defaultExceedType", 0.),
        ("defaultEngineType", 0.),
        ("defaultHandleType", 0.),
        ("defaultWheelType", 0.),
        ("defaultBoosterType", 0.),
    ] {
        let input = match name {
            "speedSlotCapacity" => "SpeedSlotCapacity",
            "itemSlotCapacity" => "ItemSlotCapacity",
            "specialSlotCapacity" => "SpecialSlotCapacity",
            _ => name,
        };
        out.insert(name.into(), attrs.number(input, fallback)?.into());
    }
    // BikeRearWheel is a numeric effect selector; older source data may spell
    // its 0/1 states as booleans, so preserve those aliases too.
    out.insert(
        "effectSetupSelectorByte".into(),
        attrs.boolean_or_number("BikeRearWheel", 1.)?.into(),
    );
    for (name, input, fallback) in [
        ("useTransformBooster", "UseTransformBooster", 0.),
        ("motorcycleType", "motorcycleType", 0.),
        ("useExtendedAfterBooster", "UseExtendedAfterBooster", 0.),
        ("dualBoosterSetAuto", "dualBoosterSetAuto", 0.),
        (
            "useExtendedAfterBoosterMore",
            "useExtendedAfterBoosterMore",
            0.,
        ),
    ] {
        out.insert(name.into(), attrs.boolean(input, fallback).into());
    }
    Ok(())
}

fn insert_driving_fields(
    out: &mut Map<String, Value>,
    attrs: &BodyAttributes<'_>,
    fields: &Value,
    speed_only: bool,
) -> Result<()> {
    for (name, input) in [
        ("mass", "Mass"),
        ("airFriction", "AirFriction"),
        ("dragFactor", "DragFactor"),
        ("forwardAccel", "ForwardAccelForce"),
        ("backwardAccel", "BackwardAccelForce"),
        ("gripBrake", "GripBrakeForce"),
        ("slipBrake", "SlipBrakeForce"),
        ("maxSteerDeg", "MaxSteerAngle"),
        ("steerConstraint", "SteerConstraint"),
        ("frontGripFactor", "FrontGripFactor"),
        ("rearGripFactor", "RearGripFactor"),
        ("driftTrigFactor", "DriftTriggerFactor"),
        ("driftTrigTime", "DriftTriggerTime"),
        ("driftSlipFactor", "DriftSlipFactor"),
        ("driftEscapeForce", "DriftEscapeForce"),
        ("cornerDrawFactor", "CornerDrawFactor"),
    ] {
        let base = speed_field(fields, name)?;
        let body = attrs.number(input, 0.)?;
        out.insert(name.into(), attrs.mode.add(base, body).into());
    }
    for (name, input, base, fallback) in [
        ("driftLeanFactor", "DriftLeanFactor", 0., 0.07),
        (
            "steerLeanFactor",
            "SteerLeanFactor",
            speed_field(fields, "steerLeanFactor")?,
            0.01,
        ),
        (
            "transAccelFactor",
            "TransAccelFactor",
            speed_field(fields, "transAccelFactor")?,
            1.5,
        ),
        (
            "boostAccelFactor",
            "BoostAccelFactor",
            speed_field(fields, "boostAccelFactor")?,
            1.5,
        ),
    ] {
        let body = if attrs.mode != BodyMode::LauncherConstructor
            && matches!(name, "driftLeanFactor" | "steerLeanFactor")
        {
            fallback + attrs.number(input, 0.)?
        } else {
            attrs.number(input, fallback)?
        };
        out.insert(name.into(), attrs.mode.add(base, body).into());
    }
    let base = speed_field(fields, "driftMaxGauge")?;
    let body = if speed_only {
        0.
    } else {
        attrs.number("DriftMaxGauge", 0.)?
    };
    out.insert("driftMaxGauge".into(), attrs.mode.add(base, body).into());
    Ok(())
}

fn insert_booster_times(
    out: &mut Map<String, Value>,
    attrs: &BodyAttributes<'_>,
    fields: &Value,
) -> Result<()> {
    for (name, input, base) in [
        ("normalBoosterTime", "NormalBoosterTime", 3000.),
        ("teamBoosterTime", "TeamBoosterTime", 4500.),
    ] {
        let time = if speed_field(fields, name)? == 2_000_000. {
            2_000_000.
        } else if attrs.mode == BodyMode::LauncherConstructor {
            attrs.mode.default(input, base)
        } else {
            base + attrs.number(input, 0.)?
        };
        out.insert(name.into(), rounded(time).into());
    }
    // When enabled, the speed start-time fallback inherits the shared duration.
    let start_time_speed_default = if attrs.mode == BodyMode::SharedStartTime {
        attrs.number("StartBoosterTime", 1000.)?
    } else {
        1000.
    };
    for (name, input, fallback) in [
        ("itemBoosterTime", "ItemBoosterTime", 3000.),
        ("animalBoosterTime", "AnimalBoosterTime", 4000.),
        ("superBoosterTime", "SuperBoosterTime", 3500.),
        ("startBoosterTimeItem", "StartBoosterTimeItem", 1000.),
        (
            "startBoosterTimeSpeed",
            "StartBoosterTimeSpeed",
            start_time_speed_default,
        ),
        ("chargerSystemUseTime", "chargerSystemUseTime", 0.),
    ] {
        out.insert(name.into(), rounded(attrs.number(input, fallback)?).into());
    }
    Ok(())
}

fn insert_gauge_fields(out: &mut Map<String, Value>, attrs: &BodyAttributes<'_>) -> Result<()> {
    let constructor = attrs.mode == BodyMode::LauncherConstructor;
    for name in [
        "instAccelGaugeCooldownTime",
        "wallCollGaugeCooldownTime",
        "instAccelGaugeLength",
    ] {
        // BodyParam stores seconds and the Launcher constructor stores milliseconds.
        let scale = if constructor { 1. } else { 1000. };
        out.insert(name.into(), rounded(attrs.number(name, 0.)? * scale).into());
    }
    let minimum = if constructor {
        attrs.mode.default("instAccelGaugeMinUsable", 0.)
    } else {
        let length = attrs.number("instAccelGaugeLength", 0.)?;
        // The Launcher uses the unscaled length as the fallback value.
        if attrs.mode == BodyMode::Launcher
            && attrs
                .attr("instAccelGaugeMinUsable")
                .is_none_or(|text| text.trim().is_empty())
        {
            length
        } else {
            attrs.number("instAccelGaugeMinUsable", 0.)? * length * 1000.
        }
    };
    out.insert("instAccelGaugeMinUsable".into(), rounded(minimum).into());
    out.insert(
        "chargerSystemBoosterUseCount".into(),
        attrs.number("chargerSystemboosterUseCount", 0.)?.into(),
    );
    out.insert(
        "vehicleFunctionChargerBranchValue".into(),
        attrs.number("chargerSystemboosterUseCount", 0.)?.into(),
    );
    out.insert(
        "vehicleFunctionWallCollisionGaugeValue".into(),
        rounded(attrs.number("wallCollGaugeMaxVelLoss", 0.)?).into(),
    );
    Ok(())
}

// P3563 Launcher KartSpec::.ctor defaults, before adding the speed row.
fn launcher_constructor_default(name: &str) -> Option<f64> {
    Some(match name {
        "draftTick" => 2000.,
        "driftBoostMulAccelFactor" => 1.4,
        "driftBoostTick" => 500.,
        "chargeBoostBySpeed" => 350.,
        "UseTransformBooster" => 1.,
        "DragFactor" => -0.083,
        "ForwardAccelForce" => 154.,
        "BackwardAccelForce" => 100.,
        "SteerConstraint" => 2.36,
        "DriftEscapeForce" => 1600.,
        "CornerDrawFactor" => 0.074,
        "DriftLeanFactor" => 0.06,
        "DriftMaxGauge" => -440.,
        "NormalBoosterTime" => 2900.,
        "TeamBoosterTime" => 4350.,
        "TransAccelFactor" => 1.854,
        "StartBoosterTimeSpeed" => 1500.,
        "StartForwardAccelFactorSpeed" => 1.7,
        "DriftGaguePreservePercent" => 0.5,
        "antiCollideBalance" => 0.91,
        "draftMulAccelFactor" => 1.1,
        "dualBoosterTickMin" => 20.,
        "dualBoosterTickMax" => 30.,
        "dualMulAccelFactor" => 1.04,
        "PartsEngineLock" | "PartsWheelLock" | "PartsSteeringLock" | "PartsBoosterLock"
        | "PartsCoatingLock" | "PartsTailLampLock" => 1.,
        "chargeInstAccelGaugeByGrip" => 0.06,
        "chargeInstAccelGaugeByWall" => 0.15,
        "instAccelFactor" => 1.11,
        "instAccelGaugeCooldownTime" | "wallCollGaugeCooldownTime" => 3000.,
        "instAccelGaugeLength" => 2500.,
        "instAccelGaugeMinUsable" => 750.,
        "instAccelGaugeMinVelBound" => 0.,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::static_tables::speed_baselines;

    #[test]
    fn first_alias_wins_even_when_its_value_is_invalid() {
        let fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let attrs = json!([
            {"name":"usetransformbooster", "value":true},
            {"name":"UseTransformBooster", "value":"true"},
            {"name":"startforwardaccelfactorspeed", "value":null},
            {"name":"StartForwardAccelFactorSpeed", "value":"1.7"}
        ]);
        let spec = launcher_body_spec(&attrs, &fields, false, false).unwrap();
        assert_eq!(spec["useTransformBooster"], 0.);
        assert_eq!(spec["startForwardAccelSpeed"], spec["forwardAccel"]);
        assert_eq!(launcher_start_factors(&attrs).unwrap(), [0., 0.]);
    }

    #[test]
    fn mode_controls_channel_rounding_and_shared_start_time() {
        let mut fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        // The offset survives subtraction only if the baseline stays in f64.
        let offset = 1. / 1_048_576.;
        fields["mass"] = json!(100. + offset);
        let attrs = json!([
            {"name":"Mass", "value":"-100"},
            {"name":"StartBoosterTime", "value":"1250"}
        ]);
        for shared in [false, true] {
            let spec = body_spec(&attrs, &fields, false, shared).unwrap();
            assert_eq!(spec["mass"], offset);
            assert_eq!(
                spec["startBoosterTimeSpeed"],
                if shared { 1250. } else { 1000. }
            );
        }
        let spec = launcher_body_spec(&attrs, &fields, false, false).unwrap();
        assert_eq!(spec["mass"], 0.);
        assert_eq!(spec["startBoosterTimeSpeed"], 1000.);
    }

    #[test]
    fn drift_preserve_uses_first_case_insensitive_match_even_when_lowercase_comes_first() {
        let fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let attrs = json!([
            {"name":"driftGaguePreservePercent", "value":"0.25"},
            {"name":"DriftGaguePreservePercent", "value":"0.5"},
        ]);
        let spec = body_spec(&attrs, &fields, false, false).unwrap();
        assert_eq!(spec["driftGaguePreservePercent"], 0.25);
    }

    #[test]
    fn boolean_attributes_distinguish_missing_invalid_and_explicit_values() {
        assert_eq!(parse_boolean(None), BooleanAttribute::Missing);
        for invalid in [
            json!(" "),
            json!("1"),
            json!("maybe"),
            json!(true),
            Value::Null,
        ] {
            assert_eq!(parse_boolean(Some(&invalid)), BooleanAttribute::Invalid);
        }
        assert_eq!(
            parse_boolean(Some(&json!(" TrUe "))),
            BooleanAttribute::Value(true)
        );
        assert_eq!(
            parse_boolean(Some(&json!("FALSE"))),
            BooleanAttribute::Value(false)
        );
    }

    #[test]
    fn invalid_booleans_keep_defaults_and_numeric_selector_errors() {
        let fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let attrs = json!([{"name":"UseTransformBooster", "value":"maybe"}]);
        for (missing_body, expected) in [(false, 0.), (true, 1.)] {
            for input in [json!([]), attrs.clone()] {
                let spec = launcher_body_spec(&input, &fields, false, missing_body).unwrap();
                assert_eq!(spec["useTransformBooster"], expected);
            }
        }
        let selector = json!([{"name":"BikeRearWheel", "value":"maybe"}]);
        assert_eq!(
            body_spec(&selector, &fields, false, false).unwrap_err(),
            "BodyParam BikeRearWheel is not finite"
        );
    }

    #[test]
    fn wall_gauge_and_rear_wheel_use_authored_body_values() {
        let fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let attrs = json!([
            {"name":"DriftGaguePreservePercent", "value":"0.5"},
            {"name":"BikeRearWheel", "value":"false"},
        ]);
        let spec = body_spec(&attrs, &fields, false, false).unwrap();
        assert_eq!(spec["driftGaguePreservePercent"], 0.5);
        let mapped = crate::parameters::apply(
            "kartMapping",
            &json!({
                "parameters":spec, "engineGrade":8, "resourceVersion":"p3553"
            }),
        )
        .unwrap();
        assert_eq!(mapped["driftGaguePreservePercent"], 0.5);
        assert_eq!(mapped["effectSetupSelectorByte"], 0.);
    }

    #[test]
    fn bike_rear_wheel_numeric_selector_preserves_two_rear_wheels() {
        let fields = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let spec = body_spec(
            &json!([{"name":"BikeRearWheel", "value":"2"}]),
            &fields,
            false,
            false,
        )
        .unwrap();
        assert_eq!(spec["effectSetupSelectorByte"], 2.);

        let mapped = crate::parameters::apply(
            "kartMapping",
            &json!({
                "parameters":spec, "engineGrade":8, "resourceVersion":"p3553"
            }),
        )
        .unwrap();
        assert_eq!(mapped["effectSetupSelectorByte"], 2.);
    }

    #[test]
    fn p3563_s5_uses_authored_steer_lean_and_separates_body_defaults() {
        let s5 = speed_baselines::require_json("cn", 5).unwrap()["fields"].clone();
        let lean = launcher_body_spec(&json!([]), &s5, false, false).unwrap();
        assert_eq!(lean["steerLeanFactor"], f64::from(0.0115_f32));

        let s7 = speed_baselines::require_json("cn", 7).unwrap()["fields"].clone();
        let missing = launcher_body_spec(&json!([]), &s7, false, true).unwrap();
        let present = launcher_body_spec(&json!([]), &s7, false, false).unwrap();
        assert_eq!(missing["forwardAccel"], 2304.);
        assert_eq!(missing["startBoosterTimeSpeed"], 1500.);
        assert_eq!(missing["startForwardAccelSpeed"], f64::from(3745.588_f32));
        assert_eq!(missing["instAccelGaugeMinUsable"], 750.);
        assert_eq!(present["forwardAccel"], 2150.);
        assert_eq!(present["startBoosterTimeSpeed"], 1000.);
        let partial = launcher_body_spec(
            &json!([{"name":"instAccelGaugeLength","value":"2.5"}]),
            &s7,
            false,
            false,
        )
        .unwrap();
        assert_eq!(partial["instAccelGaugeMinUsable"], 2.5);
    }

    #[test]
    fn authored_attribute_aliases_and_baseline_fields_reach_the_spec() {
        let attributes = json!({
            "attributes": [
                {"name": "DriftGaguePreservePercent", "value": "0.5"},
                {"name": "driftGaguePreservePercent", "value": "0.25"},
                {"name": "SteerLeanFactor", "value": "0.002"}
            ]
        });
        let baseline = json!({
            "mass": 100.0,
            "airFriction": 3.0,
            "dragFactor": 0.75,
            "backwardAccel": 1725.0,
            "gripBrake": 2070.0,
            "slipBrake": 1415.0,
            "maxSteerDeg": 10.0,
            "steerConstraint": 22.25,
            "frontGripFactor": 5.0,
            "rearGripFactor": 5.0,
            "driftTrigFactor": 0.2,
            "driftTrigTime": 0.2,
            "driftSlipFactor": 0.2,
            "driftEscapeForce": 2600.0,
            "cornerDrawFactor": 0.18,
            "forwardAccel": 2150.0,
            "transAccelFactor": 1.5,
            "boostAccelFactor": 1.5,
            "driftLeanFactor": 0.07,
            "driftMaxGauge": 4300.0,
            "normalBoosterTime": 3000.0,
            "teamBoosterTime": 4500.0,
            "steerLeanFactor": 0.0015
        });
        let result = body_spec(&attributes["attributes"], &baseline, false, false).unwrap();
        assert_eq!(result["driftGaguePreservePercent"], json!(0.5));
        assert_eq!(result["steerLeanFactor"], json!(f64::from(0.0135_f32)));
    }
}
