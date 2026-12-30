//! Cold parameter algorithms consume immutable catalog/configuration data from
//! existing owners; no catalog, version, or item identity is added.
mod abilities_scores;
mod catalog;
mod enchant;
mod era;
pub use era::Era;
mod exceed_stock;
mod kart_mapping;
pub mod legacy_stock;
mod progression_parts;
mod race_equipment;
mod race_operations;
mod race_pet;
mod score_tables;

pub use exceed_stock::P3563_EXCEED_RULES_SHA256;
pub use race_equipment::{
    compose_race_equipment, flying_pet_stats, follow_flying_pet, prepare_speed_equipment,
    prepare_speed_equipment_for_kart, race_pet_presentation, xun_body_stock, ClassicProgression,
    EquipmentRaceMode, ExceedChange, RaceEquipment, RaceStockSource, XunParts, XunProgression,
    XunProgressionSelection, Xv1PartSelection, Xv1Parts, FLYING_PET_OFFSET,
};
pub use race_pet::{FlyingPetMotion, RacePetClock, RacePetCommand, RacePetCountdown};

use crate::{
    ai, is_unicode_space, parse_decimal_number, road, rounded, static_tables, track_config,
    track_summary, vehicle, ResourceFloat, Result,
};
use abilities_scores::{
    ability_number, body_scores, charger_eligible, combine_scores, draft_eligible, enhanced_draft,
    factory_scores, grid_allowed, grid_rarity, legacy_scores, pet_start, pet_start_acceleration,
    random_ability, score, score_round, score_u16, skill_scores, SCORE_FIELDS,
};
use progression_parts::{
    apply_progression, change_progression, garage_parts, native_parts, part_delta, part_value,
    progression_points, upgrade_progression, validate_progression,
};
use serde_json::{json, Value};

pub(super) fn numeric(value: &Value, name: &str) -> Result<f64> {
    value[name]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("invalid parameter {name}"))
}

pub(super) fn set(out: &mut Value, name: &str, n: f64) -> Result<()> {
    if !n.is_finite() {
        return Err(format!("parameter {name} overflow"));
    }
    out[name] = n.into();
    Ok(())
}

pub(super) fn bounded(n: f64, min: f64, max: f64) -> bool {
    n.is_finite() && n.fract() == 0. && n >= min && n <= max
}

pub(super) fn split_row(row: &str) -> Result<Vec<String>> {
    let b = row.as_bytes();
    let mut at = 0;
    let mut out = Vec::new();
    loop {
        let mut text = String::new();
        if b.get(at) == Some(&b'"') {
            at += 1;
            let mut closed = false;
            while at < b.len() {
                if b[at] == b'"' {
                    if b.get(at + 1) == Some(&b'"') {
                        text.push('"');
                        at += 2
                    } else {
                        at += 1;
                        closed = true;
                        break;
                    }
                } else {
                    let c = row[at..].chars().next().unwrap();
                    text.push(c);
                    at += c.len_utf8()
                }
            }
            if !closed {
                return Err("invalid CSV quote".into());
            }
        } else {
            let start = at;
            while at < b.len() && b[at] != b',' && b[at] != b'"' {
                at += 1
            }
            text.push_str(&row[start..at])
        }
        out.push(text);
        if at == b.len() {
            return Ok(out);
        }
        if b[at] != b',' {
            return Err("invalid CSV separator".into());
        }
        at += 1
    }
}

fn csv(input: &Value) -> Result<Value> {
    Ok(catalog::KartCatalog::parse(input)?.to_json_records())
}

/// Driving-camera policy profile for a numeric engine grade. Grades 0..3 use
/// the standard camera, 4..5 the wide profile, 6..7 the adaptive profile, and
/// 8..9 the extended profile.
pub fn driving_camera_profile(grade: f64) -> Result<f64> {
    Ok(Era::Peak.resolve(grade)?.camera())
}

fn static_driver_spec(input: &Value) -> Result<(Value, &str, f64)> {
    let speed_type = numeric(input, "speedType")?;
    if !bounded(speed_type, 0., 255.) {
        return Err(format!("invalid speed type {speed_type}"));
    }
    let version = input["version"].as_str().unwrap_or("cn");
    let baseline = static_tables::speed_baselines::resolve(version, speed_type as u8)?;
    let parameters = &input["parameters"];
    let spec = if input["spec"].is_object() {
        input["spec"].clone()
    } else {
        let attributes = &parameters["body"]["attributes"];
        let fields = baseline.fields_json();
        let speed_only = input["speedOnly"].as_bool().unwrap_or(baseline.drift_only);
        if input["p3563Launcher"].as_bool() == Some(true) {
            // The zero-ID practice slot gets constructor physics even if
            // its display model also supplies a BodyParam.
            if input["p3563Practice"] == true {
                let mut defaults =
                    crate::body_spec::launcher_body_spec(&json!([]), &fields, speed_only, true)?;
                defaults["boostAccelFactorOnlyItem"] = 1.5.into();
                defaults
            } else {
                crate::body_spec::launcher_body_spec(
                    attributes,
                    &fields,
                    speed_only,
                    parameters["body"]["name"].is_null(),
                )?
            }
        } else {
            crate::body_spec::body_spec(
                attributes,
                &fields,
                speed_only,
                input["sharedStartTime"].as_bool().unwrap_or(false),
            )?
        }
    };
    Ok((spec, version, speed_type))
}

