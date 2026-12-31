use super::*;

#[test]
fn story_npc_cast_bypasses_inventory_and_keeps_the_players_item() -> Result<(), String> {
    let rules = test_rules(Item::Booster);
    let mut cars = [racer(0, 20.), racer(1, 0.)];
    cars[1].parameters = ItemParameters::STORY_NPC;
    let mut state = ItemState::new(2, 0, 19);
    state.story_ai = Some(StoryAi::new(4, false, "Booster"));
    state.cars[0].slot = Some(Item::Shield);
    for now in [8, 3008, 3016, 3032] {
        let actions = state.tick(
            &rules,
            &cars,
            now,
            u64::from(now / 16),
            0,
            fixed_destination,
        )?;
        if now == 3016 {
            assert!(matches!(actions.as_slice(), [Action::Boost(1, 3000)]));
            assert_eq!(state.events.len(), 1);
            let event = state.events[0];
            assert_eq!(
                (event.owner, event.target, event.item, event.outcome),
                (1, 1, Item::Booster, Outcome::Cast)
            );
        } else {
            assert!(actions.is_empty());
            assert!(state.events.is_empty());
        }
        assert_eq!(state.cars[0].slot, Some(Item::Shield));
        assert_eq!(state.cars[1].slot, None);
    }
    Ok(())
}

mod slot_timing {
    use super::*;

    fn tick(
        grid: bool,
        game: &mut ItemState,
        rules: &ItemRules,
        cars: &[Racer],
        now: u32,
    ) -> Result<(), String> {
        let step = u64::from(now / 16);
        if grid {
            game.tick_on_course(rules, cars, now, step, 0, &mut NoCourse)?;
        } else {
            game.tick(rules, cars, now, step, 0, fixed_destination)?;
        }
        Ok(())
    }

    fn setup() -> (ItemRules, [Racer; 3], ItemState) {
        let mut cars = field();
        cars[2].active = false;
        let mut rules = test_rules(Item::Rocket);
        rules.draws = Draws::list(&["rocket".into()]);
        rules.cubes.push(cars[1].pos);
        rules.cube_ms = 3000;
        (rules, cars, ItemState::new(3, 1, 90))
    }

    #[test]
    fn cube_cooldown_overflow_rolls_back_pickup_and_random_draws() -> Result<(), String> {
        let (rules, cars, mut game) = setup();
        let last = u64::MAX - steps(rules.cube_ms);
        let before = game.clone();
        let result = game.tick(&rules, &cars, 1504, last + 1, 0, fixed_destination);
        assert!(matches!(result, Err("Item phase deadline overflow")));
        assert_eq!(game, before);
        game.tick(&rules, &cars, 1504, last, 0, fixed_destination)?;
        assert_eq!(game.ready[0], u64::MAX);
        assert_eq!(game.cars[1].slot, Some(Item::Rocket));
        Ok(())
    }

    #[test]
    fn pickup_always_draws_once_for_selection_and_once_for_conversion() -> Result<(), String> {
        for grid in [false, true] {
            let (mut rules, cars, game) = setup();
            let mut after = game.rng;
            roll(&mut after, 1);
            let chance = roll(&mut after, 100);
            for (probability, expected) in [
                (None, Item::Rocket),
                (Some(chance), Item::Rocket),
                (Some(chance + 1), Item::Booster),
            ] {
                let mut game = game.clone();
                if let Some(p) = probability {
                    let bonus = rules.bonuses.entry(rules.karts[1]).or_default();
                    bonus
                        .transforms
                        .insert("rocket".into(), ("booster".into(), p));
                    // A successful conversion cannot trigger another one.
                    bonus
                        .transforms
                        .insert("booster".into(), ("shield".into(), 100));
                }
                tick(grid, &mut game, &rules, &cars, 0)?;
                assert_eq!(game.cars[1].slot, Some(expected));
                assert_eq!(game.rng, after);
            }
        }
        Ok(())
    }

    #[test]
    fn ordinary_full_slots_consume_the_box_without_drawing() -> Result<(), String> {
        for capacity in 1..=3 {
            let (rules, mut cars, mut game) = setup();
            cars[1].parameters.capacity = capacity;
            for item in [Item::Shield, Item::Booster, Item::Mine]
                .into_iter()
                .take(capacity)
            {
                assert!(game.cars[1].insert(item, capacity, 0));
            }
            let before = game.cars[1];
            let seed = game.rng;
            tick(true, &mut game, &rules, &cars, 0)?;
            assert_eq!(game.cars[1], before);
            assert_eq!(game.rng, seed);
            assert_eq!(game.ready, [steps(rules.cube_ms)]);
            assert!(game.events.is_empty());
        }
        Ok(())
    }

    #[test]
    fn shared_cola_icon_keeps_the_converted_item_through_consumption() -> Result<(), String> {
        for item in [Item::CokeRocket, Item::CokeRocketWorldCup] {
            let (mut rules, mut cars, mut game) = setup();
            rules
                .bonuses
                .entry(rules.karts[1])
                .or_default()
                .transforms
                .insert("rocket".into(), (item.name().into(), 100));
            tick(true, &mut game, &rules, &cars, 0)?;
            let seed = game.rng;
            for now in [499, 500, 501] {
                let mut attempt = game.clone();
                tick(true, &mut attempt, &rules, &cars, now)?;
                let view = attempt.presentation();
                assert_eq!(view.slots[1].0[0], if now >= 500 { 30. } else { -1. });
                assert_eq!(view.pickups[1], (now < 500).then_some(30));
                assert_eq!(attempt.cars[1].slot, Some(item));
                cars[1].pressed = true;
                cars[1].held = true;
                tick(true, &mut attempt, &rules, &cars, now)?;
                cars[1].pressed = false;
                cars[1].held = false;
                assert_eq!(attempt.cars[1].slot, (now < 500).then_some(item));
                assert_eq!(attempt.presentation().aim(1), None);
                assert!(attempt.casts.is_empty());
                assert_eq!(attempt.rng, seed);
                if now >= 500 {
                    assert_eq!(attempt.events.len(), 1);
                    assert_eq!(
                        (attempt.events[0].item, attempt.events[0].outcome),
                        (item, Outcome::Miss)
                    );
                }
            }
        }
        Ok(())
    }

