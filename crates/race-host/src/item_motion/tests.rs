use super::*;
use openkart_simulation::race_driver::RecoveryGrades;

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn motion_changes_reject_admission_but_scene_ids_do_not() -> Result<(), String> {
    use crate::{
        authority::Limits,
        host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, VehicleId},
        item_media::RaceItems,
        PreparedRace, RaceOptions, Region,
    };
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let session = prepared.session()?;
    let parameters = session.item_parameters.unwrap();
    let roster = Roster::new(
        RaceId(7),
        vec![Entry {
            slot: 0,
            participant: ParticipantId(1),
            vehicle: VehicleId(1),
        }],
    )?;
    let mut authority = prepared.authority(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            grace_steps: 50,
            first_finish_steps: None,
            finish_steps: 250,
        },
    )?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let kart = crate::host::bootstrap::kart_item_identity(&mut client, "dragonSaberX")?
        .unwrap()
        .0;
    let mut bank = RaceItems::field_for_kart(
        &mut client,
        "village_R01",
        kart,
        1,
        &[[1e5; 3]],
        false,
        crate::item_media::Purpose::Grid,
    )?;
    authority.enable_items(7, vec![[1e5; 3]])?;

    // Rebuild both digests outside Rust, using only local runtime data.
    // Pass the exact table bytes on stdin to preserve their float encoding.
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let script = r#"
import hashlib, json, struct, sys
def digest(data):
    return hashlib.sha256(data).digest()
def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()
rules, expected, boxes, start, params = json.loads(sys.stdin.buffer.readline())
tables = sys.stdin.buffer.read()
layout = digest(b'openkart.layout/1\0' + b''.join(struct.pack('<3d', *xyz) for xyz in boxes))
assert list(layout) == rules['items']['layout']
item = digest(b'openkart.items/1\0' + layout + struct.pack('<2d', *start) + encode(params) + digest(tables))
assert list(item) == rules['items']['digest']
assert list(digest(b'openkart.match/1\0' + encode(rules))) == expected
"#;
    let rules = &authority.manifest().rules;
    let start = session.item_start;
    let mut vector = serde_json::to_vec(&(
        rules,
        rules.digest(),
        &bank.rules.cubes,
        [start.duration_ms, start.forward_accel],
        parameters,
    ))
    .map_err(|e| e.to_string())?;
    vector.push(b'\n');
    vector.extend(crate::item_digest::rules_fingerprint(
        &bank.rules,
        &bank.motion,
    )?);
    let mut child = Command::new("python3")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&vector)
        .map_err(|e| e.to_string())?;
    assert!(child.wait().map_err(|e| e.to_string())?.success());

    let check = |bank: &RaceItems| -> Result<(), String> {
        let mut candidate = authority.manifest().clone();
        candidate.rules.items.as_mut().unwrap().digest =
            crate::item_digest::digest(&bank.rules, &bank.motion, parameters, session.item_start)?;
        authority.manifest().validate(&candidate)
    };
    let original = bank.motion.0["rocket"].clone();
    check(&bank)?;
    for change in 0..4 {
        let motion = bank.motion.0.get_mut("rocket").unwrap();
        *motion = original.clone();
        let t = motion.tracks.get_mut("hit").unwrap();
        match change {
            0 => t.scene = Some(91),
            1 => t.node += 1,
            2 => Arc::make_mut(&mut t.bytes)[0] ^= 1,
            _ => motion.after_boost_ms = Some(741),
        }
        if change == 0 {
            check(&bank)?;
        } else {
            assert!(check(&bank).unwrap_err().contains("rules.items.digest"));
        }
    }
    Ok(())
}

#[test]
fn fly_payload_escape_uses_the_attached_bomb_window() {
    let bank = Reactions::default();
    for (item, presses, delay) in [
        (Item::WaterFly, 7, 500),
        (Item::SnowWaterFly, 7, 500),
        (Item::WaterbombFly, 11, 750),
        (Item::WaterBomb, 11, 500),
    ] {
        let ItemReaction::Hit {
            escape: Some(rule), ..
        } = bank.command(item, "hit", 0, 1000)
        else {
            panic!("missing escape for {item:?}");
        };
        assert_eq!(
            (rule.presses(), rule.delay_ms(1000)),
            (presses, delay),
            "{item:?}"
        );
    }
    assert!(matches!(
        bank.command(Item::WaterbombFly, "escape", 0, 1000),
        ItemReaction::Hit { escape: None, .. }
    ));
}

