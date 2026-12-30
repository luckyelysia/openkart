use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated ghost storage"]
fn overlapping_notices_only_allow_an_unseen_optional_extension_to_be_absent() -> Outcome<()> {
    let data = Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?);
    let rules: Rules = serde_json::from_value(serde_json::json!({
        "rider":{"kart":"cotton5","character":"bazzi"},
        "items":{"seed":88,"boxes":[[142.5,27.,-527.5],[142.5,27.,-527.6]]}
    }))?;
    for case in [
        "legacy",
        "current",
        "lost",
        "different",
        "inventory",
        "reserve",
        "cooldown",
        "contact",
        "last",
    ] {
        let (_, grid) = prepare(&rules, data.clone(), "village_R01", 2, RaceId(42))?;
        let seats = grid
            .manifest()
            .roster
            .entries()
            .iter()
            .map(|e| Seat::new(&grid.manifest().roster, e.participant, POLICY))
            .collect::<Result<Vec<_>, _>>()?;
        let mut display = Display::open(grid, None, None)?;
        let mut overlaps = 0;
        for step in 0..300u32 {
            let commands = [204, 195].map(|start| Some(Controls(u8::from(step >= start), vec![])));
            display.applied(1, step, 0, &commands);
            let grid = display.grid.as_ref().unwrap();
            let local = World::capture(grid);
            let mut snap =
                Broadcast::new(grid, &seats, 0, local.clone()).snapshot(grid, Some(0), true, true);
            snap.frames.extend_from_slice(grid.frames());
            let clean = snap.clone();
            let world = snap.world.as_mut().unwrap();
            let items = world.items.as_mut().unwrap();
            if let Some(prefix) = items.view.pickup_prefix.as_mut() {
                overlaps += 1;
                let i = (0..2).find(|&i| !prefix[i].is_empty()).unwrap();
                match case {
                    "current" => (),
                    "lost" if overlaps == 1 => (),
                    "different" => prefix[i][0] = toggle(prefix[i][0]),
                    _ => {
                        items.view.pickup_prefix = None;
                        match case {
                            "inventory" => assert!(items.cars[i].slot.take().is_some()),
                            "reserve" => items.view.slots[i].0[1] += 1.,
                            "cooldown" => items.ready[0] += 1,
                            "contact" => world.contacts.push((1, [0, 1])),
                            "last" => items.view.pickups[i] = toggle(items.view.pickups[i]),
                            _ => (),
                        }
                    }
                }
            } else if overlaps == 0 {
                continue;
            }
            let bytes = serde_json::to_vec(&snap)?;
            let received: NetworkSnapshot = serde_json::from_slice(&bytes)?;
            display.baseline(&received, 1)?;
            assert_eq!(serde_json::to_vec(&received)?, bytes);
            let keep = matches!(case, "legacy" | "current") || (case == "lost" && overlaps == 1);
            assert_eq!(display.grid.is_some(), keep, "{case} at {}", snap.end);
            let driver = FollowDriver {
                next: snap.end + 1,
                ..Default::default()
            };
            display.forecast(&driver, 1)?;
            assert_eq!(display.guesses.contains_key(&driver.next), keep, "{case}");
            if !keep {
                display.baseline(&clean, 1)?;
                assert!(display.grid.is_none());
                break;
            }
            assert_eq!(World::capture(display.grid.as_ref().unwrap()), local);
        }
        assert!(overlaps > 0);
        if case == "lost" {
            assert_eq!(overlaps, 2);
        }
        if matches!(case, "legacy" | "current") {
            assert!(overlaps > 1);
        }
    }
    Ok(())
}

fn toggle(icon: Option<u8>) -> Option<u8> {
    if icon.is_some() {
        None
    } else {
        Some(8)
    }
}
