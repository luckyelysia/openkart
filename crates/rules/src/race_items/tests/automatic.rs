use super::*;
use Item::*;

const FLIES: [Item; 5] = [
    WaterFly,
    HoneyBee,
    SnowWaterFly,
    InfectedWaterFly,
    WaterbombFly,
];
const LEADER: [Item; 4] = [Ufo, AreaUfo, GuideRocket, Talisman];

fn launch(item: Item, cars: &[Racer], hidden: Option<usize>, seed: u32) -> ItemState {
    launch_grid(item, cars, [30, 20, 40], hidden, seed)
}

fn launch_grid(
    item: Item,
    cars: &[Racer],
    ids: [u64; 3],
    hidden: Option<usize>,
    seed: u32,
) -> ItemState {
    let mut game = ItemState::for_grid(ids, 0, seed);
    if let Some(j) = hidden {
        game.cars[j].invisible_until = 200;
    }
    game.cars[1].slot = Some(item);
    assert!(game.cars[1].insert(Shield, 2, 500));
    game.tick_on_course(&test_rules(item), cars, 16, 1, 0, &mut NoCourse)
        .unwrap();
    game
}

fn check(game: &ItemState, item: Item, target: Option<usize>) {
    assert_eq!(game.events.len(), 1, "{item:?}");
    let e = &game.events[0];
    let expected = target.map_or((Outcome::Miss, 1), |j| (Outcome::Cast, j as u8));
    assert_eq!((e.outcome, e.target), expected, "{item:?}");
    assert_eq!(
        game.cars[1].names().collect::<Vec<_>>(),
        ["shield"],
        "{item:?}"
    );
    assert_eq!(game.cars[1].usable_at, [500, 0, 0]);
    assert_eq!(game.casts.len(), usize::from(target.is_some()));
}

#[test]
fn flies_use_the_preceding_place_even_when_hidden() {
    let mut cars = field();
    cars[1].pressed = true;
    for item in FLIES {
        check(&launch(item, &cars, Some(0), 42), item, Some(0));
    }
}

#[test]
fn team_flies_skip_allies_except_the_bomb_carrier() {
    let mut cars = field();
    cars[1].pressed = true;
    for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
        car.team = Some(team);
    }
    for item in FLIES {
        let expected = if item == WaterbombFly { 0 } else { 2 };
        check(&launch(item, &cars, None, 42), item, Some(expected));
    }
}

#[test]
fn leaders_have_no_visibility_gate_and_do_not_retarget_allies() {
    let mut cars = field();
    cars[1].pressed = true;
    for item in LEADER {
        check(&launch(item, &cars, Some(2), 42), item, Some(2));
    }
    for (car, team) in cars.iter_mut().zip([2, 1, 1]) {
        car.team = Some(team);
    }
    for item in LEADER {
        check(&launch(item, &cars, None, 42), item, None);
    }
}

#[test]
fn automatic_misses_spend_one_slot_without_a_target_draw() {
    let mut cars = field();
    cars[1].distance = 30.;
    cars[1].pressed = true;
    for item in FLIES.into_iter().chain(LEADER).chain([RandomRocket]) {
        let game = launch(item, &cars, None, 42);
        check(&game, item, None);
        assert_eq!(game.rng, 42);
    }
}

#[test]
fn equal_progress_uses_vehicle_ids_for_both_ends_of_the_list() {
    let mut cars = field();
    cars[1].pressed = true;
    for car in &mut cars {
        car.distance = 20.;
    }
    // Swap the two other seats while leaving their physical positions alone.
    for (ids, leader, preceding) in [([30, 20, 40], 2, 0), ([40, 20, 30], 0, 2)] {
        for (item, target) in LEADER
            .into_iter()
            .map(|item| (item, leader))
            .chain(FLIES.map(|item| (item, preceding)))
        {
            check(
                &launch_grid(item, &cars, ids, Some(target), 42),
                item,
                Some(target),
            );
        }
        for (seed, target) in [(0, preceding), (1, leader)] {
            check(
                &launch_grid(RandomRocket, &cars, ids, Some(target), seed),
                RandomRocket,
                Some(target),
            );
        }
    }
}

#[test]
fn only_the_bomb_carrier_can_use_the_sole_teammate_ahead() {
    let mut cars = field();
    cars[1].pressed = true;
    cars[2].distance = -1.;
    for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
        car.team = Some(team);
    }
    for item in FLIES.into_iter().chain(LEADER).chain([RandomRocket]) {
        let game = launch(item, &cars, Some(0), 42);
        check(&game, item, (item == WaterbombFly).then_some(0));
        if item != WaterbombFly {
            assert_eq!(game.rng, 42);
        }
    }
}

#[test]
fn a_single_hidden_rival_costs_one_random_target_draw_even_behind_an_ally() {
    let mut cars = field();
    cars[1].pressed = true;
    for (car, team) in cars.iter_mut().zip([2, 1, 1]) {
        car.team = Some(team);
    }
    let mut game = ItemState::for_grid([30, 20, 40], 0, 42);
    game.cars[0].invisible_until = 200;
    // Isolate the target draw from the separate reward draw on launch.
    assert_eq!(game.automatic_target(RandomRocket, 1, &cars, None), Some(0));
    assert_eq!(game.rng, 42 * 214013 + 2531011);
    check(
        &launch(RandomRocket, &cars, Some(0), 42),
        RandomRocket,
        Some(0),
    );
    for item in LEADER {
        check(&launch(item, &cars, Some(0), 42), item, None);
    }
    cars[2].active = false;
    cars[2].finish_ms = Some(10.);
    for item in LEADER {
        check(&launch(item, &cars, Some(0), 42), item, Some(0));
    }
}