    fn press_at_box(full: bool) -> Result<(), String> {
        for grid in [false, true] {
            let (mut rules, mut cars, mut game) = setup();
            rules.draws = Draws::list(&["booster".into()]);
            if full {
                cars[1].parameters.capacity = 1;
            }
            game.cars[1].slot = Some(Item::Rocket);
            cars[1].pressed = true;
            cars[1].held = true;
            tick(grid, &mut game, &rules, &cars, 0)?;
            assert_eq!(game.events.len(), usize::from(!full));
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
            let reserve = if full { None } else { Some(Item::Booster) };
            assert_eq!(game.cars[1].slot, reserve);
            cars[1].pressed = false;
            tick(grid, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
            cars[1].held = false;
            tick(grid, &mut game, &rules, &cars, 32)?;
            assert_eq!(game.events.len(), 1);
            assert_eq!(game.events[0].outcome, Outcome::Cast);
            assert_eq!(game.events[0].item, Item::Rocket);
            assert_eq!(game.cars[1].slot, reserve);
        }
        Ok(())
    }

    #[test]
    fn full_contact() -> Result<(), String> {
        press_at_box(true)
    }

    #[test]
    fn reserve_pickup() -> Result<(), String> {
        press_at_box(false)
    }

    #[test]
    fn new_front_needs_a_fresh_press_when_ready() -> Result<(), String> {
        for grid in [false, true] {
            let (rules, mut cars, mut game) = setup();
            cars[1].pressed = true;
            cars[1].held = true;
            tick(grid, &mut game, &rules, &cars, 100)?;
            assert_eq!(game.cars[1].slot, Some(Item::Rocket));
            assert_eq!(game.presentation().aim(1), None);
            cars[1].pressed = false;
            cars[1].held = false;
            tick(grid, &mut game, &rules, &cars, 116)?;
            cars[1].pressed = true;
            cars[1].held = true;
            if grid {
                tick(grid, &mut game, &rules, &cars, 599)?;
                assert_eq!(game.presentation().aim(1), None);
                let mut held = game.clone();
                cars[1].pressed = false;
                tick(grid, &mut held, &rules, &cars, 600)?;
                assert_eq!(held.presentation().aim(1), None);
                cars[1].pressed = true;
            }
            tick(grid, &mut game, &rules, &cars, if grid { 600 } else { 132 })?;
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
        }
        Ok(())
    }

    #[test]
    fn adjacent_grid_cubes_grant_distinct_slots_in_one_contact_pass() -> Result<(), String> {
        for teams in [false, true] {
            let (mut rules, mut cars, _) = setup();
            rules.ordinary_p3563 = true;
            rules.cubes = vec![[-1., 0., 0.], [1., 0., 0.]];
            if teams {
                for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                    car.team = Some(team);
                }
            }
            let mut game = ItemState::new(3, rules.cubes.len(), 90);
            tick(true, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.events.len(), 2);
            for (i, event) in game.events.iter().enumerate() {
                assert_eq!(event.owner, 1);
                assert_eq!(event.outcome, Outcome::Pickup(i as u32));
            }
            assert_eq!(
                game.cars[1].names().collect::<Vec<_>>(),
                ["rocket", "rocket"]
            );
            assert_eq!(game.cars[1].usable_at, [516, 516, 0]);
            let seed = game.rng;
            cars[1].pressed = true;
            tick(true, &mut game, &rules, &cars, 515)?;
            assert!(game.events.is_empty());
            assert_eq!(game.rng, seed);
            tick(true, &mut game, &rules, &cars, 516)?;
            assert_eq!(game.events[0].outcome, Outcome::Cast);
            assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["rocket"]);
            assert_eq!(game.cars[1].usable_at, [516, 0, 0]);
        }
        Ok(())
    }

    #[test]
    fn respawning_cube_fills_three_slots_with_independent_use_deadlines() -> Result<(), String> {
        let (mut rules, mut cars, mut game) = setup();
        rules.cube_ms = 160;
        cars[1].parameters.capacity = 3;
        for now in [0, 160, 320] {
            tick(true, &mut game, &rules, &cars, now)?;
            assert_eq!(game.events.len(), 1);
            assert_eq!(game.events[0].outcome, Outcome::Pickup(0));
            let seed = game.rng;
            tick(true, &mut game, &rules, &cars, now + 144)?;
            assert!(game.events.is_empty());
            assert_eq!(game.rng, seed);
        }
        assert_eq!(game.cars[1].usable_at, [500, 660, 820]);
        let snapshot = game.presentation();
        let icon = snapshot.pickups[1].unwrap();
        assert_eq!(snapshot.pickup_prefix.unwrap()[1], [Some(icon); 2]);

        // A fourth contact consumes the box without restarting any slot timer.
        let seed = game.rng;
        tick(true, &mut game, &rules, &cars, 480)?;
        assert_eq!(game.ready, [40]);
        assert_eq!(game.rng, seed);
        assert!(game.events.is_empty());
        cars[1].pos[2] += 2.;
        cars[1].pressed = true;
        for (before, remaining) in [(496, 2), (656, 1), (816, 0)] {
            tick(true, &mut game, &rules, &cars, before)?;
            assert!(game.events.is_empty());
            assert_eq!(game.cars[1].count(), remaining + 1);
            tick(true, &mut game, &rules, &cars, before + 16)?;
            assert_eq!(game.events.len(), 1);
            assert_eq!(game.events[0].outcome, Outcome::Cast);
            assert_eq!(game.cars[1].count(), remaining);
        }
        assert_eq!(game.cars[1].usable_at, [0; 3]);
        Ok(())
    }

    #[test]
    fn promoted_reserve_keeps_its_pickup_time() -> Result<(), String> {
        let (rules, mut cars, mut game) = setup();
        game.cars[1].slot = Some(Item::Booster);
        tick(true, &mut game, &rules, &cars, 0)?;
        cars[1].pressed = true;
        tick(true, &mut game, &rules, &cars, 200)?;
        assert_eq!(game.cars[1].slot, Some(Item::Rocket));
        cars[1].pressed = false;
        tick(true, &mut game, &rules, &cars, 216)?;
        cars[1].pressed = true;
        cars[1].held = true;
        for (now, expected) in [(499, None), (500, Some(Some(0))), (501, Some(Some(0)))] {
            let mut attempt = game.clone();
            tick(true, &mut attempt, &rules, &cars, now)?;
            assert_eq!(attempt.presentation().aim(1), expected);
        }
        Ok(())
    }

    #[test]
    fn aiming_frees_a_slot_for_a_pickup_before_release() -> Result<(), String> {
        for teams in [false, true] {
            let (mut rules, mut cars, mut game) = setup();
            if teams {
                for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                    car.team = Some(team);
                }
            }
            rules.draws = Draws::list(&["shield".into()]);
            rules.cubes[0] = [0., 0., 2.];
            let capacity = cars[1].parameters.capacity;
            assert!(game.cars[1].insert(Item::Rocket, capacity, 0));
            assert!(game.cars[1].insert(Item::Booster, capacity, 0));
            assert_eq!(game.cars[1].count(), capacity);
            let booster = slot_icon(Item::Booster.name());
            cars[1].pressed = true;
            cars[1].held = true;
            tick(true, &mut game, &rules, &cars, 0)?;
            let view = game.presentation();
            assert_eq!(view.aim(1), Some(Some(0)));
            assert_eq!(view.slots[1].0, [booster, -1., -1.]);
            assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["booster"]);

            // Enter the cube with the button still held, without a new press.
            cars[1].pressed = false;
            cars[1].pos = rules.cubes[0];
            tick(true, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.events.len(), 1);
            assert_eq!(game.events[0].outcome, Outcome::Pickup(0));
            assert_eq!(game.events[0].item, Item::Shield);
            tick(true, &mut game, &rules, &cars, 32)?;
            let view = game.presentation();
            assert_eq!(view.aim(1), Some(Some(0)));
            assert_eq!(view.pickups[1], Some(Item::Shield.slot_id()));
            assert_eq!(view.slots[1].0, [booster, -1., -1.]);
            let icons = [booster, slot_icon(Item::Shield.name()), -1.];
            tick(true, &mut game, &rules, &cars, 528)?;
            assert!(game.casts.is_empty());
            assert_eq!(game.presentation().slots[1].0, icons);

            cars[1].held = false;
            tick(true, &mut game, &rules, &cars, 544)?;
            let view = game.presentation();
            assert_eq!(view.aim(1), None);
            assert_eq!(view.slots[1].0, icons);
            assert_eq!(
                game.cars[1].names().collect::<Vec<_>>(),
                ["booster", "shield"]
            );
            assert_eq!(game.casts.len(), 1);
            let shot = &game.casts[0];
            assert_eq!((shot.item, shot.owner, shot.target), (Item::Rocket, 1, 0));
        }
        Ok(())
    }

    #[test]
    fn pickup_notice_blinks_until_the_usable_deadline_and_replays() -> Result<(), String> {
        let (rules, mut cars, mut game) = setup();
        tick(true, &mut game, &rules, &cars, 100)?;
        let mut replay = game.clone();
        let mut idle = game.clone();
        let icon = slot_icon(Item::Rocket.name());
        for (now, visible) in [
            (100, false),
            (101, true),
            (300, true),
            (301, false),
            (400, false),
            (401, true),
            (599, true),
            (600, false),
            (601, false),
        ] {
            tick(true, &mut idle, &rules, &cars, now)?;
            let view = idle.presentation();
            assert_eq!(view.pickups[1], visible.then_some(7), "at {now}");
            let normal = if now >= 600 { icon } else { -1. };
            assert_eq!(view.slots[1], ([normal, -1., -1.], [false; 3]));
            assert_eq!(idle.cars[1].slot, Some(Item::Rocket));
        }
        cars[1].pressed = true;
        cars[1].held = true;
        tick(true, &mut game, &rules, &cars, 599)?;
        assert_eq!(game.presentation().aim(1), None);
        tick(true, &mut game, &rules, &cars, 600)?;
        assert_eq!(game.presentation().aim(1), Some(Some(0)));
        assert_eq!(game.presentation().pickups[1], None);
        // Rewind to the pickup and submit only the accepted press.
        tick(true, &mut replay, &rules, &cars, 600)?;
        assert_eq!(game, replay);
        Ok(())
    }

    #[test]
    fn pending_panels_blink_independently_and_scans_keep_real_items() -> Result<(), String> {
        let (mut rules, cars, mut game) = setup();
        game.cars[0].scan_until_ms = 1600;
        game.cars[1].slot_locks.enter(Item::SlotLock, 0, 3000);
        rules.cube_ms = 96;
        tick(true, &mut game, &rules, &cars, 0)?;
        rules.draws = Draws::list(&["cloud".into()]);
        tick(true, &mut game, &rules, &cars, 96)?;
        let view = game.presentation();
        assert_eq!(view.pickups[1], None);
        assert_eq!(view.pickup_prefix.as_ref().unwrap()[1], [Some(7)]);
        assert_eq!(view.slots[1], ([-1.; 3], [false; 3]));
        assert_eq!(view.scanned(0).unwrap()[1], [7., 0.]);
        tick(true, &mut game, &rules, &cars, 112)?;
        let view = game.presentation();
        assert_eq!(view.pickups[1], Some(0));
        assert_eq!(view.pickup_prefix.as_ref().unwrap()[1], [Some(7)]);
        let mut decoded: ItemView =
            serde_json::from_slice(&serde_json::to_vec(&view).unwrap()).unwrap();
        assert_eq!(decoded, view);
        assert!(decoded.validate(3, 8, 1));
        let mut malformed = decoded.clone();
        malformed.pickup_prefix.as_mut().unwrap()[3].push(None);
        assert!(!malformed.validate(3, 8, 1));
        let mut overflow = decoded.clone();
        overflow.pickup_prefix.as_mut().unwrap()[1].extend([None, None]);
        assert!(!overflow.validate(3, 8, 1));
        decoded.pickups[3] = Some(7);
        assert!(!decoded.validate(3, 8, 1));
        // An older sender supplies only the final notice.
        let mut legacy = serde_json::to_value(&view).unwrap();
        legacy.as_object_mut().unwrap().remove("pickup_prefix");
        let single: ItemView = serde_json::from_value(legacy).unwrap();
        assert!(single.validate(3, 8, 1));
        assert!(single.pickup_prefix.is_none());
        assert_eq!(single.pickups[1], Some(0));
        // The front panel is now dark but still reserves the left position.
        tick(true, &mut game, &rules, &cars, 208)?;
        let view = game.presentation();
        assert_eq!(view.pickup_prefix.as_ref().unwrap()[1], [None]);
        assert_eq!(view.pickups[1], Some(0));
        // Skip ahead past the first deadline. Only the visible icon is grey.
        tick(true, &mut game, &rules, &cars, 512)?;
        let view = game.presentation();
        assert!(view.pickup_prefix.is_none());
        assert_eq!(view.slots[1], ([7., -1., -1.], [true, false, false]));
        assert_eq!(view.pickups[1], Some(0));
        tick(true, &mut game, &rules, &cars, 608)?;
        let view = game.presentation();
        assert_eq!(view.slots[1], ([7., 0., -1.], [true, true, false]));
        assert_eq!(view.pickups[1], None);
        Ok(())
    }

    #[test]
    fn zero_deadline_story_pickup_shows_the_slot_immediately() -> Result<(), String> {
        let (rules, cars, mut game) = setup();
        tick(false, &mut game, &rules, &cars, 0)?;
        let view = game.presentation();
        assert_eq!(view.slots[1].0[0], 7.);
        assert_eq!(view.pickups[1], None);
        Ok(())
    }

    #[test]
    fn pickup_front_is_unusable_at_499_and_usable_from_500_on_grid_ticks() -> Result<(), String> {
        let (mut rules, mut cars, mut game) = setup();
        rules.defs.extend(test_rules(Item::Booster).defs);
        rules.draws = Draws::list(&["booster".into()]);
        tick(true, &mut game, &rules, &cars, 0)?;
        assert_eq!(game.cars[1].slot, Some(Item::Booster));
        let seed = game.rng;

        let mut before = game.clone();
        cars[1].pressed = true;
        cars[1].held = true;
        tick(true, &mut before, &rules, &cars, 499)?;
        assert!(before.events.is_empty());
        assert!(before.casts.is_empty());
        assert_eq!(before.cars[1].slot, Some(Item::Booster));
        assert_eq!(before.rng, seed);

        let mut exact = game.clone();
        cars[1].pressed = false;
        cars[1].held = false;
        tick(true, &mut exact, &rules, &cars, 499)?;
        cars[1].pressed = true;
        cars[1].held = true;
        tick(true, &mut exact, &rules, &cars, 500)?;
        assert_eq!(exact.events.len(), 1);
        assert_eq!(exact.events[0].outcome, Outcome::Cast);
        assert_eq!(exact.cars[1].slot, None);

        cars[1].pressed = false;
        cars[1].held = false;
        let mut after = game.clone();
        tick(true, &mut after, &rules, &cars, 501)?;
        assert_eq!(after.presentation().slots[1].0[0], 6.);
        assert_eq!(after.presentation().pickups[1], None);
        Ok(())
    }

    #[test]
    fn a_zero_uid_selection_skips_only_its_own_kart_draw() {
        let mut rules = test_rules(Item::Booster);
        rules.karts = vec![0, 0];
        rules.bonuses.entry(0).or_default().opening = vec![Item::Rocket, Item::Shield];
        let mut drivers = [racer(0, 0.).parameters; 2];
        drivers[0].opening = Some((Item::Booster, 0));
        let mut mixed = ItemState::new(2, 0, 42);
        let mut fallback = ItemState::new(1, 0, 42);
        mixed.grant_grid_openings(&rules, &drivers);
        fallback.grant_opening_items(&rules);
        assert_eq!(mixed.cars[0].slot, Some(Item::Booster));
        assert_eq!(mixed.cars[0].front_uid(), None);
        assert!(fallback.cars[0].slot.is_some());
        assert_eq!(mixed.cars[1].slot, fallback.cars[0].slot);
        assert_ne!(fallback.rng, 42);
        assert_eq!(mixed.rng, fallback.rng);
    }

    #[test]
    fn selected_opening_keeps_its_uid_through_aim_and_a_new_pickup() -> Result<(), String> {
        let (mut rules, mut cars, mut game) = setup();
        rules.draws = Draws::list(&["booster".into()]);
        rules.cubes[0][0] = 10.;
        let uid = 0x8000_002a;
        let mut drivers = cars.each_ref().map(|c| c.parameters);
        drivers[1].opening = Some((Item::Rocket, uid));
        game.grant_grid_openings(&rules, &drivers);
        let expected = std::num::NonZeroU32::new(uid);
        assert_eq!(game.cars[1].front_uid(), expected);
        cars[1].pressed = true;
        cars[1].held = true;
        tick(true, &mut game, &rules, &cars, 0)?;
        assert_eq!(game.cars[1].front_uid(), None);
        assert_eq!(game.cars[1].held_uid, expected);
        rules.cubes[0] = cars[1].pos;
        cars[1].pressed = false;
        tick(true, &mut game, &rules, &cars, 16)?;
        assert_eq!(game.cars[1].slot, Some(Item::Booster));
        assert_eq!(game.events[0].item_uid, None);
        cars[1].held = false;
        for cancel in [true, false] {
            let mut end = game.clone();
            cars[1].cancel = cancel;
            tick(true, &mut end, &rules, &cars, 32)?;
            assert_eq!(end.cars[1].held_uid, None);
            assert_eq!(end.events.len(), usize::from(!cancel));
            if !cancel {
                assert_eq!(end.events[0].item_uid, expected);
                assert_eq!(end.events[0].outcome, Outcome::Cast);
            }
            cars[1].cancel = false;
            cars[1].pressed = true;
            tick(true, &mut end, &rules, &cars, 528)?;
            assert_eq!(end.events[0].item, Item::Booster);
            assert_eq!(end.events[0].item_uid, None);
            cars[1].pressed = false;
        }
        Ok(())
    }

    #[test]
    fn opening_instance_moves_with_its_slot_and_full_grants_do_not_retry() {
        let rules = test_rules(Item::Booster);
        let mut game = ItemState::new(2, 0, 42);
        let mut drivers = [racer(0, 0.).parameters; 2];
        drivers[0].opening = Some((Item::Booster, 17));
        drivers[1].opening = Some((Item::Rocket, 23));
        drivers[1].capacity = 1;
        for car in &mut game.cars {
            car.insert(Item::Shield, 1, 0);
        }
        game.grant_grid_openings(&rules, &drivers);
        for car in &mut game.cars {
            assert_eq!(car.front_uid(), None);
            car.pop();
        }
        game.grant_grid_openings(&rules, &drivers);
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        assert_eq!(game.cars[0].front_uid().unwrap().get(), 17);
        assert_eq!(game.cars[1].slot, None);
        assert_eq!(game.rng, 42);
    }

    #[test]
    fn opening_is_immediate_and_never_refills_after_use() -> Result<(), String> {
        let (mut rules, mut cars, mut game) = setup();
        rules.karts[1] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .opening
            .push(Item::Booster);
        game.grant_opening_items(&rules);
        assert_eq!(game.presentation().slots[1].0[0], 6.);
        assert_eq!(game.presentation().pickups[1], None);
        cars[1].pressed = true;
        tick(true, &mut game, &rules, &cars, 0)?;
        assert_eq!(game.events[1].item, Item::Booster);
        assert_eq!(game.events[1].outcome, Outcome::Cast);
        assert_eq!(game.cars[1].usable_at, [500, 0, 0]);
        game.cars[1].pop();
        let rng = game.rng;
        game.grant_opening_items(&rules);
        assert_eq!(game.cars[1].slot, None);
        assert_eq!(game.rng, rng);
        Ok(())
    }

    #[test]
    fn empty_ufo_launch_keeps_only_the_pending_pickup() -> Result<(), String> {
        let (mut rules, mut cars, mut game) = setup();
        cars[0].active = false;
        rules.draws = Draws::list(&["ufo".into()]);
        rules.cube_ms = 600;
        tick(true, &mut game, &rules, &cars, 0)?;
        rules.draws = Draws::list(&["booster".into()]);
        cars[1].pressed = true;
        tick(true, &mut game, &rules, &cars, 608)?;
        assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["booster"]);
        assert!(game
            .events
            .iter()
            .any(|e| e.item == Item::Ufo && e.outcome == Outcome::Miss));
        assert_eq!(game.cars[1].usable_at, [1108, 0, 0]);
        Ok(())
    }

    #[test]
    fn special_modes_block_contact_even_with_a_ready_front() -> Result<(), String> {
        for mode in [ItemMode::CrossoverIndi, ItemMode::DeathMatchTeam] {
            let (mut rules, mut cars, mut game) = setup();
            rules.mode = mode;
            game.cars[1].slot = Some(Item::Booster);
            cars[1].pressed = true;
            tick(true, &mut game, &rules, &cars, 0)?;
            assert_eq!(game.cars[1].slot, Some(Item::Booster));
            assert_eq!(game.cars[1].usable_at, [0; 3]);
            tick(true, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.cars[1].slot, Some(Item::Rocket));
        }
        Ok(())
    }

    fn magnet_race(sender: usize, chance: u32) -> (ItemRules, [Racer; 2], ItemState) {
        let mut rules = test_rules(Item::Magnet);
        let bonus = rules.bonuses.entry(0).or_default();
        bonus
            .firing
            .insert("magnet".into(), ("booster".into(), chance));
        bonus
            .fired
            .insert("magnet".into(), ("booster".into(), chance));
        let receiver = 1 - sender;
        let mut cars = [racer(0, 0.), racer(1, 0.)];
        cars[receiver] = racer(receiver as u8, 5.);
        cars[sender].pressed = true;
        cars[receiver].pressed = true;
        let mut game = ItemState::new(2, 0, 42);
        game.cars[sender].slot = Some(Item::Magnet);
        (rules, cars, game)
    }

    #[test]
    fn magnet_gifts_need_a_fresh_press_at_500_ms_in_either_order() -> Result<(), String> {
        for (grid, mode) in [
            (false, ItemMode::Ordinary),
            (true, ItemMode::Ordinary),
            (true, ItemMode::CrossoverIndi),
            (true, ItemMode::DeathMatchTeam),
        ] {
            for sender in [0, 1] {
                let (mut rules, mut cars, mut game) = magnet_race(sender, 100);
                rules.mode = mode;
                tick(grid, &mut game, &rules, &cars, 16)?;
                assert_eq!(game.awards, 2);
                for car in &game.cars {
                    assert_eq!(car.slot, Some(Item::Booster));
                    assert_eq!(car.usable_at, [516, 0, 0]);
                }
                let checkpoint = game.clone();
                tick(grid, &mut game, &rules, &cars, 515)?;
                let view = game.presentation();
                assert_eq!(view.pickups[..2], [Some(6); 2]);
                assert!(view.slots.iter().all(|s| s.0 == [-1.; 3]));
                assert!(game.cars.iter().all(|car| car.slot == Some(Item::Booster)));
                for car in &mut cars {
                    car.pressed = false;
                    car.held = true;
                }
                tick(grid, &mut game, &rules, &cars, 516)?;
                assert!(game.cars.iter().all(|car| car.slot == Some(Item::Booster)));
                for car in &mut cars {
                    car.pressed = true;
                }
                for now in [516, 517] {
                    let mut replay = checkpoint.clone();
                    tick(grid, &mut replay, &rules, &cars, now)?;
                    assert!(replay.cars.iter().all(|car| car.slot.is_none()));
                    assert_eq!(replay.awards, 2);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn magnet_checks_capacity_and_rolls_after_both_inputs() -> Result<(), String> {
        for sender in [0, 1] {
            let receiver = 1 - sender;
            // Seed 42: two cast rolls, then 57 for the sender and 22 for the recipient.
            let (rules, mut cars, mut game) = magnet_race(sender, 40);
            cars[receiver].parameters.capacity = 1;
            game.cars[receiver].slot = Some(Item::AnimalBooster);
            tick(true, &mut game, &rules, &cars, 100)?;
            assert_eq!(game.awards, 1);
            assert_eq!(game.cars[sender].slot, None);
            assert_eq!(game.cars[receiver].slot, Some(Item::Booster));
            assert_eq!(game.cars[receiver].usable_at[0], 600);
            assert!(game
                .events
                .iter()
                .any(|e| e.item == Item::AnimalBooster && e.outcome == Outcome::Cast));
        }
        Ok(())
    }

    #[test]
    fn simultaneous_magnets_share_one_free_slot_in_seat_order() -> Result<(), String> {
        let mut rules = test_rules(Item::Magnet);
        rules.defs.extend(test_rules(Item::SuperMagnet).defs);
        let bonus = rules.bonuses.entry(0).or_default();
        bonus
            .fired
            .insert(Item::Magnet.name().into(), ("booster".into(), 100));
        bonus.fired.insert(
            Item::SuperMagnet.name().into(),
            ("animalBooster".into(), 100),
        );
        for order in [[0, 1], [1, 0]] {
            let mut cars = [racer(order[0], 0.), racer(order[1], 0.), racer(2, 5.)];
            let mut game = ItemState::new(3, 0, 42);
            cars[2].parameters.capacity = 1;
            cars[2].team = Some(2);
            for (i, &seat) in order.iter().enumerate() {
                cars[i].team = Some(1);
                cars[i].pressed = true;
                game.cars[i].slot = Some(if seat == 0 {
                    Item::Magnet
                } else {
                    Item::SuperMagnet
                });
            }
            tick(true, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.awards, 1);
            assert_eq!(game.cars[2].slot, Some(Item::Booster));
            assert_eq!(game.cars[2].usable_at[0], 516);
        }
        Ok(())
    }

    #[test]
    fn firing_gift_waits_behind_a_ready_reserve_and_keeps_its_deadline() -> Result<(), String> {
        let mut rules = test_rules(Item::Rocket);
        rules
            .bonuses
            .entry(0)
            .or_default()
            .firing
            .insert("rocket".into(), ("booster".into(), 100));
        let mut cars = [racer(0, 0.)];
        let mut game = ItemState::new(1, 0, 42);
        game.cars[0].insert(Item::Rocket, 2, 0);
        game.cars[0].insert(Item::AnimalBooster, 2, 0);
        cars[0].pressed = true;
        tick(false, &mut game, &rules, &cars, 100)?;
        assert_eq!(game.events[0].outcome, Outcome::Miss);
        assert_eq!(game.cars[0].usable_at, [0, 600, 0]);
        tick(false, &mut game, &rules, &cars, 116)?;
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        assert_eq!(game.cars[0].usable_at, [600, 0, 0]);
        tick(false, &mut game, &rules, &cars, 599)?;
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        tick(false, &mut game, &rules, &cars, 600)?;
        assert_eq!(game.cars[0].slot, None);
        Ok(())
    }

    #[test]
    fn reward_roll_precedes_full_check_but_skips_zero_capacity() {
        let mut car = racer(0, 0.);
        let reward = ("booster".into(), 100);
        for capacity in [0, 1] {
            let mut game = ItemState::new(1, 0, 42);
            car.parameters.capacity = capacity;
            game.cars[0].slot = Some(Item::Shield);
            let mut expected = game.rng;
            if capacity != 0 {
                roll(&mut expected, 100);
            }
            game.reward(0, &car, Some(&reward));
            assert_eq!(game.rng, expected);
            assert_eq!(game.awards, 0);
            assert_eq!(game.cars[0].slot, Some(Item::Shield));
        }
    }

    #[test]
    fn pickup_during_aim_does_not_replace_or_delay_release() -> Result<(), String> {
        for grid in [false, true] {
            let (mut rules, mut cars, mut game) = setup();
            rules.draws = Draws::list(&["booster".into()]);
            rules.cubes[0][0] = 10.;
            game.cars[1].slot = Some(Item::Rocket);
            cars[1].pressed = true;
            cars[1].held = true;
            tick(grid, &mut game, &rules, &cars, 0)?;
            rules.cubes[0] = cars[1].pos;
            cars[1].pressed = false;
            tick(grid, &mut game, &rules, &cars, 16)?;
            assert_eq!(game.cars[1].slot, Some(Item::Booster));
            assert_eq!(game.presentation().aim(1), Some(Some(0)));
            cars[1].held = false;
            for cancel in [false, true] {
                let mut end = game.clone();
                cars[1].cancel = cancel;
                tick(grid, &mut end, &rules, &cars, 32)?;
                assert_eq!(end.presentation().aim(1), None);
                assert_eq!(end.cars[1].slot, Some(Item::Booster));
                assert_eq!(end.events.len(), usize::from(!cancel));
                if !cancel {
                    assert_eq!(end.events[0].item, Item::Rocket);
                    assert_eq!(end.events[0].outcome, Outcome::Cast);
                }
            }
        }
        Ok(())
    }
}

#[test]
fn aimed_slot_survives_pickups_without_rotating_or_reusing_the_shot() -> Result<(), String> {
    for item in [Item::Rocket, Item::Magnet] {
        for teams in [false, true] {
            let mut rules = test_rules(item);
            let mut cars = field();
            if teams {
                for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                    car.team = Some(team);
                }
            }
            cars[2].active = teams;
            cars[0].pos[0] = 7.;
            rules.draws = Draws::list(&["booster".into()]);
            rules.cubes.push(cars[1].pos);
            rules.cube_ms = 3000;
            let mut game = ItemState::new(3, 1, 90);
            game.cars[1].slot = Some(item);
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(
                game.cars[1].names().collect::<Vec<_>>(),
                [item.name(), "booster"]
            );
            cars[1].pressed = true;
            cars[1].held = true;
            game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
            let view = game.presentation();
            // The centered ally is a valid magnet target but not a rocket target.
            let ally_lock = teams && item == Item::Magnet;
            if ally_lock {
                assert_eq!(view.aims[1], Aim::Locked(2));
            } else {
                assert!(matches!(view.aims[1], Aim::Tracking(0, _)));
            }
            assert_eq!(
                view.aiming_rockets,
                if item == Item::Rocket { 2 } else { 0 }
            );
            assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["booster"]);
            cars[1].pressed = false;
            cars[1].held = false;
            let before = game.clone();
            game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            assert_eq!(game.events.len(), 1);
            if ally_lock {
                assert_eq!(game.events[0].outcome, Outcome::Cast);
                assert_eq!(game.events[0].target, 2);
                assert_eq!(game.casts.len(), 1);
            } else {
                assert_eq!(game.events[0].outcome, Outcome::Miss);
                assert!(game.casts.is_empty());
            }
            assert_eq!(game.events[0].item, item);
            assert_eq!(game.cars[1].names().collect::<Vec<_>>(), ["booster"]);
            assert_eq!(game.presentation().aiming_rockets, 0);
            let mut replay = before.clone();
            replay.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            assert_eq!(game, replay);
            cars[1].cancel = true;
            let mut cancel = before;
            cancel.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            assert!(cancel.events.is_empty());
            assert_eq!(cancel.cars[1].names().collect::<Vec<_>>(), ["booster"]);
            assert_eq!(cancel.presentation().aim(1), None);
        }
    }
    Ok(())
}

#[test]
fn full_winner_does_not_pass_box_to_another_car_in_range() -> Result<(), String> {
    let mut rules = test_rules(Item::Shield);
    rules.cubes.push([0.; 3]);
    rules.cube_ms = 2000;
    rules.draws = Draws::list(&[Item::Shield.name().into()]);
    let mut cars = field();
    cars[0] = racer(0, 0.5);
    cars[1].parameters = ItemParameters::new(1., 2400., 3600.)?;
    let mut game = ItemState::new(3, 1, 42);
    game.cars[1].slot = Some(Item::Mine);
    let rng = game.rng;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.ready, [125]);
    assert_eq!(game.rng, rng);
    assert_eq!(game.cars[1].slot, Some(Item::Mine));
    assert!(game.cars[0].slot.is_none());
    assert!(game.events.is_empty());
    let view = game.presentation();
    assert_eq!(*view.pickups, [None; 8]);
    assert_eq!(view.cues.len(), 1);
    let cue = &view.cues[0];
    assert_eq!(
        (cue.owner, cue.phase.as_str(), cue.item),
        (1, "eaten", None)
    );
    cars[1].active = false;
    game.tick(&rules, &cars, 2000, 125, 0, fixed_destination)?;
    assert_eq!(game.cars[0].slot, Some(Item::Shield));
    Ok(())
}

