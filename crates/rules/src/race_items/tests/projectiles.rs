use super::*;

#[test]
fn flight_deadline_must_fit_before_publishing_the_tick() -> Result<(), String> {
    let rules = test_rules(Item::WaterFly);
    let mut cars = field();
    cars[1].pressed = true;
    let mut game = ItemState::new(3, 0, 90);
    game.cars[1].slot = Some(Item::WaterFly);
    let last = u64::MAX - steps(1500);
    let before = game.clone();
    let result = game.tick(&rules, &cars, 0, last + 1, 0, fixed_destination);
    assert!(matches!(result, Err("Item phase deadline overflow")));
    assert_eq!(game, before);
    game.tick(&rules, &cars, 0, last, 0, fixed_destination)?;
    assert_eq!(game.flights().next().unwrap().3, u64::MAX);
    Ok(())
}

#[test]
fn fly_launch_changes_height_without_shortening_the_approach() -> Result<(), String> {
    for (item, initial) in [(Item::WaterFly, 1.1808), (Item::SnowWaterFly, 0.)] {
        let rules = test_rules(item);
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 90);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        let flight = game.casts[0].flight.as_ref().unwrap();
        assert!((flight.matrix[14] - initial).abs() < 0.00001);
        cars[1].pressed = false;
        game.tick(&rules, &cars, 384, 24, 0, fixed_destination)?;
        game.tick(&rules, &cars, 400, 25, 0, fixed_destination)?;
        assert!((game.casts[0].flight.as_ref().unwrap().matrix[14] - 2.).abs() < 0.001);
        game.tick(&rules, &cars, 1488, 93, 0, fixed_destination)?;
        assert!(!game.casts[0].hit);
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Hit);
    }
    Ok(())
}

#[test]
fn magnet_force_stops_on_lost_target_and_timeout() -> Result<(), String> {
    for disconnect in [false, true] {
        let mut cars = field();
        cars[0] = racer(0, 5.);
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(Item::Magnet);
        let rules = test_rules(Item::Magnet);
        let a = game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        assert!(matches!(a.as_slice(), [Action::Pull(1, [0., 0., 4000.])]));
        cars[1].pressed = false;
        cars[0].active = !disconnect;
        let step = if disconnect { 1 } else { 94 };
        assert!(game
            .tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?
            .is_empty());
        assert!(game.casts.is_empty());
    }
    Ok(())
}

#[test]
fn rocket_balloon_replaces_countdown_and_emp() -> Result<(), String> {
    for item in [Item::CokeRocket, Item::LockdownRocket, Item::BlockRocket] {
        let rules = test_rules(item);
        check_balloon(&rules, item, 1000)?;
        for (ready, prob, effect, pop) in [(95, 100, 1, false), (94, 1, 1, true), (94, 1, 0, false)]
        {
            let mut game = ItemState::new(3, 0, 42);
            let mut cars = field();
            cars[0].balloon = Some((prob, effect));
            game.cars[0].balloon_ready = ready;
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            let a = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
            assert_eq!(
                a.iter().any(|a| matches!(a, Action::Balloon(0, false))),
                pop
            );
            assert_eq!(
                game.casts[0].phase,
                if item != Item::CokeRocket {
                    "countdown"
                } else {
                    "hit"
                }
            );
        }
    }
    Ok(())
}

#[test]
fn at09_balloon_cooldown_sums_wide_before_rounding() -> Result<(), String> {
    let mut rules = test_rules(Item::CokeRocket);
    for (lives, pop, ready) in [
        ([u32::MAX, 1], 268_435_456, 268_435_456),
        ([1, 1], 1, 1),
        ([1000, 1000], 63, 125),
    ] {
        rules.balloon_lives = lives;
        let (mut game, cars) = launch_coke_rocket(&rules, Some((100, 1)))?;
        let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert!(matches!(
            actions.as_slice(),
            [Action::Balloon(0, true), Action::Impact(0)]
        ));
        assert_eq!(game.cars[0].pop_until, 94 + pop);
        assert_eq!(game.cars[0].balloon_ready, 94 + ready);
    }
    Ok(())
}

