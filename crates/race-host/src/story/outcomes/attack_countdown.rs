use super::*;
use crate::{session::Action, InputEdge};

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_attack_discards_countdown_presses() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    for id in ["chapter_tomb:15:0", "chapter_fengshen2:12:0"] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for launch_boost in [false, true] {
            if launch_boost {
                m.restart()?;
                session.restart(0.)?;
            }
            let mut held = Action::default();
            let mut edges = [InputEdge::default(); 8];
            let mut tried_swap = false;
            for tick in 0..=500 {
                if launch_boost && tick == 187 {
                    session.cancel_inputs();
                }
                let ready = session.last.item_booster_ready && tick > 211;
                let next = Action {
                    forward: tick >= if launch_boost { 189 } else { 210 },
                    boost: tick == 185 || tick == 194 || (ready && tried_swap),
                    swap: ready && !tried_swap,
                    ..Default::default()
                };
                session.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
                held = next;
                if tick == 187 {
                    assert!(session.last.elapsed_ms <= 0.);
                }
                if tick == 188 {
                    assert!(session.last.elapsed_ms > 0.);
                    session.last.position = m.items.as_ref().unwrap().bank.rules.cubes[0];
                }
                post_step(Some(m), &mut session)?;
                if tick == 194 {
                    assert_eq!(session.last.booster_state, u32::from(launch_boost));
                    assert!(!session.last.item_booster_ready);
                }
                if tick >= 188 {
                    let stats = m.report.items.as_ref().unwrap();
                    assert_eq!(stats.collected, 1);
                    if ready && tried_swap {
                        assert_eq!((stats.used, stats.ammo), (1, 0));
                        session.advance(f64::from((tick + 1) * TICK_MS), &[])?;
                        post_step(Some(m), &mut session)?;
                        assert_eq!(session.last.booster_state, 3);
                        break;
                    }
                    assert_eq!((stats.used, stats.ammo), (0, 1), "{id} tick {tick}");
                    tried_swap |= next.swap;
                }
            }
            assert_eq!(m.report.items.as_ref().unwrap().used, 1, "{id}");
        }
        session.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_ai_swap_never_launches_or_releases_an_item() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    for id in [
        "chapter_camelot:9:0",
        "chapter_penguin:12:0",
        "chapter3:5:0",
        "mecha_3:2:0",
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for retry in [false, true] {
            if retry {
                m.restart()?;
                s.restart(0.)?;
            }
            let mut held = Action::default();
            let mut edges = [InputEdge::default(); 8];
            let mut inventory = vec![];
            for tick in 0..=232 {
                let next = Action {
                    // Exercise fleet creation and a held key across GO and
                    // both pickups. Neither edge may use the first pickup.
                    boost: tick == 0 || (185..220).contains(&tick) || (228..232).contains(&tick),
                    // Release S first, then reverse the order after retry.
                    swap: (224..226).contains(&tick) || tick == 229 || (retry && tick > 229),
                    ..Default::default()
                };
                s.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
                held = next;
                if tick == 211 || tick == 213 {
                    s.last.position =
                        m.items.as_ref().unwrap().bank.rules.cubes[usize::from(tick == 213)];
                }
                post_step(Some(m), &mut s)?;
                let stats = m.report.items.as_ref().unwrap();
                if tick == 223 {
                    inventory = stats.inventory.clone();
                    assert_eq!(inventory.len(), 2, "{id}");
                }
                if (224..228).contains(&tick) {
                    assert_eq!(stats.inventory, inventory, "{id} tick {tick}");
                    assert_eq!(stats.used, 0);
                    assert_eq!(m.items.as_ref().unwrap().bank.media.view.aim(0), None);
                }
                if (228..232).contains(&tick) && inventory[0] == "rocket" {
                    assert_eq!(stats.used, 0);
                    assert!(m.items.as_ref().unwrap().bank.media.view.aim(0).is_some());
                }
            }
            let stats = m.report.items.as_ref().unwrap();
            assert_eq!(stats.used, 1, "{id}");
            assert_eq!(stats.inventory, inventory[1..]);
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_ctrl_can_arm_a_manual_dual_burst_with_an_empty_slot() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission("chapter_fengshen2:12:0")?;
    // Substitute the manual X kart so automatic activation cannot mask a lost edge.
    mission.kart = Some(1097);
    let mut race = assemble(pack, &catalog, mission)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    for use_key in [false, true] {
        if use_key {
            m.restart()?;
            s.restart(0.)?;
        }
        let mut held = Action::default();
        let mut edges = [InputEdge::default(); 8];
        let mut attempted = false;
        let mut armed = false;
        let mut burst = false;
        let mut states = std::collections::BTreeSet::new();
        for tick in 0..=680 {
            let tap = !attempted && matches!(s.last.dashboard.dual_booster_state, Some(7 | 8));
            attempted |= tap;
            let next = Action {
                forward: tick > 188,
                boost: tick == 370 || tap && use_key,
                swap: tap && !use_key,
                ..Default::default()
            };
            s.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
            held = next;
            if tick == 369 {
                s.last.position = m.items.as_ref().unwrap().bank.rules.cubes[0];
            }
            post_step(Some(m), &mut s)?;
            if tick >= 370 {
                let stats = m.report.items.as_ref().unwrap();
                assert_eq!((stats.used, stats.ammo), (1, 0));
                let dual = s.last.dashboard.dual_booster_state;
                states.insert((s.last.booster_state, dual));
                armed |= dual == Some(6);
                burst |= s.last.booster_state == 10;
                if burst || tick > 371 && s.last.booster_state == 0 {
                    break;
                }
            }
        }
        assert!(attempted, "{states:?}");
        assert_eq!((armed, burst), (use_key, use_key), "{states:?}");
    }
    s.try_end()
}