/// Validate the unmodified channel spec before stock or equipment can mask an
/// error. As in staticDriverParameters, inputProfile only applies at final mapping.
pub fn validated_driver_spec(input: &Value, selection: Era) -> Result<Value> {
    let (spec, ..) = static_driver_spec(input)?;
    let grade = numeric(input, "engineGrade")?;
    selection.resolve(input["drivingGrade"].as_f64().unwrap_or(grade))?;
    kart_mapping::required_fields(&spec)?;
    Ok(spec)
}

pub fn apply(operation: &str, input: &Value) -> Result<Value> {
    apply_for_era(operation, input, Era::Peak)
}

/// Native callers may choose a driving era without changing the shared wire format.
pub fn apply_for_era(operation: &str, input: &Value, selection: Era) -> Result<Value> {
    match operation {
        "equipmentCatalog" => crate::equipment::catalog::query(input),
        "prepareRaceLoadout" => race_operations::prepare_loadout(input),
        "stepRacePetCountdown" => race_operations::step_pet_countdown(input),
        "stepRaceFlyingPet" => race_operations::step_flying_pet(input),
        "racePetPresentation" => race_operations::pet_presentation(input),
        "raceFlyingPetFollow" => race_operations::flying_pet_follow(input),
        "raceEquipment" => race_operations::equipment(input),
        "enchantCatalog" => enchant::catalog(input),
        "staticSpeedBaseline" => {
            let version = input["version"]
                .as_str()
                .ok_or("missing speed baseline version")?;
            let speed_type = numeric(input, "speedType")?;
            if !bounded(speed_type, 0., 255.) {
                return Err(format!("invalid speed type {speed_type}"));
            }
            static_tables::speed_baselines::require_json(version, speed_type as u8)
        }
        "staticDriverParameters" => {
            let (spec, version, speed_type) = static_driver_spec(input)?;
            let presentation = if input["presentation"].is_object() {
                input["presentation"].clone()
            } else {
                vehicle::presentation(&input["parameters"])?
            };
            let grade = numeric(input, "engineGrade")?;
            let resource_version = input["resourceVersion"].as_str().unwrap_or("p3553");
            let physics_params = kart_mapping::map(
                &json!({
                    "parameters": spec,
                    "presentation": presentation,
                    "engineGrade": grade,
                    "drivingGrade": input["drivingGrade"].as_f64().unwrap_or(grade),
                    "resourceVersion": resource_version,
                    "p3563Practice": input["p3563Practice"],
                }),
                selection,
            )?;
            let source = format!("pack-body+clean-room-baseline:{version}:{speed_type}");
            Ok(json!({
                "spec": spec,
                "source": source,
                "physicsParams": physics_params,
            }))
        }
        "staticLegacyResolve" | "staticP3553Resolve" => {
            let speed_type = numeric(input, "speedType")?;
            if !bounded(speed_type, 0., 255.) {
                return Err(format!("invalid speed type {speed_type}"));
            }
            let id = numeric(input, "kartId")?;
            if !bounded(id, 1., 9_007_199_254_740_991.) {
                return Err("invalid kartId".into());
            }
            let key = format!("{}:{}", id as u64, speed_type as u8);
            let catalogs: &[&str] = if operation == "staticLegacyResolve" {
                &["kart-spec"]
            } else {
                &["p3553-primary", "p3553-supplemental", "p3553"]
            };
            let resolved = catalog::lookup_first(catalogs, &key)?;
            if resolved.is_null() {
                Err(format!(
                    "registered catalog has no entry for {key}; cannot resolve {operation}"
                ))
            } else {
                Ok(resolved)
            }
        }
        "spatialProfileId" => Err(
            "spatial profile qualification table is not embedded in this clean-room build".into(),
        ),
        "spatialRequireGeometry" => Err(
            "spatial geometry qualification table is not embedded in this clean-room build".into(),
        ),
        "spatialMask" => {
            Err("spatial mask qualification table is not embedded in this clean-room build".into())
        }
        "spatialTrackResources" => {
            Err("spatial track resource table is not embedded in this clean-room build".into())
        }
        "freezeAiParameters" => ai::freeze(input),
        "roadNumber" | "jumpRoad" | "decodeRoad" | "encodeRoad" => road::run(operation, input),
        "trackConfig" => track_config::run(
            input["operation"]
                .as_str()
                .ok_or("Missing track config operation")?,
            &input["input"],
        ),
        "trackRoute" => track_summary::plain(
            "route",
            &input["objects"],
            input["reverse"].as_bool().unwrap_or(false),
            input["recorded"].as_bool().unwrap_or(false),
        ),
        "roadCollision" => track_summary::plain("collision", &input["root"], false, false),
        "vehiclePresentation" => vehicle::presentation(&input["parameters"]),
        "customVehiclePresentation" => vehicle::custom(input),
        "readScoreInput" | "readScoreWeights" | "readScoreGrid" | "readSkillScores"
        | "readFactoryScores" | "readXunScores" => score_tables::parse(operation, input),
        "changeProgression" => change_progression(input),
        "upgradeProgression" => upgrade_progression(input),
        "gridAllowed" => grid_allowed(input),
        "gridRarity" => grid_rarity(input),
        "kartMapping" => kart_mapping::map(input, selection),
        "petStartAcceleration" => Ok(pet_start_acceleration(
            numeric(input, "factor")?,
            numeric(input, "acceleration")?,
        )
        .into()),
        "petStart" => pet_start(input),
        "randomAbility" => random_ability(input),
        "draftEligible" => Ok(draft_eligible(&input["spec"]).into()),
        "chargerEligible" => Ok(charger_eligible(
            &input["spec"],
            ability_number(input, "grade"),
            &input["effects"],
        )
        .into()),
        "enhancedDraft" => Ok(json!({"value":enhanced_draft(&input["spec"],&input["effects"])})),
        "score" | "reverseScore" => score(
            input["field"].as_str().ok_or("invalid score field")?,
            input["value"].as_f64(),
            &input["table"],
            operation == "reverseScore",
        )
        .map(Value::from),
        "bodyScores" => body_scores(&input["values"], &input["table"]),
        "scoreUint16" => score_u16(numeric(input, "value")?).map(Value::from),
        "scoreRound" => Ok(score_round(numeric(input, "value")?).into()),
        "legacyScores" => legacy_scores(input),
        "combineScores" => combine_scores(input),
        "skillScores" => skill_scores(input),
        "factoryScores" => factory_scores(input),
        "garageParts" => garage_parts(input),
        "numeric" => {
            let text = input["text"].as_str().ok_or("missing numeric input")?;
            if text.trim_matches(is_unicode_space).is_empty() {
                return Err("empty numeric input".into());
            }
            let mut n = parse_decimal_number(text)
                .filter(|n| n.is_finite())
                .ok_or("invalid finite number")?;
            match input["kind"].as_str().unwrap_or("finite") {
                "f32" => {
                    n = rounded(n);
                    if !n.is_finite() {
                        return Err("number exceeds f32".into());
                    }
                }
                "u8" if !bounded(n, 0., 255.) => return Err("number exceeds u8".into()),
                "u16" if !bounded(n, 0., 65535.) => return Err("number exceeds u16".into()),
                "i32" if !bounded(n, -2147483648., 2147483647.) => {
                    return Err("number exceeds i32".into())
                }
                "kartId" if !bounded(n, 1., 9_007_199_254_740_991.) => {
                    return Err("invalid kart id".into())
                }
                "speed" if n != 4. && n != 7. => return Err("invalid speed".into()),
                _ => (),
            }
            Ok(n.into())
        }
        "csv" => csv(input),
        "csvCatalogRegister" => catalog::register(input),
        "csvCatalogLookup" => catalog::lookup(input),
        "partValue" => part_value(numeric(input, "level")?).map(Value::from),
        "partDelta" => Ok(part_delta(
            input["slot"].as_str().ok_or("invalid part slot")?,
            numeric(input, "value")?,
        )
        .into()),
        "nativeParts" => native_parts(input),
        "custom" => {
            let mut out = input["second"].clone();
            for field in input["meanFields"]
                .as_array()
                .ok_or("missing custom mean fields")?
            {
                let field = field.as_str().ok_or("invalid custom field")?;
                set(
                    &mut out,
                    field,
                    rounded(
                        (numeric(&input["first"], field)? + numeric(&input["second"], field)?) / 2.,
                    ),
                )?
            }
            for field in input["bodyFields"]
                .as_array()
                .ok_or("missing custom body fields")?
            {
                let field = field.as_str().ok_or("invalid custom field")?;
                out[field] = input["body"][field].clone()
            }
            Ok(out)
        }
        "speedBaseline" => {
            let mut out = input["spec"].clone();
            for field in input["names"].as_array().ok_or("missing speed fields")? {
                let field = field.as_str().ok_or("invalid speed field")?;
                if field == "driftMaxGauge" && input["speedOnly"] == true {
                    out[field] = 1.into();
                    continue;
                }
                let value = numeric(&input["fields"], field)?;
                if (field == "normalBoosterTime" || field == "teamBoosterTime")
                    && value == 2_000_000.
                {
                    out[field] = 2_000_000.into();
                    continue;
                }
                let delta = value - numeric(&input["standard"], field)?;
                if delta != 0. {
                    let value = rounded(numeric(&out, field)? + delta);
                    set(&mut out, field, value)?
                }
            }
            Ok(out)
        }
        "progressionPoints" => progression_points(&input["progression"]).map(Value::from),
        "validateProgression" => {
            validate_progression(&input["progression"])?;
            Ok(true.into())
        }
        "progression" => apply_progression(input),
        "factory" => {
            let mut out = input["spec"].clone();
            let factory = &input["factory"];
            if factory.is_null() || factory["active"] != true {
                return Ok(out);
            }
            for id in factory["abilities"]
                .as_array()
                .ok_or("invalid factory abilities")?
            {
                let a = input["abilities"]
                    .as_array()
                    .ok_or("missing factory mappings")?
                    .iter()
                    .find(|a| a["id"] == *id)
                    .ok_or("unknown factory ability")?;
                progression_parts::add(
                    &mut out,
                    a["field"].as_str().ok_or("invalid factory field")?,
                    numeric(a, "delta")?,
                )?
            }
            Ok(out)
        }
        "petDefinitionStats" => {
            let names = input["names"].as_object().ok_or("Pet definition names")?;
            let mut result = serde_json::Map::new();
            for (attribute, field) in names {
                let text = input["definition"]["attributes"]
                    .as_array()
                    .and_then(|attributes| {
                        attributes.iter().find(|a| a["name"] == attribute.as_str())
                    })
                    .and_then(|a| a["value"].as_str())
                    .unwrap_or("");
                let value = if text.trim_matches(is_unicode_space).is_empty() {
                    0.
                } else {
                    parse_decimal_number(text)
                        .ok_or_else(|| format!("invalid pet parameter {attribute}"))?
                };
                if !value.is_finite() {
                    return Err(format!("invalid pet parameter {attribute}"));
                }
                result.insert(
                    field.as_str().ok_or("Pet stat field")?.into(),
                    ResourceFloat((value as f32).to_bits()).into(),
                );
            }
            Ok(Value::Object(result))
        }
        "petStats" => {
            let mut out = input["spec"].clone();
            for field in input["names"].as_array().ok_or("missing pet stat names")? {
                let field = field.as_str().ok_or("invalid pet stat field")?;
                if field == "startForwardAccelItem" || field == "startForwardAccelSpeed" {
                    continue;
                }
                if (field == "normalBoosterTime" || field == "teamBoosterTime")
                    && numeric(&out, field)? == 2_000_000.
                {
                    out[field] = 2_000_000.into();
                    continue;
                }
                let value = rounded(numeric(&out, field)? + numeric(&input["stats"], field)?);
                set(&mut out, field, value)?
            }
            Ok(out)
        }
        "remote" => {
            let mass = |node: &Value, fallback: f64| -> Result<f64> {
                let text = node["attributes"]
                    .as_array()
                    .ok_or("invalid remote attributes")?
                    .iter()
                    .find(|a| a["name"] == "Mass")
                    .and_then(|a| a["value"].as_str());
                let n = if let Some(s) = text {
                    if s.trim_matches(is_unicode_space).is_empty() {
                        return Err("invalid remote mass".into());
                    }
                    parse_decimal_number(s).ok_or("invalid remote mass")?
                } else {
                    fallback
                };
                let n = rounded(n);
                if n.is_finite() {
                    Ok(n)
                } else {
                    Err("remote mass overflow".into())
                }
            };
            let total = rounded(mass(&input["dynamics"], 100.)? + mass(&input["body"], 0.)?);
            let bounds = &input["bounds"];
            let min = bounds["min"].as_array().ok_or("invalid bounds")?;
            let max = bounds["max"].as_array().ok_or("invalid bounds")?;
            let half = |i: usize| -> Result<f64> {
                Ok(rounded(
                    rounded(
                        max.get(i).and_then(Value::as_f64).ok_or("invalid bound")?
                            - min.get(i).and_then(Value::as_f64).ok_or("invalid bound")?,
                    ) * 0.5,
                ))
            };
            let width = half(0)?;
            let length = half(1)?;
            if [total, width, length]
                .iter()
                .any(|v| !v.is_finite() || *v <= 0.)
                || !rounded(12. / total).is_finite()
            {
                return Err("invalid remote dimensions/mass".into());
            }
            Ok(json!({"mass":total,"halfWidth":width,"halfLength":length}))
        }
        _ => Err(format!("unsupported parameter operation {operation}")),
    }
}

