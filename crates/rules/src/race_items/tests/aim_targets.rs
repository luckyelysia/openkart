use super::*;
use Item::*;

const AIMED: [Item; 17] = [
    Rocket,
    Magnet,
    SuperMagnet,
    CokeRocket,
    CokeRocketWorldCup,
    GoldRocket,
    TigerRocket,
    CandyRocket,
    LockdownRocket,
    DinoEggRocket,
    DinoClawRocket,
    Snowman,
    BlockRocket,
    FoxTailRocket,
    DeliveryRocket,
    LionMaskRocket,
    PantherRocket,
];

#[test]
fn equal_aim_scores_keep_the_current_target_until_a_better_one_appears() -> Result<(), String> {
    for item in AIMED {
        let rules = test_rules(item);
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, 40.)];
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].held = true;
        cars[0].pos[0] = 30.;
        for now in [0, 16] {
            cars[1].pressed = now == 0;
            game.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
        }
        assert_eq!(game.presentation().aim(1), Some(Some(2)), "{item:?}");

        // The newcomer is closer and has a lower slot, but both are centered.
        cars[0].pos[0] = 0.;
        game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
        assert_eq!(game.presentation().aim(1), Some(Some(2)), "{item:?}");
        let mut release = game.clone();
        cars[1].held = false;
        release.tick(&rules, &cars, 48, 3, 0, fixed_destination)?;
        assert_eq!(release.casts[0].target, 2, "{item:?}");

        // Staying in the lock cone does not protect an inferior score.
        cars[1].held = true;
        cars[2].pos[0] = 1.;
        game.tick(&rules, &cars, 48, 3, 0, fixed_destination)?;
        assert_eq!(game.presentation().aim(1), Some(Some(0)), "{item:?}");
    }
    Ok(())
}

#[test]
fn only_magnets_and_cola_rockets_can_lock_a_teammate() -> Result<(), String> {
    for item in AIMED {
        let rules = test_rules(item);
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, -20.)];
        cars[0].team = Some(1);
        cars[1].team = Some(1);
        cars[2].team = Some(2);
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].held = true;
        for now in [0, 16] {
            cars[1].pressed = now == 0;
            game.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
        }
        let target =
            matches!(item, Magnet | SuperMagnet | CokeRocket | CokeRocketWorldCup).then_some(0);
        assert_eq!(game.presentation().aim(1), Some(target), "{item:?}");
        cars[1].held = false;
        game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
        assert_eq!(game.casts.first().map(|c| c.target), target, "{item:?}");
    }
    Ok(())
}

#[test]
fn releasing_held_aim_uses_the_last_lock_without_new_candidates() -> Result<(), String> {
    for item in AIMED {
        let rules = test_rules(item);
        for (side, target) in [(1., Some(2)), (7., None), (30., None)] {
            let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, 40.)];
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(item);
            cars[1].held = true;
            cars[0].pos[0] = 30.;
            cars[2].pos[0] = side;
            for now in [0, 16] {
                cars[1].pressed = now == 0;
                game.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
            }
            assert_eq!(game.presentation().aim(1), Some(target), "{item:?} {side}");
            // A centered challenger appears only after the last held sample.
            cars[0].pos[0] = 0.;
            cars[1].held = false;
            game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            assert_eq!(
                game.casts.first().map(|c| c.target),
                target,
                "{item:?} {side}"
            );
            assert_eq!(game.presentation().aim(1), None);
            assert_eq!(game.cars[1].slot, None);
        }
    }
    Ok(())
}

#[test]
fn a_hidden_car_can_still_be_locked_and_targeted() -> Result<(), String> {
    for item in AIMED {
        let rules = test_rules(item);
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, -20.)];
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].invisible_until = 200;
        game.cars[1].slot = Some(item);
        cars[1].held = true;
        for now in [0, 16] {
            cars[1].pressed = now == 0;
            game.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
        }
        assert_eq!(game.presentation().aim(1), Some(Some(0)), "{item:?}");
        cars[1].held = false;
        game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
        assert_eq!(game.casts.first().map(|c| c.target), Some(0), "{item:?}");
    }
    Ok(())
}

