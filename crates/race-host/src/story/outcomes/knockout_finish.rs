#![cfg(feature = "desktop")]

use super::*;

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_knockout_rival_finish_also_retires_trailing_recordings() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P3563_DATA").map_err(|e| e.to_string())?;
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_tomb:1:0", None)?;
    let mut session = race.start_headless(race.start_slot())?;
    let mission = race.story.as_mut().unwrap();

    // Locate the first rival crossing with the player behind every recording.
    session.last.route_lap = -1;
    session.last.continuous_distance = 10000.;
    while mission.report.passed.is_none() && session.last.elapsed_ms < 300000. {
        frame(mission, &mut session, 32)?;
    }
    assert_eq!(mission.report.reason, Some("eliminated"));
    assert!(mission.report.retired.is_empty());
    let crossing = session.last.elapsed_ms;
    // On retry, match the middle recording one tick before the crossing.
    // It keeps the tie, so only the rearmost kart is behind the player.
    mission.restart()?;
    session.restart(0.)?;
    session.last.route_lap = -1;
    session.last.continuous_distance = -10000.;
    while session.last.elapsed_ms + 64. < crossing {
        frame(mission, &mut session, 32)?;
    }
    let mut routes = Vec::new();
    for (i, sampler) in mission.rivals.iter_mut().enumerate() {
        let route = route_progress(&mut session, i, sampler, crossing - 32.)?;
        let keys = ranking_keys(&session, route[1] as i32, route[0] as usize, route[2])?;
        routes.push((keys, route[0] as u32, i + 1));
    }
    routes.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    assert!(routes[0].0 < routes[1].0);
    let ((lap, _, distance), section, _) = routes[1];
    session.last.route_lap = lap;
    session.last.section = section;
    session.last.local_distance = distance.into();
    frame(mission, &mut session, 32)?;
    assert!(mission.report.retired.is_empty());
    session.last.route_lap = -1;
    frame(mission, &mut session, 32)?;
    assert_eq!(session.last.elapsed_ms, crossing);
    assert_eq!(mission.report.reason, Some("eliminated"));
    assert_eq!(mission.report.retired, [routes[0].2]);
    assert!(!session.last.finished);
    session.try_end()?;
    Ok(())
}