#[test]
#[ignore = "requires all six OPENKART_TEST_P*_DATA fixtures"]
fn pack_hit_recovery_rows() -> Result<(), String> {
    use crate::item_tables::{table, variant};
    for version in [872, 1141, 1243, 1616, 2626, 3563] {
        let data =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing fixture")?;
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        for name in ["waterMine", "timeBomb", "infectedBomb", "snowBomb"] {
            let (root, index) = variant(name);
            let doc = table(&mut client, root)?;
            let profile = Profile::new(root, index, &doc);
            let bank = Reactions::load(&mut client, &profile);
            assert_eq!(
                profile.state("AfterBoost").and_then(|r| number(r, "life")),
                (version != 872 && name != "infectedBomb").then_some(0),
                "{version} {name}"
            );
            let ItemReaction::Hit { recovery, .. } =
                bank.command(Item::parse(name).unwrap(), "hit", 0, 2000)
            else {
                panic!("missing hit for {version} {name}");
            };
            if name == "waterMine" {
                assert_eq!(
                    recovery,
                    bank.after_boost_ms
                        .map(|ms| (ms, RecoveryGrades::uniform(1)))
                );
            } else if version != 872 {
                let life = if name == "infectedBomb" {
                    profile
                        .state("PostAffect")
                        .and_then(|r| number(r, "life"))
                        .unwrap_or(0)
                } else {
                    0
                };
                assert_eq!(recovery.unwrap().0, life, "{version} {name}");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_fly_hit_recovery_uses_the_attack_or_attached_bomb() -> Result<(), String> {
    use crate::item_media::RaceItems;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let mut bank = RaceItems::field(
        &mut client,
        "village_R01",
        "dragonSaberX",
        1,
        &[[1e5; 3]],
        false,
    )?;
    let cases = [
        (Item::SnowWaterFly, 0, WaterEscape::Fly),
        (Item::InfectedWaterFly, 2000, WaterEscape::Fly),
        (Item::WaterbombFly, 0, WaterEscape::Coke),
    ];
    bank.load_items(
        &mut client,
        cases
            .iter()
            .map(|(item, ..)| item.name().to_owned())
            .collect(),
    )?;
    for (item, life, escape) in cases {
        let ItemReaction::Hit {
            recovery,
            escape: rule,
            ..
        } = bank.motion.command(item, "hit", 0, 1000)
        else {
            panic!("missing hit for {item:?}");
        };
        assert_eq!(rule, Some(escape));
        assert_eq!(
            recovery,
            Some((
                life,
                RecoveryGrades {
                    early: None,
                    mid: None,
                    late: Some(2)
                }
            )),
            "{item:?}"
        );
        assert!(matches!(
            bank.motion.command(item, "escape", 0, 1000),
            ItemReaction::Hit { recovery: None, .. }
        ));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_landing_windows_follow_the_receiver_and_the_actual_hit() -> Result<(), String> {
    use crate::item_media::RaceItems;
    use openkart_simulation::race_driver::EXTENDED_RECOVERY;
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let mut bank = RaceItems::field(
        &mut client,
        "village_R01",
        "dragonSaberX",
        1,
        &[[1e5; 3]],
        false,
    )?;
    let cases = [
        (WaterFly, 4, 1000, 0, [false, true, true]),
        (Rocket, 7, 1500, 0, [true, true, true]),
        (WaterBomb, 9, 2000, 0, [false, true, true]),
        (PrisonBomb, 47, 2000, 0, [false, true, true]),
        (SnowWaterFly, 118, 1500, 0, [false, false, true]),
        (InfectedWaterFly, 119, 1000, 2000, [false, false, true]),
        (WaterbombFly, 121, 1000, 0, [false, false, true]),
    ];
    bank.load_items(
        &mut client,
        cases
            .iter()
            .map(|(item, ..)| item.name().to_owned())
            .collect(),
    )?;
    assert_eq!(WaterbombFly.slot_id(), 120);
    for (item, id, motion, after, allowed) in cases {
        let life = bank.rules.defs[item.name()].affect_ms;
        let ItemReaction::Hit {
            life_ms,
            recovery: Some((window, grades)),
            ..
        } = bank.motion.command(item, "hit", 5000, life)
        else {
            panic!("missing landing rule for {item:?}");
        };
        assert_eq!(
            (item.hit_id(), life_ms, window),
            (id, motion, after),
            "{item:?}"
        );
        for (grade, expected) in allowed.into_iter().enumerate() {
            let mut values = [0.; 512];
            values[EXTENDED_RECOVERY] = grade as f64;
            assert_eq!(grades.accepts(&values), expected, "{item:?} grade {grade}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_water_angel_rolls_choose_motion_and_keep_the_effect_after_release() -> Result<(), String> {
    use crate::item_media::{Purpose, RaceItems};
    use openkart_rules::race_items::{
        test_fixtures::{field, fixed_destination},
        ItemState,
    };
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    for (kart, chance) in [(363, 40), (64, 100)] {
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![kart, 1, 1],
            &[[1e5; 3]],
            false,
            Purpose::Story,
        )?;
        bank.load_items(
            &mut client,
            vec![
                Item::WaterBomb.name().into(),
                Item::PrisonBomb.name().into(),
            ],
        )?;
        assert_eq!(bank.rules.bonuses[&kart].chance["waterAngel"], chance);
        // Both inventory uses draw once on launch. Only the ordinary bomb
        // then draws for resistance before the Water Angel percentile.
        let draw = |s: u32| s.wrapping_mul(1664525).wrapping_add(1013904223);
        for (item, seeds) in [
            (Item::WaterBomb, [89, 15, 106, 14]),
            (Item::PrisonBomb, [314, 9, 299, 255]),
        ] {
            for (seed, roll) in seeds.into_iter().zip([75, 9, 39, 40]) {
                let mut cars = field();
                cars[2].active = false;
                let mut game = ItemState::new(3, 1, seed);
                game.cars[1].slot = Some(item);
                cars[1].pressed = true;
                game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
                let launched = draw(seed);
                assert_eq!(game.rng, launched);
                cars[1].pressed = false;
                game.tick(&bank.rules, &cars, 1008, 63, 0, fixed_destination)?;
                let expected = if item == Item::WaterBomb {
                    draw(draw(launched))
                } else {
                    draw(launched)
                };
                assert_eq!(game.rng, expected);
                assert_eq!((u64::from(expected) * 100 >> 32) as u32, roll);
                let angel = roll < chance;
                let phase = if angel { "escape" } else { "hit" };
                let hit = game
                    .casts
                    .iter()
                    .find(|c| c.target == 0 && c.is_anchored_hit())
                    .unwrap();
                assert_eq!(hit.phase, phase, "{kart} {item:?} {roll}");
                let ItemReaction::Hit {
                    at,
                    life_ms,
                    escape,
                    recovery: Some((window, grades)),
                    ..
                } = bank
                    .motion
                    .command(item, hit.phase, game.now, hit.end - game.now)
                else {
                    panic!("missing hit for {item:?}");
                };
                assert_eq!(life_ms, if angel { 600 } else { 2000 });
                assert_eq!(escape, (!angel).then_some(WaterEscape::Bomb));
                assert_eq!(
                    (at, window, grades.late),
                    (1008, if angel { 1400 } else { 0 }, Some(1))
                );
                // Keep the same valid key across both first-ground samples.
                // Only escape has a fixed deadline for the first landing.
                for age in [2000, 2001] {
                    let mut recovery = openkart_simulation::race_driver::Recovery::default();
                    recovery.start((at + life_ms).into(), window.into(), at.into());
                    recovery.forward((at + 1999).into());
                    let landing = f64::from(at + age);
                    assert_eq!(
                        recovery.update(landing, true, 2000., true),
                        !angel || age == 2000,
                        "{item:?} {kart} {roll} age {age}"
                    );
                    assert!(!recovery.update(landing + 1., true, 2000., true));
                }
                for age in [599, 600, 1999, 2000, 2001] {
                    let now = 1008 + age;
                    game.tick(
                        &bank.rules,
                        &cars,
                        now,
                        (now / 16).into(),
                        0,
                        fixed_destination,
                    )?;
                    assert_eq!(game.cars[0].hit_until != 0, age < life_ms);
                    let view = game.presentation();
                    let visible = view
                        .active
                        .iter()
                        .any(|v| v.item == item && v.target == 0 && v.phase == phase);
                    assert_eq!(visible, age < 2000, "{item:?} {kart} {roll} age {age}");
                    assert_eq!(game.rng, expected);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn bomb_landing_windows_use_the_command_durations() {
    use openkart_simulation::race_driver::Recovery;

    let bank = Reactions {
        after_boost_ms: Some(0),
        ..Default::default()
    };
    for item in [Item::WaterBomb, Item::PrisonBomb] {
        for (phase, motion, window) in [("hit", 2000, 0), ("escape", 600, 1400)] {
            let ItemReaction::Hit {
                at,
                life_ms,
                recovery: Some((duration, grades)),
                ..
            } = bank.command(item, phase, 5000, 2000)
            else {
                panic!("missing recovery for {item:?} {phase}");
            };
            assert_eq!((life_ms, duration, grades.late), (motion, window, Some(1)));
            let mut recovery = Recovery::default();
            recovery.start((at + life_ms).into(), duration.into(), at.into());
            if phase == "escape" {
                for landing in [7000., 7001.] {
                    let mut sample = recovery.clone();
                    sample.forward(landing);
                    assert_eq!(sample.update(landing, true, 2000., true), landing == 7000.);
                }
            } else {
                // A zero AfterBoost life allows a later first landing.
                for (offset, accepted) in [
                    (-2251., false),
                    (-2250., true),
                    (2100., true),
                    (2101., false),
                ] {
                    let key = 10000. + offset;
                    let mut sample = recovery.clone();
                    if key > 10000. {
                        assert!(!sample.update(10000., true, 2000., true));
                    }
                    sample.forward(key);
                    assert_eq!(sample.update(key.max(10000.), true, 2000., true), accepted);
                }
            }
        }
    }
}

#[test]
fn hit_recovery_requires_the_item_grade_and_a_full_hit() {
    let bank = Reactions {
        after_boost_ms: Some(0),
        ..Default::default()
    };
    for (item, grade) in [
        (Item::Rocket, 0),
        (Item::DuckMine, 0),
        (Item::WaterFly, 1),
        (Item::WaterBomb, 1),
        (Item::WaterMine, 1),
    ] {
        assert!(
            matches!(bank.command(item, "hit", 0, 1000),
            ItemReaction::Hit { recovery: Some((0, grades)), .. } if grades == RecoveryGrades::uniform(grade)),
            "{item:?}"
        );
    }
    assert!(matches!(
        Reactions::default().command(Item::WaterMine, "hit", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        bank.command(Item::WaterMine, "escape", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        bank.command(Item::Rocket, "small", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        Reactions::default().command(Item::WaterBomb, "hit", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
    assert!(matches!(
        bank.command(Item::WaterFly, "escape", 0, 1000),
        ItemReaction::Hit { recovery: None, .. }
    ));
}

#[test]
fn special_impact_profiles_do_not_inherit_their_base_models_abilities() {
    let bank = Reactions::default();
    let hit = |item, phase| bank.command(item, phase, 100, 400);
    for item in [Item::TimeBomb, Item::InfectedBomb, Item::SnowBomb] {
        assert!(matches!(
            hit(item, "hit"),
            ItemReaction::Hit {
                recovery: Some((0, RecoveryGrades { early: Some(1), mid, late: Some(2) })),
                ..
            } if mid == (item == Item::InfectedBomb).then_some(1)
        ));
        assert!(matches!(
            hit(item, "escape"),
            ItemReaction::Hit { recovery: None, .. }
        ));
    }
    assert!(matches!(
        hit(Item::AreaUfo, "area"),
        ItemReaction::AreaUfo { .. }
    ));
    for phase in ["hit", "bonus"] {
        assert!(matches!(
            hit(Item::AreaUfo, phase),
            ItemReaction::Drag { ufo: false, .. }
        ));
    }
    assert!(matches!(hit(Item::Ufo, "headband"), ItemReaction::Observe));
    assert!(matches!(
        hit(Item::Ufo, "bonus"),
        ItemReaction::Drag { ufo: true, .. }
    ));
    assert!(matches!(hit(Item::Mine, "eatBonus"), ItemReaction::Observe));
    assert!(matches!(
        hit(Item::Rocket, "hit"),
        ItemReaction::Hit { spin: false, .. }
    ));
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        for phase in ["hit", "small"] {
            assert!(matches!(
                hit(item, phase),
                ItemReaction::Hit { spin: false, .. }
            ));
        }
        assert!(matches!(
            hit(item, "sub"),
            ItemReaction::LockdownDrag(Some(500))
        ));
        assert!(matches!(
            hit(item, "empSpecial"),
            ItemReaction::LockdownDrag(None)
        ));
    }
    assert!(matches!(
        hit(Item::Ufo, "hit"),
        ItemReaction::Drag {
            ufo: true,
            until: 500
        }
    ));
    assert!(matches!(hit(Item::Emp, "hit"), ItemReaction::ClearUfo));
    assert!(matches!(
        hit(Item::LionMaskRocket, "hit"),
        ItemReaction::Hit { spin: true, .. }
    ));
    assert!(matches!(
        hit(Item::WaterBomb, "hit"),
        ItemReaction::Hit {
            escape: Some(WaterEscape::Bomb),
            ..
        }
    ));
    assert!(matches!(
        hit(Item::WaterBomb, "escape"),
        ItemReaction::Hit { escape: None, .. }
    ));
    assert!(matches!(
        hit(Item::Devil, "hit"),
        ItemReaction::Reverse {
            longitudinal: false,
            until: 500
        }
    ));
    assert!(matches!(
        hit(Item::NewDevil, "hit"),
        ItemReaction::Reverse {
            longitudinal: true,
            until: 500
        }
    ));
    assert!(matches!(
        hit(Item::ForceZone, "hit"),
        ItemReaction::ForceZone {
            at: 100,
            life_ms: 400
        }
    ));
}

#[test]
fn phase_install_falls_back_to_hit_and_preserves_the_scene_on_error() -> Result<(), String> {
    let mut reactions = Reactions::default();
    let track = |path: &str, node| Track {
        path: path.into(),
        bytes: Arc::from(path.as_bytes()),
        node,
        scene: None,
    };
    reactions.tracks.insert("hit", track("main", 4));
    reactions.tracks.insert("small", track("reduced", 5));
    let fingerprint = reactions.fingerprint();
    reactions.install_phase("escape", |path, bytes| {
        assert_eq!((path, bytes), ("main", &b"main"[..]));
        Ok(11)
    })?;
    reactions.install_phase("small", |path, _| {
        assert_eq!(path, "reduced");
        Ok(12)
    })?;
    assert!(reactions
        .install_phase("small", |_, _| Err("unavailable".into()))
        .is_err());
    for (phase, expected) in [("escape", (11, 4)), ("small", (12, 5))] {
        let ItemReaction::Hit { motion, .. } = reactions.command(Item::Rocket, phase, 10, 20)
        else {
            panic!("missing {phase} hit")
        };
        assert_eq!(motion, Some(expected));
    }
    assert_eq!(reactions.fingerprint(), fingerprint);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_thrown_mines_use_each_variants_recovery_window() -> Result<(), String> {
    use crate::item_tables::{table, variant};
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let doc = table(&mut client, "mine")?;
    for item in [
        Mine,
        DuckMine,
        EggMine,
        GoldEggMine,
        SpringMine,
        CogWheelMine,
    ] {
        let (root, index) = variant(item.name());
        let bank = Reactions::load(&mut client, &Profile::new(root, index, &doc));
        let ItemReaction::Hit {
            recovery: Some((life, grades)),
            ..
        } = bank.command(item, "hit", 0, 1500)
        else {
            panic!("missing recovery for {item:?}");
        };
        assert_eq!((life, grades.late), (3000, Some(0)), "{item:?}");
        assert!(matches!(
            bank.command(item, "eatBonus", 0, 1500),
            ItemReaction::Observe
        ));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_ranked_rockets_can_recover_after_full_hits_only() -> Result<(), String> {
    use crate::item_tables::{table, variant};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let doc = table(&mut client, "rocket")?;
    for item in [Item::Rocket, Item::GuideRocket, Item::RandomRocket] {
        let (root, index) = variant(item.name());
        let bank = Reactions::load(&mut client, &Profile::new(root, index, &doc));
        let ItemReaction::Hit {
            recovery: Some((life, grades)),
            ..
        } = bank.command(item, "hit", 0, 1500)
        else {
            panic!("missing recovery for {item:?}");
        };
        assert_eq!((life, grades.late), (0, Some(0)), "{item:?}");
        assert!(matches!(
            bank.command(item, "small", 0, 1000),
            ItemReaction::Hit { recovery: None, .. }
        ));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_bomb_fuses_contacts_and_recovery() -> Result<(), String> {
    use crate::item_media::RaceItems;
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let mut bank = RaceItems::field(
        &mut client,
        "village_R01",
        "dragonSaberX",
        1,
        &[[1e5; 3]],
        false,
    )?;
    let cases = [
        (WaterBomb, 1000, 10., 2000, 0, Some((0, 1))),
        (PrisonBomb, 1000, 10., 2000, 0, Some((0, 1))),
        (CokeBomb, 1000, 10., 2500, 0, None),
        (SnowBomb, 1000, 10., 3000, 0, Some((0, 2))),
        (TimeBomb, 3000, 15., 2000, 0, Some((0, 2))),
        (TimeCokeBomb, 3000, 15., 2500, 0, None),
        (TimeSnowBomb, 3000, 15., 3000, 0, None),
        (TimeInfectedBomb, 3000, 15., 2000, 5000, None),
        (InfectedBomb, 1000, 10., 2000, 5000, Some((5000, 2))),
        (PumpkinBomb, 1000, 10., 2000, 5000, Some((5000, 2))),
    ];
    bank.load_items(
        &mut client,
        cases
            .iter()
            .map(|(item, ..)| item.name().to_owned())
            .collect(),
    )?;
    for (item, fuse, radius, hit, post, expected) in cases {
        let d = &bank.rules.defs[item.name()];
        assert_eq!(
            (d.use_ms, d.life("set"), d.radius),
            (fuse, 1000, radius),
            "{item:?}"
        );
        assert_eq!((d.affect_ms, d.life("post")), (hit, post), "{item:?}");
        let ItemReaction::Hit {
            recovery,
            escape: Some(rule),
            ..
        } = bank.motion.command(item, "hit", 0, hit)
        else {
            panic!("missing hit for {item:?}");
        };
        let delay = if matches!(item, CokeBomb | TimeCokeBomb) {
            1500
        } else {
            hit / 2
        };
        assert_eq!(
            (rule.presses(), rule.delay_ms(hit)),
            (11, delay),
            "{item:?}"
        );
        assert_eq!(
            recovery.map(|(life, grades)| (life, grades.late.unwrap())),
            expected,
            "{item:?}"
        );
        if matches!(item, WaterBomb | PrisonBomb) {
            assert_eq!(d.life("escape"), 2000);
            assert!(matches!(
                bank.motion.command(item, "escape", 0, d.life("escape")),
                ItemReaction::Hit {
                    life_ms: 600,
                    escape: None,
                    recovery: Some((
                        1400,
                        RecoveryGrades {
                            early: None,
                            mid: None,
                            late: Some(1)
                        }
                    )),
                    ..
                }
            ));
        } else {
            assert!(matches!(
                bank.motion.command(item, "escape", 0, hit),
                ItemReaction::Hit { recovery: None, .. }
            ));
        }
    }
    Ok(())
}
