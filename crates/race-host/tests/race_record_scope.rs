//! A story knockout and a personal best can use the same course.
use openkart_race_host::{
    action,
    host::ghost::{BestRecorder, CompetitionIdentity},
    GhostMode, InputEdge, Race, RaceMode, RaceOptions, RacePack, Records, Region, SpeedGrade,
};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn knockout_does_not_replace_or_hide_a_time_attack_recording() -> Result<(), String> {
    const CHILD: &str = "OPENKART_RECORD_SCOPE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let temp = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "knockout_does_not_replace_or_hide_a_time_attack_recording",
            ])
            .env(CHILD, "1")
            .env("OPENKART_GHOST_DIR", temp.path())
            .status()
            .unwrap();
        assert!(status.success());
        return Ok(());
    }
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing pack")?;
    let track = "village_R01";
    let selection = [track, "dragonSaberX", "bazzi"];
    let load = || {
        let (pack, _) =
            RacePack::discover_for_race(data.as_ref(), Region::Cn, Some(selection), &mut |_| {})?;
        let options = RaceOptions {
            ghost: GhostMode::Best,
            speed: SpeedGrade::Standard,
            ..RaceOptions::new(1)
        };
        Race::load_from_pack(
            pack.with_records(Records::ReadWrite(None)),
            track,
            selection[1],
            selection[2],
            options,
            None,
            None,
            &mut |_| {},
        )
    };
    let id = CompetitionIdentity::new(
        "p3553",
        track,
        SpeedGrade::Standard,
        1,
        RaceMode::TimeAttack,
    )
    .with_driving_rules(RaceOptions::new(1).era);
    assert!(id.load_best()?.is_none());
    let mut s = load()?.into_headless_session()?;
    let mut rec = BestRecorder::new(id.clone(), track);
    let grid = s.advance(0., &[])?.clone();
    rec.arm_before_start(&mut s, &grid)?;
    s.advance(
        0.,
        &[InputEdge {
            action: action::FORWARD,
            down: true,
        }],
    )?;
    let mut now = 0.;
    while s.last.route_lap == 0 && now < 6000. {
        now += 20.;
        s.advance(now, &[])?;
    }
    assert_eq!(s.last.route_lap, 1);
    // Cross the first outgoing gate of each section using the actual route.
    let mut seen = std::collections::HashSet::new();
    while !s.last.finished {
        let section = s.last.section;
        assert!(seen.insert(section));
        let mut read = |kind, offset, count| {
            s.engine
                .simulation_read(s.session, 3, kind, 0, offset, count)
                .unwrap()
        };
        let edge = read(0, section * 8 + 3, 1)[0] as u32;
        let gate = read(3, edge * 2 + 1, 1)[0] as u32;
        let g = read(2, gate * 22, 22);
        let mut pose = [0.; 9];
        for i in 0..3 {
            pose[i] = (g[i] + g[i + 3] + g[i + 6]) / 3. + g[18 + i] * 0.5;
        }
        s.engine
            .simulation_write(s.session, 1, 0, 0, 0, &pose)
            .unwrap();
        now += 20.;
        s.advance(now, &[])?;
    }
    let elapsed = s.last.elapsed_ms as i64;
    let saved = rec.finish_and_save(&mut s)?.ok_or("missing best")?;
    assert!(saved.ghost_saved);
    s.try_end()?;
    let before = id.load_best()?.ok_or("missing playback")?;
    assert_eq!(before.best_time_ms(), elapsed);
    let mut sampler = before.sampler()?;
    let initial = sampler.sample(0.)?;
    let moving = sampler.sample(500.)?;
    assert_ne!(initial.position, moving.position);
    let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission("chapter_tomb:1:0")?;
    assert_eq!(mission.resolve_track(&catalog)?, track);
    mission.test_idle = true;
    let mut gear = Default::default();
    pack.prepare_story_loadout(&mut mission, "marathonXUN", &mut gear)?;
    let options = RaceOptions {
        speed: mission.resolve_speed(&catalog, None)?,
        ..RaceOptions::new(mission.laps)
    };
    let story = mission.load_race(
        pack.with_records(Records::ReadWrite(None)),
        "marathonXUN",
        "bazzi",
        options,
        gear,
        None,
        &mut |_| {},
    )?;
    assert!(story.recording_disabled_reason().is_some());
    let report = story
        .run_headless(10000)?
        .story
        .ok_or("missing story report")?;
    assert_eq!(report.reason, Some("eliminated"));
    assert_eq!(report.passed, Some(false));
    let after = id.load_best()?.ok_or("lost playback")?;
    assert_eq!(after.flat_words(), before.flat_words());
    let mut replay = after.sampler()?;
    for _ in 0..2 {
        let sample = replay.sample(500.)?;
        assert!(sample.visible);
        assert_eq!(sample.position, moving.position);
        replay.reset()?;
    }
    let ordinary = load()?;
    assert!(ordinary.recording_disabled_reason().is_none());
    let summary = ordinary.run_headless(1)?;
    assert!(summary.story.is_none());
    assert_eq!(summary.ghost_status, "loaded local best ghost");
    Ok(())
}
