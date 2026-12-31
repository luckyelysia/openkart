mod room_opening;
use super::*;

fn data(exam: bool) -> PathBuf {
    std::env::var_os(if exam {
        "OPENKART_TEST_P872_DATA"
    } else {
        "OPENKART_TEST_P3563_DATA"
    })
    .unwrap()
    .into()
}

#[test]
#[ignore = "requires both CN packs"]
fn catalogs() -> Result<(), String> {
    let old = list(&data(true))?;
    let new = list(&data(false))?;
    assert_eq!((old.len(), new.len()), (31, 42));
    assert_eq!(
        new.iter().filter(|c| c.kind != Kind::Unsupported).count(),
        42
    );
    assert_eq!(
        old.iter().filter(|c| c.kind != Kind::Unsupported).count(),
        28
    );
    let exam = |id| old.iter().find(|c| c.key == Id::Exam(id)).unwrap();
    assert_eq!(exam(0x23).kind, Kind::Items(Exercise::Escape));
    assert_eq!(exam(0x23).track, "village_L03_04");
    for id in [0x33, 0x34, 0x42] {
        assert_eq!(exam(id).kind, Kind::Unsupported);
    }
    let school = |id| new.iter().find(|c| c.key == Id::School(id)).unwrap();
    assert_eq!(exam(0x31).track, "village_L04_02");
    assert_eq!(exam(0x31).limit_ms, Some(27000));
    assert_eq!(exam(0x31).kind, Kind::Targets);
    assert_eq!(exam(0x45).track, "northeu_R01");
    assert_eq!(exam(0x45).limit_ms, Some(156000));
    assert_eq!(exam(0x35).limit_ms, Some(170000));
    assert_eq!(exam(0x43).limit_ms, Some(39000));
    // Offline grade validation must use the same active IDs and inclusive
    // deadlines as the regional catalog, even without a mounted pack.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("lessons-v1.json");
    for course in &old {
        let Id::Exam(id) = course.key else {
            unreachable!()
        };
        let limit = course.limit_ms.unwrap().max(1);
        let write = |ms: u32| {
            let save = serde_json::json!({"exams": {(id.to_string()): ms}, "school": {}});
            std::fs::write(&file, save.to_string()).unwrap();
        };
        write(limit);
        assert_eq!(
            Progress::read(dir.path()).unwrap().license_grade(),
            course.grade
        );
        if course.grade.is_some() {
            write(limit + 1);
            assert!(Progress::read(dir.path()).is_err());
        }
    }
    assert_eq!(school(6).track, "village_L03_03_short");
    assert_eq!(school(6).kind, Kind::SpeedBoosterUse);
    assert_eq!(school(6).limit_ms, Some(25000));
    assert_eq!(school(19).kind, Kind::ChangeItem);
    assert_eq!(school(19).limit_ms, Some(4500));
    for (step, exercise, track, ms) in [
        (2, Exercise::Pickup, "village_L01_02", 10000),
        (9, Exercise::Shield, "village_L02_03", 8000),
        (13, Exercise::Escape, "village_L03_04", 13900),
    ] {
        assert_eq!(school(step).kind, Kind::Items(exercise));
        assert_eq!(school(step).track, track);
        assert_eq!(school(step).limit_ms, Some(ms));
    }
    assert_eq!(school(1).school_item_slots, Some(1));
    assert!(new
        .iter()
        .all(|c| c.school_kart_id == Some(0) && c.school_kart.as_deref() == Some("practiceV1")));
    assert!(old.iter().all(|c| c.school_kart.is_none()));
    assert!(school(3).wrong_way_off);
    assert!(school(4).hide_minimap && school(4).hide_timer);
    assert!(!school(21).hide_timer);
    assert_eq!(school(21).limit_ms, Some(95300));
    assert_eq!(school(35).limit_ms, Some(113380));
    Ok(())
}

// Read the actual driver after the course has installed its inventory and
// any late launch overrides. Checking just the initial specification misses both.
fn school_boost_words(s: &mut Session) -> Result<[f64; 5], String> {
    Ok(match &mut s.simulation {
        Simulation::Solo { world, .. } => world.boost_words_fixture()?,
        Simulation::Items(f) => f.grid.boost_words_fixture(0)?,
        Simulation::SchoolItems(f) => f.grid.boost_words_fixture(0)?,
        Simulation::Swap(f) => f.grid.boost_words_fixture(0)?,
        Simulation::Targets(f) => f.grid.boost_words_fixture(0)?,
        Simulation::Ranked(f) => ranked::tests::boost_words(f)?,
    })
}