#[test]
fn paired_reticles_switch_independently_and_validate_both_targets() -> Result<(), String> {
    let mut rules = test_rules(Rocket);
    rules
        .bonuses
        .entry(0)
        .or_default()
        .chance
        .insert("useTwoRocket".into(), 100);
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(Rocket);
    cars[1].held = true;
    cars[0].pos[0] = 1.;
    cars[2].pos[0] = 30.;
    for now in [0, 16] {
        cars[1].pressed = now == 0;
        game.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
    }
    let view = game.presentation();
    assert_eq!(view.aims[1], Aim::Locked(0));
    assert_eq!(view.secondary_aims[1], Aim::Seeking);

    // A better candidate takes the first lock and frees the other car.
    cars[2].pos[0] = 0.;
    game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
    let view = game.presentation();
    assert_eq!(view.aims[1], Aim::Locked(2));
    assert_eq!(view.secondary_aims[1], Aim::Locked(0));
    let encoded = serde_json::to_value(&view).unwrap();
    let mut restored: ItemView = serde_json::from_value(encoded).unwrap();
    assert_eq!(restored, view);
    assert!(restored.validate(3, 3, 0));
    for bad in [
        Aim::Locked(1),
        Aim::Locked(2),
        Aim::Locked(3),
        Aim::Tracking(2, 0.6f32.to_bits()),
        Aim::Tracking(0, 1f32.to_bits()),
    ] {
        restored.secondary_aims[1] = bad;
        assert!(!restored.validate(3, 3, 0));
    }
    cars[1].cancel = true;
    game.tick(&rules, &cars, 48, 3, 0, fixed_destination)?;
    let idle = game.presentation();
    assert_eq!(idle.secondary_aims[1], Aim::Idle);
    let old = serde_json::to_value(&idle).unwrap();
    assert!(old.get("secondary_aims").is_none());
    assert_eq!(serde_json::from_value::<ItemView>(old).unwrap(), idle);
    let mut orphan = idle;
    orphan.secondary_aims[1] = Aim::Seeking;
    assert!(!orphan.validate(3, 4, 0));
    Ok(())
}

#[test]
fn ordinary_cola_slots_are_spent_without_starting_aim() -> Result<(), String> {
    for item in [CokeRocket, CokeRocketWorldCup] {
        for team in [false, true] {
            let mut cars = field();
            if team {
                cars[1].team = Some(1);
                cars[0].team = Some(2);
                cars[2].team = Some(2);
            }
            let mut rules = test_rules(item);
            rules
                .bonuses
                .entry(0)
                .or_default()
                .firing
                .insert(item.name().into(), ("booster".into(), 100));
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(item);
            game.cars[1].insert(Shield, 2, 500);
            for now in [0, 16] {
                cars[1].held = now == 0;
                cars[1].pressed = now == 0;
                game.tick_on_course(&rules, &cars, now, (now / 16).into(), 0, &mut NoCourse)?;
                assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["shield"]);
                assert_eq!(game.cars[1].usable_at[0], 500);
                assert_eq!(game.presentation().aim(1), None);
                assert!(game.history.events.is_empty());
                assert!(game.casts.is_empty());
            }
        }
    }
    Ok(())
}

#[test]
fn a_hidden_lock_survives_a_centered_challenger_in_either_seat() -> Result<(), String> {
    for item in AIMED {
        if matches!(item, CokeRocket | CokeRocketWorldCup) {
            continue;
        }
        let bank = test_rules(item);
        for (locked, challenger) in [(0, 2), (2, 0)] {
            let mut cars = field();
            cars[locked] = racer(locked as u8, 40.);
            cars[challenger] = racer(challenger as u8, 20.);
            let mut ids = [41, 7, 41];
            ids[locked] = 12;
            let mut game = ItemState::for_grid(ids, 0, 42);
            game.cars[1].slot = Some(item);
            for now in [16, 32, 48, 64] {
                cars[1].pressed = now == 16;
                cars[1].held = now < 64;
                cars[challenger].pos[0] = if now < 48 { 30. } else { 0. };
                if now == 48 {
                    game.cars[locked].invisible_until = 200;
                }
                if now == 64 {
                    cars[locked].pos[0] = 30.;
                }
                game.tick_on_course(&bank, &cars, now, steps(now), 0, &mut NoCourse)?;
                if now == 32 || now == 48 {
                    assert_eq!(game.presentation().aims[1], Aim::Locked(locked), "{item:?}");
                }
            }
            assert_eq!(game.casts[0].target, locked, "{item:?}");
        }
    }
    Ok(())
}

