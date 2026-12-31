use crate::desktop::{
    room_pets::Feed, BevyRenderer, Desktop, DesktopOptions, Race, ViewportMetrics,
};
use crate::{
    authority::{Limits, MemoryResults},
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::{feed::FieldUpdate, Action, FieldStatus},
    InputEdge, PreparedRace, RaceMode, RaceOptions, RacePack, Region,
};
const TRACK: &str = "village_R01";
const KART: &str = "dragonSaberX";
const SIZE: [u32; 2] = [640, 360];

fn two_seat_room(
    data: &std::path::Path,
    options: &RaceOptions,
) -> Result<(RaceId, crate::authority::Authority), String> {
    let mut prepared = PreparedRace::load_room_driver(
        data,
        TRACK,
        KART,
        "bazzi",
        options.clone(),
        Region::Cn,
        None,
    )?;
    let id = RaceId(42);
    let mut roster = Roster::new(
        id,
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
            })
            .collect(),
    )?;
    if options.mode == RaceMode::SpeedTeam {
        roster = roster.with_teams(vec![1, 2])?;
    }
    let room = prepared.authority(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 30,
            grace_steps: 4,
            first_finish_steps: None,
            finish_steps: 12,
        },
    )?;
    Ok((id, room))
}

// Both seats submit inputs; only the first one drives. Use the authority's
// actual crossing and deadline rather than manufacturing a finish frame.
fn race_feed(data: &std::path::Path, options: RaceOptions, focus: usize) -> Result<Feed, String> {
    let (id, mut room) = two_seat_room(data, &options)?;
    let manifest = room.manifest().clone();
    room.begin_loading(0)?;
    for seat in manifest.roster.entries() {
        room.loaded(0, id, seat.participant, &manifest)?;
    }
    let mut prev = Action::default();
    let mut updates = vec![];
    while room.pending().is_none() && room.steps() < 10000 {
        let tick = u64::from(room.steps());
        let x = if tick == 0 {
            0.
        } else {
            let obs = room.observe(ParticipantId(1))?;
            obs.ahead[1]
                .or(obs.ahead[0])
                .or(obs.ahead[2])
                .unwrap_or_default()[0]
        };
        let held = Action {
            forward: tick > 0,
            left: x > 2.,
            right: x < -2.,
            ..Default::default()
        };
        let inputs = [
            StepInput::from_edges(
                id,
                ParticipantId(1),
                tick,
                tick,
                held,
                held.edges(prev, &mut [InputEdge::default(); 8]),
            )?,
            StepInput::from_edges(id, ParticipantId(2), tick, tick, Action::default(), &[])?,
        ];
        prev = held;
        room.advance(id, tick + 1, &inputs)?;
        if tick == 250
            || room.frames()[0].finish_ms.is_some() && updates.len() == 1
            || room.pending().is_some()
        {
            let mut status = FieldStatus {
                team: manifest.roster.teams().map(|teams| teams[focus]),
                ..Default::default()
            };
            let receipt = if let Some(results) = room.pending() {
                let receipt = MemoryResults::default().commit(results)?;
                let result = room.acknowledge(receipt)?.results();
                assert_eq!(result.dnf, vec![ParticipantId(2)]);
                assert_eq!(result.finishers.len(), 1);
                status.scores = result.teams.clone();
                let mut ranks = vec![None; 2];
                for f in &result.finishers {
                    ranks[f.slot as usize] = f.rank;
                }
                for entry in manifest.roster.entries() {
                    status.dnf[entry.slot as usize] = result.dnf.contains(&entry.participant);
                }
                Some(ranks)
            } else {
                None
            };
            updates.push(FieldUpdate {
                step: room.steps(),
                frames: room.frames().to_vec(),
                receipt,
                status,
            });
            if room.receipt().is_some() {
                break;
            }
        }
    }
    assert_eq!(updates.len(), 3);
    Ok(Feed {
        manifest,
        updates: updates.into_iter(),
    })
}

fn run_in_child() -> bool {
    const CHILD: &str = "OPENKART_ROOM_MOTION_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                std::thread::current().name().unwrap(),
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return true;
    }
    false
}

