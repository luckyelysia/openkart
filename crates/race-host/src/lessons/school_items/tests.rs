use super::*;

fn field(s: &Session) -> &Field {
    let Simulation::SchoolItems(f) = &s.simulation else {
        panic!("Expected school item field")
    };
    f
}

fn open(step: u8, path: &Path) -> Result<Session, String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    Session::enter(&data, path, Id::School(step), "kart_/baramX", "dao")
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn card_drives() -> Result<(), String> {
    for step in [8, 19] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = open(step, dir.path())?;
        let limit = if step == 8 { 4600 } else { 4500 };
        assert_eq!(s.course().limit_ms, Some(limit));
        assert_eq!(s.roster().entries().len(), 1);
        let swap = step == 8;
        let opening = if swap {
            [13., 5., -1.]
        } else {
            [13., -1., -1.]
        };
        for mode in ["use", "wrong", "empty", "only", "simultaneous"] {
            s.retry()?;
            assert_eq!(s.observe(DRIVER)?.slots.map(f64::from), opening);
            assert_eq!(s.cards(), swap.then_some(5));
            assert_eq!(s.inventory(), (!swap).then_some(("timeBomb", 1)));
            let accepted = matches!(mode, "use" | "only");
            let mut pulled = false;
            for tick in 1..550 {
                let x = s.observe(DRIVER)?.ahead[2].unwrap_or_default()[0];
                let right_key = mode != "wrong";
                let frame = s.advance(
                    Action {
                        forward: tick >= 186,
                        left: x > 3.,
                        right: x < -3.,
                        swap: tick < 210 || (swap == right_key && tick >= 220),
                        boost: (mode == "empty" && tick == 215)
                            || (mode == "use" && tick == 230)
                            || (mode == "simultaneous" && tick == 220),
                        ..Default::default()
                    },
                    (tick == 220 && swap != right_key)
                        || (mode == "use" && !swap && matches!(tick, 225 | 235))
                        || tick == 1,
                    false,
                )?;
                let f = field(&s);
                assert_eq!(f.state.goal, accepted && tick >= 220);
                assert_eq!(frame.driver.slot_count, if swap { 2 } else { 1 });
                assert_eq!(
                    s.cards(),
                    swap.then_some(if accepted && tick >= 220 { 4 } else { 5 })
                );
                let want = if mode == "use" && tick >= 230 {
                    if swap {
                        [13., -1., -1.]
                    } else {
                        [-1.; 3]
                    }
                } else if accepted && tick >= 220 {
                    if swap {
                        [5., 13., -1.]
                    } else {
                        [5., -1., -1.]
                    }
                } else if mode == "empty" && tick >= 215 || mode == "simultaneous" && tick >= 220 {
                    if swap {
                        [5., -1., -1.]
                    } else {
                        [-1.; 3]
                    }
                } else {
                    opening
                };
                assert_eq!(frame.driver.slots, want, "{step} {mode} {tick}");
                if !swap {
                    let current = match want[0] as i8 {
                        13 => Some(("timeBomb", 1)),
                        5 => Some(("magnet", 0)),
                        _ => None,
                    };
                    assert_eq!(s.inventory(), current);
                }
                if mode == "use" && tick == 230 {
                    assert_eq!(f.state.items.cars[0].aim, game::Aim::Locked(1));
                }
                if let Some(c) = f.state.items.casts.iter().find(|c| c.item == Item::Magnet) {
                    assert_eq!((c.owner, c.target, c.impact - c.start), (0, 1, 3000));
                    pulled = true;
                }
                if let Some(v) = frame.verdict {
                    eprintln!(
                        "{step} {mode} {v:?} pulled={pulled} lap={} finish={:?}",
                        frame.driver.lap, frame.driver.finish_ms
                    );
                    assert_eq!(v.passed, mode == "use");
                    assert_eq!(pulled, v.passed);
                    assert_eq!(frame.driver.lap > 1, v.passed);
                    assert_eq!(v.elapsed_ms <= limit, v.passed);
                    if v.passed {
                        check_crossing(frame.driver, limit)?;
                    }
                    break;
                }
            }
            assert!(s.verdict().is_some());
            s.save()?;
            assert_eq!(s.progress().completion_ms(s.course()), None);
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn reversal_drives() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(14, dir.path())?;
    assert_eq!(s.course().limit_ms, Some(15000));
    for compensate in [true, false] {
        s.retry()?;
        assert!(field(&s).state.items.casts.is_empty());
        assert!(!field(&s).state.goal);
        let mut start = None;
        let mut hits = 0;
        let mut ended = false;
        for tick in 1..1200 {
            let reversed = field(&s).state.items.casts.iter().any(|c| c.phase == "hit");
            let x = s.observe(DRIVER)?.ahead[2].unwrap_or_default()[0]
                * if reversed && compensate { -1. } else { 1. };
            let f = s.advance(
                Action {
                    forward: tick >= 186,
                    left: x > 5.,
                    right: x < -5.,
                    swap: tick == 225,
                    boost: tick == 226,
                    ..Default::default()
                },
                tick == 227,
                false,
            )?;
            assert_eq!(f.driver.slots, [-1.; 3]);
            let state = &field(&s).state;
            let now = f.driver.time_ms as u32;
            if state.goal && start.is_none() {
                assert_eq!(f.driver.section, 2);
                let stage = field(&s);
                let mut gate = *stage
                    .grid
                    .gate_events()
                    .iter()
                    .find(|g| g.pass.gate == 2)
                    .unwrap();
                let mut other = State::new(Kind::Devil);
                for (slot, index, count) in [(1, 2, 0), (0, 1, 0), (0, 2, 2), (0, 2, 2)] {
                    gate.slot = slot;
                    gate.pass.gate = index;
                    other.encounter(
                        &gate,
                        now,
                        &stage.actor,
                        &stage.bank.rules.defs[Item::Devil.name()],
                    );
                    assert_eq!(other.items.casts.len(), count);
                    assert_eq!(other.goal, count != 0);
                }
                let [source, recipient] = state.items.casts.as_slice() else {
                    panic!("missing school reversal")
                };
                assert_eq!(
                    (source.owner, source.target, source.phase, source.end),
                    (1, 1, "use", now + 500)
                );
                assert_eq!(source.from, field(&s).actor.pos);
                assert_eq!(recipient.id, source.id);
                start = Some(now);
            }
            if let Some(t) = start {
                let cast = state.items.casts.iter().find(|c| c.target == 0);
                if now < t + 4000 {
                    let c = cast.unwrap();
                    assert_eq!((c.owner, c.target, c.start), (1, 0, t));
                    if now < t + 1000 {
                        assert_eq!((c.phase, c.end), ("pre", t + 1000));
                    } else {
                        assert_eq!((c.phase, c.impact, c.end), ("hit", t + 1000, t + 4000));
                    }
                } else {
                    assert!(cast.is_none());
                    ended = true;
                }
                for e in &state.items.events {
                    assert_eq!((e.item, e.outcome), (Item::Devil, game::Outcome::Hit));
                    assert!((t + 1000..t + 1016).contains(&now));
                    hits += 1;
                }
            }
            if let Some(v) = f.verdict {
                eprintln!(
                    "14 compensate={compensate} {v:?} lap={} finish={:?}",
                    f.driver.lap, f.driver.finish_ms
                );
                assert_eq!(v.passed, compensate);
                assert_eq!(f.driver.lap > 1, compensate);
                assert_eq!(v.elapsed_ms <= 15000, compensate);
                if compensate {
                    check_crossing(f.driver, 15000)?;
                }
                break;
            }
        }
        assert_eq!(hits, 1);
        assert!(ended && s.verdict().is_some());
        s.save()?;
        assert_eq!(s.progress().completion_ms(s.course()), None);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    Ok(())
}

// Reuse a real final frame. The fixed grid cannot land on every integer
// millisecond, so vary only the stage clock and the prior objective.
fn check_crossing(mut f: crate::RolloutFrame, limit: u32) -> Result<(), String> {
    for now in [limit - 1, limit, limit + 1] {
        f.elapsed_ms = now.into();
        for prior in [false, true] {
            assert_eq!(
                judge(&f, limit, prior, false)?,
                Some(Verdict {
                    passed: prior && now <= limit,
                    elapsed_ms: now
                })
            );
        }
    }
    Ok(())
}

#[test]
fn crossing_reads_only_the_prior_goal_and_current_clock() {
    for limit in [4600_u32, 4500, 15000] {
        for now in [limit - 1, limit, limit + 1] {
            for prior in [false, true] {
                let mut f = crate::RolloutFrame {
                    elapsed_ms: now.into(),
                    finish_ms: Some(f64::from(limit - 1)),
                    lap: 2,
                    ..Default::default()
                };
                assert_eq!(
                    judge(&f, limit, prior, false).unwrap(),
                    Some(Verdict {
                        passed: prior && now <= limit,
                        elapsed_ms: now
                    })
                );
                assert!(!judge(&f, limit, prior, true).unwrap().unwrap().passed);
                f.lap = 1;
                assert_eq!(
                    judge(&f, limit, prior, false).unwrap(),
                    (now > limit).then_some(Verdict {
                        passed: false,
                        elapsed_ms: now
                    })
                );
            }
        }
    }
}

#[test]
fn only_the_unsuffixed_local_reversal_route_is_admitted() {
    let mut route = [""; 13];
    route[2] = "event:devil";
    assert!(reversal_route(route.into_iter()));
    assert!(!reversal_route(route[..12].iter().copied()));
    route[6] = "event:devil1";
    assert!(!reversal_route(route.into_iter()));
    route[6] = "";
    for tag in ["", "event:devil0", "event:devil1", "event:devil2", "devil"] {
        route[2] = tag;
        assert!(!reversal_route(route.into_iter()));
    }
}

#[test]
fn swap_animation_blocks_reordering_through_its_last_millisecond() {
    let mut s = State::new(Kind::Swap);
    s.apply_cards(100, true, false);
    for now in [449, 450] {
        s.apply_cards(now, true, false);
        assert_eq!(s.swaps, 4);
        assert_eq!(s.items.cars[0].slot, Some(Item::Magnet));
    }
    s.apply_cards(451, true, false);
    assert_eq!(s.swaps, 3);
    assert_eq!(s.items.cars[0].slot, Some(Item::TimeBomb));
    let mut s = State::new(Kind::Swap);
    s.reserve = Some(Item::TimeBomb);
    s.apply_cards(0, true, false);
    assert_eq!(s.swaps, 5);
    assert!(!s.goal);
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn repeated_swap_edges_and_retry() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(8, dir.path())?;
    for tick in 1..=365 {
        let swap = tick == 222 || (tick >= 220 && (tick - 220) % 24 == 0);
        let frame = s.advance(
            Action {
                swap,
                ..Default::default()
            },
            false,
            false,
        )?;
        let spent = if tick < 220 {
            0
        } else {
            ((tick - 220) / 24 + 1).min(5)
        };
        assert_eq!(s.cards(), Some(5 - spent as u8));
        assert_eq!(frame.driver.slots[0], if spent % 2 == 0 { 13. } else { 5. });
    }
    s.retry()?;
    assert_eq!(s.cards(), Some(5));
    assert!(!field(&s).state.goal);
    assert_eq!(field(&s).state.busy_until, None);
    Ok(())
}

#[test]
#[ignore = "requires P2626 and P3563 school data"]
fn school_rows_are_pack_specific() -> Result<(), String> {
    use crate::assets::{document, rows};
    for version in [2626, 3563] {
        let data =
            PathBuf::from(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap());
        let mut client = Client::open_with_region(&data, Region::Cn)?;
        let doc = document(&mut client, "etc_/riderSchool/riderSchool@cn.xml")?;
        for (step, kind) in [(8, Kind::Swap), (19, Kind::ChangeItem), (14, Kind::Devil)] {
            let key = Id::School(step);
            let number = step.to_string();
            let row = rows(&doc, "item")
                .find(|r| attr(r, "step") == Some(&number))
                .unwrap();
            assert_eq!(
                select(key, row),
                if version == 2626 {
                    kind
                } else {
                    Kind::Unsupported
                }
            );
            for name in [
                "step",
                "id",
                "track",
                "time",
                "speed",
                "lap",
                "itemSlotCnt",
                "itemslot0",
                "itemslot1",
                "itemslot2",
                "cubeItem",
                "nonLimitItem",
                "targetName",
            ] {
                let mut bad = row.clone();
                bad["attributes"]
                    .as_array_mut()
                    .unwrap()
                    .insert(0, serde_json::json!({"name":name,"value":"unexpected"}));
                assert_eq!(select(key, &bad), Kind::Unsupported, "{step} {name}");
            }
        }
    }
    Ok(())
}
