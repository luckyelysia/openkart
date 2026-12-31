use super::*;
use crate::RolloutFrame;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_retire_contact_shares_the_committed_lap_and_cannot_reopen_a_result() -> Result<(), String>
{
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    let course = list(&data)?
        .into_iter()
        .find(|c| c.key == Id::School(12))
        .unwrap();
    let mut s = Session::enter(
        &data,
        dir.path(),
        course.key,
        course.school_kart.as_deref().unwrap(),
        "dao",
    )?;
    let (approach, crossed) = school_crossings(&data, &course)?;
    let limit = course.limit_ms.unwrap();
    let sample = |lap, contact| RolloutFrame {
        phase: 2,
        lap,
        elapsed_ms: limit.into(),
        left_course: true,
        retire_contact: contact,
        ..Default::default()
    };
    let idle = Action::default();
    for lap in [approach, crossed] {
        s.retry()?;
        let first = s.accept_driver(sample(lap, Some(true)), idle, false, false)?;
        assert!(!first.verdict.unwrap().passed);
        assert_eq!(
            Progress::read(dir.path()).unwrap().completion_ms(&course),
            None
        );
    }
    s.retry()?;
    // A fall or a reset road also sets the generic out-of-course flag.
    assert_eq!(
        s.accept_driver(sample(approach, None), idle, false, false)?
            .verdict,
        None
    );
    // A non-primary or transient retire contact is still latched by generic
    // physics. The school only examines the final primary contact.
    let before = s.accept_driver(sample(approach, Some(false)), idle, false, false)?;
    assert_eq!(before.verdict, None);
    let finish = s.accept_driver(sample(crossed, Some(false)), idle, false, false)?;
    assert!(finish.verdict.unwrap().passed);
    assert!(s.advance(idle, false, true).is_err());
    assert_eq!(s.verdict(), finish.verdict);
    assert_eq!(
        Progress::read(dir.path()).unwrap().completion_ms(&course),
        Some(limit)
    );
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn solo_gates_join_the_course_clock_booster_and_first_clear() -> Result<(), String> {
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    let mut checked = Vec::new();
    for c in list(&data)?
        .iter()
        .filter(|c| matches!(c.kind, Kind::Timed | Kind::SpeedBoosterUse))
    {
        let mut s = Session::enter(
            &data,
            dir.path(),
            c.key,
            c.school_kart.as_deref().unwrap(),
            "dao",
        )?;
        let (approach, crossed) = school_crossings(&data, c)?;
        let limit = c.limit_ms.unwrap();
        let boost = c.kind == Kind::SpeedBoosterUse;
        let idle = Action::default();
        let opening = s.advance(idle, false, false)?.driver;
        assert_eq!(opening.slot_count, c.school_item_slots.unwrap_or(2));
        let frame = |ms: u32, lap| RolloutFrame {
            phase: 2,
            lap,
            elapsed_ms: ms.into(),
            time_ms: f64::from(ms + 3000),
            wrong_way: true,
            ..opening
        };
        // The time limit applies without a finish event, too. An incomplete
        // lap at the deadline is still live, one millisecond later it fails.
        let deadline = s.accept_driver(frame(limit, approach), idle, false, false)?;
        assert_eq!(deadline.verdict, None, "{:?}", c.key);
        if let Some(slots) = c.school_item_slots {
            assert_eq!(deadline.driver.slot_count, slots);
        }
        let timeout = s.accept_driver(frame(limit + 1, approach), idle, false, false)?;
        assert_eq!(
            timeout.verdict,
            Some(Verdict {
                passed: false,
                elapsed_ms: limit + 1
            }),
            "{:?}",
            c.key
        );
        assert_eq!(Progress::read(dir.path()).unwrap().completion_ms(c), None);
        // No write on any failure. The earlier interpolated race clock
        // cannot turn a late stage tick into a clear.
        for (ms, left, objective, clear) in [
            (limit + 1, false, true, false),
            (limit, true, true, false),
            (limit, false, false, !boost),
            (limit, false, true, true),
            (limit - 1, false, true, true),
        ] {
            s.retry()?;
            assert!(s.verdict().is_none());
            let mut before = frame(ms - 16, approach);
            // A claimed finish before the route's final lap is insufficient.
            before.finish_ms = Some(before.elapsed_ms);
            let prior = s.accept_driver(before, idle, false, false)?;
            assert!(prior.verdict.is_none(), "{:?}", c.key);
            assert_eq!(prior.driver.wrong_way, !c.wrong_way_off);
            let crossing = RolloutFrame {
                phase: 3,
                left_course: left,
                retire_contact: left.then_some(true),
                result_booster_count: u32::from(boost && objective),
                finish_ms: (ms > limit).then_some(f64::from(limit)),
                ..frame(ms, crossed)
            };
            let result = s.accept_driver(crossing, Action { boost, ..idle }, false, false)?;
            assert_eq!(
                result.verdict,
                Some(Verdict {
                    passed: clear,
                    elapsed_ms: ms
                }),
                "{:?}",
                c.key
            );
            assert!(s.advance(idle, false, false).is_err());
            let saved = Progress::read(dir.path()).unwrap();
            assert_eq!(
                saved.completion_ms(c),
                clear.then_some(limit),
                "{:?}",
                c.key
            );
            assert_eq!(s.progress().completion_ms(c), saved.completion_ms(c));
            assert_eq!(saved.license_grade(), None);
        }
        let Id::School(step) = c.key else {
            unreachable!()
        };
        checked.push(step);
    }
    checked.sort_unstable();
    assert_eq!(
        checked,
        [3, 6, 7, 10, 12, 16, 17, 18, 24, 27, 28, 30, 31, 33, 35, 37, 39, 41]
    );
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn driving_uses_script_time_and_restarts_after_interrupted_input() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let data = data(false);
    let course = list(&data)?
        .into_iter()
        .find(|c| c.kind == Kind::Driving)
        .unwrap();
    let mut s = Session::enter(
        &data,
        dir.path(),
        course.key,
        course.school_kart.as_deref().unwrap(),
        "dao",
    )?;
    let idle = Action::default();
    let forward = Action {
        forward: true,
        ..idle
    };
    let reverse = Action {
        brake: true,
        ..idle
    };
    let right = Action {
        right: true,
        ..forward
    };
    let left = Action {
        left: true,
        ..forward
    };
    let tick = |s: &mut Session, ms: u32, input, speed: f64| {
        s.accept_driver(
            RolloutFrame {
                phase: if ms < 3000 { 1 } else { 2 },
                time_ms: ms.into(),
                // The grid omits the first four seconds. Runner zero
                // still scores from script time +7000.
                elapsed_ms: ms.saturating_sub(3000).into(),
                // Sideways motion must not contribute to signed forward speed.
                velocity: [12., 0., -speed],
                forward: [0., 0., -1.],
                countdown_start_ms: Some(0.),
                countdown_step: 2,
                ..Default::default()
            },
            input,
            false,
            false,
        )
    };
    // A failed attempt must not leave the lesson unlocked or skip its intro.
    for retry in [false, true] {
        let opening = tick(&mut s, 0, idle, 0.)?;
        assert_eq!(opening.driver.countdown_start_ms, None);
        assert_eq!(opening.driver.countdown_step, 0);
        assert_eq!(opening.driver.camera_mode, 0);
        assert!(s.attempt.locked);
        for at in [2500, 2501, 3501] {
            assert!(tick(&mut s, at, forward, 1.)?.cues.is_empty());
        }
        let mut now = 3502;
        // P3563 dispatches a single prompt for each direction.
        for (i, (name, input, speed, wrong)) in [
            ("앞으로1@zz", forward, 1., reverse),
            ("뒤로1@zz", reverse, -1., forward),
            ("오른쪽1@zz", right, 1., left),
            ("왼쪽1@zz", left, 1., right),
        ]
        .into_iter()
        .enumerate()
        {
            let prompt = tick(&mut s, now, idle, 0.)?;
            assert_eq!(prompt.driver.camera_mode, 1);
            assert_eq!(prompt.driver.countdown_step, 0);
            let mut expected = vec![LessonAction::ShowAction { name, at_ms: now }];
            if i == 0 {
                expected.insert(0, LessonAction::DriveCamera);
            }
            assert!(prompt.cues == expected, "{name} at {now}");
            assert!(tick(&mut s, now + 3000, input, speed)?.cues.is_empty());
            assert!(s.attempt.locked);
            now += 3001;
            assert!(matches!(
                tick(&mut s, now, input, speed)?.cues.as_slice(),
                [LessonAction::SetMotionLock { locked: false }]
            ));
            assert!(!s.attempt.locked);
            // A mismatch restarts the clock even if the wrong sample arrives
            // after two full seconds. Test speed, key and steering separately.
            let mut invalid = vec![(input, 0.), (input, -speed), (wrong, speed)];
            if i >= 2 {
                invalid.extend([
                    (forward, speed),
                    (
                        Action {
                            forward: false,
                            ..input
                        },
                        speed,
                    ),
                ]);
            }
            for (bad_key, bad_speed) in invalid {
                assert!(tick(&mut s, now + 2000, input, speed)?.cues.is_empty());
                now += 2001;
                assert!(
                    tick(&mut s, now, bad_key, bad_speed)?.cues.is_empty(),
                    "{name}"
                );
                assert_eq!(s.verdict(), None);
            }
            assert!(tick(&mut s, now + 2000, input, speed)?.cues.is_empty());
            now += 2001;
            let accepted = tick(&mut s, now, input, speed)?;
            assert!(s.attempt.locked);
            if i == 3 {
                assert!(matches!(
                    accepted.cues.as_slice(),
                    [
                        LessonAction::ClearActions,
                        LessonAction::SetMotionLock { locked: true },
                        LessonAction::ObjectiveComplete
                    ]
                ));
                assert_eq!(
                    accepted.verdict,
                    Some(Verdict {
                        passed: true,
                        elapsed_ms: now - 7000
                    })
                );
                assert_eq!(
                    Progress::read(dir.path()).unwrap().completion_ms(&course),
                    Some(now - 7000)
                );
                assert!(s.advance(idle, false, false).is_err());
                return Ok(());
            }
            assert!(matches!(accepted.cues.as_slice(), [
                LessonAction::ShowAction { name: "ok@zz", at_ms },
                LessonAction::SetMotionLock { locked: true },
                LessonAction::PlayOk
            ] if *at_ms == now));
            assert_eq!(accepted.verdict, None);
            assert!(tick(&mut s, now + 2000, input, speed)?.cues.is_empty());
            now += 2001;
            if !retry {
                assert!(!s.advance(idle, false, true)?.verdict.unwrap().passed);
                assert_eq!(
                    Progress::read(dir.path()).unwrap().completion_ms(&course),
                    None
                );
                s.retry()?;
                break;
            }
        }
    }
    panic!("missing fourth driving prompt");
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn speed_inventory_obeys_the_stage_on_the_grid_and_after_retry() -> Result<(), String> {
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    for step in [1, 7, 10] {
        let mut s = Session::enter(&data, dir.path(), Id::School(step), "practiceV1", "dao")?;
        let slots = if step == 10 { 2 } else { 1 };
        for _ in 0..2 {
            // Operate the actual grid below the tutorial's input lock. Keep
            // Ctrl released so a second charge exposes any hidden reserve.
            let Simulation::Solo { world, .. } = &mut s.simulation else {
                panic!()
            };
            let mut prior = Action::default();
            let mut filled = 0;
            let mut peak = 0_f64;
            for tick in 0..=700 {
                let action = Action {
                    forward: tick >= 185,
                    boost: tick == 700,
                    ..Default::default()
                };
                let input = StepInput::from_edges(
                    world.roster().race(),
                    DRIVER,
                    u64::from(world.steps()),
                    u64::from(world.steps()),
                    action,
                    action.edges(prior, &mut [InputEdge::default(); 8]),
                )?;
                let d = world.advance(&[input])?[0];
                assert_eq!(d.slot_count, slots, "school-{step}");
                assert!(d.slots[slots as usize..].iter().all(|&item| item != 6.));
                if action.boost {
                    // A hidden second bottle would now shift to the front.
                    assert_eq!(d.result_booster_count, u32::from(step != 1));
                    assert_eq!(d.slots[0], if step == 10 { 6. } else { -1. });
                } else {
                    assert_eq!(d.result_booster_count, 0);
                }
                peak = peak.max(d.gauge_ratio);
                filled = filled.max(d.slots.into_iter().filter(|&item| item == 6.).count());
                prior = action;
            }
            assert_eq!(
                filled,
                if step == 1 { 0 } else { slots as usize },
                "school-{step} peak {peak}"
            );
            if step == 1 {
                assert_eq!(peak, 1.);
            }
            s.retry()?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_transform_reaches_the_driving_grid() -> Result<(), String> {
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    let course = list(&data)?
        .into_iter()
        .find(|c| c.key == Id::School(7))
        .unwrap();
    let (mut session, prepared) = Session::prepare_session(
        &data,
        dir.path(),
        course.key,
        course.school_kart.as_deref().unwrap(),
        "dao",
    )?;
    let prepared = prepared.unwrap();
    let (_, mapped) = prepared
        .0
        .legacy()?
        .preparation
        .as_ref()
        .unwrap()
        .driving_parameters()
        .unwrap();
    assert_eq!(mapped["useTransformBooster"], true);
    let mut reference = None;
    for attempt in 0..2 {
        if attempt != 0 {
            session.retry()?;
        }
        let Simulation::Solo { world, .. } = &mut session.simulation else {
            unreachable!()
        };
        assert_eq!(world.transform_slot_fixture()?, 0);
        let mut transitions = vec![0];
        let mut peak = 0_f64;
        let mut launches = 0;
        let mut prior = Action::default();
        for tick in 0..=800 {
            let action = Action {
                forward: tick >= 185,
                boost: tick == 700,
                ..Default::default()
            };
            let step = u64::from(world.steps());
            let input = StepInput::from_edges(
                world.roster().race(),
                DRIVER,
                step,
                step,
                action,
                action.edges(prior, &mut [InputEdge::default(); 8]),
            )?;
            let frame = world.advance(&[input])?[0];
            peak = peak.max(frame.speed_kmh);
            launches = launches.max(frame.result_booster_count);
            let slot = world.transform_slot_fixture()?;
            if transitions.last() != Some(&slot) {
                transitions.push(slot);
            }
            prior = action;
        }
        assert!(
            transitions.windows(2).any(|pair| pair == [1, 2]),
            "slots {transitions:?}, peak {peak} km/h, uses {launches}"
        );
        assert_eq!(
            reference.get_or_insert_with(|| transitions.clone()),
            &transitions
        );
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn card_lesson_media_projects_both_slots_then_the_magnet_and_retry() -> Result<(), String> {
    let data = data(false);
    let mut client = crate::assets::Client::open_with_region(&data, Region::Cn)?;
    let dir = tempfile::tempdir().unwrap();
    for course in list(&data)?
        .iter()
        .filter(|c| matches!(c.kind, Kind::Swap | Kind::ChangeItem))
    {
        let mut session = Session::enter(
            &data,
            dir.path(),
            course.key,
            course.school_kart.as_deref().unwrap(),
            "dao",
        )?;
        let swap = course.kind == Kind::Swap;
        let initial = if swap { 5 } else { 1 };
        let opening = session.observe(DRIVER)?.slots;
        let mut media = session.load_item_media(&mut client)?.unwrap();
        assert_eq!(media.models["target"], "stage_/riderSchoolItem/iron.1s");
        for consume_first in [true, false] {
            session.retry()?;
            media.reset();
            assert_eq!(session.changer_count(), Some(initial));
            assert_eq!(session.observe(DRIVER)?.slots, opening);
            let mut locked = false;
            let mut beam = false;
            for tick in 1..=340 {
                let x = session.observe(DRIVER)?.ahead[2].unwrap_or_default()[0];
                let frame = session.advance_local(
                    Action {
                        forward: tick >= 186,
                        left: x > 3.,
                        right: x < -3.,
                        swap: swap && tick == 220,
                        boost: if consume_first {
                            tick == 215
                        } else {
                            tick >= 230 && !locked
                        },
                        ..Default::default()
                    },
                    !swap && tick == 220,
                )?;
                session.project_items(&mut media, &frame.driver)?;
                assert_eq!(
                    media.view.slots[0],
                    (frame.driver.slots, frame.driver.slot_disabled)
                );
                let used = !consume_first && tick >= 220;
                assert_eq!(session.changer_count(), Some(initial - u8::from(used)));
                locked |= media.view.aim(0) == Some(Some(1));
                beam |= media.placement("magnet", 0, media.view.now).is_some();
            }
            assert_eq!(
                (locked, beam),
                (!consume_first, !consume_first),
                "{:?}",
                course.key
            );
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn card_timeout_releases_steering_and_keeps_the_lesson_slots() -> Result<(), String> {
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    let courses = list(&data)?;
    for step in [8, 19] {
        let course = courses.iter().find(|c| c.key == Id::School(step)).unwrap();
        let mut session = Session::enter(
            &data,
            dir.path(),
            course.key,
            course.school_kart.as_deref().unwrap(),
            "dao",
        )?;
        let limit = course.limit_ms.unwrap();
        let mut held = Action::default();
        let mut remaining = limit;
        let mut frame = session.advance_local(held, false)?;
        for tick in 2..600 {
            // Use a card on the grid, then drive only the last second so
            // the timeout arrives while accelerating into a left turn.
            held = Action {
                forward: remaining <= 1000,
                left: remaining <= 160,
                swap: step == 8 && tick == 220,
                ..Default::default()
            };
            frame = session.advance_local(held, step == 19 && tick == 220)?;
            remaining = limit.saturating_sub(frame.driver.elapsed_ms as u32);
            if frame.verdict.is_some() {
                break;
            }
        }
        let verdict = frame.verdict.unwrap();
        assert!(!verdict.passed && verdict.elapsed_ms > limit);
        assert!(held.left && held.forward && frame.driver.speed_kmh > 0.);
        let slots = if step == 8 {
            [5., 13., -1.]
        } else {
            [5., -1., -1.]
        };
        assert_eq!(frame.driver.slots, slots);
        let cards = if step == 8 { 4 } else { 0 };
        assert_eq!(session.changer_count(), Some(cards));

        // Compare the same physics checkpoint under an explicit key-up
        // packet and no edges. Both paths run the real grid.
        let race = session.roster().race();
        let Simulation::SchoolItems(field) = &mut session.simulation else {
            unreachable!()
        };
        let grid = &mut field.grid;
        let saved = grid.checkpoint()?;
        let mut coast = |release: bool| -> Result<RolloutFrame, String> {
            grid.restore(&saved)?;
            let mut prior = held;
            for _ in 0..8 {
                let now = u64::from(grid.revision().simulation);
                let action = if release { Action::default() } else { held };
                let mut edges = [InputEdge::default(); 8];
                let input = StepInput::from_edges(
                    race,
                    DRIVER,
                    now,
                    now,
                    action,
                    action.edges(prior, &mut edges),
                )?;
                grid.advance(std::iter::once(input.frame()))?;
                prior = action;
            }
            Ok(grid.frames()[0])
        };
        let released = coast(true)?;
        let latched = coast(false)?;
        assert_ne!(released.forward, latched.forward, "school-{step}");
        grid.restore(&saved)?;
        let mut result = frame.driver;
        for _ in 0..8 {
            result = session.advance_finish()?;
            assert_eq!(result.slot_count, frame.driver.slot_count);
            assert_eq!(result.slots, slots);
            assert_eq!(result.slot_disabled, frame.driver.slot_disabled);
            assert_eq!(session.changer_count(), Some(cards));
            assert_eq!(session.verdict(), Some(verdict));
        }
        assert_eq!(result.forward, released.forward, "school-{step}");
        assert_eq!(result.velocity, released.velocity, "school-{step}");
        assert_eq!(result.position, released.position, "school-{step}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn default_speed_kart_arms_dual_and_clears_the_jump() -> Result<(), String> {
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    let course = list(&data)?
        .into_iter()
        .find(|c| c.key == Id::School(10))
        .unwrap();
    let mut s = Session::enter(
        &data,
        dir.path(),
        course.key,
        course.school_kart.as_deref().unwrap(),
        "dao",
    )?;
    // Recorded steering and pedal input, encoded as (button mask, ticks).
    // No pose, speed, gauge, or item state is injected.
    #[rustfmt::skip]
    let controls = [
        (0, 186), (5, 17), (25, 17), (9, 17), (5, 34), (1, 17), (25, 17), (5, 17),
        (9, 34), (1, 17), (9, 17), (1, 51), (5, 51), (1, 17), (5, 17), (21, 17),
        (6, 17), (1, 17), (5, 22), (25, 17), (9, 17), (0, 3), (1, 14), (9, 17),
        (1, 17), (33, 1), (1, 50), (5, 34), (25, 34), (69, 1), (5, 16), (9, 34),
        (1, 17), (5, 34), (0, 3), (1, 14), (5, 17), (9, 17), (5, 17), (9, 17),
        (21, 17), (0, 3), (1, 14), (5, 17), (37, 1), (5, 33), (1, 51), (9, 34),
        (1, 17), (5, 17), (9, 17), (5, 34), (9, 34), (1, 16),
    ];
    let mut launched = false;
    let mut landed = false;
    for (buttons, ticks) in controls {
        for _ in 0..ticks {
            let frame = s.advance(Action::from_mask(buttons), false, false)?;
            let o = s.observe(DRIVER)?;
            #[cfg(feature = "desktop")]
            if o.section == 19 && o.distance < 850. {
                for age in [1, 8, 15] {
                    let sample = s.display_pose(age)?.expect("active driving sample");
                    assert_eq!(
                        sample.pose_clock.unwrap().1,
                        frame.driver.time_ms + f64::from(age)
                    );
                }
                assert_eq!(s.observe(DRIVER)?.position, o.position);
            }
            launched |= o.section == 19 && !o.grounded && o.booster_state == 10;
            landed |= launched && o.grounded;
            if let Some(verdict) = frame.verdict {
                assert!(landed && verdict.passed && o.crashes == 0);
                return Ok(());
            }
        }
    }
    Err("Expected a clean finish after the jump".into())
}
