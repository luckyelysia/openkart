use super::*;

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_attack_finish_with_live_targets() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for id in [
        "chapter_black1:20:0",
        "chapter_black2:9:0",
        "chapter_fengshen:3:0",
    ] {
        let (pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let limit = m.report.limit_ms.unwrap();
        for delta in [2, 1, 0] {
            if delta != 2 {
                m.restart()?;
                session.restart(0.)?;
            }
            session.last.lap = 1;
            frame(m, &mut session, limit - 1)?;
            let stats = m.report.items.as_ref().unwrap();
            assert!(stats.targets > 0 && stats.destroyed == 0, "{id}");
            assert_eq!(m.report.passed, None);
            // Supply a lap crossing, without scripting any target impacts.
            session.last.lap = m.laps + 1;
            session.last.finished = true;
            frame(m, &mut session, delta)?;
            if delta < 2 {
                assert_eq!(m.report.passed, None, "{id}");
                session.last.revision.simulation += 1;
                session.last.time_ms += 1.;
                post_step(Some(m), &mut session)?;
            }
            assert_eq!(m.report.passed, Some(delta == 0), "{id}");
            assert_eq!(m.report.finish_ms, Some(limit + delta.min(1)));
            assert_eq!(
                m.report.reason,
                Some(if delta > 0 { "timeout" } else { "finishLine" }),
                "{id}"
            );
            assert_eq!(m.report.items.as_ref().unwrap().destroyed, 0);
        }
        session.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn attack_gates_and_laps_use_separate_deadlines() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (id, count, before, after) in [
        ("chapter_tomb:15:0", 3, 44000, 59000),
        ("chapter_maple:19:0", 4, 300000, 330000),
        ("chapter_fengshen2:12:0", 0, 115000, 115000),
    ] {
        let (pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for late in [true, false] {
            if !late {
                m.restart()?;
                s.restart(0.)?;
            }
            s.last.lap = 1;
            for n in 1..=count {
                s.last.section = s
                    .story_track
                    .as_ref()
                    .unwrap()
                    .sections
                    .iter()
                    .position(|tag| tag == &format!("checkPoint{n}"))
                    .unwrap() as u32;
                let dt = if n == count {
                    assert_eq!(m.report.limit_ms, Some(before));
                    before + u32::from(late) - s.last.elapsed_ms as u32
                } else {
                    16
                };
                frame(m, &mut s, dt)?;
            }
            if late && count > 0 {
                assert_eq!(m.report.reason, Some("timeout"));
                assert_eq!(m.report.limit_ms, Some(before));
                assert_eq!(m.report.checkpoints, count - 1);
                continue;
            }
            assert_eq!(m.report.checkpoints, count);
            assert_eq!(m.report.limit_ms, Some(after));
            let dt = after - s.last.elapsed_ms as u32 - if late { 0 } else { 96 };
            s.last.lap = m.laps + 1;
            s.last.finished = true;
            frame(m, &mut s, dt)?;
            assert_eq!(post_step(Some(m), &mut s)?, (false, None));
            s.last.revision.simulation += 1;
            s.last.time_ms += 96.;
            assert_eq!(post_step(Some(m), &mut s)?, (true, Some(!late)));
            assert_eq!(m.report.finish_ms, Some(after + if late { 96 } else { 0 }));
        }
        s.try_end()?;
    }
    Ok(())
}