#[test]
#[ignore = "requires P3563 CN school pack"]
fn school_admission() -> Result<(), String> {
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    let courses = list(&data)?;
    for step in 1..=42 {
        let session = Session::prepare_session(
            &data,
            dir.path(),
            Id::School(step),
            courses
                .iter()
                .find(|c| c.key == Id::School(step))
                .unwrap()
                .school_kart
                .as_deref()
                .unwrap(),
            "dao",
        );
        let kind = match step {
            15 | 22 | 26 => Kind::Ranked,
            1 => Kind::Driving,
            2 => Kind::Items(Exercise::Pickup),
            4 | 5 | 11 | 20 => Kind::Targets,
            6 => Kind::SpeedBoosterUse,
            8 => Kind::Swap,
            9 => Kind::Items(Exercise::Shield),
            13 => Kind::Items(Exercise::Escape),
            14 | 25 => Kind::Devil,
            19 => Kind::ChangeItem,
            21 | 23 | 29 | 32 | 34 | 36 | 38 | 40 | 42 => Kind::OutRun,
            _ => Kind::Timed,
        };
        let (mut s, race) = session.map_err(|e| format!("school {step}: {e}"))?;
        let race = match race {
            Some(race) => race,
            None => {
                let course = s.course();
                // The ranked field owns its race. Bootstrap a second grid
                // with the same course selection to materialize its kart spec.
                let mut race =
                    course.prepare(&data, course.school_kart.as_deref().unwrap(), "dao")?;
                race.session_for_grid(0, &mut [])?;
                race
            }
        };
        assert_eq!(race.0.effective_kart_item_id(), Some(0), "school-{step}");
        let legacy = race.0.legacy()?;
        let model = legacy.visuals.as_ref().unwrap().kart.root();
        assert_eq!(
            model.rsplit('/').next(),
            Some("practiceV1"),
            "school-{step}"
        );
        assert_eq!(legacy.kart_identity.as_ref().unwrap().0, 0);
        let (spec, mapped) = legacy
            .preparation
            .as_ref()
            .unwrap()
            .driving_parameters()
            .unwrap();
        assert_eq!(spec["driftMaxGauge"], 3860., "school-{step}");
        assert_eq!(spec["normalBoosterTime"], 2900., "school-{step}");
        assert_eq!(mapped["dualBoosterEnabled"], true, "school-{step}");
        let normal = spec["boostAccelFactor"].as_f64().unwrap();
        let expected = if matches!(kind, Kind::Ranked | Kind::Devil) {
            [
                spec["startForwardAccelItem"].as_f64().unwrap(),
                spec["startBoosterTimeItem"].as_f64().unwrap(),
                if kind == Kind::Ranked {
                    spec["boostAccelFactorOnlyItem"].as_f64().unwrap_or(normal)
                } else {
                    normal
                },
            ]
        } else {
            [
                spec["startForwardAccelSpeed"].as_f64().unwrap(),
                spec["startBoosterTimeSpeed"].as_f64().unwrap(),
                normal,
            ]
        }
        .map(|n| n as f32);
        let validate = |s: &mut Session| -> Result<(), String> {
            let [force, duration, accel, _, _] = school_boost_words(s)?;
            assert_eq!(
                [force, duration, accel].map(|n| n as f32),
                expected,
                "school-{step}"
            );
            Ok(())
        };
        validate(&mut s)?;
        assert_eq!(s.course().kind, kind);
        assert_eq!(s.cards(), (step == 8).then_some(5));
        assert_eq!(s.inventory().is_some(), step == 19);
        let initial = s.observe(DRIVER)?.position;
        assert!(
            !s.advance(Action::default(), false, true)?
                .verdict
                .unwrap()
                .passed
        );
        assert!(s.advance(Action::default(), false, false).is_err());
        s.retry()?;
        assert_eq!(s.verdict(), None);
        assert_eq!(s.observe(DRIVER)?.position, initial);
        validate(&mut s)?;
    }
    assert!(!dir.path().join("lessons-v1.json").exists());
    Ok(())
}

