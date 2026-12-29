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
    session.last.continuous_distance = -10000.;
    while mission.report.passed.is_none() && session.last.elapsed_ms < 300000. {
        frame(mission, &mut session, 32)?;
    }
    assert_eq!(mission.report.reason, Some("eliminated"));
    assert!(mission.report.retired.is_empty());
    let crossing = session.last.elapsed_ms;
    let mut distances = Vec::new();
    for (i, sampler) in mission.rivals.iter_mut().enumerate() {
        distances.push(route_progress(&mut session, i, sampler, crossing)?[4]);
    }
    distances.sort_by(f64::total_cmp);
    assert!(distances[0] < distances[1]);

    // On retry, pass only the trailing kart at the moment the leader finishes.
    mission.restart()?;
    session.restart(0.)?;
    session.last.continuous_distance = -10000.;
    while session.last.elapsed_ms + 32. < crossing {
        frame(mission, &mut session, 32)?;
    }
    session.last.continuous_distance = (distances[0] + distances[1]) / 2.;
    frame(mission, &mut session, 32)?;
    assert_eq!(mission.report.reason, Some("eliminated"));
    assert_eq!(mission.report.retired.len(), 1);
    assert!(!session.last.finished);
    session.try_end()?;
    Ok(())
}
