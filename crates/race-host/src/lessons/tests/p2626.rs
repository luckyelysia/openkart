use super::*;
use crate::assets::{Client, P2626_RACE_PART};
use std::fs;

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn timed_school() -> Result<(), String> {
    let data = legacy_data(2626);
    let dir = tempfile::tempdir().unwrap();
    let all = list(&data)?;
    assert_eq!(all.len(), 36);
    assert_eq!(all.iter().filter(|c| c.kind == Kind::Timed).count(), 14);
    // A pre-existing school clear and grade must stay invisible and unchanged.
    let file = dir.path().join("lessons-v1.json");
    let saved = r#"{"exams":{"21":120000},"school":{"3":8000}}"#;
    fs::write(&file, saved).unwrap();
    let progress = Progress::read(dir.path()).unwrap();
    assert_eq!(progress.license_grade(), Some(1));
    for (step, track, limit, laps) in [
        (3, "village_L01_04", 12000, 1),
        (7, "village_L02_01", 17000, 1),
        (10, "village_L04_01", 18000, 1),
        (12, "forest_I01", 110000, 3),
        (16, "village_L03_01", 14000, 1),
        (17, "village_L04_03", 18300, 1),
        (18, "village_R01", 123000, 2),
        (24, "desert_R01", 133000, 2),
        (27, "village_C115", 31000, 1),
        (28, "ice_C001", 46000, 1),
        (30, "factory_R01", 83000, 1),
        (31, "ice_R01", 133000, 2),
        (33, "pirate_R02", 122000, 2),
        (35, "tomb_R02", 111000, 2),
    ] {
        let key = Id::School(step);
        let mut s = Session::enter(&data, dir.path(), key, "kart_/baramX", "dao")
            .map_err(|e| format!("{step}: {e}"))?;
        assert_eq!(s.progress().license_grade(), None);
        assert_eq!(progress.completion_ms(s.course()), None);
        check_hints(&mut s, step)?;
        let c = s.course();
        assert_eq!(
            (c.kind, c.track.as_str(), c.limit_ms, c.laps),
            (Kind::Timed, track, Some(limit), laps)
        );
        assert_eq!(
            c.speed,
            Some(if matches!(step, 12 | 18) {
                crate::SpeedGrade::S1
            } else {
                crate::SpeedGrade::S2
            })
        );
        let (early, finished) = school_crossings(&data, c)?;

        let first = s.advance(Action::default(), false, false)?.driver;
        assert!(first.phase < 2);
        let idle = Action::default();
        for _ in 0..10000 {
            let f = s.advance(idle, false, false)?;
            if let Some(v) = f.verdict {
                assert!(!v.passed && v.elapsed_ms > limit && v.elapsed_ms <= limit + 16);
                assert!(f.driver.finish_ms.is_none());
                break;
            }
        }
        assert!(s.verdict().is_some());
        s.retry()?;
        for (ms, lap, crossed, want) in [
            (limit - 1, finished, true, Some(true)),
            (limit, finished, true, Some(true)),
            (limit + 1, finished, true, Some(false)),
            (limit, early, true, None),
            (limit + 1, laps, false, Some(false)),
        ] {
            let driver = crate::RolloutFrame {
                phase: 2,
                elapsed_ms: ms.into(),
                finish_ms: crossed.then_some(f64::from(ms.min(limit))),
                lap,
                ..Default::default()
            };
            let got = s
                .accept_driver(driver, Action::default(), false, false)?
                .verdict;
            assert_eq!(
                got,
                want.map(|passed| Verdict {
                    passed,
                    elapsed_ms: ms
                }),
                "{step}"
            );
            assert_eq!(s.progress().completion_ms(s.course()), None);
            if got.is_some() {
                assert!(s.advance(Action::default(), false, false).is_err());
            }
            s.retry()?;
            assert_eq!(s.verdict(), None);
            let next = s.advance(Action::default(), false, false)?.driver;
            assert_eq!(
                (next.time_ms, next.position, next.lap),
                (first.time_ms, first.position, first.lap)
            );
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        assert!(!dir.path().join("lessons.lock").exists());
        eprintln!("{step} {track} laps {early}/{finished} limit {limit} ok");
    }
    Ok(())
}

// Cross the mounted finish gate with a short segment through its first
// triangle. Seed only the approach, let the route solver count the lap.
fn school_crossings(data: &Path, course: &Course) -> Result<(u32, u32), String> {
    use crate::host::engine::call_sim;
    let mut race = course.prepare(data, "kart_/baramX", "dao")?;
    assert_eq!(Some(race.0.speed), course.speed);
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

fn check_hints(s: &mut Session, step: u8) -> Result<(), String> {
    let want: &[(usize, &str)] = match step {
        6 => &[
            (2, "좌드립"),
            (6, "우드립"),
            (10, "좌드립"),
            (14, "좌드립"),
            (19, "우드립"),
            (23, "우드립"),
            (27, "아이템"),
        ],
        3 => &[(2, "좌회전"), (8, "우회전")],
        7 => &[(2, "좌회전"), (6, "우회전"), (10, "좌회전"), (16, "좌회전")],
        10 => &[
            (1, "우드립"),
            (5, "좌드립"),
            (10, "우드립"),
            (14, "좌드립"),
            (19, "아이템"),
        ],
        16 => &[(1, "슬로우"), (13, "슬로우")],
        17 => &[
            (1, "우드립"),
            (3, "우드립"),
            (5, "우드립"),
            (7, "좌드립"),
            (9, "좌드립"),
            (11, "아이템"),
        ],
        _ => &[],
    };
    let got: Vec<_> = s
        .hints
        .iter()
        .enumerate()
        .filter_map(|(i, x)| x.map(|h| (i, h)))
        .collect();
    assert_eq!(got, want);
    for &(section, name) in want {
        let driver = crate::RolloutFrame {
            phase: 2,
            lap: 1,
            section: section as u32,
            time_ms: 4500.,
            elapsed_ms: 1500.,
            ..Default::default()
        };
        let f = s.accept_driver(driver, Action::default(), false, false)?;
        assert!(
            matches!(f.cues.as_slice(), [LessonAction::ShowAction {name: n, at_ms: 4500}] if *n == name)
        );
        s.retry()?;
        assert_eq!(s.attempt.hint, None);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn unsupported_steps_do_not_load_another_school_or_replay() -> Result<(), String> {
    let data = legacy_data(2626);
    let mut client = Client::open_with_region(&data, Region::Cn)?;
    for name in [
        "riderSchool@kr.xml",
        "riderSchoolLocale@tw.xml",
        "outRun/outRun21.xml",
        "outRun/L2_3_beach_R01_1.ksv",
    ] {
        assert!(client
            .find_exact(&format!("etc_/riderSchool/{name}"))?
            .is_none());
    }
    let dir = tempfile::tempdir().unwrap();
    let all = list(&data)?;
    let rejected: Vec<_> = all
        .iter()
        .filter(|c| c.kind == Kind::Unsupported)
        .map(|c| c.key)
        .collect();
    assert_eq!(rejected, [1, 13, 15, 22, 25, 26].map(Id::School));
    // The local route has no school event prefix on these surfaces.
    // Bare names must not silently dispatch another pack's reversal script.
    let course = all.iter().find(|c| c.key == Id::School(25)).unwrap();
    assert_eq!(
        (course.track.as_str(), course.limit_ms),
        ("village_C114", Some(38000))
    );
    let mut race = course.prepare(&data, "kart_/baramX", "dao")?;
    race.session_for_grid(0, &mut [])?;
    let surfaces = race
        .0
        .legacy()?
        .preparation
        .as_ref()
        .and_then(|p| p.lesson_surfaces())
        .unwrap();
    let mut expected = [""; 34];
    expected[6] = "devil0";
    expected[16] = "devil1";
    expected[25] = "cloud70";
    assert!(surfaces.eq(expected));
    assert!(expected
        .into_iter()
        .all(|surface| item_tag(surface).is_none()));
    for c in all.iter().filter(|c| c.kind == Kind::Unsupported) {
        assert!(
            matches!(Session::enter(&data, dir.path(), c.key, "kart_/baramX", "dao"), Err(e) if e == "Unsupported course objective")
        );
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn curve_driven_by_inputs_only() -> Result<(), String> {
    let data = legacy_data(2626);
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&data, dir.path(), Id::School(3), "kart_/baramX", "dao")?;
    let mut shown = 0;
    for tick in 1..1200 {
        let obs = s.observe(DRIVER)?;
        let x = obs.ahead[2].or(obs.ahead[0]).unwrap_or_default()[0];
        let f = s.advance(
            Action {
                forward: tick >= 186,
                left: x > 2.,
                right: x < -2.,
                boost: tick % 2 == 0,
                ..Default::default()
            },
            false,
            false,
        )?;
        shown += f
            .cues
            .iter()
            .filter(|e| matches!(e, LessonAction::ShowAction { .. }))
            .count();
        if let Some(v) = f.verdict {
            assert!(v.passed && v.elapsed_ms <= 12000);
            assert_eq!(f.driver.lap, 2);
            assert!(f.driver.finish_ms.is_some());
            assert_eq!(shown, 2);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
            eprintln!("curve finish {v:?}");
            return Ok(());
        }
    }
    Err("Missing curve result".into())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn drift_inputs() -> Result<(), String> {
    let data = legacy_data(2626);
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&data, dir.path(), Id::School(6), "kart_/baramX", "dao")?;
    let forward = Action {
        forward: true,
        ..Default::default()
    };
    for _ in 0..250 {
        if s.advance(forward, false, false)?.driver.phase == 2 {
            break;
        }
    }
    let empty = s
        .advance(
            Action {
                boost: true,
                ..forward
            },
            false,
            false,
        )?
        .driver;
    assert_eq!(
        (empty.phase, empty.slots[0], empty.result_booster_count),
        (2, -1., 0)
    );
    for (uses, coast) in [(0, false), (0, true), (1, false), (2, false)] {
        s.retry()?;
        let mut spent = 0;
        let mut held = false;
        let mut released = false;
        let mut rejected = false;
        for tick in 0..1800 {
            let o = s.observe(DRIVER)?;
            let lateral = |i: usize| {
                o.ahead[i]
                    .filter(|p| p[0].abs() < 110. && p[2].abs() < 110.)
                    .map_or(0., |p| p[0])
            };
            let x = lateral(2) * 0.6 + lateral(3) * 0.4;
            let coasting = coast && o.slots[0] == 6. && !rejected;
            let action = Action {
                forward: tick >= 186 && !coasting,
                left: x > 2.,
                right: x < -2.,
                drift: o.speed_kmh > 100. && x.abs() > 2. && tick % 50 >= 12 && o.section < 20,
                boost: (coasting && released) || (spent < uses && o.section >= 24 && tick % 8 == 0),
                ..Default::default()
            };
            let f = s.advance(action, false, false)?;
            if coasting && action.boost {
                assert_eq!(f.driver.slots[0], 6.);
                rejected = true;
            }
            released = coasting;
            held |= o.slots[0] == 6.;
            if f.driver.result_booster_count > spent {
                assert!(held && action.boost);
                assert_eq!(o.slots[0], 6.);
                assert_eq!(f.driver.slots[0], f64::from(o.slots[1]));
                spent += 1;
            }
            assert_eq!(f.driver.result_booster_count, spent);
            if let Some(v) = f.verdict {
                assert!(held);
                assert_eq!(coast, rejected);
                assert_eq!(spent, uses);
                assert_eq!(v.passed, uses > 0);
                if v.passed {
                    assert!(v.elapsed_ms <= 24000 && f.driver.finish_ms.is_some());
                    assert_eq!(f.driver.lap, 2);
                }
                eprintln!("6 uses {spent} coast {coast} {v:?}");
                break;
            }
        }
        assert!(s.verdict().is_some());
        assert!(s.progress().completion_ms(s.course()).is_none());
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn outrun_school() -> Result<(), String> {
    let data = legacy_data(2626);
    let dir = tempfile::tempdir().unwrap();
    for (step, track, limit, tail, samples) in [
        (21, "beach_R01", 117380u32, 127200, 1274),
        (36, "sword_R01", 100360, 110200, 1104),
        (23, "china_R01", 109900, 119600, 1196),
        (29, "castle_R01", 126890, 136800, 1370),
        (32, "moonhill_R02", 115190, 125100, 1253),
        (34, "nemo_R01", 98670, 108600, 1088),
    ] {
        let key = Id::School(step);
        let mut s = Session::enter(&data, dir.path(), key, "kart_/baramX", "dao")
            .map_err(|e| format!("{step}: {e}"))?;
        let c = s.course();
        assert_eq!(
            (c.kind, c.track.as_str(), c.laps, c.limit_ms, c.speed),
            (
                Kind::OutRun,
                track,
                2,
                Some(limit),
                Some(crate::SpeedGrade::S1)
            )
        );
        let (early, finish) = school_crossings(&data, c)?;
        let spec = outrun::OutRun::load(&data, step, crate::SpeedGrade::S1)?;
        let pb = spec.playback();
        assert_eq!(pb.time_offset_ms(), 7000.);
        assert_eq!(pb.samples(), samples);
        assert_eq!(pb.flat_words()[9 * (samples - 1)] * 100., f64::from(tail));
        assert_eq!(pb.best_time_ms(), i64::from(limit));
        let first = s.advance(Action::default(), false, false)?.driver;
        for (ms, lap, phase, retired, expected) in [
            (limit - 1, finish, 3, false, Some(true)),
            (limit, finish, 3, false, Some(true)),
            (limit, finish, 3, true, Some(true)),
            (limit + 1, finish, 3, false, Some(false)),
            (limit, early, 2, false, None),
            (limit, early, 2, true, None),
            (limit + 1, early, 2, false, Some(false)),
            (limit + 1, early, 2, true, Some(false)),
            (12, early, 4, false, Some(false)),
        ] {
            let d = crate::RolloutFrame {
                phase,
                lap,
                elapsed_ms: ms.into(),
                finish_ms: (lap == finish || ms == limit).then_some(f64::from(ms.min(limit))),
                ..Default::default()
            };
            let got = s
                .accept_driver(d, Action::default(), false, retired)?
                .verdict;
            assert_eq!(
                got,
                expected.map(|passed| Verdict {
                    passed,
                    elapsed_ms: ms
                }),
                "step {step}"
            );
            assert_eq!(s.progress().completion_ms(s.course()), None);
            if got.is_some() {
                assert!(s.advance(Action::default(), false, false).is_err());
            }
            s.retry()?;
            assert!(s.verdict().is_none());
            let next = s.advance(Action::default(), false, false)?.driver;
            assert_eq!(
                (first.time_ms, first.position, first.lap),
                (next.time_ms, next.position, next.lap)
            );
        }
        let idle = Action::default();
        let approach = crate::RolloutFrame {
            phase: 2,
            lap: early,
            elapsed_ms: 11.,
            ..Default::default()
        };
        for (lap, retry) in [(early, false), (finish, false), (finish, true)] {
            assert_eq!(s.accept_driver(approach, idle, false, true)?.verdict, None);
            assert_eq!(s.progress().completion_ms(s.course()), None);
            if retry {
                s.retry()?;
            }
            let next = crate::RolloutFrame {
                lap,
                elapsed_ms: 12.,
                ..approach
            };
            assert_eq!(
                s.accept_driver(next, idle, false, false)?.verdict,
                Some(Verdict {
                    passed: retry,
                    elapsed_ms: 12,
                }),
                "step {step}, lap {lap}, retry {retry}"
            );
            assert_eq!(s.progress().completion_ms(s.course()), None);
            s.retry()?;
        }
        for (lap, retired) in [
            (early, false),
            (early, true),
            (finish, false),
            (finish, true),
        ] {
            let boundary = crate::RolloutFrame {
                left_course: true,
                lap,
                ..approach
            };
            assert_eq!(
                s.accept_driver(boundary, idle, false, retired)?.verdict,
                Some(Verdict {
                    passed: false,
                    elapsed_ms: 11,
                })
            );
            s.retry()?;
        }
        for _ in 0..250 {
            if s.advance(idle, false, false)?.driver.phase == 2 {
                break;
            }
        }
        let retired = s.advance(idle, false, true)?;
        assert_eq!(retired.driver.phase, 2);
        assert_eq!(retired.verdict, None);
        let next = s.advance(idle, false, false)?;
        assert_eq!(
            next.verdict,
            Some(Verdict {
                passed: false,
                elapsed_ms: next.driver.elapsed_ms as u32,
            })
        );
        assert_eq!(s.progress().completion_ms(s.course()), None);
        s.retry()?;
        for _ in 0..10000 {
            let f = s.advance(Action::default(), false, false)?;
            if let Some(v) = f.verdict {
                assert!(!v.passed && v.elapsed_ms > limit && v.elapsed_ms <= limit + 16);
                assert!(f.driver.finish_ms.is_none());
                break;
            }
        }
        assert!(s.verdict().is_some());
        eprintln!("{step} {track} laps {early}/{finish} deadline {limit} tail {tail} ok");
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn drift_gate_precedes_new_boosts() -> Result<(), String> {
    let data = legacy_data(2626);
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&data, dir.path(), Id::School(6), "kart_/baramX", "dao")?;
    let c = s.course();
    assert_eq!(
        (c.kind, c.track.as_str(), c.limit_ms, c.laps, c.speed),
        (
            Kind::SpeedBoosterUse,
            "village_L03_03_short",
            Some(24000),
            1,
            Some(crate::SpeedGrade::S2)
        )
    );
    let (early, finish) = school_crossings(&data, c)?;
    check_hints(&mut s, 6)?;
    let idle = Action::default();
    let boost = Action {
        boost: true,
        forward: true,
        ..idle
    };
    for (slot, pressed, prior, count, ms, passed) in [
        (-1., true, 0, 0, 23999, false),
        (6., false, 0, 0, 24000, false),
        (31., true, 0, 0, 23999, false),
        (6., false, 0, 1, 23999, false),
        (-1., false, 1, 1, 23999, true),
        (-1., false, 1, 1, 24000, true),
        (-1., false, 1, 1, 24001, false),
        (-1., true, 2, 2, 24000, true),
    ] {
        s.retry()?;
        let first = s.advance(idle, false, false)?.driver;
        assert_eq!(first.result_booster_count, 0);
        assert!(!s.attempt.booster_used);
        let approach = crate::RolloutFrame {
            phase: 2,
            lap: early,
            elapsed_ms: 12000.,
            slots: [slot, -1., -1.],
            result_booster_count: prior,
            ..Default::default()
        };
        assert!(s
            .accept_driver(approach, if pressed { boost } else { idle }, false, false)?
            .verdict
            .is_none());
        let crossing = crate::RolloutFrame {
            phase: 3,
            lap: finish,
            elapsed_ms: f64::from(ms),
            finish_ms: Some(f64::from(ms.min(24000))),
            result_booster_count: count,
            ..approach
        };
        let expected = Some(Verdict {
            passed,
            elapsed_ms: ms,
        });
        assert_eq!(
            s.accept_driver(
                crossing,
                if count > prior { boost } else { idle },
                false,
                false
            )?
            .verdict,
            expected
        );
        assert!(s.advance(boost, false, false).is_err());
        assert_eq!(s.verdict(), expected);
    }
    s.retry()?;
    for (ms, want) in [(24000, None), (24001, Some(false))] {
        let d = crate::RolloutFrame {
            phase: 2,
            lap: early,
            elapsed_ms: f64::from(ms),
            ..Default::default()
        };
        assert_eq!(
            s.accept_driver(d, idle, false, false)?
                .verdict
                .map(|v| v.passed),
            want
        );
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn school_pack_identity() -> Result<(), String> {
    let data = legacy_data(2626);
    let wrong = tempfile::tempdir().unwrap();
    // Keep the original declared etc_ mount so lookup reaches the supplemental part.
    for file in ["aaa.pk", "character_erini.rho.gz"] {
        fs::copy(data.join(file), wrong.path().join(file)).unwrap();
    }
    fs::copy(
        data.join("DataPack1_00001.rho5"),
        wrong.path().join(P2626_RACE_PART),
    )
    .unwrap();

    for step in [
        3, 7, 10, 12, 16, 17, 18, 24, 27, 28, 30, 31, 33, 35, 6, 21, 23, 29, 32, 34, 36, 8, 19, 14,
        4, 5, 11, 2, 9, 20,
    ] {
        let key = Id::School(step);
        let other = Client::open_with_region(&data, Region::Kr)?;
        assert!(
            matches!(catalog::load_client(other, Some(key)), Err(e) if e == "Unsupported lesson catalog")
        );
        assert!(
            matches!(catalog::load(wrong.path(), Some(key)), Err(e) if e.contains("unexpected archive digest"))
        );
    }
    Ok(())
}
