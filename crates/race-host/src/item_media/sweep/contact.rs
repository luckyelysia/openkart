use super::*;

#[test]
#[ignore = "requires CN packs P872, P1141, P1243, P1616, P2626 and P3563"]
fn ordinary_siren_contact_and_next_pickup_replay() -> Result<(), String> {
    for version in [872, 1141, 1243, 1616, 2626, 3563] {
        let path = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        for teams in [false, true] {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1; 3],
                &[[1000.; 3]],
                teams,
                Purpose::Grid,
            )?;
            bank.load_items(&mut client, vec!["siren".into()])?;
            let rules = &bank.rules;
            let mut cars = field();
            if teams {
                for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                    car.team = Some(team);
                }
            }
            let mut launch = ItemState::new(3, 1, 42);
            launch.cars[1].slot = Some(Item::Siren);
            cars[1].pressed = true;
            launch.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            cars[0].pos[2] = 1.;
            assert_eq!(launch.rng, 1083814273);
            let start = cars[2].pos;
            for shield in [false, true] {
                let mut before = launch.clone();
                if shield {
                    before.cars[0].shield_until = 30;
                }
                let mut previous = None;
                for _ in 0..2 {
                    let mut state = before.clone();
                    cars[2].pos = start;
                    state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                    let outcome = if shield {
                        Outcome::Blocked
                    } else {
                        Outcome::Hit
                    };
                    assert!(state
                        .events
                        .iter()
                        .any(|e| e.target == 0 && e.item == Item::Siren && e.outcome == outcome));
                    let mut rng = if !shield && matches!(version, 872 | 3563) {
                        378494188
                    } else {
                        launch.rng
                    };
                    assert_eq!(state.rng, rng, "P{version} teams={teams} shield={shield}");
                    cars[2].pos = rules.cubes[0];
                    let (name, _) = rules.draws.choose(&mut rng, &cars, &cars[2]);
                    state.tick(rules, &cars, 32, 2, 0, fixed_destination)?;
                    assert_eq!(state.cars[2].slot.unwrap().name(), name);
                    assert_eq!(state.rng, rng);
                    if let Some(first) = previous.replace(state.clone()) {
                        assert_eq!(state, first);
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn snowman_shrinks_through_protection_without_spending_it() -> Result<(), String> {
    use openkart_simulation::race_driver::ItemReaction;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut cars = field();
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        cars[0].balloon = Some((100, 1));
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 1592, 1],
            &[cars[1].pos],
            teams,
            Purpose::Grid,
        )?;
        bank.rules.gear[0].pet_rocket = Some(100);
        // This rank draws a water bomb with a successful conversion in both modes.
        let mut launch = ItemState::new(3, 1, 868);
        launch.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(launch.cars[1].slot, Some(Item::Snowman));
        cars[1].pressed = true;
        launch.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
        cars[1].pressed = false;
        let step = launch.casts[0].impact.div_ceil(16);
        let at = step * 16;
        assert_eq!(launch.casts[0].target, 0);
        for protection in [Some(Item::Shield), Some(Item::Angel), None] {
            if protection == Some(Item::Angel) && !teams {
                continue;
            }
            let mut before = launch.clone();
            before.cars[0].slot = protection;
            cars[0].pressed = protection.is_some();
            before.tick(&bank.rules, &cars, 160, 10, 0, fixed_destination)?;
            cars[0].pressed = false;
            let shield = before.cars[0].shield_until;
            assert_eq!(shield > u64::from(step), protection == Some(Item::Shield));
            if let Some(item) = protection {
                assert!(before
                    .casts
                    .iter()
                    .any(|c| c.item == item && c.target == 0 && c.end > at));
            }
            for (active, stunned) in [(true, false), (false, false), (true, true)] {
                cars[0].active = active;
                let eligible = active && !stunned;
                let mut state = before.clone();
                if stunned {
                    state.cars[0].hit_until = 200;
                }
                let mut replay = state.clone();
                let tick = |s: &mut ItemState| {
                    s.tick(&bank.rules, &cars, at, step.into(), 0, fixed_destination)
                };
                let actions = tick(&mut state)?;
                assert_eq!(actions.len(), tick(&mut replay)?.len());
                assert_eq!(state, replay);
                let event = state
                    .events
                    .iter()
                    .rev()
                    .find(|e| e.item == Item::Snowman)
                    .unwrap();
                let expected = if eligible {
                    Outcome::Hit
                } else {
                    Outcome::Miss
                };
                assert_eq!((event.owner, event.target, event.outcome), (1, 0, expected));
                assert!(!state.history.events.iter().any(|e| e.phase == "guard"));
                assert_eq!(state.cars[0].shield_until, shield);
                if eligible {
                    let [Action::Impact(i)] = actions.as_slice() else {
                        panic!("missing shrink")
                    };
                    let c = &state.casts[*i];
                    assert_eq!((c.phase, c.end - at), ("hit", 2000));
                    let effect = bank.motion.command(c.item, c.phase, at, c.end - at);
                    assert!(matches!(effect, ItemReaction::Shrink { until } if until == c.end));
                } else {
                    assert!(actions.is_empty());
                }
                assert_eq!(state.cars[0].balloon_ready, 0);
                assert_eq!(state.rng, before.rng);
            }
            cars[0].active = true;
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn teams_equipment_and_late_baseline() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let mut cars = field();
    for (p, t) in cars.iter_mut().zip([1, 2, 1]) {
        p.team = Some(t);
    }
    let mut game = ItemState::new(3, 1, 90);
    game.cars[0].slot = Some(Item::Scanning);
    game.cars[1].slot = Some(Item::WaterFly);
    game.cars[2].slot = Some(Item::TigerGhost);
    cars[0].pressed = true;
    cars[2].pressed = true;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[0].pressed = false;
    cars[2].pressed = false;
    game.tick(&bank.rules, &cars, 512, 32, 0, fixed_destination)?;
    let view = game.presentation();
    assert_eq!(view.scanned(0), Some(vec![vec![], vec![4.], vec![]]));
    assert_eq!(view.scanned(2), view.scanned(0));
    assert!(view.scanned(1).is_none());
    assert!(!view.hidden(0, 2) && view.hidden(1, 2));
    let mut media = ItemMedia::default();
    media.view = view.clone();
    for seat in [0, 1, 2] {
        media.focus = seat;
        media.spectator = false;
        assert_eq!(media.hides_vehicle(2), seat == 1);
        media.spectator = true;
        assert!(media.hides_vehicle(2));
        assert!(!media.hides_vehicle(0));
    }
    let ghost = media
        .view
        .active
        .iter()
        .find(|r| r.item == Item::TigerGhost)
        .unwrap();
    let end = ghost.until;
    media.view.now = end - 1;
    assert!(media.hides_vehicle(2));
    media.view.now = end;
    assert!(!media.hides_vehicle(2));
    assert!(view.validate(3, 33, 1));
    assert!(!view.validate(3, 32, 1));
    let mut wire = serde_json::to_value(&view).unwrap();
    wire["active"][0]["target"] = json!(3);
    let corrupt: ItemView = serde_json::from_value(wire).unwrap();
    assert!(!corrupt.validate(3, 33, 1));
    game.tick(&bank.rules, &cars, 9008, 563, 0, fixed_destination)?;
    assert!(game.presentation().scanned(0).is_none());
    assert!(!game.presentation().hidden(1, 2));

    // A shield used while a rocket is in flight consumes only one hit
    // regardless of the order of the driver and the attacker.
    assert_eq!(bank.rules.defs["shield"].use_ms, 2000);
    for (attacker, victim) in [(0, 1), (1, 0)] {
        let mut cars = field();
        cars[attacker] = racer(attacker as u8, 0.);
        cars[victim] = racer(victim as u8, 20.);
        cars[attacker].pressed = true;
        let mut game = ItemState::new(3, 1, 1);
        game.cars[attacker].slot = Some(Item::Rocket);
        game.cars[victim].slot = Some(Item::Shield);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[attacker].pressed = false;
        cars[victim].pressed = true;
        game.tick(&bank.rules, &cars, 800, 50, 0, fixed_destination)?;
        cars[victim].pressed = false;
        game.tick(&bank.rules, &cars, 912, 57, 0, fixed_destination)?;
        assert!(game
            .casts
            .iter()
            .any(|c| c.item == Item::Shield && !c.hit && c.impact == 2800));
        game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[victim].shield_until, 0);
        let view = game.presentation();
        let shields: Vec<_> = view
            .active
            .iter()
            .filter(|c| c.item == Item::Shield)
            .map(|c| (c.phase.as_str(), c.at, c.until))
            .collect();
        assert_eq!(shields, [("guard", 1504, 2504)]);
        assert_eq!(game.cars[victim].hit_until, 0);
        assert!(game.casts.iter().any(|c| c.phase == "guard"));
    }

    // Headgear does not suppress a successful character bonus.
    cars = field();
    cars[1].pressed = true;
    bank.rules.gear[2].lucci_ufo = 100;
    for chance in [0, 100] {
        bank.rules.gear[2].headband = chance;
        let mut game = ItemState::new(3, 1, 17);
        game.cars[1].slot = Some(Item::Ufo);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.casts[0].phase, "bonus");
        assert_eq!(game.awards, 1);
        #[cfg(feature = "desktop")]
        {
            let media = &mut bank.media;
            let key = media
                .models
                .keys()
                .find(|key| media.lucci_amount(key) == Some(10))
                .unwrap()
                .clone();
            let view = game.presentation();
            media.focus = 2;
            for now in [1504, 1810, 2503, 2504] {
                media.accept_view(view.clone(), now);
                let start = media.placement(&key, 0, now).and_then(|(_, t)| t);
                assert_eq!(start, (now < 2504).then_some(1504));
                assert!(media.placement(&key, 1, now).is_none());
            }
            media.spectator = true;
            assert!(media.placement(&key, 0, 1600).is_none());
            media.spectator = false;
            media.focus = 1;
            assert!(media.placement(&key, 0, 1600).is_none());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn aim_release_defense_and_repeated_traps() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let mut cars = field();
    let mut game = ItemState::new(3, 1, 90);
    game.cars[1].slot = Some(Item::Rocket);
    cars[1].pressed = true;
    cars[1].held = true;
    cars[0].active = false;
    cars[2].active = false;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), Some(None));
    cars[0].active = true;
    cars[1].pressed = false;
    game.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), Some(Some(0)));
    assert_eq!(game.cars[1].slot, None);
    assert!(game.casts.is_empty());
    cars[1].held = false;
    game.tick(&bank.rules, &cars, 32, 2, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), None);
    assert_eq!(game.events[0].outcome, Outcome::Cast);
    assert_eq!(
        game.history
            .events
            .iter()
            .map(|c| c.phase.as_str())
            .filter(|s| matches!(*s, "aiming" | "inrange"))
            .collect::<Vec<_>>(),
        ["aiming", "inrange"]
    );
    // A reset or a finish on the impact step must not spend a balloon.
    cars[0].active = false;
    cars[0].balloon = Some((100, 1));
    assert!(game
        .tick(&bank.rules, &cars, 1536, 96, 0, fixed_destination)?
        .is_empty());
    assert_eq!(game.events[0].outcome, Outcome::Miss);
    assert_eq!(game.cars[0].balloon_ready, 0);

    let mut game = ItemState::new(3, 1, 90);
    cars = field();
    for (i, r) in cars.iter().enumerate() {
        bank.media.poses[i] = r.anchor;
    }
    game.cars[1].slot = Some(Item::WaterBomb);
    game.cars[0].slot = Some(Item::Shield);
    cars[0].pressed = true;
    cars[1].pressed = true;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    game.tick(&bank.rules, &cars, 1008, 63, 0, fixed_destination)?;
    assert_eq!(game.cars[0].shield_until, 0);
    assert_eq!(game.cars[0].hit_until, 0);
    assert!(game.cars[2].hit_until > 63);
    bank.media.accept_view(game.presentation(), 1008);
    assert!(bank.media.placement("waterBomb-special", 0, 1008).is_some());
    assert!(bank
        .media
        .cues
        .iter()
        .any(|k| k.contains("guard") || k.contains("special")));

    let mut game = ItemState::new(3, 1, 90);
    for n in 0..4 {
        game.cars[1].slot = Some(Item::Banana);
        cars[1] = racer(1, -5. * n as f64);
        cars[1].pressed = true;
        game.tick(
            &bank.rules,
            &cars,
            n * 640,
            u64::from(n) * 40,
            0,
            fixed_destination,
        )?;
    }
    game.tick(&bank.rules, &cars, 2560, 160, 0, fixed_destination)?;
    bank.media.accept_view(game.presentation(), 2560);
    #[cfg(feature = "desktop")]
    assert!(bank.media.instances("banana-set") >= 4);
    assert!(bank.media.placement("banana-set", 3, 2560).is_some());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_ground_traps_skip_unrelated_defense_rolls() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        for (kart, item) in [(548, Item::BigBanana), (336, Item::Oil)] {
            let mut cars = field();
            cars[1].distance = 24.;
            if teams {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                cars[2].team = Some(2);
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1457, kart, 1],
                &[cars[1].pos],
                teams,
                Purpose::Grid,
            )?;
            let rules = &bank.rules;
            assert_eq!(rules.bonuses[&1457].chance["banana"], 100);
            let mut start = ItemState::new(3, 1, 8);
            start.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(start.cars[1].slot, Some(item));
            for shield in [false, true] {
                let mut game = start.clone();
                cars[0] = racer(0, 20.);
                cars[0].team = teams.then_some(1);
                if shield {
                    game.cars[0].slot = Some(Item::Shield);
                    cars[0].pressed = true;
                }
                cars[1].pressed = true;
                game.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(game.cars[0].shield_expiry() > 1, shield);
                cars[1].pressed = false;
                cars[0] = racer(0, -2.);
                cars[0].team = teams.then_some(1);
                game.tick(rules, &cars, 512, 32, 0, fixed_destination)?;
                let mut replay = game.clone();
                let rng = game.rng;
                for state in [&mut game, &mut replay] {
                    let actions = state.tick(rules, &cars, 528, 33, 0, fixed_destination)?;
                    assert_eq!(actions.len(), usize::from(!shield));
                }
                assert_eq!(game, replay);
                let expected = if shield {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                };
                assert_eq!(game.events.len(), 1);
                let e = &game.events[0];
                assert_eq!((e.item, e.target, e.outcome), (item, 0, expected));
                assert_eq!(game.cars[0].shield_expiry(), 0);
                assert_eq!(game.cars[0].slot, None);
                assert_eq!(game.awards, 0);
                assert_eq!(game.rng, rng, "{item:?} {teams} {shield}");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn banana_resistance_uses_the_receivers_eat_effect_unless_protected() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for shield in [false, true] {
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1457, 1, 1],
            &[[1000.; 3]],
            false,
            Purpose::Story,
        )?;
        let mut game = ItemState::new(3, 1, 42);
        let mut cars = field();
        game.cars[1].slot = Some(Item::Banana);
        cars[1].pressed = true;
        if shield {
            game.cars[0].slot = Some(Item::Shield);
            cars[0].pressed = true;
        }
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[0].shield_expiry() > 0, shield);
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        assert!(game
            .tick(&bank.rules, &cars, 512, 32, 0, fixed_destination)?
            .is_empty());
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[0].slot, Some(Item::GuideRocket));
        assert_eq!(game.cars[0].shield_expiry(), 0);
        let media = &mut bank.media;
        media.poses[0] = cars[0].anchor;
        media.accept_view(game.presentation(), 512);
        assert!(!media.cues.iter().any(|key| key == "banana-guard:target"));
        assert_eq!(
            media.cues.iter().any(|key| key == "banana-eat:target"),
            !shield
        );
        if shield {
            assert!(game.casts.iter().all(|c| c.item != Item::Banana));
            assert!(game
                .casts
                .iter()
                .any(|c| c.item == Item::Shield && c.phase == "guard"));
        }
        assert_eq!(
            media.placement("banana-eat", 0, 2511),
            (!shield).then_some((place_world_matrix(cars[0].anchor), Some(512)))
        );
        assert!(media.placement("banana-eat", 0, 2512).is_none());
        media.cues.clear();
        media.accept_view(game.presentation(), 528);
        assert!(media.cues.is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_force_zone_respects_protection_and_character_bonus() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let gear = ItemTables::load(&mut client, "village_R01", "ItemIndi", None)?.accessories;
    for (sender, receiver) in [(1407, 153), (1551, 154)] {
        let mut cars = field();
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![receiver, 1, sender],
            &[cars[2].pos],
            false,
            Purpose::Grid,
        )?;
        let rules = &mut bank.rules;
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[2]).0 == "banana"
            })
            .ok_or("missing banana draw")?;
        let mut game = ItemState::new(3, 1, seed);
        game.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[2].slot, Some(Item::ForceZone));
        cars[2].pressed = true;
        game.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
        cars[2].pressed = false;
        for (character, shield, phase) in [
            (1, false, Some("eat")),
            (1, true, None),
            (16, false, Some("eatBonus")),
            (16, true, None),
        ] {
            rules.gear[0] = gear.opponent(
                &json!({"attributes":[{"name":"characterId","value":character.to_string()}]}),
            );
            let mut contact = game.clone();
            if shield {
                contact.cars[0].shield_until = 100;
            }
            assert!(contact
                .tick(rules, &cars, 528, 33, 0, fixed_destination)?
                .is_empty());
            assert_eq!(
                contact.casts.first().map(|c| (c.target, c.phase)),
                phase.map(|p| (0, p))
            );
            assert_eq!(contact.cars[0].shield_expiry(), 0);
            assert_eq!(contact.awards, u32::from(character == 16));
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn flies_arm_the_receivers_timer_after_defenses() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (sender, receiver, fly, timer) in [
            (1, 1174, WaterFly, Some(TimeBomb)),
            (1, 1422, WaterFly, Some(TimeBomb)),
            (1174, 1, WaterFly, None),
            (1, 1189, WaterFly, Some(TimeBomb)),
            (1173, 1423, WaterbombFly, Some(TimeBomb)),
            (1173, 1, WaterbombFly, None),
            (1505, 1, WaterbombFly, None),
            (1149, 1424, InfectedWaterFly, Some(TimeInfectedBomb)),
            (1089, 1627, SnowWaterFly, Some(TimeSnowBomb)),
            (1089, 1174, SnowWaterFly, None),
        ] {
            let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 30.)];
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                // Only the bomb carrier can select the nearer teammate.
                cars[2] = racer(2, 5.);
                cars[2].team = Some(2);
            }
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![receiver, sender, 1],
                &[cars[1].pos],
                team,
                Purpose::Grid,
            )?;
            let rules = &mut bank.rules;
            if fly == WaterbombFly {
                // Ordinary fly and thrown bomb protections are distinct.
                rules.gear[0].pet_water_fly = Some(100);
                rules.gear[0].pet_water_bomb = Some(100);
            }
            let seed = (1..10000)
                .find(|&seed| {
                    let mut rng = seed;
                    rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "waterFly"
                })
                .ok_or("missing water fly draw")?;
            let mut state = ItemState::new(3, 1, seed);
            state.cars[0].slot = Some(Shield);
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[1].slot, Some(fly));
            cars[1] = racer(1, -10.);
            cars[1].team = team.then_some(2);
            cars[1].pressed = true;
            if team && fly == WaterbombFly {
                let mut ally = state.clone();
                ally.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(ally.casts[0].target, 2);
                let step = 1 + rules.defs[fly.name()].use_ms.div_ceil(16);
                cars[1].pressed = false;
                ally.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                assert!(ally
                    .casts
                    .iter()
                    .any(|c| c.phase == "countdown" && c.target == 2));
                cars[1].pressed = true;
                // Keep the independent enemy reward and defense matrix below.
                cars[2].distance = 15.;
            }
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            let step = 1 + rules.defs[fly.name()].use_ms.div_ceil(16);
            let before = state.clone();
            let contact = |state: &mut ItemState, rules: &ItemRules| {
                state.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)
            };
            contact(&mut state, rules)?;
            assert_eq!(state.cars[0].slot, Some(Shield));
            if fly == WaterbombFly {
                let mut blocked = before.clone();
                blocked.cars[0].shield_until = u64::from(step) + 1;
                contact(&mut blocked, rules)?;
                assert_eq!(blocked.events[0].outcome, Outcome::Blocked);
                assert!(!blocked.casts.iter().any(|c| c.phase == "countdown"));
                let mut media = RaceItems::field_for_grid(
                    &mut client,
                    "village_R01",
                    vec![receiver, sender, 1],
                    &[cars[1].pos],
                    team,
                    Purpose::Story,
                )?
                .media;
                assert_eq!(
                    media.sounds["waterbombFly"],
                    "sound_/fx/item/waterbombFly/firing.ogg"
                );
                assert_eq!(
                    media.sounds["waterbombFly-set:target"],
                    "sound_/fx/item/timeFlyBomb/set.ogg"
                );
                // The carrier warns during flight. Only the receiving driver
                // hears the attached payload arm, and only on a real countdown.
                let key = "waterbombFly-countdown:target";
                for (candidate, armed) in [(&state, timer.is_none()), (&blocked, false)] {
                    let view = candidate.presentation();
                    for focus in 0..3 {
                        media.focus = focus;
                        media.last_sound = None;
                        media.cues.clear();
                        media.accept_view(view.clone(), view.now);
                        assert_eq!(
                            media.cues.iter().filter(|c| c.as_str() == key).count(),
                            usize::from(armed && focus == 0),
                        );
                        if armed {
                            assert_eq!(media.cues.len(), usize::from(focus == 0));
                        }
                        media.cues.clear();
                        media.accept_view(view.clone(), view.now);
                        assert!(media.cues.is_empty());
                    }
                }
                // A blocked or converted fly never reaches its own payload blast.
                for mut candidate in [Some(blocked), timer.map(|_| state.clone())]
                    .into_iter()
                    .flatten()
                {
                    let end = step + 1500u32.div_ceil(16);
                    candidate.tick(rules, &cars, end * 16, end.into(), 0, fixed_destination)?;
                    assert!(!candidate
                        .presentation()
                        .cues
                        .iter()
                        .any(|c| { c.item == Some(WaterbombFly) && c.phase == "set" }));
                }
                if timer.is_none() {
                    assert_eq!(media.sounds[key], "sound_/fx/item/timeFlyBomb/firing.ogg");
                }
            }
            if fly == WaterbombFly && timer.is_none() {
                let def = &rules.defs[fly.name()];
                assert_eq!(def.use_ms, 2000);
                let fuse = state.casts.iter().find(|c| c.phase == "countdown").unwrap();
                assert_eq!(fuse.end, step * 16 + 1500);
                let end = step + 1500u32.div_ceil(16);
                let mut moved = [racer(0, 80.), racer(1, -10.), racer(2, 30.)];
                moved[1].team = cars[1].team;
                moved[2].team = cars[2].team;
                moved[0].team = cars[0].team;
                let mut replay = state.clone();
                for run in [&mut state, &mut replay] {
                    for t in [end - 1, end] {
                        run.tick(rules, &moved, t * 16, t.into(), 0, fixed_destination)?;
                        assert_eq!(
                            run.casts
                                .iter()
                                .any(|c| c.phase == "set" && c.from == moved[0].pos),
                            t == end
                        );
                    }
                    assert_eq!(run.events.len(), 1);
                    assert_eq!(
                        (run.events[0].outcome, run.events[0].target),
                        (Outcome::Hit, 0)
                    );
                }
                assert_eq!(state, replay);
                continue;
            }
            let Some(timer) = timer else {
                assert!(state
                    .events
                    .iter()
                    .any(|e| e.item == fly && e.outcome == Outcome::Hit));
                continue;
            };
            assert_eq!(state.events.len(), 1, "{:?}", state.events);
            let event = state.events[0];
            assert_eq!(
                (event.item, event.owner, event.target, event.outcome),
                (timer, 0, 0, Outcome::Cast)
            );
            let mut replay = before.clone();
            contact(&mut replay, rules)?;
            assert_eq!(state, replay);
            let end = step + rules.defs[timer.name()].use_ms.div_ceil(16);
            // The timer travels with the receiver until the fuse expires.
            let mut moved = [racer(0, 80.), racer(1, -10.), racer(2, 30.)];
            moved[1].team = cars[1].team;
            moved[2].team = cars[2].team;
            moved[0].team = cars[0].team;
            state.tick(rules, &moved, end * 16, end.into(), 0, fixed_destination)?;
            assert_eq!(
                state.casts.iter().find(|c| c.phase == "set").unwrap().from,
                moved[0].pos
            );
            assert!(state
                .events
                .iter()
                .any(|e| e.item == timer && e.target == 0 && e.outcome == Outcome::Hit));
            let mut shield = before.clone();
            shield.cars[0].shield_until = u64::from(step) + 1;
            contact(&mut shield, rules)?;
            assert_eq!(shield.cars[0].shield_until, 0);
            assert_eq!(shield.events[0].outcome, Outcome::Blocked);
            if fly == WaterFly {
                rules.gear[0].pet_water_fly = Some(100);
                let mut both = before.clone();
                both.cars[0].shield_until = u64::from(step) + 1;
                contact(&mut both, rules)?;
                assert_eq!(both.cars[0].shield_until, 0);
                assert_eq!(both.events[0].outcome, Outcome::Blocked);
                assert!(!both.casts.iter().any(|c| c.item == timer));

                let mut pet = before;
                contact(&mut pet, rules)?;
                assert_eq!(pet.events[0].outcome, Outcome::Blocked);
                assert!(!pet.casts.iter().any(|c| c.item == timer));
            }
        }
    }
    Ok(())
}
