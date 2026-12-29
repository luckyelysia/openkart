use openkart_race_host::{
    action, HeadlessSession, InputEdge, PreparedRace, RaceOptions, Region, SpeedGrade,
};

fn edge(action: u32, down: bool) -> InputEdge {
    InputEdge { action, down }
}

fn session() -> Result<HeadlessSession, String> {
    instant_session("whiteKnightXUN", RaceOptions::new(1).speed)
}

fn instant_session(kart: &str, speed: SpeedGrade) -> Result<HeadlessSession, String> {
    let directory = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data pack")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut race = PreparedRace::load(
        directory.as_ref(),
        "village_R01",
        kart,
        "bazzi",
        RaceOptions {
            speed,
            ..RaceOptions::new(1)
        },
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

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn instant_acceleration_rechecks_the_speed_threshold_after_crossing() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for grade in [
        SpeedGrade::S1,
        SpeedGrade::S2,
        SpeedGrade::S3,
        SpeedGrade::S4,
        SpeedGrade::Standard,
    ] {
        let mut trial = instant_session("whiteKnightXUN", grade)?;
        let mut control = instant_session("whiteKnightXUN", grade)?;
        let read = |i| {
            trial
                .engine
                .simulation_read(trial.session, 1, 0, 0, i, 1)
                .unwrap()[0]
        };
        let [factor, bound, length, usable, charge_bound] = [275, 276, 301, 314, 319].map(read);
        assert_eq!(
            [factor, bound, length, usable, charge_bound],
            [f64::from(1.29_f32), 200., 1040., 208., 0.]
        );
        let mut checked = false;
        for step in 1..=900 {
            let now = f64::from(step) * 20.;
            let input = if step == 300 {
                vec![edge(action::FORWARD, true)]
            } else {
                vec![]
            };
            let frame = trial.advance(now, &input)?;
            let reference = control.advance(now, &input)?;
            assert_eq!(frame.speed_kmh, reference.speed_kmh);
            if step <= 300 || !frame.dashboard.exceed.usable {
                continue;
            }
            let before = frame.speed_kmh;
            assert!(!frame.dashboard.exceed.active);
            let mut gaps = [0.; 2];
            let mut speeds = [0.; 2];
            for i in 0..2 {
                let tick = now + 20. * (i + 1) as f64;
                let pressed = trial.advance(tick, &[edge(action::INSTANT_BOOST, i == 0)])?;
                let idle = control.advance(tick, &[])?;
                assert!(pressed.dashboard.exceed.active);
                assert!(!idle.dashboard.exceed.active);
                speeds[i] = pressed.speed_kmh;
                gaps[i] = pressed.speed_kmh - idle.speed_kmh;
            }
            assert!(gaps[0] > 0. && gaps[1] > gaps[0]);
            // S2 naturally crosses the threshold on the press. Compare the
            // extra speed per step against a simultaneous no-press run.
            let second = gaps[1] - gaps[0];
            if grade == SpeedGrade::S2 {
                assert!(before < bound && speeds[0] > bound);
                assert!(second < gaps[0] * 0.5);
            } else {
                assert_eq!(before >= bound, grade == SpeedGrade::S3);
                assert_eq!(before >= bound, speeds[0] >= bound);
                assert!(second > gaps[0] * 0.5);
            }
            checked = true;
            break;
        }
        assert!(
            checked,
            "{grade:?} never reached the instant acceleration threshold"
        );
        trial.try_end()?;
        control.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn zero_length_gauge_meets_display_threshold_but_cannot_fire() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut trial = instant_session("dragonSaberX", SpeedGrade::Standard)?;
    for field in [301, 314] {
        assert_eq!(
            trial
                .engine
                .simulation_read(trial.session, 1, 0, 0, field, 1)
                .unwrap()[0],
            0.
        );
    }
    for step in 1..=303 {
        let input = match step {
            300 => vec![edge(action::FORWARD, true)],
            302 => vec![edge(action::INSTANT_BOOST, true)],
            303 => vec![edge(action::INSTANT_BOOST, false)],
            _ => vec![],
        };
        let frame = trial.advance(f64::from(step) * 20., &input)?;
        if step > 300 {
            assert_eq!(frame.phase, 2);
            assert!(frame.dashboard.exceed.usable);
            assert!(!frame.dashboard.exceed.active);
        }
    }
    trial.try_end()
}
