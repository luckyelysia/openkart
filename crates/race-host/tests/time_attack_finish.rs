use openkart_race_host::host::{action, InputEdge};
use openkart_race_host::{Race, RaceMode, RaceOptions, RacePack, Records, Region, SpeedGrade};
use std::path::PathBuf;

fn race_session(mode: RaceMode, laps: u32) -> openkart_race_host::HeadlessSession {
    session_with_records(mode, laps, Records::Disabled)
}

fn session_with_records(
    mode: RaceMode,
    laps: u32,
    records: Records,
) -> openkart_race_host::HeadlessSession {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut opts = RaceOptions::new(laps);
    opts.mode = mode;
    if records != Records::Disabled {
        opts.ghost = openkart_race_host::GhostMode::Best;
    }
    opts.speed = SpeedGrade::Standard;
    let ids = ["village_R01", "dragonSaberX", "bazzi"];
    let (pack, _) =
        RacePack::discover_for_race(&data, Region::Auto, Some(ids), &mut |_| {}).unwrap();
    let [track, kart, rider] = ids;
    let race = Race::load_from_pack(
        pack.with_records(records),
        track,
        kart,
        rider,
        opts,
        None,
        None,
        &mut |_| {},
    )
    .unwrap();
    race.into_headless_session().unwrap()
}

fn cross_start_line(session: &mut openkart_race_host::HeadlessSession) -> (i32, u32) {
    // Headless races skip the introduction, keeping the three-second grid countdown.
    session
        .advance(
            0.,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )
        .unwrap();
    for now in (20..=3000).step_by(20) {
        let frame = session.advance(now as f64, &[]).unwrap();
        match now {
            980 => assert_eq!(frame.countdown_step, 2),
            1000 => assert_eq!(frame.countdown_step, 3),
            2000 => assert_eq!(frame.countdown_step, 4),
            2980 => assert_eq!(frame.phase, 1),
            3000 => assert_eq!((frame.phase, frame.elapsed_ms), (2, 0.)),
            _ => {}
        }
    }
    let grid = session.last.section;
    assert_eq!(session.last.route_lap, 0);
    let mut now = 3000;
    while now < 6000 && session.last.route_lap == 0 {
        now += 20;
        session.advance(now as f64, &[]).unwrap();
    }
    assert_ne!(session.last.section, grid);
    assert_eq!(session.last.route_lap, 1);
    assert!(!session.last.finished);
    (now, grid)
}

fn next_gate(
    session: &mut openkart_race_host::HeadlessSession,
    old: u32,
) -> (u32, [f64; 3], [f64; 3]) {
    let mut read = |kind, offset, count| {
        session
            .engine
            .simulation_read(session.session, 3, kind, 0, offset, count)
            .unwrap()
    };
    let section = read(0, old * 8, 8);
    assert!(section[4] > 0.);
    let edge = read(3, section[3] as u32 * 2, 2);
    let gate = read(2, edge[1] as u32 * 22, 22);
    let mut center = [0.; 3];
    for i in 0..3 {
        center[i] = (gate[i] + gate[i + 3] + gate[i + 6]) / 3.;
    }
    (edge[0] as u32, center, gate[18..21].try_into().unwrap())
}

fn gate_pose(center: [f64; 3], normal: [f64; 3], side: f64) -> [f64; 9] {
    let mut coords = [0.; 9];
    for i in 0..3 {
        coords[i] = center[i] + side * normal[i];
    }
    coords
}

// Follow the first outgoing edge of each section. Place the kart just
// beyond the gate, without changing the route, timer or lap counter.
fn cross_lap(session: &mut openkart_race_host::HeadlessSession, now: i32, step: i32) -> i32 {
    let start = session.last.section;
    drive_to_section(session, now, step, start)
}