#[test]
fn held_grid_aim_respects_open_range_and_half_width_lock_boundaries() -> Result<(), String> {
    let width = 13.33_f32; // At 100 units forward.
    let half = width / 2.;
    for item in AIMED {
        if matches!(item, CokeRocket | CokeRocketWorldCup) {
            continue;
        }
        let mut bank = test_rules(item);
        if item == SuperMagnet {
            bank.defs
                .get_mut(item.name())
                .unwrap()
                .duration
                .insert("shield", 3000);
        }
        for (forward, side, expected) in [
            (3., 0., Aim::Seeking),
            (3_f32.next_up(), 0., Aim::Locked(0)),
            (300_f32.next_down(), 0., Aim::Locked(0)),
            (300., 0., Aim::Seeking),
            (100., half.next_down(), Aim::Locked(0)),
            (100., half, Aim::Tracking(0, 0.5_f32.to_bits())),
            (
                100.,
                width.next_down(),
                Aim::Tracking(0, (width.next_down() / width).to_bits()),
            ),
            (100., width, Aim::Seeking),
        ] {
            let mut cars = [racer(0, forward.into()), racer(1, 0.)];
            cars[0].pos[0] = side.into();
            let mut game = ItemState::for_grid([12, 41], 0, 42);
            game.cars[1].slot = Some(item);
            game.cars[0].invisible_until = 200;
            for now in [16, 32, 48] {
                cars[1].pressed = now == 16;
                cars[1].held = now < 48;
                if now == 48 {
                    // Only the last held sample may decide whether this fires.
                    cars[0].pos = [0., 0., 20.];
                }
                game.tick_on_course(&bank, &cars, now, steps(now), 0, &mut NoCourse)?;
                assert!(game.cars[1].slot.is_none());
                if now == 32 {
                    assert_eq!(
                        game.presentation().aims[1],
                        expected,
                        "{item:?} {forward} {side}"
                    );
                }
            }
            let locked = expected == Aim::Locked(0);
            assert_eq!(
                game.events[0].outcome,
                if locked { Outcome::Cast } else { Outcome::Miss }
            );
            assert_eq!(
                game.cars[1].shield_expiry() > steps(48),
                locked && item == SuperMagnet
            );
        }
    }
    Ok(())
}

