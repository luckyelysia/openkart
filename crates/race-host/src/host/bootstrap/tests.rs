use super::*;

#[test]
fn bootstrap_xml_keeps_strict_text_detection_and_table_boms_separate() {
    let strict = |bytes: &[u8]| parse_xml_bytes("track", bytes);
    let table = |bytes: &[u8]| parse_pack_table_root("table", bytes);
    let xml = "<?xml version='1.0' encoding='UTF-16'?><x/>";
    let wide: Vec<_> = [0xff, 0xfe]
        .into_iter()
        .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let mixed = [b"\xef\xbb\xbf".as_slice(), &wide].concat();
    assert_eq!(strict(&wide).unwrap()["name"], "x");
    assert_eq!(table(&mixed).unwrap(), strict(&wide).unwrap());
    assert!(crate::assets::read_pack_document(&mixed).is_err());
    assert_eq!(table(xml.as_bytes()).unwrap()["name"], "x");
    let error = |bytes: &[u8]| strict(bytes).unwrap_err();
    for bytes in [xml.as_bytes(), b"<x/>"] {
        assert_eq!(error(bytes), "track: XML requires UTF-16LE BOM");
    }
    for bytes in [mixed.as_slice(), b"\xef\xbb\xbf<x/>", b" \t<x/>"] {
        assert!(error(bytes).starts_with("track: resource count "));
    }
    assert_eq!(error(b"\xff\xfe\x00"), "track: invalid XML UTF-16LE");
}

#[test]
fn binary_xml_requires_a_complete_root_and_preserves_string_limits() {
    use crate::assets::read_pack_document as pack;
    let strict = |bytes: &[u8]| parse_xml_bytes("rail", bytes);
    let table = |bytes: &[u8]| parse_pack_table_root("items", bytes);
    assert_eq!(strict(&[0; 16]).unwrap(), pack(&[0; 16]).unwrap());
    for (bytes, error) in [
        ([0; 15].as_slice(), "resource truncated at 0xc"),
        (&[0; 17], "resource has 1 trailing bytes"),
    ] {
        assert_eq!(pack(bytes).unwrap_err(), error);
        assert_eq!(strict(bytes).unwrap_err(), format!("rail: {error}"));
        assert_eq!(table(bytes).unwrap_err(), format!("items: {error}"));
    }
    let count = 1_000_001u32.to_le_bytes();
    let rejected = "rail: resource count 1000001 exceeds 1000000";
    assert_eq!(strict(&count).unwrap_err(), rejected);
    assert_eq!(pack(&count).unwrap_err(), "resource truncated at 0x4");
}

#[test]
fn invisible_nodes_allow_absence_and_keep_valid_ids_in_order() {
    let warning = OnceLock::new();
    for features in [json!({}), json!({"invisibleNodes":[]})] {
        assert!(invisible_nodes(&features, &warning).is_empty());
    }
    let valid = json!({"invisibleNodes":[65535, 0, 7, 7]});
    assert_eq!(invisible_nodes(&valid, &warning), [65535, 0, 7, 7]);
    assert!(warning.get().is_none());

    for (bad, kind) in [(json!(null), "null"), (json!("private-value"), "string")] {
        let warning = OnceLock::new();
        assert!(invisible_nodes(&json!({"invisibleNodes":bad}), &warning).is_empty());
        let message = warning.get().unwrap();
        assert!(message.contains("invisibleNodes") && message.contains(kind));
        assert!(!message.contains("private-value"));
    }
}

#[test]
fn invisible_nodes_report_only_the_first_rejected_index() {
    for (bad, kind) in [
        (json!(-1), "negative number"),
        (json!(65536), "unsigned integer"),
        (json!(0.5), "floating-point number"),
        (json!("private-value"), "string"),
    ] {
        let warning = OnceLock::new();
        let features = json!({"invisibleNodes":[4, bad, 5, null, -3, 65536, 4]});
        assert_eq!(invisible_nodes(&features, &warning), [4, 5, 4]);
        let message = warning.get().unwrap();
        assert!(message.contains("invisibleNodes[1]") && message.contains(kind));
        assert!(!message.contains("private-value"));
    }
}

#[test]
fn minimap_allows_absence_and_preserves_the_first_projection() {
    let warning = OnceLock::new();
    for display in [json!({}), json!({"minimap":[]})] {
        assert!(minimap_projection(Ok(display), &warning).is_none());
    }
    let display = json!({"minimap":[
        {"scale":{"$float32":2.5_f32.to_bits()}, "canvasWidth":128, "canvasHeight":64,
         "centerX":-0.0}, null
    ]});
    let map = minimap_projection(Ok(display), &warning).unwrap();
    assert_eq!(
        (map.scale, map.canvas_width, map.canvas_height),
        (2.5, 128., 64.)
    );
    assert_eq!(map.center_x.to_bits(), (-0.0_f64).to_bits());
    assert_eq!(map.center_y, 0.);
    assert!(warning.get().is_none());
}

#[test]
fn minimap_reports_bad_display_and_invalid_projection_fields_without_raw_data() {
    for (display, field, reason) in [
        (Err("private-value".into()), "display", "parse"),
        (Ok(json!(null)), "display", "null"),
        (
            Ok(json!({"minimap":"private-value"})),
            "display.minimap",
            "string",
        ),
        (
            Ok(json!({"minimap":[false]})),
            "display.minimap[0]",
            "boolean",
        ),
        (Ok(json!({"minimap":[{}]})), "[0].scale", "missing"),
        (
            Ok(json!({"minimap":[{"scale":{"$float32":f32::INFINITY.to_bits()}}]})),
            "[0].scale",
            "non-finite",
        ),
        (
            Ok(json!({"minimap":[{"scale":1,"canvasWidth":0}]})),
            "[0].canvasWidth",
            "zero",
        ),
        (
            Ok(json!({"minimap":[{"scale":1,"canvasWidth":2,"canvasHeight":-3}]})),
            "[0].canvasHeight",
            "negative",
        ),
    ] {
        let warning = OnceLock::new();
        assert!(minimap_projection(display, &warning).is_none());
        let message = warning.get().unwrap();
        assert!(
            message.contains(field) && message.contains(reason),
            "{message}"
        );
        assert!(!message.contains("private-value"));
    }
    let warning = OnceLock::new();
    let display = json!({"minimap":[{"scale":1,"canvasWidth":2,"canvasHeight":3,
                                      "centerX":null,"centerY":-2}]});
    let map = minimap_projection(Ok(display), &warning).unwrap();
    assert_eq!((map.center_x, map.center_y), (0., -2.));
    assert!(warning.get().unwrap().contains("[0].centerX"));
}

#[test]
fn ground_misses_preserve_grid_and_podium_fallbacks_and_warn_once_per_track() {
    let track = TrainingPreparation::default();
    let warnings = &track.warnings;
    let spawn = [1.5, -0., -3.5];
    let hit = [1.5, 7., -3.5];
    assert_eq!(ground_or(Some(hit), spawn, None, warnings), hit);
    assert!(warnings.base_ground.get().is_none());
    let miss =
        raycast_down_road(&[], spawn[0], spawn[1] + 10., spawn[2]).map(|y| [spawn[0], y, spawn[2]]);
    assert_eq!(
        ground_or(miss, spawn, None, warnings).map(f64::to_bits),
        spawn.map(f64::to_bits)
    );
    assert!(warnings.base_ground.get().unwrap().contains("snap_base"));
    assert_eq!(ground_or(miss, [0.; 3], None, warnings), [0.; 3]);
    assert_eq!(ground_or(miss, spawn, Some(2), warnings), spawn);
    let driver = track.next_driver();
    assert_eq!(ground_or(miss, spawn, Some(3), &driver.warnings), spawn);
    assert!(driver
        .warnings
        .grid_ground
        .get()
        .unwrap()
        .contains("grid[2]"));
    warn_once(&driver.warnings.base_ground, || panic!("duplicate warning"));
}

