use super::*;
use game::Outcome;

fn field(s: &Session) -> &Field {
    let Simulation::Items(field) = &s.simulation else {
        panic!("missing item lesson")
    };
    field
}

#[test]
fn attack_deadlines_reject_overflow_in_either_phase() {
    assert_eq!(
        attack_deadlines(u32::MAX - 2, 1, 1),
        Ok((u32::MAX - 1, u32::MAX))
    );
    assert!(attack_deadlines(u32::MAX, 1, 0).is_err());
    assert!(attack_deadlines(u32::MAX - 1, 1, 1).is_err());
}

#[test]
fn validate_route_in_authored_order() {
    let pickup = ["", "", "", "event:booster", "", ""];
    assert!(check_route(Exercise::Pickup, false, pickup.into_iter()).is_ok());
    assert!(check_route(Exercise::Pickup, true, pickup.into_iter()).is_err());
    assert!(check_route(Exercise::Pickup, false, [""; 6].into_iter()).is_err());
    assert!(check_route(Exercise::Pickup, true, [""; 5].into_iter()).is_ok());

    let mut route = [""; 18];
    route[4] = "event:swaterbomb";
    route[12] = "event:ufo";
    assert!(check_route(Exercise::Team, true, route.into_iter()).is_ok());
    route.swap(4, 12);
    assert!(check_route(Exercise::Team, true, route.into_iter()).is_err());
    route.swap(4, 12);
    route.swap(4, 5);
    assert!(check_route(Exercise::Team, true, route.into_iter()).is_err());

    let mut route = [""; 10];
    route[2] = "event:waterbomb";
    route[4] = "event:waterfly";
    assert!(check_route(Exercise::Escape, true, route.into_iter()).is_ok());
    route.swap(2, 4);
    assert!(check_route(Exercise::Escape, true, route.into_iter()).is_err());
}

#[test]
fn partner_identity_follows_the_roster() -> Result<(), String> {
    let entries = [7, 9, 2, 5]
        .into_iter()
        .enumerate()
        .map(|(i, slot)| Entry {
            slot,
            participant: ParticipantId(i as u64 + 1),
            vehicle: VehicleId(100 + i as u64),
        })
        .collect();
    let roster = Roster::new(RaceId(3), entries)?.with_teams(vec![2, 2, 1, 1])?;
    assert_eq!(rider(&roster, 0)?, Rider::Rival);
    assert_eq!(rider(&roster, 1)?, Rider::Rival);
    assert_eq!(rider(&roster, 2)?, Rider::Local);
    assert_eq!(rider(&roster, 3)?, Rider::Partner);
    assert!(rider(&roster, 4).is_err());
    Ok(())
}

fn retry(s: &mut Session) -> Result<(), String> {
    s.retry()?;
    assert_eq!(s.verdict(), None);
    assert_eq!(s.attempt.hint, None);
    let f = field(s);
    assert_eq!(f.grid.revision().simulation, 1);
    assert!(f.grid.finishers().is_empty());
    assert!(f.grid.gate_events().is_empty());
    assert_eq!(f.state.previous, [Action::default(); 4]);
    assert_eq!(f.state.serial, 0);
    assert_eq!(f.state.script, Script::new(f.exercise));
    assert_eq!(
        f.state.items,
        State::new(
            f.exercise,
            &f.roster,
            f.bank.rules.cubes.len(),
            f.stage_actor.is_some()
        )
        .items
    );
    Ok(())
}

// Submit only driving controls. All route events, cast outcomes and ranks
// below come back from the mounted course and its fixed-step grid.
fn drive(s: &mut Session, id: u64, tick: u32, escape: bool) -> Result<Action, String> {
    let o = s.observe(ParticipantId(id))?;
    let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
    let mut a = Action {
        forward: tick >= 186,
        left: x > 2.,
        right: x < -2.,
        ..Default::default()
    };
    if escape
        && field(s)
            .state
            .items
            .casts
            .iter()
            .any(|c| c.target == id as usize - 1 && c.is_anchored_hit())
    {
        a.left = tick % 2 == 0;
        a.right = !a.left;
    }
    Ok(a)
}