#[test]
fn at09_missed_roll_only_pops_with_effect_one() -> Result<(), String> {
    let mut rules = test_rules(Item::CokeRocket);
    rules.balloon_lives = [u32::MAX, 1];
    for balloon in [None, Some((1, 0)), Some((1, 1))] {
        let (mut game, cars) = launch_coke_rocket(&rules, balloon)?;
        let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        let popped = balloon == Some((1, 1));
        assert_eq!(game.casts[0].phase, "hit");
        assert_eq!(
            matches!(actions.first(), Some(Action::Balloon(0, false))),
            popped
        );
        let deadline = if popped { 94 + 268_435_456 } else { 0 };
        assert_eq!(game.cars[0].pop_until, deadline);
        assert_eq!(game.cars[0].balloon_ready, deadline);
    }
    Ok(())
}

#[test]
fn at09_hit_deadline_overflow_rolls_back_after_balloon_pop() -> Result<(), String> {
    let mut rules = test_rules(Item::CokeRocket);
    rules.balloon_lives = [1, 1];
    let (mut game, cars) = launch_coke_rocket(&rules, Some((100, 1)))?;
    let before = game.clone();
    for step in [u64::MAX - 1, u64::MAX - 62] {
        let result = game.tick(&rules, &cars, 1504, step, 0, fixed_destination);
        assert!(matches!(result, Err("Item phase deadline overflow")));
        assert_eq!(game, before);
    }
    game.tick(&rules, &cars, 1504, u64::MAX - 63, 0, fixed_destination)?;
    assert_eq!(game.cars[0].hit_until, u64::MAX);
    Ok(())
}

#[test]
fn at09_balloon_deadline_overflow_rolls_back_the_tick() -> Result<(), String> {
    let rules = test_rules(Item::CokeRocket);
    let (mut game, cars) = launch_coke_rocket(&rules, Some((100, 1)))?;
    let before = game.clone();
    for step in [u64::MAX - 124, u64::MAX - 62] {
        let result = game.tick(&rules, &cars, 1504, step, 0, fixed_destination);
        assert!(matches!(result, Err("Item phase deadline overflow")));
        assert_eq!(game, before);
    }
    Ok(())
}

fn launch_coke_rocket(
    rules: &ItemRules,
    balloon: Option<(u32, u32)>,
) -> Result<(ItemState, [Racer; 3]), String> {
    let mut game = ItemState::new(3, 0, 42);
    let mut cars = field();
    cars[0].balloon = balloon;
    game.cars[1].slot = Some(Item::CokeRocket);
    cars[1].pressed = true;
    game.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    Ok((game, cars))
}

#[test]
fn lockdown_launcher_feedback_precedes_defenses_and_latches_on_entry() -> Result<(), String> {
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        for teams in [false, true] {
            check_launcher_feedback(item, teams)?;
        }
    }
    Ok(())
}

fn check_launcher_feedback(item: Item, teams: bool) -> Result<(), String> {
    let mut rules = test_rules(item);
    rules.defs.get_mut(item.name()).unwrap().duration.extend([
        ("set", 1000),
        ("empIgnore", 1000),
        ("empShield", 1000),
        ("empSpecial", 2000),
    ]);
    // A recipient reward and a kart roll would both be observable if the
    // launcher accidentally went through the regular impact path.
    rules.karts[1] = 1;
    rules
        .bonuses
        .entry(1)
        .or_default()
        .fired
        .insert(item.recipient_key().into(), ("shield".into(), 100));
    for gear in &mut rules.gear {
        gear.pet_rocket = Some(100);
    }
    let mut cars = field();
    cars[0].team = teams.then_some(2);
    cars[2].team = teams.then_some(1);
    let launcher = |distance| Racer {
        team: teams.then_some(1),
        ..racer(1, distance)
    };
    cars[1] = launcher(0.);
    let mut armed = ItemState::new(3, 0, 42);
    armed.cars[1].slot = Some(item);
    cars[1].pressed = true;
    armed.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    armed.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    let id = armed.casts[0].id;
    for (shield, special) in [(0, 0), (250, 0), (250, 260)] {
        let mut state = armed.clone();
        state.cars[1].shield_until = shield;
        state.cars[1].special_shield_until = special;
        state.cars[2].shield_until = 250;
        cars[1] = launcher(17.);
        // The launcher is outside. The primary is hit and the other driver
        // spends a shield, even on the same team as the launcher.
        state.tick(&rules, &cars, 2016, 126, 0, fixed_destination)?;
        assert_eq!(
            state
                .events
                .iter()
                .map(|e| (e.target, e.outcome))
                .collect::<Vec<_>>(),
            [(0, Outcome::Hit), (2, Outcome::Blocked)]
        );
        assert_eq!(state.cars[2].shield_until, 0);
        assert!(state
            .casts
            .iter()
            .any(|c| c.target == 2 && c.phase == "empShield"));
        let rng = state.rng;
        let inventory = state.cars[1];
        cars[1] = launcher(18.);
        cars[1].active = false;
        state.tick(&rules, &cars, 2032, 127, 0, fixed_destination)?;
        assert!(state.events.is_empty());
        // At the exact radius, the first active contact shows a shield
        // regardless of held protection, without a gameplay impact.
        cars[1].active = true;
        let actions = state.tick(&rules, &cars, 2048, 128, 0, fixed_destination)?;
        assert!(actions.is_empty());
        assert_eq!(state.events.len(), 1);
        let event = &state.events[0];
        assert_eq!(event.item, item);
        assert_eq!(
            (event.owner, event.target, event.cast, event.outcome),
            (1, 1, Some(id), Outcome::Blocked)
        );
        assert!(state
            .casts
            .iter()
            .any(|c| c.target == 1 && c.phase == "empIgnore" && c.end == 3048));
        for (step, distance) in [(129, 17.), (130, 19.)] {
            cars[1] = launcher(distance);
            state.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            assert!(state.events.is_empty());
        }
        assert_eq!(state.cars[1], inventory);
        assert_eq!((state.rng, state.awards), (rng, 0));
    }
    Ok(())
}