fn drive_to_section(
    session: &mut openkart_race_host::HeadlessSession,
    mut now: i32,
    step: i32,
    target: u32,
) -> i32 {
    let start = session.last.section;
    let initial = session.last.route_lap;
    let cue = session.last.lap_action;
    let mut visited = std::collections::HashSet::new();
    loop {
        let old = session.last.section;
        assert!(visited.insert(old), "route loop before completing a lap");
        let (next, center, normal) = next_gate(session, old);
        let coords = gate_pose(center, normal, 0.5);
        session
            .engine
            .simulation_write(session.session, 1, 0, 0, 0, &coords)
            .unwrap();
        now += step;
        let frame = session.advance(now as f64, &[]).unwrap();
        assert_eq!(
            frame.section, next,
            "section {old}, target {:?}, actual {:?}",
            coords, frame.position
        );

        if frame.section == target {
            assert_eq!(frame.route_lap, initial + i32::from(target == start));
            return now;
        }
        assert_eq!(frame.route_lap, initial);
        assert!(!frame.finished);
        assert_eq!(frame.lap_action, cue);
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn time_attack_freezes_the_clock_then_restarts_on_a_fresh_grid() {
    let mut session = race_session(RaceMode::TimeAttack, 1);
    let (first, _) = cross_start_line(&mut session);
    let at = cross_lap(&mut session, first, 20);
    assert!(session.last.finished);
    assert_eq!(session.last.best_lap_ms, (at - first) as f64);
    let crossing = &session.last;
    let elapsed = (at - 3000) as f64;
    assert_eq!(crossing.route_lap, 2);
    assert_eq!(crossing.finish_outcome.unwrap().rider_motion(), 12);
    assert_eq!(crossing.elapsed_ms, elapsed);
    let crossing_position = crossing.position;
    for offset in (20..=8000).step_by(20) {
        let frame = session.advance((at + offset) as f64, &[]).unwrap();
        if offset == 200 {
            assert_ne!(frame.position, crossing_position);
        }
        assert_eq!(frame.elapsed_ms, elapsed);
        assert_eq!(frame.phase, if offset <= 3000 { 3 } else { 4 });
        assert_eq!(
            frame.results.map(|r| r.finish_ms),
            (offset > 3000).then_some(elapsed)
        );
        assert!(!frame.results_complete);
    }
    assert!(
        session
            .advance((at + 8020) as f64, &[])
            .unwrap()
            .results_complete
    );

    session.restart((at + 8040) as f64).unwrap();
    let grid = session.advance((at + 8060) as f64, &[]).unwrap();
    assert_eq!((grid.phase, grid.elapsed_ms), (1, 0.));
    assert!(!grid.finished && !grid.results_complete && grid.results.is_none());
    for now in (at + 8080..=at + 12060).step_by(20) {
        session.advance(now as f64, &[]).unwrap();
    }
    assert_eq!((session.last.phase, session.last.elapsed_ms), (2, 1000.));
    assert!(!session.last.finished);
    session.try_end().unwrap();
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ordinary_races_reset_only_below_the_height_boundary() {
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        height_boundary(mode);
    }
}

fn height_boundary(mode: RaceMode) {
    let mut session = race_session(mode, 1);
    for now in (0..=3200).step_by(20) {
        session.advance(now as f64, &[]).unwrap();
    }
    assert_eq!(session.last.phase, 2);
    for height in [-4.99, -5., -5.01] {
        // Reuse the current timestamp so gravity cannot move the boundary sample.
        session
            .engine
            .simulation_write(session.session, 1, 0, 0, 1, &[height])
            .unwrap();
        // Seed nonzero linear and angular motion to distinguish a pose
        // correction from a reset that leaves momentum behind.
        session
            .engine
            .simulation_write(session.session, 1, 0, 0, 3, &[1., 2., 3., 0.25, 0.5, 0.75])
            .unwrap();
        let frame = session.advance(3200., &[]).unwrap();
        assert_eq!(
            frame.reset_kart_action,
            height < -5.,
            "{mode:?} height {height}, actual position {:?}",
            frame.position
        );
        if height < -5. {
            assert_eq!(frame.position[1], 0.);
            assert_eq!(frame.velocity, [0.; 3]);
            assert_eq!(
                session
                    .engine
                    .simulation_read(session.session, 1, 0, 0, 6, 3)
                    .unwrap(),
                [0.; 3]
            );
        } else {
            assert_eq!(frame.velocity, [1., 2., 3.]);
        }
    }
    session.try_end().unwrap();
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn time_attack_keeps_the_wrong_way_warning_without_forcing_a_reset() {
    wrong_way_run(RaceMode::TimeAttack, None);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn speed_grids_reset_only_after_five_seconds_of_warning() {
    for mode in [RaceMode::SpeedSolo, RaceMode::SpeedTeam] {
        wrong_way_run(mode, Some(9260));
    }
}

fn wrong_way_run(mode: RaceMode, reset_at: Option<i32>) {
    let mut session = race_session(mode, 1);
    check_reverse(&mut session, reset_at, true);
    session.try_end().unwrap();
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn wrong_way_disabled_survives_retry_and_differs_from_hidden_warning() {
    let mut session = race_session(RaceMode::SpeedSolo, 1);
    for (enabled, reset) in [(false, None), (true, Some(9260))] {
        session
            .engine
            .configure_wrong_way(session.session, session.race, enabled, false, true)
            .unwrap();
        check_reverse(&mut session, reset, false);
        session.restart(0.).unwrap();
        check_reverse(&mut session, reset, false);
        session.restart(0.).unwrap();
    }
    session.try_end().unwrap();
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn wrong_way_warning_and_penalty_are_independent_through_retry() {
    let mut session = race_session(RaceMode::SpeedSolo, 1);
    for (visible, penalize) in [(true, false), (false, false), (false, true), (true, true)] {
        session
            .engine
            .configure_wrong_way(session.session, session.race, true, visible, penalize)
            .unwrap();
        for _ in 0..2 {
            check_reverse(&mut session, penalize.then_some(9260), visible);
            session.restart(0.).unwrap();
        }
    }
    session.try_end().unwrap();
}

fn check_reverse(
    session: &mut openkart_race_host::HeadlessSession,
    reset_at: Option<i32>,
    visible: bool,
) {
    for now in (0..=3200).step_by(20) {
        session.advance(now as f64, &[]).unwrap();
    }
    let grid = session.last.clone();
    let reverse = grid.forward.map(|v| -v);
    let mut warning = None;
    for now in (3220..=9420).step_by(20) {
        // Keep the approach on this straight so wall contacts cannot force a reset.
        let mut pose = Vec::new();
        pose.extend(grid.position);
        pose.extend(reverse.map(|v| v * 8.));
        pose.extend([0.; 3]);
        pose.extend(grid.right.map(|v| -v));
        pose.extend(reverse);
        pose.extend(grid.up);
        session
            .engine
            .simulation_write(session.session, 1, 0, 0, 0, &pose)
            .unwrap();
        let frame = session.advance(now as f64, &[]).unwrap();
        if reset_at == Some(now) {
            assert!(frame.reset_kart_action, "missing reset at {now}");
            assert!(frame.wrong_way_since.is_none());
            break;
        }
        assert!(
            !frame.reset_kart_action,
            "reset at {now}, first warning at {warning:?}"
        );
        if !visible || now <= 4220 {
            assert!(frame.wrong_way_since.is_none());
        } else {
            let since = frame.wrong_way_since.expect("missing wrong-way warning");
            assert_eq!(*warning.get_or_insert(since), since);
        }
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn returning_through_the_same_gate_does_not_credit_a_second_lap() {
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        let mut session = race_session(mode, 2);
        let (first, grid) = cross_start_line(&mut session);
        let mut now = first;
        let start = session.last.section;
        let dir = session.last.forward;
        for (sign, section, raw_lap) in [(-1., grid, 0), (1., start, 1)] {
            now += 20;
            session
                .engine
                .simulation_write(session.session, 1, 0, 0, 3, &dir.map(|v| sign * 10. * v))
                .unwrap();
            let frame = session.advance(now as f64, &[]).unwrap();
            assert_eq!((frame.section, frame.route_lap), (section, raw_lap));
            assert_eq!((frame.lap, frame.best_lap_ms), (1, 0.));
            assert_eq!(frame.elapsed_ms, (now - 3000) as f64);
            assert!(frame.lap_action.is_none() && !frame.finished);
        }
        now = cross_lap(&mut session, now, 20);
        assert!(!session.last.finished);
        assert_eq!(session.last.lap_action.map(|a| a.0), Some("finallap"));
        let first_lap = (now - first) as f64;
        assert_eq!(session.last.best_lap_ms, first_lap);
        let end = cross_lap(&mut session, now, 40);
        assert!(session.last.finished);
        assert_eq!(session.last.elapsed_ms, (end - 3000) as f64);
        assert_eq!(session.last.best_lap_ms, first_lap);
        session.try_end().unwrap();
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn accepted_reset_uses_the_selected_pose_only_at_relocation() {
    use openkart_race_host::host::RaceEngine;
    use openkart_simulation::race_driver::ResetTarget;

    for (grid, restart_route) in [(true, false), (true, true), (false, false)] {
        let mut session = race_session(RaceMode::TimeAttack, 2);
        let start = session.advance(0., &[]).unwrap().clone();
        let (first, _) = cross_start_line(&mut session);
        let saved = session.last.clone();
        let mut pose = [0.; 9];
        pose[..3].copy_from_slice(&saved.position);
        pose[3..6].copy_from_slice(&saved.forward);
        pose[6..].copy_from_slice(&saved.up);
        let target = if restart_route {
            ResetTarget::RestartRoute
        } else if grid {
            ResetTarget::StartingSlot
        } else {
            ResetTarget::SavedPose(pose)
        };
        let expected = if grid { &start } else { &saved };
        let select = |s: &mut openkart_race_host::HeadlessSession, dest| {
            RaceEngine::set_reset_target(&mut s.engine, s.session, s.race, dest)
        };
        assert!(select(&mut session, target).is_err());
        for now in (first + 20..=first + 400).step_by(20) {
            session.advance(now as f64, &[]).unwrap();
        }
        let edge = |down| InputEdge {
            action: action::RESET,
            down,
        };
        let at = first + 420;
        let frame = session.advance(at as f64, &[edge(true)]).unwrap();
        assert!(frame.reset_kart_action);
        assert_ne!(frame.position, expected.position);
        select(&mut session, target).unwrap();
        assert!(select(&mut session, ResetTarget::SavedPose([f64::NAN; 9])).is_err());
        for dt in (20..=480).step_by(20) {
            let frame = session.advance((at + dt) as f64, &[edge(false)]).unwrap();
            assert_ne!(frame.position, expected.position);
        }
        for dt in (500..=560).step_by(20) {
            session.advance((at + dt) as f64, &[]).unwrap();
        }
        assert_eq!(session.last.position, expected.position);
        assert_eq!(session.last.forward, expected.forward);
        assert_eq!(session.last.up, expected.up);
        assert_eq!(session.last.velocity, [0.; 3]);
        assert_eq!(session.last.section, expected.section);
        assert_eq!(
            session.last.route_lap,
            if restart_route {
                start.route_lap
            } else {
                saved.route_lap
            }
        );
        assert!(select(&mut session, target).is_err());
        session.try_end().unwrap();
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn forward_lookahead_skips_only_one_gate_and_reverse_requires_contact() {
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        let mut s = race_session(mode, 1);
        let (first, _) = cross_start_line(&mut s);
        let mut now = first;
        let start = s.last.section;
        let a = next_gate(&mut s, start);
        let b = next_gate(&mut s, a.0);
        let c = next_gate(&mut s, b.0);
        // Clear the tops of the first two gates, then physically cross the third.
        // Moving back to the second tests one missed gate in isolation.
        for ((_, center, normal), side, height, section) in [
            (a, -0.5, 50., start),
            (c, -0.5, 50., start),
            (c, -0.5, 0., start),
            (c, 0.5, 0., start),
            (b, -0.5, 0., start),
            (b, 0.5, 0., b.0),
            // Skip the second gate backwards. Only direct reverse hits count.
            (b, 0.5, 50., b.0),
            (a, 0.5, 50., b.0),
            (a, 0.5, 0., b.0),
            (a, -0.5, 0., b.0),
            (b, 0.5, 0., b.0),
            (b, -0.5, 0., a.0),
            (a, -0.5, 0., start),
            // The same displacement can intersect three gates in either direction.
            (c, 0.5, 0., c.0),
            (a, -0.5, 0., start),
        ] {
            let mut pose = gate_pose(center, normal, side);
            pose[1] += height;
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, &pose)
                .unwrap();
            now += 20;
            let f = s.advance(now as f64, &[]).unwrap();
            assert_eq!(f.section, section, "{mode:?} at {now}");
            assert_eq!((f.route_lap, f.lap, f.best_lap_ms), (1, 1, 0.));
            assert!(!f.finished && f.lap_action.is_none() && !f.reset_kart_action);
        }
        let end = cross_lap(&mut s, now, 20);
        assert!(s.last.finished);
        assert_eq!(s.last.best_lap_ms, (end - first) as f64);
        s.try_end().unwrap();
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn reversing_a_full_lap_must_not_shorten_the_race() {
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        check_reverse_lap(mode);
    }
}

fn check_reverse_lap(mode: RaceMode) {
    let mut session = race_session(mode, 1);
    let (first, grid) = cross_start_line(&mut session);
    let start = session.last.section;
    let mut section = start;
    let mut path = Vec::new();
    let mut seen = std::collections::HashSet::new();
    loop {
        assert!(seen.insert(section));
        let (next, center, normal) = next_gate(&mut session, section);
        path.push((section, center, normal));
        section = next;
        if section == start {
            break;
        }
    }
    let line = path.last().copied().unwrap();
    assert_eq!(line.0, grid);
    let mut now = first;
    // Reverse through the line, drive a whole lap backwards, and cross it again.
    for (section, center, normal) in path.into_iter().rev().chain([line]) {
        let pose = gate_pose(center, normal, -0.5);
        session
            .engine
            .simulation_write(session.session, 1, 0, 0, 0, &pose)
            .unwrap();
        now += 20;
        let frame = session.advance(now as f64, &[]).unwrap();
        assert_eq!(frame.section, section);
        assert_eq!((frame.lap, frame.best_lap_ms), (1, 0.));
        assert!(!frame.finished && frame.lap_action.is_none() && !frame.reset_kart_action);
    }
    let backwards = session.last.route_lap;
    let pose = gate_pose(line.1, line.2, 0.5);
    session
        .engine
        .simulation_write(session.session, 1, 0, 0, 0, &pose)
        .unwrap();
    now += 20;
    let frame = session.advance(now as f64, &[]).unwrap();
    assert_eq!(frame.section, start);
    let recross = frame.route_lap;
    now = cross_lap(&mut session, now, 20);
    assert!(
        !session.last.finished,
        "{mode:?}: returning to the original lap must not finish the race (reverse {backwards}, recross {recross}, current {})",session.last.route_lap
    );
    assert_eq!((backwards, recross, session.last.route_lap), (-1, 0, 1));
    assert_eq!(session.last.best_lap_ms, 0.);
    now = cross_lap(&mut session, now, 20);
    assert!(session.last.finished);
    assert_eq!(session.last.best_lap_ms, (now - first) as f64);
    session.try_end().unwrap();
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn crossing_the_finish_and_next_gate_together_records_one_finish() {
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        let mut session = race_session(mode, 1);
        let (first, grid) = cross_start_line(&mut session);
        let start = session.last.section;
        let (after, center, normal) = next_gate(&mut session, start);
        let before = drive_to_section(&mut session, first, 20, grid);
        assert!(!session.last.finished);
        let pose = gate_pose(center, normal, 0.5);
        session
            .engine
            .simulation_write(session.session, 1, 0, 0, 0, &pose)
            .unwrap();
        let at = before + 20;
        for now in [at, at, at + 20] {
            let frame = session.advance(now as f64, &[]).unwrap();
            assert_eq!((frame.section, frame.route_lap), (after, 2));
            assert!(frame.finished && frame.lap_action.is_none());
            assert_eq!(frame.elapsed_ms, (at - 3000) as f64);
            assert_eq!(frame.best_lap_ms, (at - first) as f64);
        }
        session.try_end().unwrap();
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn personal_best_ties_misses_retries_and_early_exit() -> Result<(), String> {
    use openkart_race_host::host::ghost::{BestRecorder, CompetitionIdentity};
    use std::cmp::Ordering;
    // Isolate the recorder without changing another test thread's environment.
    const CHILD: &str = "OPENKART_TEST_BEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let temp = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "--ignored",
                "personal_best_ties_misses_retries_and_early_exit",
            ])
            .env(CHILD, "1")
            .env("OPENKART_GHOST_DIR", temp.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(temp.path().read_dir().unwrap().next().is_some());
        return Ok(());
    }
    let load_best = || session_with_records(RaceMode::TimeAttack, 1, Records::ReadWrite(None));
    let opt = RaceOptions::new(1);
    let id = CompetitionIdentity::new(
        "p3553",
        "village_R01",
        SpeedGrade::Standard,
        1,
        RaceMode::TimeAttack,
    )
    .with_driving_rules(opt.era);
    assert!(id.load_best()?.is_none());
    let mut s = load_best();
    let mut rec = BestRecorder::new(id.clone(), "village_R01");
    let obs = s.advance(0., &[])?.clone();
    rec.arm_before_start(&mut s, &obs)?;
    assert!(rec.is_recording());
    let (t, _) = cross_start_line(&mut s);
    cross_lap(&mut s, t, 20);
    let target = s.last.elapsed_ms;
    assert_eq!(s.last.finish_outcome.unwrap().rider_motion(), 12);
    let best = rec.finish_and_save(&mut s)?.ok_or("failed to persist")?;
    assert_eq!(best.best_time_ms, target as i64);
    s.try_end()?;
    assert!(s.advance(0., &[]).is_err());
    let mut s = load_best();
    let mut fastest = target;
    for (step, order, motion) in [
        (20, Ordering::Equal, 13),
        (40, Ordering::Greater, 13),
        (16, Ordering::Less, 12),
    ] {
        let grid = s.advance(0., &[])?.clone();
        rec.arm_before_start(&mut s, &grid)?;
        assert!(rec.is_recording());
        let (t, _) = cross_start_line(&mut s);
        let end = cross_lap(&mut s, t, step);
        let elapsed = s.last.elapsed_ms;
        assert_eq!(elapsed.total_cmp(&target), order);
        assert_eq!(s.last.finish_outcome.unwrap().rider_motion(), motion);
        let stored = rec
            .finish_and_save(&mut s)?
            .ok_or("missing completed recording")?;
        fastest = fastest.min(elapsed);
        assert_eq!(stored.best_time_ms, fastest as i64);
        assert_eq!(id.load_best()?.unwrap().best_time_ms(), fastest as i64);
        for now in (end + 20..=end + 3020).step_by(20) {
            s.advance(now as f64, &[])?;
        }
        let result = s.last.results.unwrap();
        assert_eq!(result.finish_ms, elapsed);
        assert_eq!(result.whole_race_best_ms, elapsed.min(target));
        s.restart(0.)?;
        let f = s.advance(0., &[])?;
        assert_eq!((f.phase, f.route_lap, f.elapsed_ms), (1, 0, 0.));
        assert!(f.finish_outcome.is_none() && f.results.is_none() && !f.finished);
    }
    s.try_end()?;
    assert!(s.restart(0.).is_err());
    let mut s = load_best();
    let grid = s.advance(0., &[])?.clone();
    rec.arm_before_start(&mut s, &grid)?;
    assert!(rec.is_recording());
    let (t, _) = cross_start_line(&mut s);
    s.advance((t + 20) as f64, &[])?;
    rec.cancel(&mut s);
    assert!(!rec.is_recording());
    s.try_end()?;
    assert!(s.advance((t + 40) as f64, &[]).is_err());
    assert_eq!(id.load_best()?.unwrap().best_time_ms(), fastest as i64);
    let mut s = load_best();
    let (t, _) = cross_start_line(&mut s);
    cross_lap(&mut s, t, 16);
    assert_eq!(s.last.elapsed_ms, fastest);
    assert_eq!(s.last.finish_outcome.unwrap().rider_motion(), 13);
    s.try_end()?;
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn rail_recontact_restores_support_without_a_landing_sound() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut race = openkart_race_host::PreparedRace::load(
        &data,
        "god_I02",
        "whiteKnightXUN",
        "bazzi",
        RaceOptions {
            mode: RaceMode::TimeAttack,
            ..RaceOptions::new(1)
        },
        Region::Cn,
    )?;
    let mut session = race.session()?;
    session.begin()?;
    for now in (0..=3200).step_by(20) {
        session.advance(now as f64, &[])?;
    }
    let mut now = 3200;
    // Move only the chassis. The live wheels and route choose support and rail mode.
    fn place(
        session: &mut openkart_race_host::HeadlessSession,
        now: &mut i32,
        p: [f64; 3],
    ) -> Result<(f64, f64, bool), String> {
        let mut pose = [0.; 9];
        pose[..3].copy_from_slice(&p);
        session
            .engine
            .simulation_write(session.session, 1, 0, 0, 0, &pose)
            .unwrap();
        *now += 20;
        session.advance(*now as f64, &[])?;
        let state = session
            .engine
            .simulation_read(session.session, 1, 0, 0, 95, 128)
            .unwrap();
        Ok((
            state[0],
            state[127],
            session
                .audio_frame(1, false, false)
                .landing_strength
                .is_some(),
        ))
    }
    let grid = session.last.position;
    let lifted = |[x, y, z]: [f64; 3]| [x, y + 2., z];
    assert_eq!(
        place(&mut session, &mut now, lifted(grid))?,
        (0., 0., false)
    );
    assert_eq!(place(&mut session, &mut now, grid)?, (0., 1., true));

    // Walk the actual gates to the long rail section, then follow its authored frames.
    for _ in 0..16 {
        let old = session.last.section;
        let (next, center, normal) = next_gate(&mut session, old);
        let pose = gate_pose(center, normal, 0.5);
        place(&mut session, &mut now, pose[..3].try_into().unwrap())?;
        assert_eq!(session.last.section, next);
        if next == 14 {
            break;
        }
    }
    assert_eq!(session.last.section, 14);
    let section = session
        .engine
        .simulation_read(session.session, 3, 0, 0, 14 * 8, 8)
        .unwrap();
    let frames = session
        .engine
        .simulation_read(
            session.session,
            3,
            1,
            0,
            section[1] as u32 * 9,
            section[2] as u32 * 9,
        )
        .unwrap();
    for frame in frames.chunks_exact(9) {
        for _ in 0..2 {
            let (mode, _, _) = place(&mut session, &mut now, frame[..3].try_into().unwrap())?;
            if mode == 2. {
                let on_rail = session.last.position;
                assert_eq!(
                    place(&mut session, &mut now, lifted(on_rail))?,
                    (2., 0., false)
                );
                assert_eq!(place(&mut session, &mut now, on_rail)?, (2., 1., false));
                // Supply forward velocity until the normal rail timers switch mode.
                for _ in 0..100 {
                    let vel = session.last.forward.map(|x| x * 20.);
                    session
                        .engine
                        .simulation_write(session.session, 1, 0, 0, 3, &vel)
                        .unwrap();
                    now += 20;
                    session.advance(now as f64, &[])?;
                    let m = session
                        .engine
                        .simulation_read(session.session, 1, 0, 0, 95, 1)
                        .unwrap()[0];
                    if m == 3. {
                        let p = session.last.position;

                        assert_eq!(place(&mut session, &mut now, lifted(p))?, (3., 0., false));
                        assert_eq!(place(&mut session, &mut now, p)?, (3., 1., false));
                        return session.try_end();
                    }
                }
                return Err("mode 3 not reached".into());
            }
        }
    }
    Err("kart never captured the rail".into())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn low_speed_deadline_wraps_before_the_unsigned_clock_comparison() {
    for mode in [
        RaceMode::ItemSolo,
        RaceMode::ItemTeam,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
        RaceMode::TimeAttack,
    ] {
        let mut s = race_session(mode, 1);
        for (offset, expected) in [(2000, false), (1999, true)] {
            s.restart(0.).unwrap();
            for now in (0..=3200).step_by(20) {
                s.advance(now as f64, &[]).unwrap();
            }
            // Shift only the time origin and previous physics clock. Let the
            // drive input establish the stationary timer on this frame.
            let at = f64::from(u32::MAX - offset);
            s.engine
                .race_lifecycle_command(s.session, s.race, 11, &[1., 13210. - at])
                .unwrap();
            s.engine
                .simulation_write(s.session, 1, 0, 0, 230, &[at - 10.])
                .unwrap();
            let frame = s
                .advance(
                    3210.,
                    &[InputEdge {
                        action: action::FORWARD,
                        down: true,
                    }],
                )
                .unwrap();
            assert_eq!(frame.time_ms, at);
            assert!(frame.speed_kmh <= 3.6);
            assert_eq!(
                frame.reset_kart_action, expected,
                "{mode:?} offset={offset}"
            );
        }
        s.try_end().unwrap();
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn low_speed_expiry_and_fall_share_one_relocation() {
    use openkart_race_host::host::RaceEngine;
    use openkart_simulation::race_driver::ResetTarget;
    for mode in [
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
        RaceMode::TimeAttack,
    ] {
        let mut s = race_session(mode, 1);
        for fall in [false, true] {
            s.restart(0.).unwrap();
            for t in (0..3200).step_by(20) {
                s.advance(f64::from(t), &[]).unwrap();
            }
            let grid = s.last.position;
            for elapsed in (0..=2010).step_by(10) {
                // Hold still under throttle, falling on the first overdue step.
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 3, &[0.; 3])
                    .unwrap();
                if fall && elapsed == 2010 {
                    s.engine
                        .simulation_write(s.session, 1, 0, 0, 1, &[-6.])
                        .unwrap();
                }
                let edge = (elapsed == 0).then_some(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
                let f = s
                    .advance(f64::from(3200 + elapsed), edge.as_slice())
                    .unwrap();
                assert!(f.speed_kmh <= 3.6);
                assert_eq!(
                    f.reset_kart_action,
                    elapsed == 2010,
                    "{mode:?} {fall} {elapsed}"
                );
            }
            assert_eq!(s.last.position[1] == 0., fall);
            RaceEngine::set_reset_target(
                &mut s.engine,
                s.session,
                s.race,
                ResetTarget::StartingSlot,
            )
            .unwrap();
            for t in (5220..=8000).step_by(10) {
                let release = (t == 5220).then_some(InputEdge {
                    action: action::FORWARD,
                    down: false,
                });
                let f = s.advance(f64::from(t), release.as_slice()).unwrap();
                assert!(!f.reset_kart_action, "{mode:?} {fall} {t}");
                if t == 5800 {
                    assert_eq!(f.position, grid);
                }
            }
        }
        s.try_end().unwrap();
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ordinary_time_attack_ignores_the_story_deadline_on_the_same_course() -> Result<(), String> {
    // Same course and lap count as the timed drive. Only the story has a
    // deadline or defers judgment until the next effective clock update.
    let dir = tempfile::tempdir().unwrap();
    for records in [
        Records::Disabled,
        Records::ReadWrite(Some(dir.path().to_path_buf())),
    ] {
        let eligible = records != Records::Disabled;
        let mut s = session_with_records(RaceMode::TimeAttack, 2, records);
        for offset in [-16, 0, 16] {
            if offset != -16 {
                s.restart(0.)?;
            }
            let (start, grid) = cross_start_line(&mut s);
            let mid = cross_lap(&mut s, start, 16);
            let mut now = drive_to_section(&mut s, mid, 16, grid);
            let finish_ms = 136_000 + offset;
            let crossing = 3000 + finish_ms;
            let mut hold = [0.; 6];
            hold[..3].copy_from_slice(&s.last.position);
            while now < crossing - 16 {
                now = (now + 250).min(crossing - 16);
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &hold)
                    .unwrap();
                let f = s.advance(f64::from(now), &[])?;
                assert_eq!(
                    (f.phase, f.route_lap, f.elapsed_ms),
                    (2, 2, f64::from(now - 3000))
                );
                assert!(!f.finished && f.finish_outcome.is_none() && f.results.is_none());
            }
            let (_, center, normal) = next_gate(&mut s, grid);
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, &gate_pose(center, normal, 0.5))
                .unwrap();
            for delta in [0, 0, 16] {
                let f = s.advance(f64::from(crossing + delta), &[])?;
                assert!(f.finished && f.results.is_none());
                assert_eq!(f.route_lap, 3);
                assert_eq!(f.finish_outcome.unwrap().rider_motion(), 12);
                assert_eq!(f.elapsed_ms, f64::from(finish_ms));
                assert_eq!(f.best_lap_ms, f64::from(mid - start));
            }
            for delta in (32..=3024).step_by(16) {
                s.advance(f64::from(crossing + delta), &[])?;
            }
            let result = s.last.results.unwrap();
            assert_eq!(result.finish_ms, f64::from(finish_ms));
            // With no stored best, a restricted session has a finish time but no record.
            assert_eq!(
                result.whole_race_best_ms,
                if eligible { result.finish_ms } else { 0. }
            );
        }
        s.try_end()?;
    }
    Ok(())
}