#[test]
#[ignore = "requires P3563 CN school pack"]
fn speed_booster_on_short_course() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&data(false), dir.path(), Id::School(6), "paragonV1", "dao")?;
    // Press an empty slot during the race. Even a timely crossing cannot pass.
    let forward = Action {
        forward: true,
        ..Default::default()
    };
    for _ in 0..250 {
        if s.advance(forward, false, false)?.driver.phase == 2 {
            break;
        }
    }
    let press = Action {
        boost: true,
        ..forward
    };
    let empty = s.advance(press, false, false)?.driver;
    assert_eq!(empty.phase, 2);
    assert_eq!(empty.result_booster_count, 0);
    assert_eq!(empty.slots[0], -1.);
    let crossing = crate::RolloutFrame {
        phase: 3,
        lap: s.course().laps + 1,
        elapsed_ms: 25000.,
        finish_ms: Some(25000.),
        ..empty
    };
    assert!(
        !s.accept_driver(crossing, press, false, false)?
            .verdict
            .unwrap()
            .passed
    );

    // Delaying the boost until section 28 misses the landing. Retry from the
    // same countdown and spend it earlier to clear the jump and the finish.
    for (boost_section, pass) in [(28, false), (25, true)] {
        assert!(!dir.path().join("lessons-v1.json").exists());
        s.retry()?;
        assert!(s.verdict().is_none());
        let mut spent = false;
        let mut drifted = false;
        for tick in 0..1800 {
            let o = s.observe(DRIVER)?;
            // Aim 75 m ahead, ignoring samples that wrap back to the start.
            let lateral = |i: usize| {
                o.ahead[i]
                    .filter(|p| p[0].abs() < 110. && p[2].abs() < 110.)
                    .map_or(0., |p| p[0])
            };
            let near = lateral(2);
            let x = near + 0.5 * (lateral(3) - near);
            let steer = x.abs() > 6.5;
            let action = Action {
                forward: tick >= 186,
                left: steer && x > 0.,
                right: steer && x < 0.,
                drift: o.speed_kmh > 100. && steer && tick % 50 >= 12,
                boost: !spent && o.section >= boost_section && tick % 8 == 0,
                ..Default::default()
            };
            let frame = s.advance(action, false, false)?;
            let d = frame.driver;
            drifted |= d.drifting;
            if !spent && d.result_booster_count > 0 {
                assert!(drifted && action.boost);
                assert_eq!(&o.slots[..2], &[6., 6.]);
                assert_eq!(&d.slots[..2], &[6., -1.]);
                assert!(frame.verdict.is_none());
                spent = true;
            }
            assert_eq!(d.result_booster_count, u32::from(spent));
            if let Some(result) = frame.verdict {
                assert!(spent);
                assert_eq!(d.left_course, !pass);
                assert_eq!(d.finish_ms.is_some(), pass);
                assert_eq!(result.passed, pass);
                assert!(result.elapsed_ms <= 25000);
                assert_eq!(
                    s.progress().completion_ms(s.course()),
                    pass.then_some(result.elapsed_ms)
                );
                #[cfg(feature = "desktop")]
                if pass {
                    let next = s.advance_finish()?;
                    assert_ne!(d.position, next.position);
                    assert_eq!(d.finish_ms, next.finish_ms);
                    assert_eq!(s.verdict(), Some(result));
                }
                break;
            }
        }
        assert!(s.verdict().is_some());
    }
    Ok(())
}

#[test]
#[ignore = "requires both CN packs"]
fn driving() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    for (key, kart) in [(Id::School(1), "monster10"), (Id::Exam(0), "practiceR4")] {
        let path = data(matches!(key, Id::Exam(_)));
        let mut s = Session::enter(&path, dir.path(), key, kart, "dao")?;
        assert!(
            !s.advance(Action::default(), false, true)?
                .verdict
                .unwrap()
                .passed
        );
        s.retry()?;
        let elapsed = verify_directions(s, if key == Id::Exam(0) { 8 } else { 4 })?;
        let restarted = Session::enter(&path, dir.path(), key, kart, "dao")?;
        assert_eq!(
            restarted.progress().completion_ms(restarted.course()),
            Some(elapsed)
        );
    }
    Ok(())
}

fn verify_directions(mut s: Session, expected_prompts: usize) -> Result<u32, String> {
    let key = s.course().key;
    let mut direction = 0;
    let mut prompts = 0;
    for _ in 0..5000 {
        let a = Action {
            forward: direction != 1,
            brake: direction == 1,
            right: direction == 2,
            left: direction == 3,
            ..Default::default()
        };
        let f = s.advance(a, false, false)?;
        for cue in f.cues {
            match cue {
                LessonAction::PlayOk => direction += 1,
                LessonAction::SetMotionLock { locked: false } if direction > 0 => {
                    assert!(
                        f.driver.speed_kmh.abs() < 0.1,
                        "{key:?} after action {direction}: {} km/h",
                        f.driver.speed_kmh
                    );
                }
                LessonAction::ShowAction { name, .. } if name != "ok@zz" => prompts += 1,
                _ => {}
            }
        }
        if f.verdict.is_some() {
            break;
        }
    }
    assert_eq!(direction, 3, "{key:?} prompts={prompts}");
    assert_eq!(prompts, expected_prompts);
    let result = s.verdict().unwrap();
    assert!(result.passed);
    assert_eq!(
        s.progress().completion_ms(s.course()),
        Some(result.elapsed_ms)
    );
    Ok(result.elapsed_ms)
}

