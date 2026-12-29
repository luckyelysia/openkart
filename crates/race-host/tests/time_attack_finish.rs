use openkart_race_host::host::{action, InputEdge};
use openkart_race_host::{Race, RaceMode, RaceOptions, RacePack, Records, Region, SpeedGrade};
use std::path::PathBuf;

fn race_session(mode: RaceMode) -> openkart_race_host::HeadlessSession {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut opts = RaceOptions::new(1);
    opts.mode = mode;
    opts.speed = SpeedGrade::Standard;
    let ids = ["village_R01", "dragonSaberX", "bazzi"];
    let (pack, _) =
        RacePack::discover_for_race(&data, Region::Auto, Some(ids), &mut |_| {}).unwrap();
    let [track, kart, rider] = ids;
    let race = Race::load_from_pack(
        pack.with_records(Records::Disabled),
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

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn time_attack_freezes_the_clock_then_restarts_on_a_fresh_grid() {
    let mut session = race_session(RaceMode::TimeAttack);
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
    // Seed the last lap before the grid's first gate. Keep the actual
    // approach, movement, gate acceptance and finish decision in the engine.
    assert!(!session.last.finished);
    session
        .engine
        .simulation_write(session.session, 3, 6, 0, 1, &[1.])
        .unwrap();
    let mut at = 3000;
    while !session.last.finished {
        at += 20;
        assert!(at <= 7000, "never crossed the gate");
        session.advance(at as f64, &[]).unwrap();
    }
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
    let mut session = race_session(mode);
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
    let mut session = race_session(mode);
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
            assert!(frame.reset_kart_action, "missing reset in {mode:?}");
            assert!(frame.wrong_way_since.is_none());
            break;
        }
        assert!(
            !frame.reset_kart_action,
            "reset at {now}, first warning at {warning:?}"
        );
        if now <= 4220 {
            assert!(frame.wrong_way_since.is_none());
        } else {
            let since = frame.wrong_way_since.expect("missing wrong-way warning");
            assert_eq!(*warning.get_or_insert(since), since);
        }
    }
    session.try_end().unwrap();
}