#[test]
fn random_rocket_counts_backwards_from_the_caster_and_includes_hidden_cars() {
    let mut cars = [racer(0, 40.), racer(1, 0.), racer(2, 10.)];
    cars[1].pressed = true;
    // The first two draw results are 38 and 41 for these independent seeds.
    for (seed, expected) in [(0, 2), (1, 0)] {
        check(
            &launch(RandomRocket, &cars, Some(2), seed),
            RandomRocket,
            Some(expected),
        );
    }
    cars[0].distance = -1.;
    check(
        &launch(RandomRocket, &cars, Some(2), 0),
        RandomRocket,
        Some(2),
    );
}

#[test]
fn finishers_distinguish_slot_selection_from_hit_eligibility() {
    let mut cars = field();
    cars[1].pressed = true;
    cars[0].active = false;
    cars[0].finish_ms = Some(960.);
    // A finisher outranks the remaining racers regardless of current position.
    cars[0].distance = -1.;
    for item in LEADER {
        check(&launch(item, &cars, None, 42), item, Some(2));
    }
    check(&launch(RandomRocket, &cars, None, 1), RandomRocket, Some(0));
    cars[2].distance = -2.;
    for item in FLIES {
        check(&launch(item, &cars, None, 42), item, None);
    }
}

#[test]
fn simultaneous_emp_rescues_only_an_allied_leader_in_either_seat_order() -> Result<(), String> {
    let mut rules = test_rules(Ufo);
    rules.defs.extend(test_rules(Emp).defs);
    rules.defs.get_mut("ufo").unwrap().use_ms = 160;
    for (attacker, rescuer) in [(0, 1), (1, 0)] {
        for (teams, rescued) in [
            (None, false),
            (Some((1, 1, 2)), false),
            (Some((1, 2, 2)), true),
        ] {
            let mut cars = field();
            if let Some((attack_team, emp_team, leader_team)) = teams {
                cars[attacker].team = Some(attack_team);
                cars[rescuer].team = Some(emp_team);
                cars[2].team = Some(leader_team);
            }
            let mut game = ItemState::for_grid([30, 20, 40], 0, 42);
            for (slot, item) in [(attacker, Ufo), (rescuer, Emp)] {
                cars[slot].pressed = true;
                assert!(game.cars[slot].insert(item, 2, 0));
            }
            game.tick_on_course(&rules, &cars, 16, 1, 0, &mut NoCourse)?;
            assert!(game
                .events
                .iter()
                .any(|e| { e.item == Ufo && e.outcome == Outcome::Cast && e.target == 2 }));
            assert_eq!(
                game.casts
                    .iter()
                    .filter(|c| c.item == Emp && c.phase == "hit")
                    .map(|c| c.target)
                    .collect::<Vec<_>>(),
                if rescued { vec![2] } else { vec![] }
            );
            cars[attacker].pressed = false;
            cars[rescuer].pressed = false;
            game.tick_on_course(&rules, &cars, 176, 11, 0, &mut NoCourse)?;
            assert_eq!(
                game.events
                    .iter()
                    .any(|e| { e.item == Ufo && e.outcome == Outcome::Hit && e.target == 2 }),
                !rescued,
                "attacker {attacker}, teams {teams:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn team_emp_checks_eligibility_on_the_press_even_after_ufo_impact() -> Result<(), String> {
    let mut rules = test_rules(Ufo);
    rules.defs.extend(test_rules(Emp).defs);
    rules.defs.get_mut("ufo").unwrap().use_ms = 32;
    for (sender, receiver, finish, spent, rescued) in [
        (true, true, None, true, true),
        (true, false, None, true, false),
        (true, false, Some(48.), true, false),
        (false, true, None, false, false),
    ] {
        let mut cars = field();
        for (car, team) in cars.iter_mut().zip([1, 2, 1]) {
            car.team = Some(team);
        }
        let mut game = ItemState::for_grid([30, 20, 40], 0, 42);
        assert!(game.cars[1].insert(Ufo, 2, 0));
        assert!(game.cars[0].insert(Emp, 2, 0));
        cars[1].pressed = true;
        game.tick_on_course(&rules, &cars, 16, 1, 0, &mut NoCourse)?;
        cars[1].pressed = false;
        game.tick_on_course(&rules, &cars, 32, 2, 0, &mut NoCourse)?;
        game.tick_on_course(&rules, &cars, 48, 3, 0, &mut NoCourse)?;
        assert!(game.events.iter().any(|event| {
            event.item == Ufo && event.target == 2 && event.outcome == Outcome::Hit
        }));

        // A missing connection alone says nothing about the room's eligibility decision.
        cars[2].active = receiver;
        cars[2].finish_ms = finish;
        cars[0].active = sender;
        cars[0].pressed = true;
        let actions = game.tick_on_course(&rules, &cars, 64, 4, 0, &mut NoCourse)?;
        assert_eq!(game.cars[0].slot.is_none(), spent);
        assert_eq!(
            game.events.iter().any(|event| {
                event.item == Emp && event.target == 2 && event.outcome == Outcome::Hit
            }),
            rescued
        );
        assert_eq!(actions.len(), usize::from(rescued));
        assert_eq!(
            game.casts.iter().any(|c| c.item == Ufo && c.target == 2),
            !rescued
        );
    }
    Ok(())
}