#[test]
#[ignore = "requires both CN packs"]
fn timed_retry() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    for (key, kart) in [
        (Id::Exam(0x45), "practiceR4"),
        (Id::School(19), "monster10"),
    ] {
        let path = data(matches!(key, Id::Exam(_)));
        let mut s = Session::enter(&path, dir.path(), key, kart, "dao")?;
        let limit = s.course().limit_ms.unwrap();
        let initial = s.inventory();
        for _ in 0..20000 {
            let f = s.advance(Action::default(), true, false)?;
            if let Some(result) = f.verdict {
                assert!(!result.passed);
                assert!(result.elapsed_ms > limit);
                break;
            }
        }
        assert!(s.verdict().is_some());
        if key == Id::School(19) {
            assert_eq!(s.inventory(), Some(("magnet", 0)));
        }
        assert!(s.progress().completion_ms(s.course()).is_none());
        s.retry()?;
        assert_eq!(initial, s.inventory());
        assert!(s
            .advance(Action::default(), false, false)?
            .verdict
            .is_none());
    }
    Ok(())
}

#[test]
fn grade_cache_must_agree_with_exam_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let file = path.join("lessons-v1.json");
    let course = Course {
        p2626: false,
        legacy_pack: None,
        speed: None,
        key: Id::Exam(0x45),
        title: String::new(),
        track: String::new(),
        limit_ms: Some(156000),
        laps: 1,
        kind: Kind::Timed,
        grade: Some(4),
        school_kart: None,
        school_kart_id: None,
        school_item_slots: None,
        wrong_way_off: false,
        hide_minimap: false,
        hide_timer: false,
        start_hint: None,
        pass_message: None,
    };
    for invalid in [
        r#"{"exams":"#,
        r#"{"exams":{},"school":{},"license_grade":255}"#,
        r#"{"exams":{},"school":{"5":1200},"license_grade":0}"#,
        r#"{"exams":{"69":155000},"school":{},"license_grade":3}"#,
        r#"{"exams":{"69":0},"school":{},"license_grade":4}"#,
        r#"{"exams":{"69":156001},"school":{},"license_grade":4}"#,
        r#"{"exams":{"70":15000},"school":{},"license_grade":4}"#,
    ] {
        std::fs::write(&file, invalid).unwrap();
        let error = Progress::read(path).unwrap_err().to_string();
        assert!(error.contains("lessons-v1.json"), "{error}");
        assert!(error.contains("Back up the file"), "{error}");
        assert!(Progress::complete(path, &course, 150000).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), invalid);
    }
    std::fs::write(&file, r#"{"exams":{"69":155000},"school":{}}"#).unwrap();
    assert_eq!(Progress::read(path).unwrap().license_grade(), Some(4));
    let repeated = Progress::complete(path, &course, 150000).unwrap();
    assert_eq!(repeated.license_grade(), Some(4));
    assert_eq!(repeated.completion_ms(&course), Some(155000));
}

#[test]
fn grade_and_first_clear_survive_other_lessons_and_invalid_files() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut course = Course {
        p2626: false,
        legacy_pack: None,
        speed: None,
        key: Id::School(21),
        title: String::new(),
        track: String::new(),
        limit_ms: Some(1000),
        laps: 1,
        kind: Kind::Timed,
        grade: None,
        school_kart: None,
        school_kart_id: None,
        school_item_slots: None,
        wrong_way_off: false,
        hide_minimap: false,
        hide_timer: false,
        start_hint: None,
        pass_message: None,
    };
    let progress = Progress::complete(path, &course, 900).unwrap();
    assert_eq!(progress.license_grade(), None);
    course.key = Id::Exam(0x15);
    course.grade = Some(1);
    assert_eq!(progress.completion_ms(&course), None);
    let mut a = Attempt::new(&course);
    let idle = || LessonObservation::from_driver(false, false, false, 0., 0.);
    a.update(&course, &sample(1000, true), idle())?;
    let result = a.result.unwrap();
    assert!(result.passed);
    Progress::complete(path, &course, result.elapsed_ms).unwrap();
    Progress::complete(path, &course, 850).unwrap();
    let progress = Progress::read(path).unwrap();
    assert_eq!(progress.license_grade(), Some(1));
    assert_eq!(progress.completion_ms(&course), Some(1000));
    let file = path.join("lessons-v1.json");
    std::fs::write(&file, b"{").unwrap();
    assert!(Progress::complete(path, &course, 900).is_err());
    assert_eq!(std::fs::read(file).unwrap(), b"{");
    Ok(())
}

