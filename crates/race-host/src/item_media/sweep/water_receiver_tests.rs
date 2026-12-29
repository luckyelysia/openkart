use super::*;
use game::test_fixtures::NoCourse;
use openkart_simulation::race_driver::{ItemReaction, WaterEscape};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_waterbomb_carrier_delivers_one_payload_to_two_blast_receivers() -> Result<(), String> {
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 30.)];
        if teams {
            // The closest car ahead is a teammate. The other team leads.
            for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
                car.team = Some(team);
            }
        }
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 1173, 1],
            &[cars[1].pos],
            teams,
            Purpose::Grid,
        )?;
        let rules = &bank.rules;
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "waterFly"
            })
            .ok_or("missing water fly draw")?;
        let mut state = ItemState::for_grid([1, 2, 3], 1, seed);
        let mut first_flight = None;
        for step in 0..=252u32 {
            let now = step * 16;
            if now == 16 {
                cars[1] = racer(1, -10.);
                cars[1].team = teams.then_some(1);
            }
            cars[1].pressed = now == 528;
            if now == 2544 {
                // Move after attachment. Only the new center reaches seat 2.
                cars[0] = racer(0, 80.);
                cars[0].team = teams.then_some(1);
                cars[2] = racer(2, 81.);
                cars[2].team = teams.then_some(2);
            }
            let actions = state.tick_on_course(rules, &cars, now, step.into(), 0, &mut NoCourse)?;
            let view = state.presentation();
            if now < 528 {
                assert_eq!(state.cars[1].slot, Some(Item::WaterbombFly));
                if now == 512 {
                    assert_eq!(view.slots[1].0, [120., -1., -1.]);
                }
                continue;
            }
            assert_eq!(view.slots[1].0, [-1.; 3]);
            if now < 4032 {
                assert!(actions.is_empty());
                let [carrier] = view.active.as_slice() else {
                    panic!("unexpected carrier state at {now}: {:?}", view.active);
                };
                assert_eq!(carrier.target, 0);
                assert_eq!(carrier.item, Item::WaterbombFly);
                if now < 2528 {
                    assert_eq!(carrier.owner, 1);
                    assert_eq!((carrier.phase.as_str(), carrier.until), ("use", 2528));
                    let pose = carrier.flight.expect("missing flight");
                    if now == 528 {
                        first_flight = Some(pose);
                    } else if now == 1504 {
                        assert_ne!(Some(pose), first_flight);
                    }
                } else {
                    assert_eq!((carrier.phase.as_str(), carrier.until), ("countdown", 4028));
                    assert!(carrier.flight.is_none());
                }
                continue;
            }
            let mut recipients = vec![];
            for action in actions {
                let Action::Impact(index) = action else {
                    panic!("unexpected payload action");
                };
                let hit = &state.casts[index];
                recipients.push(hit.target);
                assert_eq!(hit.item, Item::WaterbombFly);
                assert_eq!(hit.phase, "hit");
                let ItemReaction::Hit {
                    life_ms,
                    escape: Some(escape),
                    ..
                } = bank.motion.command(hit.item, hit.phase, now, hit.end - now)
                else {
                    panic!("missing payload reaction");
                };
                assert_eq!((life_ms, escape), (1000, WaterEscape::Coke));
                assert_eq!((escape.presses(), escape.delay_ms(life_ms)), (11, 750));
            }
            recipients.sort_unstable();
            assert_eq!(recipients, [0, 2]);
            let set = view.active.iter().find(|c| c.phase == "set").unwrap();
            assert_eq!((set.from, set.until), (cars[0].pos, 5032));
        }
    }
    Ok(())
}
