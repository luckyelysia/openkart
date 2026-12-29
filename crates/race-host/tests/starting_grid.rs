use openkart_race_host::{
    action, InputEdge, Race, RaceMode, RaceOptions, RacePack, Records, Region,
};

fn move_to(
    s: &mut openkart_race_host::HeadlessSession,
    now: &mut i32,
    pose: &[f64; 9],
) -> Result<(), String> {
    s.engine
        .simulation_write(s.session, 1, 0, 0, 0, pose)
        .unwrap();
    *now += 20;
    s.advance(*now as f64, &[])?;
    Ok(())
}

fn gate_pose(gate: &[f64], side: f64) -> [f64; 9] {
    let mut pose = [0.; 9];
    for k in 0..3 {
        pose[k] = (gate[k] + gate[k + 3] + gate[k + 6]) / 3. + gate[k + 18] * side;
    }
    pose
}

#[test]
#[ignore = "requires P3563 data"]
fn separate_finish_gate_counts_only_on_target_lap() -> Result<(), String> {
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        for laps in [1, 2] {
            let track = "sword_R01";
            let ids = [track, "dragonSaberX", "bazzi"];
            let (pack, _) = RacePack::discover_for_race(&data, Region::Cn, Some(ids), &mut |_| {})?;
            let mut s = Race::load_from_pack(
                pack.with_records(Records::Disabled),
                track,
                ids[1],
                ids[2],
                RaceOptions {
                    mode,
                    ..RaceOptions::new(laps)
                },
                None,
                None,
                &mut |_| {},
            )?
            .into_headless_session()?;
            s.advance(
                0.,
                &[InputEdge {
                    action: action::FORWARD,
                    down: true,
                }],
            )?;
            let mut now = 0;
            while s.last.route_lap == 0 && now < 6000 {
                now += 20;
                s.advance(now as f64, &[])?;
            }
            let first = s.last.section;
            let laps = laps as i32;
            assert_eq!(s.last.route_lap, 1);
            let mut special = None;
            // Follow the first outgoing edge through the loop and back to the separate finish.
            for _ in 0..128 {
                let old = s.last.section;
                let prev = s.last.route_lap;
                let mut read = |kind, o, n| {
                    s.engine
                        .simulation_read(s.session, 3, kind, 0, o, n)
                        .unwrap()
                };
                let sec = read(0, old * 8, 8);
                assert!(sec[4] > 0.);
                let edge = read(3, sec[3] as u32 * 2, 2);
                let gate = read(2, edge[1] as u32 * 22, 22);

                move_to(&mut s, &mut now, &gate_pose(&gate, -0.5))?;
                assert_eq!((s.last.section, s.last.route_lap), (old, prev));
                let forward = gate_pose(&gate, 0.5);
                move_to(&mut s, &mut now, &forward)?;
                assert_eq!(s.last.section, edge[0] as u32);
                if gate[21] != 0. {
                    assert_ne!(s.last.section, first);
                    assert_eq!(s.last.finished, prev == laps, "{mode:?} target {laps}");
                    if prev == laps {
                        assert_eq!(s.last.route_lap, laps + 1);
                        if laps == 2 {
                            assert_eq!(special, Some(edge[1]));
                        }
                        break;
                    }
                    assert_eq!(s.last.route_lap, 1);
                    assert!(special.replace(edge[1]).is_none());
                    // Reverse and recross this gate before the target lap. Neither crossing changes laps.
                    move_to(&mut s, &mut now, &gate_pose(&gate, -0.5))?;
                    assert_eq!(
                        (s.last.section, s.last.route_lap, s.last.finished),
                        (old, 1, false)
                    );
                    move_to(&mut s, &mut now, &forward)?;
                    assert_eq!(
                        (s.last.section, s.last.route_lap, s.last.finished),
                        (edge[0] as u32, 1, false)
                    );
                    continue;
                }
                assert!(!s.last.finished);
                if s.last.section == first {
                    assert!(special.is_some());
                    assert_eq!((prev, s.last.route_lap), (1, 2));
                } else {
                    assert_eq!(s.last.route_lap, prev);
                }
                // Clear the downward gate laterally before moving to the elevated section.
                // A straight displacement back up through the gate is a reverse crossing.
                if gate[19] < -0.9 {
                    let mut outside = [0.; 9];
                    for k in 0..3 {
                        outside[k] = gate[k] + (gate[k] - gate[k + 3]) + 2. * gate[k + 18];
                    }
                    move_to(&mut s, &mut now, &outside)?;
                    assert_eq!(
                        (s.last.section, s.last.route_lap, s.last.finished),
                        (edge[0] as u32, prev, false)
                    );
                }
            }
            assert!(s.last.finished, "missing separate finish on {track}");
            s.try_end()?;
        }
    }
    Ok(())
}
