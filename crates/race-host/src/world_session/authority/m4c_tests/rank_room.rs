use super::*;

#[test]
#[ignore = "P3563"]
fn room_rank_columns_follow_tied_seats_and_retirement() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut prepared = PreparedRace::load_room_driver(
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
        for n in [2usize, 4, 8] {
            let mut r = roster(n as u8);
            if teams {
                r = r.with_teams((0..n).map(|i| 1 + (i % 2) as u8).collect())?;
            }
            let mut room = prepared.authority(
                r,
                POLICY,
                Limits {
                    loading_steps: 20,
                    first_finish_steps: None,
                    grace_steps: 4,
                    finish_steps: 50,
                },
            )?;
            let sites: [[f64; 3]; 2] = [[142.5, 27., -518.], [142.5, 27., -527.5]];
            room.enable_items(2, sites.to_vec())?;
            let manifest = room.manifest().clone();
            room.begin_loading(0)?;
            for seat in manifest.roster.entries() {
                room.loaded(0, RACE, seat.participant, &manifest)?;
            }
            let batch = |t, skip| {
                (0..n)
                    .filter(|slot| *slot != skip)
                    .map(|i| super::super::m2_authority::neutral(RACE, t, i as u64 + 1))
                    .collect::<Vec<_>>()
            };
            for t in 0..220 {
                room.advance(RACE, t + 1, &batch(t, n))?;
            }
            let saved = room.checkpoint()?;
            // Seed 2 distinguishes the leader column from the nearby column in both modes.
            // For each site the picker contacts the same cube regardless of the rival.
            let near = if teams { Item::Devil } else { Item::Shield };
            let last = n - 1;
            for (picker, offset, missing, reload, expected) in [
                (0, 0_f64, false, false, Item::Banana),
                (last, 0., false, false, near),
                (last, 8., false, false, Item::Banana),
                (last, -8., false, false, near),
                (last, -8., true, false, Item::Banana),
                (last, -8., true, true, near),
            ] {
                room.restore(&saved)?;
                // The second site has zero route progress across both lanes.
                let cube = usize::from(offset == 0.);
                let site = sites[cube];
                let rival = if picker == 0 { last } else { 0 };
                let beside = [site[0] + 6., site[1], site[2] + offset];
                let skip = if missing { 0 } else { n };
                for t in 220..224 {
                    // A retired car freezes on its last active frame.
                    if t == 223 && offset != 0. {
                        room.world.grid.contact_fixture(rival, beside, [0.; 3])?;
                    }
                    room.advance(RACE, t + 1, &batch(t, skip))?;
                }
                assert!(!room.is_dnf(ParticipantId(1))?);
                for seat in 0..n {
                    let point = if seat == picker {
                        site
                    } else if seat == rival {
                        beside
                    } else {
                        [site[0] + 6., site[1], site[2] + 15.]
                    };
                    room.world.grid.contact_fixture(seat, point, [0.; 3])?;
                }
                room.advance_reconnecting(RACE, 225, &batch(224, skip), u8::from(reload))?;
                assert_eq!(room.is_dnf(ParticipantId(1))?, missing && !reload);
                let progress = room.frames()[picker].continuous_distance;
                assert_eq!(
                    progress.total_cmp(&room.frames()[rival].continuous_distance),
                    offset.total_cmp(&0.)
                );
                for (i, frame) in room.frames().iter().enumerate() {
                    if i != picker && i != rival {
                        assert!(frame.continuous_distance < progress);
                    }
                }
                let state = room.items().unwrap();
                assert_eq!(state.rng, 1_975_575_172);
                assert_eq!(state.cars[picker].slot, Some(expected), "teams={teams} n={n} slot={picker} offset={offset} missing={missing} reload={reload}");
                assert_eq!(state.events.len(), 1);
                let event = &state.events[0];
                assert_eq!(
                    (event.owner, event.item, event.outcome),
                    (picker as u8, expected, Outcome::Pickup(cube as u32))
                );
            }
        }
    }
    Ok(())
}
