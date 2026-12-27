//! Read the winning pack member and exercise the host's actual configuration writer.
//! These probes do not imply that a given room admits the kart.
use super::{equipment_configuration, read_rig, Client, Inventory, RaceMode, Rig};
use crate::{
    assets::table_attr,
    host::{bootstrap::load_kart_parameter_tree, race_equipment::resolve_with_tables},
    RaceEquipmentSelection,
};
use openkart_resources::parameters::ClassicProgression;
use openkart_simulation::{simulate_driving_probe as probe, DrivingProbe::*};
use std::path::PathBuf;

fn pack(version: u16) -> PathBuf {
    PathBuf::from(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap())
}

fn configure(
    client: &mut Client<'_>,
    inventory: &Inventory,
    rig: &Rig,
    mode: RaceMode,
    selection: Option<RaceEquipmentSelection>,
) -> Result<([f64; 512], u16), String> {
    let gear = selection
        .map(|request| {
            resolve_with_tables(
                client,
                &rig.name,
                mode,
                request,
                &inventory.base,
                &inventory.local,
            )
        })
        .transpose()?;
    let (words, _, _, grade, ..) = equipment_configuration(
        client,
        &rig.root,
        &rig.graph,
        mode,
        [&inventory.base, &inventory.local],
        &Default::default(),
        gear.as_ref(),
    )?;
    Ok((words, grade))
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn selected_z7_uses_mode_specific_start_and_classic_upgrade() -> Result<(), String> {
    let path = pack(3563);
    let mut client = Client::open(&path)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    for (id, name, forward, speed, item, speed_ms, item_ms) in [
        (433, "mantis2", 2300., 3948.356_f32, 2300_f32, 1600., 1000.),
        (447, "patrolBoat", 2295., 2295., 3730.288, 1000., 1400.),
    ] {
        let rig = read_rig(&mut client, id, name)?;
        for (mode, start, duration) in [
            (RaceMode::TimeAttack, speed, speed_ms),
            (RaceMode::ItemSolo, item, item_ms),
            (RaceMode::InfiniteBoost, speed, speed_ms),
        ] {
            let mut load = |upgrade: bool| {
                configure(
                    &mut client,
                    &inventory,
                    &rig,
                    mode,
                    Some(RaceEquipmentSelection {
                        kart_item_id: Some(id),
                        classic_progression: upgrade.then_some(ClassicProgression {
                            level: 5,
                            points: [0, 0, 0, 10],
                        }),
                        ..Default::default()
                    }),
                )
            };
            let (stock, grade) = load(false)?;
            assert_eq!(grade, 5, "{name}");
            assert_eq!(stock[72], forward);
            assert_eq!(
                stock[267],
                f64::from(start),
                "{name} {mode:?} StartForwardAccelFactor [267]"
            );
            assert_eq!(
                stock[312], duration,
                "{name} {mode:?} StartBoosterTime [312]"
            );
            let (tuned, _) = load(true)?;
            assert_eq!(tuned[312], duration + 100.);
            assert_eq!(tuned[267], stock[267]);
            assert_eq!(tuned[304], stock[304]);
            if mode == RaceMode::ItemSolo {
                assert_eq!(tuned[269], f64::from((stock[269] + 0.05) as f32));
                assert_ne!(
                    probe(&stock, BoostAcceleration),
                    probe(&tuned, BoostAcceleration)
                );
            } else {
                assert_eq!(tuned[269], stock[269]);
            }
            assert_ne!(probe(&stock, StartBoost), probe(&tuned, StartBoost));
            assert_eq!(stock, load(false)?.0);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn shared_time_does_not_override_launcher_defaults() -> Result<(), String> {
    let path = pack(3563);
    let mut client = Client::open(&path)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    for name in [
        "Brutus_Z7",
        "HelloKitty_S",
        "bike23",
        "bike26",
        "bike27",
        "blackBat1",
        "duck2",
        "jeep5",
        "keg_Z7",
        "lodi8",
        "magma1",
        "paragon3",
        "spike7_GT",
        "stinger1_pc",
        "swat2",
        "whiteAngel",
    ] {
        // Some parameter folders have no current ItemTable registration.
        let rig = read_rig(&mut client, 0, name)?;
        let tree = load_kart_parameter_tree(&mut client, &rig.root)?;
        let body = &tree["body"];
        assert_eq!(table_attr(body, "StartBoosterTime"), Some("1200"), "{name}");
        assert!(table_attr(body, "StartBoosterTimeItem").is_none());
        assert!(table_attr(body, "StartBoosterTimeSpeed").is_none());
        for mode in [
            RaceMode::TimeAttack,
            RaceMode::ItemSolo,
            RaceMode::InfiniteBoost,
        ] {
            let (mut words, _) = configure(&mut client, &inventory, &rig, mode, None)?;
            assert_eq!(words[312], 1000., "{name} {mode:?}");
            let actual = probe(&words, StartBoost);
            words[312] = 1200.;
            assert_ne!(actual, probe(&words, StartBoost), "{name} {mode:?}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn regional_drift_delta_and_dual_window_reach_the_kernel() -> Result<(), String> {
    let path = pack(2626);
    let mut client = Client::open(&path)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    let rig = read_rig(&mut client, 437, "lodi8")?;
    let tree = load_kart_parameter_tree(&mut client, &rig.root)?;
    assert_eq!(table_attr(&tree["body"], "DriftTriggerTime"), Some("-0.01"));
    let (mut words, _) = configure(&mut client, &inventory, &rig, RaceMode::TimeAttack, None)?;
    assert_eq!(
        words[287],
        f64::from(0.19_f32),
        "lodi8 DriftTriggerTime [287]"
    );
    let triggered = probe(&words, TriggerDrift);
    let reverse = probe(&words, Reverse);
    words[287] = f64::from(0.2_f32);
    assert!((probe(&words, TriggerDrift) - triggered - 0.01).abs() < 1e-6);
    assert_eq!(probe(&words, Reverse), reverse);
    words[278] = 0.;
    assert_ne!(probe(&words, Reverse), reverse);
    for (id, name) in [
        (1296, "porscheTaycan4S"),
        (1301, "ventusX"),
        (1336, "cottonV1"),
        (1337, "cottonV1_BE"),
    ] {
        let rig = read_rig(&mut client, id, name)?;
        for mode in [RaceMode::TimeAttack, RaceMode::InfiniteBoost] {
            let (mut words, grade) = configure(&mut client, &inventory, &rig, mode, None)?;
            assert_eq!((grade, words[325]), (7, 1.));
            assert_eq!(words[292] == 1., mode == RaceMode::InfiniteBoost);
            let dual = probe(&words, DualAcceleration);
            let normal = probe(&words, BoostAcceleration);
            words[274] = 0.;
            assert_ne!(dual, probe(&words, DualAcceleration), "{name} {mode:?}");
            assert_eq!(normal, probe(&words, BoostAcceleration));
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P1616_DATA, OPENKART_TEST_P3563_DATA and isolated records"]
fn selected_stock_reaches_race_session() -> Result<(), String> {
    use crate::{Era, Race, RaceOptions, Region, SpeedGrade};
    use openkart_race_engine::HeadlessRaceHost;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for (version, id, name, character, speed, era) in [
        (1616, 758, "r8_3", "dao", SpeedGrade::S1, Era::Auto),
        (1616, 758, "r8_3", "dao", SpeedGrade::S1, Era::Wide),
        (
            3563,
            447,
            "patrolBoat",
            "bazzi",
            SpeedGrade::Standard,
            Era::Auto,
        ),
    ] {
        let mut options = RaceOptions::new(1);
        options.speed = speed;
        options.era = era;
        let selection = (era != Era::Auto || version == 3563).then_some(RaceEquipmentSelection {
            kart_item_id: Some(id),
            ..Default::default()
        });
        let mut race = Race::load_with_equipment(
            &pack(version),
            "village_R01",
            name,
            character,
            options,
            Region::Cn,
            selection,
        )?;
        assert_eq!(race.effective_kart_item_id(), Some(id));
        let mut client = race.legacy_mut()?.pack.take_client()?;
        let mut host = HeadlessRaceHost::new();
        let boot = race.bootstrap(
            &mut host,
            &mut client,
            race.legacy()?.visuals.as_ref().unwrap(),
            0,
            true,
            None,
            &mut [],
        )?;
        let mut words: [f64; 512] = host
            .simulation_read(boot.session, 1, 0, 0, 0, 512)
            .map_err(|e| e.to_string())?
            .try_into()
            .unwrap();
        assert_eq!(boot.kart_item_id, Some(id));
        if version == 1616 {
            assert_eq!(race.legacy()?.driving_era, Era::Wide);
            assert_eq!(words[348], 1.);
            let peer =
                openkart_simulation::peer_driving::Parameters::decode(&words[351..355]).unwrap();
            assert_eq!(peer.ordinary_balance, f64::from(0.87_f32));
        } else {
            assert_eq!((boot.engine_grade, boot.driving_grade), (3, 5));
            assert_eq!(boot.item_parameters?.capacity, 3);
            assert_eq!((words[267], words[312]), (2295., 1000.));
            let speed = probe(&words, StartBoost);
            boot.item_start.write(&mut words);
            assert_eq!((words[267], words[312]), (f64::from(3730.288_f32), 1400.));
            assert_ne!(probe(&words, StartBoost), speed);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn stock_body_fields_reach_their_driving_words() -> Result<(), String> {
    use openkart_resources::parameters::{self, EquipmentRaceMode, Era, RaceStockSource};
    use serde_json::json;

    let path = pack(3563);
    let mut client = Client::open(&path)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    let rig = read_rig(&mut client, 1636, "whiteKnightXUN")?;
    let tree = load_kart_parameter_tree(&mut client, &rig.root)?;
    let base = parameters::apply_for_era(
        "staticDriverParameters",
        &json!({
            "parameters": tree, "version": "cn", "speedType": 7,
            "engineGrade": 9, "resourceVersion": "p3553", "p3563Launcher": true
        }),
        Era::Modern,
    )?;
    assert_eq!(base["spec"]["defaultExceedType"], 2.);
    // Resolve stock independently of the host packet writer. No custom parts,
    // factory abilities, pet or infinite-gauge override in this selection.
    let spec = parameters::prepare_speed_equipment(
        base["spec"].clone(),
        &tree["body"]["attributes"],
        None,
        RaceStockSource::P3563XunBody,
        EquipmentRaceMode::TimeAttack,
    )?;
    for mode in [RaceMode::TimeAttack, RaceMode::ItemSolo] {
        let (words, grade) = configure(&mut client, &inventory, &rig, mode, None)?;
        assert_eq!(grade, 9);
        let item = mode == RaceMode::ItemSolo;
        let boost = if item && spec["boostAccelFactorOnlyItem"].is_number() {
            "boostAccelFactorOnlyItem"
        } else {
            "boostAccelFactor"
        };
        for (slot, key) in [
            (72, "forwardAccel"),
            (73, "dragFactor"),
            (266, "useTransformBooster"),
            (
                267,
                if item {
                    "startForwardAccelItem"
                } else {
                    "startForwardAccelSpeed"
                },
            ),
            (268, "transAccelFactor"),
            (269, boost),
            (271, "driftBoostMulAccelFactor"),
            (274, "dualMulAccelFactor"),
            (275, "instAccelFactor"),
            (276, "wallCollGaugeMinVelBound"),
            (277, "driftEscapeForce"),
            (278, "backwardAccel"),
            (279, "gripBrake"),
            (280, "slipBrake"),
            (281, "motorcycleType"),
            (283, "steerConstraint"),
            (287, "driftTrigTime"),
            (289, "driftLeanFactor"),
            (291, "cornerDrawFactor"),
            (292, "driftMaxGauge"),
            (297, "driftGaugeFactor"),
            (298, "chargeBoostBySpeed"),
            (299, "chargeBoostBySpeedAdded"),
            (301, "instAccelGaugeLength"),
            (302, "chargeInstAccelGaugeByGrip"),
            (303, "chargeInstAccelGaugeByBoost"),
            (304, "chargeInstAccelGaugeByBoostAdded"),
            (306, "driftGaguePreservePercent"),
            (308, "speedSlotCapacity"),
            (309, "normalBoosterTime"),
            (310, "teamBoosterTime"),
            (
                312,
                if item {
                    "startBoosterTimeItem"
                } else {
                    "startBoosterTimeSpeed"
                },
            ),
            (313, "driftBoostTick"),
            (314, "instAccelGaugeMinUsable"),
            (315, "instAccelGaugeCooldownTime"),
            (316, "instAccelGaugeMinVelLoss"),
            (317, "chargeInstAccelGaugeByWall"),
            (318, "chargeInstAccelGaugeByWallAdded"),
            (319, "instAccelGaugeMinVelBound"),
            (320, "wallCollGaugeCooldownTime"),
            (321, "wallCollGaugeMaxVelLoss"),
            (322, "wallCollGaugeMinVelLoss"),
            (323, "chargerSystemBoosterUseCount"),
            (324, "chargerSystemUseTime"),
            (326, "dualTransLowSpeed"),
            (327, "dualBoosterTickMin"),
            (328, "dualBoosterTickMax"),
            (345, "draftTick"),
            (352, "antiCollideBalance"),
            (353, "chargeAntiCollideBalance"),
            (354, "draftMulAccelFactor"),
        ] {
            assert_eq!(
                Some(words[slot]),
                spec[key].as_f64(),
                "{mode:?} {key} [{slot}]"
            );
        }
        assert_eq!(
            Some(words[300]),
            base["physicsParams"]["autoChargeLowSpeed"].as_f64()
        );
        let recovery = if spec["useExtendedAfterBoosterMore"] == 1. {
            2.
        } else {
            spec["useExtendedAfterBooster"].as_f64().unwrap()
        };
        assert_eq!(words[355], recovery);
        assert!(words[304] > 0.);
        let mut no_bonus = words;
        no_bonus[304] = 0.;
        assert_eq!(
            probe(&words, InstantBoostCharge),
            probe(&no_bonus, InstantBoostCharge)
        );
        assert!(
            probe(&words, ChargedInstantBoostCharge) > probe(&no_bonus, ChargedInstantBoostCharge)
        );
    }
    Ok(())
}