#[test]
#[ignore = "requires a graphics adapter and P3563"]
fn mounted_speed_race_ui_shortcut() -> Result<(), String> {
    use crate::desktop::{ElementState, KeyCode, PhysicalKey};
    if run_in_child() {
        return Ok(());
    }
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let options = RaceOptions {
        mode: RaceMode::SpeedSolo,
        ..RaceOptions::new(1)
    };
    let feed = race_feed(&data, options.clone(), 0)?;
    let (pack, _) =
        RacePack::discover_for_race(&data, Region::Cn, Some([TRACK, KART, "bazzi"]), &mut |_| {})?;
    let mut race =
        Race::load_room_from_pack(pack, TRACK, KART, "bazzi", options, None, &mut |_| {})?;
    race.follow_field(2, Some(0), feed)?;
    let mut app = crate::desktop::tests::mount_offscreen_race(race, SIZE)?;
    app.send_display(crate::desktop::RaceDisplayEvent::FramePresented);
    let i = PhysicalKey::Code(KeyCode::KeyI);
    assert!(app.display.plan().input_active);
    assert!(!app.input.is_bound(KeyCode::KeyI));
    for (phase, state, repeat, reduced) in [
        (1, ElementState::Pressed, false, false),
        (2, ElementState::Pressed, true, false),
        (2, ElementState::Pressed, false, true),
        (2, ElementState::Released, false, true),
        (2, ElementState::Pressed, false, true),
        (2, ElementState::Pressed, false, false),
        (3, ElementState::Pressed, false, false),
    ] {
        app.session.as_mut().unwrap().last.phase = phase;
        app.keyboard_input(i, state, repeat, 0.)?;
        assert_eq!(
            app.world.as_mut().unwrap().legacy()?.hud.reduced_speed_ui(),
            reduced
        );
        assert!(app.input.pending_edges.is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "requires a graphics adapter and P3563"]
fn finish_motion_reaches_the_mounted_driver() -> Result<(), String> {
    if run_in_child() {
        return Ok(());
    }
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(SIZE, true)).map_err(|e| e.to_string())?;
    for (mode, focus) in [
        (RaceMode::SpeedSolo, 0),
        (RaceMode::SpeedSolo, 1),
        (RaceMode::SpeedTeam, 0),
        (RaceMode::SpeedTeam, 1),
    ] {
        let options = RaceOptions {
            mode,
            ..RaceOptions::new(1)
        };
        let feed = race_feed(&data, options.clone(), focus)?;
        let (returned, motions) = draw_feed(&data, gpu, options, focus, feed, check_live_riders)?;
        gpu = returned;
        assert_eq!(motions.len(), 3);
        assert!(motions[0].iter().all(|m| !matches!(m, 12 | 13)));
        assert_eq!(motions[1][0], 12);
        assert!(!matches!(motions[1][1], 12 | 13));
        assert_eq!(motions[2][1], 13);
        for (count, motion) in motions.into_iter().enumerate() {
            let motion = motion[focus];
            match (focus, count) {
                (0, 1) => assert_eq!(motion, 12),
                (1, 2) => assert_eq!(motion, 13),
                (_, 0) | (1, 1) => assert!(!matches!(motion, 12 | 13)),
                _ => {}
            }
        }
    }
    Ok(())
}

fn draw_feed(
    data: &std::path::Path,
    gpu: BevyRenderer,
    options: RaceOptions,
    focus: usize,
    feed: Feed,
    mut inspect: impl FnMut(&mut BevyRenderer, u32),
) -> Result<(BevyRenderer, Vec<[u32; 2]>), String> {
    let mode = options.mode;
    let (pack, _) =
        RacePack::discover_for_race(data, Region::Cn, Some([TRACK, KART, "bazzi"]), &mut |_| {})?;
    let mut race =
        Race::load_room_from_pack(pack, TRACK, KART, "bazzi", options, None, &mut |_| {})?;
    race.follow_field(2, Some(focus), feed)?;
    let client = race.legacy_mut()?.pack.take_client()?;
    let mut app = Desktop::new(
        Some(race),
        DesktopOptions::new(SIZE[0], SIZE[1]),
        Some("room.png".into()),
        None,
    )?;
    app.mount_candidate(gpu, Some(client))?;
    let scene = app.world.as_mut().unwrap();
    scene.legacy()?.offscreen = true;
    let session = app.session.as_mut().unwrap();
    let race = app.race.as_mut().unwrap();
    let names = race.driver_names()?;
    let feed = race.feed.as_mut().unwrap();
    feed.start()?;
    let mut motions = Vec::new();
    while let Some(mut update) = feed.poll(&mut app.input, scene.room().observer.as_mut())? {
        let ranks = update.receipt.as_deref();
        let outcome = scene.room().accept(&mut update.frames, ranks, feed, &names);
        if let Some(ranks) = ranks {
            use openkart_race_hud::finish::FinishOutcome;
            let results = scene.room();
            assert_eq!(results.slot, Some(focus));
            assert_eq!(results.rows.len(), 2);
            for row in &results.rows {
                assert_eq!(row.rank, ranks[row.slot]);
                assert_eq!(row.finish.is_some(), row.rank.is_some());
            }
            if ranks.iter().all(Option::is_none) {
                assert_eq!(outcome, Some(FinishOutcome::MissedTarget));
                assert!(!results.on_podium(0) && !results.on_podium(1));
            } else {
                assert_eq!(
                    outcome,
                    Some(if focus == 0 {
                        FinishOutcome::BeatTarget
                    } else {
                        FinishOutcome::MissedTarget
                    })
                );
                assert!(results.on_podium(0) && !results.on_podium(1));
            }
        }
        let g = &mut session.engine;
        scene.project_drivers(
            g,
            &update.frames,
            update.step,
            focus,
            ranks,
            feed.status.dnf,
        )?;
        scene.set_rank_teams(feed.teams());
        session
            .last
            .project(&update.frames[0], update.step, ranks.is_some());
        session.last.finish_outcome = outcome;
        if let Some(items) = feed.items.as_mut() {
            scene
                .legacy()?
                .update_items(g, items, items.view.now, &session.last)?;
        }
        scene
            .draw(
                g,
                app.client.as_mut(),
                &session.last,
                0.,
                1,
                ViewportMetrics::from_physical(SIZE, 1.),
                (false, None),
            )
            .map_err(|e| e.to_string())?;

        inspect(g, update.step);
        let world = scene.legacy()?;
        if motions.is_empty() {
            let cards: &[u8] = match mode {
                RaceMode::SpeedTeam => &[0],
                RaceMode::SpeedSolo => &[],
                _ => &[0, 0],
            };
            world.hud.check_changer_hud(&session.last, cards);
        }
        motions.push([
            world.item_driver_motion(g, 0)?,
            world.item_driver_motion(g, 1)?,
        ]);
        if ranks.is_some() && feed.items.is_none() {
            let room = scene.room();
            assert!(room.native_pages);
            assert!(!room.advance(crate::desktop::room::Results::RACE_OVER_MS - 1.));
            assert_eq!(room.page(), None);
            // Expiry and dispatch are separate updates, even on a late frame.
            assert!(!room.advance(if focus == 0 { 1. } else { 33. }));
            assert_eq!(room.page(), None);
            assert!(!room.advance(16.));
            assert_eq!(room.page(), Some((false, 1.)));
            assert!(!room.advance(125.));
            assert_eq!(room.page(), Some((false, 0.5)));
        }
    }
    app.release_candidate();
    Ok((app.entry_renderer.take().unwrap(), motions))
}

fn contact_feed(data: &std::path::Path, options: RaceOptions, items: bool) -> Result<Feed, String> {
    let (id, mut room) = two_seat_room(data, &options)?;

    room.enable_car_contact()?;
    if items {
        room.enable_items(88, crate::desktop::room_pets::BOXES.to_vec())?;
    }
    let manifest = room.manifest().clone();
    room.begin_loading(0)?;
    for seat in manifest.roster.entries() {
        room.loaded(0, id, seat.participant, &manifest)?;
    }
    let mut prev = [Action::default(); 2];
    let mut updates = vec![];
    for tick in 1..=500 {
        let mut batch = Vec::new();
        for i in 0..2 {
            let held = Action {
                forward: items && tick > 204 - i * 9,
                boost: items && i == 0 && tick == 284,
                ..Default::default()
            };
            let edges = held
                .edges(prev[i as usize], &mut [InputEdge::default(); 8])
                .to_vec();
            prev[i as usize] = held;
            batch.push(StepInput::from_edges(
                id,
                ParticipantId(1 + i),
                tick - 1,
                tick - 1,
                held,
                &edges,
            )?);
        }
        let target = room.frames()[1];
        let close = |r: &mut crate::authority::Authority| {
            r.arrange_room_contact(
                0,
                std::array::from_fn(|k| target.position[k] - target.forward[k] * 2.1),
                std::array::from_fn(|k| target.velocity[k] + target.forward[k] * 70.),
            )
        };
        if !items && tick == 260 {
            close(&mut room)?;
        }
        if !items && tick == 340 {
            room.arrange_room_contact(1, target.position, target.right.map(|v| v * 80.))?;
        }
        // Find the actual rocket impact, then replay that step with a closing
        // car. This forces a fresh motion sample after contact resolution.
        let check = if items && tick > 284 {
            Some(room.checkpoint()?)
        } else {
            None
        };
        room.advance(id, tick, &batch)?;
        let hit = |r: &crate::authority::Authority| {
            r.items().is_some_and(|bank| {
                bank.events.iter().any(|e| {
                    e.target == 1
                        && e.outcome == crate::items::Outcome::Hit
                        && e.item == crate::items::Item::Rocket
                })
            })
        };
        if hit(&room) {
            assert!(room.contact_events().is_empty());
            let solo = room.frames()[1];
            assert!(solo.motion.is_some());
            room.restore(&check.unwrap())?;
            close(&mut room)?;
            room.advance(id, tick, &batch)?;
            assert!(hit(&room));
            assert_eq!(room.contact_events().len(), 1);
            assert_eq!(room.frames()[1].motion, solo.motion);
            assert_eq!(room.frames()[1].crashes, solo.crashes);
        }
        let pair = room.contact_events().len() == 1;
        let wall = room.frames()[1].crashes > target.crashes;
        if !items && tick == 260 {
            assert!(pair && !wall);
            assert!(room.frames()[1].velocity.iter().any(|v| v.abs() > 20.));
            assert_ne!(room.frames()[1].velocity, target.velocity);
        }
        if tick == 259 || pair || wall || hit(&room) {
            updates.push(FieldUpdate {
                step: room.steps(),
                frames: room.frames().to_vec(),
                receipt: None,
                status: FieldStatus {
                    item_view: room.items().map(|v| v.presentation()),
                    ..Default::default()
                },
            });
        }
        if wall || hit(&room) {
            assert_eq!(hit(&room), items);
            assert_ne!(wall, items);
            break;
        }
    }
    assert_eq!(updates.last().unwrap().step, room.steps());
    Ok(Feed {
        manifest,
        updates: updates.into_iter(),
    })
}

#[test]
#[ignore = "requires a graphics adapter and P3563"]
fn projected_contacts_keep_the_peer_wall_motion_independent() -> Result<(), String> {
    if run_in_child() {
        return Ok(());
    }
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(SIZE, true)).map_err(|e| e.to_string())?;

    for items in [false, true] {
        let options = RaceOptions {
            mode: if items {
                RaceMode::ItemSolo
            } else {
                RaceMode::SpeedSolo
            },
            ..RaceOptions::new(1)
        };
        let feed = contact_feed(&data, options.clone(), items)?;
        let (returned, motions) = draw_feed(&data, gpu, options, 0, feed, |_, _| {})?;
        gpu = returned;
        assert_eq!(motions.len(), if items { 2 } else { 3 });
        for frame in &motions[..2] {
            assert!(frame.iter().all(|m| !matches!(m, 10 | 11)), "{motions:?}");
        }
        if !items {
            assert!(!matches!(motions[2][0], 10 | 11));
            assert_eq!(motions[2][1], 10);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires a graphics adapter and P3563"]
fn projected_transform_completes_on_the_fast_peer_only() -> Result<(), String> {
    const CHILD: &str = "OPENKART_PROJECTED_TRANSFORM";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                std::thread::current().name().unwrap(),
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return Ok(());
    }
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let gpu = pollster::block_on(BevyRenderer::offscreen(SIZE, true)).map_err(|e| e.to_string())?;

    let options = RaceOptions {
        mode: RaceMode::SpeedSolo,
        speed: crate::SpeedGrade::S4,
        ..RaceOptions::new(1)
    };
    let (id, mut room) = two_seat_room(&data, &options)?;
    let manifest = room.manifest().clone();
    room.begin_loading(0)?;
    for seat in manifest.roster.entries() {
        room.loaded(0, id, seat.participant, &manifest)?;
    }
    let mut updates = vec![];
    for tick in 1..=304 {
        let batch = [1, 2].map(|i| {
            StepInput::from_edges(
                id,
                ParticipantId(i),
                tick - 1,
                tick - 1,
                Action::default(),
                &[],
            )
            .unwrap()
        });
        if tick >= 260 {
            let target = room.frames()[1];
            room.arrange_room_contact(1, target.position, target.forward.map(|v| v * 80.))?;
        }
        room.advance(id, tick, &batch)?;
        if matches!(tick, 259 | 260 | 303 | 304) {
            let frames = room.frames().to_vec();
            assert_eq!(frames[1].speed_kmh > 250., tick >= 260);
            assert!(frames[0].speed_kmh < 1.);
            updates.push(FieldUpdate {
                step: room.steps(),
                frames,
                receipt: None,
                status: FieldStatus::default(),
            });
        }
    }
    let feed = Feed {
        manifest,
        updates: updates.into_iter(),
    };
    let (_, drawn) = draw_feed(&data, gpu, options, 0, feed, |g, step| {
        let info: serde_json::Value =
            serde_json::from_str(&g.scene_resource_stats().unwrap()).unwrap();
        let view = info["preparedViews"][0]["view"].as_u64().unwrap() as u32;
        let states = [0, 1].map(|actor| g.map_actor_state(view, actor, 10).unwrap());
        assert_eq!(states[0][0], 0.);
        // Room frames are 16 ms apart. The two samples bracketing completion
        // are 688 and 704 ms after the moving peer entered its transition.
        let expected = match step {
            259 => 0.,
            260 | 303 => {
                assert_eq!(states[1][2], 700.);
                1.
            }
            304 => 2.,
            _ => panic!("unexpected draw step {step}"),
        };
        assert_eq!(states[1][0], expected, "step={step}");
    })?;
    assert_eq!(drawn.len(), 4);
    Ok(())
}

fn check_live_riders(g: &mut BevyRenderer, step: u32) {
    let info: serde_json::Value = serde_json::from_str(&g.scene_resource_stats().unwrap()).unwrap();
    let view = info["preparedViews"][0]["view"].as_u64().unwrap() as u32;
    for actor in [0, 1] {
        let mask = g.map_actor_state(view, actor, 7).unwrap();
        assert!(mask.contains(&1.), "step {step}, actor {actor}");
        assert!(!g.map_actor_state(view, actor, 9).unwrap().is_empty());
    }
}

#[test]
#[ignore = "requires a graphics adapter and P3563"]
fn projected_speed_retirements_keep_both_riders_visible() -> Result<(), String> {
    if run_in_child() {
        return Ok(());
    }
    let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(SIZE, true)).map_err(|e| e.to_string())?;
    for (mode, focus) in [(RaceMode::SpeedSolo, 0), (RaceMode::SpeedTeam, 1)] {
        let options = RaceOptions {
            mode,
            ..RaceOptions::new(1)
        };
        let (id, mut room) = two_seat_room(&data, &options)?;
        let manifest = room.manifest().clone();
        room.begin_loading(0)?;
        for seat in manifest.roster.entries() {
            room.loaded(0, id, seat.participant, &manifest)?;
        }
        let mut updates = Vec::new();
        // Drop the two input streams separately. The first retirement alone
        // must not publish a result or remove either mounted live driver.
        for tick in 1..=264 {
            let mut batch = Vec::new();
            for (driver, stop) in [(1, 250), (2, 260)] {
                if tick < stop {
                    batch.push(StepInput::from_edges(
                        id,
                        ParticipantId(driver),
                        tick - 1,
                        tick - 1,
                        Action::default(),
                        &[],
                    )?);
                }
            }
            room.advance(id, tick, &batch)?;
            if !matches!(tick, 253 | 254 | 264) {
                continue;
            }
            let mut status = FieldStatus {
                team: manifest.roster.teams().map(|teams| teams[focus]),
                scores: room.team_scores()?,
                ..Default::default()
            };
            for entry in manifest.roster.entries() {
                status.dnf[entry.slot as usize] = room.is_dnf(entry.participant)?;
            }
            assert_eq!(status.dnf[..2], [tick >= 254, tick == 264]);
            let receipt = if let Some(results) = room.pending() {
                let receipt = MemoryResults::default().commit(results)?;
                let result = room.acknowledge(receipt)?.results();
                assert_eq!(result.dnf, [ParticipantId(1), ParticipantId(2)]);
                assert!(result.finishers.is_empty());
                assert_eq!(crate::TeamScore::winner(&result.teams), None);
                Some(
                    manifest
                        .roster
                        .entries()
                        .iter()
                        .map(|seat| {
                            result
                                .finishers
                                .iter()
                                .find(|f| f.slot == seat.slot)
                                .and_then(|f| f.rank)
                        })
                        .collect(),
                )
            } else {
                None
            };
            assert_eq!(receipt.is_some(), tick == 264);
            updates.push(FieldUpdate {
                step: room.steps(),
                frames: room.frames().to_vec(),
                receipt,
                status,
            });
        }
        let feed = Feed {
            manifest,
            updates: updates.into_iter(),
        };
        let (returned, motions) = draw_feed(&data, gpu, options, focus, feed, check_live_riders)?;
        gpu = returned;
        assert_eq!(motions.len(), 3);
        for m in &motions[..2] {
            assert!(
                m.iter().all(|value| !matches!(value, 12 | 13)),
                "{motions:?}"
            );
        }
        assert_eq!(motions[2], [13, 13]);
    }
    Ok(())
}