fn sample(ms: u32, finish: bool) -> crate::RolloutFrame {
    crate::RolloutFrame {
        elapsed_ms: f64::from(ms),
        lap: if finish { 2 } else { 1 },
        finish_ms: finish.then_some(f64::from(ms)),
        ..Default::default()
    }
}

fn speed_booster_course(p2626: bool) -> Course {
    Course {
        p2626,
        legacy_pack: None,
        speed: None,
        key: Id::School(6),
        title: String::new(),
        track: "village_L03_03_short".into(),
        limit_ms: Some(if p2626 { 24000 } else { 25000 }),
        laps: 1,
        kind: Kind::SpeedBoosterUse,
        grade: None,
        school_kart: None,
        school_kart_id: None,
        school_item_slots: None,
        wrong_way_off: false,
        hide_minimap: false,
        hide_timer: false,
        start_hint: None,
        pass_message: None,
    }
}

#[test]
fn speed_booster_requires_consumption_and_a_timely_finish() -> Result<(), String> {
    let course = speed_booster_course(false);
    for (count, ms, finish, left_course, expected) in [
        (1, 25000, true, false, Some(true)),
        (1, 25001, true, false, Some(false)),
        (0, 25000, true, false, Some(false)),
        (1, 25000, false, false, None),
        (1, 25001, false, false, Some(false)),
        (1, 25000, true, true, Some(false)),
    ] {
        let mut attempt = Attempt::new(&course);
        let mut frame = sample(ms, finish);
        frame.result_booster_count = count;
        attempt.update(
            &course,
            &frame,
            LessonObservation::from_driver(left_course, true, false, 0., 0.),
        )?;
        assert_eq!(attempt.result.map(|r| r.passed), expected);
    }
    Ok(())
}

#[test]
fn speed_booster_use_on_the_crossing_tick_depends_on_the_school() -> Result<(), String> {
    let idle = || LessonObservation::from_driver(false, false, false, 0., 0.);
    for p2626 in [false, true] {
        let course = speed_booster_course(p2626);
        let limit = course.limit_ms.unwrap();
        // Keep the crossing in phase 2 so its own use would qualify if recorded too early.
        let mut crossing = crate::RolloutFrame {
            phase: 2,
            lap: course.laps + 1,
            ..sample(limit, true)
        };
        for (phase, prior, current, passed) in [
            (2, 0, 1, !p2626),
            (1, 1, 1, !p2626),
            (2, 1, 0, p2626),
            (2, 1, 1, true),
        ] {
            let mut attempt = Attempt::new(&course);
            let approach = crate::RolloutFrame {
                phase,
                lap: course.laps,
                result_booster_count: prior,
                ..sample(if phase == 1 { 0 } else { limit - 16 }, false)
            };
            attempt.update(&course, &approach, idle())?;
            assert_eq!(attempt.result, None);
            crossing.result_booster_count = current;
            attempt.update(&course, &crossing, idle())?;
            assert_eq!(
                attempt.result.map(|v| (v.passed, v.elapsed_ms)),
                Some((passed, limit)),
                "p2626={p2626} phase={phase} prior={prior} current={current}"
            );
        }

        // The last attempt passed in both schools. A fresh one still needs its own use.
        let mut fresh = Attempt::new(&course);
        assert_eq!(fresh.result, None);
        crossing.result_booster_count = 0;
        fresh.update(&course, &crossing, idle())?;
        assert_eq!(fresh.result.map(|v| v.passed), Some(false));
    }
    Ok(())
}

#[test]
fn both_schools_judge_boost_by_route_lap_and_stage_tick() -> Result<(), String> {
    let driver = |left| LessonObservation::from_driver(left, false, false, 0., 0.);
    for p2626 in [false, true] {
        let course = speed_booster_course(p2626);
        let limit = course.limit_ms.unwrap();
        let late = limit + 1;
        let pass = Some((true, limit));
        let timeout = Some((false, late));
        let approach = crate::RolloutFrame {
            phase: 2,
            lap: course.laps,
            result_booster_count: 1,
            ..sample(limit - 16, false)
        };
        let left_course = Some((false, limit));
        for (tick, finish, lap, left, expected) in [
            (limit, Some(limit), 2, false, pass),
            (late, Some(late), 2, false, timeout),
            (late, Some(limit), 2, false, timeout),
            (limit, Some(limit), 1, false, None),
            (limit, None, 2, false, pass),
            (limit, None, 1, false, None),
            (late, None, 1, false, timeout),
            (limit, Some(limit), 2, true, left_course),
        ] {
            let mut attempt = Attempt::new(&course);
            attempt.update(&course, &approach, driver(false))?;
            assert_eq!(attempt.result, None);
            let frame = crate::RolloutFrame {
                phase: 3,
                lap,
                elapsed_ms: tick.into(),
                finish_ms: finish.map(f64::from),
                ..approach
            };
            attempt.update(&course, &frame, driver(left))?;
            assert_eq!(
                attempt.result.map(|v| (v.passed, v.elapsed_ms)),
                expected,
                "p2626={p2626} tick={tick} finish={finish:?} lap={lap} left={left}"
            );
        }
    }
    Ok(())
}