#[cfg(test)]
mod capability_gate_tests {
    use super::*;

    #[test]
    fn practice_physics_is_independent_of_the_display_body() {
        let mut input = json!({
            "speedType":7, "version":"cn", "engineGrade":0, "p3563Launcher":true,
            "p3563Practice":true, "presentation":{},
            "parameters":{"body":{"name":"BodyParam","attributes":[
                {"name":"DriftMaxGauge","value":"99"},
                {"name":"NormalBoosterTime","value":"100"},
                {"name":"BoostAccelFactorOnlyItem","value":"1.9"},
                {"name":"defaultExceedType","value":"3"}
            ]}}
        });
        let practice = validated_driver_spec(&input, Era::Modern).unwrap();
        assert_eq!(practice["driftMaxGauge"], 3860.);
        assert_eq!(practice["normalBoosterTime"], 2900.);
        assert_eq!(practice["boostAccelFactorOnlyItem"], 1.5);
        assert_eq!(practice["defaultExceedType"], 0.);
        let mapped = apply_for_era("staticDriverParameters", &input, Era::Modern).unwrap();
        assert_eq!(mapped["spec"], practice);
        assert_eq!(mapped["physicsParams"]["dualBoosterEnabled"], true);
        input["p3563Practice"] = false.into();
        let regular = validated_driver_spec(&input, Era::Modern).unwrap();
        assert_eq!(regular["driftMaxGauge"], 4399.);
        assert_eq!(regular["normalBoosterTime"], 3100.);
        assert_eq!(regular["boostAccelFactorOnlyItem"], f64::from(1.9_f32));
        assert_eq!(regular["defaultExceedType"], 3.);
    }

