use super::*;
use openkart_race_engine::race_frame_presentation::FramePass;
use openkart_rules::race_items::PhaseEvent;
use std::path::Path;

fn receive(media: &mut ItemMedia, time: u32) {
    media.view.now = time;
    media.view.cues.push(PhaseEvent {
        cloud_ms: None,
        anchor: None,
        serial: time.into(),
        cast: None,
        time,
        owner: 8,
        target: 0,
        item: Some(Item::Cloud2),
        phase: "cloudScreen".into(),
    });
}

fn draw(
    gpu: &mut BevyRenderer,
    screens: &mut ItemScreens,
    media: &ItemMedia,
    obs: &FrameObservation,
    target: u32,
    size: [u32; 2],
    expected: Option<(u32, [u32; 4])>,
) -> Result<Vec<u8>, String> {
    screens.observe(media, obs);
    let mut commands = FramePass::Clear.port_row(target, 0, size).unwrap().to_vec();
    let mut bytes = vec![0; 256];
    screens
        .emit(gpu, target, size, &mut commands, &mut bytes)
        .map_err(msg)?;
    let mut floats = vec![0., 0., 0., 1.];
    screens
        .bind_cloud_viewport(&mut commands, &mut floats)
        .map_err(msg)?;
    if let Some((view, [x, y, w, h])) = expected {
        assert_eq!(commands.len(), 160);
        assert_eq!(
            &commands[40..48],
            &[0, target, 2, 0, 0, 0, size[0], size[1]]
        );
        assert_eq!(&commands[80..87], &[11, target, view, x, y, w, h]);
        assert_eq!(&commands[40..80], &commands[120..160]);
        let crop = match size {
            [640, 480] => Some([-80., -60.]),
            [799, 599] => Some([0., -1.]),
            [960, 540] => Some([80., -30.]),
            _ => None,
        };
        if let Some([vx, vy]) = crop {
            assert_eq!(&commands[87..89], &[4, 2]);
            assert_eq!(&floats[4..], &[vx, vy, 800., 600., 0., 1.]);
        } else {
            assert_eq!(&commands[87..89], &[0, 0]);
            assert_eq!(floats.len(), 4);
        }
    } else {
        assert_eq!(commands.len(), 40);
    }
    gpu.port_frame(0., &commands, &floats, &bytes, target, &[], 4)
        .map_err(msg)?;
    let (actual, pixels) = gpu.read_presented_rgba(target).map_err(msg)?;
    assert_eq!(actual, size);
    let lit = pixels.chunks_exact(4).filter(|p| p[..3] != [0; 3]).count();
    eprintln!("cloud {size:?} {} {expected:?} lit={lit}", media.view.now);
    if expected.is_none() {
        assert_eq!(lit, 0);
    }
    Ok(pixels)
}

#[test]
#[ignore = "requires both CN packs and an isolated desktop GPU process"]
fn cloud_offscreen() -> Result<(), String> {
    crate::tests::run_item_gpu_test(check_cloud_offscreen)
}

