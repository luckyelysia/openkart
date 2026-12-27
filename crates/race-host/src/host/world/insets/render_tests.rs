use super::super::tests::cue;
use super::*;
use serde_json::json;

#[test]
fn cut_keys_are_unique_and_cannot_redirect_the_scene() {
    let row = json!({"name":"Cut","attributes":[
        {"name":"name","value":"water"},{"name":"file","value":"water"}
    ]});
    let mut table = json!({"name":"PlayCutList","children":[row]});
    assert_eq!(cut_file(&table, "water"), Some("water"));
    for key in ["rollingBomb", "ufoWarn", "mine"] {
        assert!(cut_file(&table, key).is_none());
    }
    for bad in ["", "../water", "attack_cut", "banana"] {
        table["children"][0]["attributes"][1]["value"] = json!(bad);
        assert!(cut_file(&table, "water").is_none());
    }
    table["children"] = json!([row, row]);
    assert!(cut_file(&table, "water").is_none());
    table["children"] = json!([row]);
    table["name"] = json!("Container");
    assert!(cut_file(&table, "water").is_none());
}

#[test]
fn unordered_cues_replace_only_their_own_window() {
    let mut cuts = Cuts::default();
    let mut view = ItemView {
        now: 100,
        ..Default::default()
    };
    view.allies[2] = 1 << 3;
    let mut unknown = cue(1, Item::WaterBomb, "set", 2, 2);
    unknown.item = Item::parse("rollingBomb");
    unknown.anchor = Some([0.; 3]);
    view.cues.extend([
        unknown,
        cue(2, Item::Ufo, "use", 0, 2),
        cue(3, Item::Banana, "hit", 1, 2),
    ]);
    cuts.observe(&view, 2, 100);
    assert_eq!(cuts.windows, [None, None]);
    view.cues.extend([
        cue(7, Item::Banana, "hit", 2, 0),
        cue(5, Item::Mine, "hit", 2, 0),
        cue(8, Item::Shield, "use", 2, 2),
        cue(6, Item::Ufo, "use", 0, 3),
    ]);
    cuts.observe(&view, 2, 100);
    let original = cuts.windows;
    assert_eq!(cuts.serials, [7, 6]);
    assert_eq!(original[LEFT], Some((Shot::follow("banana", 0), 100)));
    assert_eq!(original[RIGHT], Some((Shot::follow("ufoWarn", 3), 100)));
    view.cues.reverse();
    cuts.observe(&view, 2, 125);
    assert_eq!(cuts.windows, original);
    view.cues.push(cue(9, Item::Mine, "hit", 2, 0));
    cuts.observe(&view, 2, 125);
    assert_eq!(cuts.windows[LEFT], Some((Shot::follow("mine", 0), 125)));
    assert_eq!(cuts.windows[RIGHT], original[RIGHT]);
    view.now += CUT_MS[RIGHT];
    cuts = Cuts::default();
    cuts.observe(&view, 2, view.now);
    assert_eq!(cuts.windows, [None, None]);
}

#[test]
#[ignore = "requires both CN packs and an isolated desktop GPU process"]
fn cut_panels_offscreen() -> Result<(), String> {
    use std::path::Path;
    let err = |e: RuntimeError| e.to_string();
    let size = [800, 600];
    let mut gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(err)?;
    let session = gpu.simulation_begin().map_err(err)?;
    let target = gpu
        .port_image(800, 600, &[1001, 1001, 1006, 1006], &[], true)
        .map_err(err)?;
    for (pack, panels) in [
        ("OPENKART_TEST_P2626_DATA", 8),
        ("OPENKART_TEST_P3563_DATA", 1),
        ("OPENKART_TEST_P219_DATA", 7),
        ("OPENKART_TEST_P872_DATA", 7),
        ("OPENKART_TEST_P1141_DATA", 7),
        ("OPENKART_TEST_P1243_DATA", 7),
        ("OPENKART_TEST_P1616_DATA", 7),
    ] {
        let classic = panels == 7;
        let Some(data) = std::env::var_os(pack) else {
            assert!(classic, "missing {pack}");
            continue;
        };
        let mut client = Client::open(Path::new(&data))?;
        assert_eq!(client.is_p2626(), panels == 8);
        let mut frame = Frame {
            renderer: &mut gpu,
            client: &mut client,
            parent: 0,
            session,
            target,
            time: 0.,
            now: 500,
            size,
            roster_bottom: 0,
            clear: [0.; 4],
        };
        let mut windows = [Window::default(), Window::default()];
        let mut seen = Vec::new();
        for (index, key) in [
            (LEFT, "banana"),
            (LEFT, "magnet"),
            (LEFT, "missile"),
            (LEFT, "ufo"),
            (RIGHT, "ufoWarn"),
            (LEFT, "water"),
            (LEFT, "mine"),
            (LEFT, "forceZone"),
            (LEFT, "barricade"),
            (LEFT, "banana"),
        ] {
            if classic && key == "barricade" {
                continue;
            }
            let w = &mut windows[index];
            w.prepare(&mut frame, index, key, 8, None).map_err(err)?;
            w.prepare(&mut frame, index, key, 508, None).map_err(err)?;
            let draw = w.draw.unwrap();
            assert_eq!(
                &draw[3..7],
                &[if index == RIGHT { 400 } else { 0 }, 300, 400, 300]
            );
            if index == LEFT {
                seen.push(draw[2]);
            }
            let mut commands = FramePass::Clear.port_row(target, 0, size).unwrap().to_vec();
            commands.extend(draw);
            frame
                .renderer
                .port_frame(0., &commands, &[0., 0., 0., 1.], &[0; 256], target, &[], 4)
                .map_err(err)?;
            let (_, pixels) = frame.renderer.read_presented_rgba(target).map_err(err)?;
            let lit = pixels.chunks_exact(4).filter(|p| p[..3] != [0; 3]).count();
            eprintln!("cut {pack} {key} view={} lit={lit}", draw[2]);
            assert!(lit > 0);
        }
        assert_eq!(seen.first(), seen.last());
        assert_eq!(windows[LEFT].panels.len(), panels);
        assert_eq!(windows[RIGHT].panels.len(), 1);
        assert_ne!(windows[LEFT].image, windows[RIGHT].image);
        let image = windows[LEFT].image.unwrap();
        for path in [
            "stage_/common/cut/missing.1s",
            "stage_/common/cut/playCut.bml",
        ] {
            assert!(InsetPanel::load(frame.renderer, frame.client, session, path, image).is_err());
        }
        if frame.client.is_p2626() {
            assert!(play_cut(frame.client, "stage_/common/cut/missing.bml", "water").is_err());
            assert!(play_cut(frame.client, PLAY_CUT[LEFT], "rollingBomb").is_err());
            assert!(play_cut(frame.client, PLAY_CUT[RIGHT], "ufo").is_err());
        }
        for window in &mut windows {
            window.dispose(frame.renderer);
            assert!(window.panels.is_empty() && window.image.is_none());
        }
    }
    gpu.port_remove(2, target).map_err(err)?;
    gpu.simulation_end(session).map_err(err)?;
    Ok(())
}