#[cfg(feature = "desktop")]
#[test]
fn reversing_the_podium_preserves_the_projected_base_and_up_axis() {
    let matrix = |reverse| start_basis([5., 7., 9.], [0., 0., 1.], reverse);
    let a = matrix(false);
    let b = matrix(true);
    for i in 0..12 {
        assert_eq!(a[i], if i % 4 < 2 { -b[i] } else { b[i] });
    }
    assert_eq!([a[3], a[7], a[11]], [5., 7., 9.]);
    assert_eq!(observer_spot(a), [[5., 17., 34.], [5., 7., 9.]]);
}

#[cfg(unix)]
#[test]
fn content_matches_equivalent_ordinary_kart_inputs() {
    // Hold forces, dimensions, suspension and steering constant. Comparing
    // two different stock karts would also measure the authored tuning.
    let (_tmp, src) = crate::world_session::content::suncoast();
    let race = crate::Race::load_content(&src, "suncoast", "pebble", "mochi", None).unwrap();
    let vehicle = &race.content().unwrap().inputs.vehicle;
    let spec = json!({
        "mass": 100., "forwardAccel": 2250., "dragFactor": 0.7,
        "maxSteerDeg": 10., "steerConstraint": 24.2, "boostAccelFactor": 1.5,
    });
    let spring = f32_round(f32_round(100. * 58.80000305175781) * 0.5);
    let (words, flags) = kart_configuration_words(
        &spec,
        None,
        &json!({}),
        false,
        false,
        2,
        1.112,
        1.51,
        spring,
        0.,
        f32_round(spring * 0.20000000298023224),
    );
    for (i, (a, b)) in vehicle.values.iter().zip(words).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "vehicle word {i}: {a} vs {b}");
    }
    assert_eq!(vehicle.flags.map(f64::to_bits), flags.map(f64::to_bits));
}

#[test]
fn content_shared_upload_preserves_legacy_order_and_word_bits() {
    use crate::host::engine::{sim_op, DeliveryProbe};
    let vertices = [-0.; 12];
    let descriptors = [1.; 4];
    let roads = [2.; 12];
    let sections = [3.; 8];
    let frames = [4.; 9];
    let gates = [5.; 22];
    let edges = [6.; 2];
    let values = [7.; 512];
    let flags = [8.; 36];
    let run = |e: &mut DeliveryProbe| -> Result<u32, String> {
        upload_collision(e, 1, 1, 2, 1, 3, &vertices, &descriptors, &roads)?;
        upload_route(e, 1, 1, 1, 2, 3, &sections, &frames, &gates, &edges)?;
        upload_driver(e, 1, &values, &flags, &[50.], false, true, true)
    };
    let mut e = DeliveryProbe::default();
    assert_eq!(run(&mut e).unwrap(), 1);
    assert_eq!(
        e.calls,
        [
            "simulation_batch",
            "simulation_write",
            "simulation_batch",
            "simulation_batch",
            "simulation_write",
            "simulation_write",
            "simulation_write",
            "simulation_batch",
            "simulation_write",
            "simulation_write",
            "simulation_write",
            "simulation_write",
            "simulation_write",
            "simulation_write",
            "race_lifecycle_create",
            "race_input_command",
            "race_lifecycle_command"
        ]
    );
    for ((ops, args), (name, expected)) in e.batches.iter().zip([
        ("configure", vec![1., 256.]),
        ("seal", vec![]),
        ("simulation_configure", vec![2., 1., 3.]),
        ("track_configure", vec![1., 1., 1., 1., 2., 3.]),
    ]) {
        assert_eq!(ops, &[sim_op(name).unwrap()]);
        assert_eq!(args, &expected);
    }
    let expected: [(u32, u32, &[f64]); 10] = [
        (0, 0, &vertices),
        (2, 0, &initial_step_io(1)),
        (2, 1, &descriptors),
        (2, 2, &roads),
        (3, 0, &sections),
        (3, 1, &frames),
        (3, 2, &gates),
        (3, 3, &edges),
        (1, 0, &values),
        (1, 1, &flags),
    ];
    for (write, (domain, kind, words)) in e.writes.iter().zip(expected) {
        assert_eq!(
            write,
            &(
                domain,
                kind,
                0,
                0,
                words.iter().map(|x| x.to_bits()).collect()
            )
        );
    }
    for fail in [
        "simulation_batch",
        "simulation_write",
        "race_lifecycle_create",
        "race_input_command",
        "race_lifecycle_command",
    ] {
        let mut failed = DeliveryProbe {
            fail,
            ..Default::default()
        };
        assert!(run(&mut failed).is_err());
        assert_eq!(
            failed.calls,
            e.calls[..=e.calls.iter().position(|name| *name == fail).unwrap()]
        );
    }
}

#[test]
fn preparation_retries_errors_and_reuses_only_success() {
    let cache = TrainingPreparation::default();
    assert!(prepared(&cache.summary, || Err("missing".into())).is_err());
    let first = prepared(&cache.summary, || Ok(Value::from(7))).unwrap();
    let next = prepared(&cache.summary, || panic!("rebuilt")).unwrap();
    assert!(std::ptr::eq(first, next));
    assert!(TrainingPreparation::default().summary.get().is_none());
}

use crate::host::engine::call_sim;
use openkart_race_engine::HeadlessRaceHost;
use openkart_resources::parameter_wiring::{
    FieldDisposition, BODY_PARAM_FIELD_COVERAGE, EXTRA_DRIVING_FIELD_COVERAGE,
};
use openkart_simulation::{simulate_driving_probe, DrivingProbe};

#[test]
fn ungraded_legacy_identity_uses_the_same_last_row_as_discovery() {
    let node = |id: &str| {
        json!({
            "name": "kart",
            "attributes": [
                {"name": "id", "value": id},
                {"name": "name", "value": "turtle1"}
            ],
            "children": []
        })
    };
    let roots = vec![
        std::sync::Arc::new(json!({"children": [node("26")]})),
        std::sync::Arc::new(json!({"children": [node("80")]})),
    ];
    let discovered = crate::discovery::merged_item_ids(&roots);
    let discovered_id = discovered
        .get(&(crate::AssetKind::Kart, "turtle1".to_owned()))
        .unwrap();
    let assembled = item_identity_from_tables(&roots, "kart", "turtle1")
        .unwrap()
        .unwrap();
    assert_eq!(discovered_id.first().unwrap(), "80");
    assert_eq!(assembled, (80, "turtle1".to_owned()));
}

#[derive(Clone, Copy)]
struct DrivingSensitivityCase {
    field: &'static str,
    baseline: f64,
    changed: f64,
    probe: DrivingProbe,
}

