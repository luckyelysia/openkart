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
        for late in [true, false] {
            if !late {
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
            frame(m, &mut session, if late { 2 } else { 1 })?;
            assert_eq!(m.report.passed, Some(!late), "{id}");
            assert_eq!(
                m.report.reason,
                Some(if late { "timeout" } else { "finishLine" }),
                "{id}"
            );
            assert_eq!(m.report.items.as_ref().unwrap().destroyed, 0);
        }
        session.try_end()?;
    }
    Ok(())
}
