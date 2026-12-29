use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_distance_bands_use_the_active_leaders_progress() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut race = PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            "cotton5",
            "bazzi",
            crate::RaceOptions {
                mode: RaceMode::grid(true, teams),
                ..crate::RaceOptions::new(1)
            },
            crate::Region::Cn,
            None,
        )?;
        for count in [2u8, 4, 8] {
            let mut drivers = roster(count);
            if teams {
                drivers = drivers.with_teams((0..count).map(|s| 1 + s % 2).collect())?;
            }
            let mut world = race.world_session(drivers, POLICY, None)?;
            let site = [142.5, 27., -527.5];
            world.enable_items(42, vec![site])?;
            for _ in 0..210 {
                world.advance(&[])?;
            }
            let before = world.checkpoint()?;
            let picker = usize::from(count - 1);
            // The first draw at seed 42 distinguishes all four pack columns.
            // Give the picker nonzero progress so using the leader's absolute
            // distance instead of the gap fails just below each boundary.
            let near = if teams {
                Item::RandomRocket
            } else {
                Item::Devil
            };
            let cases = [
                (300f64.next_down(), near),
                (300., Item::Rocket),
                (300f64.next_up(), Item::Rocket),
                (500f64.next_down(), Item::Rocket),
                (500., Item::Booster),
                (500f64.next_up(), Item::Booster),
            ];
            // In larger rooms the leader can also be a teammate of the picker.
            for leader in 0..if count > 2 { 2 } else { 1 } {
                for (gap, expected) in cases {
                    world.restore(&before)?;
                    let mut progress = vec![0.; count.into()];
                    progress[picker] = 8.;
                    progress[leader] = 8. + gap;
                    assert_eq!(progress[leader] - progress[picker], gap);
                    world.item_field.as_mut().unwrap().progress_fixture = Some(progress);
                    world.grid.contact_fixture(picker, site, [0.; 3])?;
                    world.advance(&[])?;
                    world.item_field.as_mut().unwrap().progress_fixture = None;
                    let state = world.items().unwrap();
                    let pickups: Vec<_> = state
                        .events
                        .iter()
                        .filter_map(|e| {
                            matches!(e.outcome, Outcome::Pickup(0)).then_some((e.owner, e.item))
                        })
                        .collect();
                    assert_eq!(
                        pickups,
                        [(count - 1, expected)],
                        "teams={teams} count={count} leader={leader} gap={gap:?}"
                    );
                    assert_eq!(state.cars[picker].slot, Some(expected));
                    assert_eq!(state.rng, 378_494_188);
                    assert_eq!(state.presentation().slots[picker].0[0], -1.);
                    for _ in 0..32 {
                        world.advance(&[])?;
                    }
                    assert_eq!(
                        world.items().unwrap().presentation().slots[picker].0[0],
                        f64::from(expected.slot_id())
                    );
                }
            }
        }
    }
    Ok(())
}
