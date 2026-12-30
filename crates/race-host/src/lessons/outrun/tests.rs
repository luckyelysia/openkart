use super::*;
use crate::{
    assets::read_pack_document, host::ghost::synthetic_ksv, PreparedRace, RaceOptions, TICK_MS,
};

fn data() -> std::path::PathBuf {
    std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap().into()
}

fn parse(content: &str) -> Result<(String, u32), String> {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><OutRun track="city" gameSpeed="7">{content}</OutRun>"#
    );
    level(&read_pack_document(xml.as_bytes())?, "city")
}

#[test]
fn school_retire_contact_after_a_duel_crossing_cannot_cancel_the_goal() -> Result<(), String> {
    let mut run = OutRun {
        p2626: false,
        playback: synthetic_ksv("city", 1200, &[(0, 0, 0, 0), (12, 100, 0, 0)])?,
        limit_ms: 1000,
        laps: 2,
    }
    .start()?;
    let contact = RolloutFrame {
        lap: 2,
        left_course: true,
        retire_contact: Some(true),
        ..sample(1000, None)
    };
    let crossing = RolloutFrame { lap: 3, ..contact };
    let reset = RolloutFrame {
        retire_contact: None,
        ..contact
    };
    run.advance(&reset, false)?;
    run.advance(&reset, false)?;
    assert_eq!(run.verdict(), None);
    run.advance(&contact, false)?;
    assert_eq!(run.verdict(), None);
    run.advance(&crossing, false)?;
    assert!(!run.verdict().unwrap().passed);
    run.retry()?;
    run.advance(&contact, false)?;
    run.retry()?;
    run.advance(&crossing, false)?;
    assert!(run.verdict().unwrap().passed);
    run.retry()?;
    run.advance(&crossing, true)?;
    assert!(!run.verdict().unwrap().passed);
    Ok(())
}

#[test]
fn only_one_exact_level_and_a_local_token_are_eligible() -> Result<(), String> {
    let other = r#"<LevelContent level="6" ksv="wrong" timeLimit="1"/>"#;
    let selected = r#"<LevelContent level="7" ksv="chosen_7" timeLimit="123"/>"#;
    assert_eq!(
        parse(&format!("{other}{selected}"))?,
        ("etc_/riderSchool/outRun/chosen_7.ksv".into(), 123)
    );
    assert!(parse(other).unwrap_err().contains("Missing"));
    assert!(parse(&selected.repeat(2))
        .unwrap_err()
        .contains("Duplicate"));
    assert!(parse(&selected.replace("chosen_7", "../outside")).is_err());
    assert!(parse(&selected.replace("123", "bad")).is_err());
    let xml = read_pack_document(
        br#"<?xml version="1.0" encoding="UTF-16"?><OutRun track="city" gameSpeed="6"/>"#,
    )?;
    assert!(level(&xml, "city").unwrap_err().contains("gameSpeed"));
    assert!(level(&xml, "other").unwrap_err().contains("track"));
    Ok(())
}

fn sample(elapsed: u32, finish: Option<u32>) -> RolloutFrame {
    RolloutFrame {
        phase: 2,
        time_ms: f64::from(elapsed) + 3000.,
        elapsed_ms: elapsed.into(),
        finish_ms: finish.map(f64::from),
        ..Default::default()
    }
}

fn check_verdict(course: &OutRun) -> Result<(), String> {
    let mut run = course.start()?;
    let limit = course.limit_ms;
    let crossing = RolloutFrame {
        lap: course.laps + 1,
        ..sample(limit, Some(limit - 1))
    };
    // A stale lap on the grid must not publish a finish.
    run.advance(
        &RolloutFrame {
            phase: 1,
            lap: course.laps + 1,
            ..sample(0, None)
        },
        false,
    )?;
    assert_eq!(run.verdict(), None);
    // A race result timestamp on its own is not a route crossing.
    run.advance(
        &RolloutFrame {
            lap: course.laps,
            ..crossing
        },
        false,
    )?;
    assert_eq!(run.verdict(), None);
    run.advance(&crossing, false)?;
    assert_eq!(
        run.verdict(),
        Some(Verdict {
            passed: true,
            elapsed_ms: limit
        })
    );
    assert!(run.advance(&crossing, false).is_err());
    // The P3563 caller can explicitly abandon an attempt. This is
    // separate from receiving a surface named "retire" after adjudication.
    for (frame, withdrawn) in [
        (sample(1, None), true),
        (
            RolloutFrame {
                lap: course.laps + 1,
                ..sample(limit + 1, Some(limit))
            },
            false,
        ),
        (sample(limit + 1, None), false),
        (crossing, true),
        (
            RolloutFrame {
                phase: 4,
                ..sample(1, None)
            },
            false,
        ),
    ] {
        run.retry()?;
        assert_eq!(run.verdict(), None);
        run.advance(&frame, withdrawn)?;
        assert_eq!(
            run.verdict(),
            Some(Verdict {
                passed: false,
                elapsed_ms: frame.elapsed_ms as u32
            })
        );
    }
    Ok(())
}