#[test]
fn change_requires_both_receipt_and_finish_before_timeout() -> Result<(), String> {
    let course = Course {
        p2626: false,
        legacy_pack: None,
        speed: None,
        key: Id::School(19),
        title: String::new(),
        track: String::new(),
        limit_ms: Some(4500),
        laps: 1,
        kind: Kind::ChangeItem,
        grade: None,
        school_kart: None,
        school_kart_id: None,
        school_item_slots: None,
        wrong_way_off: false,
        hide_minimap: false,
        hide_timer: false,
        start_hint: None,
        pass_message: None,
    };
    for (changed, ms, finish, expected) in [
        (true, 4500, true, Some(true)),
        (false, 4500, true, Some(false)),
        (true, 4501, true, Some(false)),
        (true, 4500, false, None),
    ] {
        let mut a = Attempt::new(&course);
        a.changed = changed;
        a.update(
            &course,
            &sample(ms, finish),
            LessonObservation::from_driver(false, false, false, 0., 0.),
        )?;
        assert_eq!(a.result.map(|r| r.passed), expected);
    }
    Ok(())
}

#[test]
#[ignore = "requires both CN packs"]
fn curve_courses_use_their_own_limits_and_hints() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    // This steering script crosses the classic finish between the two
    // deadlines. The same controller runs out of time on the school route.
    for (key, kart, limit, pass) in [
        (Id::Exam(0x03), "practiceR4", 20000, true),
        (Id::School(3), "monster10", 13000, false),
    ] {
        let path = data(matches!(key, Id::Exam(_)));
        let mut s = Session::enter(&path, dir.path(), key, kart, "dao")?;
        assert_eq!(s.course().limit_ms, Some(limit));
        let mut shown = false;
        for _ in 0..3000 {
            let o = s.observe(DRIVER)?;
            let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
            let f = s.advance(
                Action {
                    forward: true,
                    left: x > 2.,
                    right: x < -2.,
                    ..Default::default()
                },
                false,
                false,
            )?;
            shown |= f
                .cues
                .iter()
                .any(|a| matches!(a, LessonAction::ShowAction { .. }));
            if let Some(result) = f.verdict {
                assert_eq!(f.driver.finish_ms.is_some(), pass);
                assert_eq!(result.elapsed_ms <= limit, pass);
                break;
            }
        }
        assert_eq!(s.verdict().map(|v| v.passed), Some(pass));
        assert_eq!(s.progress().completion_ms(s.course()).is_some(), pass);
        assert!(shown);
    }
    Ok(())
}

#[test]
#[ignore = "requires local CN exam pack"]
fn garage_review_boundary_precedes_finish_and_save() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut lesson = Session::enter(&data(true), dir.path(), Id::Exam(3), "practiceR4", "dao")?;
    let mut frame = crate::RolloutFrame {
        phase: 3,
        finish_ms: Some(15000.),
        left_course: true,
        ..Default::default()
    };
    let result = lesson.accept_driver(frame, Action::default(), false, false)?;
    assert!(!result.verdict.unwrap().passed);
    assert!(!dir.path().join("lessons-v1.json").exists());
    lesson.retry()?;
    frame.left_course = false;
    let result = lesson.accept_driver(frame, Action::default(), false, false)?;
    assert!(result.verdict.unwrap().passed);
    assert_eq!(
        Progress::read(dir.path())
            .unwrap()
            .completion_ms(lesson.course()),
        Some(15000)
    );
    Ok(())
}

fn legacy_data(version: u16) -> PathBuf {
    std::env::var_os(format!("OPENKART_TEST_P{version}_DATA"))
        .unwrap()
        .into()
}