fn hints(f: &Frame) -> impl Iterator<Item = &'static str> + '_ {
    f.cues.iter().filter_map(|cue| match cue {
        LessonAction::ShowAction { name, at_ms } => {
            assert_eq!(*at_ms, f.driver.time_ms as u32);
            Some(*name)
        }
        _ => None,
    })
}

// The grid steps in whole ticks. Check the adjacent milliseconds against
// the objective actually earned on this run and the mounted catalog limit.
fn check_finish(q: &Field, earned: bool) {
    let limit = q.limit;
    assert_eq!(q.state.script.verdict(false, limit, limit, false), None);
    for ms in [limit - 1, limit, limit + 1] {
        assert_eq!(
            q.state.script.verdict(true, ms, limit, false),
            Some(earned && ms <= limit)
        );
    }
}

fn pickup(s: &mut Session) -> Result<(), String> {
    assert_eq!(s.course().limit_ms, Some(10000));
    assert_eq!(s.course().track, "village_L01_02");
    let modern = s.course().key == Id::School(2);
    let mut unspent = None;
    for (collect, use_boost) in [(false, true), (true, false), (true, true)] {
        retry(s)?;
        let mut closest = f64::MAX;
        let mut picked = false;
        let mut spent = false;
        let mut prompts = Vec::new();
        for tick in 1..900 {
            let mut a = drive(s, 1, tick, false)?;
            if !collect && tick < 350 {
                // Skim the outside of the row of five boxes.
                a.left = (225..230).contains(&tick);
                a.right = false;
            }
            a.boost = use_boost && tick == 400;
            // Same inventory and tick as the boost run. Swapping must
            // leave the picked-up booster available all the way to the line.
            a.swap = s.course().p3563_school() && !use_boost && tick == 400;
            let f = s.advance(a, false, false)?;
            prompts.extend(hints(&f));
            let q = field(s);
            assert_eq!(f.driver.slot_count, 1);
            for pos in &q.bank.rules.cubes {
                let d = pos
                    .iter()
                    .zip(f.driver.position)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    .sqrt();
                closest = closest.min(d);
            }
            for event in &q.state.items.events {
                assert_eq!((event.owner, event.item), (0, Item::Booster));
                assert!(f.verdict.is_none());
                match event.outcome {
                    Outcome::Pickup(index) => {
                        assert!(!picked && index < 5);
                        picked = true;
                    }
                    Outcome::Cast => {
                        assert!(picked && !spent && a.boost);
                        spent = true;
                    }
                    _ => panic!("unexpected cube event {event:?}"),
                }
            }
            assert_eq!(f.driver.slots[0], if picked && !spent { 6. } else { -1. });
            if let Some(v) = f.verdict {
                assert!(f.driver.finish_ms.is_some() && v.elapsed_ms <= 10000);
                assert_eq!(v.passed, collect);
                check_finish(q, collect);
                assert_eq!(closest <= q.bank.rules.radius, collect);
                assert!(closest < q.bank.rules.radius + 1.);
                if collect && !use_boost {
                    unspent = Some(v.elapsed_ms);
                } else if collect {
                    assert!(v.elapsed_ms < unspent.unwrap());
                }
                eprintln!(
                    "{:?} pickup collect={collect} use={use_boost} closest={closest:.2} {v:?}",
                    s.course().legacy_pack
                );
                break;
            }
        }
        assert_eq!(picked, collect);
        assert_eq!(spent, collect && use_boost);
        assert_eq!(prompts, vec!["부스터아이콘"; usize::from(modern)]);
        assert_eq!(s.verdict().map(|v| v.passed), Some(collect));
        assert_eq!(s.progress().completion_ms(s.course()), unspent);
    }
    Ok(())
}