#[test]
fn finish_uses_the_race_clock_and_requires_a_crossing() -> Result<(), String> {
    check_verdict(&OutRun {
        p2626: false,
        playback: synthetic_ksv("city", 1200, &[(0, 0, 0, 0), (12, 100, 0, 0)])?,
        limit_ms: 1000,
        laps: 1,
    })
}

#[test]
fn route_retirement_is_consumed_on_the_next_update_even_at_the_same_time() -> Result<(), String> {
    let mut run = OutRun {
        p2626: true,
        playback: synthetic_ksv("city", 1200, &[(0, 0, 0, 0), (12, 100, 0, 0)])?,
        limit_ms: 1000,
        laps: 2,
    }
    .start()?;
    let approach = RolloutFrame {
        lap: 2,
        ..sample(11, None)
    };
    let crossing = RolloutFrame { lap: 3, ..approach };
    run.advance(&approach, true)?;
    assert_eq!(run.verdict(), None);
    run.advance(&crossing, false)?;
    assert_eq!(
        run.verdict(),
        Some(Verdict {
            passed: false,
            elapsed_ms: 11
        })
    );
    run.retry()?;
    run.advance(&approach, true)?;
    run.retry()?;
    run.advance(&crossing, true)?;
    assert_eq!(
        run.verdict(),
        Some(Verdict {
            passed: true,
            elapsed_ms: 11
        })
    );
    Ok(())
}

