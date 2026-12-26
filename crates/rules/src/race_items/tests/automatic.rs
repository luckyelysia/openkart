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
    let mut game = ItemState::for_grid([30, 20, 40], 0, seed);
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
    for item in LEADER {
        check(&launch(item, &cars, None, 42), item, Some(2));
    }
    for item in FLIES {
        check(&launch(item, &cars, None, 42), item, Some(0));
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