fn escape(s: &mut Session) -> Result<(), String> {
    // Give both exam attempts the same late start. With the starting boost
    // this kart can finish even after waiting out both hits.
    let exam = s.course().key == Id::Exam(0x23);
    let attempts = if exam {
        &[(218, false, false), (218, true, true), (186, false, true)][..]
    } else {
        &[(186, false, false), (186, true, true)][..]
    };
    for &(throttle, alternate, pass) in attempts {
        retry(s)?;
        let Simulation::Items(initial) = &mut s.simulation else {
            unreachable!()
        };
        let start = initial.grid.frames()[0];
        let launcher = kart_pose(start.position, start.right, start.forward, start.up);
        let points = initial
            .grid
            .sample_ahead(0, [100., 120., 140., 160., 180.])?;
        let mut fly = false;
        let mut hits = Vec::new();
        let mut armed = std::collections::BTreeSet::new();
        let mut wave = false;
        #[cfg(feature = "desktop")]
        let mut media = if s.course().p3563_school() {
            let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
            let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
            s.load_item_media(&mut client)?
        } else {
            None
        };
        for tick in 1..1300 {
            let mut a = drive(s, 1, tick, alternate)?;
            a.forward = tick >= throttle;
            let f = s.advance(a, false, false)?;
            #[cfg(feature = "desktop")]
            if let Some(m) = &mut media {
                s.project_items(m, &f.driver)?;
                assert!(m.suppress_rear_warning);
                assert_eq!(m.take_released(0).next(), None);
                for row in &m.view.active {
                    if row.phase == "use" {
                        assert_eq!((row.owner, row.target), (1, 0));
                        assert_eq!(m.poses[row.owner], launcher);
                    }
                }
            }
            let q = field(s);
            if q.grid.gate_events().iter().any(|e| e.pass.gate == 2) {
                assert!(!wave);
                assert_ne!(f.driver.position, start.position);
                wave = true;
                assert_eq!(q.state.items.casts.len(), 5);
                for (i, c) in q.state.items.casts.iter().enumerate() {
                    assert_eq!(c.item, Item::WaterBomb);
                    assert_eq!(c.start, f.driver.time_ms as u32 - 400 + i as u32 * 100);
                    let [x, y, z] = points[i].unwrap();
                    assert_eq!(c.from, [x, y, z]);
                    let life = q.bank.rules.defs[c.item.name()].use_ms;
                    assert_eq!(c.impact, c.start + life);
                    assert_eq!(
                        c.flight,
                        Some(ItemFlightState::new(
                            c.item.flight().unwrap(),
                            c.start.into(),
                            life.into(),
                            launcher,
                            Some([x, -z, y]),
                        )?)
                    );
                    assert!(!c.hit);
                }
            }
            if q.grid.gate_events().iter().any(|e| e.pass.gate == 4) {
                assert!(wave && !fly);
                fly = true;
                let cast = q.state.items.casts.last().unwrap();
                assert_eq!(
                    (cast.item, cast.start, cast.target),
                    (Item::WaterFly, f.driver.time_ms as u32, 0)
                );
                if exam || s.course().p3563_school() {
                    assert_eq!(cast.from, start.position);
                }
                if exam {
                    assert_eq!(cast.impact, cast.start + 2000);
                }
            }
            if s.course().p3563_school() {
                check_fly_source(q, &f);
            }
            if exam {
                assert_eq!(f.driver.slot_count, 2);
                assert_eq!(f.driver.slots, [-1.; 3]);
                for c in &q.state.items.casts {
                    if c.item == Item::WaterBomb && c.phase == "set" {
                        assert_eq!((c.impact, c.end), (c.start + 1000, c.start + 2000));
                        armed.insert(c.impact);
                    }
                    if c.item == Item::WaterFly && f.driver.time_ms < f64::from(c.start + 400) {
                        let flight = c.flight.as_ref().unwrap();
                        assert_eq!(&flight.matrix[12..14], &launcher[12..14]);
                    }
                }
            }
            // Check the live objective separately from the physical finish.
            assert_eq!(q.state.script.verdict(true, 0, q.limit, false), Some(fly));
            let current: Vec<_> = q
                .state
                .items
                .events
                .iter()
                .filter(|e| e.outcome == Outcome::Hit)
                .collect();
            assert_eq!(
                hints(&f).collect::<Vec<_>>(),
                vec!["좌우연타"; current.len()]
            );
            hits.extend(current.iter().map(|e| e.item));
            if let Some(v) = f.verdict {
                check_finish(q, true);
                assert_eq!(v.passed, pass);
                assert_eq!(f.driver.finish_ms.is_some(), pass);
                assert_eq!(v.elapsed_ms <= q.limit, pass);
                break;
            }
        }
        assert!(wave && fly);
        if exam {
            assert_eq!(armed.len(), 5);
        }
        assert_eq!(hits, [Item::WaterBomb, Item::WaterFly]);
        assert_eq!(s.verdict().map(|v| v.passed), Some(pass));
        assert_eq!(s.progress().completion_ms(s.course()).is_some(), pass);
        eprintln!(
            "{:?} escape throttle={throttle} alternate={alternate} {:?}",
            s.course().key,
            s.verdict()
        );
    }
    Ok(())
}