#[test]
fn race_rewards_match_classic_gift_vectors() {
    use crate::item_vectors::{group, RULES};
    use serde_json::{json, Value};

    let rules: Value = serde_json::from_str(RULES).unwrap();
    let rows = group::<Value>("equipment");
    let item = |id: &Value| match id.as_u64().unwrap() {
        6 => Item::Booster,
        10 => Item::Shield,
        31 => Item::AnimalBooster,
        other => panic!("unknown reward {other}"),
    };
    for (id, seed) in [
        ("magnet-firing-gain", 320),
        ("magnet-firing-gain-boundary", 346),
        ("rocket-firing-gain", 759),
        ("disabled-rocket-firing-gain", 759),
        ("ufo-received-gain", 1946),
        ("devil-received-gain", 707),
        ("devil-received-gain-boundary", 733),
    ] {
        let row = rows.iter().find(|r| r["id"] == id).unwrap();
        let table = match row["operation"].as_str().unwrap() {
            "firingGift" => &rules["firingGains"]["1"],
            "firedGift" => &rules["firedGains"],
            other => panic!("unexpected operation {other}"),
        };
        let rule = &table[row["item"].to_string()][row["kart"].to_string()];
        let chance = u32::try_from(rule["probability"].as_u64().unwrap()).unwrap();
        // The host omits disabled rewards before the race starts.
        let entry = (chance > 0).then(|| (item(&rule["item"]).name().to_owned(), chance));
        let mut expected_seed = seed;
        for draw in row["draws"].as_array().unwrap() {
            assert_eq!(
                *draw,
                json!({"limit":100, "value":roll(&mut expected_seed, 100)}),
                "{id}"
            );
        }
        let mut state = ItemState::new(1, 0, seed);
        state.now = 120;
        state.reward(0, &racer(0, 0.), entry.as_ref());
        let expected = &row["expected"]["item"];
        let slot = (!expected.is_null()).then(|| item(expected));
        assert_eq!(state.cars[0].slot, slot, "{id}");
        assert_eq!(state.awards, u32::from(slot.is_some()), "{id}");
        assert_eq!(
            state.cars[0].usable_at[0],
            if slot.is_some() { 620 } else { 0 },
            "{id}"
        );
        assert_eq!(state.rng, expected_seed, "{id} draw count");
    }
}

