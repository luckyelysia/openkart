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
