use super::{
    ActionWindows, FrameCapabilities, FramePass, FrameSettings, FrameStage, NormalRaceFrame,
};
use openkart_rules::warp::Warp;
use FramePass::*;

#[test]
fn projected_timing_respects_countdown_and_dnf() {
    let mut frame = crate::RolloutFrame {
        phase: 1,
        countdown_step: 2,
        countdown_start_ms: Some(10_000.),
        time_ms: 10_350.,
        ..Default::default()
    };
    let (stage, timing, finish) = super::projected_display(&frame, None, None).unwrap();
    assert_eq!(stage, FrameStage::Ready);
    assert!(timing.countdown.visible);
    assert_eq!(timing.countdown.seconds_remaining, 3);
    assert!(finish.is_none());
    frame.phase = 4;
    let (_, _, finish) = super::projected_display(&frame, None, None).unwrap();
    let dnf = finish.unwrap();
    assert!(dnf.lifecycle_complete && dnf.results.is_none() && dnf.record_at_ms.is_none());
    frame.finish_ms = Some(100.);
    let (_, _, finish) = super::projected_display(&frame, Some(13_100.), None).unwrap();
    let result = finish.unwrap();
    assert_eq!(result.results.unwrap().finish_ms, 100.);
    assert!(result.record_at_ms.is_none());
}

#[test]
fn observer_keeps_the_live_hud_until_the_field_receipt() {
    let mut frame = crate::RolloutFrame {
        phase: 3,
        time_ms: 1800.,
        finish_ms: Some(100.),
        ..Default::default()
    };
    let live = super::ObserverView::default();
    let (stage, _, finish) = super::projected_display(&frame, Some(1700.), Some(live)).unwrap();
    assert_eq!(stage, FrameStage::Driving);
    assert!(finish.is_none());
    frame.phase = 4;
    frame.finish_ms = None;
    let (_, timing, finish) = super::projected_display(&frame, None, Some(live)).unwrap();
    assert_eq!(timing.phase, 2);
    assert!(finish.is_none());
    frame.phase = 2;
    let over = super::ObserverView { settled: true, ..live };
    let (_, timing, finish) = super::projected_display(&frame, None, Some(over)).unwrap();
    assert_eq!(timing.phase, 4);
    let finish = finish.unwrap();
    assert!(finish.lifecycle_complete && finish.results.is_none() && finish.finish_at_ms.is_none());
}

#[test]
fn world_clock_only_interpolates_running_live_samples() {
    let plan = |stage, paused, finish| NormalRaceFrame::plan(
        stage,
        None,
        600,
        FrameCapabilities::default(),
        FrameSettings::default(),
        super::HudTiming { time_ms: 10_120., paused, ..Default::default() },
        finish,
    );
    for stage in [FrameStage::Ready, FrameStage::Driving] {
        let frame = plan(stage, false, None);
        assert_eq!(frame.world_time_ms(1.75), 121.75);
        assert_eq!(frame.world_time_ms(0.), 120.);
    }
    for frame in [
        plan(FrameStage::Paused, true, None),
        plan(FrameStage::Driving, true, None),
        plan(FrameStage::Finish, false, None),
        plan(FrameStage::Results, false, None),
        plan(FrameStage::Driving, false, Some(super::FinishFrame::default())),
    ] {
        assert_eq!(frame.world_time_ms(1.75), 120.);
    }
}

#[test]
fn world_look_projects_shared_fog_with_the_authored_clip_and_defaults() {
    use openkart_resources::asset_graph::{SceneFog, SceneSettings};
    use super::RaceWorldLook;
    let mut settings = SceneSettings::default();
    let clear = RaceWorldLook::from_scene(&settings);
    assert_eq!(clear.camera_far, 300.);
    assert_eq!(clear.clear_color, [0.52, 0.72, 0.94, 1.]);
    assert!(clear.fog.is_none());

    settings.camera_far = Some(500.);
    settings.fog = Some(SceneFog {
        mode: 3., r: 255., g: 51., b: 0., start: Some(0.2), end: Some(0.8), density: None,
    });
    let linear = RaceWorldLook::from_scene(&settings);
    assert_eq!(linear.camera_far, 500.);
    assert_eq!(linear.clear_color, [1., 0.2, 0., 1.]);
    assert_eq!(linear.fog, Some([3., 1., 0.2, 0., 100., 400., 1. / 500.]));

    let fog = settings.fog.as_mut().unwrap();
    fog.mode = 1.;
    fog.start = None;
    fog.end = None;
    fog.density = Some(2.);
    settings.camera_far = Some(f64::NAN);
    assert_eq!(
        RaceWorldLook::from_scene(&settings).fog,
        Some([1., 1., 0.2, 0., 150., 300., 2. / 300.])
    );
    let fog = settings.fog.as_mut().unwrap();
    fog.mode = 3.;
    fog.start = Some(1.);
    let rejected = RaceWorldLook::from_scene(&settings);
    assert!(rejected.fog.is_none());
    assert_eq!(rejected.clear_color, linear.clear_color);
}