#[test]
fn blocked_booster_preserves_the_queue_and_draws_nothing() -> Result<(), String> {
    for item in [Item::Booster, Item::AnimalBooster] {
        let rules = test_rules(item);
        let mut cars = [racer(0, 0.)];
        cars[0].pressed = true;
        cars[0].booster_ready = false;
        let mut game = ItemState::new(1, 0, 73);
        game.cars[0].slot = Some(item);
        game.cars[0].reserve[0] = Some(Item::Angel);
        let seed = game.rng;
        let actions = game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
        assert_eq!(game.cars[0].slot, Some(item));
        assert_eq!(game.rng, seed);
        assert!(game.events.is_empty() && actions.is_empty());
        cars[0].booster_ready = true;
        let actions = game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
        assert_eq!(game.cars[0].slot, Some(Item::Angel));
        match item {
            Item::Booster => assert!(matches!(actions.as_slice(), [Action::Boost(0, 2400)])),
            Item::AnimalBooster => {
                assert!(matches!(actions.as_slice(), [Action::AnimalBoost(0, 3600)]))
            }
            _ => unreachable!(),
        }
    }
    Ok(())
}

#[test]
fn grid_cube_includes_the_radius_but_rejects_vertical_separation() -> Result<(), String> {
    let mut rules = test_rules(Item::Booster);
    rules.radius = 5.;
    rules.cubes.push([0.; 3]);
    rules.draws = Draws::list(&["booster".into()]);
    rules.cube_ms = 2000;
    let mut cars = field();
    cars[1].pos = [3., 0.01, 4.];
    let mut game = ItemState::new(3, 1, 90);
    let seed = game.rng;
    game.tick_on_course(&rules, &cars, 16, 1, 0, &mut NoCourse)?;
    assert_eq!(game.ready, [0]);
    assert!(game.events.is_empty());
    assert_eq!(game.rng, seed);

    cars[1].pos[1] = 0.;
    game.tick_on_course(&rules, &cars, 32, 2, 0, &mut NoCourse)?;
    assert_eq!(game.events.len(), 1);
    assert_eq!(game.events[0].outcome, Outcome::Pickup(0));
    assert_eq!(game.cars[1].slot, Some(Item::Booster));
    assert_eq!(game.ready, [127]);
    Ok(())
}