// These values describe one ordinary single-player kart. Each case changes
// one resource field and drives a fixed production-kernel scenario that
// reaches its consumer.
const DRIVING_SENSITIVITY_CASES: &[DrivingSensitivityCase] = &[
    DrivingSensitivityCase {
        field: "useExtendedAfterBooster",
        baseline: 0.,
        changed: 1.,
        probe: DrivingProbe::LandingRecovery,
    },
    DrivingSensitivityCase {
        field: "airFriction",
        baseline: 3.0,
        changed: 6.0,
        probe: DrivingProbe::Coast,
    },
    DrivingSensitivityCase {
        field: "autoChargeLowSpeed",
        baseline: 100.0,
        changed: 250.0,
        probe: DrivingProbe::DraftGate,
    },
    DrivingSensitivityCase {
        field: "backwardAccel",
        baseline: 1725.0,
        changed: 3000.0,
        probe: DrivingProbe::Reverse,
    },
    DrivingSensitivityCase {
        field: "boostAccelFactor",
        baseline: 1.4,
        changed: 2.0,
        probe: DrivingProbe::BoostAcceleration,
    },
    DrivingSensitivityCase {
        field: "boostAccelFactorOnlyItem",
        baseline: 1.5,
        changed: 1.8,
        probe: DrivingProbe::BoostAcceleration,
    },
    DrivingSensitivityCase {
        field: "chargeBoostBySpeed",
        baseline: 80.0,
        changed: 150.0,
        probe: DrivingProbe::SpeedGauge,
    },
    DrivingSensitivityCase {
        field: "chargeBoostBySpeedAdded",
        baseline: 20.0,
        changed: 50.0,
        probe: DrivingProbe::ChargedSpeedGauge,
    },
    DrivingSensitivityCase {
        field: "chargeInstAccelGaugeByBoost",
        baseline: 0.02,
        changed: 0.06,
        probe: DrivingProbe::InstantBoostCharge,
    },
    DrivingSensitivityCase {
        field: "chargeInstAccelGaugeByBoostAdded",
        baseline: 0.01,
        changed: 0.05,
        probe: DrivingProbe::ChargedInstantBoostCharge,
    },
    DrivingSensitivityCase {
        field: "chargeInstAccelGaugeByGrip",
        baseline: 0.02,
        changed: 0.1,
        probe: DrivingProbe::InstantGripCharge,
    },
    DrivingSensitivityCase {
        field: "chargeInstAccelGaugeByWall",
        baseline: 0.2,
        changed: 0.4,
        probe: DrivingProbe::InstantWallCharge,
    },
    DrivingSensitivityCase {
        field: "chargeInstAccelGaugeByWallAdded",
        baseline: 0.05,
        changed: 0.2,
        probe: DrivingProbe::ChargedInstantWallCharge,
    },
    DrivingSensitivityCase {
        field: "chargerSystemBoosterUseCount",
        baseline: 2.0,
        changed: 3.0,
        probe: DrivingProbe::ChargerUses,
    },
    DrivingSensitivityCase {
        field: "chargerSystemUseTime",
        baseline: 3000.0,
        changed: 1000.0,
        probe: DrivingProbe::ChargerDuration,
    },
    DrivingSensitivityCase {
        field: "cornerDrawFactor",
        baseline: 0.18,
        changed: 0.35,
        probe: DrivingProbe::Steering,
    },
    DrivingSensitivityCase {
        field: "draftTick",
        baseline: 2000.0,
        changed: 0.0,
        probe: DrivingProbe::DraftGate,
    },
    DrivingSensitivityCase {
        field: "dragFactor",
        baseline: 0.75,
        changed: 1.5,
        probe: DrivingProbe::Coast,
    },
    DrivingSensitivityCase {
        field: "driftBoostMulAccelFactor",
        baseline: 1.3,
        changed: 1.8,
        probe: DrivingProbe::DriftBoostAcceleration,
    },
    DrivingSensitivityCase {
        field: "driftBoostTick",
        baseline: 500.0,
        changed: 800.0,
        probe: DrivingProbe::DriftBoostWindow,
    },
    DrivingSensitivityCase {
        field: "driftEscapeForce",
        baseline: 2600.0,
        changed: 5000.0,
        probe: DrivingProbe::DriftEscapeForce,
    },
    DrivingSensitivityCase {
        field: "driftGaguePreservePercent",
        baseline: 0.5,
        changed: 1.0,
        probe: DrivingProbe::PreserveGauge,
    },
    DrivingSensitivityCase {
        field: "driftGaugeReset",
        baseline: 1.0,
        changed: 0.0,
        probe: DrivingProbe::PreserveGauge,
    },
    DrivingSensitivityCase {
        field: "driftGaugeFactor",
        baseline: 1.5,
        changed: 2.0,
        probe: DrivingProbe::ChargedDriftGauge,
    },
    DrivingSensitivityCase {
        field: "driftLeanFactor",
        baseline: 0.07,
        changed: 0.2,
        probe: DrivingProbe::ActiveDrift,
    },
    DrivingSensitivityCase {
        field: "driftMaxGauge",
        baseline: 4300.0,
        changed: 5000.0,
        probe: DrivingProbe::SpeedGauge,
    },
    DrivingSensitivityCase {
        field: "driftSlipFactor",
        baseline: 0.2,
        changed: 0.8,
        probe: DrivingProbe::ActiveDrift,
    },
    DrivingSensitivityCase {
        field: "driftTrigFactor",
        baseline: 0.2,
        changed: 0.5,
        probe: DrivingProbe::TriggerDrift,
    },
    DrivingSensitivityCase {
        field: "driftTrigTime",
        baseline: 0.2,
        changed: 0.5,
        probe: DrivingProbe::TriggerDrift,
    },
    DrivingSensitivityCase {
        field: "dualBoosterTickMax",
        baseline: 60.0,
        changed: 40.0,
        probe: DrivingProbe::DualClassifier,
    },
    DrivingSensitivityCase {
        field: "dualBoosterSetAuto",
        baseline: 0.0,
        changed: 1.0,
        probe: DrivingProbe::DualClassifier,
    },
    DrivingSensitivityCase {
        field: "dualBoosterTickMin",
        baseline: 40.0,
        changed: 50.0,
        probe: DrivingProbe::DualClassifier,
    },
    DrivingSensitivityCase {
        field: "dualMulAccelFactor",
        baseline: 1.1,
        changed: 1.6,
        probe: DrivingProbe::DualAcceleration,
    },
    DrivingSensitivityCase {
        field: "dualTransLowSpeed",
        baseline: 100.0,
        changed: 250.0,
        probe: DrivingProbe::DualClassifier,
    },
    DrivingSensitivityCase {
        field: "forwardAccel",
        baseline: 2150.0,
        changed: 3200.0,
        probe: DrivingProbe::Acceleration,
    },
    DrivingSensitivityCase {
        field: "frontGripFactor",
        baseline: 5.0,
        changed: 8.0,
        probe: DrivingProbe::ActiveDrift,
    },
    DrivingSensitivityCase {
        field: "gripBrake",
        baseline: 2070.0,
        changed: 3500.0,
        probe: DrivingProbe::GripBrake,
    },
    DrivingSensitivityCase {
        field: "instAccelFactor",
        baseline: 1.25,
        changed: 2.5,
        probe: DrivingProbe::InstantAcceleration,
    },
    DrivingSensitivityCase {
        field: "instAccelGaugeCooldownTime",
        baseline: 400.0,
        changed: 600.0,
        probe: DrivingProbe::InstantWallCharge,
    },
    DrivingSensitivityCase {
        field: "instAccelGaugeLength",
        baseline: 2500.0,
        changed: 3000.0,
        probe: DrivingProbe::InstantWallCharge,
    },
    DrivingSensitivityCase {
        field: "instAccelGaugeMinUsable",
        baseline: 750.0,
        changed: 600.0,
        probe: DrivingProbe::InstantAcceptance,
    },
    DrivingSensitivityCase {
        field: "instAccelGaugeMinVelBound",
        baseline: 200.0,
        changed: 400.0,
        probe: DrivingProbe::InstantWallCharge,
    },
    DrivingSensitivityCase {
        field: "instAccelGaugeMinVelLoss",
        baseline: 50.0,
        changed: 150.0,
        probe: DrivingProbe::InstantWallCharge,
    },
    DrivingSensitivityCase {
        field: "mass",
        baseline: 100.0,
        changed: 200.0,
        probe: DrivingProbe::Acceleration,
    },
    DrivingSensitivityCase {
        field: "maxSteerDeg",
        baseline: 10.0,
        changed: 20.0,
        probe: DrivingProbe::Steering,
    },
    DrivingSensitivityCase {
        field: "motorcycleType",
        baseline: 0.0,
        changed: 1.0,
        probe: DrivingProbe::Steering,
    },
    DrivingSensitivityCase {
        field: "normalBoosterTime",
        baseline: 3000.0,
        changed: 4000.0,
        probe: DrivingProbe::NormalBoost,
    },
    DrivingSensitivityCase {
        field: "teamBoosterTime",
        baseline: 3000.0,
        changed: 4000.0,
        probe: DrivingProbe::TeamBoost,
    },
    DrivingSensitivityCase {
        field: "rearGripFactor",
        baseline: 5.0,
        changed: 8.0,
        probe: DrivingProbe::ActiveDrift,
    },
    DrivingSensitivityCase {
        field: "slipBrake",
        baseline: 1415.0,
        changed: 3000.0,
        probe: DrivingProbe::SlipBrake,
    },
    DrivingSensitivityCase {
        field: "speedSlotCapacity",
        baseline: 2.0,
        changed: 3.0,
        probe: DrivingProbe::SlotCount,
    },
    DrivingSensitivityCase {
        field: "startBoosterTimeItem",
        baseline: 1000.0,
        changed: 1450.0,
        probe: DrivingProbe::StartBoost,
    },
    DrivingSensitivityCase {
        field: "startForwardAccelItem",
        baseline: 2150.0,
        changed: 3600.0,
        probe: DrivingProbe::StartBoost,
    },
    DrivingSensitivityCase {
        field: "startBoosterTimeSpeed",
        baseline: 1000.0,
        changed: 2000.0,
        probe: DrivingProbe::StartBoost,
    },
    DrivingSensitivityCase {
        field: "startForwardAccelSpeed",
        baseline: 2150.0,
        changed: 3000.0,
        probe: DrivingProbe::StartBoost,
    },
    DrivingSensitivityCase {
        field: "steerConstraint",
        baseline: 22.25,
        changed: 50.0,
        probe: DrivingProbe::Steering,
    },
    DrivingSensitivityCase {
        field: "steerLeanFactor",
        baseline: 0.01,
        changed: 0.1,
        probe: DrivingProbe::Steering,
    },
    DrivingSensitivityCase {
        field: "transAccelFactor",
        baseline: 1.5,
        changed: 2.2,
        probe: DrivingProbe::TransformAcceleration,
    },
    DrivingSensitivityCase {
        field: "useTransformBooster",
        baseline: 1.0,
        changed: 0.0,
        probe: DrivingProbe::TransformAcceleration,
    },
    DrivingSensitivityCase {
        field: "wallCollGaugeCooldownTime",
        baseline: 2000.0,
        changed: 0.0,
        probe: DrivingProbe::WallRefill,
    },
    DrivingSensitivityCase {
        field: "wallCollGaugeMaxVelLoss",
        baseline: 200.0,
        changed: 300.0,
        probe: DrivingProbe::WallRefill,
    },
    DrivingSensitivityCase {
        field: "wallCollGaugeMinVelBound",
        baseline: 200.0,
        changed: 400.0,
        probe: DrivingProbe::WallBoundRefill,
    },
    DrivingSensitivityCase {
        field: "wallCollGaugeMinVelLoss",
        baseline: 50.0,
        changed: 100.0,
        probe: DrivingProbe::WallRefill,
    },
];

