use super::*;
use Item::*;

fn rules() -> ItemRules {
    let mut bank = test_rules(Thunderbolt);
    let d = bank.defs.get_mut(Thunderbolt.name()).unwrap();
    d.use_ms = 500;
    d.duration
        .extend([("warn", 1000), ("pre", 600), ("special", 1000)]);
    bank.defs.extend(test_rules(Shield).defs);
    bank.defs.extend(test_rules(Angel).defs);
    bank.defs.get_mut(Angel.name()).unwrap().affect_ms = 3000;
    bank
}

#[test]
fn thunderbolt_includes_hidden_opponents_in_race_order() -> Result<(), String> {
    for distance in [-1., 22.] {
        let mut cars = field();
        cars[2].distance = distance;
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].invisible_until = 200;
        game.cars[1].slot = Some(Thunderbolt);
        let targets = if distance < 0. { vec![0] } else { vec![2, 0] };
        let bank = rules();
        let mut times: Vec<_> = (0..=3104).step_by(16).collect();
        times.extend([499, 500, 999, 1000, 1599, 1601, 3099, 3100]);
        times.sort_unstable();
        for elapsed in times {
            let now = elapsed + 16;
            game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
            cars[1].pressed = false;
            assert!(game.cars[1].slot.is_none());
            for &target in &targets {
                assert_eq!(
                    game.cars[usize::from(target)].hit_until > steps(now),
                    (1600..3100).contains(&elapsed),
                    "stun at T+{elapsed}"
                );
            }
            if matches!(elapsed, 0 | 1600) {
                let outcome = if elapsed == 0 {
                    Outcome::Cast
                } else {
                    Outcome::Hit
                };
                assert_eq!(
                    game.events
                        .iter()
                        .map(|e| (e.target, e.outcome))
                        .collect::<Vec<_>>(),
                    targets.iter().map(|&k| (k, outcome)).collect::<Vec<_>>()
                );
            } else {
                assert!(game.events.is_empty());
            }
            let mut casts = game.casts.iter();
            if elapsed < 500 {
                let parent = casts.next().unwrap();
                assert_eq!((parent.phase, parent.target, parent.end), ("use", 1, 516));
            }
            if elapsed < 3100 {
                let stage = match elapsed {
                    0..1000 => ("warn", 16, 1016),
                    1000..1600 => ("pre", 1016, 1616),
                    _ => ("hit", 1616, 3116),
                };
                for &k in &targets {
                    let c = casts.next().unwrap();
                    assert_eq!(c.target, usize::from(k));
                    assert_eq!((c.phase, c.impact, c.end), stage);
                }
            }
            assert!(casts.next().is_none());
        }
    }
    Ok(())
}

#[test]
fn lightning_ties_use_vehicle_ids_and_empty_cast_spends_only_front() -> Result<(), String> {
    for ids in [[12, 41, 7], [41, 12, 7]] {
        for (distance, ahead) in [
            (1., false),
            (1.0_f64.next_up(), false),
            (f64::from(1.0_f32.next_up()), true),
        ] {
            let mut cars = field();
            cars[0].distance = distance;
            cars[1].distance = 1.;
            cars[2].team = Some(1);
            cars[1].team = Some(1);
            cars[0].team = Some(2);
            cars[1].pressed = true;
            let mut game = ItemState::for_grid(ids, 0, 42);
            assert!(game.cars[1].insert(Thunderbolt, 2, 0));
            assert!(game.cars[1].insert(Booster, 2, 700));
            game.tick_on_course(&rules(), &cars, 16, 1, 0, &mut NoCourse)?;
            let fired = ahead || ids[0] > ids[1];
            assert_eq!(game.events.len(), 1);
            let event = &game.events[0];
            assert_eq!(
                (event.item, event.target, event.outcome),
                if fired {
                    (Thunderbolt, 0, Outcome::Cast)
                } else {
                    (Thunderbolt, 1, Outcome::Miss)
                }
            );
            assert_eq!(game.cars[1].count(), 1);
            assert_eq!(game.cars[1].slot, Some(Booster));
            assert!(!game.cars[1].front_ready(699));
            assert!(game.cars[1].front_ready(700));
        }
    }
    Ok(())
}

