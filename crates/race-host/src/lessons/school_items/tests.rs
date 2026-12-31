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
    check_card_drives(open, 4600)
}

fn open_p3563(step: u8, path: &Path) -> Result<Session, String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let c = list(&data)?
        .into_iter()
        .find(|c| c.key == Id::School(step))
        .unwrap();
    Session::enter(&data, path, c.key, c.school_kart.as_deref().unwrap(), "dao")
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_slot_drills_check_magnet_lock_pull_and_retry() -> Result<(), String> {
    check_card_drives(open_p3563, 5400)
}

fn check_card_drives(
    open_session: impl Fn(u8, &Path) -> Result<Session, String>,
    swap_limit: u32,
) -> Result<(), String> {
    for step in [8, 19] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = open_session(step, dir.path())?;
        let limit = if step == 8 { swap_limit } else { 4500 };
        assert_eq!(s.course().limit_ms, Some(limit));
        assert_eq!(s.roster().entries().len(), 1);
        let swap = step == 8;
        let opening = if swap {
            [13., 5., -1.]
        } else {
            [13., -1., -1.]
        };
        let mut first_completion = None;
        for mode in ["wrong", "empty", "only", "simultaneous", "use"] {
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
                    assert_eq!(pulled, mode == "use");
                    let crossed = frame.driver.lap > 1;
                    let on_time = v.elapsed_ms <= limit;
                    if s.course().p3563_school() {
                        // Swapping or replacing sets the objective. The magnet
                        // can help reach the line, but isn't part of the verdict.
                        assert_eq!(v.passed, accepted && crossed && on_time);
                        assert!(crossed || !on_time);
                        if pulled {
                            assert!(v.passed);
                        }
                    } else {
                        assert_eq!(v.passed, pulled);
                        assert_eq!(crossed, v.passed);
                        assert_eq!(on_time, v.passed);
                    }
                    if crossed {
                        check_crossing(frame.driver, limit)?;
                    }
                    break;
                }
            }
            assert!(s.verdict().is_some());
            s.save()?;
            if let Some(v) = s
                .verdict()
                .filter(|v| v.passed && s.course().p3563_school())
            {
                first_completion.get_or_insert(v.elapsed_ms);
            }
            assert_eq!(s.progress().completion_ms(s.course()), first_completion);
            if s.course().p3563_school() {
                assert_eq!(
                    Progress::read(dir.path())
                        .unwrap()
                        .completion_ms(s.course()),
                    first_completion
                );
            } else {
                assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
            }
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
    for limit in [4600_u32, 5400, 4500, 15000, 7000, 9000] {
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
    check_swap_edges_and_retry(&mut s)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn cards_stop_at_zero_and_retry_reopens_the_slots() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_p3563(8, dir.path())?;
    check_swap_edges_and_retry(&mut s)
}

