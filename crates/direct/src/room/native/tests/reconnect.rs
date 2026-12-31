use super::*;

#[cfg(unix)]
#[test]
fn frozen_reconnect_at_both_grid_sizes() -> Outcome<()> {
    let (_scratch, source) = ring_fixture()?;
    boundaries(source, "ring", Rules::default())
}

#[test]
#[ignore = "P3563 item tables"]
fn frozen_reconnect_with_item_agreement() -> Outcome<()> {
    let source = Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?);
    let rules = Rules {
        items: Some(ItemRules {
            seed: 42,
            boxes: vec![[100_000.; 3]],
        }),
        ..Default::default()
    };
    boundaries(source, "village_R01", rules)
}

fn boundaries(source: Source, track: &str, rules: Rules) -> Outcome<()> {
    let rt = runtime()?;
    assert_eq!(LIMITS.reconnect_steps(), 750);
    for count in [2, 8] {
        for misses in [749, 750, 751] {
            eprintln!("reconnect seats={count} missing={misses} track={track}");
            run_gap(&rt, &source, track, &rules, count, misses)?;
        }
    }
    Ok(())
}

fn run_gap(
    rt: &tokio::runtime::Runtime,
    source: &Source,
    track: &str,
    rules: &Rules,
    count: u8,
    misses: u32,
) -> Outcome<()> {
    let race = RaceId(42);
    let (_, mut a) = prepare(rules, source.clone(), track, count, race)?;
    let m = a.manifest().clone();
    let mut seats = vec![];
    a.begin_loading(0)?;
    for car in m.roster.entries() {
        a.loaded(0, race, car.participant, &m)?;
        seats.push(Seat::new(&m.roster, car.participant, POLICY)?);
    }
    let last = seats.len() - 1;
    let first_miss = m.rules.countdown_ms.div_ceil(m.rules.tick_ms) + LIMITS.grace_steps + 1;
    let until = first_miss + LIMITS.reconnect_steps();
    let attempt = first_miss + misses;
    let expired = attempt > until;
    let mut reload = Reload::default();
    let mut log = vec![];
    let mut bytes = vec![];
    // The step clock advances only on a successful commit. Even a slow hello
    // cannot move the first recovered input to the far side of the window.
    for t in 0..=attempt + LIMITS.grace_steps + 1 {
        if t == first_miss {
            assert!(reload.request(t, seats[last].missing));
        }
        if t == attempt {
            let seat = &seats[last];
            assert_eq!(seat.missing, u64::from(misses));
            assert_eq!(seat.ack, u64::from(first_miss));
            assert_eq!(a.is_dnf(seat.id)?, expired);
            assert_eq!(reload.request(t, seat.missing), t < until);
            assert_eq!(reload.until, until);
            for id in [count, 0] {
                let snap =
                    rt.block_on(crate::room::tests::reconnect_at_step(&mut a, &seats, id))?;
                if id != 0 && expired {
                    assert!(snap.is_none());
                    continue;
                }
                let snap = snap.unwrap();
                assert_eq!(snap.end, t);
                check_view(&snap, id, last, expired, u64::from(first_miss), rules, None)?;
                if id != 0 {
                    reload.on_admission();
                }
            }
        }

        let mut inputs = vec![];
        let mut mask = 0;
        for (i, seat) in seats.iter_mut().enumerate() {
            if a.is_dnf(seat.id)? {
                continue;
            }
            if t < first_miss || (i != last && t <= attempt) {
                seat.future.insert(t, Controls::default());
            } else if t == attempt {
                let mut sender = InputSender::default();
                let reset = action::RESET as u8 * 2;
                sender.push(t, Controls(1, vec![reset + 1, reset]));
                let packet = sender.packet(race, seat.id.0)?;
                assert!(seat.receive(&packet));
                assert!(!seat.receive(&packet));
                assert_eq!(seat.ack, u64::from(first_miss));
            }
            let due = seat.due()?;
            if i == last && reload.active(t, seat.missing, due.is_some()) {
                mask |= 1 << i;
            }
            inputs.extend(due);
        }
        let protected = (first_miss + LIMITS.grace_steps..attempt.min(until)).contains(&t);
        assert_eq!(mask, if protected { 1 << last } else { 0 });
        let batch = a.advance_reconnecting(race, u64::from(t) + 1, &inputs, mask)?;
        let world = World::capture(&a);
        log.push(record::Step::capture(&a, &batch, mask, &world, &mut bytes)?);
        for seat in &mut seats {
            seat.commit();
        }
        if (first_miss..=attempt).contains(&t) {
            assert_eq!(a.is_dnf(seats[last].id)?, expired && t >= until);
            assert!(seats[..last].iter().all(|s| s.ack == u64::from(t) + 1));
        }
        if t == attempt {
            let ack = if expired {
                u64::from(first_miss)
            } else {
                u64::from(t) + 1
            };
            assert_eq!(seats[last].ack, ack);
            if expired {
                assert!(matches!(batch[last].decision, Decision::Neutral));
            } else {
                assert!(matches!(batch[last].decision, Decision::Received(seq) if seq == ack));
                assert_eq!(batch[last].held, 1);
            }
            let update = Broadcast::new(&a, &seats, 0, world);
            for driver in [Some(if expired { 0 } else { last }), None] {
                let mut snap = update.snapshot(&a, driver, true, true);
                snap.frames = a.frames().to_vec();
                check_view(
                    &snap,
                    driver.map_or(0, |i| i as u8 + 1),
                    last,
                    expired,
                    ack,
                    rules,
                    None,
                )?;
            }
        }
    }
    // Stop every remaining driver together so the final step and complete
    // retirement list have independent expectations for each gap.
    let pending = a.pending().ok_or("missing settlement")?;
    let result = rules.finish(&pending, a.award_bonuses());
    assert_eq!(result.steps, attempt + LIMITS.grace_steps + 2);
    assert_eq!(result.dnf, (1..=u64::from(count)).collect::<Vec<_>>());
    assert!(result.ranked.is_empty());
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    std::fs::create_dir(&root)?;
    let _scratch = Scratch(root.clone());
    let path = root.join("results.wal");
    let mut store = wal::Wal::open(&path)?;
    a.acknowledge(store.commit_room(pending, &result)?)?;
    drop(store);
    // Recover a staged result after losing just the commit line, then
    // reopen the repaired journal to guard against duplicate receipts.
    let journal = std::fs::read_to_string(&path)?;
    let (staged, _) = journal.split_once("commit ").ok_or("missing WAL commit")?;
    std::fs::write(&path, staged)?;
    for _ in 0..2 {
        let recovered = wal::Wal::open(&path)?;
        assert_eq!(recovered.receipts().collect::<Vec<_>>(), [(race, &result)]);
    }
    assert_eq!(std::fs::read_to_string(&path)?, journal);
    record::save(root.to_str().unwrap(), &m, rules, log, &result)?;
    let replay = root.join("race.okr");
    let taps = record::reset_edges(&replay)?;
    if expired {
        assert!(taps.is_empty());
    } else {
        assert_eq!(taps, [(last, true), (last, false)]);
    }
    record::verify(replay.to_str().unwrap(), source.clone())?;
    eprintln!(
        "verified track={track} seats={count} misses={misses} steps={} result={}",
        result.steps,
        transport::fingerprint(&serde_json::to_vec(&result)?)
    );
    let mut snap = Broadcast::new(&a, &seats, 0, World::capture(&a)).snapshot(&a, None, true, true);
    snap.frames = a.frames().to_vec();
    check_view(&snap, 0, last, true, 0, rules, Some(&result))
}

fn check_view(
    snap: &NetworkSnapshot,
    seat: u8,
    last: usize,
    retired: bool,
    ack: u64,
    rules: &Rules,
    result: Option<&Finish>,
) -> Outcome<()> {
    if seat == 0 {
        assert!(snap.history.is_empty());
        assert_eq!(snap.held, 0);
        assert!(snap.cars.iter().all(|car| car.2 == 0));
    } else {
        assert_eq!(snap.cars[last].2, ack);
    }
    let (tx, rx) = watch::channel(None);
    let mut sink = FrameSink::new(
        tx,
        last + 1,
        rules.items.as_ref().map(|r| r.boxes.len()),
        None,
    );
    sink.baseline(snap, seat)?;
    sink.flush()?;
    if let Some(result) = result {
        sink.receipt(result.clone())?;
    }
    let frame = rx.borrow();
    let shown = frame.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(shown.step, snap.end);
    assert_eq!(shown.receipt.as_ref(), result);
    assert_eq!(
        shown.status.dnf,
        std::array::from_fn(|i| {
            if result.is_some() {
                i <= last
            } else {
                i == last && retired
            }
        })
    );
    Ok(())
}
