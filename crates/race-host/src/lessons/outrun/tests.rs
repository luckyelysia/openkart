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
    run.advance(&sample(limit, None), false)?;
    assert_eq!(run.verdict(), None);
    // The committed crossing can precede the observation by a simulation tick.
    run.advance(&sample(limit + 1, Some(limit)), false)?;
    assert_eq!(
        run.verdict(),
        Some(Verdict {
            passed: true,
            elapsed_ms: limit
        })
    );
    assert!(run.advance(&sample(limit + 1, None), false).is_err());
    for (frame, retired) in [
        (sample(limit + 1, Some(limit + 1)), false),
        (sample(limit + 1, None), false),
        (sample(1, None), true),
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
        run.advance(&frame, retired)?;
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
        // Withdrawal takes precedence even on a timely crossing.
        let crossing = sample(limit + 1, Some(limit));
        assert!(
            !s.accept_driver(crossing, idle, false, true)?
                .verdict
                .unwrap()
                .passed
        );
        assert_eq!(s.progress().completion_ms(s.course()), None);
        s.retry()?;
        s.accept_driver(crossing, idle, false, false)?;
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