    #[test]
    fn unmodified_spec_keeps_static_validation_order_and_defers_input_profile() {
        let mut input = json!({
            "speedType": 7, "engineGrade": 3, "drivingGrade": 10,
            "spec": {"mass": null, "useTransformBooster": "", "motorcycleType": true},
            "inputProfile": "unknown", "presentation": {}
        });
        for (field, error) in [
            ("drivingGrade", "unsupported driving camera grade 10"),
            ("mass", "invalid parameter mass"),
            (
                "useTransformBooster",
                "invalid parameter useTransformBooster",
            ),
            ("motorcycleType", "invalid parameter motorcycleType"),
        ] {
            assert_eq!(validated_driver_spec(&input, Era::Peak).unwrap_err(), error);
            assert_eq!(apply("staticDriverParameters", &input).unwrap_err(), error);
            if field == "drivingGrade" {
                input[field] = 5.into();
            } else {
                input["spec"][field] = 0.into();
            }
        }
        let spec = validated_driver_spec(&input, Era::Peak).unwrap();
        assert_eq!(
            spec,
            apply("staticDriverParameters", &input).unwrap()["spec"]
        );
        input["parameters"] = spec;
        assert_eq!(
            apply("kartMapping", &input).unwrap_err(),
            "unsupported input profile \"unknown\""
        );
    }