fn check_cloud_offscreen() -> Result<(), String> {
    let mut gpu = pollster::block_on(BevyRenderer::offscreen([1024, 768], true)).map_err(msg)?;
    let session = gpu.simulation_begin().map_err(msg)?;
    let data = std::env::var("OPENKART_TEST_P2626_DATA").unwrap();
    let mut c = Client::open(Path::new(&data))?;
    assert!(cloud_scene(&mut c, "missing").is_err());
    for i in [1, 2] {
        assert!(cloud(&mut gpu, &mut c, session, i).is_err());
    }
    let mut screens = ItemScreens::default();
    let mut media = ItemMedia::default();
    media.models.insert("cloud2".into(), String::new());
    screens.load(&mut gpu, &mut c, session, &media);
    let view = screens.panels[0].unwrap();
    assert_eq!(screens.panels, [Some(view), None, None]);
    let mut obs = FrameObservation::default();
    let mut reference = None;
    for (size, rect) in [
        ([800, 600], [0, 0, 800, 600]),
        ([640, 480], [0, 0, 640, 480]),
        ([799, 599], [0, 0, 799, 599]),
        ([1024, 768], [0, 0, 1024, 768]),
        ([960, 540], [80, 0, 800, 540]),
    ] {
        let target = gpu
            .port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &[], true)
            .map_err(msg)?;
        let visible = Some((view, rect));
        media.view.cues.clear();
        receive(&mut media, 52680);
        let first = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
        let state = gpu.panel_state(view).map_err(msg)?;
        assert_eq!(state[0], 1.);
        assert_eq!(&state[2..4], &[52680., 2000.]);
        let frozen = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
        assert!(first == frozen);
        assert_eq!(gpu.panel_state(view).map_err(msg)?, state);
        media.view.now += 512;
        let later = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
        assert!(later != first);
        assert_eq!(gpu.panel_state(view).map_err(msg)?, state);
        assert!(later.chunks_exact(4).any(|p| p[..3] != [0; 3]));
        if size == [800, 600] {
            reference = Some(later.clone());
        }
        if size[0] < 800 {
            let [w, h] = size.map(|n| n as usize);
            let ox = (800 - w) / 2;
            let oy = (600 - h) / 2;
            let src = reference.as_ref().unwrap();
            let mut differing = 0;
            for (i, row) in later.chunks_exact(w * 4).enumerate() {
                let start = ((oy + i) * 800 + ox) * 4;
                differing += row
                    .iter()
                    .zip(&src[start..start + w * 4])
                    .filter(|(a, b)| a.abs_diff(**b) > 2)
                    .count();
            }
            eprintln!("crop {size:?} origin={ox},{oy} diff={differing}");
            assert_eq!(differing, 0);
        }
        if size == [960, 540] {
            for (row, src) in later
                .chunks_exact(960 * 4)
                .zip(reference.as_ref().unwrap().chunks_exact(800 * 4).skip(30))
            {
                assert!(row[..80 * 4].chunks_exact(4).all(|p| p[..3] == [0; 3]));
                assert!(row[880 * 4..].chunks_exact(4).all(|p| p[..3] == [0; 3]));
                assert_eq!(
                    row[80 * 4..880 * 4]
                        .iter()
                        .zip(src)
                        .filter(|(a, b)| a.abs_diff(**b) > 2)
                        .count(),
                    0
                );
            }
        }
        media.view.now = 54680;
        draw(&mut gpu, &mut screens, &media, &obs, target, size, None)?;
        assert_eq!(gpu.panel_state(view).map_err(msg)?[0], 0.);
        receive(&mut media, 64888);
        draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
        let again = gpu.panel_state(view).map_err(msg)?;
        assert_eq!(again[1], state[1] + 1.);
        assert_eq!(again[2], 64888.);
        media.view.now += 512;
        let replay = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
        assert!(replay == later);
        media.focus = 1;
        draw(&mut gpu, &mut screens, &media, &obs, target, size, None)?;
        media.focus = 0;
        for mode in 0..3 {
            draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
            let resumed = gpu.panel_state(view).map_err(msg)?;
            assert_eq!(&resumed[2..4], &[65400., 1488.]);
            media.spectator = mode == 0;
            obs.finished = mode == 1;
            obs.reset_kart_action = mode == 2;
            draw(&mut gpu, &mut screens, &media, &obs, target, size, None)?;
            assert_eq!(gpu.panel_state(view).map_err(msg)?[0], 0.);
            media.spectator = false;
            obs = FrameObservation::default();
        }
        media.view.cues.clear();
        receive(&mut media, 70_000);
        media.view.cues[0].cloud_ms = Some(1400);
        draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
        let short = gpu.panel_state(view).map_err(msg)?;
        assert_eq!(&short[2..4], &[70_000., 1400.]);
        media.view.now = 71_399;
        let last = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
        assert!(last.chunks_exact(4).any(|p| p[..3] != [0; 3]));
        assert_eq!(gpu.panel_state(view).map_err(msg)?, short);
        media.view.now = 71_400;
        draw(&mut gpu, &mut screens, &media, &obs, target, size, None)?;
        assert_eq!(gpu.panel_state(view).map_err(msg)?[0], 0.);
        // The finish frame skips emit. A new hit can arrive before the
        // first blank frame of the next race.
        for immediate in [false, true] {
            receive(&mut media, 80_000);
            draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
            media.view.now += 512;
            let prior = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
            assert!(prior == later);
            let before = gpu.panel_state(view).map_err(msg)?;
            obs.finished = true;
            screens.observe(&media, &obs);
            assert!(screens.active == [None; 3] && screens.playing == [None; 3]);
            assert_eq!(gpu.panel_state(view).map_err(msg)?, before);
            screens.reset();
            obs.finished = false;
            media.view.cues.clear();
            media.view.now = 0;
            if !immediate {
                draw(&mut gpu, &mut screens, &media, &obs, target, size, None)?;
                assert_eq!(gpu.panel_state(view).map_err(msg)?[0], 0.);
            }
            receive(&mut media, 16);
            let fresh = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
            assert!(fresh == first);
            let new = gpu.panel_state(view).map_err(msg)?;
            assert_eq!(&new[..4], &[1., before[1] + 1., 16., 2000.]);
            media.view.now += 512;
            let repeated = draw(&mut gpu, &mut screens, &media, &obs, target, size, visible)?;
            assert!(repeated == later);
            assert_eq!(gpu.panel_state(view).map_err(msg)?, new);
            media.view.now += 2000;
            draw(&mut gpu, &mut screens, &media, &obs, target, size, None)?;
        }
        gpu.port_remove(2, target).map_err(msg)?;
    }
    let (sources, effects) = gpu.view_owned_race_resources(view).map_err(msg)?;
    screens.dispose(&mut gpu);
    assert!(screens.active == [None; 3] && screens.playing == [None; 3]);
    assert!(gpu.panel_state(view).is_err());
    assert!(gpu
        .view_release_verified(view, &sources, &effects)
        .map_err(msg)?);
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut c = Client::open(Path::new(&data))?;
    for i in 0..3 {
        screens.panels[i] = Some(cloud(&mut gpu, &mut c, session, i)?);
    }
    screens.dispose(&mut gpu);
    gpu.simulation_end(session).map_err(msg)?;
    Ok(())
}