const SCHOOL: [(u8, &str, u32); 9] = [
    (21, "world_R01", 95300),
    (23, "factory_R03", 132280),
    (29, "castle_R01", 128790),
    (32, "mabi_R01", 88980),
    (34, "sword_R01", 99670),
    (36, "abyss_R01", 83940),
    (38, "olympos_R01", 132420),
    (40, "nemo_R01", 98340),
    (42, "maple_R03", 106290),
];

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn session_rewinds_both_clocks_and_rejects_unfinished_drivers() -> Result<(), String> {
    use crate::lessons::{Action, Id, Kind, Progress, Session, Simulation, DRIVER};
    let dir = tempfile::tempdir().unwrap();
    for (step, track, limit) in SCHOOL {
        let mut s = Session::enter(&data(), dir.path(), Id::School(step), "monster10", "dao")?;
        assert_eq!(s.course().kind, Kind::OutRun);
        assert_eq!(s.course().track, track);
        assert_eq!(
            s.roster().entries()[0].slot,
            OutRun::load(&data(), step, SpeedGrade::Standard)?
                .playback()
                .vacant_start_slot()
        );
        assert_eq!(s.course().speed, Some(SpeedGrade::Standard));
        assert_eq!(s.course().limit_ms, Some(limit));
        assert_eq!(s.course().laps, if step == 21 { 1 } else { 2 });
        let shadow_time = |s: &Session| {
            let Simulation::Solo {
                opponent: Some(run),
                ..
            } = &s.simulation
            else {
                panic!("missing opponent")
            };
            run.sampler.last_time_ms()
        };
        let idle = Action::default();
        for _ in 0..300 {
            let driver = s.advance(idle, false, false)?.driver;
            assert_eq!(shadow_time(&s), Some(7000. + driver.elapsed_ms));
        }
        assert!(s.observe(DRIVER)?.elapsed_ms > 1000.);
        let terminal = RolloutFrame {
            phase: 4,
            ..sample(2000, None)
        };
        assert!(
            !s.accept_driver(terminal, idle, false, false)?
                .verdict
                .unwrap()
                .passed
        );
        assert!(s.advance(idle, false, false).is_err());
        assert_eq!(
            Progress::read(dir.path())
                .unwrap()
                .completion_ms(s.course()),
            None
        );
        s.retry()?;
        assert_eq!(s.verdict(), None);
        assert_eq!(shadow_time(&s), None);
        assert_eq!(s.observe(DRIVER)?.elapsed_ms, 0.);
        assert!(s.advance(idle, false, false)?.verdict.is_none());
        assert_eq!(shadow_time(&s), Some(7000.));
        let crossing = RolloutFrame {
            lap: s.course().laps + 1,
            ..sample(limit, Some(limit - 1))
        };
        for (withdraw, boundary, delay) in [(true, false, 0), (false, true, 0), (false, false, 1)] {
            if boundary {
                let contact = RolloutFrame {
                    left_course: true,
                    retire_contact: Some(true),
                    ..sample(limit - 16, None)
                };
                assert!(s
                    .accept_driver(contact, idle, false, false)?
                    .verdict
                    .is_none());
            }
            let driver = RolloutFrame {
                lap: crossing.lap,
                ..sample(limit + delay, Some(limit))
            };
            let result = s.accept_driver(driver, idle, false, withdraw)?;
            assert_eq!(
                result.verdict,
                Some(Verdict {
                    passed: false,
                    elapsed_ms: limit + delay,
                })
            );
            assert_eq!(s.progress().completion_ms(s.course()), None);
            assert_eq!(
                Progress::read(dir.path())
                    .unwrap()
                    .completion_ms(s.course()),
                None
            );
            s.retry()?;
            assert!(s.verdict().is_none() && shadow_time(&s).is_none());
        }
        let result = s.accept_driver(crossing, idle, false, false)?;
        assert_eq!(
            result.verdict,
            Some(Verdict {
                passed: true,
                elapsed_ms: limit
            })
        );
        assert_eq!(shadow_time(&s), Some(7000. + f64::from(limit)));
        s.retry()?;
        let earlier = RolloutFrame {
            lap: crossing.lap,
            ..sample(limit - 100, None)
        };
        assert!(
            s.accept_driver(earlier, idle, false, false)?
                .verdict
                .unwrap()
                .passed
        );
        // A later withdrawal cannot erase the first completion.
        s.retry()?;
        let result = s.accept_driver(sample(500, None), idle, false, true)?;
        assert_eq!(
            result.verdict,
            Some(Verdict {
                passed: false,
                elapsed_ms: 500
            })
        );
        assert_eq!(shadow_time(&s), Some(7500.));
        s.retry()?;
        assert_eq!(shadow_time(&s), None);
        assert_eq!(s.verdict(), None);
        // Neither a repeat pass nor a withdrawal can overwrite the first completion.
        assert_eq!(s.progress().completion_ms(s.course()), Some(limit));
        assert_eq!(
            Progress::read(dir.path())
                .unwrap()
                .completion_ms(s.course()),
            Some(limit)
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn nine_level_seven_replays() -> Result<(), String> {
    let pack = data();
    let mut client = Client::open_with_region(&pack, Region::Auto)?;
    let rules = document(&mut client, "etc_/riderSchool/riderSchool@cn.xml")?;
    let actual = rows(&rules, "item")
        .filter(|row| attr(row, "id") == Some("21"))
        .map(|row| attr(row, "step").unwrap().parse::<u8>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(actual, SCHOOL.map(|(step, _, _)| step));
    for (step, track, ms) in SCHOOL {
        let doc = document(&mut client, &format!("{ROOT}/outRun{step}@zz.xml"))?;
        let (path, limit) = level(&doc, track)?;
        assert_eq!(limit, 0);
        let raw = client.find_exact(&path)?.unwrap();
        let header = GhostPlayback::from_ksv_bytes(&raw.bytes)?;
        eprintln!(
            "step={step} track={} speed={:?} v{} duration={} stamps={}",
            header.track(),
            header.speed(),
            header.info()["headerVersion"],
            header.best_time_ms(),
            header.samples()
        );
        assert_eq!(header.info()["headerVersion"], 11);
        assert_eq!(header.speed(), Some(7));
        assert_eq!(header.track(), track);
        assert_eq!(header.best_time_ms(), i64::from(ms));
        let course = OutRun::load(&data(), step, SpeedGrade::Standard)?;
        assert_eq!(course.limit_ms, ms);
        assert_eq!(course.laps, if step == 21 { 1 } else { 2 });
        assert_eq!(course.playback().flat_words(), header.flat_words());
        assert_eq!(
            course.playback().vacant_start_slot(),
            header.vacant_start_slot()
        );
        if step == 21 {
            let player = &course.playback().info()["players"][0];
            assert_eq!(player["equipment"]["kart"], 1430);
            assert_eq!(player["equipment"]["character"], 190);
            assert_eq!(player["equipment"]["kartPaint"], 61);
            assert_eq!(player["equipment"]["characterColor"], 59);
        }
        let mut raw = GhostSampler::new(header.flat_words(), 0.)?;
        let mut run = course.start()?;
        let start = run.advance(&sample(0, None), false)?;
        assert_eq!(start.time_ms, 7000.);
        assert_eq!(start.position, raw.sample(7000.)?.position);
        let moving = run.advance(&sample(1000, None), false)?;
        assert_eq!(moving.position, raw.sample(8000.)?.position);
        assert_ne!(moving.position, start.position);
        check_verdict(&course)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn real_replay_rejects_other_tracks_and_speeds() -> Result<(), String> {
    let course = OutRun::load(&data(), 21, SpeedGrade::Standard)?;
    let playback = course.playback();
    assert_eq!(deadline(playback, playback.track(), 123)?, 123);
    let mut missing = playback.info().clone();
    missing["bestTimeMs"] = 0.into();
    let missing = GhostPlayback::from_info(missing, playback.ceiling())?;
    assert!(deadline(&missing, playback.track(), 0)
        .unwrap_err()
        .contains("bestTimeMs"));
    assert!(deadline(playback, "factory_R03", 0)
        .unwrap_err()
        .contains("track"));
    let mut info = playback.info().clone();
    info["speed"] = 6.into();
    let wrong = GhostPlayback::from_info(info, playback.ceiling())?;
    assert!(deadline(&wrong, playback.track(), 0)
        .unwrap_err()
        .contains("speed"));
    assert!(OutRun::load(&data(), 21, SpeedGrade::S1)
        .unwrap_err()
        .contains("speed"));
    assert!(OutRun::load(&data(), 22, SpeedGrade::Standard)
        .unwrap_err()
        .contains("runner"));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn replay_follows_the_driver_clock_and_restarts_on_all_tracks() -> Result<(), String> {
    for (step, track, _) in SCHOOL {
        let course = OutRun::load(&data(), step, SpeedGrade::Standard)?;
        let mut race = PreparedRace::load(
            &data(),
            track,
            "monster10",
            "dao",
            RaceOptions::new(course.laps),
            Region::Cn,
        )?;
        let mut grid = race.rollout()?;
        let mut run = course.start()?;
        let tick = f64::from(TICK_MS);
        let start = run.advance(grid.advance(tick, &[])?, false)?;
        for i in 2..=400 {
            let driver = grid.advance(tick * f64::from(i), &[])?;
            let pose = run.advance(driver, false)?;
            assert_eq!(
                pose.time_ms,
                course.playback().time_offset_ms() + driver.elapsed_ms
            );
            if driver.phase < 2 {
                assert_eq!(pose.position, start.position);
            }
            if i == 400 {
                assert!(driver.elapsed_ms > 1000.);
                assert_ne!(pose.position, start.position);
                assert!(pose.position.iter().all(|v| v.is_finite()));
                eprintln!(
                    "step={step} laps={} elapsed={} shadow={} moved",
                    course.laps, driver.elapsed_ms, pose.time_ms
                );
            }
        }
        grid.restart()?;
        run.retry()?;
        let again = run.advance(grid.advance(tick, &[])?, false)?;
        assert_eq!(again.time_ms, start.time_ms);
        assert_eq!(again.position, start.position);
        assert_eq!(run.verdict(), None);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_warp_survives_retry_on_the_driving_grid() -> Result<(), String> {
    use crate::lessons::{Action, Id, Kind, Session, Simulation, DRIVER};
    let data = data();
    let dir = tempfile::tempdir().unwrap();
    let mut seen = Vec::new();
    for course in crate::lessons::list(&data)? {
        if !matches!(course.kind, Kind::Timed | Kind::OutRun) {
            continue;
        }
        let Id::School(step) = course.key else {
            unreachable!()
        };
        let (mut session, prepared) = Session::prepare_session(
            &data,
            dir.path(),
            course.key,
            course.school_kart.as_deref().unwrap(),
            "dao",
        )?;
        let race = prepared.unwrap();
        let surfaces = race
            .0
            .legacy()?
            .preparation
            .as_ref()
            .unwrap()
            .lesson_surfaces()
            .unwrap();
        for (section, surface) in surfaces.enumerate() {
            if surface != "warpnext" {
                continue;
            }
            seen.push(step);
            for attempt in 0..2 {
                if attempt != 0 {
                    session.retry()?;
                }
                let idle = Action::default();
                for _ in 0..205 {
                    session.advance(idle, false, false)?;
                }
                assert_eq!(session.observe(DRIVER)?.phase, 2);
                let Simulation::Solo { world, .. } = &mut session.simulation else {
                    unreachable!()
                };
                let expected = world.approach_section(section)?;
                // All of these routes use the fairy variant. Crossing the gate
                // immediately changes the pose without clearing the 60 m/s approach.
                let f = session.advance(
                    Action {
                        forward: true,
                        ..idle
                    },
                    false,
                    false,
                )?;
                assert!(f.verdict.is_none(), "school-{step} attempt {attempt}");
                let distance = f
                    .driver
                    .position
                    .iter()
                    .zip(expected)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    .sqrt();
                let speed = f.driver.velocity.iter().map(|v| v * v).sum::<f64>().sqrt();
                assert!(
                    distance < 6. && speed > 30.,
                    "school-{step} attempt {attempt} section {section} offset {distance} m, speed {speed} m/s"
                );
            }
        }
    }
    assert_eq!(seen, [31, 34, 36, 40]);
    Ok(())
}
