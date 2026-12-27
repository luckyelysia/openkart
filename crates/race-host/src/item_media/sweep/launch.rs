use super::*;

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn observer_item_tracks_follow_the_selected_seat_without_replaying_history() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut media = bank(&mut client)?.media;
    media.spectator = true;
    let mut view = ItemView::default();
    let mut event = |seat, item, phase: &str| {
        let serial = view.cues.len() as u64 + 1;
        view.cues.push(game::PhaseEvent {
            serial,
            item: Some(item),
            phase: phase.into(),
            owner: 1,
            target: 2,
            cast: Some(1),
            time: 0,
            anchor: None,
            cloud_ms: None,
        });
        media.focus = seat;
        media.accept_view(view.clone(), 0);
        // Redelivery on the new camera must not emit a previously filtered cue.
        media.focus = (seat + 1) % 3;
        media.accept_view(view.clone(), 0);
        std::mem::take(&mut media.cues)
    };
    assert!(event(0, Item::Rocket, "use").is_empty());
    assert!(event(1, Item::Rocket, "aiming").is_empty());
    assert_eq!(event(1, Item::Rocket, "use"), ["rocket"]);
    assert_eq!(event(2, Item::Rocket, "use"), ["rocket"]);
    assert!(event(2, Item::Rocket, "warn").is_empty());
    assert_eq!(event(2, Item::Rocket, "hit"), ["rocket-hit"]);
    assert!(event(1, Item::WaterFly, "hit").is_empty());
    assert_eq!(event(2, Item::WaterFly, "hit"), ["waterFly-hit:target"]);
    assert!(event(0, Item::WaterFly, "hit").is_empty());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn same_step_ids_and_post_pass_destinations() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let bank = bank(&mut client)?;
    let mut cars = field();
    cars[1].pressed = true;
    let mut game = ItemState::new(3, 1, 17);
    game.cars[1].slot = Some(Item::Booster);
    game.tick(&bank.rules, &cars, 160, 10, 0, fixed_destination)?;
    assert_eq!(game.events[0].id, 10 << 32);
    // In the next revision of step 10 car 0 has passed car 2.
    cars[0] = racer(0, 24.);
    cars[2].pressed = true;
    game.cars[1].slot = Some(Item::Barricade);
    game.cars[2].slot = Some(Item::WaterBomb);
    let mut samples = vec![];
    game.tick(&bank.rules, &cars, 168, 10, 0, |index, ahead| {
        samples.push((index, ahead));
        Ok([0., -cars[index].distance - ahead, 0.])
    })?;
    assert_eq!(samples, [(0, 70.), (2, 200.)]);
    assert_eq!(
        game.events.iter().map(|e| e.id).collect::<Vec<_>>(),
        [(10 << 32) + 1, (10 << 32) + 2]
    );
    assert_eq!(game.casts[0].from, [0., 0., 94.]);
    assert_eq!(game.casts[1].from, [0., 0., 222.]);
    for item in [Item::WaterBomb, Item::Barricade] {
        game.cars[1].slot = Some(item);
        assert_eq!(
            game.tick(&bank.rules, &cars, 176, 11, 0, |_, _| Err("missing sample"))
                .unwrap_err(),
            "missing sample"
        );
        assert_eq!(game.cars[1].slot, Some(item));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn double_launch_and_optional_audio_are_deterministic() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    bank.media.focus = 1;
    bank.rules
        .bonuses
        .entry(u16::MAX)
        .or_default()
        .chance
        .insert("useTwoRocket".into(), 100);
    bank.media
        .sounds
        .insert("rocket".into(), "test-launch".into());
    let run = |bank: &RaceItems| -> Result<_, String> {
        let mut cars = field();
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 1, 23);
        game.cars[1].slot = Some(Item::Rocket);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        let ids = [game.events[0].id, game.events[1].id];
        assert_ne!(ids[0], ids[1]);
        assert_eq!([game.events[0].target, game.events[1].target], [0, 2]);
        cars[1].pressed = false;
        for (time, step) in [(144, 9), (160, 10)] {
            game.tick(&bank.rules, &cars, time, step, 0, fixed_destination)?;
            let live = serde_json::to_value(game.presentation()).unwrap();
            assert_eq!(live["active"].as_array().unwrap().len(), 2);
            for (i, id) in ids.iter().enumerate() {
                assert_eq!(live["active"][i]["cast"], *id);
                assert_eq!(live["active"][i]["at"], 0);
            }
        }
        let view = game.presentation();
        assert_eq!(
            game.history
                .events
                .iter()
                .filter(|c| c.phase == "use")
                .map(|c| (c.cast, c.time))
                .collect::<Vec<_>>(),
            [(Some(ids[0]), 0), (Some(ids[1]), 0)]
        );
        game.tick(&bank.rules, &cars, 704, 44, 0, fixed_destination)?;
        assert!(game.history.events.iter().any(|c| c.phase == "warn"));
        Ok((view, game.presentation(), game.checksum(45)?))
    };
    let fingerprint = rules_fingerprint(&bank.rules, &bank.motion)?;
    let original = run(&bank)?;
    for _ in 0..2 {
        bank.media.accept_view(original.0.clone(), 160);
    }
    assert_eq!(bank.media.released[1], [15, 15]);
    assert_eq!(bank.media.cues.iter().filter(|k| *k == "rocket").count(), 2);
    bank.media.sounds.clear();
    assert_eq!(rules_fingerprint(&bank.rules, &bank.motion)?, fingerprint);
    assert_eq!(run(&bank)?, original);
    Ok(())
}