    #[test]
    fn mapping_checks_era_and_peak_profile_before_required_fields() {
        let input = json!({"engineGrade": 9, "inputProfile": "unknown"});
        for (era, error) in [
            (Era::Auto, "resolve auto by speed before selecting controls"),
            (Era::Peak, "unsupported input profile \"unknown\""),
            (Era::Modern, "invalid parameter mass"),
        ] {
            let result = apply_for_era("kartMapping", &input, era);
            assert_eq!(result.unwrap_err(), error, "{era:?}");
        }
    }

    #[test]
    fn mapping_preserves_spring_rounding_and_extended_recovery_precedence() {
        let input = json!({
            "engineGrade": 0, "drivingGrade": 9,
            "parameters": {"mass": 125.45, "useTransformBooster": 0, "motorcycleType": 0,
                "useExtendedAfterBooster": 1, "useExtendedAfterBoosterMore": 1}
        });
        for (era, recovery) in [
            (Era::Peak, "p3563-more"),
            (Era::WidePack, "p1616-extended"),
            (Era::Dual, "p2626-extended"),
            (Era::Modern, "p3563-more"),
        ] {
            let out = apply_for_era("kartMapping", &input, era).unwrap();
            assert_eq!(out["itemRecoveryProfile"], recovery);
            assert_eq!(out["chargerEnabled"], false);
            assert_eq!(out["suspensionSpring"], 3688.22998046875);
            assert_eq!(out["suspensionNegativeDamping"], 737.64599609375);
        }
    }

