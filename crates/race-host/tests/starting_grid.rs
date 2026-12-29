use openkart_race_host::{
    action, InputEdge, Race, RaceMode, RaceOptions, RacePack, Records, Region,
};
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
            assert_eq!(s.last.route_lap, 1);
            let mut crossed = false;
            // Follow the first outgoing edge until the authored finish away from the start.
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
                let mut pose = [0.; 9];
                for k in 0..3 {
                    pose[k] = (gate[k] + gate[k + 3] + gate[k + 6]) / 3. + gate[k + 18] * 0.5;
                }
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &pose)
                    .unwrap();
                now += 20;
                let f = s.advance(now as f64, &[])?;
                assert_eq!(f.section, edge[0] as u32);
                assert_eq!(prev, 1);
                if gate[21] != 0. {
                    assert_ne!(f.section, first);
                    assert_eq!(f.finished, laps == 1, "{mode:?} target {laps}");
                    assert_eq!(f.route_lap, if laps == 1 { 2 } else { 1 });
                    crossed = true;
                    break;
                }
                assert!(!f.finished);
            }
            assert!(crossed, "missing separate finish on {track}");
            s.try_end()?;
        }
    }
    Ok(())
}