#[test]
#[ignore = "requires three classic CN school packs"]
fn legacy_catalogs_and_progress() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut cleared = Vec::new();
    for version in [1141, 1243, 1616] {
        let data = legacy_data(version);
        let courses = list(&data)?;
        assert_eq!(courses.len(), 19);
        assert_eq!(
            courses
                .iter()
                .filter(|c| c.kind != Kind::Unsupported)
                .count(),
            18
        );
        for step in 0..19 {
            let course = courses.iter().find(|c| c.key == Id::School(step)).unwrap();
            assert!(!course.title.is_empty());
            assert_eq!(course.speed, (step == 17).then_some(crate::SpeedGrade::S3));
            assert_eq!(
                course.kind,
                match step {
                    0 => Kind::Driving,
                    1 => Kind::Items(Exercise::Pickup),
                    2 | 4 | 12..=18 => Kind::Timed,
                    6 => Kind::Items(Exercise::Escape),
                    7 => Kind::Items(Exercise::Shield),
                    9 => Kind::ChangeItem,
                    3 | 5 | 8 => Kind::Targets,
                    10 => Kind::Devil,
                    11 => Kind::Unsupported,
                    _ => unreachable!(),
                }
            );
            if course.kind == Kind::Unsupported {
                assert_eq!(
                    Session::enter(&data, dir.path(), course.key, "solid5", "bazzi")
                        .err()
                        .as_deref(),
                    Some("Unsupported course objective"),
                    "P{version} lesson {step}"
                );
                continue;
            }
            let mut session = Session::enter(&data, dir.path(), course.key, "solid5", "bazzi")?;
            assert_eq!(session.progress().completion_ms(course), None);
            assert!(
                !session
                    .advance(Action::default(), false, true)?
                    .verdict
                    .unwrap()
                    .passed
            );
            assert!(session.progress().completion_ms(course).is_none());
            session.retry()?;
            assert!(session.verdict().is_none());
            if step == 0 {
                verify_directions(session, 8)?;
            }
        }
        let change = courses
            .into_iter()
            .find(|c| c.key == Id::School(9))
            .unwrap();
        assert_eq!(change.limit_ms, Some(6000));
        assert_eq!(change.track, "village_C107");
        for (elapsed, passed) in [(6000, true), (6001, false)] {
            let mut attempt = Attempt::new(&change);
            attempt.changed = true;
            attempt.update(
                &change,
                &sample(elapsed, true),
                LessonObservation::from_driver(false, false, false, 0., 0.),
            )?;
            assert_eq!(attempt.result.unwrap().passed, passed);
        }
        let ms = u32::from(version);
        Progress::complete(dir.path(), &change, ms).unwrap();
        cleared.push((change, ms));
    }
    let progress = Progress::read(dir.path()).unwrap();
    for (course, ms) in cleared {
        assert_eq!(progress.completion_ms(&course), Some(ms));
    }
    assert_eq!(progress.license_grade(), None);
    Ok(())
}

#[test]
fn legacy_writes_preserve_modern_school_and_exam_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let file = path.join("lessons-v1.json");
    std::fs::write(&file, r#"{"exams":{"21":120000},"school":{"9":4000}}"#).unwrap();
    let mut course = Course {
        p2626: false,
        legacy_pack: None,
        speed: None,
        key: Id::School(9),
        title: String::new(),
        track: String::new(),
        limit_ms: Some(6000),
        laps: 1,
        kind: Kind::ChangeItem,
        grade: None,
        school_kart: None,
        school_kart_id: None,
        school_item_slots: None,
        wrong_way_off: false,
        hide_minimap: false,
        hide_timer: false,
        start_hint: None,
        pass_message: None,
    };
    for (pack, ms) in [("p1141-cn", 5700), ("p1243-cn", 5800), ("p1616-cn", 5900)] {
        course.legacy_pack = Some(pack);
        assert_eq!(Progress::read(path).unwrap().completion_ms(&course), None);
        Progress::complete(path, &course, ms).unwrap();
        let progress = Progress::complete(path, &course, 5500).unwrap();
        assert_eq!(progress.completion_ms(&course), Some(ms));
    }
    course.legacy_pack = None;
    let progress = Progress::read(path).unwrap();
    assert_eq!(progress.completion_ms(&course), Some(4000));
    course.key = Id::Exam(0x15);
    assert_eq!(progress.completion_ms(&course), Some(120000));
    assert_eq!(progress.license_grade(), Some(1));
}

