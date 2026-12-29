use super::*;

fn driver(track: &str, teams: bool) -> Result<PreparedRace, String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    PreparedRace::load_room_driver(
        data.as_ref(),
        track,
        "cotton5",
        "bazzi",
        crate::RaceOptions {
            mode: RaceMode::grid(true, teams),
            ..crate::RaceOptions::new(1)
        },
        crate::Region::Cn,
        None,
    )
}

fn drivers(teams: bool) -> Result<Roster, String> {
    let r = roster(2);
    if teams {
        Ok(r.with_teams(vec![1, 2])?)
    } else {
        Ok(r)
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_bootstrap_reports_the_first_blocker_on_movable_cube_tracks() -> Result<(), String> {
    for id in [
        "abyss_I01",
        "abyss_I03",
        "factory_I03",
        "fengshen_I03",
        "fengshen_I04",
        "fengshen_I05",
        "god_I02",
        "ice_I10",
        "nemo_I01",
        "olympos_I02",
        "olympos_S02",
        "tomb_I08",
    ] {
        for teams in [false, true] {
            // On five tracks the road listener precedes the cube in the ledger.
            let (prefix, suffix) = match id {
                "fengshen_I04" | "god_I02" | "olympos_I02" | "olympos_S02" | "tomb_I08" => (
                    "Track admission rejected ToRoad ",
                    ": route-event-listener-unclosed",
                ),
                _ => (
                    "Track admission rejected ToMovableObject ",
                    ": cube-mode-unclosed",
                ),
            };
            let mut prepared = driver(id, teams)?;
            let Err(message) = prepared.world_session(drivers(teams)?, POLICY, None) else {
                panic!("{id} teams={teams} unexpectedly entered the room");
            };
            assert!(
                message.starts_with(prefix) && message.ends_with(suffix),
                "{id} teams={teams} {message}"
            );
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_tagged_fixed_cubes_keep_their_indices_in_pickups_and_display() -> Result<(), String> {
    use crate::item_media::{Purpose, RaceItems};
    use openkart_resources::track_admission::story_cubes;

    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let id = "factory_I06";
    let graph = openkart_resources::parse_track(&client.read_track(id)?.bytes)?;
    let fixed = story_cubes(&graph)?;
    // Includes eight ordinary placements with an itemCube property.
    assert_eq!(fixed.len(), 39);
    for teams in [false, true] {
        let mut prepared = driver(id, teams)?;
        let mut world = prepared.world_session(drivers(teams)?, POLICY, None)?;
        // An empty override on both sides selects the authored layout.
        world.enable_items(938, vec![])?;
        let rules = &world.item_field.as_ref().unwrap().bank;
        assert_eq!(rules.cubes, fixed);
        let mut media = RaceItems::field_for_grid(
            &mut client,
            id,
            rules.karts.clone(),
            &[],
            teams,
            Purpose::Display,
        )?
        .media;
        assert_eq!(media.cubes.iter().map(|c| c.pos).collect::<Vec<_>>(), fixed);
        for _ in 0..210 {
            world.advance(&[])?;
        }
        let saved = world.checkpoint()?;
        for (index, &point) in fixed.iter().enumerate() {
            world.restore(&saved)?;
            world.grid.contact_fixture(0, point, [0.; 3])?;
            world.advance(&[])?;
            let state = world.items().unwrap();
            assert!(
                state
                    .events
                    .iter()
                    .any(|e| e.owner == 0 && e.outcome == Outcome::Pickup(index as u32)),
                "{id} teams={teams} index={index}"
            );
            assert_eq!(state.cars[0].names().count(), 1);
            let view = state.presentation();
            let now = view.now;
            let ready = view.taken[index];
            assert!(ready > now);
            media.accept_view(view, now);
            assert_eq!(media.cubes[index].ready, ready);
            assert!(media.placement("cube", index, ready - 1).is_none());
            assert!(media.placement("cube", index, ready).is_some());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_restores_the_dynamic_road_and_fixed_cube_together() -> Result<(), String> {
    for teams in [false, true] {
        let mut prepared = driver("desert_I01", teams)?;
        let mut world = prepared.world_session(drivers(teams)?, POLICY, None)?;
        assert!(world.grid.course_fixture()[0] > 0);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(world.enable_items(938, vec![[0., bad, 1.]]).is_err());
            assert!(world.items().is_none());
        }
        world.enable_items(938, vec![])?;
        let point = world.item_field.as_ref().unwrap().bank.cubes[0];
        for _ in 0..210 {
            world.advance(&[])?;
        }
        let saved = world.checkpoint()?;
        let boundary = world.grid.geometry_fixture();
        let mut history = Vec::new();
        for replay in [false, true] {
            if replay {
                world.restore(&saved)?;
                assert_eq!(world.grid.geometry_fixture(), boundary);
            }
            world.grid.contact_fixture(0, point, [0.; 3])?;
            for offset in 0..=32 {
                let frames = world.advance(&[])?.to_vec();
                let geometry = world.grid.geometry_fixture();
                let state = world.items().unwrap();
                let view = state.presentation();
                assert_eq!(view.now, (210 + offset) * crate::TICK_MS);
                if offset == 0 {
                    assert!(state
                        .events
                        .iter()
                        .any(|e| e.owner == 0 && e.outcome == Outcome::Pickup(0)));
                }
                assert!(geometry.0 > boundary.0);
                let sample = (frames, geometry, serde_json::to_vec(&view).unwrap());
                if replay {
                    assert_eq!(history[offset as usize], sample);
                } else {
                    history.push(sample);
                }
            }
        }
    }
    Ok(())
}
