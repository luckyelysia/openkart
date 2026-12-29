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

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated OPENKART_GHOST_DIR"]
fn prototype_dual_boost_uses_the_selected_karts_arm_policy() -> Result<(), String> {
    for (kart, manual_press, dual) in [
        ("protoXA", false, true),
        ("protoXM", false, false),
        ("protoXM", true, true),
    ] {
        check_dual(kart, None, manual_press, dual)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn dual_boost_policy_reaches_both_explicit_prototype_ids_and_a_stock_x_kart() -> Result<(), String>
{
    for (kart, id, manual_press, dual) in [
        ("protoXA", 1096, false, true),
        ("protoXA", 1106, false, true),
        ("dragonSaberX", 1170, false, true),
        ("protoXM", 1097, false, false),
        ("protoXM", 1097, true, true),
    ] {
        check_dual(kart, Some(id), manual_press, dual)?;
    }
    Ok(())
}

fn check_dual(kart: &str, id: Option<u16>, manual_press: bool, dual: bool) -> Result<(), String> {
    use openkart_race_host::SpeedGrade;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut options = RaceOptions::new(1);
    options.speed = SpeedGrade::S4;
    let mut race = PreparedRace::load_with_equipment(
        data.as_ref(),
        "desert_I01",
        kart,
        "bazzi",
        options,
        Region::Cn,
        id.map(|id| openkart_race_host::RaceEquipmentSelection {
            kart_item_id: Some(id),
            ..Default::default()
        }),
    )?;
    let mut s = race.session()?;
    s.begin()?;
    let mut used = None;
    let mut ready = false;
    let mut active = false;
    let mut tapped = false;
    for tick in 1..=800 {
        let mut edges = match tick {
            2 => vec![edge(action::FORWARD, true)],
            270 => vec![edge(action::RIGHT, true), edge(action::DRIFT, true)],
            305 => vec![edge(action::RIGHT, false), edge(action::DRIFT, false)],
            _ => vec![],
        };
        if used.is_none() && s.last.slots[0] == 6. && tick > 305 {
            edges.extend([edge(action::BOOST, true), edge(action::BOOST, false)]);
            used = Some(tick);
        } else if manual_press
            && !tapped
            && matches!(s.last.dashboard.dual_booster_state, Some(7 | 8))
        {
            edges.extend([edge(action::BOOST, true), edge(action::BOOST, false)]);
            tapped = true;
        }
        let frame = s.advance(f64::from(tick) * 20., &edges)?;
        if used == Some(tick) {
            assert_eq!(frame.booster_state, 3, "{kart}");
        }
        ready |= matches!(frame.dashboard.dual_booster_state, Some(6..=8));
        active |= frame.booster_state == 10;
        if used.is_some() && frame.booster_state == 0 {
            break;
        }
    }
    assert!(
        used.is_some() && ready,
        "{kart} used={used:?} ready={ready}"
    );
    assert_eq!(tapped, manual_press);
    assert_eq!(active, dual, "{kart} second tap={manual_press}");
    s.try_end()
}
