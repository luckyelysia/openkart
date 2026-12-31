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

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn attack_rocket_commits_on_press_and_releases_the_saved_lock() -> Result<(), String> {
    use crate::{action, InputEdge};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_black1:20:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    // Look outwards at the outermost authored barrier. Change only the
    // sight line and key edges, never the inventory, aim or impact state.
    let (index, &[x, y, z]) = m
        .items
        .as_ref()
        .unwrap()
        .bank
        .media
        .positions
        .iter()
        .enumerate()
        .skip(1)
        .max_by(|a, b| a.1[2].total_cmp(&b.1[2]))
        .unwrap();
    for (attempt, (lateral, offset)) in [(7., 0), (0., 16), (0., 0), (0., -64)]
        .into_iter()
        .enumerate()
    {
        if attempt > 0 {
            m.restart()?;
            s.restart(0.)?;
        }
        let mut tick = 0;
        while s.last.elapsed_ms <= 0. {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            post_step(Some(m), &mut s)?;
            tick += 1;
            assert!(tick < 600);
        }
        let ammo = m.report.items.as_ref().unwrap().ammo;
        for down in [true, false] {
            s.advance(
                f64::from(tick * TICK_MS),
                &[InputEdge {
                    action: action::BOOST,
                    down,
                }],
            )?;
            tick += 1;
            // Deliberately reverse the sight line on release. A tracking
            // reticle must not acquire a fresh target on the release edge.
            s.last.position = [x + if down { lateral } else { 7. - lateral }, y, z - 10.];
            s.last.right = [1., 0., 0.];
            s.last.forward = [0., 0., 1.];
            post_step(Some(m), &mut s)?;
            let items = m.items.as_ref().unwrap();
            let stats = m.report.items.as_ref().unwrap();
            assert_eq!(stats.ammo, ammo - 1);
            if down {
                assert_eq!(
                    items.bank.media.view.aim(0),
                    Some((lateral == 0.).then_some(index))
                );
                assert!(items.game.casts.is_empty());
            } else {
                assert_eq!(items.bank.media.view.aim(0), None);
                assert_eq!(items.game.casts.len(), usize::from(lateral == 0.));
            }
        }
        if lateral == 0. {
            let shot = &m.items.as_ref().unwrap().game.casts[0];
            assert_eq!(shot.target, index);
            let impact = shot.impact;
            let crossing = impact.checked_add_signed(offset).unwrap();
            let mut sounds = 0;
            let mut now = f64::from((tick - 1) * TICK_MS);
            if offset == 0 {
                // Leave the game paused longer than the entire flight.
                let elapsed = s.last.elapsed_ms;
                s.toggle_menu_pause(now)?;
                now += f64::from(impact) + 1000.;
                s.advance(now, &[])?;
                assert_eq!((s.last.phase, s.last.elapsed_ms), (5, elapsed));
                post_step(Some(m), &mut s)?;
                let items = m.items.as_ref().unwrap();
                assert!(!items.game.casts[0].hit);
                assert!(items
                    .bank
                    .media
                    .placement("target", index - 1, elapsed as u32)
                    .is_some());
                s.toggle_menu_pause(now)?;
            }
            while s.last.elapsed_ms < f64::from(crossing) {
                let dt = (f64::from(crossing) - s.last.elapsed_ms).min(16.);
                now += dt;
                s.advance(now, &[])?;
                if s.last.elapsed_ms >= f64::from(crossing) {
                    s.last.finished = true;
                    s.last.lap = m.laps + 1;
                }
                post_step(Some(m), &mut s)?;
                let media = &m.items.as_ref().unwrap().bank.media;
                sounds += media.cues.iter().filter(|cue| *cue == "rocket-hit").count();
                assert_eq!(
                    media
                        .placement("target", index - 1, s.last.elapsed_ms as u32)
                        .is_some(),
                    s.last.elapsed_ms < f64::from(impact)
                );
                assert_eq!(m.report.passed, None);
            }
            s.advance(now + 16., &[])?;
            post_step(Some(m), &mut s)?;
            assert_eq!(m.report.passed, Some(true));
            let verdict = m.report.finish_ms.unwrap();
            let items = m.items.as_mut().unwrap();
            items.bank.media.cues.clear();
            for now in [
                verdict,
                verdict.max(impact),
                verdict.max(impact),
                verdict.max(impact) + 16,
            ] {
                items.present_attack_result(now, s.last.position);
                sounds += items
                    .bank
                    .media
                    .cues
                    .drain(..)
                    .filter(|cue| cue == "rocket-hit")
                    .count();
                assert_eq!(
                    items
                        .bank
                        .media
                        .placement("target", index - 1, now)
                        .is_some(),
                    now < impact
                );
            }
            assert_eq!(sounds, 1);
            assert_eq!(
                m.report.items.as_ref().unwrap().destroyed,
                usize::from(offset >= 0)
            );
            assert_eq!(m.report.finish_ms, Some(verdict));
        }
    }
    s.try_end()
}
