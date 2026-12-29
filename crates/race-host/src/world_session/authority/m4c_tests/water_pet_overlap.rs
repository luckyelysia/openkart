use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_water_bomb_uses_the_receivers_pet_only_after_the_shield_misses() -> Result<(), String> {
    water_bomb_defense(false)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn vehicle_contact_during_bomb_flight_survives_room_restore() -> Result<(), String> {
    water_bomb_defense(true)
}

fn water_bomb_defense(contact: bool) -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let load = |pet| {
            PreparedRace::load_room_driver(
                data.as_ref(),
                "village_R01",
                "cotton5",
                "bazzi",
                crate::RaceOptions {
                    mode: RaceMode::grid(true, teams),
                    ..crate::RaceOptions::new(1)
                },
                crate::Region::Cn,
                Some(crate::RaceEquipmentSelection {
                    pet_id: Some(crate::EquipmentItem::Id(pet)),
                    ..Default::default()
                }),
            )
        };
        let mut drivers = roster(2);
        if teams {
            drivers = drivers.with_teams(vec![1, 2])?;
        }
        // Swap the two pets between the shooter and the target. The next
        // contact roll is exactly 30, equal to one threshold and below the other.
        for (target, shooter, chance, other_chance, exposed) in [
            (178, 35, 30, 40, Outcome::Hit),
            (35, 178, 40, 30, Outcome::Blocked),
        ] {
            let mut prepared = load(target)?;
            for shield in [false, true] {
                let mut room = prepared.authority_with_peers(
                    drivers.clone(),
                    POLICY,
                    Limits {
                        loading_steps: 20,
                        first_finish_steps: None,
                        grace_steps: 4,
                        finish_steps: 50,
                    },
                    std::iter::once(load(shooter)),
                )?;
                // The shield press consumes one draw. Align the two streams
                // immediately before impact without writing the RNG state.
                let seed = if shield { 27 } else { 1_058_846_398 };
                if contact {
                    room.enable_car_contact()?;
                }
                room.enable_items(seed, vec![[1e5; 3]])?;
                let gear = &room.world.item_field.as_ref().unwrap().bank.gear;
                assert_eq!(gear[0].pet_water_bomb, Some(chance));
                assert_eq!(gear[1].pet_water_bomb, Some(other_chance));
                super::super::m2_authority::start(&mut room)?;
                let idle = |_, _| Action::default();
                for t in 0..210 {
                    advance_pair(&mut room, t, idle)?;
                }
                room.world.items.as_mut().unwrap().cars[1].slot = Some(Item::WaterBomb);
                let neutral = |t, id| super::super::m2_authority::neutral(RACE, t, id);
                room.advance(RACE, 213, &[neutral(210, 1), tap(210, 2)])?;
                let bomb = room
                    .items()
                    .unwrap()
                    .casts
                    .iter()
                    .find(|cast| cast.item == Item::WaterBomb)
                    .ok_or("missing water bomb")?;
                let blast = u64::from(bomb.impact.div_ceil(crate::TICK_MS));
                let center = bomb.from;
                let cast = bomb.id;
                if contact {
                    // Replay a real vehicle impulse while the projectile is in flight.
                    // Neither the assigned cast nor the receiver's defense may be lost.
                    let saved = room.checkpoint()?;
                    let mut first = None;
                    for replay in [false, true] {
                        if replay {
                            room.restore(&saved)?;
                        }
                        let frame = room.frames()[0];
                        for (seat, speed) in [10., -10.].into_iter().enumerate() {
                            let point = std::array::from_fn(|k| {
                                frame.position[k] + frame.forward[k] * 2.1 * seat as f64
                            });
                            room.world.grid.contact_fixture(
                                seat,
                                point,
                                frame.forward.map(|x| x * speed),
                            )?;
                        }
                        advance_pair(&mut room, 211, idle)?;
                        assert_eq!(room.world.contact_events().len(), 1);
                        let active = room.items().unwrap();
                        assert!(active
                            .casts
                            .iter()
                            .any(|c| c.id == cast && c.item == Item::WaterBomb));
                        let result = (room.frames()[1].velocity, active.clone());
                        if let Some(previous) = &first {
                            assert_eq!(&result, previous);
                        } else {
                            first = Some(result);
                        }
                    }
                }
                for t in (if contact { 212 } else { 211 })..blast - 1 {
                    advance_pair(&mut room, t, idle)?;
                }
                if shield {
                    room.world.items.as_mut().unwrap().cars[0].slot = Some(Item::Shield);
                    room.advance(RACE, blast + 2, &[tap(blast - 1, 1), neutral(blast - 1, 2)])?;
                } else {
                    advance_pair(&mut room, blast - 1, idle)?;
                }
                let before = room.items().unwrap();
                assert_eq!(before.cars[0].shield_until > before.step, shield);
                assert_eq!(before.rng, 3_124_883_205);
                let approach = room.frames()[0].forward.map(|axis| axis * 4.);
                room.world.grid.contact_fixture(0, center, approach)?;
                advance_pair(&mut room, blast, idle)?;
                let state = room.items().unwrap();
                let contacts: Vec<_> = state
                    .events
                    .iter()
                    .filter(|e| e.item == Item::WaterBomb && e.cast == Some(cast))
                    .map(|e| (e.owner, e.target, e.outcome))
                    .collect();
                let expected = if shield { Outcome::Blocked } else { exposed };
                assert_eq!(
                    contacts,
                    [(1, 0, expected)],
                    "teams={teams} target={target} shield={shield}"
                );
                assert_eq!(state.cars[0].shield_until, 0);
                if contact {
                    assert_eq!(
                        state.cars[0].hit_until > state.step,
                        expected == Outcome::Hit
                    );
                }
                if shield {
                    assert_eq!(state.rng, 3_124_883_205);
                } else if exposed == Outcome::Blocked {
                    assert_eq!(state.rng, 1_317_082_272);
                } else {
                    assert_ne!(state.rng, 1_317_082_272);
                }
                if contact {
                    let impact = room.checkpoint()?;
                    let mut recovered = None;
                    for replay in [false, true] {
                        if replay {
                            room.restore(&impact)?;
                        }
                        for t in blast + 1..=blast + 300 {
                            advance_pair(&mut room, t, idle)?;
                        }
                        let end = room.items().unwrap();
                        assert!(end.cars[0].hit_until <= end.step);
                        assert!(end.casts.iter().all(|c| c.id != cast));
                        if let Some(previous) = &recovered {
                            assert_eq!(end, previous);
                        } else {
                            recovered = Some(end.clone());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
