//! Map the channel spec and presentation to race physics for a selected era.
use super::{numeric, Era};
use crate::{rounded, Result};
use serde_json::{json, Value};

const PARAMETER_FIELDS: &[&str] = &[
    "chargerSystemBoosterUseCount",
    "chargerSystemUseTime",
    "effectSetupSelectorByte",
    "dualBoosterTickMin",
    "dualBoosterTickMax",
    "dualMulAccelFactor",
    "dualTransLowSpeed",
    "mass",
    "airFriction",
    "dragFactor",
    "forwardAccel",
    "backwardAccel",
    "gripBrake",
    "slipBrake",
    "maxSteerDeg",
    "steerConstraint",
    "frontGripFactor",
    "rearGripFactor",
    "driftTrigFactor",
    "driftTrigTime",
    "driftSlipFactor",
    "driftEscapeForce",
    "cornerDrawFactor",
    "driftLeanFactor",
    "steerLeanFactor",
    "driftMaxGauge",
    "driftGaguePreservePercent",
    "wallCollGaugeCooldownTime",
    "wallCollGaugeMaxVelLoss",
    "chargeInstAccelGaugeByBoost",
    "chargeInstAccelGaugeByGrip",
    "chargeInstAccelGaugeByWall",
    "chargeInstAccelGaugeByBoostAdded",
    "chargeInstAccelGaugeByWallAdded",
    "instAccelFactor",
    "instAccelGaugeCooldownTime",
    "instAccelGaugeLength",
    "instAccelGaugeMinUsable",
    "instAccelGaugeMinVelBound",
    "instAccelGaugeMinVelLoss",
    "wallCollGaugeMinVelBound",
    "wallCollGaugeMinVelLoss",
    "normalBoosterTime",
    "animalBoosterTime",
    "startBoosterTimeSpeed",
    "startForwardAccelSpeed",
    "transAccelFactor",
    "boostAccelFactor",
    "driftBoostMulAccelFactor",
    "driftBoostTick",
    "chargeBoostBySpeed",
    "chargeBoostBySpeedAdded",
    "driftGaugeFactor",
    "speedSlotCapacity",
];

pub(super) fn required_fields(spec: &Value) -> Result<[f64; 3]> {
    Ok([
        numeric(spec, "mass")?,
        numeric(spec, "useTransformBooster")?,
        numeric(spec, "motorcycleType")?,
    ])
}

pub(super) fn map(input: &Value, selection: Era) -> Result<Value> {
    let p = &input["parameters"];
    let presentation = &input["presentation"];
    let grade = numeric(input, "engineGrade")?;
    let driving_grade = input["drivingGrade"].as_f64().unwrap_or(grade);
    let mut out = json!({});
    for &name in PARAMETER_FIELDS {
        out[name] = p[name].clone()
    }

    let era = selection.resolve(driving_grade)?;
    let wide = matches!(era, Era::WidePack | Era::Wide);
    // P3563 accepts kart ID zero before looking up the engine grade. Its
    // instant gauge uses the supplied gauge capacity, including on depletion.
    let practice = era == Era::Modern && input["p3563Practice"] == true;
    let dual = practice || (matches!(era, Era::Dual | Era::Modern) && driving_grade >= 7.);
    let instant = era == Era::Modern
        && (driving_grade >= 8.
            || (practice && p["instAccelGaugeLength"].as_f64().is_some_and(|v| v > 0.)));

    // Draft fields follow the requested policy and engine grade, even when the
    // driving grade selects a different camera and recovery profile.
    let draft = match selection {
        Era::Peak => match input["resourceVersion"].as_str() {
            Some("p3553") => true,
            Some("p2626") => matches!(grade, 6. | 7.),
            _ => false,
        },
        Era::Modern => true,
        Era::Dual => matches!(grade, 6. | 7.),
        _ => false,
    };
    if draft {
        for name in ["draftMulAccelFactor", "draftTick", "teamBoosterTime"] {
            out[name] = p[name].clone()
        }
        out["speedGaugeUsesDraftTick"] = (grade == 6. || grade == 7.).into();
    }

    let input_profile = match (selection, input["inputProfile"].as_str()) {
        (Era::Peak, Some(profile @ ("default" | "p1141" | "p1141-later"))) => profile,
        (Era::Peak, Some(profile)) => return Err(format!("unsupported input profile {profile:?}")),
        _ => era.input(),
    };
    out["inputProfile"] = input_profile.into();
    out["drivingCameraProfile"] = era.camera().into();
    out["p872Transform"] = era.classic_physics().into();
    out["p872Physics"] = era.classic_physics().into();
    out["useDriftBooster"] = true.into();
    out["airborneDriftRequest"] = (!wide).into();
    out["hwContactEnabled"] = (!wide && era != Era::Dual).into();
    out["transformForceFollowsAnimation"] = wide.into();
    out["dualBoosterSpeedRecoveryRearm"] = dual.into();
    out["instantGaugeRechargeOnDepletion"] = instant.into();
    out["instantWallChargeGradual"] = instant.into();

    let [mass, transform, motorcycle] = required_fields(p)?;
    let spring = rounded(rounded(rounded(mass) * 58.80000305175781) * 0.5);
    out["suspensionSpring"] = spring.into();
    out["suspensionPositiveDamping"] = 0.into();
    out["suspensionNegativeDamping"] = rounded(spring * 0.20000000298023224).into();
    out["chargerEnabled"] = (grade == 9. && (selection == Era::Peak || era == Era::Modern)).into();
    out["dualBoosterEnabled"] = dual.into();

    let extended = p["useExtendedAfterBooster"]
        .as_f64()
        .is_some_and(|flag| flag != 0.);
    let more = p["useExtendedAfterBoosterMore"]
        .as_f64()
        .is_some_and(|flag| flag != 0.);
    if era == Era::Modern {
        out["itemRecoveryProfile"] = if more {
            "p3563-more"
        } else if extended {
            "p3563-extended"
        } else {
            "p3563"
        }
        .into();
    } else if era == Era::Dual {
        out["itemRecoveryProfile"] = if extended { "p2626-extended" } else { "p2626" }.into();
    } else if wide {
        out["itemRecoveryProfile"] = if extended { "p1616-extended" } else { "p1616" }.into();
    }
    out["useTransformBooster"] = (transform != 0.).into();
    out["motorcycleType"] = (motorcycle != 0.).into();
    for name in ["autoChargeLowSpeed", "driftGaugeReset", "wheelPosition"] {
        out[name] = presentation[name].clone()
    }
    Ok(out)
}