#[test]
fn skydome_keeps_its_authored_root_and_disables_depth_on_its_own_variant() {
    use crate::resources::ResourceAsset;
    use openkart_resources::AssetGraph;
    use serde_json::json;
    use std::collections::BTreeMap;

    let mut sky_node = json!({
        "kind": "node", "className": "Relement", "name": "skydome_root",
        "position": [0., 0., 0.], "scale": [1., 1., 1.],
        "transform": [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        "serializedBoundsOverride": 0., "cullingTraversalMode": 0., "nodeEnabled": 1.,
        "bounds0": {"min": [-1., -1., -1.], "max": [1., 1., 1.]},
        "slots": [null, null, null, null, null, null, null, null, null, null, null],
        "children": [{"$objectValue":8}]
    });
    let mut child = sky_node.clone();
    child["children"] = json!([]);
    sky_node["slots"][10] = json!({"kind":"zbuffer", "zFunc":4, "zWrite":1});
    let graph = AssetGraph {
        root: json!({"root":{"$objectValue":7}}),
        objects: BTreeMap::from([(7, sky_node), (8, child)]).into(),
        fields: BTreeMap::new(),
        base: None,
        road_records: Default::default(),
    };
    let raw = ResourceAsset::from_graph(graph, 0).unwrap();
    let variant = super::RaceWorldLook::skydome_variant(&raw).unwrap();
    let before: serde_json::Value = serde_json::from_str(&raw.projection().unwrap()).unwrap();
    let after: serde_json::Value = serde_json::from_str(&variant.projection().unwrap()).unwrap();
    assert_eq!(after["root"]["nativeSceneRoots"], json!([7]));
    assert_eq!(before["objects"]["7"]["slots"][10]["zWrite"], 1);
    for node in ["7", "8"] {
        assert_eq!(
            after["objects"][node]["slots"][10],
            json!({"kind":"zbuffer", "zFunc":8, "zWrite":0})
        );
    }
    let parent = super::RaceWorldLook::SKYDOME_PARENT;
    assert_eq!([parent[0], parent[6], parent[9], parent[16]], [0.01, -0.01, 0.01, 1.]);
}

#[test]
fn packed_pause_menu_keeps_native_ui_without_revealing_warp_instruments() {
    let mut warp = Warp::default();
    warp.enter(None, 1000, None);
    let frame = NormalRaceFrame::plan(
        FrameStage::Paused,
        Some(warp.view(1500)),
        600,
        FrameCapabilities {
            surface_ready: true,
            race_hud: true,
            packed_pause_menu: true,
            ..Default::default()
        },
        settings(super::Antialiasing::Off),
        super::HudTiming {
            paused: true,
            ..Default::default()
        },
        None,
    );
    assert!(!frame.hud.screen_visible);
    assert!(frame.hud.pause_menu_visible);
    assert!(frame.passes.contains(&Hud {
        instruments: false,
        actions: ActionWindows::Hidden
    }));
}

fn web_capabilities() -> FrameCapabilities {
    FrameCapabilities {
        surface_ready: true,
        boost_blur: true,
        fxaa: true,
        outlines: true,
        rewind_trail: true,
        rewind_feedback: true,
        race_hud: true,
        action_windows: true,
        warp_bars: true,
        native_ui: true,
        ..Default::default()
    }
}

#[test]
fn resident_classic_world_plans_target_and_outline_passes() {
    use super::WorldMode::{DirectD16Resolve, DirectD32, OffscreenCopy};
    use crate::{race_lifecycle, simulation, world_scene};
    use bevy::prelude::World as EcsWorld;

    let mut world = EcsWorld::new();
    world.init_resource::<simulation::Owner>();
    simulation::initialize(&mut world);
    world.init_resource::<crate::views::Handles>();
    world.init_resource::<crate::gpu_publication::Queue>();
    world.init_resource::<race_lifecycle::Sessions>();
    let session = simulation::begin(&mut world).unwrap();
    let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
    let view = crate::views::create_view(&mut world).unwrap();
    world_scene::create(&mut world, view, session, false).unwrap();

    // The browser supplies capabilities, not conclusions derived from AA or format.
    let web = FrameCapabilities {
        depth_resolve: true,
        ..web_capabilities()
    };
    for (depth16, method, caps, mode, split) in [
        (false, super::Antialiasing::Off, web, DirectD32, false),
        (false, super::Antialiasing::Fxaa, web, OffscreenCopy, true),
        (
            false,
            super::Antialiasing::Fxaa,
            FrameCapabilities {
                direct_outlines: true,
                ..web
            },
            DirectD32,
            true,
        ),
        (true, super::Antialiasing::Off, web, DirectD16Resolve, false),
        (
            true,
            super::Antialiasing::Off,
            FrameCapabilities {
                depth_resolve: false,
                ..web
            },
            OffscreenCopy,
            false,
        ),
        (
            true,
            super::Antialiasing::Fxaa,
            FrameCapabilities {
                direct_outlines: true,
                ..web
            },
            OffscreenCopy,
            true,
        ),
        (
            true,
            super::Antialiasing::Fxaa,
            FrameCapabilities {
                outlines: false,
                ..web
            },
            DirectD16Resolve,
            false,
        ),
    ] {
        world_scene::get_model_mut(&mut world, view)
            .unwrap()
            .instance
            .depth16 = depth16;
        let frame = NormalRaceFrame::from_resident(
            &world,
            session,
            race,
            view,
            0,
            720,
            caps,
            settings(method),
            None,
        )
        .unwrap();
        let draw = frame.world.unwrap();
        assert_eq!(
            (draw.mode, draw.depth16, draw.split_outlines),
            (mode, depth16, split)
        );
        assert_eq!(draw.direct, mode != OffscreenCopy);
        assert_eq!(draw.depth_resolve, mode == DirectD16Resolve);
        assert_eq!(
            frame.passes[1],
            FramePass::World {
                depth_resolve: draw.depth_resolve
            }
        );
        if draw.depth_resolve {
            assert_eq!(
                frame.passes[1].port_row(3, view, [960, 720]).unwrap()[..4],
                [21, 3, view, 0]
            );
        }
        assert_eq!(frame.passes.contains(&FramePass::Outlines), split);
        if split {
            let aa = frame
                .passes
                .iter()
                .position(|pass| *pass == FramePass::Antialiasing { method })
                .unwrap();
            assert_eq!(frame.passes[aa + 1], FramePass::Outlines);
            assert!(matches!(frame.passes[aa + 2], FramePass::Hud { .. }));
        }
    }

    let blocked = FrameCapabilities {
        surface_ready: false,
        ..web
    };
    let frame = NormalRaceFrame::from_resident(
        &world,
        session,
        race,
        view,
        0,
        720,
        blocked,
        settings(super::Antialiasing::Fxaa),
        None,
    )
    .unwrap();
    assert!(frame.world.is_none() && frame.passes.is_empty());
    world_scene::drift_pbr(&mut world, view, "{}").unwrap();
    let frame = NormalRaceFrame::from_resident(
        &world,
        session,
        race,
        view,
        0,
        720,
        web,
        settings(super::Antialiasing::Off),
        None,
    )
    .unwrap();
    assert!(frame.world.is_none());
}

#[test]
fn solo_pet_samples_the_hud_anchor_through_countdown_go_and_retry() {
    use crate::{engine_frame, race_lifecycle, simulation};
    use bevy::prelude::World;
    use openkart_resources::parameters::{RacePetCommand, RacePetCountdown};

    let mut world = World::new();
    world.init_resource::<simulation::Owner>();
    simulation::initialize(&mut world);
    world.init_resource::<race_lifecycle::Sessions>();
    let session = simulation::begin(&mut world).unwrap();
    let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
    let step = |world: &mut World, now| {
        let time = race_lifecycle::command(world, session, race, 10, &[now, 1.]).unwrap()[0] as u32;
        let state = race_lifecycle::command(
            world,
            session,
            race,
            2,
            &[f64::from(time), 0., 0., 3., 3.],
        )
        .unwrap();
        let revision = engine_frame::revision(world, session, race).unwrap();
        let life = race_lifecycle::read(world, session, race).unwrap();
        let frame = NormalRaceFrame::from_lifecycle(
            life,
            time,
            600,
            web_capabilities(),
            settings(super::Antialiasing::Off),
            None,
        )
        .unwrap();
        let pet = frame.pet_clock(revision.generation, state[2] as u32);
        (frame, pet)
    };
    let mut pet = RacePetCountdown::default();
    for time in [0., 1_000., 3_999.] {
        let (frame, clock) = step(&mut world, time);
        assert!(!frame.hud.timing.countdown.visible);
        assert_eq!(clock.countdown_start_ms, None);
        assert!(pet.step(3, clock).unwrap().is_empty());
    }
    let (start, clock) = step(&mut world, 4_000.);
    assert!(start.hud.timing.countdown.visible);
    assert_eq!(
        serde_json::to_value(start).unwrap()["hud"]["timing"]["countdown"]["controlStartMs"],
        14_000.
    );
    assert_eq!(clock.countdown_start_ms, Some(4000));
    assert!(pet.step(3, clock).unwrap().is_empty());
    let (_, two) = step(&mut world, 5_000.);
    assert_eq!(
        pet.step(3, two).unwrap(),
        [RacePetCommand::Jump {
            generation: 1,
            at: 5000
        }]
    );
    assert!(pet.step(3, two).unwrap().is_empty());
    let (_, one) = step(&mut world, 6_000.);
    assert_eq!(
        pet.step(3, one).unwrap(),
        [RacePetCommand::Land { generation: 1 }]
    );
    let (go, racing) = step(&mut world, 7_000.);
    assert_eq!(go.stage, FrameStage::Driving);
    assert!(!go.hud.timing.countdown.visible);
    assert_eq!(
        go.hud.timing.countdown.scene_start(17_000., 3600.),
        Some(14_000.)
    );
    assert_eq!(go.hud.timing.countdown.scene_start(17_600., 3600.), None);
    assert!(pet.step(3, racing).unwrap().is_empty());

    race_lifecycle::command(&mut world, session, race, 1, &[]).unwrap();
    engine_frame::commit(&mut world, session, race, true).unwrap();
    let (first_retry_frame, retry) = step(&mut world, 30_000.);
    assert_eq!(first_retry_frame.hud.timing.time_ms, 10_000.);
    assert_eq!(first_retry_frame.world_time_ms(0.), 0.);
    assert_eq!(retry.countdown_start_ms, None);
    assert_eq!(
        pet.step(3, retry).unwrap(),
        [RacePetCommand::Begin {
            generation: 2,
            seed: 1
        }]
    );
    for time in [31_000., 34_000.] {
        let (_, clock) = step(&mut world, time);
        assert!(pet.step(3, clock).unwrap().is_empty());
    }
    let (_, two) = step(&mut world, 35_000.);
    assert_eq!(
        pet.step(3, two).unwrap(),
        [RacePetCommand::Jump {
            generation: 2,
            at: 5000
        }]
    );
    assert!(pet.step(3, two).unwrap().is_empty());
}

#[test]
fn touch_hud_uses_the_current_countdown_and_slots_and_freezes_when_paused() {
    use crate::race_lifecycle::{self, Sessions};
    use bevy::prelude::World;
    use openkart_race_hud::touch::nitro_slots;
    use serde_json::json;

    let mut world = World::new();
    world.init_resource::<crate::simulation::Owner>();
    crate::simulation::initialize(&mut world);
    world.init_resource::<Sessions>();
    let session = crate::simulation::begin(&mut world).unwrap();
    let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
    let request = |world: &mut World, time, slots, surface, historical: Option<super::HistoricalFrame>| {
        let life = race_lifecycle::read(world, session, race).unwrap();
        let frame = NormalRaceFrame::from_lifecycle(
            life,
            time,
            640,
            FrameCapabilities {
                surface_ready: surface,
                ..web_capabilities()
            },
            settings(super::Antialiasing::Off),
            historical,
        )
        .unwrap();
        let touch = frame.touch_hud(
            world,
            Some(nitro_slots(slots)),
            &serde_json::from_value(json!({
                "minimap": {
                    "toolbarSize": [1136, 640], "pad": [0, 0, 1136, 640],
                    "canvas": [0, 0, 1136, 640], "viewport": [1136, 640], "hudOrigin": [0, 0]
                }
            }))
            .unwrap(),
            super::TouchControlGate {
                surface_ready: surface, finish_menu: false, rewinding: historical.is_some(), settings_open: false,
            },
        ).unwrap();
        (frame.hud.timing.countdown, touch)
    };
    let step = |world: &mut World, time| {
        race_lifecycle::command(world, session, race, 2, &[time, 1., 1., 3., 3.]).unwrap();
    };
    let loaded = [(6., false), (-1., false), (14., false)];
    for time in [10_000., 11_000., 13_999.] {
        step(&mut world, time);
    }
    let (countdown, touch) = request(&mut world, 13_999, loaded, true, None);
    assert!(!countdown.visible && !touch.nitro_usable);
    assert_eq!(touch.nitro_slots, [true, false, false]);

    step(&mut world, 14_000.);
    let (countdown, touch) = request(&mut world, 14_000, loaded, true, None);
    assert!(countdown.visible && !touch.nitro_usable);
    assert_eq!(countdown.elapsed_seconds, 0.);
    assert!(touch.minimap_rect.is_some());

    for time in [15_000., 16_000., 16_999.] {
        step(&mut world, time);
    }
    let (countdown, _) = request(&mut world, 16_999, loaded, true, None);
    assert!(countdown.visible);
    assert_eq!(countdown.elapsed_seconds, 2.999);
    step(&mut world, 17_000.);
    let reordered = [(-1., false), (6., false), (14., false)];
    let (countdown, touch) = request(&mut world, 17_000, reordered, true, None);
    assert!(!countdown.visible && touch.nitro_usable);
    assert_eq!(countdown.scene_start(17_000., 3600.), Some(14_000.));
    assert_eq!(touch.nitro_slots, [false, true, false]);
    assert_eq!(
        serde_json::to_value(&touch).unwrap()["nitroSlots"],
        json!([false, true, false])
    );

    let disabled = [(-1., false), (6., true), (14., false)];
    assert_eq!(
        request(&mut world, 17_100, disabled, true, None).1.nitro_slots,
        [false; 3]
    );
    assert_eq!(
        request(&mut world, 17_200, reordered, true, None).1.nitro_slots,
        [false, true, false]
    );
    assert!(request(&mut world, 17_200, reordered, false, None)
        .1
        .minimap_rect
        .is_none());

    race_lifecycle::command(&mut world, session, race, 3, &[17_250.]).unwrap();
    assert!(!request(&mut world, 17_250, reordered, true, None).1.nitro_usable);
    let history = super::HistoricalFrame {
        time_ms: 17_020.,
        animation_time_ms: 17_300.,
    };
    let (countdown, preview) = request(&mut world, 17_300, loaded, true, Some(history));
    assert_eq!(preview.nitro_slots, [true, false, false]);
    assert!(!preview.nitro_usable && !countdown.visible);
    race_lifecycle::command(&mut world, session, race, 3, &[17_500.]).unwrap();
    assert!(request(&mut world, 17_250, reordered, true, None).1.nitro_usable);
}

#[test]
fn historical_frame_keeps_driving_layers_and_hides_the_pause_menu() {
    use crate::race_lifecycle::{self, Sessions};
    use bevy::prelude::World;
    use serde_json::json;

    let mut world = World::new();
    world.init_resource::<crate::simulation::Owner>();
    crate::simulation::initialize(&mut world);
    world.init_resource::<Sessions>();
    let session = crate::simulation::begin(&mut world).unwrap();
    let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
    for time in [10000., 11000., 14000., 15000., 16000., 17000.] {
        race_lifecycle::command(&mut world, session, race, 2, &[time, 1., 1., 3., 3.]).unwrap();
    }
    race_lifecycle::command(&mut world, session, race, 3, &[22285.]).unwrap();

    let life = race_lifecycle::read(&world, session, race).unwrap();
    let settings = settings(super::Antialiasing::Fxaa);
    let capabilities = web_capabilities();
    let ordinary =
        NormalRaceFrame::from_lifecycle(life, 20219, 720, capabilities, settings, None).unwrap();
    assert_eq!(ordinary.stage, FrameStage::Paused);
    assert!(ordinary.hud.pause_menu_visible);

    let clocks = json!({"timeMs":20219,"animationTimeMs":24351});
    let historical: super::HistoricalFrame = serde_json::from_value(clocks).unwrap();
    let preview = NormalRaceFrame::from_lifecycle(
        life,
        22285,
        720,
        capabilities,
        settings,
        Some(historical.validate().unwrap()),
    )
    .unwrap();
    assert_eq!(preview.stage, FrameStage::Driving);
    assert_eq!(preview.hud.timing.elapsed_ms, 3219.);
    assert!(preview.hud.timing.paused);
    assert!(!preview.hud.pause_menu_visible);
    assert!(!preview.hud.pause_cancel_visible);
    assert_eq!(preview.hud_layers, ordinary.hud_layers);
    assert_eq!(preview.passes, ordinary.passes);
}

#[test]
fn touch_controls_follow_the_resident_kart_through_go_and_input_holds() {
    use crate::race_lifecycle::{self, Sessions};
    use bevy::prelude::World;
    use openkart_simulation::app_runtime as core;

    let mut world = World::new();
    world.init_resource::<crate::simulation::Owner>();
    crate::simulation::initialize(&mut world);
    world.init_resource::<Sessions>();
    let session = crate::simulation::begin(&mut world).unwrap();
    let race = race_lifecycle::create(&mut world, session, &[], false).unwrap();
    core::in_world(&mut world, || {
        core::prepare();
        core::batch(&[1, 46, 51], &[1., 1., 1., 1., 0., 1., 2., 0., 0., 0., 0.]).unwrap();
        core::physics::with_phase(|phase| {
            let numbers = phase.values_mut();
            numbers[66] = 0.5; // The actual small-boost window timer.
            numbers[39] = 40.; // Secondary charge numerator.
            numbers[301] = 50.; // Secondary capacity.
            phase.flags_mut()[6] = 1;
            Ok(())
        })
        .unwrap();
    });
    let step = |world: &mut World, time| {
        race_lifecycle::command(world, session, race, 2, &[time, 1., 1., 3., 3.]).unwrap();
    };
    let gate = super::TouchControlGate {
        surface_ready: true,
        finish_menu: false,
        settings_open: false,
        rewinding: false,
    };
    let input = super::TouchControlInput {
        input_active: true,
        launched: false,
        start_pressed: false,
        small_boost_consumed: false,
    };
    let sample = |world: &mut World, time, input, gate, historical| {
        let frame = NormalRaceFrame::from_lifecycle(
            race_lifecycle::read(world, session, race).unwrap(),
            time,
            640,
            web_capabilities(),
            settings(super::Antialiasing::Off),
            historical,
        )
        .unwrap();
        frame
            .touch_hud(
                world,
                Some([true, false, false]),
                &super::TouchRequest {
                    minimap: None,
                    controls: Some(input),
                    start_artwork: None,
                    editing: false,
                },
                gate,
            )
            .unwrap()
    };
    step(&mut world, 10_000.);
    step(&mut world, 11_000.);
    let preroll = sample(&mut world, 13_999, input, gate, None)
        .controls
        .unwrap();
    assert!(preroll.available && preroll.drive_available);
    assert!(!preroll.start.visible && !preroll.start.can_launch);
    step(&mut world, 14_000.);
    let launch = sample(&mut world, 14_000, input, gate, None)
        .controls
        .unwrap();
    assert!(launch.start.visible && launch.start.can_launch);
    assert_eq!(launch.start.animation_seconds, 0.);
    assert!(!launch.secondary.unwrap().usable);
    for time in [15_000., 16_000., 16_999.] {
        step(&mut world, time);
    }
    assert_eq!(
        sample(&mut world, 16_999, input, gate, None)
            .controls
            .unwrap()
            .start
            .animation_seconds,
        2.999
    );

    step(&mut world, 17_000.);
    let launched = super::TouchControlInput {
        launched: true,
        ..input
    };
    let go = sample(&mut world, 17_000, launched, gate, None);
    assert!(go.nitro_usable);
    let go = go.controls.unwrap();
    assert!(go.small_boost_usable);
    assert!(!go.start.visible && !go.start.can_launch);
    assert_eq!(go.start.animation_seconds, 3.);
    let secondary = go.secondary.unwrap();
    assert!(secondary.active && secondary.usable);
    assert_eq!(secondary.charge, 0.8);

    let pressed = super::TouchControlInput {
        start_pressed: true,
        small_boost_consumed: true,
        ..launched
    };
    let held = sample(&mut world, 17_020, pressed, gate, None)
        .controls
        .unwrap();
    assert!(held.start.visible && !held.start.can_launch);
    assert!(!held.small_boost_usable);
    assert_eq!(held.small_boost_ready, Some(true));
    let blurred = super::TouchControlInput {
        input_active: false,
        ..pressed
    };
    let no_focus = sample(&mut world, 17_020, blurred, gate, None);
    assert!(!no_focus.nitro_usable);
    assert!(!no_focus.controls.unwrap().drive_available);

    race_lifecycle::command(&mut world, session, race, 3, &[17_200.]).unwrap();
    let paused = sample(&mut world, 17_300, pressed, gate, None)
        .controls
        .unwrap();
    assert!(paused.available && paused.paused);
    assert!(!paused.drive_available && !paused.start.visible && !paused.small_boost_usable);
    assert!(!paused.secondary.unwrap().usable);

    let preview_gate = super::TouchControlGate {
        rewinding: true,
        ..gate
    };
    let history = super::HistoricalFrame {
        time_ms: 17_020.,
        animation_time_ms: 17_600.,
    };
    let preview = sample(&mut world, 17_300, pressed, preview_gate, Some(history));
    assert!(!preview.nitro_usable);
    let preview = preview.controls.unwrap();
    assert!(!preview.available && !preview.drive_available && !preview.start.visible);
    assert!(preview.small_boost_ready.is_none() && preview.secondary.is_none());
    race_lifecycle::command(&mut world, session, race, 3, &[17_500.]).unwrap();
    let canceled = sample(&mut world, 17_200, pressed, gate, None)
        .controls
        .unwrap();
    assert!(canceled.drive_available);
    assert!(!canceled.small_boost_usable); // Preview didn't clear the pending manual pulse.

    core::in_world(&mut world, || {
        core::physics::with_phase(|phase| {
            phase.values_mut()[66] = 0.;
            phase.values_mut()[301] = 0.;
            phase.flags_mut()[6] = 0;
            Ok(())
        })
    })
    .unwrap();
    let released = sample(&mut world, 17_220, launched, gate, None)
        .controls
        .unwrap();
    assert_eq!(released.small_boost_ready, Some(false));
    assert!(!released.small_boost_usable && released.secondary.is_none());
}

#[test]
fn finish_bars_reveal_in_the_effective_clock_then_cover_the_results_world() {
    let mut capabilities = web_capabilities();
    let mut timing = super::HudTiming { time_ms: 10_000., ..Default::default() };
    let mut finish = super::FinishFrame {
        stage: super::FinishStage::Finish,
        finish_at_ms: Some(10_000.),
        ..Default::default()
    };
    let plan = |stage, caps, timing, finish| NormalRaceFrame::plan(
        stage, None, 900, caps, settings(super::Antialiasing::Off), timing, Some(finish),
    );
    capabilities.finish_bars = true;
    assert!(!plan(FrameStage::Finish, capabilities, timing, finish).passes.iter().any(|pass| matches!(pass, FinishBars { .. })));
    timing.time_ms += 188.;
    let reveal = plan(FrameStage::Finish, capabilities, timing, finish);
    assert!(reveal.passes.ends_with(&[FinishBars { height: 42 }, NativeUi { race_screen: false }, Present]));
    assert_eq!(reveal.hud_layers, [super::HudLayer::ClassicFinish]);
    timing.time_ms += 4000.;
    finish.stage = super::FinishStage::Results;
    let results = plan(FrameStage::Results, capabilities, timing, finish);
    assert!(results.passes.ends_with(&[FinishBars { height: 84 }, NativeUi { race_screen: false }, Present]));
    assert!(results.hud_layers.is_empty());
    capabilities.finish_bars = false;
    assert!(!plan(FrameStage::Results, capabilities, timing, finish).passes.iter().any(|pass| matches!(pass, FinishBars { .. })));
}

fn settings(method: super::Antialiasing) -> FrameSettings {
    FrameSettings {
        boost_blur: true,
        antialiasing: method,
        hud_screen_visible: true,
        ..Default::default()
    }
}

#[test]
fn web_blur_precedes_the_trail_barrier_and_ui_follows_world_overlays() {
    let frame = NormalRaceFrame::plan(
        FrameStage::Driving,
        None,
        600,
        web_capabilities(),
        settings(super::Antialiasing::Fxaa),
        super::HudTiming::default(),
        None,
    );
    assert_eq!(
        frame.passes,
        [
            Clear,
            World {
                depth_resolve: false
            },
            BoostBlur,
            RewindTrail,
            RewindFeedback,
            Antialiasing {
                method: super::Antialiasing::Fxaa
            },
            Outlines,
            Hud {
                instruments: true,
                actions: ActionWindows::Visible
            },
            NativeUi { race_screen: true },
            Present,
        ]
    );
    let json = serde_json::to_value(&frame).unwrap();
    assert_eq!(json["passes"][1]["depthResolve"], false);
    assert_eq!(json["passes"][8]["raceScreen"], true);
}

#[test]
fn warp_owns_hud_visibility_and_restores_it_after_the_letterbox() {
    let mut warp = Warp::default();
    warp.enter(None, 1000, None);
    let build = |warp: &Warp, time| {
        NormalRaceFrame::plan(
            FrameStage::Driving,
            Some(warp.view(time)),
            600,
            web_capabilities(),
            settings(super::Antialiasing::Off),
            super::HudTiming::default(),
            None,
        )
    };
    let held = build(&warp, 1500);
    assert_eq!(
        &held.passes[6..],
        &[
            Hud {
                instruments: false,
                actions: ActionWindows::WrongWayOnly
            },
            WarpBars { height: 56 },
            NativeUi { race_screen: false },
            Present,
        ]
    );
    warp.reset();
    let resumed = build(&warp, 5500);
    assert_eq!(
        &resumed.passes[6..],
        &[
            Hud {
                instruments: true,
                actions: ActionWindows::Visible
            },
            NativeUi { race_screen: true },
            Present,
        ]
    );
}

#[test]
fn desktop_uses_distinct_aa_rows_and_unavailable_surface_encodes_nothing() {
    let desktop = FrameCapabilities {
        surface_ready: true,
        depth_resolve: true,
        fxaa: true,
        smaa: true,
        hud_depth: true,
        race_hud: true,
        ..Default::default()
    };
    for (method, opcode) in [
        (super::Antialiasing::Fxaa, 10),
        (super::Antialiasing::Smaa, 23),
    ] {
        let frame = NormalRaceFrame::plan(
            FrameStage::Paused,
            None,
            360,
            desktop,
            settings(method),
            super::HudTiming::default(),
            None,
        );
        assert_eq!(
            frame.passes,
            [
                Clear,
                World {
                    depth_resolve: true
                },
                Antialiasing { method },
                ClearHudDepth,
                Hud {
                    instruments: true,
                    actions: ActionWindows::Hidden
                },
                Present,
            ]
        );
        assert_eq!(
            frame.passes[2].port_row(7, 9, [640, 360]).unwrap()[..6],
            [opcode, 7, 0, 0, 640, 360]
        );
    }
    let unsupported = NormalRaceFrame::plan(
        FrameStage::Driving,
        None,
        360,
        web_capabilities(),
        settings(super::Antialiasing::Smaa),
        super::HudTiming::default(),
        None,
    );
    assert!(!unsupported
        .passes
        .iter()
        .any(|pass| matches!(pass, Antialiasing { .. })));
    let unavailable = NormalRaceFrame::plan(
        FrameStage::Results,
        None,
        360,
        FrameCapabilities::default(),
        settings(super::Antialiasing::Off),
        super::HudTiming::default(),
        None,
    );
    assert_eq!(unavailable.stage, FrameStage::Results);
    assert!(unavailable.passes.is_empty());
}