    #[test]
    fn explicit_eras_select_controls_physics_and_lens_without_adding_hardware() {
        let input = json!({
            "parameters": {"mass": 100., "useTransformBooster": 0., "motorcycleType": 0.},
            "engineGrade": 3., "resourceVersion":"p3553",
        });
        for (era, controls, lens, classic, animation) in [
            (Era::Origin, "default", 0., true, false),
            (Era::Classic, "p1141", 0., true, false),
            (Era::WidePack, "p1141-later", 1., false, true),
            (Era::Wide, "p1141-later", 1., false, true),
            (Era::Dual, "p1141-later", 2., false, false),
            (Era::Modern, "p1141-later", 3., false, false),
        ] {
            let out = apply_for_era("kartMapping", &input, era).unwrap();
            assert_eq!(out["inputProfile"], controls);
            assert_eq!(out["drivingCameraProfile"], lens);
            assert_eq!(out["p872Physics"], classic);
            assert_eq!(out["p872Transform"], classic);
            assert_eq!(out["transformForceFollowsAnimation"], animation);
            assert_eq!(out["airborneDriftRequest"], !animation);
            assert_eq!(out["dualBoosterEnabled"], false);
            assert_eq!(out["chargerEnabled"], false);
        }
        assert_eq!(
            apply("kartMapping", &input).unwrap(),
            apply_for_era("kartMapping", &input, Era::Peak).unwrap()
        );
    }

    fn mapped(grade: f64, resource: &str, driving_grade: Option<f64>, extended: bool) -> Value {
        let input = json!({
            "parameters": {
                "mass": 100.0,
                "useTransformBooster": 1.0,
                "motorcycleType": 0.0,
                "useExtendedAfterBooster": if extended { 1.0 } else { 0.0 },
                "useExtendedAfterBoosterMore": 0.0,
                "draftTick": 2000.0,
                "draftMulAccelFactor": 1.02,
                "teamBoosterTime": 3000.0
            },
            "presentation": {
                "autoChargeLowSpeed": 0.0,
                "driftGaugeReset": false,
                "wheelPosition": 0.0
            },
            "engineGrade": grade,
            "resourceVersion": resource,
            "drivingGrade": driving_grade.unwrap_or(grade)
        });
        apply("kartMapping", &input).unwrap()
    }

    #[test]
    fn d4_capability_gates_follow_documented_generation_bands() {
        for grade in 0..=9 {
            let g = grade as f64;
            let out = mapped(g, "p3553", None, false);
            assert_eq!(
                out["speedGaugeUsesDraftTick"],
                json!(g == 6. || g == 7.),
                "grade {grade} draftTick gate"
            );
            assert_eq!(
                out["chargerEnabled"],
                json!(g == 9.),
                "grade {grade} charger"
            );
            assert_eq!(
                out["instantGaugeRechargeOnDepletion"],
                json!(g == 8. || g == 9.),
                "grade {grade} instant depletion"
            );
            assert_eq!(
                out["instantWallChargeGradual"],
                json!(g == 8. || g == 9.),
                "grade {grade} wall gradual"
            );
            assert_eq!(
                out["hwContactEnabled"],
                json!(g < 4. || g > 7.),
                "grade {grade} HW fallback"
            );
            assert_eq!(
                out["airborneDriftRequest"],
                json!(g != 4. && g != 5.),
                "grade {grade} airborne drift"
            );
            assert_eq!(
                out["transformForceFollowsAnimation"],
                json!(g == 4. || g == 5.),
                "grade {grade} transform force"
            );
            assert_eq!(
                out["dualBoosterSpeedRecoveryRearm"],
                json!((7. ..=9.).contains(&g)),
                "grade {grade} dual rearm"
            );
            assert_eq!(
                out["dualBoosterEnabled"],
                json!(g > 6.),
                "grade {grade} dual"
            );
            let profile = if g == 3. {
                "p1141"
            } else if g > 3. {
                "p1141-later"
            } else {
                "default"
            };
            assert_eq!(
                out["inputProfile"],
                json!(profile),
                "grade {grade} input profile"
            );
            if g == 6. || g == 7. {
                assert_eq!(out["draftTick"], json!(2000.0), "grade {grade} draftTick");
                assert_eq!(
                    out["draftMulAccelFactor"],
                    json!(1.02),
                    "grade {grade} draft multiplier"
                );
                assert_eq!(
                    out["teamBoosterTime"],
                    json!(3000.0),
                    "grade {grade} team duration"
                );
            }
            let recovery = match grade {
                4 | 5 => json!("p1616"),
                6 | 7 => json!("p2626"),
                8 | 9 => json!("p3563"),
                _ => Value::Null,
            };
            assert_eq!(
                out["itemRecoveryProfile"], recovery,
                "grade {grade} recovery profile"
            );
        }
        // V1 grade 8 shares the late item recovery profile but is never granted charger.
        let v1 = mapped(8., "p3553", None, true);
        assert_eq!(v1["itemRecoveryProfile"], json!("p3563-extended"));
        assert_eq!(v1["chargerEnabled"], json!(false));
        assert_eq!(v1["instantGaugeRechargeOnDepletion"], json!(true));
        assert_eq!(v1["hwContactEnabled"], json!(true));
        let xun = mapped(9., "p3553", None, true);
        assert_eq!(xun["itemRecoveryProfile"], json!("p3563-extended"));
        assert_eq!(xun["chargerEnabled"], json!(true));
    }