#[test]
fn fly_payloads_deduplicate_roles_per_timer_even_in_one_tick() -> Result<(), String> {
    let item = Item::WaterbombFly;
    let rules = test_rules(item);
    let mut cars = field();
    // Two independent carriers can reach the same kart on the same tick.
    cars[2] = racer(2, 0.);
    let mut state = ItemState::new(3, 0, 42);
    for i in [1, 2] {
        cars[i].pressed = true;
        state.cars[i].slot = Some(item);
    }
    state.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    for car in &mut cars {
        car.pressed = false;
    }
    state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    let view = state.presentation();
    assert_eq!(
        view.cues
            .iter()
            .map(|c| (c.phase.as_str(), c.target, c.time))
            .collect::<Vec<_>>(),
        [("countdown", 0, 1504); 2]
    );
    let mut media = ItemMedia::default();
    // The same clip on two roles must still play just once per event.
    for key in ["waterbombFly-countdown", "waterbombFly-countdown:target"] {
        media.sounds.insert(key.into(), "timer.ogg".into());
    }
    media.accept_view(view.clone(), view.now + 250);
    assert_eq!(media.cues.len(), 2);
    assert!(media.released.iter().all(Vec::is_empty));
    media.cues.clear();
    media.accept_view(view.clone(), view.now + 250);
    assert!(media.cues.is_empty());
    media.last_sound = None;
    media.accept_view(view.clone(), view.now + 251);
    assert!(media.cues.is_empty());
    Ok(())
}

pub(super) fn rocket_pair_never_grants_resistance_in_either_pack() -> Result<(), String> {
    for version in [872, 3563] {
        let data =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing pack")?;
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        for teams in [false, true] {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![85, 85],
                &[[1000.; 3]],
                teams,
                Purpose::Grid,
            )?;
            let rules = &mut bank.rules;
            assert_eq!(rules.bonuses[&85].chance.get("useTwoRocket"), Some(&100));
            assert!(!rules.bonuses[&85].chance.contains_key("rocket"));
            let original = rules_fingerprint(rules, &bank.motion)?;
            let chance = &mut rules.bonuses.get_mut(&85).unwrap().chance;
            chance.insert("rocket".into(), 100);
            assert_ne!(original, rules_fingerprint(rules, &bank.motion)?);
            rules.bonuses.get_mut(&85).unwrap().chance.remove("rocket");
            let mut cars = [racer(0, 20.), racer(1, 0.)];
            if teams {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
            }
            let mut game = ItemState::new(2, 1, 42);
            game.cars[1].slot = Some(Item::Rocket);
            cars[1].pressed = true;
            game.tick_on_course(rules, &cars, 0, 0, 0, &mut game::test_fixtures::NoCourse)?;
            assert_eq!(game.casts.len(), 1, "P{version}");
            assert_eq!(
                game.events
                    .iter()
                    .filter(|e| e.outcome == Outcome::Miss)
                    .count(),
                1,
                "P{version}"
            );
            cars[1].pressed = false;
            let step = rules.defs["rocket"].use_ms.div_ceil(16);
            game.tick_on_course(
                rules,
                &cars,
                step * 16,
                step.into(),
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
            assert!(
                game.events
                    .iter()
                    .any(|e| e.item == Item::Rocket && e.target == 0 && e.outcome == Outcome::Hit),
                "P{version}: {:?}",
                game.events
            );
        }
    }
    Ok(())
}