#[test]
fn lockdown_special_stops_countdown_or_secondary_without_spending_shield() -> Result<(), String> {
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        check_special_shield(item)?;
    }
    Ok(())
}

fn check_special_shield(item: Item) -> Result<(), String> {
    let mut rules = test_rules(item);
    rules
        .defs
        .get_mut(item.name())
        .unwrap()
        .duration
        .extend([("rocketSpecial", 2000), ("empSpecial", 2000)]);
    for (slot, at, phase) in [
        (0, 1504, "rocketSpecial"),
        (0, 1600, "rocketSpecial"),
        (2, 2016, "empSpecial"),
        (2, 2112, "empSpecial"),
    ] {
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        for time in [1504, 2016].into_iter().filter(|&time| time < at) {
            game.tick(
                &rules,
                &cars,
                time,
                (time / 16).into(),
                0,
                fixed_destination,
            )?;
        }
        game.cars[slot].special_shield_until = 200;
        game.cars[slot].shield_until = 180;
        let actions = game.tick(&rules, &cars, at, (at / 16).into(), 0, fixed_destination)?;
        assert_eq!(game.cars[slot].shield_until, 180);
        assert!(game
            .events
            .iter()
            .any(|e| e.target as usize == slot && e.item == item && e.outcome == Outcome::Blocked));
        let index = game
            .casts
            .iter()
            .position(|c| c.target == slot && c.phase == phase && c.end == at + 2000)
            .unwrap();
        assert_eq!(
            actions
                .iter()
                .any(|a| matches!(a, Action::Impact(i) if *i == index)),
            at == 2112
        );
        if slot == 0 {
            assert!(!game.casts.iter().any(|c| c.phase == "set"));
        } else {
            assert!(game.casts.iter().any(|c| c.target == 0 && c.phase == "hit"));
        }
    }
    Ok(())
}

#[test]
fn lockdown_late_shield_stops_primary_without_suppressing_secondary() -> Result<(), String> {
    for item in [Item::LockdownRocket, Item::BlockRocket] {
        check_late_shield(item)?;
    }
    Ok(())
}

fn check_late_shield(item: Item) -> Result<(), String> {
    let rules = test_rules(item);
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(item);
    cars[1].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert_eq!(
        (game.casts[0].target, game.casts[0].phase),
        (0, "countdown")
    );
    game.cars[0].shield_until = 150;
    game.tick(&rules, &cars, 2016, 126, 0, fixed_destination)?;
    assert_eq!(game.cars[0].shield_until, 0);
    let view = game.presentation();
    assert!(view
        .active
        .iter()
        .any(|c| c.target == 0 && c.phase == "empShield"));
    assert!(view
        .active
        .iter()
        .any(|c| c.target == 2 && c.phase == "sub"));
    assert!(!view
        .active
        .iter()
        .any(|c| c.phase == "countdown" || c.phase == "hit"));
    Ok(())
}