const COLLISION_FOOTPRINT_SENSITIVITY_FIELDS: &[&str] = &["footprintExtent0", "footprintExtent1"];

// Host packet checks below pair with the renderer contact and slipstream probes.
const PEER_SENSITIVITY_FIELDS: &[&str] = &[
    "antiCollideBalance",
    "chargeAntiCollideBalance",
    "draftMulAccelFactor",
];

fn driving_sensitivity_spec() -> Value {
    serde_json::from_str(
        r#"{
            "airFriction": 3.0,
            "autoChargeLowSpeed": 100.0,
            "antiCollideBalance": 1.0,
            "backwardAccel": 1725.0,
            "boostAccelFactor": 1.4,
            "chargeAntiCollideBalance": 1.0,
            "chargeBoostBySpeed": 80.0,
            "chargeBoostBySpeedAdded": 20.0,
            "chargeInstAccelGaugeByBoost": 0.02,
            "chargeInstAccelGaugeByBoostAdded": 0.01,
            "chargeInstAccelGaugeByGrip": 0.02,
            "chargeInstAccelGaugeByWall": 0.2,
            "chargeInstAccelGaugeByWallAdded": 0.05,
            "chargerSystemBoosterUseCount": 2.0,
            "chargerSystemUseTime": 3000.0,
            "cornerDrawFactor": 0.18,
            "draftMulAccelFactor": 1.3,
            "draftTick": 2000.0,
            "dragFactor": 0.75,
            "driftBoostMulAccelFactor": 1.3,
            "driftBoostTick": 500.0,
            "driftEscapeForce": 2600.0,
            "driftGaguePreservePercent": 0.5,
            "driftGaugeReset": true,
            "driftGaugeFactor": 1.5,
            "driftLeanFactor": 0.07,
            "driftMaxGauge": 4300.0,
            "driftSlipFactor": 0.2,
            "driftTrigFactor": 0.2,
            "driftTrigTime": 0.2,
            "dualBoosterTickMax": 60.0,
            "dualBoosterTickMin": 40.0,
            "dualBoosterSetAuto": false,
            "dualMulAccelFactor": 1.1,
            "dualTransLowSpeed": 100.0,
            "forwardAccel": 2150.0,
            "frontGripFactor": 5.0,
            "gripBrake": 2070.0,
            "instAccelFactor": 1.25,
            "instAccelGaugeCooldownTime": 400.0,
            "instAccelGaugeLength": 2500.0,
            "instAccelGaugeMinUsable": 750.0,
            "instAccelGaugeMinVelBound": 200.0,
            "instAccelGaugeMinVelLoss": 50.0,
            "mass": 100.0,
            "maxSteerDeg": 10.0,
            "motorcycleType": 0.0,
            "normalBoosterTime": 3000.0,
            "rearGripFactor": 5.0,
            "slipBrake": 1415.0,
            "speedSlotCapacity": 2.0,
            "startBoosterTimeSpeed": 1000.0,
            "startForwardAccelSpeed": 2150.0,
            "steerConstraint": 22.25,
            "steerLeanFactor": 0.01,
            "transAccelFactor": 1.5,
            "useTransformBooster": 1.0,
            "wallCollGaugeCooldownTime": 2000.0,
            "wallCollGaugeMaxVelLoss": 200.0,
            "wallCollGaugeMinVelBound": 200.0,
            "wallCollGaugeMinVelLoss": 50.0
        }"#,
    )
    .expect("valid driving sensitivity fixture")
}

fn run_driving_sensitivity(spec: &Value, probe: DrivingProbe, items: bool) -> f64 {
    let parameters = KartRuntimeParameters::from_spec(spec);
    let auto_charge_low_speed = spec["autoChargeLowSpeed"]
        .as_f64()
        .expect("autoChargeLowSpeed input")
        .to_string();
    let drift_gauge_reset = spec["driftGaugeReset"]
        .as_bool()
        .or_else(|| spec["driftGaugeReset"].as_f64().map(|value| value != 0.0))
        .expect("driftGaugeReset input")
        .to_string();
    let presentation = parameters::apply(
        "vehiclePresentation",
        &json!({
            "parameters": {
                "body": {"attributes": [
                    {"name": "autoChargeLowSpeed", "value": auto_charge_low_speed},
                    {"name": "DriftGaugeReset", "value": drift_gauge_reset},
                ]},
            }
        }),
    )
    .expect("map vehicle presentation inputs");
    let mapped = parameters::apply(
        "kartMapping",
        &json!({
            "parameters": spec,
            "presentation": presentation,
            "engineGrade": 3.0,
            "drivingGrade": 3.0,
            "resourceVersion": "p3553",
        }),
    )
    .expect("map kart driving inputs");
    assert_eq!(
        mapped["autoChargeLowSpeed"], spec["autoChargeLowSpeed"],
        "vehicle-mapped autoChargeLowSpeed"
    );
    assert_eq!(
        mapped["driftGaugeReset"],
        json!(drift_gauge_reset == "true"),
        "vehicle-mapped driftGaugeReset"
    );
    let mut values = [0.0; 512];
    write_kart_driving_parameters(
        &mut values,
        parameters,
        items.then_some(ItemMode::Ordinary),
        &mapped,
    );
    write_kart_mapped_driving_parameters(
        &mut values,
        KartMappedDrivingParameters::from_mapped(&mapped),
    );
    simulate_driving_probe(&values, probe)
}

fn run_collision_footprint_sensitivity(spec: &Value) -> f64 {
    let parameters = CollisionFootprintParameters::from_spec(spec);
    let (footprint, _) =
        kart_bounds_footprint(Some([[-0.98, -1.7, -0.5], [0.98, 1.7, 0.5]]), parameters);
    let mut values = [0.0; 512];
    values[257] = footprint[0];
    values[258] = footprint[1];
    simulate_driving_probe(&values, DrivingProbe::CollisionBox)
}