fn check_fly_source(q: &Field, frame: &Frame) {
    for cast in &q.state.items.casts {
        if cast.item == Item::WaterFly && frame.driver.time_ms < f64::from(cast.start + 400) {
            let flight = cast.flight.as_ref().unwrap();
            assert_eq!(
                &flight.matrix[12..14],
                &q.launcher[12..14],
                "water fly launcher"
            );
            assert_ne!(cast.from, frame.driver.position, "water fly launcher");
        }
    }
}

fn shield(s: &mut Session) -> Result<(), String> {
    let limit = s.course().limit_ms.unwrap();
    for press in [None, Some(395), Some(260)] {
        retry(s)?;
        assert_eq!(field(s).state.items.cars[0].slot, Some(Item::Shield));
        let mut prompts = Vec::new();
        let mut results = Vec::new();
        let mut guards = 0;
        for tick in 1..1000 {
            let mut a = drive(s, 1, tick, true)?;
            a.boost = press == Some(tick);
            let f = s.advance(a, false, false)?;
            let q = field(s);
            if q.grid.gate_events().iter().any(|e| e.pass.gate == 1) {
                assert!(prompts.is_empty());
                assert_eq!(hints(&f).next(), Some("아이템_실드"));
                let cast = q.state.items.casts.last().unwrap();
                assert_eq!(
                    (cast.item, cast.start, cast.target),
                    (Item::WaterFly, f.driver.time_ms as u32, 0)
                );
            }
            prompts.extend(hints(&f));
            results.extend(q.state.items.events.iter().map(|e| (e.item, e.outcome)));
            guards += q
                .state
                .items
                .history
                .events
                .iter()
                .filter(|p| {
                    p.time == f.driver.time_ms as u32
                        && p.item == Some(Item::Shield)
                        && p.phase == "guard"
                })
                .count();
            if s.course().p3563_school() {
                check_fly_source(q, &f);
                // Reading the objective on every tick catches premature credit for
                // casting a shield, as well as missing the guard on impact.
                assert_eq!(
                    q.state.script.verdict(true, limit, limit, false),
                    Some(guards == 1),
                    "press={press:?}, tick={tick}"
                );
            }
            if let Some(v) = f.verdict {
                check_finish(q, press == Some(395));
                assert_eq!(v.passed, press == Some(395));
                let timely = limit >= 10000 || v.passed;
                assert_eq!(f.driver.finish_ms.is_some(), timely);
                assert_eq!(v.elapsed_ms <= limit, timely);
                break;
            }
        }
        assert_eq!(prompts, ["아이템_실드"]);
        let success = press == Some(395);
        let mut expected = Vec::new();
        if press.is_some() {
            expected.push((Item::Shield, Outcome::Cast));
        }
        expected.push((
            Item::WaterFly,
            if success {
                Outcome::Blocked
            } else {
                Outcome::Hit
            },
        ));
        assert_eq!(results, expected);
        assert_eq!(guards, usize::from(success));
        assert_eq!(s.verdict().map(|v| v.passed), Some(success));
        eprintln!(
            "{:?} shield press={press:?} {:?}",
            s.course().legacy_pack,
            s.verdict()
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires three classic CN school packs"]
fn classic_driving() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    for version in [1141, 1243, 1616] {
        let data = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let team = list(data.as_ref())?
            .into_iter()
            .find(|c| c.key == Id::School(11))
            .unwrap();
        assert_eq!(team.kind, Kind::Unsupported, "P{version}");
        assert_eq!(
            Session::enter(data.as_ref(), dir.path(), team.key, "solid5", "bazzi")
                .err()
                .as_deref(),
            Some("Unsupported course objective"),
            "P{version}"
        );
        for id in [1, 6, 7] {
            let mut s =
                Session::enter(data.as_ref(), dir.path(), Id::School(id), "solid5", "bazzi")?;
            assert_eq!(s.progress().completion_ms(s.course()), None);
            match id {
                1 => pickup(&mut s)?,
                6 => escape(&mut s)?,
                7 => shield(&mut s)?,
                _ => unreachable!(),
            }
            assert!(Progress::read(dir.path())
                .unwrap()
                .completion_ms(s.course())
                .is_some());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 CN school pack"]
fn modern_driving() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    for id in [2, 9, 13] {
        let mut s = Session::enter(
            data.as_ref(),
            dir.path(),
            Id::School(id),
            "monster10",
            "bazzi",
        )?;
        match id {
            2 => pickup(&mut s)?,
            9 => shield(&mut s)?,
            13 => escape(&mut s)?,
            _ => unreachable!(),
        }
        assert!(Progress::read(dir.path())
            .unwrap()
            .completion_ms(s.course())
            .is_some());
    }
    Ok(())
}

#[test]
#[ignore = "requires CN exam pack"]
fn exam_escape() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(
        data.as_ref(),
        dir.path(),
        Id::Exam(0x23),
        "practiceR4",
        "dao",
    )?;
    let start = s.observe(DRIVER)?;
    let q = field(&s);
    assert_eq!(q.roster.entries().len(), 1);
    assert_eq!(q.roster.entries()[0].slot, 0);
    assert!(q.bank.rules.cubes.is_empty());
    let bomb = &q.bank.rules.defs[Item::WaterBomb.name()];
    assert_eq!(
        (bomb.use_ms, bomb.life("set"), bomb.affect_ms, bomb.radius),
        (1000, 1000, 2000, 10.)
    );
    let fly = &q.bank.rules.defs[Item::WaterFly.name()];
    assert_eq!((fly.use_ms, fly.affect_ms), (2000, 1000));

    // Restart during the salvo, then during each kind of immobilization.
    for hit in [None, Some(Item::WaterBomb), Some(Item::WaterFly)] {
        for tick in 1..1000 {
            let action = drive(&mut s, 1, tick, true)?;
            let f = s.advance(action, false, false)?;
            let casts = &field(&s).state.items.casts;
            let stop = match hit {
                None => casts.len() == 5 && casts.iter().all(|c| c.launched && !c.hit),
                Some(item) => casts.iter().any(|c| {
                    c.item == item
                        && c.is_anchored_hit()
                        && f.driver.time_ms >= f64::from(c.impact + 64)
                }),
            };
            if stop {
                retry(&mut s)?;
                assert_eq!(s.observe(DRIVER)?, start);
                break;
            }
        }
        assert_eq!(field(&s).grid.revision().simulation, 1);
    }
    escape(&mut s)?;
    assert_eq!(s.progress().license_grade(), None);
    Ok(())
}

#[test]
#[ignore = "requires CN exam pack"]
fn exam_escape_counts_presses_not_releases_or_held_frames() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(
        data.as_ref(),
        dir.path(),
        Id::Exam(0x23),
        "practiceR4",
        "dao",
    )?;
    let trapped = |s: &Session| {
        field(s)
            .state
            .items
            .casts
            .iter()
            .find(|c| c.is_anchored_hit())
            .map(|c| (c.item, c.impact))
    };
    for enough in [false, true] {
        retry(&mut s)?;
        let mut trapped_ticks = 0;
        let mut released = Vec::new();
        for tick in 1..1100 {
            let mut a = drive(&mut s, 1, tick, false)?;
            let Some((item, at)) = trapped(&s) else {
                s.advance(a, false, false)?;
                continue;
            };
            let (required, life) = match item {
                Item::WaterBomb => (11, 2000),
                Item::WaterFly => (7, 1000),
                _ => unreachable!(),
            };
            // Tap only left, then keep the last press down.
            let presses = required - u32::from(!enough);
            trapped_ticks += 1;
            a.left = trapped_ticks % 2 == 0 || trapped_ticks >= 2 * presses;
            a.right = false;
            let f = s.advance(a, false, false)?;
            if trapped(&s).is_none() {
                let age = f.driver.time_ms as u32 - at;
                let expected = if enough { life / 2 } else { life };
                eprintln!("{item:?} presses={presses} released after {age} ms");
                assert!((expected..=expected + 16).contains(&age));
                trapped_ticks = 0;
                released.push(item);
                if item == Item::WaterFly {
                    break;
                }
            }
        }
        assert_eq!(released, [Item::WaterBomb, Item::WaterFly]);
        assert_eq!(s.verdict(), None);
    }
    Ok(())
}

#[test]
#[ignore = "requires CN exam pack"]
fn exam_item_drives() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P872_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let enter = |id| Session::enter(data.as_ref(), dir.path(), Id::Exam(id), "practiceR4", "dao");
    pickup(&mut enter(1)?)?;
    shield(&mut enter(0x12)?)?;
    let mut s = enter(2)?;
    for spend in [false, true] {
        retry(&mut s)?;
        assert_eq!(s.observe(DRIVER)?.slots[0], 6.);
        let mut consumed = false;
        for tick in 1..900 {
            let mut a = drive(&mut s, 1, tick, false)?;
            // Hold through the countdown. Only a fresh press can consume it.
            a.boost = tick < 220 || (spend && tick == 320);
            a.swap = tick == 290;
            let frame = s.advance(a, false, false)?;
            assert!(frame.cues.is_empty());
            assert_eq!(frame.driver.slot_count, 1);
            let q = field(&s);
            for event in &q.state.items.events {
                assert_eq!(
                    (event.owner, event.item, event.outcome),
                    (0, Item::Booster, Outcome::Cast)
                );
                assert!(spend && tick == 320 && !consumed);
                consumed = true;
            }
            assert_eq!(frame.driver.slots[0], if consumed { -1. } else { 6. });
            if let Some(v) = frame.verdict {
                assert!(frame.driver.finish_ms.is_some());
                assert_eq!(v.passed, spend);
                assert_eq!(consumed, spend);
                check_finish(q, spend);
                eprintln!("exam 02 consumed={consumed} {v:?}");
                break;
            }
        }
        assert_eq!(s.verdict().map(|v| v.passed), Some(spend));
        assert_eq!(s.progress().completion_ms(s.course()).is_some(), spend);
    }
    retry(&mut s)
}
