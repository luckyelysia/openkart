use super::*;
use crate::{
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    item_media::{Purpose, RaceItems},
    session::Action,
    EquipmentItem, InputEdge, NativeSession, PreparedRace, RaceEquipmentSelection, RaceMode,
    RaceOptions, Region,
};
use openkart_rules::race_items::{
    test_fixtures::{racer, NoCourse},
    Item::HoneyBee,
    ItemState, Outcome,
};

#[test]
#[ignore = "requires desktop GPU, OPENKART_SHOW_FLYING_PET=1 and OPENKART_TEST_P3563_DATA"]
fn room_bee_hits_reach_each_mounted_flying_pet_and_recover() -> Result<(), String> {
    crate::tests::run_item_gpu_test(check_bee_recovery)
}

fn check_bee_recovery() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let track = "village_R01";
    let mode = RaceMode::ItemSolo;
    let mut race = PreparedRace::load_room_driver(
        data.as_ref(),
        track,
        "dragonSaberX",
        "bazzi",
        RaceOptions {
            mode,
            ..RaceOptions::new(1)
        },
        Region::Cn,
        Some(RaceEquipmentSelection {
            flying_pet_id: Some(EquipmentItem::Id(1)),
            ..Default::default()
        }),
    )?
    .0;
    let mut client = race.legacy_mut()?.pack.take_client()?;
    let visuals = race.legacy()?.visuals.as_ref().unwrap();
    let dirs = track_texture_directories(&mut client, visuals.track.root(), track, false)?;

    // The room supplies a converted attack. Display order is camera, target,
    // sender, while the authoritative slot order is target, sender, camera.
    let sender = crate::item_tables::ItemTables::water_fly_sender(&mut client, false, HoneyBee)?;
    let boxes = [[0., 0., 0.], [0., 0., -10.]];
    let mut load = |purpose| {
        RaceItems::field_for_grid(
            &mut client,
            track,
            vec![1, sender, 1],
            &boxes,
            false,
            purpose,
        )
    };
    let bank = load(Purpose::Grid)?;
    let mut media = load(Purpose::Display)?.media;
    media.focus = 2;

    let size = [480, 270];
    let mut gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(msg)?;
    let mut extra = [(1, [0.; 3]), (2, [0.; 3])];
    let boot = race.bootstrap(
        &mut gpu,
        &mut client,
        visuals,
        0,
        true,
        Some(&dirs),
        &mut extra,
    )?;
    let names = ["target", "sender", "camera"].map(str::to_owned);
    let mut session = NativeSession::new(
        gpu,
        boot.session,
        boot.race,
        1,
        boot.spawn_position,
        boot.track_scene,
        boot.track_scene_nodes,
        boot.has_dynamic_track,
        boot.road_sounds.clone(),
    );
    let id = RaceId(42);
    let roster = Roster::new(
        id,
        (0..3)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
            })
            .collect(),
    )?;
    session.bind_roster(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        &extra.map(|e| e.1),
    )?;
    let mut world = WorldScene::load(
        &mut session.engine,
        &mut client,
        visuals,
        &boot,
        Default::default(),
        false,
        None,
        (&names, media.focus, Some(mode), false),
        &[],
        None,
        None,
        Some(&media),
        &dirs,
    )?;
    world.offscreen = true;
    assert_eq!(
        world
            .flying_riders
            .iter()
            .map(|r| r.slot)
            .collect::<Vec<_>>(),
        [2, 0, 1]
    );
    session.item_parameters = boot.item_parameters;
    session.begin()?;
    let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 30.)];
    let mut state = ItemState::for_grid([1, 2, 3], 2, 1199);
    let mut casts = Vec::new();
    let mut previous = Action::default();
    // Sample every frame around the return of the visible follower.
    let check_pose = |t: u32| {
        matches!(
            t,
            2496 | 2512 | 3024 | 6512 | 7024 | 7520..=7728 | 8160 | 9600
        )
    };
    for step in 0..=900u64 {
        let held = Action {
            forward: step >= 210,
            ..Default::default()
        };
        let mut buf = [InputEdge::default(); 8];
        let edges = held.edges(previous, &mut buf);
        let inputs = [1, 2, 3]
            .map(|i| StepInput::from_edges(id, ParticipantId(i), step, step, held, edges).unwrap());
        previous = held;
        session.advance_batch(&inputs)?;
        let now = step as u32 * 16;
        let draw = if let Some(t) = now.checked_sub(4800) {
            cars[1].pos[2] = match t {
                0..=511 => 0.,
                512..=1023 => -10.,
                _ => -20.,
            };
            cars[1].pressed = matches!(t, 512 | 1024);
            state.tick_on_course(&bank.rules, &cars, t, (t / 16).into(), 0, &mut NoCourse)?;
            for event in &state.events {
                if event.outcome == Outcome::Cast {
                    assert_eq!((event.item, event.owner, event.target), (HoneyBee, 1, 0));
                    casts.push(event.id);
                }
            }
            for (car, frame) in [2, 0, 1].into_iter().zip(session.driver_frames()?) {
                media.positions[car] = frame.position;
                media.poses[car] = crate::item_media::kart_pose(
                    frame.position,
                    frame.right,
                    frame.forward,
                    frame.up,
                );
            }
            media.accept_view(state.presentation(), t);
            world.update_items(&mut session.engine, &mut media, t, &session.last)?;
            for rider in &world.flying_riders {
                let expected = match (rider.slot, t) {
                    (0, 2512..=3023) => &casts[..1],
                    (0, 3024..=6511) => &casts[..],
                    (0, 6512..=7023) => &casts[1..],
                    _ => &[][..],
                };
                assert_eq!(rider.hits, expected, "slot={} t={t}", rider.slot);
            }
            matches!(t, 0 | 1200) || check_pose(t)
        } else {
            step % 30 == 0
        };
        if now == 4800 + 3024 {
            // Lose the device while two distinct casts affect one remote rider.
            let g = &mut session.engine;
            g.force_device_loss().map_err(msg)?;
            g.gpu_retire_lost().map_err(msg)?;
            let gpu = pollster::block_on(openkart_race_engine::BevyGpuReplacement::offscreen(
                size, true,
            ))
            .map_err(msg)?;
            g.restore_gpu(gpu).map_err(msg)?;
        }
        if draw {
            world
                .draw(
                    &mut session.engine,
                    &mut client,
                    &session.last,
                    0.,
                    1,
                    ViewportMetrics::from_physical(size, 1.),
                    (false, None),
                )
                .map_err(msg)?;
            if let Some(t) = now.checked_sub(4800).filter(|&t| check_pose(t)) {
                let nodes = world.pet_nodes(&mut session.engine)?;
                assert_eq!(
                    nodes.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
                    [2, 0, 1]
                );
                for (slot, pose) in nodes {
                    assert_eq!(pose.len(), 14);
                    let hidden = slot == 0 && (2512..7712).contains(&t);
                    assert_eq!(pose[9], if hidden { 0. } else { 1. }, "slot={slot} t={t}");
                }
            }
        }
    }
    assert_eq!(casts.len(), 2);
    world.dispose(&mut session.engine);
    Ok(())
}
