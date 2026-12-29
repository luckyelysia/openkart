use openkart_race_host::{action, InputEdge, PreparedRace, RaceOptions, Region};

#[derive(Clone, Copy)]
enum Steering {
    Held,
    Repressed,
    Neutral,
}

fn edge(action: u32, down: bool) -> InputEdge {
    InputEdge { action, down }
}

fn trace(race: &mut PreparedRace, steering: Steering) -> Result<Vec<[f64; 3]>, String> {
    let mut session = race.session()?;
    session.begin()?;
    let mut path = vec![];
    let mut lateral_after_release = None;
    for tick in 1..=317 {
        let mut edges = match tick {
            2 => vec![edge(action::FORWARD, true)],
            270 => vec![edge(action::RIGHT, true), edge(action::DRIFT, true)],
            282 => vec![edge(action::DRIFT, false), edge(action::LEFT, true)],
            300 => vec![edge(action::LEFT, false)],
            306 if !matches!(steering, Steering::Neutral) => vec![edge(action::RIGHT, false)],
            _ => vec![],
        };
        if tick == 282 && !matches!(steering, Steering::Held) {
            edges.insert(1, edge(action::RIGHT, false));
        }
        if tick == 300 && matches!(steering, Steering::Repressed) {
            edges.push(edge(action::RIGHT, true));
        }
        let frame = session.advance(f64::from(tick) * 20., &edges)?;
        if tick >= 269 {
            assert!(frame.wheel_contact && !frame.reset_kart_action);
            path.push(frame.velocity);
            let lat = frame
                .right
                .iter()
                .zip(frame.velocity)
                .map(|(x, y)| x * y)
                .sum::<f64>();
            let kart = &session.driver_frames()?[0];
            assert_eq!(kart.crashes, 0);
            match tick {
                269 => assert!(!kart.drifting),
                293 => {
                    // Releasing drift does not immediately restore grip.
                    assert!(kart.drifting);
                    lateral_after_release = Some(lat.abs());
                }
                317 => {
                    assert!(!kart.drifting);
                    if matches!(steering, Steering::Neutral) {
                        assert!(lat.abs() < lateral_after_release.unwrap());
                    }
                }
                _ => {}
            }
        }
    }
    session.try_end()?;
    Ok(path)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated OPENKART_GHOST_DIR"]
fn countersteer_release_restores_held_direction_during_grip_recovery() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data pack")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut race = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "whiteKnightXUN",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let held = trace(&mut race, Steering::Held)?;
    let explicit = trace(&mut race, Steering::Repressed)?;
    let neutral = trace(&mut race, Steering::Neutral)?;
    assert_eq!(held, explicit);
    // The three runs differ only after releasing left at tick 300.
    assert_eq!(held[..300 - 269], neutral[..300 - 269]);
    assert_ne!(held[306 - 269], neutral[306 - 269]);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated OPENKART_GHOST_DIR"]
fn grip_and_jump_follow_the_previous_wheel_contact() -> Result<(), String> {
    use openkart_race_host::RaceMode;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data pack")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let run = |track: &str, kind: f64, mode: RaceMode| -> Result<([f64; 4], [f64; 4]), String> {
        let mut options = RaceOptions::new(1);
        options.mode = mode;
        let mut race = PreparedRace::load(
            data.as_ref(),
            track,
            "whiteKnightXUN",
            "bazzi",
            options,
            Region::Cn,
        )?;
        let mut session = race.session()?;
        session.begin()?;
        for now in (0..=3200).step_by(20) {
            session.advance(now as f64, &[])?;
        }
        assert_eq!(session.last.phase, 2);
        let grid = session.last.position;

        let standard = session
            .engine
            .simulation_read(session.session, 1, 0, 0, 72, 2)
            .unwrap();
        let (special, kinds) = surface_center(&mut session, kind, mode == RaceMode::TimeAttack)?;
        let mut grip = [0.; 4];
        let mut speed = [0.; 4];
        let throttle = [InputEdge {
            action: action::FORWARD,
            down: true,
        }];
        for (i, position) in [Some(special), None, Some(grid), None]
            .into_iter()
            .enumerate()
        {
            if let Some(position) = position {
                session
                    .engine
                    .simulation_write(session.session, 1, 0, 0, 0, &position)
                    .unwrap();
            }
            let frame =
                session.advance(3220. + i as f64 * 20., if i == 0 { &throttle } else { &[] })?;
            assert!(frame.wheel_contact && !frame.reset_kart_action);
            speed[i] = frame.speed_kmh;
            let primary = session
                .engine
                .simulation_read(session.session, 2, 0, 0, 16, 1)
                .unwrap()[0];
            assert!(primary >= 0. && primary < kinds.len() as f64);
            assert_eq!(kinds[primary as usize], if i < 2 { kind } else { 0. });
            grip[i] = session
                .engine
                .simulation_read(session.session, 1, 0, 0, 294, 1)
                .unwrap()[0];
            // Jump acceleration and drag overrides must not leak beyond the frame.
            assert_eq!(
                session
                    .engine
                    .simulation_read(session.session, 1, 0, 0, 72, 2)
                    .unwrap(),
                standard
            );
        }
        session.try_end()?;
        Ok((grip, speed))
    };

    let (slip, _) = run("factory_I07", 9., RaceMode::TimeAttack)?;
    let (control, _) = run("factory_I07", 9., RaceMode::InfiniteBoost)?;
    assert_eq!(slip, [0., 2., 2., 0.]);
    assert_eq!(control, [2., 2., 0., 0.]);

    let (_, jump) = run("village_I01", 13., RaceMode::TimeAttack)?;
    let (_, control) = run("village_I01", 13., RaceMode::InfiniteBoost)?;
    assert_eq!(jump[0], control[0]);
    assert!(jump[1] > control[1]);
    Ok(())
}