#[test]
fn cloud_root_requires_the_single_panel_and_base_profile() {
    let root = json!({"name":"Play1SPanel","children":[],"attributes":[
      {"name":"name","value":"cloud2Effect"},
      {"name":"defaultCameraPos","value":"0.0 -70.0 0.0"},
      {"name":"scene","value":"scene"}
    ]});
    assert_eq!(cloud_panel(&root, true, 0), Some(&root));
    assert!(cloud_panel(&root, false, 0).is_none());
    for i in [1, 2] {
        assert!(cloud_panel(&root, true, i).is_none());
    }
    for index in 0..3 {
        let mut missing = root.clone();
        missing["attributes"].as_array_mut().unwrap().remove(index);
        assert!(cloud_panel(&missing, true, 0).is_none());
    }
    for field in ["name", "children", "attributes"] {
        let mut missing = root.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(cloud_panel(&missing, true, 0).is_none());
    }
    let mut wrong = root.clone();
    wrong["attributes"][0]["value"] = json!("cloud2Effect_0");
    assert!(cloud_panel(&wrong, true, 0).is_none());
    let mut mixed = root.clone();
    mixed["children"] = json!([wrong]);
    assert!(cloud_panel(&mixed, true, 0).is_none());
    assert!(cloud_panel(&mixed, false, 0).is_none());
    for empty in [json!({}), json!({"name":"Container","children":[]})] {
        assert!(cloud_panel(&empty, true, 0).is_none());
        assert!(cloud_panel(&empty, false, 0).is_none());
    }
}

