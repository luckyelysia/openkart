use super::*;
use openkart_race_host::{AudioFrame, FrameObservation};

fn cue(frame: &RolloutFrame) -> (u32, u32) {
    let obs = FrameObservation {
        booster_state: frame.booster_state,
        ..Default::default()
    };
    let audio = AudioFrame::from_room_driver(&obs, 1, Some(frame));
    (audio.dual_boost, audio.boost_state)
}

#[test]
#[ignore = "P3563 and QUIC loopback"]
fn second_driver_predicts_dual_edges_and_cold_views_recover_them() -> Outcome<()> {
    let rt = runtime()?;
    let race = RaceId(82);
    let rules: Rules = serde_json::from_str(r#"{"rider":{"kart":"dragonSaberX"}}"#)?;
    let data = Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?);
    let load = || prepare(&rules, data.clone(), "desert_I01", 2, race).map(|(_, grid)| grid);
    let mut grid = load()?;
    let m = grid.manifest().clone();
    record::start_loaded(&mut grid, &m)?;
    let mut seats = m
        .roster
        .entries()
        .iter()
        .map(|e| Seat::new(&m.roster, e.participant, POLICY))
        .collect::<Result<Vec<_>, _>>()?;
    let open = || -> Outcome<_> {
        let (tx, keys) = mpsc::sync_channel(4);
        let (frames, rx) = watch::channel(None);
        let display = Display::native(
            load()?,
            Output {
                first_poll: None,
                manifest: Default::default(),
                lobby_ready: watch::Sender::new(None),
                keys,
                frames,
            },
        )?;
        Ok((display, tx, rx))
    };
    let (mut display, keys, view) = open()?;
    let mut driver = FollowDriver::default();
    let mut ready = false;
    for tick in 0..1800 {
        let mut action = Action::default();
        if tick > 0 {
            let o = grid.observe(seats[1].id)?;
            let x = o.ahead[1].or(o.ahead[0]).map_or(0., |p| p[0]);
            let turn = o.ahead[2].map_or(0., |p| p[0]);
            let f = grid.frames()[1];
            action = Action {
                forward: tick >= 188,
                left: x > 1.6,
                right: x < -1.6,
                drift: o.speed_kmh > 100. && turn.abs() > 7. && x.abs() > 1.5 && tick % 50 > 12,
                boost: f.slots[0] == 6. && !f.slot_disabled[0] && tick % 8 == 0,
                ..Default::default()
            };
            if f.booster_state == 3 && tick % 3 == 0 {
                let s = rt
                    .block_on(crate::room::tests::reconnect_at_step(&mut grid, &seats, 2))?
                    .unwrap();
                assert_eq!((s.owner, s.end), (2, tick));
                assert!(s.ahead.is_some());
                display.baseline(&s, 2)?;
            }
        }
        keys.send(Transition::Held(action.mask()))
            .map_err(|_| "lost input")?;
        driver.update(tick, seats[1].held, tick + 1, 0., false, Some(&mut display))?;
        let row = [Controls::default(), driver.pending[&tick].clone()];
        let mut inputs = vec![];
        for (seat, command) in seats.iter_mut().zip(&row) {
            seat.future.insert(tick, command.clone());
            inputs.extend(seat.due()?);
        }
        grid.advance(race, u64::from(tick) + 1, &inputs)?;
        for seat in &mut seats {
            seat.commit();
        }
        let actual = grid.frames()[1];
        let edge = (!ready && actual.motion.is_some_and(|motion| motion.dual_ready))
            || actual.booster_state == 10;
        if edge {
            // The live client has only the preceding step's applied inputs.
            display.forecast(&driver, 2)?;
            display.output.as_mut().unwrap().flush()?;
            let shown = view.borrow().as_ref().unwrap().as_ref().unwrap().clone();
            assert!(shown.step <= tick);
            assert_eq!(shown.frames[1].pose_clock.unwrap().0, tick + 1);
            assert!(shown.frames[0].pose_clock.is_none());
            assert_eq!(cue(&shown.frames[0]), (0, 0));
            let expected = if ready { (0, 10) } else { (6, 3) };
            assert_eq!(cue(&actual), expected);
            assert_eq!(cue(&shown.frames[1]), expected);

            // A new client has no applied history and must keep the received pose.
            let s = rt
                .block_on(crate::room::tests::reconnect_at_step(&mut grid, &seats, 2))?
                .unwrap();
            let (mut cold, _tx, rx) = open()?;
            cold.baseline(&s, 2)?;
            let mut resumed = FollowDriver::default();
            resumed.update(s.end, s.held, s.end + 1, 0., false, Some(&mut cold))?;
            cold.forecast(&resumed, 2)?;
            cold.output.as_mut().unwrap().flush()?;
            let received = rx.borrow();
            let frame = received.as_ref().unwrap().as_ref().unwrap();
            assert_eq!(frame.step, tick + 1);
            assert_eq!(frame.frames[1].pose_clock, None);
            assert_eq!(cue(&frame.frames[1]), expected);
            assert_eq!(cue(&frame.frames[0]), (0, 0));
            eprintln!(
                "second driver baseline={} edge={} cue={expected:?}",
                shown.step, frame.step
            );
            if ready {
                return Ok(());
            }
            ready = true;
        }
        display.applied(2, tick, 0, &row.map(Some));
    }
    Err("missing second driver dual burst".into())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "P3563 desktop binding and QUIC loopback"]
