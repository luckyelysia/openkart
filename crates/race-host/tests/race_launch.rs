use openkart_race_host::{
    action, host::TimedInputEdge, InputEdge, PreparedRace, RaceMode, RaceOptions, Region,
};

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn scheduled_launch_distinguishes_press_and_release_across_retries() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            Region::Cn,
        )?;
        let mut session = prepared.session()?;
        session.begin()?;
        for down in [true, false] {
            for (at, inside) in [
                (2899, false),
                (2900, true),
                (3000, true),
                (3100, true),
                (3101, false),
            ] {
                session.restart(0.)?;
                // Establish the zero sample, then hold through the countdown
                // when testing release. Never pre-arm a launch.
                for t in (0..at - 10).step_by(20) {
                    let early = (!down && t == 100).then_some(InputEdge {
                        action: action::FORWARD,
                        down: true,
                    });
                    session.advance(f64::from(t), early.as_slice())?;
                }
                assert_eq!(session.last.booster_state, 0);
                // Cross both ends of the window within a frame. The event
                // timestamp, not the later observation, decides eligibility.
                let frame = session.advance_timed(
                    f64::from(at + 10),
                    &[TimedInputEdge {
                        action: action::FORWARD,
                        down,
                        event_at_ms: f64::from(at),
                    }],
                )?;
                let expected = inside && (down || mode == RaceMode::TimeAttack);
                assert_eq!(
                    frame.booster_state,
                    u32::from(expected),
                    "{mode:?} down={down} at={at}"
                );
            }
        }
        session.try_end()?;
    }
    Ok(())
}
