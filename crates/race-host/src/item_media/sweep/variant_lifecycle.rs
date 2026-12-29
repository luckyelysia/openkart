use super::*;
use game::{test_fixtures::NoCourse, LockArt};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_talisman_unlocks_the_leaders_shield_on_both_exits() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut cars = [racer(0, 300.), racer(1, 0.), racer(2, 150.)];
        if teams {
            for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                car.team = Some(team);
            }
        }
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 1565, 1],
            &[cars[1].pos, cars[0].pos],
            teams,
            Purpose::Grid,
        )?;
        let rules = &bank.rules;
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "ufo"
                    && rules.draws.choose(&mut rng, &cars, &cars[0]).0 == "shield"
            })
            .ok_or("missing UFO and shield draws")?;
        let mut state = ItemState::for_grid([1, 2, 3], 2, seed);
        let tick = |state: &mut ItemState, cars: &[Racer], now: u32| {
            state.tick_on_course(rules, cars, now, u64::from(now / 16), 0, &mut NoCourse)
        };
        tick(&mut state, &cars, 0)?;
        assert_eq!(state.cars[1].slot, Some(Item::Talisman));
        assert_eq!(state.cars[0].slot, Some(Item::Shield));
        for car in &mut cars {
            car.pos[0] += 20.;
        }
        let hit = 528 + rules.defs["talisman"].use_ms.div_ceil(16) * 16;
        for now in (16..=hit).step_by(16) {
            cars[1].pressed = now == 528;
            tick(&mut state, &cars, now)?;
            if now == 512 {
                assert_eq!(state.presentation().slots[1].0[0], 137.);
            }
        }
        cars[1].pressed = false;
        assert!(state.cars[1].slot.is_none());
        let view = state.presentation();
        let keys = view.talismans[0].unwrap().keys;
        assert!(view.talismans[1].is_none() && view.talismans[2].is_none());
        assert_eq!(view.slot_locks[0].unwrap().art, LockArt::Talisman);
        assert!(view.slots[0].1[0]);

        // Five correct answers still need five feedback intervals. Timeout
        // instead keeps the slot locked through the full post phase.
        for (solve, transition, release) in [(true, 576, 1088), (false, 4000, 4512)] {
            let mut run = state.clone();
            for age in (16..=release).step_by(16) {
                let now = hit + age;
                if solve && age <= 80 {
                    run.talisman_press(0, keys[(age / 16 - 1) as usize].into(), now);
                }
                cars[0].pressed = age == 96 || age == release - 32 || age == release;
                tick(&mut run, &cars, now)?;
                let view = run.presentation();
                assert_eq!(view.talismans[0].is_some(), age < transition);
                if age < release {
                    assert_eq!(run.cars[0].slot, Some(Item::Shield));
                    assert!(view.slots[0].1[0]);
                    let phase = if age < transition {
                        "hit"
                    } else if solve {
                        "escape"
                    } else {
                        "post"
                    };
                    assert_eq!(view.active[0].phase, phase);
                } else {
                    assert!(view.slot_locks[0].is_none());
                    assert!(run.cars[0].slot.is_none());
                    assert!(run.cars[0].shield_expiry() > u64::from(now / 16));
                    assert!(view.active.iter().all(|c| c.item != Item::Talisman));
                }
            }
        }
    }
    Ok(())
}