fn check_swap_edges_and_retry(s: &mut Session) -> Result<(), String> {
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
    assert_eq!(s.observe(DRIVER)?.slots, [13., 5., -1.]);
    assert!(!field(s).state.goal);
    assert_eq!(field(s).state.busy_until, None);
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
        for (step, kind) in [
            (8, Kind::Swap),
            (19, Kind::ChangeItem),
            (14, Kind::Devil),
            (2, Kind::Items(Exercise::Pickup)),
            (9, Kind::Items(Exercise::Shield)),
        ] {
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

fn drive(s: &mut Session, tick: u32) -> Result<Action, String> {
    let o = s.observe(DRIVER)?;
    let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
    Ok(Action {
        forward: tick >= 186,
        left: x > 2.,
        right: x < -2.,
        ..Default::default()
    })
}

fn check_isolation(s: &mut Session, path: &Path) -> Result<(), String> {
    assert!(s.verdict().is_some());
    s.save()?;
    assert_eq!(s.progress().completion_ms(s.course()), None);
    s.retry()?;
    assert!(
        !s.advance(Action::default(), false, true)?
            .verdict
            .unwrap()
            .passed
    );
    assert_eq!(std::fs::read_dir(path).unwrap().count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_shield_drives() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(9, dir.path())?;
    assert_eq!(s.course().limit_ms, Some(9000));
    let mut launch = None;
    // The fly and shield last 125 ticks. Expiry on the impact update
    // loses, but a new shield on that update still wins.
    for delay in [
        None,
        Some(-1),
        Some(0),
        Some(1),
        Some(125),
        Some(126),
        Some(60),
    ] {
        s.retry()?;
        let press = delay.map(|dt| (launch.unwrap() as i32 + dt) as u32);
        let swap = delay == Some(60);
        let pass = matches!(delay, Some(1 | 125));
        let mut prompts = vec![];
        let mut receipts = vec![];
        let mut guards = 0;
        let mut seen = false;
        assert_eq!(s.observe(DRIVER)?.slots, [10., -1., -1.]);
        assert!(!field(&s).state.fly_launched && !field(&s).state.goal);
        for tick in 1..1000 {
            let mut a = drive(&mut s, tick)?;
            a.boost = !swap && press == Some(tick);
            a.swap = swap && press == Some(tick);
            let f = s.advance(a, false, false)?;
            let q = field(&s);
            let now = f.driver.time_ms as u32;
            for cue in &f.cues {
                if let LessonAction::ShowAction { name, .. } = cue {
                    prompts.push(*name);
                }
            }
            if q.state.fly_launched && !seen {
                assert_eq!(*launch.get_or_insert(tick), tick);
                assert_eq!(f.driver.section, 1);
                let c = q
                    .state
                    .items
                    .casts
                    .iter()
                    .find(|c| c.item == Item::WaterFly)
                    .unwrap();
                assert_eq!(
                    (c.owner, c.target, c.from, c.start, c.impact),
                    (1, 0, q.actor.pos, now, now + 2000)
                );
                assert!(!q.state.goal);
                seen = true;
                let mut gate = *q
                    .grid
                    .gate_events()
                    .iter()
                    .find(|g| g.pass.gate == 1)
                    .unwrap();
                let mut other = State::new(s.course().kind);
                for (slot, index, accepted) in
                    [(1, 1, false), (0, 2, false), (0, 1, true), (0, 1, false)]
                {
                    gate.slot = slot;
                    gate.pass.gate = index;
                    assert_eq!(
                        other.attack(
                            &gate,
                            now,
                            &q.actor,
                            &q.bank.rules.defs[Item::WaterFly.name()]
                        )?,
                        accepted
                    );
                    assert!(!other.goal);
                }
            }
            for e in &q.state.items.events {
                if e.item == Item::WaterFly {
                    receipts.push((tick, e.owner, e.target, e.outcome));
                }
            }
            guards += q
                .state
                .items
                .history
                .events
                .iter()
                .filter(|p| {
                    p.time == now
                        && p.owner == 0
                        && p.item == Some(Item::Shield)
                        && p.phase == "guard"
                })
                .count();
            if let Some(v) = f.verdict {
                eprintln!("shield delay={delay:?} guards={guards} {receipts:?} {v:?}");
                assert_eq!(q.state.goal, pass);
                assert_eq!(v.passed, pass);
                if pass {
                    check_crossing(f.driver, 9000)?;
                }
                break;
            }
        }
        assert!(seen);
        assert_eq!(prompts, ["아이템_실드"]);
        assert_eq!(guards, usize::from(pass));
        assert_eq!(
            receipts,
            [(
                launch.unwrap() + 125,
                1,
                0,
                if pass {
                    game::Outcome::Blocked
                } else {
                    game::Outcome::Hit
                }
            )]
        );
        check_isolation(&mut s, dir.path())?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_pickup_drives() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(2, dir.path())?;
    assert_eq!(s.course().limit_ms, Some(7000));
    let mut contact = None;
    for mode in [
        "use", "miss", "contact", "delivery", "ready", "coast", "swap", "hold",
    ] {
        s.retry()?;
        assert!(!field(&s).state.goal);
        assert_eq!(s.observe(DRIVER)?.slots, [-1.; 3]);
        let mut prompts = vec![];
        let mut casts = 0;
        let mut seen = false;
        for tick in 1..1000 {
            let mut a = drive(&mut s, tick)?;
            let n = contact.unwrap_or(0);
            match mode {
                "contact" => a.boost = tick == n,
                "delivery" => a.boost = tick == n + 1,
                "hold" => a.boost = tick >= n,
                "ready" => a.boost = tick == n + 2,
                "coast" => {
                    if tick > n && tick <= n + 10 {
                        a.forward = false;
                    }
                    a.boost = tick == n + 10;
                }
                "swap" => a.swap = tick == n + 2,
                "miss" if tick < 350 => {
                    a.left = (225..230).contains(&tick);
                    a.right = false;
                }
                "use" => a.boost = tick == 395,
                _ => {}
            }
            let f = s.advance(a, false, false)?;
            let q = field(&s);
            if q.state.goal && !seen {
                assert_eq!(*contact.get_or_insert(tick), tick);
                seen = true;
            }
            assert_eq!(f.driver.slot_count, 1);
            let spent = match mode {
                "use" => tick >= 395,
                "coast" => tick >= n + 10,
                "ready" => tick >= n + 2,
                _ => false,
            };
            let loaded = seen && tick > contact.unwrap() && !spent;
            assert_eq!(
                f.driver.slots[0],
                if loaded { 6. } else { -1. },
                "{mode} {tick}"
            );
            for cue in &f.cues {
                if let LessonAction::ShowAction { name, .. } = cue {
                    prompts.push(*name);
                }
            }
            casts += q
                .state
                .items
                .events
                .iter()
                .filter(|e| e.item == Item::Booster && e.outcome == game::Outcome::Cast)
                .count();
            if let Some(v) = f.verdict {
                eprintln!("pickup {mode} contact={contact:?} casts={casts} {v:?}");
                assert_eq!(v.passed, mode != "miss");
                assert_eq!(v.passed, seen && f.driver.lap > 1 && v.elapsed_ms <= 7000);
                if matches!(mode, "use" | "ready") {
                    assert!(v.passed);
                    check_crossing(f.driver, 7000)?;
                }
                break;
            }
        }
        assert_eq!(seen, mode != "miss");
        assert_eq!(prompts, ["아이템"]);
        assert_eq!(casts, usize::from(matches!(mode, "use" | "ready")));
        check_isolation(&mut s, dir.path())?;
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_time_bomb_survives_crossing_and_expires_during_results() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open_p3563(8, dir.path())?;
    let mut crossing = None;
    for tick in 1..550 {
        let x = s.observe(DRIVER)?.ahead[2].unwrap_or_default()[0];
        let frame = s.advance(
            Action {
                forward: tick >= 186,
                left: x > 3.,
                right: x < -3.,
                boost: tick == 360,
                ..Default::default()
            },
            false,
            false,
        )?;
        if frame.verdict.is_some() {
            crossing = Some(frame.driver);
            break;
        }
    }
    let finish = crossing.unwrap();
    assert!(finish.finish_ms.is_some());
    let bomb = |s: &Session| {
        field(s)
            .item_view()
            .active
            .into_iter()
            .find(|a| a.item == Item::TimeBomb)
    };
    let cast = bomb(&s).expect("live bomb at crossing");
    let verdict = s.verdict();
    s.lock_driver_motion()?;
    let mut exploded = false;
    for tick in 1..=310 {
        let frame = s.advance_finish()?;
        let view = field(&s).item_view();
        exploded |= view
            .cues
            .iter()
            .any(|e| e.item == Some(Item::TimeBomb) && e.phase == "set");
        assert_eq!(view.now, frame.time_ms as u32);
        if tick == 1 {
            assert_eq!(bomb(&s).unwrap().cast, cast.cast);
        }
        assert_eq!(s.verdict(), verdict);
        assert_eq!(frame.slots, finish.slots);
    }
    assert!(exploded);
    assert!(bomb(&s).is_none());
    Ok(())
}