#[test]
fn inactive_body_fields_do_not_change_driver_words_or_flags() {
    let fields = SpeedGrade::S1.baseline_json();
    let body = |attrs: Value, fields: &Value| {
        openkart_resources::body_spec::body_spec(&attrs, fields, false, false).unwrap()
    };
    let base = body(json!([]), &fields);
    for key in [
        "addDriftEscapeForce",
        "addSteerConstraint",
        "addTransAccelFactor",
    ] {
        let mut changed = fields.clone();
        changed[key] = 99.into();
        assert_eq!(body(json!([]), &changed), base, "{key}");
    }
    let project = |spec: &Value| {
        let mapped = parameters::apply(
            "kartMapping",
            &json!({
                "parameters": spec, "engineGrade": 9,
            }),
        )
        .unwrap();
        let (words, flags) = kart_configuration_words(
            spec,
            Some(ItemMode::Ordinary),
            &mapped,
            false,
            false,
            2,
            0.5,
            1.,
            0.,
            0.,
            0.,
        );
        (words.map(f64::to_bits), flags.map(f64::to_bits))
    };
    let expected = project(&base);
    for (name, field) in [
        ("SpecialSlotCapacity", Some("specialSlotCapacity")),
        ("SuperBoosterTime", Some("superBoosterTime")),
        ("BoosterAccelFactorItem", None),
        ("StartForwardAccelFactor", None),
    ] {
        let spec = body(json!([{"name":name,"value":"7"}]), &fields);
        if let Some(field) = field {
            assert_eq!(spec[field], 7.);
        } else {
            assert_eq!(spec, base);
        }
        assert_eq!(project(&spec), expected, "{name}");
    }
}

#[test]
fn equipment_mode_falls_back_to_channel_boost_for_missing_body_attribute() {
    for (attributes, speed, item) in [
        (json!([]), 1.494_f32, None),
        (
            json!([{"name": "BoostAccelFactorOnlyItem", "value": ""}]),
            1.494,
            None,
        ),
        (
            json!([{"name": "BoostAccelFactorOnlyItem", "value": "0"}]),
            1.494,
            Some(0.),
        ),
        (
            json!([{"name": "BoostAccelFactor", "value": "1.75"}]),
            1.744,
            None,
        ),
        (
            json!([{"name": "BoostAccelFactorOnlyItem", "value": "1.25"}]),
            1.494,
            Some(1.25_f32),
        ),
    ] {
        let resolved = parameters::apply_for_era(
                "staticDriverParameters",
                &json!({
                    "version": "cn", "speedType": 7, "engineGrade": 7,
                    "resourceVersion": "p3553", "p3563Launcher": true,
                    "parameters": {"body": {"name": "BodyParam", "attributes": attributes}},
                    "presentation": {"autoChargeLowSpeed": 0., "driftGaugeReset": false, "wheelPosition": 0.8}
                }),
                Era::Modern,
            ).unwrap();
        let spec = &resolved["spec"];
        assert_eq!(
            spec.get("boostAccelFactorOnlyItem").and_then(Value::as_f64),
            item.map(f64::from)
        );
        let item = item.unwrap_or(speed);
        for (mode, expected) in [
            (None, speed),
            (Some(ItemMode::Ordinary), item),
            (Some(ItemMode::CrossoverIndi), speed.max(item)),
        ] {
            let (words, _) = kart_configuration_words(
                spec,
                mode,
                &resolved["physicsParams"],
                false,
                false,
                2,
                0.5,
                1.,
                0.,
                0.,
                0.,
            );
            assert_eq!(words[269], f64::from(expected), "{mode:?} {attributes}");
        }
    }
}

#[test]
fn direct_team_boost_uses_the_final_single_precision_capacity() {
    for (spec, direct) in [
        (json!({}), false),
        (json!({"driftMaxGauge": 0.}), true),
        (json!({"driftMaxGauge": 0.99}), true),
        (json!({"driftMaxGauge": 1.}), true),
        (json!({"driftMaxGauge": 1.00000001}), true),
        (json!({"driftMaxGauge": 1.00000012}), false),
    ] {
        for team in [false, true] {
            let (words, _) = kart_configuration_words(
                &spec,
                None,
                &Value::Null,
                false,
                team,
                2,
                0.5,
                1.,
                0.,
                0.,
                0.,
            );
            assert_eq!(words[333], f64::from(team && direct), "{spec} team={team}");
        }
    }
}

#[test]
fn equipment_mode_selects_boost_without_changing_transform_or_sparse_rows() {
    let mut spec = json!({"boostAccelFactor": 1.75, "transAccelFactor": 1.9});
    let read = |spec: &Value, items| {
        let mut words = [0.; 512];
        write_kart_driving_parameters(
            &mut words,
            KartRuntimeParameters::from_spec(spec),
            items,
            &Value::Null,
        );
        assert_eq!(words[268], 1.9);
        words[269]
    };
    assert_eq!(read(&spec, Some(ItemMode::Ordinary)), 1.75);
    spec["boostAccelFactorOnlyItem"] = json!("1.2");
    assert_eq!(read(&spec, Some(ItemMode::Ordinary)), 1.75);
    for factor in [1.5, 1.8] {
        spec["boostAccelFactorOnlyItem"] = json!(factor);
        assert_eq!(read(&spec, Some(ItemMode::Ordinary)), factor);
        assert_eq!(read(&spec, None), 1.75);
        assert_eq!(read(&spec, Some(ItemMode::CrossoverIndi)), factor.max(1.75));
        assert_eq!(read(&spec, Some(ItemMode::DeathMatchTeam)), 1.75);
    }
}

#[test]
fn every_connected_body_field_has_a_sensitive_headless_scenario() {
    for field in BODY_PARAM_FIELD_COVERAGE {
        if field.disposition == FieldDisposition::Parsed {
            assert!(
                DRIVING_SENSITIVITY_CASES
                    .iter()
                    .any(|case| case.field == field.name)
                    || PEER_SENSITIVITY_FIELDS.contains(&field.name),
                "connected original field {} has no sensitivity scenario",
                field.name
            );
        }
    }
    for field in EXTRA_DRIVING_FIELD_COVERAGE {
        if field.disposition == FieldDisposition::Parsed {
            assert!(
                DRIVING_SENSITIVITY_CASES
                    .iter()
                    .any(|case| case.field == field.name)
                    || COLLISION_FOOTPRINT_SENSITIVITY_FIELDS.contains(&field.name),
                "connected external field {} has no sensitivity scenario",
                field.name
            );
        }
    }

    let base = driving_sensitivity_spec();
    for case in DRIVING_SENSITIVITY_CASES {
        let mut before_spec = base.clone();
        before_spec[case.field] = json!(case.baseline);
        let items = matches!(
            case.field,
            "startBoosterTimeItem" | "startForwardAccelItem" | "boostAccelFactorOnlyItem"
        );
        let before = run_driving_sensitivity(&before_spec, case.probe, items);

        let mut changed_spec = before_spec;
        changed_spec[case.field] = json!(case.changed);
        let after = run_driving_sensitivity(&changed_spec, case.probe, items);
        assert!(
            before.is_finite() && after.is_finite(),
            "{} produced a non-finite result",
            case.field
        );
        assert_ne!(
            before, after,
            "{} is insensitive in {:?}: {before} -> {after}",
            case.field, case.probe
        );
    }
}

#[test]
fn authored_collision_extents_change_the_fixed_collision_box() {
    for name in COLLISION_FOOTPRINT_SENSITIVITY_FIELDS {
        assert!(EXTRA_DRIVING_FIELD_COVERAGE
            .iter()
            .any(|field| { field.name == *name && field.disposition == FieldDisposition::Parsed }));
    }
    let mut base = json!({ "footprintExtent0": 0.42, "footprintExtent1": 1.1 });
    let before_width = run_collision_footprint_sensitivity(&base);
    for (field, changed) in [("footprintExtent0", 0.6), ("footprintExtent1", 1.4)] {
        base[field] = json!(changed);
        let after = run_collision_footprint_sensitivity(&base);
        assert_ne!(
            before_width, after,
            "{field} did not change collision geometry"
        );
        base[field] = if field == "footprintExtent0" {
            json!(0.42)
        } else {
            json!(1.1)
        };
    }
}

