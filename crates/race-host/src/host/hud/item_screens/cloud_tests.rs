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
    if let Some((view, [x, y, w, h])) = expected {
        assert_eq!(commands.len(), 160);
        assert_eq!(
            &commands[40..48],
            &[0, target, 2, 0, 0, 0, size[0], size[1]]
        );
        assert_eq!(&commands[80..87], &[11, target, view, x, y, w, h]);
        assert_eq!(&commands[40..80], &commands[120..160]);
    } else {
        assert_eq!(commands.len(), 40);
    }
    gpu.port_frame(0., &commands, &[0., 0., 0., 1.], &bytes, target, &[], 4)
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
        gpu.port_remove(2, target).map_err(msg)?;
    }
    let (sources, effects) = gpu.view_owned_race_resources(view).map_err(msg)?;
    screens.dispose(&mut gpu);
    assert!(screens.active.is_none() && screens.playing.is_none());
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