#[test]
#[ignore = "requires P1141, P1243, P1616 and an isolated desktop GPU process"]
fn legacy_story_clouds_load_without_screen_panels() -> Result<(), String> {
    let mut gpu = pollster::block_on(BevyRenderer::offscreen([1024, 768], true)).map_err(msg)?;
    let session = gpu.simulation_begin().map_err(msg)?;
    for version in [1141, 1243, 1616] {
        let data = std::env::var(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let mut c = Client::open(Path::new(&data))?;
        let (mut pack, _) =
            crate::RacePack::discover(Path::new(&data), crate::Region::Cn, &mut |_| {})?;
        for (id, item) in [
            ("chapter_nymph:6:0", Item::Cloud),
            ("extra1:19:0", Item::DarkCloud),
        ] {
            let items = pack.story_mission(id)?.items.unwrap();
            let media = &items.bank.media;
            assert!(media.models.contains_key(item.name()));
            assert!(!media
                .models
                .keys()
                .any(|name| Item::parse(name).and_then(Item::cloud_profile).is_some()));
            let mut screens = ItemScreens::default();
            screens.load(&mut gpu, &mut c, session, media);
            assert_eq!(screens.panels, [None; 3]);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and an offscreen adapter"]
fn overlapping_room_clouds_keep_both_panels_until_their_own_expiry() -> Result<(), String> {
    crate::tests::run_item_gpu_test(check_overlapping_clouds)
}

fn check_overlapping_clouds() -> Result<(), String> {
    use crate::item_media::{Purpose, RaceItems};
    use openkart_rules::race_items::{
        test_fixtures::field, ItemCourse, ItemState, Point, Racer, TrapSite,
    };

    struct Curtain;
    impl ItemCourse for Curtain {
        fn cloud_frame(&mut self, owner: usize) -> Result<[f64; 9], &'static str> {
            // Seat 0 crosses both curtains. Seat 2 crosses only the white one.
            let x = if owner == 2 { 10. } else { 0. };
            Ok([x, 0., 0., 0., 0., 1., 0., 1., 0.])
        }
        fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
            unreachable!()
        }
        fn traps(
            &mut self,
            _: usize,
            _: &Racer,
            _: Item,
        ) -> Result<Option<Vec<TrapSite>>, &'static str> {
            unreachable!()
        }
    }
    let mut gpu = pollster::block_on(BevyRenderer::offscreen([800, 600], true)).map_err(msg)?;
    let session = gpu.simulation_begin().map_err(msg)?;
    let target = gpu
        .port_image(800, 600, &[1001, 1001, 1006, 1006], &[], true)
        .map_err(msg)?;
    // A nonblack background makes a dark curtain distinguishable from no draw.
    let background = [0.2, 0.45, 0.9, 1.];
    let clear = FramePass::Clear.port_row(target, 0, [800, 600]).unwrap();
    gpu.port_frame(0., &clear, &background, &[0; 256], target, &[], 4)
        .map_err(msg)?;
    let (_, empty) = gpu.read_presented_rgba(target).map_err(msg)?;
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(Path::new(&data), crate::Region::Cn)?;
    for team in [false, true] {
        let mut load = |purpose| {
            RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1, 1, 28],
                &[[1e5; 3]],
                team,
                purpose,
            )
        };
        let mut rules = load(Purpose::Grid)?.rules;
        let mut media = load(Purpose::Display)?.media;
        let mut screens = ItemScreens::default();
        screens.load(&mut gpu, &mut client, session, &media);
        let mut second = ItemScreens::default();
        second.load(&mut gpu, &mut client, session, &media);
        let single = second.panels[0].ok_or("missing second driver's curtain")?;
        let white = screens.panels[0].ok_or("missing regular curtain")?;
        let dark = screens.panels[1].ok_or("missing dark curtain")?;
        rules.gear[0].goggles = Some(openkart_rules::race_items::Goggles::default());
        let mut cars = field();
        if team {
            for (car, id) in cars.iter_mut().zip([1, 2, 2]) {
                car.team = Some(id);
            }
        }
        let mut state = ItemState::for_grid([1, 2, 3], 1, 42);
        state.cars[1].slot = Some(Item::Cloud2);
        state.cars[2].slot = Some(Item::DarkCloud2);
        cars[1].pressed = true;
        cars[2].pressed = true;
        state.tick_on_course(&rules, &cars, 0, 0, 0, &mut Curtain)?;
        cars[1].pressed = false;
        cars[2].pressed = false;
        let start = state
            .casts
            .iter()
            .map(|c| c.impact)
            .max()
            .unwrap()
            .div_ceil(16)
            * 16;
        cars[0].pos[2] = 1.;
        cars[2].pos = [-15., 0., 1.];
        state.tick_on_course(&rules, &cars, start, (start / 16).into(), 0, &mut Curtain)?;
        cars[0].pos[2] = -1.;
        cars[2].pos[2] = -1.;
        let crossing = start + 16;
        // The team display first samples a snapshot partway through both effects.
        let delay = if team { 320 } else { 0 };
        if delay != 0 {
            state.tick_on_course(
                &rules,
                &cars,
                crossing,
                (crossing / 16).into(),
                0,
                &mut Curtain,
            )?;
        }
        for (age, expected) in [
            (delay, vec![white, dark]),
            (832, vec![white, dark]),
            (1392, vec![white, dark]),
            (1408, vec![dark]),
            (2000, vec![]),
        ] {
            let now = crossing + age;
            state.tick_on_course(&rules, &cars, now, (now / 16).into(), 0, &mut Curtain)?;
            media.accept_view(state.presentation(), now);
            screens.observe(&media, &FrameObservation::default());
            let mut commands = FramePass::Clear
                .port_row(target, 0, [800, 600])
                .unwrap()
                .to_vec();
            let mut bytes = vec![0; 256];
            screens
                .emit(&mut gpu, target, [800, 600], &mut commands, &mut bytes)
                .map_err(msg)?;
            let views = commands
                .chunks_exact(40)
                .filter(|row| row[0] == 11)
                .map(|row| row[2])
                .collect::<Vec<_>>();
            assert_eq!(views, expected, "team={team} age={age}");
            gpu.port_frame(0., &commands, &background, &bytes, target, &[], 4)
                .map_err(msg)?;
            if matches!(age, 832 | 1408 | 2000) {
                let (size, pixels) = gpu.read_presented_rgba(target).map_err(msg)?;
                assert_eq!(size, [800, 600]);
                let changed = pixels
                    .chunks_exact(4)
                    .zip(empty.chunks_exact(4))
                    .any(|(a, b)| a[..3] != b[..3]);
                assert_eq!(changed, age != 2000, "team={team} age={age}");
            }
            for (view, duration) in [(white, 1400), (dark, 2000)] {
                let status = gpu.panel_state(view).map_err(msg)?;
                assert_eq!(
                    &status[2..4],
                    &[f64::from(crossing + delay), f64::from(duration - delay)]
                );
                assert_eq!(status[0] != 0., age < duration);
            }
            media.focus = 2;
            let visible = age < 2000;
            assert_eq!(media.view.cloud_screen(2), visible.then_some((0, crossing)));
            let pixels = draw(
                &mut gpu,
                &mut second,
                &media,
                &FrameObservation::default(),
                target,
                [800, 600],
                visible.then_some((single, [0, 0, 800, 600])),
            )?;
            if age == 832 {
                assert!(pixels.chunks_exact(4).any(|p| p[..3] != [0; 3]));
            }
            media.focus = 0;
        }
        second.dispose(&mut gpu);
        screens.dispose(&mut gpu);
        for view in [white, dark] {
            assert!(gpu.panel_state(view).is_err());
        }
    }
    gpu.port_remove(2, target).map_err(msg)?;
    gpu.simulation_end(session).map_err(msg)?;
    Ok(())
}

impl ItemScreens {
    pub(crate) fn cloud_panels(&self) -> [Option<u32>; 3] {
        self.panels
    }
}