#[test]
fn hit_recovery_uses_the_receiving_kart_for_each_item_mode() {
    use openkart_rules::race_items::recovery::landing_boost;
    for team in [false, true] {
        for (grade, extended, more, mine, special, infected) in [
            (3, 1, 0, true, true, true),
            (5, 0, 0, false, false, false),
            (5, 1, 0, true, true, true),
            (5, 0, 1, false, false, false),
            (5, 1, 1, true, true, true),
            (7, 1, 0, true, false, true),
            (9, 0, 0, false, false, false),
            (9, 1, 0, true, false, false),
            (9, 0, 1, true, true, true),
        ] {
            let spec = json!({"mass":100., "useTransformBooster":0., "motorcycleType":0.,
                    "useExtendedAfterBooster":extended,"useExtendedAfterBoosterMore":more});
            let mapped = parameters::apply_for_era("kartMapping", &json!({
                    "parameters":spec, "engineGrade":grade, "drivingGrade":grade,
                    "presentation":{"autoChargeLowSpeed":0., "driftGaugeReset":false, "wheelPosition":0.8},
                }), Era::Peak).unwrap();
            let (words, _) = kart_configuration_words(
                &spec,
                Some(ItemMode::Ordinary),
                &mapped,
                false,
                team,
                2,
                0.5,
                1.,
                0.,
                0.,
                0.,
            );
            for (id, expected) in [
                (37, mine),
                (13, special),
                (27, infected),
                (34, special),
                (7, true),
            ] {
                let (_, grades) = landing_boost(id, (id != 27).then_some(0)).unwrap();
                assert_eq!(
                    grades.accepts(&words),
                    expected,
                    "grade={grade} team={team} item={id} extended={extended} more={more}"
                );
            }
        }
    }
}

#[test]
fn map_recovery_extension_requires_a_vehicle_switch() {
    for (spec, expected) in [
        (json!({}), 0.),
        (
            json!({"useExtendedAfterBooster":0, "useExtendedAfterBoosterMore":false}),
            0.,
        ),
        (json!({"useExtendedAfterBooster":1}), 1.),
        (json!({"useExtendedAfterBoosterMore":true}), 2.),
        (
            json!({"useExtendedAfterBooster":1,"useExtendedAfterBoosterMore":1}),
            2.,
        ),
    ] {
        let mut values = [0.; 512];
        write_kart_driving_parameters(
            &mut values,
            KartRuntimeParameters::from_spec(&spec),
            None,
            &Value::Null,
        );
        assert_eq!(
            values[openkart_simulation::race_driver::EXTENDED_RECOVERY],
            expected
        );
    }
}

#[test]
fn per_kart_host_binds_peer_parameters_and_neutral_defaults() {
    for field in PEER_SENSITIVITY_FIELDS {
        assert!(BODY_PARAM_FIELD_COVERAGE.iter().any(|entry| {
            entry.name == *field && entry.disposition == FieldDisposition::Parsed
        }));
    }
    let mut values = [0.; 512];
    let parameters = |values: &[f64]| {
        peer_driving::Parameters::decode(
            &values[peer_driving::CONFIG_OFFSET..][..peer_driving::CONFIG_LEN],
        )
        .unwrap()
    };
    let spec = json!({
        "mass": 100.,
        "useTransformBooster": 0.,
        "motorcycleType": 0.,
        "antiCollideBalance": f32_round(0.9),
        "chargeAntiCollideBalance": f32_round(0.8),
        "draftMulAccelFactor": f32_round(1.15),
        "draftTick": 2000.,
    });
    let mapping = |engine| {
        parameters::apply(
            "kartMapping",
            &json!({"parameters":spec,"engineGrade":engine,"resourceVersion":"p2626"}),
        )
        .unwrap()
    };
    let bind = |values: &mut [f64; 512], spec: &Value, mapped: &Value| {
        write_kart_driving_parameters(values, KartRuntimeParameters::from_spec(spec), None, mapped);
        write_kart_mapped_driving_parameters(
            values,
            KartMappedDrivingParameters::from_mapped(mapped),
        );
    };
    bind(&mut values, &spec, &mapping(6));
    let configured = parameters(&values);
    assert_eq!(configured.ordinary_balance, f32_round(0.9));
    assert_eq!(configured.charger_balance, f32_round(0.8));
    assert_eq!(configured.draft_multiplier, f32_round(1.15));
    assert_eq!(values[peer_driving::DRAFT_TICK], 2000.);
    assert_eq!(values[peer_driving::DRAFT_SCALE], 1.);

    bind(&mut values, &spec, &mapping(5));
    assert_eq!(parameters(&values).draft_multiplier, 1.);
    bind(&mut values, &json!({}), &json!({}));
    let defaults = parameters(&values);
    assert_eq!(defaults.ordinary_balance, 1.);
    assert_eq!(defaults.charger_balance, 1.);
    assert_eq!(defaults.draft_multiplier, 1.);
    assert_eq!(values[peer_driving::DRAFT_TICK], 0.);
}

#[test]
fn initial_step_io_matches_reference_indices() {
    let io = initial_step_io(2997);
    assert_eq!(io[14], -1.0);
    assert_eq!(io[15], -1.0);
    assert_eq!(io[16], -1.0);
    assert_eq!(io[32], 0.0);
    assert_eq!(io[40], 2997.0);
    assert_eq!(io[41], 0.0);
    assert_eq!(io[43], -1.0);
    for (index, value) in io.iter().enumerate() {
        if ![14, 15, 16, 40, 43].contains(&index) {
            assert_eq!(*value, 0.0, "word {index}");
        }
    }
}

#[test]
fn deferred_movable_roads_require_supported_transform_lineage() {
    let collision = |path| {
        json!({
            "summary": {"deferredTriangles": [{"descriptor": 0, "mesh": 1}]},
            "declarations": [{
                "road": {
                    "name": "road",
                    "text": "",
                    "children": [],
                    "attributes": [
                        {"name": "surface", "value": "BSroad"},
                        {"name": "movable", "value": "true"}
                    ]
                }
            }],
            "nodes": [
                {"index": 0, "parent": null, "name": "placement", "className": "Relement", "prs": true, "visibility": false, "path": false},
                {"index": 1, "parent": 0, "name": "mesh", "className": "ReTriList", "prs": false, "visibility": false, "path": path}
            ]
        })
    };
    assert!(validate_deferred_road_bindings(&collision(false)).is_ok());
    assert!(validate_deferred_road_bindings(&collision(true))
        .unwrap_err()
        .contains("unsupported visibility/path controller"));
}

#[test]
fn simulation_buffer_2_0_reads_back_reference_step_defaults() {
    let mut host = HeadlessRaceHost::new();
    let session = host.simulation_begin().expect("simulation begin");
    call_sim(&mut host, session, "configure", &[1.0, 256.0]).expect("configure");
    host.simulation_write(session, 0, 0, 0, 0, &[0.0; 12])
        .expect("triangle upload");
    call_sim(&mut host, session, "seal", &[]).expect("seal");
    call_sim(&mut host, session, "simulation_configure", &[1.0, 1.0, 0.0])
        .expect("simulation configure");
    let io = initial_step_io(1);
    host.simulation_write(session, 2, 0, 0, 0, &io)
        .expect("step io upload");
    let read = host
        .simulation_read(session, 2, 0, 0, 0, 64)
        .expect("step io readback");
    assert_eq!(read.len(), 64);
    assert_eq!(read[14], -1.0);
    assert_eq!(read[15], -1.0);
    assert_eq!(read[16], -1.0);
    assert_eq!(read[32], 0.0);
    assert_eq!(read[40], 1.0);
    assert_eq!(read[41], 0.0);
    assert_eq!(read[43], -1.0);
    assert_eq!(&read[..14], &[0.0; 14]);
    assert_eq!(&read[17..32], &[0.0; 15]);
    assert_eq!(&read[33..40], &[0.0; 7]);
    assert_eq!(read[42], 0.0);
    assert_eq!(&read[44..], &[0.0; 20]);
    host.simulation_end(session).expect("simulation end");
}
#[test]
fn footprint_fallback_and_nonzero_extent_overrides_are_golden() {
    // Model bounds are a 1.96 m wide by 3.4 m long kart footprint; the
    // width clamps to 0.98 exactly as the reference projection.
    let bounds = Some([[-0.98, -1.7, -0.5], [0.98, 1.7, 0.5]]);
    let (fallback, height) = footprint_from_bounds(bounds, 0.0, 0.0);
    assert_eq!(fallback, [0.98_f32 as f64, 1.7_f32 as f64]);
    assert_eq!(height, 1.0);
    // Nonzero footprintExtent0/1 values override the model bounds; width
    // still clamps to 0.98 while length keeps the authored extent.
    let (override_x, height) = footprint_from_bounds(bounds, 0.42, 1.9);
    assert_eq!(override_x, [0.42_f32 as f64, 1.9_f32 as f64]);
    assert_eq!(height, 1.0);
    let (clamped, _) = footprint_from_bounds(bounds, 1.5, 1.25);
    assert_eq!(clamped, [0.98_f32 as f64, 1.25_f32 as f64]);
    assert_eq!(footprint_from_bounds(None, 0., 0.), ([0.7, 1.4], 1.));
    let original = openkart_resources::static_tables::p3563_footprint::extents(1636);
    assert_eq!(original, [0.7504_f32, 0.9518_f32]);
    assert_eq!(
        footprint_from_bounds(None, f64::from(original[0]), f64::from(original[1])),
        (original.map(f64::from), 1.0)
    );
    assert_eq!(
        openkart_resources::static_tables::p3563_footprint::extents(1639),
        [0.; 2]
    );
}