fn surface_center(
    session: &mut openkart_race_host::HeadlessSession,
    kind: f64,
    frame_grip: bool,
) -> Result<([f64; 3], Vec<f64>), String> {
    // Resolve a driveable triangle through the live collision and road tables.
    let mut read = |domain, kind, offset, count| {
        session
            .engine
            .simulation_read(session.session, domain, kind, 0, offset, count)
            .unwrap()
    };

    let count = read(2, 0, 40, 1)[0] as u32;
    let descriptors = read(2, 1, 0, count * 4);
    let last = descriptors.iter().step_by(4).copied().fold(0., f64::max) as u32;
    let roads = read(2, 2, 0, (last + 1) * 12);
    let road_offset = |triangle: usize| descriptors[triangle * 4] as usize * 12;
    let kinds = (0..count as usize).map(|t| roads[road_offset(t)]).collect();
    for triangle in 0..count {
        let offset = road_offset(triangle as usize);
        if roads[offset] != kind {
            continue;
        }
        assert_eq!(roads[offset + 11], f64::from(frame_grip));
        let tri = session
            .engine
            .simulation_read(session.session, 0, 0, 0, triangle * 12, 12)
            .unwrap();
        if tri[10] > 0.9 {
            return Ok((
                std::array::from_fn(|i| (tri[i] + tri[i + 3] + tri[i + 6]) / 3.),
                kinds,
            ));
        }
    }
    Err("missing driveable surface".into())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn slip_boost_requires_a_fresh_forward_press_and_lateral_speed() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data pack")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut race = PreparedRace::load(
        data.as_ref(),
        "factory_I07",
        "whiteKnightXUN",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    // With forward speed 40, a lateral component of 30 gives the 0.6 threshold.
    for (slip, next_slip, held, side, expected) in [
        (true, true, false, 31., 2),
        (true, true, true, 31., 0),
        (true, true, false, 29., 0),
        (false, false, false, 31., 0),
        (true, true, false, -31., 2),
        // The previous contact controls both the burst and the alignment.
        (true, false, false, 31., 2),
        (false, true, false, 31., 0),
    ] {
        let mut s = race.session()?;
        s.begin()?;
        for now in (0..=3200).step_by(20) {
            s.advance(now as f64, &[])?;
        }
        let grid = s.last.position;
        let (pos, kinds) = surface_center(&mut s, 9., true)?;
        if slip {
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, &pos)
                .unwrap();
        }
        let press = [edge(action::FORWARD, true)];
        let frame = s.advance(3220., if held { &press } else { &[] })?;
        let velocity: [f64; 3] =
            std::array::from_fn(|i| frame.forward[i] * 40. + frame.right[i] * side);
        if slip != next_slip {
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, if next_slip { &pos } else { &grid })
                .unwrap();
        }
        s.engine
            .simulation_write(s.session, 1, 0, 0, 3, &velocity)
            .unwrap();
        let frame = s.advance(3240., if held { &[] } else { &press })?;
        let state = frame.booster_state;
        assert!(frame.wheel_contact && !frame.reset_kart_action);
        let lateral = frame
            .velocity
            .iter()
            .zip(frame.right)
            .map(|(v, r)| v * r)
            .sum::<f64>()
            .abs();
        let timer = s.engine.simulation_read(s.session, 1, 0, 0, 65, 1).unwrap()[0];
        let grip = s
            .engine
            .simulation_read(s.session, 1, 0, 0, 294, 1)
            .unwrap()[0];
        let primary = s.engine.simulation_read(s.session, 2, 0, 0, 16, 1).unwrap()[0];
        assert!(primary >= 0.);
        assert_eq!(kinds[primary as usize], if next_slip { 9. } else { 0. });
        assert_eq!(grip, if slip { 2. } else { 0. });
        assert_eq!(state, expected, "slip={slip}, held={held}, side={side}");
        if expected == 2 {
            assert!((0.48..=0.5).contains(&timer));
            // A successful press also realigns velocity once before this frame ends.
            assert!(lateral < side.abs() * 0.65, "{lateral}");
        } else {
            assert_eq!(timer, 0.);
            assert!(lateral > side.abs() * 0.65, "{lateral}");
        }
        s.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn motorcycle_lean_changes_the_slip_boost_threshold() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data pack")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut race = PreparedRace::load(
        data.as_ref(),
        "factory_I07",
        "protoBikeV1",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )?;
    // The upright bike needs more sideways speed than the four-wheeler.
    // A sustained drift raises that threshold in either steering direction.
    for (turn, side, expected) in [
        (None, 31., 0),
        (None, 40., 2),
        (Some(action::LEFT), 40., 0),
        (Some(action::RIGHT), 40., 0),
        (Some(action::LEFT), 55., 2),
        (Some(action::RIGHT), 55., 2),
    ] {
        let mut s = race.session()?;
        s.begin()?;
        for now in (0..=3200).step_by(20) {
            s.advance(now as f64, &[])?;
        }
        let (pos, _) = surface_center(&mut s, 9., true)?;
        for step in 1..=6 {
            // Set only the approach and test velocities; steering produces the lean.
            if step == 1 || step == 6 {
                let velocity: [f64; 3] = std::array::from_fn(|i| {
                    s.last.forward[i] * 40. + s.last.right[i] * if step == 6 { side } else { 0. }
                });
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &pos)
                    .unwrap();
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 3, &velocity)
                    .unwrap();
            }
            let keys = match (step, turn) {
                (2, Some(key)) => vec![edge(key, true), edge(action::DRIFT, true)],
                (6, _) => vec![edge(action::FORWARD, true)],
                _ => vec![],
            };
            let f = s.advance(3200. + step as f64 * 20., &keys)?;
            let state = f.booster_state;
            assert!(f.wheel_contact && !f.reset_kart_action);
            assert_eq!(
                state,
                if step == 6 { expected } else { 0 },
                "{turn:?} {side} step {step}"
            );
            let mut read = |i| s.engine.simulation_read(s.session, 1, 0, 0, i, 1).unwrap()[0];
            if step == 5 {
                assert_eq!(read(281), 1.);
                assert_eq!(read(294), 2.);
                let lean = read(57);
                match turn {
                    Some(action::LEFT) => assert!(lean > 0.07),
                    Some(action::RIGHT) => assert!(lean < -0.07),
                    _ => assert_eq!(lean, 0.),
                }
                assert!((read(224) + 3. * lean).abs() < 1e-6);
            } else if step == 6 {
                assert_eq!(read(294), 2.);
                assert_eq!(read(65) > 0., expected == 2);
            }
        }
        s.try_end()?;
    }
    Ok(())
}
