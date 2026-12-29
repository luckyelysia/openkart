use super::*;
use openkart_race_host::items::{Item, Outcome as ItemOutcome};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated ghost storage"]
fn item_modes_select_the_table_used_at_contact() -> Outcome<()> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let race = RaceId(42);
    // Change only the team assignment between runs. One draw distinguishes
    // the pools, another is shared by both and guards against forced changes.
    for (seed, individual, team) in [
        (88, Item::Rocket, Item::RandomRocket),
        (683, Item::WaterBomb, Item::WaterBomb),
    ] {
        for (mode, expected) in [(RaceMode::ItemSolo, individual), (RaceMode::ItemTeam, team)] {
            let mut row = serde_json::json!({
                "rider":{"kart":"cotton5","character":"bazzi"},
                "items":{"seed":seed,"boxes":[[142.5,27.,-527.5]]}
            });
            if mode == RaceMode::ItemTeam {
                row["teams"] = serde_json::json!([1, 2]);
            }
            let rules: Rules = serde_json::from_value(row)?;
            let (_, mut room) = prepare(&rules, Source::legacy(&data), "village_R01", 2, race)?;
            let m = room.manifest().clone();
            assert_eq!(m.rules.mode, mode);
            room.begin_loading(0)?;
            for entry in m.roster.entries() {
                room.loaded(0, race, entry.participant, &m)?;
            }
            let mut pickups = vec![];
            for step in 0..300u32 {
                // Seat 1 starts earlier. Only the trailing seat crosses the box.
                let batch = m
                    .roster
                    .entries()
                    .iter()
                    .map(|entry| {
                        let start = 204 - 9 * u32::from(entry.slot);
                        Controls(u8::from(step >= start), vec![]).input(
                            race,
                            entry.participant,
                            step,
                            u8::from(step > start),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                room.advance(race, u64::from(step) + 1, &batch)?;
                for event in &room.items().unwrap().events {
                    if let ItemOutcome::Pickup(index) = event.outcome {
                        pickups.push((event.owner, index, event.item));
                    }
                }
            }
            assert_eq!(pickups, [(0, 0, expected)], "{mode:?} seed={seed}");
            let state = room.items().unwrap();
            assert_eq!(state.cars[0].names().collect::<Vec<_>>(), [expected.name()]);
            assert!(state.cars[1].names().next().is_none());
            assert_eq!(
                state.presentation().slots[0].0[0],
                f64::from(expected.slot_id())
            );
        }
    }
    Ok(())
}
