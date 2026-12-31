use super::*;

fn guard_room() -> Result<WorldSession, String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut options = crate::RaceOptions::new(1);
    options.mode = crate::RaceMode::ItemTeam;
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "cotton5",
        "bazzi",
        options,
        crate::Region::Cn,
    )?;
    let drivers = roster(4).with_teams(vec![1, 1, 2, 2])?;
    let mut world = prepared.world_session(drivers, POLICY, None)?;
    world.enable_items(42, vec![[1e5; 3]])?;
    for _ in 0..210 {
        world.advance(&[])?;
    }
    Ok(world)
}

fn position_for_fly(world: &mut WorldSession, target: usize) -> Result<(), String> {
    let mut gaps = [0., 9., 16., -10.];
    gaps.swap(2, target);
    let origin = world.grid.frames()[0];
    for (i, ahead) in gaps.into_iter().enumerate() {
        let position = std::array::from_fn(|j| origin.position[j] + ahead * origin.forward[j]);
        world.grid.contact_fixture(i, position, [0.; 3])?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_water_fly_checks_the_first_registered_team_guard() -> Result<(), String> {
    let mut world = guard_room()?;
    position_for_fly(&mut world, 2)?;
    world.items.as_mut().unwrap().cars[0].slot = Some(Item::WaterFly);
    world.advance(&[tap(210, 1)])?;
    let flight = world
        .items()
        .unwrap()
        .casts
        .iter()
        .find(|c| c.item == Item::WaterFly)
        .ok_or("no water fly in flight")?;
    let target = flight.target;
    assert!(matches!(target, 2 | 3));
    let ally = target ^ 1;
    let impact = u64::from(flight.impact.div_ceil(crate::TICK_MS));
    while u64::from(world.steps()) + 4 < impact {
        world.advance(&[])?;
    }
    let before = world.checkpoint()?;
    for shield_first in [true, false] {
        world.restore(&before)?;
        let state = world.items.as_mut().unwrap();
        state.cars[target].slot = Some(Item::Shield);
        state.cars[ally].slot = Some(Item::Angel);
        let order = if shield_first {
            [target, ally]
        } else {
            [ally, target]
        };
        for seat in order {
            world.advance(&[tap(world.steps().into(), seat as u64 + 1)])?;
        }
        while u64::from(world.steps()) < impact {
            world.advance(&[])?;
        }
        let state = world.items().unwrap();
        let expiry = state.cars[target].shield_expiry();
        assert!(expiry > impact);
        assert!(state
            .casts
            .iter()
            .any(|c| c.item == Item::Angel && c.owner == ally && c.target == target));
        world.advance(&[])?;
        let state = world.items().unwrap();
        assert!(state.events.iter().any(|e| e.item == Item::WaterFly
            && e.target == target as u8
            && e.outcome == Outcome::Blocked));
        assert_eq!(state.cars[target].hit_until, 0);
        assert_eq!(
            state.cars[target].shield_expiry(),
            if shield_first { 0 } else { expiry }
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_simultaneous_guards_follow_seat_order_at_impact() -> Result<(), String> {
    let mut world = guard_room()?;
    let start = world.checkpoint()?;
    for target in [2, 3] {
        world.restore(&start)?;
        position_for_fly(&mut world, target)?;
        let ally = target ^ 1;
        world.items.as_mut().unwrap().cars[0].slot = Some(Item::WaterFly);
        world.advance(&[tap(210, 1)])?;
        let flight = world
            .items()
            .unwrap()
            .casts
            .iter()
            .find(|c| c.item == Item::WaterFly)
            .ok_or("no water fly in flight")?;
        assert_eq!(flight.target, target);
        let impact = u64::from(flight.impact.div_ceil(crate::TICK_MS));
        while u64::from(world.steps()) < impact {
            world.advance(&[])?;
        }
        let before = world.checkpoint()?;
        for participants in [[3, 4], [4, 3]] {
            world.restore(&before)?;
            let cars = &mut world.items.as_mut().unwrap().cars;
            cars[target].slot = Some(Item::Shield);
            cars[ally].slot = Some(Item::Angel);
            world.advance(&participants.map(|id| tap(impact, id)))?;
            let state = world.items().unwrap();
            assert!(state.cars[target].slot.is_none() && state.cars[ally].slot.is_none());
            assert!(state
                .casts
                .iter()
                .any(|c| c.item == Item::Angel && c.owner == ally && c.target == target));
            assert!(state.events.iter().any(|e| e.item == Item::WaterFly
                && e.target == target as u8
                && e.outcome == Outcome::Blocked));
            assert_eq!(state.cars[target].shield_expiry() == 0, target < ally);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_water_fly_rechecks_team_guards_on_expiry() -> Result<(), String> {
    let mut world = guard_room()?;
    let defs = &world.item_field.as_ref().unwrap().bank.defs;
    let flight_ticks = u64::from(defs[Item::WaterFly.name()].use_ms.div_ceil(crate::TICK_MS));
    let angel_ticks = u64::from(defs[Item::Angel.name()].affect_ms.div_ceil(crate::TICK_MS));
    let start = world.checkpoint()?;
    for (guard, seat) in [(Item::Shield, 2usize), (Item::Angel, 3)] {
        world.restore(&start)?;
        world.items.as_mut().unwrap().cars[seat].slot = Some(guard);
        world.advance(&[tap(210, seat as u64 + 1)])?;
        let state = world.items().unwrap();
        assert!(state.casts.iter().any(|c| c.item == guard && c.target == 2));
        // Measure the room's actual shield lifetime before scheduling the
        // replay. A short guard may need to start after the fly has launched.
        let duration = if guard == Item::Shield {
            state.cars[2].shield_expiry() - 210
        } else {
            angel_ticks
        };
        assert!(duration > 1 && flight_ticks > 1);
        let activate = 210 + flight_ticks;
        let deadline = activate + duration;
        for impact in [deadline - 1, deadline, deadline + 1] {
            world.restore(&start)?;
            let launch = impact - flight_ticks;
            for step in 210..=launch.max(activate) {
                let mut inputs = Vec::new();
                if step == launch {
                    position_for_fly(&mut world, 2)?;
                    world.items.as_mut().unwrap().cars[0].slot = Some(Item::WaterFly);
                    inputs.push(tap(step, 1));
                }
                if step == activate {
                    world.items.as_mut().unwrap().cars[seat].slot = Some(guard);
                    inputs.push(tap(step, seat as u64 + 1));
                }
                world.advance(&inputs)?;
                if step == activate {
                    let state = world.items().unwrap();
                    assert!(state.casts.iter().any(|c| c.item == guard && c.target == 2));
                    if guard == Item::Shield {
                        assert_eq!(state.cars[2].shield_expiry(), deadline);
                    }
                }
            }
            assert!(world
                .items()
                .unwrap()
                .casts
                .iter()
                .any(|c| c.item == Item::WaterFly
                    && c.target == 2
                    && u64::from(c.impact.div_ceil(crate::TICK_MS)) == impact));
            while u64::from(world.steps()) < impact {
                world.advance(&[])?;
            }
            let before = world.checkpoint()?;
            for backup in [false, true] {
                world.restore(&before)?;
                if backup {
                    let (other, item) = if guard == Item::Shield {
                        (3, Item::Angel)
                    } else {
                        (2, Item::Shield)
                    };
                    world.items.as_mut().unwrap().cars[other].slot = Some(item);
                    world.advance(&[tap(impact, other as u64 + 1)])?;
                } else {
                    world.advance(&[])?;
                }
                let state = world.items().unwrap();
                let expected = if backup || impact < deadline {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                };
                assert!(
                    state.events.iter().any(|e| e.item == Item::WaterFly
                        && e.target == 2
                        && e.outcome == expected),
                    "{guard:?} {impact}/{deadline} backup={backup} {:?}",
                    state.events
                );
                assert_eq!(
                    state.cars[2].shield_expiry() > impact,
                    backup && guard == Item::Angel && impact < deadline
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_water_escape_releases_the_item_slot_on_repeated_left_presses() -> Result<(), String> {
    for (item, presses, half_ms) in [(Item::WaterFly, 7, 500u32), (Item::WaterBomb, 11, 1000)] {
        let mut world = guard_room()?;
        position_for_fly(&mut world, 2)?;
        world.items.as_mut().unwrap().cars[0].slot = Some(item);
        world.advance(&[tap(210, 1)])?;
        let flight = world
            .items()
            .unwrap()
            .casts
            .iter()
            .find(|c| c.item == item)
            .ok_or("missing water attack")?;
        let impact = flight.impact.div_ceil(crate::TICK_MS);
        let center = flight.from;
        let target = if item == Item::WaterFly {
            flight.target
        } else {
            2
        };
        while world.steps() < impact {
            world.advance(&[])?;
        }
        if item == Item::WaterBomb {
            world.grid.contact_fixture(target, center, [0.; 3])?;
        }
        world.advance(&[])?;
        let state = world.items().unwrap();
        assert!(
            state.events.iter().any(|e| e.target as usize == target
                && e.item == item
                && e.outcome == Outcome::Hit),
            "{item:?} {:?}",
            state.events
        );
        let saved = world.checkpoint()?;
        let player = target as u64 + 1;
        for count in [presses - 1, presses] {
            world.restore(&saved)?;
            world.items.as_mut().unwrap().cars[target].slot = Some(Item::Shield);
            // Send complete taps on one side. Neither release edges nor a
            // different action should help reach the threshold.
            for _ in 0..count {
                let step = u64::from(world.steps());
                let edges = [true, false].map(|down| InputEdge {
                    action: crate::action::LEFT,
                    down,
                });
                world.advance(&[StepInput::from_edges(
                    RACE,
                    ParticipantId(player),
                    step,
                    step,
                    Action::default(),
                    &edges,
                )?])?;
            }
            let halfway = impact + half_ms.div_ceil(crate::TICK_MS);
            while world.steps() + 2 < halfway {
                world.advance(&[])?;
            }
            world.advance(&[tap(world.steps().into(), player)])?;
            assert_eq!(world.items().unwrap().cars[target].slot, Some(Item::Shield));
            while world.steps() < halfway + 2 {
                world.advance(&[])?;
            }
            world.advance(&[tap(world.steps().into(), player)])?;
            let state = world.items().unwrap();
            let released = count == presses;
            assert_eq!(
                state.cars[target].hit_until == 0,
                released,
                "{item:?} {count}"
            );
            assert_eq!(state.cars[target].slot.is_none(), released);
            assert_eq!(
                state.events.iter().any(|e| e.item == Item::Shield
                    && e.owner as usize == target
                    && e.outcome == Outcome::Cast),
                released
            );
        }
    }
    Ok(())
}