#[test]
fn grid_full_contact_restarts_the_entire_cube_cooldown_for_other_drivers() -> Result<(), String> {
    let mut rules = test_rules(Item::Booster);
    rules.cubes.push([0.; 3]);
    rules.draws = Draws::list(&["booster".into()]);
    // The extra millisecond requires another full simulation step.
    for (duration, interval) in [(2000, 125_u64), (2001, 126)] {
        rules.cube_ms = duration;
        let mut game = ItemState::new(3, 1, 90);
        let tick = |game: &mut ItemState, cars: &[Racer], step: u64| {
            game.tick_on_course(&rules, cars, step as u32 * 16, step, 0, &mut NoCourse)
        };
        let mut cars = field();
        cars[1].parameters.capacity = 1;
        tick(&mut game, &cars, 3)?;
        assert_eq!(game.cars[1].slot, Some(Item::Booster));
        let seed = game.rng;
        let first = 3 + interval;
        assert_eq!(game.ready, [first]);

        cars[0] = racer(0, 0.5);
        tick(&mut game, &cars, first - 1)?;
        assert_eq!(game.ready, [first]);
        tick(&mut game, &cars, first)?;
        let second = first + interval;
        assert_eq!(game.ready, [second]);
        assert_eq!(game.rng, seed);
        assert!(game.events.is_empty());
        assert_eq!(game.cars[1].slot, Some(Item::Booster));
        assert_eq!(game.cars[0].slot, None);

        cars[1] = racer(1, 20.);
        tick(&mut game, &cars, second - 1)?;
        assert_eq!(game.ready, [second]);
        assert_eq!(game.rng, seed);
        assert_eq!(game.cars[0].slot, None);
        tick(&mut game, &cars, second)?;
        assert_eq!(game.events.len(), 1);
        assert_eq!(game.events[0].owner, 0);
        assert_eq!(game.events[0].outcome, Outcome::Pickup(0));
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        assert_eq!(game.cars[0].usable_at[0], second as u32 * 16 + 500);
        assert_eq!(game.ready, [second + interval]);
    }
    Ok(())
}

