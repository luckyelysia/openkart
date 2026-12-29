use openkart_race_host::{action, HeadlessSession, InputEdge, PreparedRace, RaceOptions, Region};

fn edge(action: u32, down: bool) -> InputEdge {
    InputEdge { action, down }
}

fn session() -> Result<HeadlessSession, String> {
    let directory = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data pack")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut race = PreparedRace::load(
        directory.as_ref(),
        "village_R01",
        "whiteKnightXUN",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let mut session = race.session()?;
    session.begin()?;
    Ok(session)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated OPENKART_GHOST_DIR"]
fn instant_press_without_throttle_survives_release_but_not_restart() -> Result<(), String> {
    let mut session = session()?;
    for tick in 1..=900 {
        let now = f64::from(tick) * 20.;
        let edges = match tick {
            300 => vec![edge(action::INSTANT_BOOST, true)],
            301 => vec![
                edge(action::INSTANT_BOOST, false),
                edge(action::FORWARD, true),
            ],
            _ => vec![],
        };
        let frame = session.advance(now, &edges)?;
        if tick == 300 {
            assert_eq!(frame.phase, 2);
            assert_eq!(frame.dashboard.instant_ratio, 0.);
            assert!(!frame.dashboard.exceed.active);
        }
        if tick <= 301 || !frame.dashboard.exceed.usable {
            continue;
        }
        let coast = session.advance(now + 20., &[edge(action::FORWARD, false)])?;
        let before = coast.dashboard.instant_ratio;
        assert!(!coast.dashboard.exceed.active);
        let pressed = session.advance(now + 40., &[edge(action::INSTANT_BOOST, true)])?;
        assert!(pressed.dashboard.exceed.active);
        let released = session.advance(now + 60., &[edge(action::INSTANT_BOOST, false)])?;
        assert!(released.dashboard.exceed.active);
        assert!(released.dashboard.instant_ratio < before);
        let restart = session.restart(now + 80.)?;
        assert!(!restart.dashboard.exceed.active);
        assert_eq!(restart.dashboard.instant_ratio, 0.);
        return session.try_end();
    }
    Err("instant acceleration never charged".into())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated OPENKART_GHOST_DIR"]
fn drift_exit_opens_a_window_consumed_by_the_next_forward_press() -> Result<(), String> {
    let mut session = session()?;
    for tick in 1..=420 {
        let now = f64::from(tick) * 20.;
        let edges = match tick {
            2 => vec![edge(action::FORWARD, true)],
            270 => vec![edge(action::RIGHT, true), edge(action::DRIFT, true)],
            285 => vec![edge(action::RIGHT, false), edge(action::DRIFT, false)],
            _ => vec![],
        };
        let frame = session.advance(now, &edges)?;
        if tick <= 285 {
            assert_ne!(frame.small_boost_ready, Some(true));
            continue;
        }
        if frame.small_boost_ready != Some(true) {
            continue;
        }
        assert!(frame.gauge_ratio > 0.);
        let coast = session.advance(now + 20., &[edge(action::FORWARD, false)])?;
        assert_eq!(coast.small_boost_ready, Some(true));
        let boost = session.advance(now + 40., &[edge(action::FORWARD, true)])?;
        assert_eq!(boost.small_boost_ready, Some(false));
        assert_eq!(boost.booster_state, 2);
        assert!(!boost.dashboard.exceed.active);
        return session.try_end();
    }
    Err("drift did not open the forward boost window".into())
}
