#![cfg(feature = "desktop")]

use super::*;
use crate::{action, InputEdge};

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_delivery_retry_resets_the_physics_crash_counter() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P3563_DATA").map_err(|e| e.to_string())?;
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter1:7:0", None)?;
    let mut session = race.start_headless(race.start_slot())?;
    let mission = race.story.as_mut().unwrap();
    assert_eq!(mission.report.collision_limit, Some(2));
    let initial_limit = mission.report.limit_ms;
    let mut first_attempt = None;
    for attempt in 0..2 {
        if attempt > 0 {
            mission.restart()?;
            session.restart(0.)?;
            assert_eq!(mission.report.collisions, 0);
            assert_eq!(mission.report.limit_ms, initial_limit);
        }
        let mut moving = false;
        let mut first_collision = None;
        for tick in 0..2000 {
            let forward = InputEdge {
                action: action::FORWARD,
                down: true,
            };
            let edges = if !moving && session.last.elapsed_ms > 0. {
                moving = true;
                std::slice::from_ref(&forward)
            } else {
                &[]
            };
            session.advance(f64::from(tick * TICK_MS), edges)?;
            mission.update(&mut session)?;
            if mission.report.collisions == 1 {
                assert!(mission.report.passed.is_none());
                first_collision.get_or_insert(session.last.elapsed_ms);
            }
            if mission.report.passed.is_some() {
                break;
            }
        }
        assert_eq!(mission.report.collisions, 2);
        assert_eq!(mission.report.reason, Some("collisionLimit"));
        let times = (first_collision.unwrap(), mission.report.finish_ms.unwrap());
        assert_eq!(*first_attempt.get_or_insert(times), times);
    }
    session.try_end()?;
    Ok(())
}