pub(super) fn optional_media_preserves_definitions_and_hit_motion() -> Result<(), String> {
    for version in [872, 3563] {
        let data =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing pack")?;
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        for teams in [false, true] {
            let mut load = |purpose| -> Result<_, String> {
                let mut bank = RaceItems::field_for_grid(
                    &mut client,
                    "village_R01",
                    vec![1; 3],
                    &[[0.; 3]],
                    teams,
                    purpose,
                )?;
                if version == 3563 {
                    bank.load_all_gear(&mut client)?;
                }
                Ok(bank)
            };
            let grid = load(Purpose::Grid)?;
            let story = load(Purpose::Story)?;
            assert!(grid.media.models.is_empty() && grid.media.sounds.is_empty());
            assert!(!story.media.models.is_empty() && !story.media.sounds.is_empty());
            let expected = rules_fingerprint(&grid.rules, &grid.motion)?;
            let actual = rules_fingerprint(&story.rules, &story.motion)?;
            assert!(expected == actual, "P{version} teams={teams}");
            #[cfg(feature = "desktop")]
            {
                let display = load(Purpose::Display)?;
                assert!(display.motion.0.is_empty());
                assert!(!display.media.models.is_empty() && !display.media.sounds.is_empty());
                // Hold the simulation motion constant while comparing the display's definitions.
                assert!(expected == rules_fingerprint(&display.rules, &grid.motion)?);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn lightning_use_and_warnings_start_together_in_race_order() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let bank = bank(&mut client)?;
    let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
    let mut cars = field();
    game.cars[1].slot = Some(Item::Thunderbolt);
    for step in 1..=195 {
        let now = step * 16;
        cars[1].pressed = step == 1;
        game.tick(&bank.rules, &cars, now, step.into(), 0, fixed_destination)?;
        let view = game.presentation();
        let stages = view
            .active
            .iter()
            .filter(|c| c.item == Item::Thunderbolt)
            .map(|c| (c.phase.as_str(), c.target, c.at, c.until))
            .collect::<Vec<_>>();
        let mut expected = vec![];
        if now < 516 {
            expected.push(("use", 1, 16, 516));
        }
        for target in [2, 0] {
            if now < 1016 {
                expected.push(("warn", target, 16, 1016));
            } else if now < 1616 {
                expected.push(("pre", target, 1016, 1616));
            } else if now < 3116 {
                expected.push(("hit", target, 1616, 3116));
            }
        }
        assert_eq!(stages, expected, "t={now}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn scanner_starts_on_press_and_ghost_after_use() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let bank = bank(&mut client)?;
    let mut cars = field();
    for (car, team) in cars.iter_mut().zip([1, 2, 1]) {
        car.team = Some(team);
    }
    let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
    game.cars[2].slot = Some(Item::Scanning);
    game.cars[1].slot = Some(Item::TigerGhost);
    for step in 1..=501 {
        let now = step * 16;
        cars[1].pressed = step == 1;
        cars[2].pressed = step == 1;
        game.tick_on_course(
            &bank.rules,
            &cars,
            now,
            step.into(),
            0,
            &mut game::test_fixtures::NoCourse,
        )?;
        let view = game.presentation();
        for stage in &view.active {
            let (at, until) = match (stage.item, stage.phase.as_str()) {
                (Item::Scanning | Item::TigerGhost, "use") => (16, 516),
                (Item::TigerGhost, "hit") => (516, 7516),
                (Item::Scanning, "hit") => (16, 8016),
                _ => panic!("unexpected {:?} {}", stage.item, stage.phase),
            };
            assert_eq!((stage.at, stage.until), (at, until));
        }
        for slot in [0, 2] {
            assert_eq!(
                view.scanned(slot).is_some(),
                now < 8016,
                "scan {slot} at {now}"
            );
            assert_eq!(
                view.hidden(slot, 1),
                (516..7516).contains(&now),
                "ghost at {now}"
            );
        }
        assert!(view.scanned(1).is_none());
    }
    // Story time can be offset from the simulation tick grid.
    let mut offset = ItemState::new(3, bank.rules.cubes.len(), 42);
    offset.cars[2].slot = Some(Item::Scanning);
    for now in [1512u32, 9504, 9512] {
        cars[2].pressed = now == 1512;
        offset.tick(
            &bank.rules,
            &cars,
            now,
            (now / 16).into(),
            0,
            fixed_destination,
        )?;
        assert_eq!(offset.presentation().scanned(0).is_some(), now < 9512);
    }
    Ok(())
}

pub(super) fn p3563_optional_media_preserves_definitions_and_hit_motion() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing P3563 package")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut load = |purpose| -> Result<_, String> {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1; 3],
                &[[0.; 3]],
                teams,
                purpose,
            )?;
            bank.load_all_gear(&mut client)?;
            Ok(bank)
        };
        let grid = load(Purpose::Grid)?;
        let story = load(Purpose::Story)?;
        assert!(grid.media.models.is_empty() && grid.media.sounds.is_empty());
        assert!(!story.media.models.is_empty() && !story.media.sounds.is_empty());
        let expected = rules_fingerprint(&grid.rules, &grid.motion)?;
        let actual = rules_fingerprint(&story.rules, &story.motion)?;
        assert!(expected == actual, "P3563 teams={teams}");
        #[cfg(feature = "desktop")]
        {
            let display = load(Purpose::Display)?;
            assert!(display.motion.0.is_empty());
            assert!(!display.media.models.is_empty() && !display.media.sounds.is_empty());
            assert!(expected == rules_fingerprint(&display.rules, &grid.motion)?);
        }
    }
    Ok(())
}

pub(super) fn p3563_rocket_pair_never_grants_resistance() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing P3563 package")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut cars = [racer(0, 20.), racer(1, 0.)];
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
        }
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![85, 85],
            &[cars[1].pos],
            teams,
            Purpose::Grid,
        )?;
        let rules = &mut bank.rules;
        assert_eq!(rules.bonuses[&85].chance.get("useTwoRocket"), Some(&100));
        assert!(!rules.bonuses[&85].chance.contains_key("rocket"));
        let original = rules_fingerprint(rules, &bank.motion)?;
        let chance = &mut rules.bonuses.get_mut(&85).unwrap().chance;
        chance.insert("rocket".into(), 100);
        assert_ne!(original, rules_fingerprint(rules, &bank.motion)?);
        rules.bonuses.get_mut(&85).unwrap().chance.remove("rocket");

        let mut found = None;
        for seed in 0..100_000 {
            let mut game = ItemState::new(2, bank.rules.cubes.len(), seed);
            game.tick_on_course(
                &bank.rules,
                &cars,
                0,
                0,
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
            if game.cars[1].slot == Some(Item::Rocket) {
                found = Some(game);
                break;
            }
        }
        let mut game = found.ok_or_else(|| format!("no natural rocket pickup teams={teams}"))?;
        // Ordinary rooms wait 500 ms after pickup before the front slot is usable.
        for step in 1..=32u64 {
            game.tick_on_course(
                &bank.rules,
                &cars,
                (step * 16) as u32,
                step,
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
        }
        cars[1].pressed = true;
        game.tick_on_course(
            &bank.rules,
            &cars,
            33 * 16,
            33,
            0,
            &mut game::test_fixtures::NoCourse,
        )?;
        assert_eq!(game.casts.len(), 1, "P3563 teams={teams}");
        assert_eq!(
            game.events
                .iter()
                .filter(|event| event.outcome == Outcome::Miss)
                .count(),
            1,
            "P3563 teams={teams}"
        );
        cars[1].pressed = false;
        let use_ms = bank.rules.defs["rocket"].use_ms;
        let cast_impact = u64::from(33 * 16 + use_ms);
        assert_eq!(
            u64::from(game.casts[0].impact),
            cast_impact,
            "P3563 teams={teams}"
        );
        let hit_step = cast_impact.div_ceil(16);
        assert!(hit_step > 33, "P3563 teams={teams}");
        for step in 34..hit_step {
            game.tick_on_course(
                &bank.rules,
                &cars,
                (step * 16) as u32,
                step,
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
            assert!(
                !game.events.iter().any(|event| {
                    event.item == Item::Rocket && event.target == 0 && event.outcome == Outcome::Hit
                }),
                "P3563 rocket hit early at step {step}, use_ms={use_ms}"
            );
        }
        game.tick_on_course(
            &bank.rules,
            &cars,
            (hit_step * 16) as u32,
            hit_step,
            0,
            &mut game::test_fixtures::NoCourse,
        )?;
        assert!(
            game.events.iter().any(|event| {
                event.item == Item::Rocket && event.target == 0 && event.outcome == Outcome::Hit
            }),
            "P3563 rocket missed expected hit step {hit_step}, use_ms={use_ms}: {:?}",
            game.events
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P{872,1141,1243,1616,2626,3563}_DATA"]
fn rocket_motion_packs() -> Result<(), String> {
    for version in [872, 1141, 1243, 1616, 2626, 3563] {
        let data =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing pack")?;
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![0, 0],
            &[[1000.; 3]],
            false,
            Purpose::Grid,
        )?;
        for locked in [false, true] {
            let mut cars = [racer(0, if locked { 20. } else { -20. }), racer(1, 0.)];
            let mut game = ItemState::new(2, 1, 42);
            game.cars[1].slot = Some(Item::Rocket);
            bank.media.reset();
            let mut hit = false;
            for step in 0..=100 {
                cars[1].pressed = step == 0;
                cars[1].held = step < 2;
                let now = step * 16;
                game.tick_on_course(
                    &bank.rules,
                    &cars,
                    now,
                    step.into(),
                    0,
                    &mut game::test_fixtures::NoCourse,
                )?;
                hit |= game.events.iter().any(|e| e.outcome == Outcome::Hit);
                let before = (game.rng, game.checksum(step + 1)?);
                let view = game.presentation();
                if step < 2 {
                    assert_eq!(view.aim(1), Some(locked.then_some(0)));
                } else {
                    assert_eq!(view.aim(1), None);
                }
                bank.media.accept_view(view.clone(), now);
                bank.media.accept_view(view, now);
                assert_eq!((game.rng, game.checksum(step + 1)?), before);
                if step == 2 {
                    assert_eq!(game.casts.is_empty(), !locked);
                    assert_eq!(bank.media.released[1], [if locked { 15 } else { 17 }]);
                    bank.media.released[1].clear();
                }
                assert!(bank.media.released.iter().all(Vec::is_empty));
            }
            assert_eq!(hit, locked, "P{version}");
        }
    }
    Ok(())
}

#[test]
fn rocket_motion_distinguishes_an_empty_release_from_a_partial_pair() -> Result<(), String> {
    for (item, paired, locked, expected) in [
        (Item::Rocket, false, false, &[17][..]),
        (Item::Rocket, true, false, &[17]),
        (Item::Rocket, true, true, &[15]),
        (Item::Magnet, false, false, &[]),
    ] {
        let mut rules = test_rules(item);
        if paired {
            rules
                .bonuses
                .entry(0)
                .or_default()
                .chance
                .insert("useTwoRocket".into(), 100);
        }
        let mut cars = [racer(0, if locked { 20. } else { -20. }), racer(1, 0.)];
        cars[1].pressed = true;
        let mut game = ItemState::new(2, 0, 42);
        game.cars[0].shield_until = 200;
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        let view = game.presentation();
        assert!(view.cues.iter().any(|c| c.phase == "misfire"));
        for (focus, spectator) in [(1, false), (0, false), (0, true)] {
            let mut media = ItemMedia {
                focus,
                spectator,
                positions: vec![[0.; 3]; 2],
                ..Default::default()
            };
            media.accept_view(view.clone(), 250);
            media.accept_view(view.clone(), 250);
            assert_eq!(media.released[1], expected);
            assert!(media.released[0].is_empty());
            media.reset();
            media.accept_view(view.clone(), 251);
            assert!(media.released.iter().all(Vec::is_empty));
        }
        if item == Item::Rocket && !paired {
            let mut story = ItemMedia {
                story: true,
                ..Default::default()
            };
            story.accept_view(view.clone(), 0);
            assert_eq!(story.released[1], [15]);
        }
        if locked {
            cars[1].pressed = false;
            game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
            assert_eq!(game.events[0].outcome, Outcome::Blocked);
            let mut media = ItemMedia::default();
            media.accept_view(game.presentation(), 1504);
            assert!(media.released.iter().all(Vec::is_empty));
        }
    }
    Ok(())
}

#[test]
fn skipped_rocket_frames_preserve_release_order_and_ignore_cancellation() -> Result<(), String> {
    let rules = test_rules(Item::Rocket);
    let mut cars = [racer(0, -20.), racer(1, 0.)];
    let mut game = ItemState::new(2, 0, 42);
    for step in 0..=3 {
        cars[1].pressed = step != 1;
        cars[1].held = step == 0;
        cars[1].cancel = step == 1;
        if cars[1].pressed {
            game.cars[1].slot = Some(Item::Rocket);
        }
        if step == 3 {
            cars[0] = racer(0, 20.);
        }
        game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
        if step == 1 {
            assert!(!game.history.events.iter().any(|c| c.phase == "misfire"));
        }
    }
    let mut media = ItemMedia::default();
    media.accept_view(game.presentation(), 48);
    assert_eq!(media.released[1], [17, 15]);
    Ok(())
}

#[test]
fn driver_actions_keep_booster_audio_without_a_throw() -> Result<(), String> {
    for item in [Item::Booster, Item::AnimalBooster, Item::Banana] {
        let mut cars = field();
        cars[1].pressed = true;
        let mut state = ItemState::new(3, 0, 42);
        state.cars[1].slot = Some(item);
        let actions = state.tick(&test_rules(item), &cars, 0, 0, 0, fixed_destination)?;
        match item {
            Item::Booster => assert!(matches!(actions.as_slice(), [Action::Boost(1, _)])),
            Item::AnimalBooster => {
                assert!(matches!(actions.as_slice(), [Action::AnimalBoost(1, _)]))
            }
            _ => {}
        }
        let before = (state.rng, state.checksum(1)?);
        let view = state.presentation();
        let mut media = ItemMedia {
            focus: 1,
            positions: vec![[0.; 3]; 3],
            ..Default::default()
        };
        media.sounds.insert(item.name().into(), "launch.ogg".into());
        media.accept_view(view.clone(), 250);
        assert_eq!(media.cues, [item.name()]);
        let mut expected: [Vec<u32>; STORY_SEATS] = Default::default();
        if item == Item::Banana {
            expected[1].push(15);
        }
        assert_eq!(media.released, expected, "{item:?}");
        media.spectator = true;
        media.focus = 2;
        media.accept_view(view.clone(), 250);
        assert_eq!(media.released, expected);
        media.reset();
        media.accept_view(view.clone(), 251);
        assert!(media.released.iter().all(Vec::is_empty));
        media.accept_view(view, 0);
        assert!(media.released.iter().all(Vec::is_empty));
        assert_eq!((state.rng, state.checksum(1)?), before);
    }
    Ok(())
}
