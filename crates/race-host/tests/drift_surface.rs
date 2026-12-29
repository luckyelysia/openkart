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
fn slip_grip_changes_one_outer_frame_after_the_wheels_cross_the_boundary() -> Result<(), String> {
    use openkart_race_host::RaceMode;

    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data pack")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for (mode, policy, expected) in [
        (RaceMode::TimeAttack, 1., [0., 2., 2., 0.]),
        // Keep the existing substep policy in the separate infinite-boost mode.
        (RaceMode::InfiniteBoost, 0., [2., 2., 0., 0.]),
    ] {
        let mut options = RaceOptions::new(1);
        options.mode = mode;
        let mut race = PreparedRace::load(
            data.as_ref(),
            "factory_I07",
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

        // Resolve a flat slip triangle through the live collision and road tables.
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
        let mut contact = None;
        for triangle in 0..count {
            let offset = road_offset(triangle as usize);
            if roads[offset] != 9. {
                continue;
            }
            assert_eq!(roads[offset + 11], policy);
            let tri = read(0, 0, triangle * 12, 12);
            if tri[10] > 0.99 {
                contact = Some(std::array::from_fn(|i| {
                    (tri[i] + tri[i + 3] + tri[i + 6]) / 3.
                }));
                break;
            }
        }
        let slip = contact.ok_or("missing flat slip surface")?;
        let mut observed = Vec::new();
        for (now, position, kind) in [
            (3220., Some(slip), 9.),
            (3240., None, 9.),
            (3260., Some(grid), 0.),
            (3280., None, 0.),
        ] {
            if let Some(position) = position {
                session
                    .engine
                    .simulation_write(session.session, 1, 0, 0, 0, &position)
                    .unwrap();
            }
            let frame = session.advance(now, &[])?;
            assert!(frame.wheel_contact && !frame.reset_kart_action);
            let primary = session
                .engine
                .simulation_read(session.session, 2, 0, 0, 16, 1)
                .unwrap()[0];
            assert!(primary >= 0. && primary < f64::from(count));
            assert_eq!(roads[road_offset(primary as usize)], kind);
            observed.push(
                session
                    .engine
                    .simulation_read(session.session, 1, 0, 0, 294, 1)
                    .unwrap()[0],
            );
        }
        assert_eq!(observed, expected, "{mode:?}");
        session.try_end()?;
    }
    Ok(())
}
