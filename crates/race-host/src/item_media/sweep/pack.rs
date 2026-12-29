use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_balloon_and_mode_rewards() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut c = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut c)?;
    let shield = &bank.media.models["waterBomb-escape"];
    assert_eq!(shield, &bank.media.models["waterFly-escape"]);
    assert_eq!(shield, &bank.media.models["waterMine-escape"]);
    let graph = openkart_resources::parse_track(&c.find_exact(shield)?.unwrap().bytes)?;
    let shell = graph
        .object_ids()
        .into_iter()
        .filter_map(|id| graph.track_node_view(id))
        .find(|node| node.name() == "Box01")
        .unwrap()
        .children()
        .nth(1)
        .unwrap();
    assert_eq!(graph.track_node_view(shell).unwrap().class(), "ReToonRigid");
    for item in [
        Item::Rocket,
        Item::GuideRocket,
        Item::CokeRocket,
        Item::CokeRocketWorldCup,
        Item::LockdownRocket,
        Item::BlockRocket,
        Item::RandomRocket,
    ] {
        let life = 1000;
        assert_eq!(bank.rules.defs[item.name()].small_ms, Some(life));
        check_balloon(&bank.rules, item, life)?;
    }
    for name in ["lockdownRocket", "blockRocket"] {
        let d = &bank.rules.defs[name];
        assert_eq!(d.life("rocketSpecial"), 2000);
        assert_eq!(d.life("empSpecial"), 2000);
    }
    let mut docs = vec![];
    for suffix in ["", "@cn"] {
        let file = c
            .find_exact(&format!("item/slot/firing2Gain{suffix}.bml"))?
            .unwrap();
        docs.push(("firing", read_pack_document(&file.bytes)?));
    }
    let expected = [(898, 33), (899, 33), (1450, 100), (1467, 45), (1496, 60)];
    for _ in 0..2 {
        for mode in ["ItemIndi", "ItemTeam", "FlagTeam", "FlagIndi"] {
            let mut bonuses = BTreeMap::new();
            gains(&docs, mode, &mut bonuses)?;
            let enabled = !mode.starts_with("Flag");
            for (id, p) in expected {
                assert_eq!(
                    bonuses[&id].firing.get("magnet").cloned(),
                    enabled.then(|| ("siren".into(), p))
                );
            }
            bank.rules.bonuses = bonuses;
            bank.rules.karts[1] = 1450;
            let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
            game.cars[1].slot = Some(Item::Magnet);
            let mut cars = field();
            cars[1].pressed = true;
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(game.cars[1].slot, enabled.then_some(Item::Siren));
        }
        for (_, doc) in &mut docs {
            doc["children"].as_array_mut().unwrap().reverse();
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_goggles_and_kart_contact_columns() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let bonuses = &bank.rules.bonuses;
    for (key, count) in [
        ("siren", 2),
        ("mine", 32),
        ("eatMine", 4),
        ("eatForceZone", 2),
        ("forceZone", 2),
        ("mineWithKindOfEgg", 2),
        ("mineWithEggMine", 8),
    ] {
        assert_eq!(
            bonuses
                .values()
                .filter(|b| b.chance.contains_key(key))
                .count(),
            count,
            "{key}"
        );
    }
    for id in [1457, 1482] {
        assert!(bonuses[&id].applies("siren", 99));
    }
    let cup = &bonuses[&1457];
    for id in [153, 154] {
        assert!(bonuses[&id].applies("eatForceZone", 99));
        assert!(bonuses[&id].applies("forceZone", 99));
    }
    assert!(cup.applies("banana", 99));
    assert_eq!(cup.fired["banana"], ("guideRocket".into(), 100));
    assert_eq!(bonuses[&62].chance["mine"], 70);
    assert!(bonuses[&610].applies("mineWithEggMine", 99));
    assert!(!bonuses[&610].applies("mine", 0));
    for key in ["mine", "eatMine", "mineWithEggMine", "mineWithKindOfEgg"] {
        assert!(bonuses[&799].applies(key, 99));
    }
    let gear = ItemTables::load(&mut client, "village_R01", "ItemIndi", None)?.accessories;
    for name in ["cloud", "darkCloud", "rainbowCloud", "cloud2"] {
        bank.load_items(&mut client, vec![name.into()])?;
        assert!(model_columns(&mut client, &bank, name)? > 0);
    }
    for (kart, id, alpha, time) in [
        (19, 0, None, None),
        (61, 0, Some(0.7), None),
        (182, 3, Some(0.7), Some(0.7)),
        (61, 115, Some(0.5), Some(0.7)),
        (19, 3, Some(0.85), Some(0.7)),
        (19, 251, Some(0.7), Some(0.35)),
        (19, 252, Some(0.7), Some(0.35)),
    ] {
        let actor = json!({"attributes":[{"name":"goggleId","value":id.to_string()}]});
        let outfit = gear.opponent(&actor);
        assert_eq!(outfit.goggles.map(|g| g.cloud_time), time);
        bank.rules.karts[0] = kart;
        bank.equip(
            Rider {
                character: Some(1),
                gear: outfit,
                ..Default::default()
            },
            3,
        )?;
        assert_eq!(bank.rules.gear[2], outfit);
        for key in ["cloud", "cloud-set", "cloud-disappear"] {
            assert_eq!(bank.media.texture_alpha(key), alpha, "{key} {kart} {id}");
        }
        for key in ["darkCloud-set", "rainbowCloud-set", "cloud2-set"] {
            assert_eq!(bank.media.texture_alpha(key), None);
        }
    }
    bank.media.spectator = true;
    assert_eq!(bank.media.texture_alpha("cloud-set"), Some(0.5));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_reward_sources_keep_normal_grid_pickups() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let table = client
        .race_equipment_table(true)?
        .ok_or("missing local equipment table")?;
    // A raw reward field alone does not establish a payout or a roll.
    let mut karts = BTreeSet::new();
    for row in rows(&table, "kart").filter(|r| attr(r, "lucciItemCube").is_some()) {
        assert_eq!(number(row, "lucciItemCube"), Some(10));
        karts.insert(
            required(row, "id")?
                .parse::<u16>()
                .map_err(|e| e.to_string())?,
        );
    }
    assert_eq!(karts, BTreeSet::from([273, 430, 784, 983, 1128, 1230]));
    let cars = field();
    for kart in karts {
        let bank = RaceItems::field_for_kart(
            &mut client,
            "village_R01",
            kart,
            3,
            &[cars[1].pos],
            false,
            Purpose::Grid,
        )?;
        let mut game = ItemState::new(3, 1, 90);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        let [event] = game.events.as_slice() else {
            return Err(format!("expected one grid pickup for kart {kart}"));
        };
        assert_eq!(event.outcome, Outcome::Pickup(0));
        assert_eq!(game.cars[1].slot, Some(event.item));
        let rng = game.rng;
        game.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
        assert!(game.events.is_empty(), "{kart}");
        assert_eq!(game.rng, rng);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_reward_sources_reference_existing_coin_placements() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for id in [
        "village_B01",
        "village_B02",
        "village_B03",
        "village_B04",
        "ice_B01",
        "forest_B01",
    ] {
        let read = client.read_track(id)?;
        let graph = openkart_resources::parse_track(&read.bytes)?;
        assert!(
            openkart_resources::track_admission::story_cubes(&graph)?.is_empty(),
            "{id}"
        );
        let coins =
            openkart_resources::track_summary::run(&graph, "coinPositions", None, false, true)?;
        let coins = coins.as_array().ok_or("missing coin list")?;
        assert_eq!(coins.len(), 164, "{id}");
        let doc = document(&mut client, &format!("track_/{id}/track.bml"))?;
        let mut seen = BTreeSet::new();
        let mut ranks = BTreeSet::new();
        for row in rows(&doc, "bonusItem") {
            let ordinal = number(row, "id").ok_or("missing bonus ordinal")?;
            assert!(seen.insert(ordinal), "{id} {ordinal}");
            assert_eq!(number(row, "netId"), Some(0xf000_0000 | ordinal));
            let coin = coins
                .iter()
                .find(|c| c["ordinal"] == ordinal)
                .ok_or("missing placement")?;
            assert_eq!(coin["name"], required(row, "name")?);
            if attr(row, "isForce") == Some("true") {
                assert_eq!(attr(row, "alwaysJewel"), Some("false"));
                assert!(ranks.insert(number(row, "riderRank").ok_or("missing rider rank")?));
            } else {
                assert_eq!(attr(row, "alwaysJewel"), Some("true"));
            }
        }
        assert_eq!(seen.len() - ranks.len(), 14, "{id}");
        let seats = if id == "village_B04" { 8 } else { 0 };
        assert!(ranks.into_iter().eq(0..seats), "{id}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_pet_contact_defenses() -> Result<(), String> {
    use crate::host::cosmetics::{equipment_catalog, resolve_rows};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let catalog = equipment_catalog(&mut client)?;
    for (pet, kart, item, chance) in [
        (3, 1, Item::Rocket, 20),
        (3, 69, Item::CokeRocket, 20),
        (3, 77, Item::CokeRocketWorldCup, 20),
        (35, 1, Item::WaterBomb, 40),
        (178, 113, Item::SnowBomb, 30),
        (5, 1, Item::WaterFly, 20),
    ] {
        let selection = crate::RaceEquipmentSelection {
            pet_id: Some(crate::EquipmentItem::Id(pet)),
            ..Default::default()
        };
        for team in [false, true] {
            let mut bank = RaceItems::field_for_kart(
                &mut client,
                "village_R01",
                kart,
                3,
                &[[1000.; 3]],
                team,
                Purpose::Grid,
            )?;
            let (rider, _) = resolve_rows(&catalog, "bazzi", &selection, Some(1), |_| Ok(false))?;
            bank.equip(rider, 3)?;
            let mut cars = field();
            cars[2].active = false;
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
            }
            let mut game = ItemState::new(3, 1, 42);
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            let step = bank.rules.defs[item.name()].use_ms.div_ceil(16);
            for t in 1..step {
                game.tick(&bank.rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
            }
            // Rewind to the instant before contact and bracket the exact threshold.
            for (roll, expected) in [(chance - 1, Outcome::Blocked), (chance, Outcome::Hit)] {
                let mut copy = game.clone();
                copy.rng = (0..3000u32)
                    .find(|s| {
                        (u64::from(s.wrapping_mul(1664525).wrapping_add(1013904223)) * 100 >> 32)
                            == roll
                    })
                    .unwrap();
                let actions = copy.tick(
                    &bank.rules,
                    &cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )?;
                assert!(
                    copy.events
                        .iter()
                        .any(|e| e.target == 0 && e.outcome == expected),
                    "{pet} {item:?} {team} {roll} {:?}",
                    copy.events
                );
                assert_eq!(actions.is_empty(), expected == Outcome::Blocked);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_persistent_protection_keeps_the_original_recipient_clock() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    for (item, life) in [
        (Item::Angel, 4000u32),
        (Item::GoldShield, 2500),
        (Item::ProtectShield, 4000),
    ] {
        let mut cars = field();
        let mut game = ItemState::new(3, 1, 42);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        let media = &mut bank.media;
        media.last_sound = None;
        media.poses[0] = cars[0].anchor;
        let key = format!("{}-hit", item.name());
        for now in [0, 496, 512, life.div_ceil(16) * 16] {
            game.tick(
                &bank.rules,
                &cars,
                now,
                (now / 16).into(),
                0,
                fixed_destination,
            )?;
            cars[0].pressed = false;
            let view = game.presentation();
            media.accept_view(view.clone(), now);
            if now == 0 {
                assert_eq!(
                    media.cues,
                    [item.name().to_owned(), format!("{key}:target")]
                );
                media.cues.clear();
            }
            media.accept_view(view, now);
            assert!(media.cues.is_empty());
            let start = media.placement(&key, 0, now).and_then(|(_, at)| at);
            assert_eq!(start, (now < life).then_some(0), "{item:?} {now}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_team_angel_filters_converted_devil_at_launch() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for swapped in [false, true] {
        let mut cars = field();
        for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
            car.team = Some(team);
        }
        let (devil, angel) = if swapped {
            cars.swap(0, 1);
            cars[0].slot = 0;
            cars[1].slot = 1;
            (1, 0)
        } else {
            (0, 1)
        };
        // Keep kart, pose and pickup order with each driver when swapping seats.
        let mut karts = vec![1; 3];
        karts[devil] = 1511;
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            karts,
            &[cars[angel].pos, cars[devil].pos],
            true,
            Purpose::Grid,
        )?;
        let mut picked = ItemState::new(3, 2, 1870);
        picked.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(picked.cars[devil].slot, Some(Item::NewDevil));
        assert_eq!(picked.cars[angel].slot, Some(Item::Angel));
        for (devil_step, angel_step) in [(2, 1), (1, 1), (1, 2)] {
            let mut game = picked.clone();
            for step in [1, 2] {
                cars[devil].pressed = step == devil_step;
                cars[angel].pressed = step == angel_step;
                game.tick(
                    &bank.rules,
                    &cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )?;
            }
            let view = game.presentation();
            for (owner, item) in [(devil, Item::NewDevil), (angel, Item::Angel)] {
                assert_eq!(
                    view.cues
                        .iter()
                        .filter(|e| e.owner == owner && e.item == Some(item) && e.phase == "use")
                        .count(),
                    1
                );
            }
            let recipients: Vec<_> = game
                .casts
                .iter()
                .filter(|c| c.item == Item::NewDevil && c.phase == "pre")
                .map(|c| c.target)
                .collect();
            let expected = if devil_step < angel_step {
                vec![angel, 2]
            } else {
                vec![]
            };
            assert_eq!(
                recipients, expected,
                "swapped={swapped} devil={devil_step} angel={angel_step}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_item_cube_placements() -> Result<(), String> {
    use openkart_resources::track_admission::{run_graph, story_cubes};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut ids = client.available_ids(crate::AssetKind::Track)?;
    for path in client.entries_with_prefix("track_")? {
        let parts: Vec<_> = path.split('/').collect();
        if let [_, id, file] = parts.as_slice() {
            if file.eq_ignore_ascii_case("track_xmas.1s") {
                ids.push(format!("{id}:track_xmas"));
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    let (mut with, mut fixed, mut movable) = (0, 0, 0);
    let mut movable_tracks = BTreeSet::new();
    let mut tagged_fixed = 0;
    for id in &ids {
        let read = client.read_track(id)?;
        let graph = openkart_resources::parse_track(&read.bytes)?;
        let cubes = story_cubes(&graph)?;
        with += usize::from(!cubes.is_empty());
        fixed += cubes.len();
        for index in graph.root_course().ok_or("missing course")?.placement_ids() {
            let arg = serde_json::json!({"objectId":index});
            if run_graph(&graph, "admissionMovableType", &arg)? == "itemCube" {
                // The property is shared with some ordinary ToItemCube
                // placements. Count those only in the fixed layout.
                if graph.object(index).ok_or("missing placement")?["kind"] == "ToItemCube" {
                    tagged_fixed += 1;
                    continue;
                }
                assert!(graph.authored_movable_pose(index).is_some(), "{id} {index}");
                movable += 1;
                movable_tracks.insert(id);
            }
        }
    }
    eprintln!(
        "tracks={} with_fixed={with} fixed={fixed} movable={movable}",
        ids.len()
    );
    // Track the two placement kinds separately. Room admission currently
    // blocks movable cubes, even on courses that also have fixed markers.
    assert_eq!((ids.len(), with, fixed), (456, 209, 9463));
    assert_eq!((movable_tracks.len(), movable, tagged_fixed), (12, 94, 8));
    Ok(())
}
