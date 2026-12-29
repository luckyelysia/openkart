use super::*;
use crate::{action, FrameObservation, InputEdge};

fn horizontal(a: &FrameObservation, b: &FrameObservation) -> f64 {
    (a.position[0] - b.position[0]).hypot(a.position[2] - b.position[2])
}

fn reset_run(
    m: &mut Mission,
    s: &mut HeadlessSession,
    cross_gate: bool,
    ordinary: bool,
) -> Result<f64, String> {
    s.advance(0., &[])?;
    post_step(Some(m), s)?;
    let start = s.last.clone();
    let id = m.report.mission.clone();
    assert!(!s.request_reset(0.)?, "{id} during countdown");
    let mut saved = None;
    let mut moving = false;
    for tick in 1..550 {
        let time = f64::from(tick * TICK_MS);
        let forward = InputEdge {
            action: action::FORWARD,
            down: true,
        };
        let edges = if !moving && s.last.elapsed_ms > 0. {
            moving = true;
            std::slice::from_ref(&forward)
        } else {
            &[]
        };
        s.advance(time, edges)?;
        let distance = horizontal(&s.last, &start);
        if cross_gate && saved.is_none() && distance > 16. {
            // Trigger the gate on a moving frame, keeping the real kart pose.
            s.last.section = s
                .story_track
                .as_ref()
                .unwrap()
                .sections
                .iter()
                .position(|tag| tag == "checkPoint1")
                .ok_or("missing first gate")? as u32;
            saved = Some(s.last.clone());
        }
        post_step(Some(m), s)?;
        if !moving || distance <= 35. {
            continue;
        }
        let gates = u32::from(cross_gate);
        assert_eq!(m.report.checkpoints, gates, "{id}");
        let target = saved.as_ref().unwrap_or(&start);
        let before = s.last.clone();
        assert!(s.request_reset(time)?, "{id}");
        for step in 1..=34 {
            let now = time + f64::from(step * TICK_MS);
            s.advance(now, &[])?;
            post_step(Some(m), s)?;
            if step == 2 {
                assert!(!s.request_reset(now)?, "{id} duplicate reset");
            }
            if step == 30 {
                assert!(
                    horizontal(&s.last, target) > 10.,
                    "{id} relocated too early"
                );
            }
        }
        assert!(s.last.elapsed_ms > before.elapsed_ms);
        assert!(m.report.passed.is_none());
        assert_eq!(m.report.checkpoints, gates, "{id}");
        assert!(horizontal(&s.last, &before) > 10., "{id} did not relocate");
        if ordinary {
            assert!(
                horizontal(&s.last, &start) > 0.05,
                "{id} replaced course reset"
            );
        } else {
            assert_eq!(s.last.route_lap, target.route_lap, "{id} lap after reset");
            // The organ course derives its heading on relocation, so only
            // its stored position is expected to match the starting pose.
            let axes = if m.track == "maple_S03" { 1 } else { 3 };
            for (actual, expected) in [
                (s.last.position, target.position),
                (s.last.forward, target.forward),
                (s.last.up, target.up),
            ]
            .into_iter()
            .take(axes)
            {
                assert!(
                    actual
                        .iter()
                        .zip(expected)
                        .all(|(a, b)| (a - b).abs() < 0.001),
                    "{id} gate={cross_gate} got {actual:?}, expected {expected:?}"
                );
            }
        }
        return Ok(time + f64::from(34 * TICK_MS));
    }
    Err(format!("{id} did not leave the grid"))
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_reset_targets_follow_the_reset_timeline() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for id in [
        "chapter_penguin:7:0",
        "chapter_penguin:10:0",
        "chapter_tomb:15:0",
        "chapter_fengshen:3:0",
        "chapter_fengshen2:12:0",
        "chapter_maple:19:0",
        "chapter1:7:0",
    ] {
        let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let ordinary = id == "chapter1:7:0";
        let mut now = reset_run(m, &mut s, false, ordinary)?;
        if !ordinary {
            // Let the mission clock run through recovery and adjudicate the timeout.
            let deadline = f64::from(m.report.limit_ms.ok_or("missing mission clock")?);
            let release = [InputEdge {
                action: action::FORWARD,
                down: false,
            }];
            let mut edges = &release[..];
            loop {
                now += f64::from(TICK_MS);
                assert!(now < deadline + 15000., "{id} did not settle");
                s.advance(now, edges)?;
                edges = &[];
                let (done, passed) = post_step(Some(m), &mut s)?;
                if done {
                    assert_eq!(passed, Some(false), "{id}");
                    assert_eq!(m.report.reason, Some("timeout"), "{id}");
                    assert!(s.last.elapsed_ms > deadline, "{id}");
                    assert!(!s.last.finished, "{id} crossed the line");
                    break;
                }
                assert_eq!(passed, None, "{id}");
            }
            m.restart()?;
            s.restart(0.)?;
            assert!(m.report.passed.is_none() && m.report.reason.is_none());
            assert_eq!(m.report.checkpoints, 0);
            reset_run(m, &mut s, false, false)?;
        }
        s.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_reset_targets_restore_saved_gates() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for id in [
        "chapter_tomb:15:0",
        "chapter_fengshen:3:0",
        "chapter_maple:19:0",
    ] {
        let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        reset_run(m, &mut s, true, false)?;
        // Retry during recovery must forget both the stored pose and the old request.
        m.restart()?;
        s.restart(0.)?;
        reset_run(m, &mut s, false, false)?;
        s.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn gate_reset_window() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_tomb:15:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    let start = s.last.clone();
    // Locate the first gate using the course itself. Keep the positions so
    // the same approach can be replayed on either side of the reset receipt.
    let mut approach = Vec::new();
    for tick in 0..900 {
        if s.last.elapsed_ms > 0. {
            let pos = s.engine.sample_ahead(s.session, [5.]).unwrap()[0].unwrap();
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, &pos)
                .unwrap();
            approach.push(pos);
        }
        s.advance(f64::from(tick * TICK_MS), &[])?;
        assert!(!post_step(Some(m), &mut s)?.0);
        if m.report.checkpoints == 1 {
            break;
        }
    }
    assert_eq!(m.report.checkpoints, 1);
    let end = approach.pop().unwrap();
    let near = *approach.last().unwrap();
    // Crawl 0.01 units per tick along the last segment. Use an unpowered
    // pass to locate the crossing, then vary the start of sustained throttle
    // one tick either way around the low speed reset threshold.
    let mut crossing = None;
    let hold_ticks = (2000 / TICK_MS) as i32;
    for offset in [None, Some(-1), Some(0), Some(1)] {
        m.restart()?;
        s.restart(0.)?;
        let mut now = 0.;
        while s.last.elapsed_ms <= 0. {
            assert!(now < 10000., "countdown did not finish");
            s.advance(now, &[])?;
            post_step(Some(m), &mut s)?;
            now += f64::from(TICK_MS);
        }
        for pos in &approach {
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, pos)
                .unwrap();
            s.advance(now, &[])?;
            post_step(Some(m), &mut s)?;
            now += f64::from(TICK_MS);
        }
        assert_eq!(m.report.checkpoints, 0);
        let mut gate = None;
        let mut receipt = None;
        for step in -(hold_ticks + 5)..=550 {
            let mut body = [0.; 6];
            let t = f64::from(step.max(0)) / 500.;
            for i in 0..3 {
                body[i] = near[i] + (end[i] - near[i]) * t;
            }
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, &body)
                .unwrap();
            let forward = [InputEdge {
                action: action::FORWARD,
                down: true,
            }];
            let fire = offset.is_some_and(|delta| Some(step + hold_ticks - delta) == crossing);
            s.advance(now, if fire { &forward } else { &[] })?;
            assert!(!post_step(Some(m), &mut s)?.0);
            if m.report.checkpoints > 0 && gate.is_none() {
                gate = Some((step, s.last.clone()));
                if offset.is_none() {
                    crossing = Some(step);
                    break;
                }
            }
            if s.advanced_reset {
                receipt = Some(step);
                break;
            }
            now += f64::from(TICK_MS);
        }
        let Some(offset) = offset else {
            assert!(crossing.is_some());
            continue;
        };
        let at = receipt.expect("automatic low speed reset");
        let origin = s.last.clone();
        assert!(horizontal(&origin, &start) > 100.);
        assert_eq!(
            gate.as_ref().map(|(step, _)| at - step),
            (offset >= 0).then_some(offset)
        );
        // The tick after the receipt anchors recovery. A full desktop frame
        // with a timestamped release must not move the kart at exactly 500 ms.
        now += f64::from(TICK_MS);
        s.advance(now, &[])?;
        assert!(!post_step(Some(m), &mut s)?.0);
        let release = crate::host::TimedInputEdge {
            action: action::FORWARD,
            down: false,
            event_at_ms: now + 20.,
        };
        s.advance_timed(now + 500., &[release])?;
        assert!(!post_step(Some(m), &mut s)?.0);
        assert!(horizontal(&s.last, &origin) < 0.01);
        s.advance(now + 502., &[])?;
        assert!(!post_step(Some(m), &mut s)?.0);
        eprintln!(
            "reset offset {offset} tick {at} start distance {} gate distance {:?}",
            horizontal(&s.last, &start),
            gate.as_ref().map(|(_, v)| horizontal(&s.last, v))
        );
        match gate {
            None => assert!(horizontal(&s.last, &start) < 0.01),
            Some((step, pose)) if step < at => assert!(horizontal(&s.last, &pose) < 0.001),
            // Same-tick destination priority remains unspecified.
            Some(_) => assert_eq!(m.report.checkpoints, 1),
        }
    }
    s.try_end()?;
    Ok(())
}