#[test]
fn lightning_orders_both_targets_by_id_when_progress_rounds_equal() -> Result<(), String> {
    for ids in [[12, 41, 7], [41, 12, 7]] {
        let mut game = ItemState::for_grid(ids, 0, 42);
        let mut cars = [racer(0, 1.), racer(1, 1.), racer(2, 0.)];
        let lower_id = ids.iter().position(|&id| id == 12).unwrap();
        cars[lower_id].distance = 1.0_f64.next_up();
        game.cars[2].slot = Some(Thunderbolt);
        cars[2].pressed = true;
        game.tick_on_course(&rules(), &cars, 16, 1, 0, &mut NoCourse)?;
        let targets = game
            .events
            .iter()
            .map(|e| ids[e.target as usize])
            .collect::<Vec<_>>();
        assert_eq!(targets, [41, 12]);
    }
    Ok(())
}

#[test]
fn lightning_uses_all_progress_keys_before_vehicle_id() -> Result<(), String> {
    struct Course([ProgressKeys; 8]);
    impl ItemCourse for Course {
        fn progress_keys(&self) -> Option<[ProgressKeys; 8]> {
            Some(self.0)
        }
        fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
            unreachable!()
        }
        fn traps(
            &mut self,
            _: usize,
            _: &Racer,
            _: Item,
        ) -> Result<Option<Vec<TrapSite>>, &'static str> {
            unreachable!()
        }
    }
    let mut cars = [racer(0, 0.), racer(1, 1.), racer(2, 2.)];
    cars[2].pressed = true;
    for (a, b, order) in [
        ((0, 0, 0.), (-1, u32::MAX, 2.), [0, 1]),
        ((0, u32::MAX, 0.), (0, 1, 2.), [0, 1]),
        ((0, 1, 1.0_f32.next_up()), (0, 1, 1.), [0, 1]),
        ((0, 1, 0.), (0, 1, -0.), [1, 0]),
    ] {
        let mut course = Course([(-2, 0, 0.); 8]);
        course.0[..2].copy_from_slice(&[a, b]);
        let mut game = ItemState::for_grid([12, 41, 7], 0, 42);
        game.cars[2].slot = Some(Thunderbolt);
        game.tick_on_course(&rules(), &cars, 16, 1, 0, &mut course)?;
        assert_eq!(
            game.events.iter().map(|e| e.target).collect::<Vec<_>>(),
            order
        );
    }
    Ok(())
}

#[test]
fn ranked_finishers_stay_in_the_lightning_list_but_cannot_take_hits() -> Result<(), String> {
    let bank = rules();
    for (teams, expected) in [
        (None, &[0, 2][..]),
        (Some([2, 1, 1]), &[0]),
        (Some([1, 1, 2]), &[2]),
    ] {
        let mut cars = field();
        cars[0].active = false;
        cars[0].finish_ms = Some(900.);
        cars[0].distance = -1.;
        cars[1].pressed = true;
        if let Some(ids) = teams {
            for (car, team) in cars.iter_mut().zip(ids) {
                car.team = Some(team);
            }
        }
        let mut game = ItemState::for_grid([12, 7, 41], 0, 42);
        game.cars[1].slot = Some(Thunderbolt);
        let start = 960;
        game.tick_on_course(&bank, &cars, start, steps(start), 0, &mut NoCourse)?;
        assert_eq!(
            game.events.iter().map(|e| e.target).collect::<Vec<_>>(),
            expected
        );
        assert!(game.events.iter().all(|e| e.outcome == Outcome::Cast));
        assert_eq!(game.casts[0].phase, "use");
        assert!(game.casts.iter().all(|c| c.target != 0));
        cars[1].pressed = false;
        let now = start + 1600;
        let actions = game.tick_on_course(&bank, &cars, now, steps(now), 0, &mut NoCourse)?;
        assert_eq!(actions.len(), usize::from(expected.contains(&2)));
        assert_eq!(game.events.len(), actions.len());
        assert!(game
            .events
            .iter()
            .all(|e| e.target == 2 && e.outcome == Outcome::Hit));
        assert_eq!(game.cars[0].hit_until, 0);
    }
    Ok(())
}

