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
