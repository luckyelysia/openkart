use super::{equipment_configuration, read_rig, vehicle_tachometer, Client, Inventory, RaceMode};
use crate::{AssetKind, Race, RaceOptions, RacePack, Records, Region};
use openkart_race_engine::race_vehicle::DrivingFxPlan;
use openkart_resources::{equipment::EquipmentItem, skid_metadata::actor_attachments};
use std::{collections::BTreeMap, path::PathBuf};

const KARTS: [(u16, &str, &str, &str, &str, [&str; 2]); 4] = [
    (
        1296,
        "porscheTaycan4S",
        "peiraX",
        "dual",
        "taycanX",
        ["mod1b1", "mod1b2"],
    ),
    (
        1301,
        "ventusX",
        "practiceX",
        "dual",
        "ventusX",
        ["mod2b2", "mod2b3"],
    ),
    (
        1336,
        "cottonV1",
        "cottonV1",
        "dual_v1",
        "V1",
        ["mod2b1", "mod2b2"],
    ),
    (
        1337,
        "cottonV1_BE",
        "cottonV1_BE",
        "dual_v1",
        "V1",
        ["mod2b1", "mod2b2"],
    ),
];

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_single_byte_kart_configuration() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
    let mut client = Client::open(&data)?;
    let inventory = Inventory::load(&mut client)?.ok_or("missing ItemTable")?;
    for (id, name, provider, hud, engine, trails) in KARTS {
        let selected = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?;
        let root = format!("kart_/{name}");
        assert_eq!(selected, root);
        assert_eq!(pack.registered_kart(name)?, Some((id, 7)));
        let rig = read_rig(&mut client, id, &selected)?;
        assert_eq!(rig.root, root);
        let model = client
            .find_exact(&format!("kart_/{provider}/model.1s"))?
            .unwrap();
        assert_eq!(model.source_kind, "rho5");
        assert_eq!(
            model.source_name,
            if name == provider {
                "DataPack2_00001.rho5"
            } else {
                "DataPack2_00000.rho5"
            }
        );
        assert_eq!(model.bytes, client.read_kart(&selected)?.1);
        let metadata = actor_attachments(&rig.graph)?;
        let nodes: BTreeMap<_, _> = metadata.nodes_by_name().collect();
        for mode in [RaceMode::TimeAttack, RaceMode::InfiniteBoost] {
            let (words, _, visual, grade, _, options, _) = equipment_configuration(
                &mut client,
                &root,
                &rig.graph,
                mode,
                [&inventory.base, &inventory.local],
                &Default::default(),
                None,
            )?;
            let template = format!("gui_/tachometer/{hud}/tacho.bml");
            assert_eq!(vehicle_tachometer(&visual, grade), Some(template.clone()));
            assert_eq!(visual["engineSound"], engine);
            let plan = DrivingFxPlan::from_model(&rig.model, &visual, grade, vec![], 0)?;
            assert_eq!(plan.short_trail_nodes(), trails.map(|name| nodes[name]));
            assert_eq!(options.ignore_wheel_steer, id == 1301);
            // Standard-speed stock values after applying this body's deltas.
            let (steer, gauge) = match id {
                1296 => (24.96_f32, 3660.),
                1301 => (25.05, 3600.),
                1336 => (24.61, 3710.),
                1337 => (24.95, 3700.),
                _ => unreachable!(),
            };
            let gauge: f64 = if mode == RaceMode::InfiniteBoost {
                1.
            } else {
                gauge
            };
            assert_eq!(words[283].to_bits(), f64::from(steer).to_bits());
            assert_eq!(words[292].to_bits(), gauge.to_bits());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires isolated desktop GPU, OPENKART_TEST_P2626_DATA and OPENKART_GHOST_DIR"]
fn p2626_single_byte_kart_frames() -> Result<(), String> {
    use crate::host::{
        world::{track_texture_directories, ViewportMetrics},
        NativeSession, WorldScene,
    };
    use openkart_race_engine::BevyRenderer;

    // Each renderer owns its own Bevy app. Exercise retries in the same app.
    const CASE: &str = "OPENKART_TEST_KART_FRAME_CASE";
    let Some(case) = std::env::var_os(CASE) else {
        for (id, ..) in KARTS {
            for mode in ["time", "infinite"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--ignored",
                        "--exact",
                        std::thread::current().name().unwrap(),
                        "--nocapture",
                    ])
                    .env(CASE, format!("{id}-{mode}"))
                    .status()
                    .map_err(|e| e.to_string())?;
                assert!(status.success(), "{id}-{mode}");
            }
        }
        return Ok(());
    };
    let case = case.to_str().unwrap();
    let (number, mode) = case.split_once('-').unwrap();
    let (id, name, _, hud, _, _) = KARTS
        .into_iter()
        .find(|r| r.0.to_string() == number)
        .unwrap();
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let track = "village_R01";
    let (pack, catalog) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
    let selected = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?;
    assert_eq!(selected, format!("kart_/{name}"));
    let load = |pack: RacePack, mode| {
        Race::load_from_pack(
            pack.with_records(Records::Disabled),
            track,
            &selected,
            "bazzi",
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            None,
            None,
            &mut |_| {},
        )
    };
    if mode == "infinite" {
        let (other, _) = RacePack::discover_for_race(
            &data,
            Region::Cn,
            Some([track, &selected, "bazzi"]),
            &mut |_| {},
        )?;
        let error = load(other, RaceMode::InfiniteBoost)
            .err()
            .ok_or("unexpected public admission")?;
        assert!(error.contains("ordinary time attack only"), "{error}");
    }
    let mut race = load(pack, RaceMode::TimeAttack)?;
    assert_eq!(race.effective_kart_item_id(), Some(id));
    let mut client = race.legacy_mut()?.pack.take_client()?;
    let legacy = race.legacy()?;
    let visuals = legacy.visuals.as_ref().unwrap();
    assert_eq!(visuals.kart.root(), selected);
    let dirs = track_texture_directories(&mut client, visuals.track.root(), track, false)?;
    let size = [480, 270];
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    // This pack has no standalone infinite-boost admission. Exercise only
    // the shared race assembly in that mode with the same stock inputs.
    let mut boot = if mode == "infinite" {
        crate::host::bootstrap::bootstrap_race(
            &mut gpu,
            &mut client,
            &visuals.track.graph,
            visuals.track.len,
            visuals.track.absence_authoritative,
            &visuals.kart.graph,
            visuals.track.root(),
            visuals.kart.root(),
            race.laps,
            race.speed,
            legacy.driving_era,
            RaceMode::InfiniteBoost,
            0,
            false,
            None,
            None,
            legacy.kart_identity.as_ref(),
            None,
            &race.cosmetics,
            Some(&dirs),
            true,
            None,
            None,
            &mut [],
        )?
    } else {
        race.bootstrap(
            &mut gpu,
            &mut client,
            visuals,
            0,
            false,
            Some(&dirs),
            &mut [],
        )?
    };
    assert_eq!(boot.kart_item_id, Some(id));
    assert_eq!(
        boot.tachometer,
        Some(format!("gui_/tachometer/{hud}/tacho.bml"))
    );
    eprintln!(
        "BOOT {case} {} {} {} {:?}",
        boot.engine_grade, boot.driving_grade, boot.normal_booster_ms, boot.tachometer
    );
    let track_scene = boot.track_scene;
    if boot.has_dynamic_track {
        boot.track_scene = gpu
            .create_track_view(boot.session, track_scene)
            .map_err(|e| e.to_string())?;
    }
    let mut world = WorldScene::load(
        &mut gpu,
        &mut client,
        visuals,
        &boot,
        Default::default(),
        false,
        None,
        (&race.driver_names()?, 0, None, false),
        &[],
        None,
        None,
        None,
        &dirs,
    )?;
    world.offscreen = true;
    let mut session = NativeSession::new(
        gpu,
        boot.session,
        boot.race,
        race.laps,
        boot.spawn_position,
        track_scene,
        boot.track_scene_nodes,
        boot.has_dynamic_track,
        boot.road_sounds,
    );
    session.item_parameters = boot.item_parameters;
    session.begin()?;
    for now in [0., 22.] {
        if now > 0. {
            session.advance(now, &[])?;
            session.restart(now)?;
        }
        world.reset_race_presentation(&mut session.engine)?;
        session.advance(now, &[])?;
        world
            .draw(
                &mut session.engine,
                &mut client,
                &session.last,
                0.,
                race.laps,
                ViewportMetrics::from_physical(size, 1.),
                (false, None),
            )
            .map_err(|e| e.to_string())?;
        eprintln!(
            "DRAW {case} {now} {} {}",
            session.last.phase, session.last.time_ms
        );
    }
    world.dispose(&mut session.engine);
    Ok(())
}