fn second_driver_restarts_bound_after_live_prediction() -> Outcome<()> {
    let root = std::env::temp_dir().join(transport::fingerprint(&transport::random()?));
    let _scratch = Scratch(root.clone());
    let data = Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?);
    let rules: Rules = serde_json::from_str(
        r#"{"teams":[1,2],"riders":[{"kart":"protoXM"},{"kart":"dragonSaberX"}]}"#,
    )?;
    let track = "desert_I01";
    let (tx, rx) = mpsc::channel();
    let dir = root.clone();
    let pack = data.clone();
    let config = rules.clone();
    let server = std::thread::spawn(move || {
        serve(
            &config,
            "127.0.0.1:0",
            2,
            track,
            pack,
            dir.to_str().unwrap(),
            &|addr| tx.send(addr).unwrap(),
        )
    });
    let addr = rx.recv_timeout(Duration::from_secs(60))?.to_string();
    let join = |name: &str, returning: bool| -> Outcome<NativeClient> {
        let file = root.join(format!("{name}.json"));
        let invite: Invite = serde_json::from_slice(&std::fs::read(&file)?)?;
        let pin = transport::fingerprint(&invite.cert);
        if returning {
            prepare_reconnect(&addr, &file, &pin)?;
        }
        let mut client =
            NativeClient::with_source(&addr, track, data.clone(), &file, &pin, rules.clone())?;
        assert_eq!(client.reconnecting(), returning);
        if client.seat() == 2 {
            bind_desktop(&mut client)?;
        }
        client.start()?;
        Ok(client)
    };
    let wait = |client: &mut NativeClient, step: u32| -> Outcome<NativeFrame> {
        let limit = Instant::now() + Duration::from_secs(40);
        while Instant::now() < limit {
            if let Some(f) = client.poll()? {
                if f.step >= step || f.receipt.is_some() {
                    return Ok(f);
                }
            }
            sleep(Duration::from_millis(5));
        }
        Err("missing native update".into())
    };
    let mut one = join("1", false)?;
    let mut watch = join("watch", false)?;
    let mut two = join("2", false)?;
    two.drive(1)?;
    let before = wait(&mut two, 270)?;
    assert_eq!(before.status.team, Some(2));
    assert_eq!(before.frames[0].pose_clock, None);
    assert!(before.frames[1].pose_clock.unwrap().0 > before.step);
    assert!(before.frames[1].speed_kmh > before.frames[0].speed_kmh + 5.);
    let manifest = two.manifest().unwrap().clone();
    assert_eq!(wait(&mut one, before.step)?.status.team, Some(1));
    drop(two);
    let file = root.join("2.json");
    let previous = std::fs::read(&file)?;
    let gap = wait(&mut watch, before.step + 12)?;
    let mut resumed = join("2", true)?;
    assert_eq!(std::fs::read(&file)?, previous);
    assert!(resumed.manifest().is_none());
    let cold = wait(&mut resumed, gap.step + 1)?;
    assert_ne!(std::fs::read(file)?, previous);
    assert_eq!(resumed.manifest(), Some(&manifest));
    assert_eq!(cold.status.team, Some(2));
    assert!(cold
        .frames
        .iter()
        .all(|f| f.pose_clock.is_none() && f.team_nitro.is_some()));
    assert!(cold.frames[1].elapsed_ms > before.frames[1].elapsed_ms);
    resumed.drive(
        Action {
            forward: true,
            left: true,
            ..Default::default()
        }
        .mask(),
    )?;
    let live = wait(&mut resumed, cold.step + 55)?;
    let witnessed = wait(&mut watch, live.step)?;
    for f in [&live, &witnessed] {
        assert!(f.receipt.is_none());
        assert_eq!(f.frames[1].pose_clock, None);
        assert!(f.frames[1].speed_kmh > 5.);
        assert!(f.frames[0].speed_kmh < 5.);
        assert_ne!(f.frames[1].forward, cold.frames[1].forward);
    }
    eprintln!(
        "second driver predicted={} gap={} cold={} live={}",
        before.step, gap.step, cold.step, live.step
    );
    resumed.reset()?;
    wait(&mut resumed, live.step + 40)?;
    drop((one, resumed));
    let receipt = wait(&mut watch, u32::MAX)?.receipt.unwrap();
    assert_eq!(receipt.dnf, vec![1, 2]);
    server.join().unwrap()?;
    assert_eq!(
        record::reset_edges(&root.join("race.okr"))?,
        [(1, true), (1, false)]
    );
    record::verify(root.join("race.okr").to_str().unwrap(), data)
}
