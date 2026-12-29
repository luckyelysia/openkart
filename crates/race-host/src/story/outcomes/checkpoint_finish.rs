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
        assert!(m.report.passed.is_none());
        assert_eq!(post_step(Some(m), &mut session)?, (false, None));
        frame(m, &mut session, 16)?;
        assert_eq!(m.report.reason, Some("finishLine"), "{id}");
        assert_eq!(m.report.passed, Some(true));
        session.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn checkpoint_deadline_frame_keeps_the_gate_event() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
    // Locate an actual bonus gate and a last speed gate on the loaded routes.
    // Record position inputs, leaving section, lap and mission events to the game.
    for (id, count, bonus) in [
        ("chapter1:12:0", 1, 13000),
        ("chapter_nemoBlock:11:0", 4, 0),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let mut positions = vec![];
        for tick in 0..1600 {
            if s.last.elapsed_ms > 0. {
                let pos = s.engine.sample_ahead(s.session, [6.]).unwrap()[0].unwrap();
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &pos)
                    .unwrap();
                positions.push(pos);
            }
            s.advance(f64::from(tick * TICK_MS), &[])?;
            if let Some(goal) = m.checkpoint.as_ref().unwrap().next_speed() {
                s.last.speed_kmh = goal;
            }
            if post_step(Some(m), &mut s)?.0 || m.report.checkpoints == count {
                break;
            }
        }
        assert_eq!(m.report.checkpoints, count);
        let end = positions.pop().unwrap();
        for late in [0, 2] {
            s.restart(0.)?;
            m.restart()?;
            let mut now = 0.;
            while s.last.elapsed_ms <= 0. {
                s.advance(now, &[])?;
                post_step(Some(m), &mut s)?;
                now += 16.;
                assert!(now < 10000.);
            }
            for p in &positions {
                s.engine.simulation_write(s.session, 1, 0, 0, 0, p).unwrap();
                s.advance(now, &[])?;
                now += 16.;
                if let Some(goal) = m.checkpoint.as_ref().unwrap().next_speed() {
                    s.last.speed_kmh = goal;
                }
                assert!(!post_step(Some(m), &mut s)?.0);
            }
            now -= 16.;
            let limit = f64::from(m.report.limit_ms.unwrap());
            let target = limit + f64::from(late);
            // Stop immediately before the crossing. Reach it on the deadline
            // or one physics substep later without overriding the race clock.
            let mut hold = [0.; 6];
            hold[..3].copy_from_slice(&s.last.position);
            while target - s.last.elapsed_ms > 16. {
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &hold)
                    .unwrap();
                now += (target - s.last.elapsed_ms - 16.).min(100.);
                s.advance(now, &[])?;
                assert!(!post_step(Some(m), &mut s)?.0);
            }
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, &end)
                .unwrap();
            s.advance(now + 16., &[])?;
            if let Some(goal) = m.checkpoint.as_ref().unwrap().next_speed() {
                s.last.speed_kmh = goal;
            }
            let r = post_step(Some(m), &mut s)?;
            assert_eq!(s.last.elapsed_ms, target);
            assert!(!s.last.finished);
            if late > 0 {
                assert_eq!(r, (true, Some(false)));
                assert_eq!(m.report.reason, Some("timeout"));
            } else if bonus > 0 {
                assert_eq!(r, (false, None));
            } else {
                assert_eq!(r, (true, Some(true)));
                assert_eq!(m.report.reason, Some("allSpeedGates"));
            }
            assert_eq!(m.report.checkpoints, count, "{id} offset {late}");
            assert_eq!(m.report.limit_ms, Some(limit as u32 + bonus));
            // A repeated observation must not award the gate twice or clear a timeout.
            post_step(Some(m), &mut s)?;
            assert_eq!(m.report.passed, r.1);
            assert_eq!(m.report.limit_ms, Some(limit as u32 + bonus));
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn checkpoint_lap_uses_the_next_observation_not_a_fixed_penalty() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter1:12:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    for (advance, pass) in [(None, false), (Some(0), true), (Some(1), false)] {
        m.restart()?;
        s.restart(0.)?;
        let limit = m.report.limit_ms.unwrap();
        s.last.lap = m.laps + 1;
        s.last.finished = true;
        s.last.elapsed_ms = f64::from(limit);
        s.last.time_ms = 30000.;
        assert_eq!(post_step(Some(m), &mut s)?, (false, None));
        assert_eq!(post_step(Some(m), &mut s)?, (false, None));
        // The first attempt is abandoned before the lap can be read.
        let Some(delta) = advance else { continue };
        s.last.time_ms += f64::from(delta);
        s.last.revision.simulation += 1;
        assert_eq!(post_step(Some(m), &mut s)?, (true, Some(pass)));
        assert_eq!(m.report.finish_ms, Some(limit + delta));
        assert_eq!(s.last.elapsed_ms, f64::from(limit));
    }
    s.try_end()
}
