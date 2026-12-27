use super::*;

// Sample the exact display deadlines on a fork so the fixed-step replay
// still reaches the two UFO impacts on its original frame.
pub(super) fn emp_window<'a>(
    state: &ItemState,
    rules: &'a ItemRules,
    cars: &'a [Racer],
    pressed_at: u32,
) -> impl Iterator<Item = Result<(u32, ItemView), &'static str>> + 'a {
    let mut probe = state.clone();
    [0, 499, 500, 1499, 1500].into_iter().map(move |elapsed| {
        let now = pressed_at + elapsed;
        if elapsed != 0 {
            probe.tick(rules, cars, now, u64::from(now / 16), 0, fixed_destination)?;
        }
        Ok((elapsed, probe.presentation()))
    })
}

fn check_emp_window(
    state: &ItemState,
    rules: &ItemRules,
    cars: &[Racer],
    owner: usize,
    pressed_at: u32,
    cleared: bool,
) -> Result<(), String> {
    for sample in emp_window(state, rules, cars, pressed_at) {
        let (elapsed, view) = sample?;
        let now = pressed_at + elapsed;
        let stages: Vec<_> = view
            .active
            .iter()
            .filter(|c| c.item == Item::Emp)
            .map(|c| (c.phase.as_str(), c.owner, c.target, c.at, c.until))
            .collect();
        let mut expected = vec![];
        if elapsed < 500 {
            expected.push(("use", owner, owner, pressed_at, pressed_at + 500));
        }
        if cleared && elapsed < 1500 {
            expected.push(("hit", owner, owner, pressed_at, pressed_at + 1500));
        }
        assert_eq!(stages, expected, "EMP at {now} ms");
    }
    Ok(())
}

#[test]
#[ignore = "requires P1141 and P1616"]
fn concurrent_pickups_ignore_seat_order() -> Result<(), String> {
    for (version, seed, teams, shot) in [
        (1141, 1874, false, Item::AreaUfo),
        (1616, 1929, false, Item::AreaUfo),
        (1616, 1170, true, Item::Ufo),
    ] {
        let path =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing package")?;
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1; 2],
            &[[0.; 3], [0., 0., 350.]],
            teams,
            Purpose::Grid,
        )?;
        let mut results = vec![];
        for owner in 0..2 {
            let target = 1 - owner;
            let mut cars = [racer(0, 0.), racer(1, 0.)];
            cars[target] = racer(target as u8, 350.);
            if teams {
                cars[owner].team = Some(1);
                cars[target].team = Some(2);
            }
            let mut state = ItemState::new(2, 2, seed);
            state.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[owner].slot, Some(shot));
            assert_eq!(state.cars[target].slot, Some(Item::Emp));
            for step in 1..=32 {
                cars.iter_mut().for_each(|p| p.pressed = step == 1);
                state.tick(
                    &bank.rules,
                    &cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )?;
                if step == 1 {
                    cars.iter_mut().for_each(|p| p.pressed = false);
                    check_emp_window(&state, &bank.rules, &cars, target, 16, shot == Item::Ufo)?;
                    assert_eq!(
                        state.casts.iter().any(|c| c.item == shot && !c.hit),
                        shot == Item::AreaUfo
                    );
                }
            }
            let mut replay = state.clone();
            for run in [&mut state, &mut replay] {
                let after_emp = run.rng;
                for step in 33..=95 {
                    run.tick(
                        &bank.rules,
                        &cars,
                        step * 16,
                        step.into(),
                        0,
                        fixed_destination,
                    )?;
                }
                if shot == Item::AreaUfo {
                    assert_eq!(run.events.len(), 1);
                    let event = &run.events[0];
                    assert_eq!(
                        (event.item, event.target as usize, event.outcome),
                        (shot, target, Outcome::Hit)
                    );
                    assert!(run
                        .casts
                        .iter()
                        .any(|c| c.item == shot && c.hit && c.end == 4520));
                    assert_eq!(
                        run.rng,
                        after_emp.wrapping_mul(1664525).wrapping_add(1013904223)
                    );
                } else {
                    assert!(run.events.is_empty());
                    assert_eq!(run.rng, after_emp);
                }
            }
            assert_eq!(state, replay);
            let mut next = state.rng;
            results.push((
                state.rng,
                state.awards,
                bank.rules.draws.choose(&mut next, &cars, &cars[owner]),
            ));
        }
        assert_eq!(results[0], results[1]);
    }
    Ok(())
}

pub(super) fn ufo_emp_rules(client: &mut Client<'_>, teams: bool) -> Result<ItemRules, String> {
    let mut bank = RaceItems::field_for_grid(
        client,
        "village_R01",
        vec![1; 3],
        &[[1000.; 3]],
        teams,
        Purpose::Grid,
    )?;
    bank.load_items(client, vec!["areaUfo".into(), "ufo".into(), "emp".into()])?;
    Ok(bank.rules)
}

pub(super) fn ufo_emp_field(teams: bool) -> (ItemState, [Racer; 3]) {
    let mut cars = field();
    if teams {
        cars[0].team = Some(1);
        cars[1].team = Some(1);
        cars[2].team = Some(2);
    }
    let mut state = ItemState::new(3, 1, 42);
    state.cars[0].slot = Some(Item::Ufo);
    state.cars[1].slot = Some(Item::AreaUfo);
    state.cars[2].slot = Some(Item::Emp);
    (state, cars)
}

pub(super) fn tick_ufo_emp(
    state: &mut ItemState,
    rules: &ItemRules,
    cars: &mut [Racer; 3],
    tick: u32,
    step: u32,
) -> Result<(), String> {
    cars[0].pressed = tick == 1;
    cars[1].pressed = tick == 1;
    cars[2].pressed = tick == step;
    state.tick(rules, cars, tick * 16, tick.into(), 0, fixed_destination)?;
    if tick == step {
        cars.iter_mut().for_each(|car| car.pressed = false);
    }
    Ok(())
}

// Explicitly load both items, including when they are absent from a draw table.
#[test]
#[ignore = "requires P1243 and P3563"]
fn emp_distinguishes_ordinary_and_area_drag() -> Result<(), String> {
    for version in [1243, 3563] {
        let path =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing package")?;
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        for teams in [false, true] {
            let rules = ufo_emp_rules(&mut client, teams)?;
            // Press on launch, in flight, on the impact tick or after impact.
            for step in [1, 63, 95, 96] {
                let (mut state, mut cars) = ufo_emp_field(teams);
                for tick in 1..=129 {
                    tick_ufo_emp(&mut state, &rules, &mut cars, tick, step)?;
                    if tick < step {
                        assert!(state
                            .casts
                            .iter()
                            .any(|c| c.item == Item::Ufo && c.hit == (tick >= 95)));
                    } else {
                        assert!(!state.casts.iter().any(|c| c.item == Item::Ufo));
                    }
                    if tick == step {
                        check_emp_window(&state, &rules, &cars, 2, tick * 16, true)?;
                    }
                    if tick == 95 {
                        assert_eq!(
                            state
                                .events
                                .iter()
                                .any(|e| e.item == Item::Ufo && e.outcome == Outcome::Hit),
                            step == 96
                        );
                    }
                }
                assert!(!state.casts.iter().any(|c| c.item == Item::Ufo));
                assert!(state
                    .casts
                    .iter()
                    .any(|c| c.item == Item::AreaUfo && c.target == 2 && c.phase == "hit"));
                assert!(state
                    .casts
                    .iter()
                    .any(|c| c.item == Item::AreaUfo && c.target == 0 && c.phase == "area"));
            }
        }
    }
    Ok(())
}
