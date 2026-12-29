use super::*;
use crate::{action, InputEdge};

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_attack_discards_countdown_presses() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for id in ["chapter_tomb:15:0", "chapter_fengshen2:12:0"] {
        let (pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for cancel in [false, true] {
            if cancel {
                m.restart()?;
                session.restart(0.)?;
            }
            for tick in 0..=190 {
                let press = InputEdge {
                    action: action::BOOST,
                    down: tick != 186,
                };
                let edges = match tick {
                    185 | 186 | 189 => std::slice::from_ref(&press),
                    _ => &[],
                };
                if cancel && tick == 187 {
                    session.cancel_inputs();
                }
                session.advance(f64::from(tick * TICK_MS), edges)?;
                if tick == 187 {
                    assert!(session.last.elapsed_ms <= 0.);
                }
                if tick == 188 {
                    assert!(session.last.elapsed_ms > 0.);
                    session.last.position = m.items.as_ref().unwrap().bank.rules.cubes[0];
                }
                post_step(Some(m), &mut session)?;
                if tick == 188 {
                    let stats = m.report.items.as_ref().unwrap();
                    assert_eq!(stats.collected, 1);
                    assert_eq!((stats.used, stats.ammo), (0, 1), "{id} cancel={cancel}");
                }
            }
            let stats = m.report.items.as_ref().unwrap();
            assert_eq!((stats.used, stats.ammo), (1, 0));
            assert_eq!(session.last.booster_state, 3);
        }
        session.try_end()?;
    }
    Ok(())
}
