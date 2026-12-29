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
