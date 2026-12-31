use super::*;

#[test]
fn shield_launch_and_refresh_reject_step_overflow_atomically() -> Result<(), String> {
    let rules = test_rules(Item::Shield);
    let mut cars = field();
    cars[1].pressed = true;
    let mut game = ItemState::new(3, 0, 90);
    game.cars[1].slot = Some(Item::Shield);
    let last = u64::MAX - steps(3000);
    let before = game.clone();
    let result = game.tick(&rules, &cars, 1504, last + 1, 0, fixed_destination);
    assert!(matches!(result, Err("Item phase deadline overflow")));
    assert_eq!(game, before);
    game.tick(&rules, &cars, 1504, last, 0, fixed_destination)?;
    assert_eq!(game.cars[1].shield_expiry(), u64::MAX);
    cars[1].pressed = false;
    let before = game.clone();
    let result = game.tick(&rules, &cars, 1520, u64::MAX, 0, fixed_destination);
    assert!(matches!(result, Err("Item phase deadline overflow")));
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn overlapping_shields_keep_cast_order_owner_and_expiry() -> Result<(), String> {
    use Item::*;
    let mut rules = test_rules(WaterFly);
    for (item, use_ms) in [(Shield, 2000), (SuperShield, 3000)] {
        rules.defs.insert(
            item.name().into(),
            Definition {
                use_ms,
                ..Default::default()
            },
        );
    }
    // A nearer teammate is not the target. Its own shield must stay registered.
    let mut cars = [racer(0, 0.), racer(1, 10.), racer(2, 20.)];
    for car in &mut cars {
        car.team = Some(if car.slot == 2 { 2 } else { 1 });
    }
    rules.gear[2].pet_water_fly = Some(100);
    for (first, second) in [(SuperShield, Shield), (Shield, SuperShield)] {
        let mut game = ItemState::new(3, 0, 17);
        for (step, owner, item) in [
            (0, 2, first),
            (1, 1, SuperShield),
            (2, 2, second),
            (3, 0, WaterFly),
        ] {
            game.cars[owner].slot = Some(item);
            cars[owner].pressed = true;
            game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            cars[owner].pressed = false;
        }
        let second_until = 2 + steps(rules.defs[second.name()].use_ms);
        assert_eq!(
            game.cars[2].shield_expiry(),
            second_until.max(steps(rules.defs[first.name()].use_ms))
        );
        game.tick(&rules, &cars, 97 * 16, 97, 0, fixed_destination)?;
        assert_eq!(
            (game.events[0].target, game.events[0].outcome),
            (2, Outcome::Blocked)
        );
        assert_eq!(game.cars[2].shield_expiry(), second_until);
        assert_eq!(game.cars[1].shield_expiry(), 189);
        let view = game.presentation();
        assert!(view.active.iter().any(|c| c.owner == 2 && c.item == second));
        assert!(!view.active.iter().any(|c| c.owner == 2 && c.item == first));
        game.tick(
            &rules,
            &cars,
            second_until as u32 * 16,
            second_until,
            0,
            fixed_destination,
        )?;
        assert_eq!(game.cars[2].shield_expiry(), 0);
    }
    Ok(())
}

#[test]
fn persistent_protection_starts_with_one_launch_and_parallel_recipients() -> Result<(), String> {
    for item in [Item::Angel, Item::GoldShield, Item::ProtectShield] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.use_ms = 500;
        d.affect_ms = 2400;
        for teams in [false, true] {
            let mut cars = field();
            if teams {
                for (racer, team) in cars.iter_mut().zip([1, 2, 1]) {
                    racer.team = Some(team);
                }
            }
            let targets = if teams && item == Item::Angel {
                vec![0, 2]
            } else {
                vec![2]
            };
            let mut game = ItemState::new(3, 0, 42);
            game.cars[2].slot = Some(item);
            cars[2].pressed = true;
            game.tick(&rules, &cars, 160, 10, 0, fixed_destination)?;
            cars[2].pressed = false;
            let initial = game.presentation();
            let cues: Vec<_> = initial
                .cues
                .iter()
                .map(|e| (e.phase.as_str(), e.target, e.time))
                .collect();
            let expected: Vec<_> = std::iter::once(("use", 2, 160))
                .chain(targets.iter().map(|&target| ("hit", target, 160)))
                .collect();
            assert_eq!(cues, expected, "{item:?} {teams}");
            let checkpoint = game.clone();
            for step in [10, 41, 42, 159, 160] {
                if step != 10 {
                    game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                }
                let view = game.presentation();
                assert!(view.validate(3, step + 1, 0));
                assert!(view.cues.iter().all(|c| c.time == 160));
                let rows: Vec<_> = view
                    .active
                    .iter()
                    .map(|c| (c.phase.as_str(), c.target, c.at, c.until))
                    .collect();
                let expected: Vec<_> = (step < 42)
                    .then_some(("use", 2, 160, 660))
                    .into_iter()
                    .chain(
                        targets
                            .iter()
                            .filter(|_| step < 160)
                            .map(|&target| ("hit", target, 160, 2560)),
                    )
                    .collect();
                assert_eq!(rows, expected, "{item:?} {teams} step {step}");
                if step == 42 {
                    let mut replay = checkpoint.clone();
                    replay.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                    assert_eq!(game, replay);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn parallel_protection_keeps_same_tick_launch_order() -> Result<(), String> {
    let mut rules = test_rules(Item::Shield);
    rules.defs.insert(
        Item::Angel.name().into(),
        Definition {
            use_ms: 500,
            affect_ms: 4000,
            ..Default::default()
        },
    );
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    for (slot, item) in [(0, Item::Shield), (2, Item::Angel)] {
        game.cars[slot].slot = Some(item);
        cars[slot].pressed = true;
    }
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    let view = game.presentation();
    let launches: Vec<_> = view
        .cues
        .iter()
        .filter(|c| c.phase == "use")
        .map(|c| c.owner)
        .collect();
    assert_eq!(launches, [0, 2]);
    Ok(())
}

#[test]
fn persistent_protection_respects_registration_order() -> Result<(), String> {
    use Item::*;
    let mut rules = test_rules(WaterFly);
    for item in [Shield, SirenShield, GoldShield, ProtectShield, Angel] {
        rules.defs.insert(
            item.name().into(),
            Definition {
                use_ms: if item == Shield { 2000 } else { 500 },
                affect_ms: if item == Shield { 0 } else { 2000 },
                duration: BTreeMap::from([("siren", 2000)]),
                ..Default::default()
            },
        );
    }
    for persistent in [GoldShield, ProtectShield, Angel] {
        for single in [Shield, SirenShield] {
            for single_first in [true, false] {
                let mut game = ItemState::new(3, 0, 17);
                let mut cars = [racer(0, 0.), racer(1, 10.), racer(2, 20.)];
                for car in &mut cars {
                    car.team = Some(if car.slot == 0 { 1 } else { 2 });
                }
                let source = if persistent == Angel { 2 } else { 1 };
                let mut uses = [(1, single), (source, persistent)];
                if !single_first {
                    uses.reverse();
                }
                for (t, (seat, item)) in uses
                    .into_iter()
                    .chain([(0, WaterFly), (0, WaterFly)])
                    .enumerate()
                {
                    game.cars[seat].slot = Some(item);
                    cars[seat].pressed = true;
                    game.tick(&rules, &cars, t as u32 * 16, t as u64, 0, fixed_destination)?;
                    cars[seat].pressed = false;
                }
                for t in [96, 97] {
                    game.tick(&rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
                    assert_eq!(game.events[0].outcome, Outcome::Blocked);
                }
                assert_eq!(
                    game.cars[1].shield_expiry() == 0,
                    single_first,
                    "{single:?} {persistent:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn recast_protection_survives_earlier_expiry() -> Result<(), String> {
    use Item::*;
    for (first, second) in [
        (Angel, Angel),
        (GoldShield, GoldShield),
        (ProtectShield, ProtectShield),
        (SirenShield, SirenShield),
        (Angel, GoldShield),
        (GoldShield, ProtectShield),
        (ProtectShield, Angel),
    ] {
        let mut rules = test_rules(WaterFly);
        for item in [first, second] {
            rules.defs.insert(
                item.name().into(),
                Definition {
                    use_ms: 500,
                    affect_ms: if item == SirenShield { 1500 } else { 2000 },
                    duration: BTreeMap::from([("siren", 1500)]),
                    ..Default::default()
                },
            );
        }
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 0);
        // The second protection expires at step 150. The first has gone by step 125.
        for (step, seat, kind) in [
            (0, 0, first),
            (25, 0, second),
            (31, 1, WaterFly),
            (56, 1, WaterFly),
        ] {
            cars[seat].pressed = true;
            game.cars[seat].slot = Some(kind);
            game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            cars[seat].pressed = false;
        }
        for step in [57, 125, 150] {
            game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            if step != 57 {
                let event = game.events.iter().find(|e| e.item == WaterFly).unwrap();
                assert_eq!(event.target, 0);
                assert_eq!(
                    event.outcome,
                    if step == 125 {
                        Outcome::Blocked
                    } else {
                        Outcome::Hit
                    },
                    "{first:?} then {second:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn gold_magnet_loses_the_protection_but_keeps_pulling_on_contact() -> Result<(), String> {
    use Item::*;
    let mut rules = test_rules(SuperMagnet);
    let magnet = rules.defs.get_mut(SuperMagnet.name()).unwrap();
    magnet.use_ms = 3000;
    magnet.affect_ms = 0;
    magnet.duration = BTreeMap::from([("shield", 3000), ("guard", 1000), ("disappear", 500)]);
    rules.defs.extend(test_rules(WaterFly).defs);
    let mut cars = [racer(0, 30.), racer(1, 10.), racer(2, 0.)];
    let mut game = ItemState::new(3, 0, 17);
    game.cars[1].slot = Some(SuperMagnet);
    game.cars[2].slot = Some(WaterFly);
    cars[1].pressed = true;
    cars[2].pressed = true;
    let start = game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
    assert!(matches!(start.as_slice(), [Action::Pull(1, _)]));
    assert_eq!(game.cars[1].shield_expiry(), 189);
    cars[1].pressed = false;
    cars[2].pressed = false;
    let mut replay = game.clone();
    replay.casts.reverse();
    for run in [&mut game, &mut replay] {
        for step in [95u32, 158, 188, 189, 252] {
            let now = step * 16;
            let actions = run.tick(&rules, &cars, now, step.into(), 0, fixed_destination)?;
            assert_eq!(run.cars[1].shield_expiry(), 0);
            if step == 95 {
                assert_eq!(run.events[0].outcome, Outcome::Blocked);
                assert!(run
                    .casts
                    .iter()
                    .any(|c| c.item == SuperMagnet && c.phase == "guard" && c.target == 1));
            }
            assert_eq!(
                matches!(actions.as_slice(), [Action::Pull(1, _)]),
                now < 3016
            );
            assert!(!run
                .events
                .iter()
                .any(|e| e.item == SuperMagnet && e.outcome == Outcome::Hit));
            if now >= 3016 {
                assert!(!run.casts.iter().any(|c| c.item == SuperMagnet));
            }
        }
    }
    Ok(())
}

#[test]
fn consumed_shields_show_guard_and_unused_shields_disappear() -> Result<(), String> {
    for item in [Item::Shield, Item::SuperShield] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.use_ms = 2000;
        d.affect_ms = 0;
        d.duration = BTreeMap::from([("guard", 1000), ("disappear", 500)]);
        rules.defs.extend(test_rules(Item::WaterFly).defs);
        for attacked in [false, true] {
            let mut cars = field();
            let mut game = ItemState::new(3, 0, 42);
            game.cars[0].slot = Some(item);
            game.cars[1].slot = Some(Item::WaterFly);
            cars[0].pressed = true;
            cars[1].pressed = attacked;
            game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[0].pressed = false;
            cars[1].pressed = false;
            let (step, phase, life) = if attacked {
                (95, "guard", 1000)
            } else {
                (126, "disappear", 500)
            };
            let at = step * 16;
            game.tick(&rules, &cars, at, step.into(), 0, fixed_destination)?;
            assert_eq!(game.cars[0].shield_expiry(), 0);
            let c = game.casts.iter().find(|c| c.item == item).unwrap();
            assert_eq!((c.phase, c.impact, c.end), (phase, at, at + life));
            game.tick(
                &rules,
                &cars,
                at + life,
                steps(at + life),
                0,
                fixed_destination,
            )?;
            assert!(!game.casts.iter().any(|c| c.item == item));
        }
    }
    Ok(())
}

#[test]
fn gold_magnet_shield_expires_between_ticks() -> Result<(), String> {
    let mut rules = test_rules(Item::SuperMagnet);
    let d = rules.defs.get_mut("superMagnet").unwrap();
    d.use_ms = 3000;
    d.affect_ms = 0;
    d.duration = BTreeMap::from([("shield", 3000), ("guard", 1000), ("disappear", 500)]);
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(Item::SuperMagnet);
    for now in [16u32, 3015, 3016, 3516] {
        cars[1].pressed = now == 16;
        game.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
        assert_eq!(game.cars[1].shield_expiry() != 0, now < 3016);
        assert_eq!(
            game.casts.iter().any(|c| c.phase == "disappear"),
            now == 3016
        );
    }
    Ok(())
}

#[test]
fn persistent_guards_use_the_full_millisecond_window() -> Result<(), String> {
    for (item, life) in [
        (Item::Angel, 4000),
        (Item::GoldShield, 2500),
        (Item::ProtectShield, 4000),
    ] {
        let mut rules = test_rules(item);
        let def = rules.defs.get_mut(item.name()).unwrap();
        def.use_ms = 500;
        def.affect_ms = life;
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].slot = Some(item);
        for now in [31, 31 + life - 1, 31 + life, 31 + life + 1] {
            cars[0].pressed = now == 31;
            game.tick(
                &rules,
                &cars,
                now,
                (now / TICK_MS).into(),
                0,
                fixed_destination,
            )?;
            let live = now < 31 + life;
            assert_eq!(game.shields.len(), usize::from(live), "{item:?} at {now}");
            assert_eq!(game.angel_active(0), item == Item::Angel && live);
        }
    }
    Ok(())
}

#[test]
fn single_guards_follow_the_item_clock_even_when_the_step_clock_differs() -> Result<(), String> {
    use Item::*;
    for (item, life) in [(Shield, 2000), (SuperShield, 3000), (SirenShield, 2200)] {
        let mut rules = test_rules(item);
        let def = rules.defs.get_mut(item.name()).unwrap();
        def.use_ms = if item == SirenShield { 200 } else { life };
        def.affect_ms = 0;
        if item == SirenShield {
            def.duration.insert("siren", 2000);
        }
        for start in [16, 31] {
            let mut cars = field();
            let mut game = ItemState::new(3, 0, 42);
            game.cars[0].slot = Some(item);
            game.cars[1].shield_until = 500;
            for now in [start, start + life - 1, start + life, start + life + 1] {
                cars[0].pressed = now == start;
                let step = u64::from(now / TICK_MS);
                game.tick(&rules, &cars, now, step, 0, fixed_destination)?;
                let live = now < start + life;
                assert_eq!(game.shields.len(), usize::from(live), "{item:?} at {now}");
                assert_eq!(
                    game.cars[0].shield_expiry() > step,
                    live,
                    "{item:?} at {now}"
                );
                assert_eq!(game.cars[1].shield_until, 500);
            }
        }
    }
    Ok(())
}

#[test]
fn simultaneous_flies_only_roll_for_the_unshielded_contact() -> Result<(), String> {
    check_double_fly(0, true)
}

#[test]
fn double_fly_identifies_the_guard_and_the_unprotected_hit_at_expiry() -> Result<(), String> {
    for target in [0, 2] {
        check_double_fly(target, false)?;
    }
    Ok(())
}

fn check_double_fly(target: usize, pet_blocks: bool) -> Result<(), String> {
    use Item::*;
    let shooters = if target == 0 { [1, 2] } else { [0, 1] };
    for (guard, life, persistent) in [
        (Shield, 2000, false),
        (SuperShield, 3000, false),
        (SirenShield, 2200, false),
        (GoldShield, 2500, true),
        (ProtectShield, 4000, true),
        (Angel, 4000, true),
    ] {
        let mut rules = test_rules(WaterFly);
        rules.defs.insert(
            guard.name().into(),
            Definition {
                use_ms: if persistent { 500 } else { life },
                affect_ms: if persistent { life } else { 0 },
                duration: BTreeMap::from([("guard", 1000), ("disappear", 500)]),
                ..Default::default()
            },
        );
        if guard == SirenShield {
            let d = rules.defs.get_mut(guard.name()).unwrap();
            d.use_ms = 200;
            d.duration.insert("siren", 2000);
        }
        rules.gear[target].pet_water_fly = Some(if pet_blocks { 100 } else { 0 });
        rules.karts[target] = 7;
        rules.bonuses.entry(7).or_default();
        rules
            .defs
            .get_mut(WaterFly.name())
            .unwrap()
            .duration
            .extend([("guard", 500), ("special", 500)]);
        for offset in [-1, 0, 1] {
            let mut cars = [racer(0, 0.), racer(1, 1.), racer(2, 2.)];
            cars[target] = racer(target as u8, 20.);
            for car in &mut cars {
                car.team = Some(if car.slot as usize == target { 1 } else { 2 });
            }
            let mut game = ItemState::new(3, 0, 73);
            let at = (31 + life).checked_add_signed(offset).unwrap();
            let launch = at - rules.defs[WaterFly.name()].use_ms;
            game.cars[target].slot = Some(guard);
            for i in shooters {
                game.cars[i].slot = Some(WaterFly);
            }
            for now in [31, launch] {
                cars[target].pressed = now == 31;
                for i in shooters {
                    cars[i].pressed = now == launch;
                }
                game.tick(
                    &rules,
                    &cars,
                    now,
                    (now / TICK_MS).into(),
                    0,
                    fixed_destination,
                )?;
            }
            let [source] = game.shields.as_slice() else {
                panic!("expected one {guard:?}")
            };
            assert_eq!(
                (source.owner, source.item, source.end_ms),
                (target, guard, 31 + life)
            );
            let source_id = source.cast;
            let ids = shooters.map(|i| {
                game.casts
                    .iter()
                    .find(|c| c.owner == i && c.item == WaterFly && c.target == target)
                    .unwrap()
                    .id
            });
            let mut expected = game.rng;
            let protected = if offset >= 0 {
                0
            } else if persistent {
                2
            } else {
                1
            };
            // Unprotected contacts check the pet, then the kart on a miss.
            // Only the first actual hit gets the two impact rolls.
            let draws = if pet_blocks {
                2 - protected
            } else {
                (2 - protected) * 2 + 2 * usize::from(protected < 2)
            };
            for _ in 0..draws {
                roll(&mut expected, 100);
            }
            for car in &mut cars {
                car.pressed = false;
            }
            let actions = game.tick(
                &rules,
                &cars,
                at,
                (at / TICK_MS).into(),
                0,
                fixed_destination,
            )?;
            assert_eq!(game.rng, expected, "{guard:?} at {at}");
            assert_eq!(game.events.len(), 2);
            for (i, e) in game.events.iter().enumerate() {
                let (outcome, phase) = if i < protected && persistent {
                    (Outcome::Blocked, Some("special"))
                } else if i < protected || pet_blocks {
                    (Outcome::Blocked, Some("guard"))
                } else if i == protected {
                    (Outcome::Hit, Some("hit"))
                } else {
                    (Outcome::Miss, None)
                };
                assert_eq!(
                    (e.owner, e.target, e.item, e.cast, e.outcome),
                    (
                        shooters[i] as u8,
                        target as u8,
                        WaterFly,
                        Some(ids[i]),
                        outcome
                    ),
                    "{guard:?} at {at}"
                );
                assert_eq!(
                    game.casts.iter().find(|c| c.id == ids[i]).map(|c| c.phase),
                    phase
                );
            }
            let hit = !pet_blocks && protected < 2;
            assert_eq!(actions.len(), usize::from(hit));
            if hit {
                let Action::Impact(index) = actions[0] else {
                    panic!("expected fly impact")
                };
                let c = &game.casts[index];
                assert_eq!((c.id, c.target), (ids[protected], target));
            }
            for (i, car) in game.cars.iter().enumerate() {
                assert_eq!(car.hit_until != 0, hit && i == target);
            }
            assert_eq!(game.shields.len(), usize::from(protected == 2));
            if protected == 2 {
                assert_eq!(game.shields[0].cast, source_id);
            } else if !persistent {
                assert_eq!(game.cars[target].shield_expiry(), 0);
                // Siren contact remains independent of its consumed shield.
                if guard == SirenShield {
                    continue;
                }
                let shield = game
                    .casts
                    .iter()
                    .find(|c| c.id == source_id && c.item == guard)
                    .unwrap();
                assert_eq!(
                    shield.phase,
                    if protected == 1 { "guard" } else { "disappear" }
                );
            }
        }
    }
    Ok(())
}

#[test]
fn ordinary_team_angel_protects_active_allies_from_the_rival_fly() -> Result<(), String> {
    use Item::*;
    let mut bank = test_rules(WaterFly);
    bank.ordinary_p3563 = true;
    bank.defs.extend(test_rules(Angel).defs);
    bank.defs.get_mut(Angel.name()).unwrap().affect_ms = 3000;
    let mut cars = [
        racer(0, 0.),
        racer(1, 10.),
        racer(2, 20.),
        racer(3, 30.),
        racer(4, 40.),
    ];
    bank.karts.resize(cars.len(), 0);
    bank.gear.resize(cars.len(), Default::default());
    for (car, team) in cars.iter_mut().zip([1, 1, 2, 2, 2]) {
        car.team = Some(team);
    }
    cars[4].active = false;
    cars[4].finish_ms = Some(900.);
    let mut game = ItemState::for_grid([1, 2, 3, 4, 5], 0, 42);
    game.cars[0].slot = Some(WaterFly);
    game.cars[3].slot = Some(Angel);
    cars[0].pressed = true;
    cars[3].pressed = true;
    game.tick_on_course(&bank, &cars, 960, 60, 0, &mut NoCourse)?;
    let protected: [bool; 5] = std::array::from_fn(|i| game.angel_active(i));
    assert_eq!(protected, [false, false, true, true, false]);
    cars[0].pressed = false;
    cars[3].pressed = false;
    let actions = game.tick_on_course(&bank, &cars, 2464, 154, 0, &mut NoCourse)?;
    assert!(actions.is_empty());
    assert!(game
        .events
        .iter()
        .any(|e| e.item == WaterFly && e.target == 2 && e.outcome == Outcome::Blocked));
    Ok(())
}
