use super::*;
use crate::{session::live::DrivingInput, ControlBindings, KeyCode};
use openkart_rules::race_items::Draws;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_use_keys_preserve_the_second_pickup_deadline() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "cotton5",
            "bazzi",
            crate::RaceOptions {
                mode: crate::RaceMode::grid(true, teams),
                ..crate::RaceOptions::new(1)
            },
            crate::Region::Cn,
        )?;
        let mut drivers = roster(2);
        if teams {
            drivers = drivers.with_teams(vec![1, 2])?;
        }
        let mut world = prepared.world_session(drivers, POLICY, None)?;
        // Keep both pickups on the starting straight for the rear trap ray.
        let boxes = [[142.5, 27., -527.5], [144.65, 27., -539.]];
        world.enable_items(42, boxes.to_vec())?;
        for step in 0..241 {
            // Constrain only the two draw pools and the contacts. The room
            // still resolves both pickups, slot assignment and use delays.
            if let Some((index, item)) = match step {
                210 => Some((0, Item::Shield)),
                226 => Some((1, Item::Banana)),
                _ => None,
            } {
                world.item_field.as_mut().unwrap().bank.draws = Draws::list(&[item.name().into()]);
                world.grid.contact_fixture(0, boxes[index], [0.; 3])?;
            }
            world.advance(&[])?;
        }
        let queue = |w: &WorldSession| w.items().unwrap().cars[0].names().collect::<Vec<_>>();
        assert_eq!(queue(&world), ["shield", "banana"]);
        let saved = world.checkpoint()?;
        for key in [
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::KeyA,
            KeyCode::KeyS,
            KeyCode::AltRight,
        ] {
            let swap = matches!(key, KeyCode::KeyS | KeyCode::AltRight);
            world.restore(&saved)?;
            let mut input = DrivingInput::new(ControlBindings::default());
            for step in 241..=258 {
                let click = matches!(step, 241 | 242 | 257 | 258);
                let mut actions = Vec::new();
                if click {
                    let now = (step * u64::from(crate::TICK_MS)) as f64;
                    input.press(key, false, now);
                    input.release(key, now);
                    let edges = input
                        .take_edges_through(now)
                        .into_iter()
                        .map(|edge| InputEdge {
                            action: edge.action,
                            down: edge.down,
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(edges.len(), 2);
                    assert_eq!(
                        edges[0].action,
                        if swap {
                            crate::action::SWAP_SLOT
                        } else {
                            crate::action::BOOST
                        }
                    );
                    actions.push(StepInput::from_edges(
                        RACE,
                        ParticipantId(1),
                        step,
                        step,
                        Action::default(),
                        &edges,
                    )?);
                }
                world.advance(&actions)?;
                if click {
                    let state = world.items().unwrap();
                    let used = state
                        .events
                        .iter()
                        .filter(|e| e.owner == 0 && e.outcome == Outcome::Cast)
                        .map(|e| e.item)
                        .collect::<Vec<_>>();
                    if swap {
                        // No account cards, even when both items are ready.
                        assert!(used.is_empty());
                        assert_eq!(queue(&world), ["shield", "banana"]);
                        continue;
                    }
                    match step {
                        241 => {
                            assert!(used.is_empty());
                            assert_eq!(queue(&world), ["shield", "banana"]);
                        }
                        242 => {
                            assert_eq!(used, [Item::Shield]);
                            assert_eq!(queue(&world), ["banana"]);
                        }
                        257 => {
                            assert!(used.is_empty());
                            assert_eq!(queue(&world), ["banana"]);
                        }
                        258 => {
                            assert_eq!(used, [Item::Banana]);
                            assert!(queue(&world).is_empty());
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
    Ok(())
}