    #[test]
    fn p2626_mapping_uses_its_nine_and_x_draft_tick_gate() {
        for grade in [6.0, 7.0] {
            let out = mapped(grade, "p2626", None, false);
            assert_eq!(out["speedGaugeUsesDraftTick"], json!(true));
            assert_eq!(out["draftTick"], json!(2000.0));
            assert_eq!(out["draftMulAccelFactor"], json!(1.02));
        }
        assert!(mapped(5.0, "p2626", None, false)["draftTick"].is_null());
        assert!(mapped(8.0, "p2626", None, false)["draftTick"].is_null());
        assert!(mapped(6.0, "p872", None, false)["draftTick"].is_null());
    }

    #[test]
    fn item_numeric_grade_zero_keeps_driving_grade_profile_without_draft_tick_policy() {
        for grade in [4, 5, 6, 7, 8, 9] {
            let g = grade as f64;
            let out = mapped(0., "se2009", Some(g), false);
            // Item races use numeric grade 0 for the base mapping; the driving-grade
            // identity still selects the recovery profile. Host policies then restore
            // contact/instant/camera gates from the real driving grade.
            assert_eq!(out["speedGaugeUsesDraftTick"], Value::Null, "grade {grade}");
            assert_eq!(out["draftTick"], Value::Null, "grade {grade}");
            assert_eq!(out["chargerEnabled"], json!(false), "grade {grade}");
            let recovery = match grade {
                4 | 5 => json!("p1616"),
                6 | 7 => json!("p2626"),
                8 | 9 => json!("p3563"),
                _ => unreachable!(),
            };
            assert_eq!(out["itemRecoveryProfile"], recovery, "grade {grade}");
        }
    }

    #[test]
    fn kart_mapping_emits_full_driving_policy_slots_for_every_grade() {
        for grade in 0..=9 {
            let g = grade as f64;
            let out = mapped(g, "p3553", None, false);
            let camera = match grade {
                0..=3 => 0,
                4 | 5 => 1,
                6 | 7 => 2,
                _ => 3,
            };
            assert_eq!(
                out["drivingCameraProfile"],
                json!(camera as f64),
                "grade {grade}"
            );
            assert_eq!(out["p872Transform"], json!(grade <= 3), "grade {grade}");
            assert_eq!(out["p872Physics"], json!(grade <= 3), "grade {grade}");
            assert_eq!(out["useDriftBooster"], json!(true), "grade {grade}");
        }
        let mut input = json!({
            "parameters": {"mass": 100.0, "useTransformBooster": 0.0, "motorcycleType": 0.0},
            "presentation": {"autoChargeLowSpeed": 0.0, "driftGaugeReset": false, "wheelPosition": 0.8},
            "engineGrade": 12.0
        });
        assert!(apply("kartMapping", &input).is_err());
        input["engineGrade"] = 2.5.into();
        assert!(apply("kartMapping", &input).is_err());
    }