#[test]
fn magnet_pulls_only_the_caster_even_after_its_shield_is_spent() -> Result<(), String> {
    for item in [Magnet, SuperMagnet] {
        let mut bank = test_rules(item);
        let def = bank.defs.get_mut(item.name()).unwrap();
        def.use_ms = 3000;
        def.affect_ms = 0;
        def.duration.extend([("shield", 3000), ("guard", 1000)]);
        bank.defs.extend(test_rules(WaterFly).defs);
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, -10.)];
        let mut game = ItemState::for_grid([12, 41, 7], 0, 42);
        game.cars[0].shield_until = 300;
        game.cars[1].slot = Some(item);
        if item == SuperMagnet {
            game.cars[2].slot = Some(WaterFly);
        }
        for now in [16, 32, 48, 1548, 3047, 3048] {
            cars[1].pressed = now == 16;
            cars[1].held = now < 48;
            cars[2].pressed = now == 48 && item == SuperMagnet;
            if now >= 48 {
                cars[0].pos = [0., 15., 20.];
            }
            let actions = game.tick_on_course(&bank, &cars, now, steps(now), 0, &mut NoCourse)?;
            if (48..3048).contains(&now) {
                assert!(matches!(
                    actions.as_slice(),
                    [Action::Pull(1, [0., 2400., 3200.])]
                ));
            } else {
                assert!(actions.is_empty());
            }
            assert_eq!(game.cars[0].shield_expiry(), 300);
            assert_eq!(
                game.cars[1].shield_expiry() > 0,
                item == SuperMagnet && now == 48
            );
            if now == 1548 && item == SuperMagnet {
                let e = &game.events[0];
                assert_eq!(
                    (e.item, e.target, e.outcome),
                    (WaterFly, 1, Outcome::Blocked)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn ordered_rockets_keep_the_first_equal_score_even_when_the_next_is_closer() -> Result<(), String> {
    let rules = test_rules(Rocket);
    for ordered in [false, true] {
        let mut cars = [racer(0, 0.), racer(1, 80.), racer(2, 40.)];
        let mut game = ItemState::new(3, 0, 42);
        game.ordered_rocket_targets = ordered;
        game.cars[0].slot = Some(Rocket);
        let expected = if ordered { 1 } else { 2 };
        for now in [0, 16, 32] {
            cars[0].pressed = now == 0;
            cars[0].held = now < 32;
            game.tick(&rules, &cars, now, (now / 16).into(), 0, fixed_destination)?;
            if now < 32 {
                assert_eq!(game.presentation().aim(0), Some(Some(expected)));
            }
        }
        assert_eq!(game.casts[0].target, expected);
    }
    Ok(())
}

#[test]
fn ordinary_aim_ties_follow_registration_order_through_release() -> Result<(), String> {
    for item in [Rocket, GoldRocket, TigerRocket, Magnet, SuperMagnet] {
        let mut bank = test_rules(item);
        bank.ordinary_p3563 = true;
        for teams in [false, true] {
            let mut cars = [racer(0, 0.), racer(1, 80.), racer(2, 40.)];
            if teams {
                for car in &mut cars {
                    car.team = Some(if car.slot == 0 { 1 } else { 2 });
                }
            }
            let mut game = ItemState::new(3, 0, 42);
            game.cars[0].slot = Some(item);
            for now in [0, 16, 32] {
                cars[0].pressed = now == 0;
                cars[0].held = now < 32;
                game.tick_on_course(&bank, &cars, now, steps(now), 0, &mut NoCourse)?;
                if cars[0].held {
                    assert_eq!(game.presentation().aim(0), Some(Some(1)), "{item:?}");
                }
            }
            assert_eq!(game.casts[0].target, 1, "{item:?}");
        }
    }
    Ok(())
}

#[test]
fn ordinary_new_press_releases_old_lock_before_checking_the_front_slot() -> Result<(), String> {
    let mut bank = test_rules(Rocket);
    bank.ordinary_p3563 = true;
    bank.defs.extend(test_rules(Shield).defs);
    bank.defs.extend(test_rules(SlotLock).defs);
    for padlocked in [false, true] {
        let mut cars = [racer(0, 0.), racer(1, 40.)];
        let mut game = ItemState::new(2, 0, 42);
        game.cars[0].slot = Some(Rocket);
        game.cars[0].reserve[0] = Some(Shield);
        if padlocked {
            game.cars[1].slot = Some(SlotLock);
        }
        cars[0].held = true;
        for now in [0, 16] {
            cars[0].pressed = now == 0;
            cars[1].pressed = now == 16 && padlocked;
            game.tick_on_course(&bank, &cars, now, steps(now), 0, &mut NoCourse)?;
        }
        assert_eq!(game.presentation().aim(0), Some(Some(1)));
        // A fresh edge fires the saved shot even if the target has moved.
        cars[1].pos[0] = 100.;
        cars[1].pressed = false;
        cars[0].pressed = true;
        game.tick_on_course(&bank, &cars, 32, 2, 0, &mut NoCourse)?;
        assert_eq!(game.presentation().aim(0), None);
        assert!(game.casts.iter().any(|c| c.item == Rocket && c.target == 1));
        assert_eq!(game.cars[0].slot, padlocked.then_some(Shield));
        assert_eq!(game.cars[0].shield_expiry() > 0, !padlocked);
    }
    Ok(())
}

#[test]
fn ordinary_rocket_tracks_the_first_candidate_before_switching_to_a_better_one(
) -> Result<(), String> {
    let mut bank = test_rules(Rocket);
    bank.ordinary_p3563 = true;
    let mut cars = [racer(0, 0.), racer(1, 80.), racer(2, 40.)];
    cars[1].pos[0] = 8.;
    cars[0].held = true;
    cars[0].pressed = true;
    let mut game = ItemState::for_grid([1, 2, 3], 0, 42);
    game.cars[0].slot = Some(Rocket);
    game.tick_on_course(&bank, &cars, 0, 0, 0, &mut NoCourse)?;
    assert!(matches!(game.presentation().aims[0], Aim::Tracking(1, _)));
    cars[0].pressed = false;
    game.tick_on_course(&bank, &cars, 16, 1, 0, &mut NoCourse)?;
    assert_eq!(game.presentation().aim(0), Some(Some(2)));
    cars[0].held = false;
    game.tick_on_course(&bank, &cars, 32, 2, 0, &mut NoCourse)?;
    assert_eq!(game.casts[0].target, 2);
    Ok(())
}
