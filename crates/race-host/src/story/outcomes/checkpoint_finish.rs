use super::*;

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn checkpoint_lap_crossing_does_not_require_every_bonus_gate() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P3563_DATA").map_err(|e| e.to_string())?;
    for id in ["chapter1:12:0", "chapter2:2:0"] {
        let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let sections = &session.story_track.as_ref().unwrap().sections;
        let index = |name: &str| sections.iter().position(|s| s == name).unwrap() as u32;
        let first = index("checkPoint1");
        let second = index("checkPoint2");
        session.last.lap = 1;
        session.last.section = second;
        frame(m, &mut session, 16)?;
        assert_eq!(m.report.checkpoints, 0);
        assert!(m.report.passed.is_none());
        session.last.section = first;
        if let Some(goal) = m.checkpoint.as_ref().unwrap().next_speed() {
            session.last.speed_kmh = goal - 0.01;
            frame(m, &mut session, 16)?;
            assert_eq!(m.report.reason, Some("speedBelowTarget"));
            m.restart()?;
            session.restart(0.)?;
            session.last.lap = 1;
            session.last.section = first;
            session.last.speed_kmh = goal;
            frame(m, &mut session, 16)?;
            assert_eq!(m.report.checkpoints, 1);
            assert!(m.report.passed.is_none());
        } else {
            let limit = m.report.limit_ms.unwrap();
            frame(m, &mut session, limit - 16)?;
            assert!(m.report.limit_ms.unwrap() > limit);
            assert!(m.report.passed.is_none());
        }
        assert!(!m.checkpoint.as_ref().unwrap().all_passed());
        session.last.lap = m.laps + 1;
        session.last.finished = true;
        frame(m, &mut session, 16)?;
        assert_eq!(m.report.reason, Some("finishLine"), "{id}");
        assert_eq!(m.report.passed, Some(true));
        session.try_end()?;
    }
    Ok(())
}
