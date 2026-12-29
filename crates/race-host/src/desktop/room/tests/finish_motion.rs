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

// Both seats submit inputs; only the first one drives. Use the authority's
// actual crossing and deadline rather than manufacturing a finish frame.
fn race_feed(data: &std::path::Path, options: RaceOptions, focus: usize) -> Result<Feed, String> {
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
    let mut room = prepared.authority(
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

#[test]
#[ignore = "requires a graphics adapter and P3563"]
fn finish_motion_reaches_the_mounted_driver() -> Result<(), String> {
    const CHILD: &str = "OPENKART_FINISH_MOTION_CHILD";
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
        let (pack, _) = RacePack::discover_for_race(
            &data,
            Region::Cn,
            Some([TRACK, KART, "bazzi"]),
            &mut |_| {},
        )?;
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
        let mut count = 0;
        while let Some(mut update) = feed.poll(&mut app.input, scene.room().observer.as_mut())? {
            let ranks = update.receipt.as_deref();
            let outcome = scene.room().accept(&mut update.frames, ranks, feed, &names);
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
            let motion = scene.legacy()?.item_driver_motion(g, focus)?;
            match (focus, count) {
                (0, 1) => assert_eq!(motion, 12),
                (1, 2) => assert_eq!(motion, 13),
                (_, 0) | (1, 1) => assert!(!matches!(motion, 12 | 13)),
                _ => {}
            }
            count += 1;
        }
        assert_eq!(count, 3);
        app.release_candidate();
        gpu = app.entry_renderer.take().unwrap();
    }
    Ok(())
}
