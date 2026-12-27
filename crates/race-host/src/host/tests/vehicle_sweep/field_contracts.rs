//! Synthetic inputs exercise the resource boundary without a client installation.
use crate::host::race_equipment::enchant_socket_count;
use openkart_resources::{parameters, vehicle};
use openkart_rules::race_items::ItemParameters;
use serde_json::{json, Value};

fn attr(name: &str, value: &str) -> Value {
    json!({"name": name, "value": value})
}

fn driver(body: Value) -> Value {
    parameters::apply(
        "staticDriverParameters",
        &json!({
            "parameters":{"body":body}, "version":"cn", "speedType":7,
            "engineGrade":9, "p3563Launcher":true
        }),
    )
    .unwrap()
}

fn body(attrs: Vec<Value>) -> Value {
    json!({"name":"BodyParam","attributes":attrs})
}

#[test]
fn constructor_empty_body_and_explicit_zero_are_distinct() {
    let absent = driver(json!({"attributes":[]}));
    let empty = driver(body(vec![]));
    let zero = driver(body(vec![
        attr("StartBoosterTimeSpeed", "0"),
        attr("StartForwardAccelFactorSpeed", "0"),
        attr("BoostAccelFactorOnlyItem", "0"),
        attr("ItemSlotCapacity", "0"),
        attr("NormalBoosterTime", "0"),
        attr("instAccelGaugeLength", "2.5"),
        attr("instAccelGaugeMinUsable", "0"),
    ]));
    for (row, speed, normal, forward, capacity) in [
        (&absent, 1500., 2900., 2304., 2.),
        (&empty, 1000., 3000., 2150., 2.),
        (&zero, 0., 3000., 2150., 0.),
    ] {
        let spec = &row["spec"];
        assert_eq!(spec["startBoosterTimeSpeed"], speed);
        assert_eq!(spec["normalBoosterTime"], normal);
        assert_eq!(spec["forwardAccel"], forward);
        assert_eq!(spec["itemSlotCapacity"], capacity);
    }
    assert!(empty["spec"]["boostAccelFactorOnlyItem"].is_null());
    assert_eq!(zero["spec"]["boostAccelFactorOnlyItem"], 0.);
    assert_eq!(zero["spec"]["startForwardAccelSpeed"], 2150.);
    assert_eq!(zero["spec"]["instAccelGaugeMinUsable"], 0.);
    let length = driver(body(vec![attr("instAccelGaugeLength", "2.5")]));
    assert_eq!(length["spec"]["instAccelGaugeLength"], 2500.);
    assert_eq!(length["spec"]["instAccelGaugeMinUsable"], 2.5);
}

#[test]
fn item_inventory_and_start_do_not_alias_speed_or_special_slots() {
    for capacity in [0, 1, 2, 3, 4] {
        let row = driver(body(vec![
            attr("ItemSlotCapacity", &capacity.to_string()),
            attr("SpecialSlotCapacity", "7"),
            attr("SpeedSlotCapacity", "2"),
            attr("BoosterAccelFactorItem", "9"),
            attr("StartBoosterTime", "1200"),
            attr("StartBoosterTimeItem", "850"),
            attr("StartForwardAccelFactorItem", "2"),
            attr("StartForwardAccelFactorSpeed", "0"),
        ]));
        let spec = &row["spec"];
        assert!(spec["boostAccelFactorOnlyItem"].is_null());
        assert_eq!(spec["specialSlotCapacity"], 7.);
        assert_eq!(spec["speedSlotCapacity"], 2.);
        assert_eq!(spec["startBoosterTimeSpeed"], 1000.);
        assert_eq!(spec["startBoosterTimeItem"], 850.);
        assert_eq!(spec["startForwardAccelItem"], f64::from(4064.8_f32));
        assert_eq!(spec["startForwardAccelSpeed"], 2150.);
        let item = ItemParameters::new(
            spec["itemSlotCapacity"].as_f64().unwrap(),
            spec["itemBoosterTime"].as_f64().unwrap(),
            spec["animalBoosterTime"].as_f64().unwrap(),
        );
        if (1..=3).contains(&capacity) {
            assert_eq!(item.unwrap().capacity, capacity);
        } else {
            assert!(item.is_err());
        }
    }
}

#[test]
fn garage_locks_are_in_spec_order_and_sockets_are_separate() {
    for (slot, name) in [
        "PartsEngineLock",
        "PartsWheelLock",
        "PartsSteeringLock",
        "PartsBoosterLock",
        "PartsCoatingLock",
        "PartsTailLampLock",
        "PartsBoosterEffectLock",
    ]
    .into_iter()
    .enumerate()
    {
        let row = driver(body(vec![attr(name, "true")]));
        let spec = &row["spec"];
        for i in 0..6 {
            assert_eq!(spec["partsLocks"][i], f64::from(i == slot), "{name}");
        }
        assert_eq!(
            spec["partsBoosterEffectLock"],
            f64::from(slot == 6),
            "{name}"
        );
    }
    for key in [
        "defaultEngineType",
        "defaultHandleType",
        "defaultWheelType",
        "defaultBoosterType",
        "defaultExceedType",
    ] {
        assert_eq!(driver(body(vec![attr(key, "3")]))["spec"][key], 3., "{key}");
    }
    for (value, count) in [(None, 3), (Some("0"), 3), (Some("2"), 2), (Some("3"), 3)] {
        assert_eq!(enchant_socket_count(value).unwrap(), count);
    }
    assert!(enchant_socket_count(Some("1")).is_err());
}