#[test]
fn grid_full_contact_keeps_box_deadlines_across_skipped_steps() -> Result<(), String> {
    let mut rules = test_rules(Item::Booster);
    rules.draws = Draws::list(&["booster".into()]);
    rules.cubes = vec![[0.; 3], [0., 0., 10.]];
    rules.cube_ms = 2000;
    let mut cars = field();
    cars[1].parameters.capacity = 1;
    let mut game = ItemState::for_grid([1, 2, 3], 2, 90);
    let tick = |state: &mut ItemState, field: &[Racer], step: u32| {
        state.tick_on_course(&rules, field, step * 16, step.into(), 0, &mut NoCourse)
    };

    tick(&mut game, &cars, 10)?;
    assert_eq!(game.cars[1].slot, Some(Item::Booster));
    assert_eq!(game.presentation().taken, [2160, 0]);
    let seed = game.rng;
    cars[1].pos = rules.cubes[1];
    tick(&mut game, &cars, 20)?;
    assert!(game.events.is_empty());
    assert_eq!(game.presentation().taken, [2160, 2320]);

    // Resume after the first deadline while another driver waits at box two.
    cars[1].active = false;
    cars[0].pos = rules.cubes[1];
    for step in [140, 144] {
        tick(&mut game, &cars, step)?;
        assert_eq!(game.presentation().taken, [0, 2320]);
        assert_eq!(game.cars[0].slot, None);
        assert_eq!(game.rng, seed);
    }
    tick(&mut game, &cars, 145)?;
    assert_eq!(game.events.len(), 1);
    assert_eq!(game.events[0].owner, 0);
    assert_eq!(game.events[0].outcome, Outcome::Pickup(1));
    assert_eq!(game.presentation().taken, [0, 4320]);
    assert_eq!(game.cars[0].usable_at[0], 2820);
    Ok(())
}