#[test]
fn rail_words_preserve_the_record_and_registry_default_units() {
    let row = |attrs: &[(&str, &str)]| {
        let attributes = std::iter::once(("id", "a"))
            .chain(attrs.iter().copied())
            .map(|(name, value)| json!({"name":name,"value":value}))
            .collect::<Vec<_>>();
        json!({"name":"rail","attributes":attributes})
    };
    let (lo, hi) = (50_f32 / 3.6, 300_f32 / 3.6);
    for (attrs, expected) in [
        (
            vec![("minVelocity", "36"), ("maxVelocity", "360")],
            [10., 100.],
        ),
        (vec![("minVelocity", "0")], [0., hi / 3.6]),
        (
            vec![("maxVelocity", "180"), ("maxVelocity", "0")],
            [lo / 3.6, 50.],
        ),
        (
            vec![("minVelocity", "bad"), ("maxVelocity", " ")],
            [lo / 3.6, hi / 3.6],
        ),
    ] {
        let config = Some(
            track_config::run(
                "rail",
                &json!({"root":{"name":"railList","children":[row(&attrs),row(&[])]}}),
            )
            .unwrap(),
        );
        assert_eq!(
            rail_row(&config, "a").unwrap(),
            [f64::from(expected[0]), f64::from(expected[1]), 1., 0.5]
        );
        assert_eq!(
            rail_row(&config, "b").unwrap(),
            [f64::from(lo), f64::from(hi), 1., 0.5]
        );
    }
    assert!(rail_row(&None, "a").is_err());
}
#[test]
fn rail_row_falls_back_to_default_config_and_rejects_missing_registry() {
    let config = json!({
        "records": [{
            "id": "rail-a",
            "minVelocity": 20.0,
            "maxVelocity": 80.0,
            "accelFactor": 1.0,
            "gravityFactor": 0.5
        }],
        "defaultConfig": {
            "minVelocity": 13.888889,
            "maxVelocity": 83.333336,
            "accelFactor": 1.0,
            "gravityFactor": 0.5
        }
    });
    assert_eq!(
        rail_row(&Some(config.clone()), "rail-a").unwrap(),
        [20.0, 80.0, 1.0, 0.5]
    );
    // Unknown rail IDs fall back to the parsed rail table's defaultConfig
    // (reference `selectRailConfig`).
    assert_eq!(
        rail_row(&Some(config), "donarispeed").unwrap(),
        [13.888889, 83.333336, 1.0, 0.5]
    );
    assert!(rail_row(&None, "rail-a").is_err());
    let missing_default = json!({"records": []});
    assert!(rail_row(&Some(missing_default), "donarispeed").is_err());
}

#[test]
fn frozen_z7_vehicle_identities_restore_ht_plus_and_sr_driving_behavior() {
    assert_eq!(
        kart_driving_identity("p3553", Some(433), Some("mantis2"), 3.0).unwrap(),
        KartDrivingIdentity {
            driving_grade: 5.0,
            input_profile: None
        },
    );
    assert_eq!(
        kart_driving_identity("p3553", Some(447), Some("patrolBoat"), 3.0).unwrap(),
        KartDrivingIdentity {
            driving_grade: 5.0,
            input_profile: None
        },
    );
    assert_eq!(
        kart_driving_identity("p3553", Some(416), Some("jewelKart1"), 3.0).unwrap(),
        KartDrivingIdentity {
            driving_grade: 3.0,
            input_profile: Some("default")
        },
    );
    assert_eq!(
        kart_driving_identity("p3553", Some(1234), Some("jewelKart1R"), 3.0).unwrap(),
        KartDrivingIdentity {
            driving_grade: 3.0,
            input_profile: Some("default")
        },
    );
    assert!(kart_driving_identity("p3553", Some(433), Some("wrongModel"), 3.0).is_err());
    assert!(kart_driving_identity("p3553", Some(447), Some("patrolBoat"), 2.0).is_err());
    assert_eq!(
        kart_driving_identity("p2626", Some(433), Some("mantis2"), 3.0)
            .unwrap()
            .driving_grade,
        3.0,
    );
}

