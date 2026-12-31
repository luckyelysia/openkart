use super::*;
use openkart_race_hud::{finish::FinishFrame, orchestrator::RaceResults};

fn story_pair(balloon: bool) -> crate::story::Mission {
    let mut mission = crate::story::Mission::default();
    mission.actors = vec![Value::Null; 2];
    mission.npc_appearances = vec![
        NpcAppearance {
            uniform: std::num::NonZeroU16::new(7),
            mini: true,
            ..Default::default()
        },
        NpcAppearance {
            balloon: std::num::NonZeroU16::new(u16::from(balloon)),
            ..Default::default()
        },
    ];
    mission
}

#[test]
fn npc_face_only_uniform_keeps_stock_tga_with_or_without_another_balloon() {
    let layers = CharacterLayers::from("character_/rider");
    let root = layers.root();
    let costume = RiderCostume::face_only(root);
    // A single uncompressed BGR pixel. Neither PNG plane is present.
    let tga = [
        0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 24, 0, 3, 2, 1,
    ];
    for balloon in [false, true] {
        let mission = story_pair(balloon);
        let (models, batched) =
            prepare_story_drivers(&mission.actors, &mission.npc_appearances, |i, _, npc| {
                resolve_npc_uniform(i, npc, |id| {
                    let details =
                        rider_body_details(root, id.map(|_| &costume), layers.inherits(root));
                    let path = details
                        .iter()
                        .find(|p| *p == "character_/rider/body.tga")
                        .ok_or_else(|| UniformError::Resource("missing stock body".into()))?;
                    let (_, rgba) = decode_image(path, &tga)?;
                    Ok((id, rgba))
                })
            })
            .unwrap();
        assert_eq!(batched, balloon);
        assert_eq!(
            models,
            [(Some(7), vec![1, 2, 3, 255]), (None, vec![1, 2, 3, 255])]
        );
    }
}

#[test]
fn npc_damaged_uniform_uses_stock_with_or_without_another_balloon() {
    for balloon in [false, true] {
        let mission = story_pair(balloon);
        let mut attempts = Vec::new();
        let (models, batched) =
            prepare_story_drivers(&mission.actors, &mission.npc_appearances, |i, _, npc| {
                resolve_npc_uniform(i, npc, |id| {
                    attempts.push((i, id));
                    if id.is_some() {
                        rider_model("costume/model/winter.1s", &[0xff], "model", true)?;
                    }
                    Ok((id, npc.mini))
                })
            })
            .unwrap();
        assert_eq!(batched, balloon);
        assert_eq!(models, [(None, true), (None, false)]);
        assert_eq!(attempts, [(0, Some(7)), (0, None), (1, None)]);
    }
}

#[test]
fn npc_required_layers_and_stock_failures_propagate() {
    let npc = story_pair(true).npc_appearances[0];
    let error = resolve_npc_uniform::<()>(0, npc, |id| {
        assert_eq!(id, Some(7), "a required layer must never trigger a retry");
        Err(UniformError::layer(
            false,
            "unreadable inherited motion".into(),
        ))
    })
    .unwrap_err();
    assert_eq!(error, "unreadable inherited motion");
    let error = resolve_npc_uniform::<()>(0, npc, |id| match id {
        Some(_) => Err(UniformError::Unavailable("missing costume model".into())),
        None => Err(UniformError::Resource("missing inherited body".into())),
    })
    .unwrap_err();
    assert_eq!(error, "missing inherited body");
}

#[test]
fn npc_install_error_is_never_retried_as_a_missing_uniform() {
    for balloon in [false, true] {
        let mission = story_pair(balloon);
        let mut attempts = Vec::new();
        let result =
            prepare_story_drivers::<()>(&mission.actors, &mission.npc_appearances, |i, _, npc| {
                let uniform = resolve_npc_uniform(i, npc, |id| {
                    attempts.push(id);
                    Ok(id)
                })?;
                assert_eq!(uniform, Some(7));
                let mut resident = HashMap::new();
                let sampler = TextureSampler::repeat_linear();
                let texture = PreparedTexture::Pixels {
                    path: "costume/texture/winter.png".into(),
                    sampler,
                    layout: pack_rgba_texture([1, 1], &[255; 4], sampler),
                    rgba: vec![255; 4],
                };
                let result =
                    texture.install(
                        &mut resident,
                        |_, _| Err("renderer rejected texture".into()),
                    );
                assert!(resident.is_empty());
                result.map(|_| ())
            });
        assert_eq!(result.unwrap_err(), "renderer rejected texture");
        assert_eq!(attempts, [Some(7)]);
    }
}