#[test]
fn mission_player_contact_survives_a_closer_npc_only_on_the_story_path() -> Result<(), String> {
    let mut rules = test_rules(Item::Shield);
    rules.cubes.push([0.; 3]);
    rules.cube_ms = 2000;
    for (room, mission, active, reserved) in [
        (None, true, true, true),
        (None, true, false, false),
        (None, false, true, false),
        (Some(ItemMode::Ordinary), true, true, false),
        (Some(ItemMode::CrossoverIndi), true, true, false),
        (Some(ItemMode::DeathMatchTeam), true, true, false),
    ] {
        rules.mode = room.unwrap_or_default();
        let mut field = [racer(0, rules.radius), racer(1, 0.)];
        field[0].active = active;
        field[1].parameters = ItemParameters::STORY_NPC;
        let mut state = ItemState::new(2, 1, 42);
        if mission {
            state.assign_story_prizes(&[Item::Shield]);
        } else {
            state.assign_fixed_prizes(&[Item::Shield])?;
        }
        let mut expected = state.rng;
        if room.is_some() {
            state.tick_on_course(&rules, &field, 16, 1, 0, &mut NoCourse)?;
        } else {
            state.tick_story_course(&rules, &field, 16, 1, 0, &mut NoCourse)?;
        }
        assert!(state.ready[0] > 1);
        assert_eq!(state.cars[0].slot, reserved.then_some(Item::Shield));
        assert_eq!(state.cars[1].slot, None);
        if reserved {
            story_ai::story_roll(&mut expected, 100);
        }
        assert_eq!(state.rng, expected);
    }
    Ok(())
}