#[test]
fn lockdown_variants_keep_distinct_rewards_and_share_the_pulse() -> Result<(), String> {
    for (item, reward) in [
        (Item::LockdownRocket, Item::Shield),
        (Item::BlockRocket, Item::Booster),
    ] {
        let mut rules = test_rules(item);
        let fired = &mut rules.bonuses.entry(0).or_default().fired;
        fired.insert("lockdownRocket".into(), ("shield".into(), 100));
        fired.insert("blockRocket".into(), ("booster".into(), 100));
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        let id = game.casts[0].id;
        cars[1].pressed = false;
        for at in [1504, 2000] {
            let actions = game.tick(&rules, &cars, at, (at / 16).into(), 0, fixed_destination)?;
            assert!(actions.is_empty());
            assert_eq!(game.casts[0].phase, "countdown");
        }
        // The pulse follows the primary until deployed. The secondary is on the boundary.
        cars[0] = racer(0, 30.);
        cars[2] = racer(2, 32.);
        game.tick(&rules, &cars, 2016, 126, 0, fixed_destination)?;
        assert_eq!(game.events.len(), 2);
        for (slot, phase) in [(0, "hit"), (2, "sub")] {
            assert_eq!(game.cars[slot].slot, Some(reward));
            assert!(game
                .casts
                .iter()
                .any(|c| c.id == id && c.target == slot && c.phase == phase && c.item == item));
            assert!(game.events.iter().any(|e| e.target as usize == slot
                && e.item == item
                && e.cast == Some(id)
                && e.outcome == Outcome::Hit));
        }
        assert!(game.cars[0].hit_until > 126);
        assert_eq!(game.cars[2].hit_until, 0);
        game.tick(&rules, &cars, 2032, 127, 0, fixed_destination)?;
        assert!(game.events.is_empty());
        assert_eq!(game.awards, 2);
    }
    Ok(())
}

#[test]
fn concurrent_blasts_register_each_driver_once_per_source() -> Result<(), String> {
    use Item::*;
    use Outcome::{Hit, Miss};
    for item in [
        WaterBomb,
        CokeBomb,
        InfectedBomb,
        SnowBomb,
        PrisonBomb,
        PumpkinBomb,
        TimeBomb,
        TimeCokeBomb,
        TimeInfectedBomb,
        TimeSnowBomb,
    ] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        let (fuse, radius) = if item.timer() {
            (3000, 15.)
        } else {
            (1000, 10.)
        };
        d.use_ms = fuse;
        d.radius = radius;
        d.duration.insert("set", 1000);
        let mut cars = [racer(0, 20.), racer(1, 20.), racer(2, 20.)];
        let mut game = ItemState::new(3, 0, 42);
        for i in 0..2 {
            cars[i].team = Some(1);
            cars[i].pressed = true;
            game.cars[i].slot = Some(item);
        }
        cars[2].team = Some(2);
        cars[2].pos[0] = radius + 0.01;
        game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
        cars.iter_mut().for_each(|car| car.pressed = false);
        for (elapsed, x, expected) in [
            (fuse - 1, 0., &[][..]),
            (
                fuse,
                radius + 0.01,
                &[(0, 0, Hit), (0, 1, Hit), (1, 0, Miss), (1, 1, Miss)],
            ),
            (fuse + 1, radius, &[(0, 2, Hit), (1, 2, Miss)]),
            (fuse + 500, radius + 0.01, &[]),
            (fuse + 999, 0., &[]),
        ] {
            let now = 16 + elapsed;
            cars[2].pos[0] = x;
            game.tick(&rules, &cars, now, steps(now), 0, fixed_destination)?;
            // Both sources register contact. The first stun prevents a second spin.
            let contacts: Vec<_> = game
                .events
                .iter()
                .map(|e| (e.owner, e.target, e.outcome))
                .collect();
            assert_eq!(contacts, expected, "{item:?} at {elapsed}");
        }
    }

    // A kart that has never touched any source can still enter the radius
    // during the final live millisecond, but not at the exact expiry edge.
    for item in [
        WaterBomb,
        CokeBomb,
        InfectedBomb,
        SnowBomb,
        PrisonBomb,
        PumpkinBomb,
        TimeBomb,
        TimeCokeBomb,
        TimeInfectedBomb,
        TimeSnowBomb,
    ] {
        let mut rules = test_rules(item);
        let def = rules.defs.get_mut(item.name()).unwrap();
        let fuse = if item.timer() { 3000 } else { 1000 };
        def.use_ms = fuse;
        def.radius = 10.;
        def.duration.insert("set", 1000);
        for (offset, expected) in [(fuse + 999, true), (fuse + 1000, false)] {
            let mut cars = [racer(0, 20.), racer(1, 20.), racer(2, 20.)];
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            cars[2].pos[0] = 10.;
            let now = 16 + offset;
            game.tick(&rules, &cars, now, steps(now), 0, fixed_destination)?;
            assert_eq!(
                game.events
                    .iter()
                    .any(|event| event.target == 2 && event.outcome == Hit),
                expected,
                "{item:?} at +{offset}ms"
            );
        }
    }
    Ok(())
}

