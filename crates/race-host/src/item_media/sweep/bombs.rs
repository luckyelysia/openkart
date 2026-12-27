use super::*;

#[test]
fn simultaneous_bomb_blasts_share_a_sample_but_not_a_sound_event() {
    let mut media = ItemMedia::default();
    let mut view = ItemView::default();
    // These two variants share a sound bank. Merge duplicate roles within
    // one blast, even when both blasts reach the listener at the same time.
    for (serial, item) in [(1, Item::InfectedBomb), (2, Item::PumpkinBomb)] {
        for role in ["", ":owner"] {
            media
                .sounds
                .insert(format!("{}-set{role}", item.name()), "set.ogg".into());
        }
        view.cues.push(game::PhaseEvent {
            serial,
            item: Some(item),
            phase: "set".into(),
            owner: 0,
            target: 0,
            time: 0,
            cast: Some(serial),
            cloud_ms: None,
            anchor: Some([0.; 3]),
        });
    }
    media.accept_view(view.clone(), 250);
    media.accept_view(view, 250);
    assert_eq!(media.cues, ["infectedBomb-set", "pumpkinBomb-set"]);
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn prison_bomb_checks_water_angel_per_receiver_after_shields() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (teams, seed) in [(false, 698), (true, 671)] {
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![64, 341, 1],
            &[[0.; 3]],
            teams,
            Purpose::Story,
        )?;
        let mut cars = field();
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(1);
        }
        let mut game = ItemState::new(3, 1, seed);
        for step in 0..64 {
            cars[1].pressed = step == 1;
            if cars[1].pressed {
                assert_eq!(game.cars[1].slot, Some(Item::PrisonBomb));
            }
            game.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
        }
        for shield in [false, true] {
            let mut state = game.clone();
            if shield {
                state.cars[0].shield_until = 200;
            }
            let mut replay = state.clone();
            let tick =
                |s: &mut ItemState| s.tick(&bank.rules, &cars, 1024, 64, 0, fixed_destination);
            let actions = tick(&mut state)?;
            assert_eq!(actions.len(), tick(&mut replay)?.len());
            assert_eq!(state, replay);
            // One Water Angel draw per unprotected nonzero kart. The
            // ordinary water bomb's resistance roll is not used here.
            let draws = if shield { 1 } else { 2 };
            let expected = (0..draws).fold(game.rng, |seed, _| {
                seed.wrapping_mul(1664525).wrapping_add(1013904223)
            });
            assert_eq!(state.rng, expected);
            assert_eq!(actions.len(), if shield { 1 } else { 2 });
            let mut media = ItemMedia {
                focus: 0,
                sounds: bank.media.sounds.clone(),
                ..Default::default()
            };
            media.accept_view(state.presentation(), state.now);
            media.accept_view(replay.presentation(), state.now);
            let key = "prisonBomb-escape:target";
            assert!(media.sounds[key].ends_with("/trapped.ogg"));
            assert_eq!(
                media.cues.iter().filter(|k| *k == key).count(),
                usize::from(!shield)
            );
            let phase = if shield { "special" } else { "escape" };
            let contact = state.casts.iter().find(|c| c.target == 0).unwrap();
            assert_eq!(contact.phase, phase);
            if !shield {
                assert_eq!((contact.impact, contact.end), (1024, 3024));
                assert!(matches!(
                    bank.motion
                        .command(contact.item, phase, state.now, contact.end - state.now),
                    openkart_simulation::race_driver::ItemReaction::Hit {
                        escape: None,
                        life_ms: 600,
                        recovery: Some((1400, _)),
                        ..
                    }
                ));
            }
            assert!(state
                .casts
                .iter()
                .any(|c| c.target == 2 && c.phase == "hit"));
            assert_eq!(state.cars[0].shield_until, 0);
            assert_eq!(state.cars[0].hit_until == 0, shield);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn paired_bomb_blasts_survive_display_gaps() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let boxes = [[0.; 3], [0., 0., 8.]];
    for (teams, water, fly) in [(false, 698, 1217), (true, 671, 1053)] {
        // The two boxes give the same item. A receiver can convert incoming
        // flies to self-cast timers, or carry the fly's own payload.
        for (karts, seed, pickup, bomb, first, sender) in [
            ([1, 1], water, WaterBomb, WaterBomb, 64, 1),
            ([1, 1173], fly, WaterbombFly, WaterbombFly, 220, 1),
            ([1173, 1], fly, WaterbombFly, WaterbombFly, 220, 0),
            ([1174, 1], fly, WaterFly, TimeBomb, 314, 1),
            (
                [1424, 1149],
                fly,
                InfectedWaterFly,
                TimeInfectedBomb,
                314,
                1,
            ),
            ([1627, 1089], fly, SnowWaterFly, TimeSnowBomb, 314, 1),
            ([1, 1], 1900, TimeBomb, TimeBomb, 189, 1),
        ] {
            if pickup == TimeBomb && !teams {
                continue;
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![karts[0], karts[1], 1],
                &boxes,
                teams,
                Purpose::Story,
            )?;
            let mut state = ItemState::new(3, boxes.len(), seed);
            let receiver = 1 - sender;
            let mut cars = [racer(0, 0.), racer(1, 0.), racer(2, -15.)];
            cars[receiver] = racer(receiver as u8, 20.);
            if teams {
                cars[receiver].team = Some(1);
                cars[sender].team = Some(2);
                cars[2].team = Some(2);
            }
            let tick = |s: &mut ItemState, cars: &[Racer], step: u32| {
                s.tick(
                    &bank.rules,
                    cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )
            };
            for step in 0..first {
                if step == 5 {
                    let team = cars[sender].team;
                    cars[sender] = racer(sender as u8, 8.);
                    cars[sender].team = team;
                }
                cars[sender].pressed = matches!(step, 1 | 6);
                if cars[sender].pressed {
                    assert_eq!(state.cars[sender].slot, Some(pickup));
                }
                tick(&mut state, &cars, step)?;
            }
            let mut replay = state.clone();
            let mut views = vec![state.presentation()];
            for step in first..=first + 5 {
                tick(&mut state, &cars, step)?;
                tick(&mut replay, &cars, step)?;
                assert_eq!(state, replay);
                let view = state.presentation();
                assert!(view.validate(3, step + 1, boxes.len()));
                views.push(view);
            }
            let last = views.last().unwrap();
            let times = last
                .cues
                .iter()
                .filter(|c| c.item == Some(bomb) && c.phase == "set")
                .map(|c| c.time)
                .collect::<Vec<_>>();
            // Independent fuses start on presses at 16 and 96 ms. A fly
            // converted to a timer starts its fuse at the 2016 ms impact.
            let onset: u32 = match (pickup, bomb) {
                (WaterBomb, _) => 1016,
                (TimeBomb, _) => 3016,
                (WaterbombFly, WaterbombFly) => 3520,
                _ => 5016,
            };
            assert_eq!(times, [onset, onset + 80], "{pickup:?} -> {bomb:?}");
            assert_eq!(onset.div_ceil(16), first);
            let (key, listener) = if bomb == WaterbombFly {
                assert!(!bank.media.sounds.contains_key("waterbombFly-set"));
                ("waterbombFly-set:target".to_owned(), receiver)
            } else {
                (
                    format!("{}-set", bomb.name()),
                    if pickup == bomb { sender } else { receiver },
                )
            };
            assert!(bank.media.sounds[&key].ends_with("/set.ogg"));
            for focus in 0..3 {
                let fresh = || ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                for (skip, drain) in [(false, true), (false, false), (true, true)] {
                    let mut media = fresh();
                    let mut cues = vec![];
                    for view in &views {
                        if skip && view.now != views[0].now && view.now != last.now {
                            continue;
                        }
                        media.accept_view(view.clone(), view.now);
                        if drain {
                            cues.append(&mut media.cues);
                        }
                    }
                    cues.append(&mut media.cues);
                    let count = cues.iter().filter(|k| **k == key).count();
                    assert_eq!(
                        count,
                        if focus == listener { 2 } else { 0 },
                        "{teams} {pickup:?} {focus} {skip} {drain}"
                    );
                    for view in &views {
                        media.accept_view(view.clone(), view.now);
                    }
                    assert!(media.cues.is_empty());
                    assert!(media.released.iter().all(Vec::is_empty));
                }
                // Keep the 250 ms sound limit relative to each true event,
                // even when the display observes it later in the step.
                for age in [162, 163, 170, 171, 242, 243, 250, 251] {
                    let expected = [onset, onset + 80]
                        .into_iter()
                        .filter(|&t| last.now + age <= t + 250)
                        .count();
                    let mut media = fresh();
                    media.accept_view(last.clone(), last.now + age);
                    assert_eq!(
                        media.cues.iter().filter(|k| **k == key).count(),
                        if focus == listener { expected } else { 0 }
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn double_lockdown_timers_survive_display_gaps() -> Result<(), String> {
    use openkart_simulation::race_driver::ItemReaction;
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (teams, seed) in [(false, 98), (true, 398)] {
        let boxes = [[0.; 3], [0., 0., 8.]];
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 843, 1],
            &boxes,
            teams,
            Purpose::Story,
        )?;
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, -15.)];
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        // Two pickups transform into shots at the same driver, 80 ms apart.
        let mut state = ItemState::new(3, boxes.len(), seed);
        for step in 0..=94 {
            if step == 5 {
                let team = cars[1].team;
                cars[1] = racer(1, 8.);
                cars[1].team = team;
            }
            cars[1].pressed = step == 1 || step == 6;
            if cars[1].pressed {
                assert_eq!(state.cars[1].slot, Some(Item::LockdownRocket));
            }
            state.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
        }
        // Move a third driver into both pulses after the shots have locked.
        // In team mode this driver is on the launcher's team.
        cars[2] = racer(2, 25.);
        cars[2].team = cars[1].team;
        let saved = state.clone();
        let mut views = vec![];
        let mut impacts = vec![];
        for step in 95..=132 {
            let actions = state.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
            for action in actions {
                if let Action::Impact(i) = action {
                    let c = &state.casts[i];
                    impacts.push((step, c.target, c.phase));
                    if c.phase == "sub" {
                        assert!(matches!(
                            bank.motion.command(c.item, c.phase, state.now, c.end - state.now),
                            ItemReaction::LockdownDrag(Some(end)) if end == state.now + 3000
                        ));
                    }
                }
            }
            views.push(state.presentation());
        }
        assert_eq!(impacts, [(127, 0, "hit"), (127, 2, "sub"), (132, 2, "sub")]);
        let timers: Vec<_> = views[5]
            .active
            .iter()
            .filter(|c| c.item == Item::LockdownRocket && c.phase == "countdown")
            .map(|c| (c.cast, c.target, c.at))
            .collect();
        assert_eq!(timers.len(), 2);
        assert_ne!(timers[0].0, timers[1].0);
        assert_eq!((timers[0].1, timers[1].1), (0, 0));
        assert_eq!(timers[1].2 - timers[0].2, 80);
        let last = views.last().unwrap();
        let shield = "lockdownRocket-empIgnore";
        let media = &mut bank.media;
        media.poses = cars.iter().map(|car| car.anchor).collect();
        media.accept_view(last.clone(), last.now);
        assert_eq!(media.models[shield], media.models["lockdownRocket-guard"]);
        assert_eq!(
            media.sounds["lockdownRocket-empIgnore:target"],
            "sound_/fx/item/lockdownRocket/shield.ogg"
        );
        assert_eq!(
            media.sounds["lockdownRocket-sub:target"],
            "sound_/fx/item/lockdownRocket/shock.ogg"
        );
        for (i, at) in [2032, 2112].into_iter().enumerate() {
            assert_eq!(
                media.placement(shield, i, last.now),
                Some((place_world_matrix(cars[1].anchor), Some(at)))
            );
        }

        let mut replay = saved;
        for (step, view) in (95..=132).zip(&views) {
            replay.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
            assert_eq!(&replay.presentation(), view);
        }
        assert_eq!(state, replay);
        for (focus, expected) in [(0, [2, 2, 0, 0]), (1, [2, 2, 0, 2]), (2, [0, 0, 2, 0])] {
            // Compare drained, accumulated and skipped display frames.
            for (skip, drain) in [(false, true), (false, false), (true, true)] {
                let mut media = ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                let mut cues = vec![];
                for (step, view) in (95..=132).zip(&views) {
                    if skip && !matches!(step, 100 | 132) {
                        continue;
                    }
                    media.accept_view(view.clone(), view.now);
                    if drain {
                        cues.append(&mut media.cues);
                    }
                }
                cues.append(&mut media.cues);
                let counts = [
                    "lockdownRocket-countdown",
                    "lockdownRocket-set",
                    "lockdownRocket-sub:target",
                    "lockdownRocket-empIgnore:target",
                ]
                .map(|key| cues.iter().filter(|k| *k == key).count());
                assert_eq!(counts, expected, "{teams} {focus} {skip} {drain}");
                for view in &views {
                    media.accept_view(view.clone(), view.now);
                }
                assert!(media.cues.is_empty());
                assert!(media.released.iter().all(Vec::is_empty));
            }
        }
    }
    Ok(())
}

#[test]
fn lockdown_shields_merge_roles_only_within_one_contact() {
    let mut view = ItemView::default();
    let mut media = ItemMedia::default();
    // Different launchers, one listener. Even a non-launcher can receive
    // empIgnore. Duplicate role bindings should still yield one key per cue.
    for (i, phase) in ["empShield", "empIgnore", "guard"].into_iter().enumerate() {
        for role in ["", ":target"] {
            media
                .sounds
                .insert(format!("lockdownRocket-{phase}{role}"), "shield.ogg".into());
        }
        view.cues.push(game::PhaseEvent {
            serial: i as u64 + 1,
            item: Some(Item::LockdownRocket),
            phase: phase.into(),
            owner: i + 1,
            target: 0,
            time: 0,
            cast: None,
            cloud_ms: None,
            anchor: None,
        });
    }
    media.accept_view(view.clone(), 250);
    media.accept_view(view.clone(), 250);
    assert_eq!(
        media.cues,
        [
            "lockdownRocket-empShield",
            "lockdownRocket-empIgnore",
            "lockdownRocket-guard"
        ]
    );
    media.cues.clear();
    media.last_sound = None;
    media.accept_view(view, 251);
    assert!(media.cues.is_empty());
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn lockdown_crossfire_keeps_both_shield_contacts() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let boxes = [[-3., 0., 0.], [3., 0., 0.], [-3., 0., 8.], [3., 0., 8.]];
    let path = "sound_/fx/item/lockdownRocket/shield.ogg";
    let own = "lockdownRocket-empIgnore:target";
    let other = "lockdownRocket-empShield:target";
    for (teams, seed) in [(false, 239), (true, 404)] {
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 843, 843],
            &boxes,
            teams,
            Purpose::Story,
        )?;
        for key in [own, other, "lockdownRocket-guard:target"] {
            assert_eq!(bank.media.sounds[key], path);
        }
        let at = |slot, pos: [f64; 3]| {
            let mut car = racer(slot, pos[2]);
            car.pos = pos;
            car.anchor = kart_pose(pos, [1., 0., 0.], [0., 0., 1.], [0., 1., 0.]);
            car.team = teams.then_some(if slot == 0 { 1 } else { 2 });
            car
        };
        for fire in [[1, 1], [1, 6], [6, 1]] {
            let first = if fire[0] <= fire[1] { 1 } else { 2 };
            let last = if fire[0] == fire[1] { 127 } else { 132 };
            let pickup = last - 31;
            let mut cars = [at(0, [0., 0., 20.]), at(1, boxes[0]), at(2, boxes[1])];
            let mut state = ItemState::new(3, boxes.len(), seed);
            let tick = |s: &mut ItemState, cars: &[Racer], step: u32| {
                s.tick(
                    &bank.rules,
                    cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )
            };
            // Each launcher picks up a second box and shields after both locks.
            for step in 0..=126 {
                for i in 1..=2 {
                    if step == pickup {
                        cars[i] = at(i as u8, boxes[i + 1]);
                    }
                    cars[i].pressed = step == fire[i - 1] || step == pickup + 1;
                    if cars[i].pressed {
                        let item = if step == pickup + 1 {
                            Item::Shield
                        } else {
                            Item::LockdownRocket
                        };
                        assert_eq!(state.cars[i].slot, Some(item));
                    }
                }
                tick(&mut state, &cars, step)?;
            }
            assert!(state.cars[1..].iter().all(|c| c.shield_until > 126));
            let mut replay = state.clone();
            let mut views = vec![state.presentation()];
            for step in 127..=last {
                tick(&mut state, &cars, step)?;
                tick(&mut replay, &cars, step)?;
                assert_eq!(state, replay);
                let view: ItemView =
                    serde_json::from_slice(&serde_json::to_vec(&state.presentation()).unwrap())
                        .unwrap();
                assert!(view.validate(3, step + 1, boxes.len()));
                // Only the other driver's pulse consumes a shield.
                assert_eq!(state.cars[first].shield_until == 0, step == last);
                assert_eq!(state.cars[3 - first].shield_until, 0);
                views.push(view);
            }
            for focus in 0..3 {
                let fresh = || ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                let expected = match focus {
                    0 => vec![],
                    i if i == first => vec![own, other],
                    _ => vec![other, own],
                };
                for (skip, drain) in [(false, true), (false, false), (true, true)] {
                    let mut media = fresh();
                    let mut cues = vec![];
                    for view in &views {
                        if skip && view.now != views[0].now && view.now != last * 16 {
                            continue;
                        }
                        media.accept_view(view.clone(), view.now);
                        if drain {
                            cues.append(&mut media.cues);
                        }
                    }
                    cues.append(&mut media.cues);
                    cues.retain(|k| media.sounds[k] == path);
                    assert_eq!(cues, expected, "{teams} {fire:?} {focus} {skip} {drain}");
                    for view in &views {
                        media.accept_view(view.clone(), view.now);
                    }
                    assert!(media.cues.is_empty());
                    assert!(media.released.iter().all(Vec::is_empty));
                }
            }
        }
    }
    Ok(())
}