#[test]
#[ignore = "requires CN exam pack"]
fn exam_admission_and_timeouts() -> Result<(), String> {
    let path = data(true);
    let dir = tempfile::tempdir().unwrap();
    for c in list(&path)? {
        let Id::Exam(id) = c.key else { unreachable!() };
        let session = Session::enter(&path, dir.path(), c.key, "practiceR4", "dao");
        if matches!(id, 0x33 | 0x34 | 0x42) {
            assert_eq!(
                session.err().as_deref(),
                Some("Unsupported course objective")
            );
            continue;
        }
        let mut session = session.map_err(|e| format!("exam {id:02x} {e}"))?;
        let (kind, limit) = match id {
            1 => (Kind::Items(Exercise::Pickup), 10000),
            2 => (Kind::Items(Exercise::Booster), 10000),
            4 => (Kind::Targets, 30000),
            0x11 => (Kind::Targets, 11000),
            0x12 => (Kind::Items(Exercise::Shield), 15000),
            0x14 => (Kind::Targets, 8000),
            0x16 => (Kind::Swap, 8000),
            0x17 => (Kind::Targets, 60000),
            0x21 => (Kind::Devil, 18000),
            0x23 => (Kind::Items(Exercise::Escape), 15000),
            0x41 => (Kind::Devil, 44000),
            _ => continue,
        };
        assert_eq!((c.kind, c.limit_ms, c.laps), (kind, Some(limit), 1));
        assert!(c.start_hint.is_none());
        let initial = session.observe(DRIVER)?;
        let idle = Action::default();
        for _ in 0..limit / 16 + 300 {
            let f = session.advance(idle, false, false)?;
            assert!(f.driver.finish_ms.is_none());
            if let Some(v) = f.verdict {
                assert!(!v.passed && v.elapsed_ms > limit && v.elapsed_ms <= limit + 16);
                eprintln!("exam {id:02x} idle {v:?}");
                break;
            }
            assert!(f.driver.elapsed_ms <= f64::from(limit));
        }
        assert!(session.verdict().is_some());
        assert!(session.advance(idle, false, false).is_err());
        assert_eq!(session.progress().completion_ms(&c), None);
        session.retry()?;
        assert_eq!(session.verdict(), None);
        let reset = session.observe(DRIVER)?;
        assert_eq!(reset.position, initial.position);
        assert_eq!(reset.slots, initial.slots);
    }
    Ok(())
}

// Cross the mounted finish gate with a short segment through its first
// triangle. Seed only the approach, let the route solver count the lap.
pub(crate) fn school_crossings(data: &Path, course: &Course) -> Result<(u32, u32), String> {
    use crate::host::engine::call_sim;
    let kart = if course.p2626 {
        "kart_/baramX"
    } else {
        course.school_kart.as_deref().unwrap()
    };
    let mut race = course.prepare(data, kart, "dao")?;
    if course.p2626 {
        assert_eq!(Some(race.0.speed), course.speed);
    }
    let mut sim = race.session_for_grid(0, &mut [])?;
    let id = sim.session;
    let engine = &mut sim.engine;
    let mut read = |kind, offset, count| {
        engine
            .simulation_read(id, 3, kind, 0, offset, count)
            .map_err(|e| e.to_string())
    };
    // Track ABI: finish section and configured target, then the first
    // inbound edge and its gate (two triangles, forward vector and flags).
    let route = read(5, 120, 3)?;
    assert_eq!(route[2], f64::from(course.laps));
    let finish = route[0] as u32;
    let section = read(0, finish * 8, 8)?;
    assert!(section[6] > 0.);
    let edge = read(3, section[5] as u32 * 2, 2)?;
    let gate = read(2, edge[1] as u32 * 22, 22)?;
    let mut segment = [0.; 6];
    for i in 0..3 {
        let p = (gate[i] + gate[i + 3] + gate[i + 6]) / 3.;
        segment[i] = p - gate[18 + i];
        segment[i + 3] = p + gate[18 + i];
    }
    let mut cross = |lap: u32| -> Result<u32, String> {
        engine
            .simulation_write(id, 3, 6, 0, 0, &[edge[0], lap.into()])
            .map_err(|e| e.to_string())?;
        engine
            .simulation_write(id, 3, 4, 0, 0, &segment)
            .map_err(|e| e.to_string())?;
        let job = call_sim(engine, id, "track_route_begin", &[0., 2.])?;
        while call_sim(engine, id, "track_route_step", &[job])? != 0. {}
        let state = engine
            .simulation_read(id, 3, 6, 0, 0, 2)
            .map_err(|e| e.to_string())?;
        assert_eq!(state[0], route[0], "{}", course.track);
        Ok(state[1] as u32)
    };
    let counts = (cross(course.laps - 1)?, cross(course.laps)?);
    assert_eq!(counts, (course.laps, course.laps + 1));
    Ok(counts)
}

mod p2626;
mod p3563;
mod route_hints;