#[test]
fn emp_before_flight_during_flight_and_after_impact() -> Result<(), String> {
    for item in [Item::Ufo, Item::AreaUfo] {
        let mut rules = test_rules(item);
        rules
            .defs
            .get_mut(item.name())
            .unwrap()
            .duration
            .insert("area", 1000);
        rules.defs.extend(test_rules(Item::Emp).defs);
        rules.defs.get_mut("emp").unwrap().use_ms = 500;
        for press in [16, 1531, 1533, 3033] {
            let mut cars = field();
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(item);
            game.cars[2].slot = Some(Item::Emp);
            let mut times = [32, 1532, press, 3032];
            times.sort_unstable();
            for now in times {
                cars[1].pressed = now == 32;
                cars[2].pressed = now == press;
                game.tick(&rules, &cars, now, steps(now), 0, fixed_destination)?;
                if now == 32 {
                    assert!(game
                        .events
                        .iter()
                        .any(|event| { event.item == item && event.outcome == Outcome::Cast }));
                    assert!(game
                        .casts
                        .iter()
                        .any(|cast| cast.item == item && cast.start == 32 && !cast.hit));
                }
                if now == press {
                    let cleared = item == Item::Ufo && (32..3032).contains(&press);
                    assert_eq!(
                        game.casts
                            .iter()
                            .any(|c| c.item == Item::Emp && c.phase == "hit" && c.target == 2),
                        cleared,
                        "{item:?} at {press}"
                    );
                    if press == 1533 && item == Item::AreaUfo {
                        assert!(game
                            .casts
                            .iter()
                            .any(|c| c.phase == "area" && c.target == 0));
                        assert!(game.casts.iter().any(|c| c.phase == "hit" && c.target == 2));
                    }
                }
                if now == 1532 {
                    assert_eq!(
                        game.events
                            .iter()
                            .any(|e| e.item == item && e.target == 2 && e.outcome == Outcome::Hit),
                        item == Item::AreaUfo || press != 1531
                    );
                }
            }
            if press == 1531 || press == 1533 {
                let mut cars = field();
                let mut state = ItemState::new(3, 0, 42);
                state.cars[1].slot = Some(item);
                state.cars[2].slot = Some(Item::Emp);
                cars[1].pressed = true;
                state.tick(&rules, &cars, 32, steps(32), 0, fixed_destination)?;
                cars[1].pressed = false;
                let emp_at = press + 500;
                let mut times = [press, 1532, emp_at];
                times.sort_unstable();
                for now in times {
                    cars[2].pressed = now == press;
                    state.tick(&rules, &cars, now, steps(now), 0, fixed_destination)?;
                }
                if item == Item::Ufo {
                    assert!(
                        state
                            .casts
                            .iter()
                            .all(|cast| cast.item != Item::Ufo || cast.target != 2),
                        "ordinary UFO and its drag must be removed at EMP impact {press}"
                    );
                    assert!(state
                        .casts
                        .iter()
                        .any(|cast| cast.item == Item::Emp && cast.phase == "hit"));
                }
                if item == Item::AreaUfo {
                    assert!(state.casts.iter().any(|c| c.item == item && c.target == 0));
                    assert!(state.casts.iter().any(|c| c.item == item && c.target == 2));
                }
            }
        }
    }
    Ok(())
}