#[test]
fn legacy_stock_selection_matches_time_attack_grade_channels() {
    let select = |layout, grade, input_profile| {
        stock_era(
            Era::Peak,
            layout,
            &KartDrivingIdentity {
                driving_grade: grade,
                input_profile,
            },
        )
        .unwrap()
    };
    assert_eq!(select("p872", 1., None), Era::Origin);
    assert_eq!(select("p2626", 3., None), Era::Dual);
    assert_eq!(select("p3553", 5., None), Era::Wide);
    assert_eq!(select("p3553", 3., None), Era::Classic);
    assert_eq!(select("p3553", 3., Some("default")), Era::Modern);
    for era in Era::ALL
        .into_iter()
        .filter(|era| !matches!(era, Era::Auto | Era::Peak))
    {
        assert_eq!(
            stock_era(
                era,
                "p3553",
                &KartDrivingIdentity {
                    driving_grade: 3.,
                    input_profile: None
                }
            )
            .unwrap(),
            era
        );
    }
    assert_eq!(
        legacy_time_attack_selector(Era::Origin, SpeedGrade::Beginner),
        Some(1)
    );
    assert_eq!(
        legacy_time_attack_selector(Era::Origin, SpeedGrade::L1),
        Some(4)
    );
    assert_eq!(
        legacy_time_attack_selector(Era::Wide, SpeedGrade::S1),
        Some(0)
    );
    assert_eq!(
        legacy_time_attack_selector(Era::Wide, SpeedGrade::S3),
        Some(2)
    );
    assert_eq!(
        legacy_time_attack_selector(Era::Wide, SpeedGrade::Infinite),
        None
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_movable_cube_scene_transforms() -> Result<(), String> {
    check_cube_scenes(false)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_cube_scene_clock_survives_seeks_and_reinstallation() -> Result<(), String> {
    check_cube_scenes(true)
}

fn check_cube_scenes(check_clock: bool) -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let mut host = HeadlessRaceHost::new();
    // Probe scene capability independently of the room admission decision.
    let mut sampled = 0;
    let mut nonfinite = 0;
    for id in [
        "abyss_I01",
        "abyss_I03",
        "factory_I03",
        "factory_I06",
        "fengshen_I03",
        "fengshen_I04",
        "fengshen_I05",
        "god_I02",
        "ice_I10",
        "nemo_I01",
        "olympos_I02",
        "olympos_S02",
        "tomb_I08",
    ] {
        let read = client.read_track(id)?;
        let graph = std::sync::Arc::new(openkart_resources::parse_track(&read.bytes)?);
        let course = graph.root_course().ok_or("missing course")?;
        let mut roots = vec![];
        let mut finite = HashSet::new();
        let mut descriptors = vec![];
        for p in course.placement_ids() {
            if track_admission::run_graph(&graph, "admissionMovableType", &json!({"objectId":p}))?
                != "itemCube"
            {
                continue;
            }
            if graph.object(p).ok_or("missing placement")?["kind"] == "ToItemCube" {
                continue;
            }
            let (root, _) = graph
                .authored_movable_pose(p)
                .ok_or("missing authored cube pose")?;
            let node = graph.track_node_view(root).ok_or("missing root")?;
            let controller = node.slot(1).ok_or("missing controller")?;
            assert_eq!(
                graph
                    .object(controller)
                    .ok_or("missing controller object")?["kind"],
                "prs"
            );
            // A controller alone doesn't imply that its source has a usable position.
            if node.transform().translation.iter().all(|v| v.is_finite()) {
                finite.insert(root);
            } else {
                nonfinite += 1;
            }
            roots.push(root);
            descriptors.push(json!({"renderRootObjectId":root,"placementObjectId":p}));
        }
        for mode in ["item-individual", "item-team"] {
            let f = track_admission::runtime_features_for_track(&graph, mode, id)?;
            assert_eq!(f["itemCubes"], track_admission::story_cubes(&graph)?.len());
            let records = f["admissionLedger"]["records"]
                .as_array()
                .ok_or("missing ledger")?;
            let blocked = records
                .iter()
                .filter(|r| {
                    r["occurrence"]["detail"] == "itemCube"
                        && r["decision"] == "block"
                        && r["reason"] == "cube-mode-unclosed"
                })
                .count();
            assert_eq!(blocked, roots.len(), "{id} {mode}");
        }
        if roots.is_empty() {
            assert_eq!(id, "factory_I06");
            continue;
        }
        // Only supply the isolated roots to the scene loader. No room is started.

        let features = json!({"sceneObjectId":course.scene_id(),"dummyVisualRoots":descriptors});
        if check_clock {
            let mut reference = HashMap::new();
            let tick = crate::TICK_MS;
            let mut changed = HashSet::new();
            // Compare dense stepping to sparse seeks and a fresh scene. This
            // exercises the room packet format, not a network checkpoint.
            for retry in [false, true] {
                let session = host.simulation_begin().map_err(|e| e.to_string())?;
                let (scene, count, nodes, _variant) = install_authored_track_scene(
                    &mut host,
                    session,
                    &graph,
                    read.bytes.len(),
                    &features,
                    &[],
                    [0.; 3],
                    &TrackWarnings::default(),
                )?;
                let mut times: Vec<_> = if retry {
                    vec![0, 1, 7, 31, 32]
                } else {
                    (0..=32).collect()
                };
                times.extend([128, 256, 469, 32, 7, 0, 256]);
                for step in times {
                    let ms = f64::from(step * tick);
                    if retry {
                        let packet =
                            crate::host::session::track_scene_packet(count, ms, [ms, 0., 0.]);
                        host.simulation_scene_resource(session, scene, 8, &packet)
                            .map_err(|e| e.to_string())?;
                    } else {
                        step_scene_at(&mut host, session, scene, count, ms, [0.; 3])?;
                    }
                    let mut cache = HashMap::new();
                    for &root in &finite {
                        let m = read_scene_client_matrix(
                            &mut host,
                            session,
                            scene,
                            count,
                            nodes[&root],
                            &mut cache,
                        )?;
                        let point = dynamic_point([0.; 3], &m);
                        assert!(point.iter().all(|x| x.is_finite()));
                        if retry || reference.contains_key(&(root, step)) {
                            assert_eq!(
                                point,
                                reference[&(root, step)],
                                "{id} root={root} step={step} retry={retry}"
                            );
                        } else {
                            reference.insert((root, step), point);
                        }
                        if point != reference[&(root, 0)] {
                            changed.insert(root);
                        }
                    }
                }
                host.simulation_end(session).map_err(|e| e.to_string())?;
            }
            assert_eq!(changed, finite, "{id}");
            sampled += changed.len();
            continue;
        }
        let session = host.simulation_begin().map_err(|e| e.to_string())?;
        let (scene, count, nodes, _variant) = install_authored_track_scene(
            &mut host,
            session,
            &graph,
            read.bytes.len(),
            &features,
            &[],
            [0.; 3],
            &TrackWarnings::default(),
        )?;
        let mut first = HashMap::new();
        let mut moved = HashSet::new();
        for t in [0., 250., 500., 1000., 2000., 3750., 7500.] {
            step_scene_at(&mut host, session, scene, count, t, [0.; 3])?;
            let mut cache = HashMap::new();
            for root in &roots {
                let m = read_scene_client_matrix(
                    &mut host,
                    session,
                    scene,
                    count,
                    nodes[root],
                    &mut cache,
                )?;
                let point = dynamic_point([0.; 3], &m);
                if !finite.contains(root) {
                    eprintln!("{id} non-finite source root={root} time={t} position={point:?}");
                    continue;
                }
                assert!(point.iter().all(|v| v.is_finite()), "{id} {root} {t}");
                if *first.entry(*root).or_insert(point) != point {
                    moved.insert(*root);
                }
            }
        }
        assert_eq!(moved, finite, "{id}");
        sampled += moved.len();
        host.simulation_end(session).map_err(|e| e.to_string())?;
    }
    assert_eq!((sampled, nonfinite), (88, 6));
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn legacy_lamp_and_boost_share_one_support_part_across_retry() -> Result<(), String> {
    use crate::{
        action, EquipmentItem, InputEdge, PreparedRace, RaceEquipmentSelection, RaceMode,
        RaceOptions, Region,
    };
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut samples = Vec::new();
    for support in [None, Some(13), Some(6), None] {
        let mut gear = RaceEquipmentSelection {
            kart_item_id: Some(232),
            ..Default::default()
        };
        if let Some(id) = support {
            gear.plant_parts
                .get_or_insert_with(Default::default)
                .booster = Some(EquipmentItem::Id(id));
        }
        let mut race = PreparedRace::load_with_equipment(
            data.as_ref(),
            "village_R01",
            "practiceR4",
            "bazzi",
            RaceOptions {
                mode: RaceMode::SpeedSolo,
                ..RaceOptions::new(1)
            },
            Region::Cn,
            Some(gear),
        )?;
        let mut session = race.session()?;
        session.begin()?;
        let mut expiry = Vec::new();
        for retry in [false, true] {
            if retry {
                session.restart(0.)?;
            }
            for t in (0..=3200).step_by(20) {
                let press = (t == 200).then_some(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
                session.advance(f64::from(t), press.as_slice())?;
            }
            let maximum = session
                .engine
                .simulation_read(session.session, 1, 0, 0, 292, 1)
                .unwrap();
            session
                .engine
                .simulation_write(session.session, 1, 0, 0, 35, &maximum)
                .unwrap();
            assert_eq!(session.advance(3220., &[])?.slots[0], 6.);
            assert_eq!(
                session
                    .advance(
                        3240.,
                        &[InputEdge {
                            action: action::BOOST,
                            down: true
                        }]
                    )?
                    .booster_state,
                3
            );
            for t in (3260..=7000).step_by(20) {
                if session.advance(f64::from(t), &[])?.booster_state != 3 {
                    expiry.push(t);
                    break;
                }
            }
        }
        assert_eq!(expiry.len(), 2);
        assert_eq!(expiry[0], expiry[1]);
        session.try_end()?;
        race.0.gameplay_digests()?;
        let display = peer_kart(&mut race.0)?.presentation;
        let lamp = display["tailLampColorSource"].clone();
        if support.is_some() {
            assert!(lamp.is_string());
            assert_eq!(display["teamTailLampColorSource"], lamp);
            assert_eq!(display["shortTrailTailLampColorSource"], lamp);
        }
        samples.push((lamp, expiry[0]));
    }
    assert_eq!(samples[0], samples[3]);
    assert_ne!(samples[1].0, samples[2].0);
    assert_ne!(samples[0].0, samples[2].0);
    assert_eq!(samples[0].1, samples[1].1);
    assert_eq!(samples[2].1 - samples[0].1, 60);
    Ok(())
}