#[test]
fn full_mission_inventory_consumes_one_contact_draw_per_respawn() -> Result<(), String> {
    let mut rules = test_rules(Item::Shield);
    rules.cubes.push([0.; 3]);
    rules.cube_ms = 2000;
    let field = [racer(0, 0.)];
    let mut state = ItemState::new(1, 1, 42);
    state.assign_story_prizes(&[Item::Shield]);
    let mut expected = state.rng;
    for count in [1, 2, 2] {
        let step = state.ready[0].max(1);
        let before = state.cars[0];
        state.tick_story_course(&rules, &field, step as u32 * 16, step, 0, &mut NoCourse)?;
        story_ai::story_roll(&mut expected, 100);
        assert_eq!(state.rng, expected);
        assert_eq!(state.cars[0].names().count(), count);
        if before.names().count() == 2 {
            assert_eq!(state.cars[0], before);
            assert!(state.events.is_empty());
        }
        let next = state.ready[0];
        assert!(next > step + 1);
        state.tick_story_course(
            &rules,
            &field,
            step as u32 * 16 + 16,
            step + 1,
            0,
            &mut NoCourse,
        )?;
        assert_eq!((state.ready[0], state.rng), (next, expected));
    }
    Ok(())
}

#[test]
fn story_cube_waits_for_the_next_update_after_the_npc_decision() -> Result<(), String> {
    let mut rules = test_rules(Item::Shield);
    rules.cube_ms = 2000;
    rules.cubes = vec![[0.; 3], [0., 0., 10.]];
    let mut field = [racer(0, 20.), racer(1, 40.)];
    field[1].parameters = ItemParameters::STORY_NPC;
    let mut state = ItemState::new(2, 2, 42);
    state.story_ai = Some(StoryAi::new(4, false, "Shield"));
    state.assign_story_prizes(&[Item::Shield]);
    state.tick_story_course(&rules, &field, 8, 0, 0, &mut NoCourse)?;
    let mut control = state.clone();
    control.tick_story_course(&rules, &field, 3008, 188, 0, &mut NoCourse)?;
    control.tick_story_course(&rules, &field, 3016, 188, 0, &mut NoCourse)?;

    let initial = state.rng;
    field[0] = racer(0, 0.);
    state.tick_story_course(&rules, &field, 3008, 188, 0, &mut NoCourse)?;
    assert!(state.ready[0] > 188);
    assert_eq!(state.rng, initial);
    assert!(state.events.is_empty());
    assert!(state.cars[0].slot.is_none());

    // A new observation in the same step confirms the first contact and
    // may register the next one, even after leaving the first cube.
    field[0] = racer(0, 10.);
    state.tick_story_course(&rules, &field, 3016, 188, 0, &mut NoCourse)?;
    let npc_casts = |s: &ItemState| {
        s.events
            .iter()
            .filter(|e| e.owner == 1 && e.outcome == Outcome::Cast)
            .map(|e| e.item)
            .collect::<Vec<_>>()
    };
    assert_eq!(npc_casts(&control), [Item::Shield]);
    assert_eq!(npc_casts(&state), npc_casts(&control));
    let mut expected = control.rng;
    story_ai::story_roll(&mut expected, 100);
    assert_eq!(state.rng, expected);
    assert_eq!(state.cars[0].names().count(), 1);
    assert!(state.events.iter().any(|e| e.outcome == Outcome::Pickup(0)));
    assert!(state.ready[1] > 188);
    state.tick_story_course(&rules, &field, 3048, 190, 0, &mut NoCourse)?;
    story_ai::story_roll(&mut expected, 100);
    assert_eq!(state.rng, expected);
    assert_eq!(state.cars[0].names().count(), 2);
    assert!(state.events.iter().any(|e| e.outcome == Outcome::Pickup(1)));
    Ok(())
}