#[test]
fn lightning_casts_for_a_lone_finisher_without_warning_or_hit() -> Result<(), String> {
    let bank = rules();
    let mut cars = field();
    cars[0].active = false;
    cars[0].finish_ms = Some(900.);
    cars[0].distance = -1.;
    cars[0].team = Some(2);
    cars[1].team = Some(1);
    cars[2].team = Some(1);
    cars[1].pressed = true;
    let mut game = ItemState::for_grid([12, 7, 41], 0, 42);
    game.cars[1].slot = Some(Thunderbolt);

    game.tick_on_course(&bank, &cars, 960, steps(960), 0, &mut NoCourse)?;
    assert_eq!(game.events.len(), 1);
    assert_eq!(
        (game.events[0].target, game.events[0].outcome),
        (0, Outcome::Cast)
    );
    assert_eq!(game.casts.len(), 1);
    assert_eq!((game.casts[0].target, game.casts[0].phase), (1, "use"));

    cars[1].pressed = false;
    game.tick_on_course(&bank, &cars, 2560, steps(2560), 0, &mut NoCourse)?;
    assert!(game.events.is_empty());
    assert_eq!(game.cars[0].hit_until, 0);
    assert!(game.casts.iter().all(|cast| cast.target != 0));
    Ok(())
}

#[test]
fn equal_finish_times_rank_by_vehicle_id_regardless_of_progress() {
    let left = GridStanding {
        progress: (1, 2, 3.),
        finish_ms: Some(900.),
        vehicle_id: 12,
    };
    let right = GridStanding {
        progress: (0, 0, 0.),
        vehicle_id: 41,
        ..left
    };
    assert!(right.race_order(&left).is_lt());
}

#[test]
fn story_lightning_does_not_invent_ids_for_equal_progress() {
    let game = ItemState::new(2, 0, 42);
    let cars = [racer(0, 1.), racer(1, 1.)];
    for owner in 0..2 {
        assert!(game.lightning_targets(&cars, owner, None).is_empty());
    }
}

