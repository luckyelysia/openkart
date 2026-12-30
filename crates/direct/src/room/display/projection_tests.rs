use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated ghost storage"]
fn accepted_projection_matrix() -> Outcome<()> {
    use openkart_race_host::items::Item;
    use tokio::sync::watch;
    let race = RaceId(42);
    let data = Source::legacy(std::env::var("OPENKART_TEST_P3563_DATA")?);
    let rules: Rules = serde_json::from_str(
        r#"{"rider":{"kart":"cotton5","character":"bazzi"},"items":{"seed":88,"boxes":[[142.5,27.0,-527.5],[142.5,27.0,-527.6]]}}"#,
    )?;
    let load = || prepare(&rules, data.clone(), "village_R01", 2, race).map(|(_, g)| g);
    let mut host = load()?;
    let m = host.manifest().clone();
    record::start_loaded(&mut host, &m)?;
    let mut seats = m
        .roster
        .entries()
        .iter()
        .map(|e| Seat::new(&m.roster, e.participant, POLICY))
        .collect::<Result<Vec<_>, _>>()?;
    // Sample the last ordinary baseline and the first two overlapping ones.
    let mut prior = None;
    let mut history = vec![];
    let mut samples = vec![];
    for t in 0..310u32 {
        let mut inputs = vec![];
        let mut row = vec![];
        for (i, s) in seats.iter_mut().enumerate() {
            let cmd = Controls(u8::from(t >= 204 - 9 * i as u32), vec![]);
            row.push(Some(cmd.clone()));
            s.future.insert(t, cmd);
            inputs.extend(s.due()?);
        }
        history.push(row);
        host.advance(race, u64::from(t) + 1, &inputs)?;
        for seat in &mut seats {
            seat.commit();
        }
        if host.steps() % 3 != 0 {
            continue;
        }
        let w = World::capture(&host);
        let pending = w.items.as_ref().unwrap().view.pickup_prefix.is_some();
        let mut s = Broadcast::new(&host, &seats, 0, w).snapshot(&host, Some(0), true, true);
        s.frames.extend_from_slice(host.frames());
        let obs = host.observe(seats[0].id)?;
        s.ahead = Some(std::array::from_fn(|j| obs.ahead[j].map(|point| point[0])));
        if !pending {
            prior = Some(s);
            continue;
        }
        samples.push(s);
        if samples.len() == 2 {
            break;
        }
    }
    assert_eq!(samples.len(), 2);
    let prior = prior.unwrap();
    eprintln!("BASE {} {} {}", prior.end, samples[0].end, samples[1].end);
    let mut failures = vec![];
    for case in [
        "equal",
        "legacy",
        "slot",
        "uid",
        "last",
        "cooldown",
        "contact",
        "prefix",
        "lost",
        "known",
        "remote_empty",
        "other_driver",
        "state",
    ] {
        let (frames, rx) = watch::channel(None);
        let mut d = Display::open(
            load()?,
            None,
            Some(native::FrameSink::new(frames, 2, Some(2), None)),
        )?;
        let mut s = samples[1].clone();
        for (step, row) in history.iter().enumerate() {
            d.applied(1, step as u32, 0, row);
            if step as u32 + 1 == prior.end {
                d.baseline(&prior, 1)?;
                let mut warm = FollowDriver::default();
                warm.update(prior.end, prior.held, prior.end + 9, 0., true, Some(&mut d))?;
                d.forecast(&warm, 1)?;
                d.output.as_mut().unwrap().flush()?;
                assert!(rx.borrow().as_ref().unwrap().as_ref().unwrap().frames[0]
                    .pose_clock
                    .is_some());
            }
            if step as u32 + 1 == samples[0].end && matches!(case, "lost" | "known") {
                d.baseline(&samples[0], 1)?;
                assert!(d.grid.is_some());
            }
        }
        assert_eq!(
            s.world.as_ref().unwrap(),
            &World::capture(d.grid.as_ref().unwrap())
        );
        let w = s.world.as_mut().unwrap();
        let it = w.items.as_mut().unwrap();
        // Combine each gameplay difference with an omitted legacy field.
        if !matches!(case, "equal" | "prefix" | "known" | "remote_empty") {
            it.view.pickup_prefix = None;
        }
        let different = |v: Option<u8>| if v == Some(10) { Some(8) } else { Some(10) };
        match case {
            "uid" => {
                assert!(it.cars[0].slot.is_some() && it.cars[0].item_uid.is_none());
                it.cars[0].item_uid = std::num::NonZeroU32::new(u32::MAX);
            }
            "slot" => {
                it.cars[0].slot = if it.cars[0].slot == Some(Item::Shield) {
                    Some(Item::Banana)
                } else {
                    Some(Item::Shield)
                }
            }
            "last" => it.view.pickups[0] = different(it.view.pickups[0]),
            "cooldown" => it.ready[0] += 1,
            "contact" => w.contacts.push((u64::from(s.end) << 32, [0, 1])),
            "prefix" => {
                let p = &mut it.view.pickup_prefix.as_mut().unwrap()[0][0];
                *p = different(*p)
            }
            "other_driver" => it.cars[1].slot = Some(Item::Shield),
            "state" => s.state.position[0] += 1.,
            "remote_empty" => it.view.pickup_prefix.as_mut().unwrap()[0].clear(),
            _ => {}
        }
        let packet: NetworkSnapshot = serde_json::from_slice(&serde_json::to_vec(&s)?)?;
        assert!(!d.guesses.is_empty());
        d.baseline(&packet, 1)?;
        let flushed_guesses = d.guesses.len();
        let mut driver = FollowDriver::default();
        driver.update(s.end, s.held, s.end + 2, 0., true, Some(&mut d))?;
        d.forecast(&driver, 1)?;
        d.output.as_mut().unwrap().flush()?;
        let got = rx.borrow();
        let frame = got.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(frame.step, s.end);
        assert_eq!(
            frame.status.item_view.as_ref(),
            Some(&packet.world.as_ref().unwrap().items.as_ref().unwrap().view)
        );
        let kept = d.grid.is_some();
        let pose = frame.frames[0].pose_clock.is_some();
        eprintln!(
            "CHECK {case} step={} kept={kept} remaining={flushed_guesses} guesses={} pose={pose}",
            s.end,
            d.guesses.len()
        );
        assert_eq!(kept, pose);
        if !kept {
            assert_eq!(flushed_guesses, 0, "{case}");
        }
        assert_eq!(kept, !d.guesses.is_empty());
        if kept != matches!(case, "equal" | "legacy" | "known") {
            failures.push(case);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}