#[test]
fn dynamic_keys_stay_on_their_own_node_and_index() {
    let mut attrs = vec![
        attr("BoosterType", "base"),
        attr("TailLampColor", "main"),
        attr("TailLampSize", "1"),
    ];
    for (i, name) in [
        "Port0",
        "Port1",
        "FirePort0",
        "FirePort1",
        "FirePort2",
        "FirePort3",
        "FirePort4",
        "FirePort5",
        "ExtWheel0",
        "ExtWheel1",
        "ExtSteer0",
        "ExtSteer1",
        "Lamp0",
        "Lamp1",
    ]
    .iter()
    .enumerate()
    {
        attrs.push(attr(name, &format!("mount{i}")));
    }
    let mut tree = json!({"body":body(attrs.clone())});
    let default = vehicle::presentation(&tree).unwrap();
    assert_eq!(default["boosterTypes"], json!(vec!["base"; 8]));
    assert_eq!(default["teamTailLampColorSource"], "main");
    assert_eq!(default["teamTailLampSize"], 1.);
    assert!(default["shortTrailTailLampColorSource"].is_null());
    for i in 0..8 {
        attrs.push(attr(&format!("BoosterType{i}"), &format!("family{i}")));
    }
    let mut trail = vec![attr("TailLampColor", "short"), attr("TailLampSize", "2")];
    for i in 0..5 {
        trail.push(attr(&format!("trailPort{i}"), &format!("mount{}", 7 - i)));
    }
    tree["body"] = body(attrs);
    tree["shortTrail"] = json!({"attributes":trail});
    tree["tailLampTeam"] =
        json!({"attributes":[attr("TailLampColor","team"),attr("TailLampSize","3")]});
    let visual = vehicle::presentation(&tree).unwrap();
    for i in 0..14 {
        assert_eq!(visual["attachments"][i], format!("mount{i}"));
    }
    for i in 0..8 {
        assert_eq!(visual["boosterTypes"][i], format!("family{i}"));
    }
    assert_eq!(visual["shortTrailAttachmentSlots"], json!([7, 6, 5, 4, 3]));
    for (color, size, label, n) in [
        ("tailLampColorSource", "tailLampSize", "main", 1.),
        ("teamTailLampColorSource", "teamTailLampSize", "team", 3.),
        (
            "shortTrailTailLampColorSource",
            "shortTrailTailLampSize",
            "short",
            2.,
        ),
    ] {
        assert_eq!(visual[color], label);
        assert_eq!(visual[size], n);
    }
}

#[test]
fn presentation_attributes_change_their_own_projection() {
    // These are parser checks. Whether a particular actor or HUD draws them
    // depends on the selected layout, model and game mode.
    let read =
        |name, value| vehicle::presentation(&json!({"body":body(vec![attr(name,value)])})).unwrap();
    for (key, field) in [
        ("BoostBlurColor", "boostBlurColorSource"),
        ("BoosterWaveType", "boosterWaveType"),
        ("EngineSound", "engineSound"),
        ("ExceedWaveType", "exceedWaveType"),
        ("LampFlareType", "lampFlareType"),
        ("TachometerName", "tachometerName"),
        ("TachometerType", "tachometerType"),
        ("addModelFolder", "addModelFolder"),
        ("boostGaugeName", "boostGaugeName"),
        ("driftBoostEffectType", "driftBoostEffectType"),
        ("itemSlotName", "itemSlotName"),
        ("secondColor", "secondColorSource"),
        ("secondHighColor", "secondHighColorSource"),
    ] {
        assert_eq!(read(key, "sample")[field], "sample", "{key}");
    }
    for (key, field) in [
        ("BoosterBlur", "boosterBlur"),
        ("Reverse", "reverse"),
        ("WaveEffect", "waveEffect"),
        ("WheelFixed", "wheelFixed"),
        ("isTransformAutoCharge", "isTransformAutoCharge"),
        ("isWheelOutline", "isWheelOutline"),
    ] {
        assert_eq!(read(key, "true")[field], true, "{key}");
        assert_eq!(read(key, "false")[field], false, "{key}");
    }
    for (key, field) in [
        ("ExtWheelSpeed", "extWheelSpeed"),
        ("ExtWheelType", "extWheelType"),
        ("OnCharacterSize", "onCharacterSize"),
        ("TransformTime", "transformTime"),
        ("WheelPosition", "wheelPosition"),
    ] {
        assert_eq!(read(key, "2")[field], 2., "{key}");
    }
    assert_eq!(read("EnvMap", "prism")["envMap"], -1);
    assert_eq!(
        driver(body(vec![attr("BikeRearWheel", "false")]))["physicsParams"]
            ["effectSetupSelectorByte"],
        0.
    );
    let empty = driver(body(vec![]));
    for key in [
        "DescBalance",
        "DescCornering",
        "DescEnchantCap",
        "DescEngineGrade",
        "DescStability",
    ] {
        assert_eq!(driver(body(vec![attr(key, "3")])), empty, "{key}");
    }
}