#[test]
fn replay_material_follows_race_role_even_after_the_mission_transfers_its_ksv() {
    assert_eq!(DriverStyle::for_replay(None, false), DriverStyle::Ghost);
    assert_eq!(DriverStyle::for_replay(None, true), DriverStyle::Racer);
    let mut mission = crate::story::Mission::default();
    for kind in ["KnockOut", "Tracing", "Escape", "Shadow"] {
        mission.report.kind = kind.into();
        // Race::attach_story has moved the playback into the shared race.
        assert!(mission.opponent.is_none());
        assert_eq!(
            DriverStyle::for_replay(Some(&mission), false),
            DriverStyle::Racer
        );
    }
}

#[test]
fn ghost_only_replaces_optional_appearance_errors_before_install() {
    let missing = || Err::<u32, _>("missing inherited face".to_owned());
    assert_eq!(
        install_ghost(0, missing(), true, |_| panic!("required layers")),
        Err::<(), _>("missing inherited face".into())
    );
    assert_eq!(
        install_ghost(0, missing(), false, |actor| Ok(actor.unwrap_or(42))),
        Ok(42)
    );
    let error = install_ghost(0, Ok(7), false, |actor| {
        assert_eq!(actor, Some(7));
        Err::<(), _>("renderer rejected actor".into())
    })
    .unwrap_err();
    assert_eq!(error, "renderer rejected actor");
}

#[test]
#[ignore = "requires an isolated desktop GPU process"]
fn garage_failed_mount_releases_view_and_target() -> Result<(), String> {
    let size = [64, 64];
    let mut gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(msg)?;
    let session = gpu.simulation_begin().map_err(msg)?;
    let free = gpu.port_free_image_slots().map_err(msg)?;
    let image = |gpu: &mut BevyRenderer| {
        gpu.port_image(1, 1, &[1001, 1001, 1006, 1006], &[0; 4], false)
            .map_err(msg)
    };
    // Abort before commit, as on a missing required texture. Exercise more than
    // the entire view budget on the same renderer.
    for attempt in 0..65 {
        let mut pending = PendingView::new(&mut gpu, size)?;
        let plane = image(pending.renderer)?;
        pending.dummy_plane = Some(frame::DummyPlane::AfterDepthClear(plane));
        pending
            .renderer
            .map_create(pending.view, session, false)
            .map_err(msg)?;
        // Missing crosshair B must not hide a later successful upload.
        let a = image(pending.renderer)?;
        let c = image(pending.renderer)?;
        pending.reticle = Some(reticle::Reticle::with_images([Some(a), None, Some(c)]));
        if attempt % 2 == 0 {
            pending.item_screens = Some(Default::default());
        }
        let images = [pending.target, plane, a, c];
        drop(pending);
        assert!(gpu.port_images_released(&images).map_err(msg)?);
        assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
    }
    let mut pending = PendingView::new(&mut gpu, size)?;
    let view = pending.view;
    let id = image(pending.renderer)?;
    pending.reticle = Some(reticle::Reticle::with_images([None, Some(id), None]));
    pending.item_screens = Some(Default::default());
    let (target, mut reticle, mut screens) = pending.commit_race();
    assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free - 2);
    assert!(!gpu.port_images_released(&[id]).map_err(msg)?);
    reticle.dispose(&mut gpu);
    screens.dispose(&mut gpu);
    assert!(gpu.port_images_released(&[id]).map_err(msg)?);
    assert!(!gpu.port_images_released(&[target]).map_err(msg)?);
    gpu.remove_view(view).map_err(msg)?;
    gpu.port_remove(2, target).map_err(msg)?;
    assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);

    let pending = PendingView::new(&mut gpu, size)?;
    let view = pending.view;
    let target = pending.commit();
    assert!(!gpu.port_images_released(&[target]).map_err(msg)?);
    gpu.remove_view(view).map_err(msg)?;
    gpu.port_remove(2, target).map_err(msg)?;
    gpu.simulation_end(session).map_err(msg)?;

    // A full view table must also roll back the target allocated first.
    let mut views = Vec::new();
    for _ in 0..64 {
        views.push(gpu.create_view().map_err(msg)?);
    }
    assert!(PendingView::new(&mut gpu, size).is_err());
    assert_eq!(gpu.port_free_image_slots().map_err(msg)?, free);
    for view in views {
        gpu.remove_view(view).map_err(msg)?;
    }
    Ok(())
}