    #[test]
    fn driving_grade_and_explicit_input_identity_override_resource_grade() {
        let ht_plus = mapped(3.0, "p3553", Some(5.0), false);
        assert_eq!(ht_plus["p872Physics"], json!(false));
        assert_eq!(ht_plus["p872Transform"], json!(false));
        assert_eq!(ht_plus["inputProfile"], json!("p1141-later"));
        assert_eq!(ht_plus["drivingCameraProfile"], json!(1.0));
        assert_eq!(ht_plus["airborneDriftRequest"], json!(false));
        assert_eq!(ht_plus["transformForceFollowsAnimation"], json!(true));

        let frozen_sr = apply(
            "kartMapping",
            &json!({
                "parameters": {"mass": 100.0, "useTransformBooster": 0.0, "motorcycleType": 0.0},
                "presentation": {"autoChargeLowSpeed": 0.0, "driftGaugeReset": false, "wheelPosition": 0.8},
                "engineGrade": 3.0,
                "drivingGrade": 3.0,
                "inputProfile": "default"
            }),
        )
        .unwrap();
        assert_eq!(frozen_sr["inputProfile"], json!("default"));

        let invalid = json!({
            "parameters": {"mass": 100.0, "useTransformBooster": 0.0, "motorcycleType": 0.0},
            "presentation": {"autoChargeLowSpeed": 0.0, "driftGaugeReset": false, "wheelPosition": 0.8},
            "engineGrade": 3.0,
            "inputProfile": "unknown"
        });
        assert!(apply("kartMapping", &invalid).is_err());
    }

    #[test]
    fn static_speed_baseline_rows_cover_channels_and_feed_driver_resolution() {
        let standard = apply(
            "staticSpeedBaseline",
            &json!({"version":"cn","speedType":7}),
        )
        .unwrap();
        assert_eq!(standard["fields"]["forwardAccel"], json!(2150.0));
        assert_eq!(standard["fields"]["dragFactor"], json!(0.75));
        assert_eq!(standard["fields"]["maxSteerDeg"], json!(10.0));
        assert_eq!(standard["driftMaxGaugeFromSpeedTypeOnly"], json!(false));
        for speed in 0..=8u8 {
            assert!(apply(
                "staticSpeedBaseline",
                &json!({"version":"cn","speedType":speed})
            )
            .is_ok());
        }
        for speed in 0..=5u8 {
            assert!(apply(
                "staticSpeedBaseline",
                &json!({"version":"cn-retro","speedType":speed})
            )
            .is_ok());
            assert!(apply(
                "staticSpeedBaseline",
                &json!({"version":"kr-retro","speedType":speed})
            )
            .is_ok());
        }
        assert!(
            apply(
                "staticSpeedBaseline",
                &json!({"version":"cn","speedType":9})
            )
            .is_ok()
                == false
        );
        let resolved = apply(
            "staticDriverParameters",
            &json!({
                "version": "cn",
                "speedType": 7,
                "engineGrade": 7,
                "resourceVersion": "p3553",
                "parameters": {
                    "body": {"attributes": [
                        {"name": "ForwardAccelForce", "value": "0"},
                        {"name": "Mass", "value": "100"},
                        {"name": "UseTransformBooster", "value": "true"}
                    ]},
                    "shortTrail": {"attributes": []},
                    "tailLampTeam": {"attributes": []}
                }
            }),
        )
        .unwrap();
        assert_eq!(resolved["spec"]["forwardAccel"], json!(2150.0));
        assert_eq!(
            resolved["physicsParams"]["inputProfile"],
            json!("p1141-later")
        );
        assert_eq!(
            resolved["physicsParams"]["drivingCameraProfile"],
            json!(2.0)
        );
        assert!(!resolved["physicsParams"]["draftTick"].is_null());
        assert_eq!(resolved["physicsParams"]["p872Physics"], json!(false));
    }
    #[test]
    fn spatial_and_catalog_operations_fail_loudly_without_registered_tables() {
        for (operation, input) in [
            ("spatialProfileId", json!({"version":"p3553"})),
            ("spatialMask", json!({"version":"p3553"})),
            ("spatialRequireGeometry", json!({"version":"p3553"})),
            ("spatialTrackResources", json!({"version":"p3553"})),
            ("staticLegacyResolve", json!({"kartId":1,"speedType":4})),
            ("staticP3553Resolve", json!({"kartId":1,"speedType":7})),
        ] {
            let error = apply(operation, &input).unwrap_err();
            assert!(
                !error.is_empty(),
                "{operation} must return an explicit error instead of a silent stub"
            );
        }
        // A registered catalog that has no matching row is also an explicit error.
        let catalog = "legacy-catalog-miss";
        apply(
            "csvCatalogRegister",
            &json!({
                "name": catalog,
                "csv": "id,speed,source,forwardAccel\n1,4,fixture,2700",
                "columns": ["id","speed","source","forwardAccel"],
                "types": ["u16","u8","string","f32"],
            }),
        )
        .unwrap();
        assert_eq!(
            apply("csvCatalogLookup", &json!({"name": catalog, "key": "1:4"})).unwrap()["values"]
                ["forwardAccel"],
            json!(2700.0)
        );
    }
}
