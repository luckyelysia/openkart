use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563() -> Result<(), String> {
    check(3563)
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626() -> Result<(), String> {
    check(2626)
}

fn check(version: u32) -> Result<(), String> {
    let path =
        std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing package")?;
    let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (kart, reward) in [(856, Item::SirenShield), (1008, Item::Siren)] {
            for receiver in [1, 1457] {
                if receiver == 1457 && version != 3563 {
                    continue;
                }
                let mut cars = field();
                if team {
                    cars[0].team = Some(1);
                    cars[1].team = Some(2);
                    cars[2].team = Some(2);
                }
                let bank = RaceItems::field_for_grid(
                    &mut client,
                    "village_R01",
                    vec![receiver, kart, 1],
                    &[cars[1].pos],
                    team,
                    Purpose::Grid,
                )?;
                let rules = &bank.rules;
                // The packs differ in resistance data, but ordinary races
                // use the same contact roll even when the column is absent.
                assert_eq!(
                    rules
                        .bonuses
                        .values()
                        .any(|b| b.chance.contains_key("siren")),
                    version == 3563
                );
                let seed = (1..10000)
                    .find(|&seed| {
                        let mut rng = seed;
                        rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "magnet"
                    })
                    .ok_or("missing magnet draw")?;
                let mut earned = ItemState::new(3, 1, seed);
                earned.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
                assert_eq!(earned.cars[1].slot, Some(Item::Magnet));
                cars[1].pressed = true;
                earned.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(earned.cars[1].slot, Some(reward));
                cars[1].pressed = false;
                cars[1].pos[2] = -10.;
                let end = 1 + rules.defs["magnet"].use_ms.div_ceil(16);
                earned.tick(rules, &cars, end * 16, end.into(), 0, fixed_destination)?;
                let step = end + 1;
                cars[1].pressed = true;
                earned.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                cars[1].pressed = false;
                assert!(earned.cars[1].slot.is_none());
                assert_eq!(
                    earned.cars[1].shield_expiry() > u64::from(step),
                    reward == Item::SirenShield
                );
                // A brief encounter during launch or after the shield transition.
                for (guard, contact) in [(false, 1), (true, 1), (false, 14)] {
                    let mut run = earned.clone();
                    if guard {
                        run.cars[0].shield_until = u64::from(step) + 30;
                    }
                    let mut replay = run.clone();
                    for game in [&mut run, &mut replay] {
                        for offset in 1..=15 {
                            let t = step + offset;
                            cars[0].pos[2] = if offset == contact { -9. } else { 20. };
                            game.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
                            if offset == contact {
                                let outcome = if guard || receiver == 1457 {
                                    Outcome::Blocked
                                } else {
                                    Outcome::Hit
                                };
                                assert_eq!(
                                    game.events
                                        .iter()
                                        .map(|e| (e.owner, e.target, e.item, e.outcome))
                                        .collect::<Vec<_>>(),
                                    [(1, 0, reward, outcome)]
                                );
                                assert_eq!(game.cars[0].hit_until > 0, outcome == Outcome::Hit);
                            } else {
                                assert!(game.events.is_empty());
                            }
                        }
                        let expected = if guard {
                            earned.rng
                        } else {
                            earned.rng.wrapping_mul(1664525).wrapping_add(1013904223)
                        };
                        assert_eq!(game.rng, expected);
                        assert_eq!(game.cars[0].shield_until > 0, guard);
                        assert_eq!(game.awards, earned.awards);
                    }
                    assert_eq!(run, replay);
                }
            }
        }
    }
    Ok(())
}
