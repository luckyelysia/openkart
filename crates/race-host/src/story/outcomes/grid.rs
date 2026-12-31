#![cfg(feature = "desktop")]

use super::*;

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_ai_grid_survives_restart() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    // Each supported fleet size, including both sides of the grid.
    for (id, player_offset, rival_offsets) in [
        ("chapter_NewMoonhill:2:0", -2., &[0.][..]),
        ("chapter2:3:0", 2., &[0., -2.]),
        ("chapter_god:18:0", -4., &[0., -2., 2.]),
        ("chapter_camelot:9:0", 4., &[0., -2., 2., -4.]),
        ("extra1:2:0", -6., &[0., -2., 2., -4., 4.]),
        ("chapter_tomb:10:0", 0., &[-2.]),
        ("chapter_NewChina2:8:0", 0., &[-2., 2.]),
        ("chapter_abyss:2:0", 0., &[-2., 2., -4.]),
        ("chapter_abyss:17:0", 0., &[-2., 2., -4., 4.]),
        ("chapter_olympos:5:0", 0., &[-2., 2., -4., 4., -6.]),
    ] {
        let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for retry in [false, true] {
            if retry {
                m.restart()?;
                s.restart(0.)?;
            }
            s.advance(0., &[])?;
            m.update(&mut s)?;
            let rivals = s
                .engine
                .story_fleet_command(s.story_fleet.unwrap(), ScenarioRequest::observe())
                .map_err(|e| e.to_string())?
                .into_observations()?;
            let start = &s.story_track.as_ref().unwrap().start;
            let right = start.up.cross(start.forward);
            let check = |x: f64, z: f64, offset: f64| {
                let dx = x - start.position.x;
                let dz = z - start.position.z;
                assert!(
                    (dx - offset * right.x).hypot(dz - offset * right.z) < 0.01,
                    "{id} retry={retry} expected {offset}m along grid, got ({dx}, {dz})"
                );
            };
            check(s.last.position[0], s.last.position[2], player_offset);
            assert_eq!(rivals.len(), rival_offsets.len(), "{id}");
            for (rival, &offset) in rivals.iter().zip(rival_offsets) {
                let p = rival.position.course();
                check(p.x, p.z, offset);
            }
        }
        s.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_ai_releases_each_car_against_go() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    for (id, lead) in [
        ("chapter_NewMoonhill:7:0", 1000),
        ("chapter_moonhill:7:0", 1000),
        ("extra1:15:0", 3000),
        ("chapter_tomb:10:0", 0),
    ] {
        let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for now in (0..3000u32).step_by(16).chain([3000, 3016]) {
            s.advance(f64::from(now), &[])?;
            assert_eq!(crate::story::post_step(Some(m), &mut s)?, (false, None));
            let rivals = s
                .engine
                .story_fleet_command(s.story_fleet.unwrap(), ScenarioRequest::observe())
                .map_err(|e| e.to_string())?
                .into_observations()?;
            for rival in &rivals {
                if now <= 3000 - lead {
                    assert_eq!(rival.speed, 0., "{id} {now}");
                } else if now <= 3000 - lead + 16 || now == 3000 {
                    assert!(rival.speed > 0., "{id} {now}");
                }
                if rival.ex && (2992..=3000).contains(&now) {
                    assert_eq!(
                        serde_json::json!(rival)["state"]["status"],
                        u32::from(now == 3000),
                        "{id} {now}"
                    );
                }
            }
            if now <= 3000 {
                assert_eq!(s.last.elapsed_ms, 0., "{id} {now}");
            }
        }
        s.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_mixed_start_offsets_do_not_charge_for_locked_time() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter2:3:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    // Change only the authored release triggers. Neither offset is on the
    // simulation grid, so the first unlocked update has no travel time.
    let cars = &mut m.fleet.as_mut().unwrap().drivers;
    cars[0].start_tick = 100;
    cars[1].start_tick = -100;
    for now in (0..=3120u32).step_by(16) {
        s.advance(f64::from(now), &[])?;
        assert_eq!(crate::story::post_step(Some(m), &mut s)?, (false, None));
        if now < 2896 {
            continue;
        }
        let rivals = s
            .engine
            .story_fleet_command(s.story_fleet.unwrap(), ScenarioRequest::observe())
            .map_err(|e| e.to_string())?
            .into_observations()?;
        assert_eq!(rivals[0].speed > 0., now > 2912, "early at {now}");
        assert_eq!(rivals[1].speed > 0., now > 3104, "late at {now}");
    }
    s.try_end()
}