#[test]
fn projected_replay_keeps_running_after_the_camera_driver_finishes() -> Result<(), String> {
    let playback = crate::host::ghost::synthetic_ksv(
        "village_R01",
        2_000,
        &[(0, 0, 0, 0), (10, 100, 20, 0), (20, 200, 40, 0)],
    )?;
    let mut replay = playback.sampler()?;
    let first = crate::RolloutFrame {
        finish_ms: Some(1_000.),
        elapsed_ms: 1_000.,
        ..Default::default()
    };
    let mut second = crate::RolloutFrame {
        elapsed_ms: 1_000.,
        ..Default::default()
    };
    let before = replay.sample(replay_elapsed_ms(first.elapsed_ms, &[second]))?;
    second.elapsed_ms = 1_500.;
    let after = replay.sample(replay_elapsed_ms(first.elapsed_ms, &[second]))?;
    assert!(after.position[0] > before.position[0]);
    assert_eq!(after.time_ms, 1_500.);
    assert_eq!(
        replay_elapsed_ms(second.elapsed_ms, &[first]),
        after.time_ms
    );
    second.finish_ms = Some(second.elapsed_ms);
    second.time_ms = 20_000.;
    assert_eq!(
        replay_elapsed_ms(first.elapsed_ms, &[second]),
        after.time_ms
    );
    assert_eq!(replay_elapsed_ms(first.elapsed_ms, &[]), first.elapsed_ms);
    assert_eq!(replay_elapsed_ms(0., &[Default::default()]), 0.);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn abyss_hairpin_resolves_authored_pirate_textures() -> Result<(), String> {
    let path = std::path::PathBuf::from(
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
    );
    let mut client = Client::open_with_region(&path, crate::Region::Cn)?;
    let track = client.read_track("abyss_R02")?;
    let root = parent(&track.path)?;
    let directories = track_texture_directories(&mut client, root, "abyss_R02", false)?;
    for name in ["pira_arrowf01", "pira_bfence", "pira_woodfence"] {
        let candidates = scene_texture_candidates(name, &directories, true);
        let (path, bytes) = client
            .find_first(&candidates)?
            .ok_or_else(|| format!("abyss_R02 is missing {name}"))?;
        assert!(path.starts_with("theme_/pirate/texture/"), "{path}");
        decode_texture(&path, &bytes).map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA"]
fn forest_resolves_mirrored_advertisement_textures() -> Result<(), String> {
    let path = std::path::PathBuf::from(
        std::env::var_os("OPENKART_TEST_P872_DATA").ok_or("set OPENKART_TEST_P872_DATA")?,
    );
    let mut client = Client::open_with_region(&path, crate::Region::Cn)?;
    let track = client.read_track("forest_R04")?;
    let root = parent(&track.path)?;
    let directories = track_texture_directories(&mut client, root, "forest_R04", false)?;
    check_advertisements(&mut client, &directories, "default/village")
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn abyss_hairpin_resolves_authored_advertisements() -> Result<(), String> {
    let path = std::path::PathBuf::from(
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
    );
    let mut client = Client::open_with_region(&path, crate::Region::Cn)?;
    let directories =
        track_texture_directories(&mut client, "track_/abyss_R02", "abyss_R02", false)?;
    check_advertisements(&mut client, &directories, "tomb/village")
}

#[test]
#[ignore = "requires OPENKART_TEST_P1141_DATA, P1243 and P1616"]
fn legacy_cn_race_textures_use_their_declared_banks() -> Result<(), String> {
    for pack in ["P1141", "P1243", "P1616"] {
        let data =
            std::env::var(format!("OPENKART_TEST_{pack}_DATA")).map_err(|e| e.to_string())?;
        let mut client = Client::open(Path::new(&data))?;
        let directories = advertisement_directories(&mut client, "forest", std::iter::empty())?;
        check_advertisements(&mut client, &directories, "default/village")?;
        let plate = load_fixed_plate(&mut client, "pc방번호판")?.ok_or("missing fixed plate")?;
        assert_eq!(plate.1.len(), (plate.0[0] * plate.0[1] * 4) as usize);
    }
    Ok(())
}

#[test]
fn mixed_track_weather_search_is_ordered_and_keeps_camera_ownership() {
    let mut paths = Vec::new();
    assert!(race_track_config("track_/course", true, |path| {
        paths.push(path.to_owned());
        Ok(None)
    })
    .unwrap()
    .is_none());
    assert_eq!(
        paths,
        [
            "track_/course/track.bml",
            "track/course/track.bml",
            "track_/course/track.Eml",
            "track/course/track.Eml",
            "track_/course/track.kml",
            "track/course/track.kml",
            "track_/course/track.xml",
            "track/course/track.xml",
        ]
    );
    let xml = |text: &str| {
        format!("\u{feff}<?xml version='1.0' encoding='UTF-16'?>{text}")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    for (i, candidate) in paths.iter().enumerate() {
        let config = race_track_config("track_/course", true, |path| {
            Ok((path == candidate).then(|| xml("<trackInfo/>")))
        })
        .unwrap()
        .unwrap();
        assert_eq!(config.document["name"], "trackInfo");
        assert_eq!(config.camera_source, matches!(i, 0 | 6));
    }
    for other in [&paths[1], &paths[4], &paths[6]] {
        let result = race_track_config("track_/course", true, |path| {
            Ok((path == paths[0] || path == other).then(|| xml("<trackInfo/>")))
        });
        assert!(result.err().unwrap().contains("ambiguous"));
    }
    let broken = race_track_config("track_/course", true, |path| {
        Ok((path == paths[6]).then(|| xml("<trackInfo>")))
    });
    assert!(broken.err().unwrap().contains(&paths[6]));
    let io = race_track_config("track_/course", true, |path| {
        if path == paths[3] {
            return Err("read failed".into());
        }
        Ok((path == paths[0]).then(|| xml("<trackInfo/>")))
    });
    assert_eq!(io.err().as_deref(), Some("read failed"));

    let mut ordinary = Vec::new();
    race_track_config("track_/course", false, |path| {
        ordinary.push(path.to_owned());
        Ok(None)
    })
    .unwrap();
    assert_eq!(ordinary, [paths[0].clone(), paths[6].clone()]);
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_weather_respects_the_model_and_config_owners() -> Result<(), String> {
    let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&data), crate::Region::Cn)?;
    assert!(client.is_p2626());
    for (id, has_config, rain, lightning) in [
        ("olympos_S03", false, None, false),
        ("olympos_I01", true, Some((true, true)), true),
        ("god_I02", true, Some((true, false)), true),
        ("god_I03", false, None, true),
        ("camelot_S03", true, Some((false, false)), false),
        ("village_R01", false, Some((false, false)), false),
        ("village_I13:track_rvs", false, None, false),
    ] {
        let asset = client.read_track(id)?;
        let config = race_track_config(parent(&asset.path)?, client.is_p2626(), |path| {
            client.track_config_bytes(path)
        })?;
        assert_eq!(asset.absence_authoritative, id == "village_R01");
        assert_eq!(config.is_some(), has_config, "{id}");
        let track = ResourceAsset::new("track", &asset.bytes).map_err(msg)?;
        let display: Value =
            serde_json::from_str(&track.track_data("display", -1, false, false).map_err(msg)?)
                .map_err(|e| e.to_string())?;
        assert_eq!(
            display["lightningEffect"]["name"] == "LightningEffect",
            lightning,
            "{id}"
        );
        let plan = RaceEnvironmentPlan::from_track(
            &track,
            asset.path.rsplit('/').next().unwrap(),
            config.as_ref().map(|c| &c.document),
            asset.absence_authoritative,
            &[],
        );
        if let Some(expected) = rain {
            let plan = plan?;
            assert_eq!((plan.rain, plan.rain_on_start), expected, "{id}");
            assert_eq!(plan.rain_volume, lightning.then_some(1.0), "{id}");
            assert_eq!(
                plan.lightning_uv_rect,
                lightning.then_some([0., 0., 64., 64.]),
                "{id}"
            );
        } else {
            assert!(plan
                .unwrap_err()
                .contains("authoritative track config absence"));
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_story_tracks_resolve_offline_advertisements() -> Result<(), String> {
    let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&data), crate::Region::Cn)?;
    assert!(client.is_p2626());
    for (id, alternate, count) in [
        ("sword_I01", "village", 1),
        ("moonhill_I01_sn08", "mine", 5),
        ("china_R02_sn11", "village", 6),
    ] {
        let track = client.read_track(id)?;
        let directories = track_texture_directories(&mut client, parent(&track.path)?, id, false)?;
        let scene = ResourceAsset::new("track", &track.bytes).map_err(msg)?;
        let manifest: SceneManifest =
            serde_json::from_str(&scene.scene_requirements().map_err(msg)?)
                .map_err(|e| e.to_string())?;
        let names = manifest
            .textures
            .into_iter()
            .filter_map(|binding| binding.name)
            .filter(|name| name.starts_with("ad_"))
            .collect::<BTreeSet<_>>();
        assert_eq!(names.len(), count, "{id}");
        for name in names {
            let candidates = scene_texture_candidates(&name, &directories, true);
            let (path, bytes) = client
                .find_first(&candidates)?
                .ok_or_else(|| format!("{id} missing {name}"))?;
            assert_eq!(
                path,
                format!("zeta_/cn/ppl/ingame/default/{alternate}/{name}.png")
            );
            let decoded = decode_texture(&path, &bytes)?;
            let width = if name.starts_with("ad_board_") {
                128
            } else {
                256
            };
            assert_eq!((decoded.width, decoded.height), (width, 64));
            let pixels = &decoded.levels[0].1;
            assert_eq!(pixels.len(), width as usize * 64 * 4);
            assert!(pixels.chunks_exact(4).all(|pixel| pixel[3] != 0), "{path}");
            assert!(
                pixels.chunks_exact(4).any(|pixel| pixel != &pixels[..4]),
                "{path}"
            );
        }
    }
    Ok(())
}

fn check_advertisements(
    client: &mut Client<'_>,
    directories: &[String],
    campaign_theme: &str,
) -> Result<(), String> {
    for name in [
        "ad_board_a",
        "ad_board_b",
        "ad_board_c",
        "ad_fence_a",
        "ad_fence_b",
        "ad_fence_c",
        "ad_start",
    ] {
        let candidates = scene_texture_candidates(name, directories, true);
        let (path, bytes) = client
            .find_first(&candidates)?
            .ok_or_else(|| format!("Missing {name} for {campaign_theme}"))?;
        assert_eq!(
            path,
            format!("zeta_/cn/ppl/ingame/{campaign_theme}/{name}.png")
        );
        decode_texture(&path, &bytes).map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn abyss_hairpin_road_support_and_wall_contact() -> Result<(), String> {
    use crate::{Race, RaceOptions, Region};

    let path = std::path::PathBuf::from(
        std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("set OPENKART_TEST_P3563_DATA")?,
    );
    let mut race = Race::load_with_equipment(
        &path,
        "abyss_R02",
        "dragon_redV1",
        "bazzi_bumblebee",
        RaceOptions::new(10),
        Region::Cn,
        None,
    )?
    .into_headless_session()?;
    for tick in 1..=450 {
        race.advance(f64::from(tick * 16), &[])?;
    }
    assert_eq!(race.last.phase, 2);
    // Inject the reproduction pose into the resident kart's position,
    // linear/angular velocity and right/forward/up columns.
    let position = [197.1, 92.139_221, -588.225];
    let velocity = [0., 0., 0.];
    let forward = [-0.354, 0., -0.935];
    let right = [-0.935, 0., 0.354];
    let up = [0., 1., 0.];
    let write_pose = |race: &mut crate::NativeSession<openkart_race_engine::HeadlessRaceHost>,
                      position: [f64; 3],
                      velocity: [f64; 3],
                      right: [f64; 3],
                      forward: [f64; 3]| {
        let values: Vec<_> = [position, velocity, [0.; 3], right, forward, up]
            .into_iter()
            .flatten()
            .collect();
        race.engine
            .simulation_write(race.session, 1, 0, 0, 0, &values)
            .map_err(|error| error.to_string())
    };
    write_pose(&mut race, position, velocity, right, forward)?;
    for tick in 451..=470 {
        let state = race.advance(f64::from(tick * 16), &[])?;
        assert!((state.position[1] - position[1]).abs() < 0.02);
        assert!(!state.reset_kart_action);
        assert_eq!(race.wheel_hits(), [true; 4]);
    }

    write_pose(
        &mut race,
        [197.1, 92.139_221, -589.],
        [0., 0., 35.],
        [1., 0., 0.],
        [0., 0., 1.],
    )?;
    for tick in 471..=505 {
        let state = race.advance(f64::from(tick * 16), &[])?;
        assert!(state.position[2] < -585., "{:?}", state.position);
    }
    assert!(race.last.velocity[2] <= 0., "{:?}", race.last.velocity);

    // The actual reset surface is between the two approach lanes,
    // farther along the hairpin. Its authored contact must still recover.
    write_pose(
        &mut race,
        [198., 95.018_044, -646.],
        [0.; 3],
        [-1., 0., 0.],
        [0., 0., -1.],
    )?;
    let mut reset = false;
    for tick in 506..=635 {
        reset |= race.advance(f64::from(tick * 16), &[])?.reset_kart_action;
    }
    assert!(reset, "the original reset surface did not trigger recovery");
    assert!((race.last.position[2] + 646.).abs() > 10.);
    race.end();
    Ok(())
}

#[test]
fn minimap_uses_primary_paint_even_when_rank_color_differs() {
    let paint = ActorPaint {
        primary: 0xffe82706,
        rank: 0xff960f12,
        highlight: 0,
    };
    assert_eq!(player_minimap_tint(Some(paint)), Some(0xe82706));
    assert_eq!(player_minimap_tint(None), None);
}

#[test]
fn settlement_uses_the_saved_pb_and_record_flag() {
    let predicted = FinishFrame {
        finish_at_ms: Some(500.),
        record_at_ms: Some(3500.),
        results: Some(RaceResults {
            finish_ms: 3000.,
            whole_race_best_ms: 3000.,
        }),
        ..Default::default()
    };
    let mut frame = predicted;
    let obs = FrameObservation {
        best_lap_ms: 1000.,
        ..Default::default()
    };
    apply_settlement(&mut frame, &obs, Some((false, Some(2500))));
    assert_eq!(frame.results.unwrap().whole_race_best_ms, 2500.);
    assert_eq!(frame.record_at_ms, None);
    apply_settlement(&mut frame, &obs, Some((false, None)));
    assert_eq!(frame.results.unwrap().whole_race_best_ms, 0.);
    apply_settlement(&mut frame, &obs, Some((true, Some(3000))));
    assert_eq!(frame.record_at_ms, Some(3500.));
}

#[test]
fn projected_results_display_the_shortest_lap_and_keep_dnf_without_time() {
    use openkart_race_engine::race_frame_presentation::NormalRaceFrame;
    use openkart_race_hud::{finish::FinishNodes, HudStyle};

    let mut obs = FrameObservation::default();
    let running = crate::RolloutFrame {
        phase: 2,
        lap: 2,
        elapsed_ms: 51_328.,
        best_lap_ms: 43_652.,
        ..Default::default()
    };
    obs.project(&running, 100, false);
    let live = obs.hud_input(NormalRaceFrame::driver_hud(&running).unwrap(), 2);
    assert_eq!(live.best_lap_ms, 43_652.);
    assert!(live.results.is_none());

    let finished = crate::RolloutFrame {
        phase: 4,
        lap: 3,
        elapsed_ms: 84_982.,
        finish_ms: Some(84_982.),
        best_lap_ms: 41_330.,
        ..running
    };
    obs.project(&finished, 200, true);
    let mut finish = NormalRaceFrame::driver_hud(&finished)
        .unwrap()
        .finish
        .unwrap();
    apply_settlement(&mut finish, &obs, None);
    assert_eq!(finish.results.unwrap().finish_ms, 84_982.);
    assert_eq!(finish.results.unwrap().whole_race_best_ms, 41_330.);
    assert_eq!(finish.record_at_ms, None);
    let patches = finish.patches(
        FinishNodes {
            best: [Some(1), Some(2), Some(3)],
            ..Default::default()
        },
        HudStyle::Modern,
    );
    assert_eq!(
        patches
            .iter()
            .map(|patch| patch.value.as_str())
            .collect::<Vec<_>>(),
        openkart_race_hud::format_race_time(41_330.)
    );

    let dnf = crate::RolloutFrame {
        phase: 4,
        ..running
    };
    obs.project(&dnf, 200, true);
    let mut finish = NormalRaceFrame::driver_hud(&dnf).unwrap().finish.unwrap();
    apply_settlement(&mut finish, &obs, None);
    assert!(finish.results.is_none());
}

impl WorldScene {
    pub(crate) fn trace_room_hud(&mut self) {
        self.diagnostics = true;
        self.frame_evidence = None;
    }

    pub(crate) fn submitted_clouds(&self) -> Vec<usize> {
        let panels = self.item_screens.cloud_panels();
        assert!(panels[0].is_some());
        let frame = self.frame_evidence.as_ref().expect("missing draw");
        frame["portRows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| {
                if row[0] != 11 || row[1] != self.target {
                    return None;
                }
                let view = row[2].as_u64()? as u32;
                panels.iter().position(|id| *id == Some(view))
            })
            .collect()
    }
}

impl WorldScene {
    pub(crate) fn submitted_pickup_icons(&self) -> Vec<u8> {
        let frame = self.frame_evidence.as_ref().expect("missing draw");
        frame["portRows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| {
                if row[0] != 12 || row[1] != self.target {
                    return None;
                }
                self.hud.pickup_for_image(row[2].as_u64()? as u32)
            })
            .collect()
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn track_ads_follow_texture_theme_before_the_shared_bank() -> Result<(), String> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open(Path::new(&data))?;
    let id = "transFormer_R01";
    let track = client.read_track(id)?;
    let directories = track_texture_directories(&mut client, parent(&track.path)?, id, false)?;
    for (name, bank) in [
        ("ad_board_a", "northeu"),
        ("ad_start", "northeu"),
        ("ad_fence_a", "village"),
    ] {
        let candidates = scene_texture_candidates(name, &directories, true);
        let (path, bytes) = client
            .find_first(&candidates)?
            .ok_or_else(|| format!("Missing {name} in {directories:?}"))?;
        assert_eq!(path, format!("zeta_/cn/ppl/ingame/tomb/{bank}/{name}.png"));
        decode_texture(&path, &bytes)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA"]
fn resident_fallback_cannot_replace_a_promotional_texture() -> Result<(), String> {
    let data = std::env::var("OPENKART_TEST_P872_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open(Path::new(&data))?;
    let dirs = track_texture_directories(&mut client, "track_/desert_I04", "desert_I04", false)?;
    let candidates = scene_texture_candidates("ad_fence_b_any", &dirs, true);
    let sampler = TextureSampler::repeat_linear();
    let preferred = "theme_/common/texture/ad_fence_b_any.png";
    let fallback = "zeta_/cn/ppl/ingame/default/desert/ad_fence_b.png";
    assert!(candidates.iter().any(|path| path == fallback));
    let mut resident = HashMap::from([((fallback.to_owned(), sampler), 1)]);
    let texture = PreparedTexture::resolve(&mut client, &resident, &candidates, sampler)?
        .ok_or("missing promotional fence")?;
    assert_eq!(
        texture.install(&mut resident, |_, _| Ok(2))?,
        (2, preferred.into())
    );
    let cached = PreparedTexture::resolve(&mut client, &resident, &candidates, sampler)?
        .ok_or("missing cached fence")?;
    assert_eq!(
        cached.install(&mut resident, |_, _| Err("duplicate upload".into()))?,
        (2, preferred.into())
    );
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn regional_track_texture_respects_exact_files_and_theme_scope() -> Result<(), String> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open(Path::new(&data))?;
    for (id, name, expected) in [
        (
            "moonhill_R06",
            "ct_neon_03",
            Some("theme_/common/texture/ct_neon_03@cn.dds"),
        ),
        (
            "moonhill_R06",
            "ct_neon_04@zz",
            Some("theme_/moonhill/texture/ct_neon_04@cn.dds"),
        ),
        (
            "moonhill_P01",
            "ct_neon_03",
            Some("track_/moonhill_P01/ct_neon_03.dds"),
        ),
        ("brodi_I01", "fac_road00", None),
    ] {
        let dirs = track_texture_directories(&mut client, &format!("track_/{id}"), id, false)?;
        let paths = scene_texture_candidates(name, &dirs, true);
        let found = crate::host::textures::find_scene_texture(&mut client, &paths)?;
        assert_eq!(
            found.as_ref().map(|(path, _)| path.as_str()),
            expected,
            "{id} {name}"
        );
        if let Some((path, bytes)) = found {
            decode_texture(&path, &bytes)?;
        }
    }
    Ok(())
}