#[test]
fn team_lightning_checks_angel_at_dispatch_and_again_at_impact() -> Result<(), String> {
    let bank = rules();
    for angel in [0, 2] {
        for activation in [16, 32, 48] {
            let mut cars = field();
            for (i, car) in cars.iter_mut().enumerate() {
                car.team = Some(if i == 1 { 1 } else { 2 });
            }
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(Thunderbolt);
            game.cars[angel].slot = Some(Angel);
            for now in [16, 32, 48, 1632] {
                cars[angel].pressed = now == activation;
                cars[1].pressed = now == 32;
                game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
                let events = game
                    .events
                    .iter()
                    .filter(|e| e.item == Thunderbolt)
                    .map(|e| e.outcome)
                    .collect::<Vec<_>>();
                if now == 32 {
                    assert_eq!(events, [Outcome::Cast; 2]);
                }
                if matches!(now, 32 | 48) {
                    assert_eq!(
                        game.casts.iter().filter(|c| c.phase == "warn").count(),
                        if activation > 32 { 2 } else { 0 }
                    );
                }
                if now == 1632 {
                    if activation > 32 {
                        assert_eq!(events, [Outcome::Blocked; 2]);
                    } else {
                        assert!(events.is_empty());
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn hidden_target_checks_angel_before_dispatch_or_just_before_impact() -> Result<(), String> {
    const T: u32 = 32;
    let bank = rules();
    for (team, angel_at, impact, final_phase) in [
        (true, T - 16, None, None),
        (true, T + 1599, Some(Outcome::Blocked), Some("special")),
        (false, T - 16, Some(Outcome::Blocked), Some("special")),
        (true, T + 1601, Some(Outcome::Hit), Some("hit")),
    ] {
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, -20.)];
        if team {
            for (car, id) in cars.iter_mut().zip([2, 1, 2]) {
                car.team = Some(id);
            }
        }
        let mut game = ItemState::for_grid([12, 41, 7], 0, 42);
        game.cars[0].invisible_until = 200;
        game.cars[1].slot = Some(Thunderbolt);
        let angel = if team { 2 } else { 0 };
        game.cars[angel].slot = Some(Angel);
        let warned = impact.is_some();
        for (now, expected, phase) in [
            (T - 16, None, None),
            (T, Some(Outcome::Cast), warned.then_some("warn")),
            (T + 1599, None, warned.then_some("pre")),
            (T + 1600, impact, final_phase),
            (T + 1601, None, final_phase),
        ] {
            cars[angel].pressed = now == angel_at;
            cars[1].pressed = now == T;
            game.tick_on_course(&bank, &cars, now, steps(now), 0, &mut NoCourse)?;
            let mut events = game.events.iter().filter(|e| e.item == Thunderbolt);
            assert_eq!(
                events.next().map(|e| (e.target, e.outcome)),
                expected.map(|o| (0, o))
            );
            assert!(events.next().is_none());
            let child = game
                .casts
                .iter()
                .find(|c| c.item == Thunderbolt && c.target == 0);
            assert_eq!(
                child.map(|c| c.phase),
                phase,
                "T={T} now={now} angel={angel_at}"
            );
        }
    }
    Ok(())
}

#[test]
fn lightning_rechecks_late_shield_after_skipping_both_deadlines() -> Result<(), String> {
    const T: u32 = 16;
    let mut game = ItemState::new(3, 0, 42);
    let bank = rules();
    let mut cars = field();
    game.cars[1].slot = Some(Thunderbolt);
    cars[1].pressed = true;
    game.tick(&bank, &cars, T, 1, 0, fixed_destination)?;
    cars[1].pressed = false;
    // Keep defense active across the skipped interval. The time of a
    // shield press inside an unobserved interval is not part of this test.
    game.cars[0].shield_until = steps(T + 4000);
    for first in [1599, 1600, 1601, 2599, 2600, 3099, 3100] {
        let mut game = game.clone();
        let now = T + first;
        let actions = game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
        let stages = game
            .casts
            .iter()
            .filter(|c| c.item == Thunderbolt)
            .map(|c| (c.target, c.phase, c.impact - T, c.end - T))
            .collect::<Vec<_>>();
        let expected = match first {
            ..1600 => vec![(2, "pre", 1000, 1600), (0, "pre", 1000, 1600)],
            1600..2600 => vec![(2, "hit", 1600, 3100), (0, "special", 1600, 2600)],
            2600..3100 => vec![(2, "hit", 1600, 3100)],
            _ => vec![],
        };
        assert_eq!(stages, expected, "first update at T+{first}");
        if first < 1600 {
            assert!(actions.is_empty());
            assert!(game.cars[0].shield_expiry() > steps(now));
            continue;
        }
        assert_eq!(game.cars[0].shield_expiry(), 0);
        let cues = game
            .history
            .events
            .iter()
            .filter(|e| {
                e.item == Some(Thunderbolt) && matches!(e.phase.as_str(), "hit" | "special")
            })
            .map(|e| (e.target, e.time - T))
            .collect::<Vec<_>>();
        assert_eq!(cues, [(2, 1600), (0, 1600)]);
        if first < 3100 {
            assert!(
                matches!(actions.as_slice(), [Action::Impact(i)] if game.casts[*i].target == 2)
            );
            assert_eq!(game.cars[2].hit_until, steps(now) + steps(3100 - first));
            game.tick(
                &bank,
                &cars,
                T + 3100,
                steps(T + 3100),
                0,
                fixed_destination,
            )?;
        } else {
            assert!(actions.is_empty());
        }
        assert_eq!(game.cars[2].hit_until, 0);
        assert!(game.casts.iter().all(|c| c.item != Thunderbolt));
    }
    Ok(())
}
