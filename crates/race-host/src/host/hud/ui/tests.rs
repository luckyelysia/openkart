use super::*;

#[test]
fn hud_bounds_distinguish_missing_geometry_from_a_failed_query() {
    let size = [800., 600.];
    let group = |requirement, bounds| resolve(requirement, "pack", "group", "path", bounds);
    let missing = query_hud_bounds(&[], 3, &[], size, |_, _| unreachable!());
    assert_eq!(missing, Ok(None));
    assert_eq!(group(Requirement::Optional, missing.clone()), Ok(None));
    assert!(group(Requirement::Required, missing).is_err());

    let failed = query_hud_bounds(&[], 3, &[1, 2, 3], size, |id, parent| match id {
        1 => Ok(vec![4., 5., 60., 70.]),
        2 => {
            assert_eq!(*parent, [4., 5., 60., 70.]);
            Err("rectangle failure".into())
        }
        _ => panic!("queried past first error"),
    });
    for requirement in [Requirement::Required, Requirement::Optional] {
        let err = group(requirement, failed.clone()).unwrap_err();
        assert_eq!(err.to_string(), "pack HUD group [path]: rectangle failure");
    }
}

#[test]
fn pickup_notice_uses_itemd_and_only_kart_specific_animal_art() {
    assert_eq!(
        pickup_icon("openkart_itemd0", "item/slot/itemd0.png"),
        Some(0)
    );
    assert_eq!(pickup_icon("openkart_item0", "item/slot/item0.png"), None);
    assert_eq!(
        pickup_icon("openkart_itemd31", "item/slot/itemd31.png"),
        None
    );
    assert_eq!(
        pickup_icon("openkart_itemd31", "item_/slot/animald241.dds"),
        Some(31)
    );
}

#[test]
fn hud_node_values_keep_rank_text_and_offsets_together() {
    let mut values = HudNodeValues::default();
    values.pending_attrs.insert((4, "displayText"), "2".into());
    values.pending_attrs.insert((4, "text"), "2".into());
    values
        .submit(
            BTreeMap::from([(4, 12.)]),
            None,
            &FontBank::new(),
            |patch| {
                let v: Value = serde_json::from_str(patch).unwrap();
                assert_eq!(
                    v["nodes"][0]["metaPatch"],
                    json!({"horizontal":12.,"displayText":"2"})
                );
                assert_eq!(v["nodes"][0]["attrsPatch"]["text"], "2");
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn hud_node_values_only_submit_effective_changes_and_resend_after_reset() {
    let mut values = HudNodeValues::default();
    values.pending_attrs.insert((4, "text"), "first".into());
    values.pending_attrs.insert((4, "text"), "last".into());
    values.pending_attrs.insert((4, "visible"), "true".into());
    values
        .submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |patch| {
            let patch: Value = serde_json::from_str(patch).unwrap();
            assert_eq!(
                patch["nodes"],
                json!([{"id": 4, "attrsPatch": {"text": "last", "visible": "true"},
                        "metaPatch": {"horizontal": 3.}}])
            );
            Ok(())
        })
        .unwrap();

    values.pending_attrs.insert((4, "text"), "last".into());
    values
        .submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |_| {
            panic!("unchanged HUD")
        })
        .unwrap();
    for _ in 0..2 {
        values.pending_attrs.insert((4, "text"), "new".into());
        let result = values.submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |patch| {
            let patch: Value = serde_json::from_str(patch).unwrap();
            assert_eq!(
                patch["nodes"],
                json!([{"id": 4, "attrsPatch": {"text": "new"}}])
            );
            Err("commit failed".into())
        });
        assert!(result.is_err());
    }

    values.invalidate();
    values.pending_attrs.clear();
    values.pending_attrs.insert((4, "text"), "last".into());
    values
        .submit(BTreeMap::from([(4, 3.)]), None, &FontBank::new(), |patch| {
            let patch: Value = serde_json::from_str(patch).unwrap();
            assert_eq!(
                patch["nodes"],
                json!([{"id": 4, "attrsPatch": {"text": "last"}, "metaPatch": {"horizontal": 3.}}])
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn shadow_rank_badge_refreshes_suffix_uv_across_live_rank_changes() {
    use openkart_native_ui::{tree, tree_paint};
    use openkart_race_hud::{
        orchestrator::{OverlayNodes, PackNodes},
        rank::ghost_race_rows,
        AttributeKind, DisplayLayout, HudInput, HudStyle, RaceHud,
    };

    let character = |panel_width: f64,
                     glyph_width: f64,
                     glyph_height: f64,
                     row_width: f64,
                     font_characters: &str| {
        json!({
            "left": 0,
            "top": 0,
            "right": panel_width,
            "fontWidth": glyph_width,
            "fontHeight": glyph_height,
            "fontX": 0,
            "fontY": 0,
            "spaceOffset": 0,
            "centerAlign": false,
            "rightAlign": false,
            "rowWidth": row_width,
            "fontCharacters": font_characters
        })
    };
    let source = json!({
        "root": 1,
        "defaults": {},
        "nodes": [
            {"id":1,"kind":"Window","attrs":[["windowSize","1024 768"]],"children":[2],"meta":{}},
            {"id":2,"kind":"Container","attrs":[["name","ScreenUI"],["windowRect","fullscreen"]],"children":[3],"meta":{}},
            {"id":3,"kind":"Container","attrs":[
                ["name","openkartRankGroup"],["leftTopWH","0 0 229 80"],
                ["align","vcenter"],["adjust","0 -200"]
            ],"children":[4,5],"meta":{}},
            {"id":4,"kind":"CharPanel","attrs":[
                ["name","openkartRankNumber"],["leftTopWH","24 2 64 80"],
                ["texture","big_num"],["fontSize","64 80"],["fontStr","0123456789"],
                ["fontPos","0 0"],["text","1"],["allowVertical","true"]
            ],"children":[],"meta":{
                "images":{"big_num":"rank_number_source"},
                "imageSizes":{"big_num":[512,160]},
                "character":character(64.,64.,80.,512.,"0123456789")
            }},
            {"id":5,"kind":"CharPanel","attrs":[
                ["name","openkartRankSuffix"],["leftTopWH","83 2 40 28"],
                ["texture","st"],["fontSize","40 28"],["fontStr","1230"],
                ["fontPos","0 0"],["text","1"],["align","bottom"]
            ],"children":[],"meta":{
                "images":{"st":"rank_suffix_source"},
                "imageSizes":{"st":[160,28]},
                "character":character(40.,40.,28.,800.,"1230")
            }}
        ]
    });
    let mut world = bevy_ecs::world::World::new();
    let tree_id = tree::create(&mut world, &source.to_string()).unwrap();
    let viewport = [1024., 768., 1024., 768., 1., 0., 0., 0., 1.];
    let mut frame = tree_paint::advance(&mut world, tree_id, 0., &viewport, &[0; 3], &[]).unwrap();
    if frame[2] != 0. {
        let requests: Vec<Value> =
            serde_json::from_str(&tree_paint::requests(&world, tree_id).unwrap()).unwrap();
        let response = requests
            .iter()
            .map(|request| {
                let key = request["key"].as_str().unwrap();
                let (image, [width, height]) = match key {
                    "rank_number_source" => (1001, [512, 160]),
                    "rank_suffix_source" => (1002, [160, 28]),
                    _ => panic!("unexpected rank badge source {key}"),
                };
                json!({
                    "key":key,"image":image,"width":width,"height":height,
                    "imageWidth":width,"imageHeight":height,"x":0,"y":0,"premultiplied":0
                })
            })
            .collect::<Vec<_>>();
        tree_paint::resolve(&mut world, tree_id, &json!(response).to_string(), &[], &[]).unwrap();
        frame = tree_paint::advance(&mut world, tree_id, 0., &viewport, &[0; 3], &[]).unwrap();
    }
    assert_eq!(
        frame[2], 0.,
        "rank images should be resident before cycling"
    );

    let mut hud = RaceHud::new(
        HudStyle::Modern,
        PackNodes::default(),
        OverlayNodes {
            rank_number: Some(4),
            rank_suffix: Some(5),
            ..Default::default()
        },
        Vec::new(),
    );
    let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], false);
    let mut node_values = HudNodeValues::default();
    let mut latest_time = 0.;
    let mut last_suffix_code = None;
    for (tick, expected_rank) in [1_u32, 2, 3, 4, 1, 5, 6, 7, 8].into_iter().enumerate() {
        let mut rank_order = vec![expected_rank];
        rank_order.extend((1..=8).filter(|rank| *rank != expected_rank));
        let progress = rank_order
            .iter()
            .map(|rank| (10. - f64::from(*rank), None))
            .collect::<Vec<_>>();
        let rank = ghost_race_rows(&progress)
            .into_iter()
            .find(|(slot, _, _)| *slot == 0)
            .unwrap()
            .2;
        assert_eq!(rank, expected_rank, "simulation rank at sample {tick}");
        let suffix_code = openkart_race_hud::format::rank_suffix_code(expected_rank);
        let suffix_changed = last_suffix_code != Some(suffix_code);

        let plan = hud
            .plan(
                &HudInput {
                    rank,
                    time_ms: f64::from((tick as u32 + 1) * 16),
                    ..Default::default()
                },
                &layout,
            )
            .unwrap();
        for patch in plan.patches {
            assert_eq!(patch.kind, AttributeKind::Text);
            node_values
                .pending_attrs
                .insert((patch.node, patch.attribute_name()), patch.value);
        }
        let mut submitted = None;
        node_values
            .submit(BTreeMap::new(), None, &FontBank::new(), |wire| {
                let patch: Value = serde_json::from_str(wire).unwrap();
                let rows = patch["nodes"].as_array().unwrap();
                assert_eq!(
                    rows.len(),
                    1 + usize::from(suffix_changed),
                    "rank nodes must patch according to changed glyphs at sample {tick}: {patch}"
                );
                assert_eq!(
                    rows.iter().find(|row| row["id"] == 4).unwrap()["attrsPatch"]["text"],
                    expected_rank.to_string()
                );
                let suffix_row = rows.iter().find(|row| row["id"] == 5);
                if suffix_changed {
                    assert_eq!(suffix_row.unwrap()["attrsPatch"]["text"], suffix_code);
                } else {
                    assert!(suffix_row.is_none(), "unchanged suffix should stay cached");
                }
                tree::patch(&mut world, tree_id, wire)?;
                submitted = Some(patch);
                Ok(())
            })
            .unwrap();
        assert!(
            submitted.is_some(),
            "rank change at sample {tick} must patch"
        );
        last_suffix_code = Some(suffix_code);

        latest_time = f64::from((tick as u32 + 1) * 16);
        frame =
            tree_paint::advance(&mut world, tree_id, latest_time, &viewport, &[0; 3], &[]).unwrap();
        assert_eq!(frame[2], 0.);
        let snapshot = tree_paint::snapshot(&world, tree_id, frame[1] as u32, 0).unwrap();
        let batches = snapshot.batches();
        let number = batches
            .iter()
            .find(|batch| batch.image == 1001)
            .expect("rank number render command");
        assert_eq!(number.bytes.len(), openkart_native_ui::quads::STRIDE);
        let number_vertices = openkart_native_ui::quads::expand(&number.bytes).unwrap();
        let number_index = expected_rank as usize;
        let number_u0 = (number_index % 8) as f32 * 64. / 512.;
        let number_u1 = number_u0 + 64. / 512.;
        let number_v0 = (number_index / 8) as f32 * 80. / 160.;
        let number_v1 = number_v0 + 80. / 160.;
        assert_eq!(
            [
                number_vertices[2],
                number_vertices[3],
                number_vertices[26],
                number_vertices[27],
            ],
            [number_u0, number_v0, number_u1, number_v1],
            "rank digit UV must follow its cell in the original 512x160 atlas"
        );
        assert_eq!(
            [
                number_vertices[0],
                number_vertices[1],
                number_vertices[12],
                number_vertices[13],
                number_vertices[24],
                number_vertices[25],
                number_vertices[36],
                number_vertices[37],
            ],
            [24., 146., 88., 146., 88., 226., 24., 226.],
            "rank digit must keep its authored position and 64x80 extent"
        );

        let suffix = batches
            .iter()
            .find(|batch| batch.image == 1002)
            .expect("suffix render command");
        assert_eq!(suffix.bytes.len(), openkart_native_ui::quads::STRIDE);
        let vertices = openkart_native_ui::quads::expand(&suffix.bytes).unwrap();
        let glyph_index = match suffix_code {
            "1" => 0,
            "2" => 1,
            "3" => 2,
            "0" => 3,
            _ => unreachable!(),
        };
        let u0 = glyph_index as f32 * 40. / 160.;
        let u1 = (glyph_index + 1) as f32 * 40. / 160.;
        assert_eq!(
            [vertices[2], vertices[3], vertices[26], vertices[27]],
            [u0, 0., u1, 1.]
        );
        assert_eq!(
            [
                vertices[0],
                vertices[1],
                vertices[12],
                vertices[13],
                vertices[24],
                vertices[25],
                vertices[36],
                vertices[37],
            ],
            [83., 196., 123., 196., 123., 224., 83., 224.],
            "suffix must keep its authored bottom alignment and 40x28 extent"
        );
    }
    assert_eq!(latest_time, 144.);
}

use openkart_native_ui::{
    host_tree::{compile_and_resolve_bounds, FlatTreeBuilder},
    raster::BitmapFont,
};

#[test]
fn corrected_draft_flag_resamples_without_replaying_dashboard_edges() {
    let active = DashboardClock {
        generation: 1,
        simulation: 371,
        tick: 15_520,
        draft_on: true,
    };
    let corrected = DashboardClock {
        draft_on: false,
        ..active
    };
    assert_eq!(
        corrected.sampling(Some(active), false),
        (false, true, false)
    );
    assert_eq!(
        corrected.sampling(Some(active), true),
        (false, false, false)
    );
    assert_eq!(
        corrected.sampling(Some(corrected), false),
        (false, false, false)
    );
}

#[test]
fn xun_pause_and_repeated_revision_reuse_cached_charger_fill_and_play_once() {
    use openkart_race_hud::{presentation::HudTiming, tachometer::Input, AttributeKind};
    let path = "gui_/tachometer/xun/tacho.bml";
    let rows = json!({"nodes":[
        {"id":1,"attrs":[["name","kmh3"],["hudSourceTemplate",path]]},
        {"id":2,"attrs":[["name","instChargerGauge"],["hudSourceTemplate",path]]},
        {"id":3,"kind":"Play1SPanel","attrs":[["name","charger"],["hudSourceTemplate",path]]}
    ]});
    let dashboard = openkart_race_hud::dashboard::Dashboard::bind(&rows, Some(path), &[])
        .unwrap()
        .unwrap();
    let mut hud = RaceHud::new(
        HudStyle::Modern,
        Default::default(),
        Default::default(),
        vec![],
    );
    hud.bind_dashboard(dashboard);
    let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], true);
    let mut last = None;
    let mut sample = Input::default();
    sample.charger.capacity = 4;

    for (generation, simulation, tick, paused, count, sampled, plays, fill) in [
        (1, 1, 100, false, 0, true, 0, Some(0.)),
        (1, 2, 120, false, 1, true, 1, Some(0.025)),
        (1, 2, 120, false, 1, false, 0, None),
        (1, 2, 120, true, 1, false, 0, None),
        (1, 3, 140, true, 1, false, 0, None),
        (1, 3, 140, false, 1, true, 0, Some(0.05)),
        (2, 1, 10, true, 0, true, 0, Some(0.)),
    ] {
        let clock = DashboardClock {
            generation,
            simulation,
            tick,
            draft_on: false,
        };
        let (reset, take_sample, emit_edges) = clock.sampling(last, paused);
        assert_eq!(take_sample, sampled);
        assert_eq!(reset, generation == 2);
        if reset {
            hud.reset();
        }
        sample.frame_tick_ms = tick;
        sample.charger.count = count;
        let presentation = HudPresentation::new(
            HudTiming {
                paused,
                time_ms: f64::from(tick),
                ..Default::default()
            },
            true,
            Default::default(),
        );
        let plan = hud
            .plan_solo_sampled(
                HudInput::default(),
                take_sample.then_some(&sample),
                &layout,
                presentation,
                Default::default(),
                emit_edges,
            )
            .unwrap();
        assert_eq!(plan.dashboard_plays.len(), plays);
        let patch = plan
            .patches
            .iter()
            .find(|p| p.node == 2 && p.kind == AttributeKind::FillY);
        match (patch, fill) {
            (Some(patch), Some(expected)) => {
                assert!((patch.value.parse::<f64>().unwrap() - expected).abs() < 1e-6);
            }
            (None, None) => {}
            _ => panic!("Unexpected FillY patch at tick {tick}"),
        }
        if take_sample {
            last = Some(clock);
        }
    }
}

pub(super) fn synthetic_bitmap_font() -> BitmapFont {
    // 3x3 single-bit glyphs for '1' and 'A'.
    let bmx = vec![0x92u8, 0x00, 0x7A, 0x01];
    let mut bmh = Vec::new();
    bmh.extend_from_slice(&2u16.to_le_bytes());
    bmh.extend_from_slice(&3u32.to_le_bytes());
    bmh.extend_from_slice(&3u32.to_le_bytes());
    bmh.extend_from_slice(&1u32.to_le_bytes());
    bmh.extend_from_slice(&(b'1' as u16).to_le_bytes());
    bmh.extend_from_slice(&(b'1' as u16).to_le_bytes());
    bmh.push(3u8);
    bmh.extend_from_slice(&0u32.to_le_bytes());
    bmh.extend_from_slice(&(b'A' as u16).to_le_bytes());
    bmh.extend_from_slice(&(b'A' as u16).to_le_bytes());
    bmh.push(3u8);
    bmh.extend_from_slice(&2u32.to_le_bytes());
    bmh.extend_from_slice(&(bmx.len() as u32).to_le_bytes());
    BitmapFont::from_bmh_bmx(&bmh, &bmx).unwrap()
}

#[test]
fn text_image_hit_skips_font_lookup_and_upload() {
    let mut fonts = FontBank::new();
    fonts.insert_bitmap("hud", synthetic_bitmap_font());
    let mut cache = TextImages::default();
    let extra = json!({"font":"hud","fill":"white","outline":"black","text":"A1"});
    let key = extra.to_string();
    let image = cache.resolve(&key, &extra, &fonts, |_, _| Ok(77)).unwrap();
    assert_eq!(image, Some((77, [6, 3])));
    assert_eq!(
        cache
            .resolve(&key, &extra, &FontBank::new(), |_, _| panic!())
            .unwrap(),
        image
    );
    assert!(cache
        .resolve("missing", &extra, &FontBank::new(), |_, _| panic!())
        .is_err());
}

#[test]
fn guild_text_patch_measures_receipt_glyphs_in_the_authored_font() {
    let mut fonts = FontBank::new();
    fonts.insert_bitmap("outline16", synthetic_bitmap_font());
    let mut values = HudNodeValues::default();
    values.pending_attrs.insert((4, "guildText"), "A1".into());
    values
        .submit(BTreeMap::new(), None, &fonts, |wire| {
            let patch: Value = serde_json::from_str(wire).unwrap();
            let row = &patch["nodes"][0];
            assert_eq!(row["attrsPatch"]["textRender"], "outline16");
            assert_eq!(row["metaPatch"]["displayText"], "A1");
            assert_eq!(row["metaPatch"]["font"]["advances"], json!({"1":3,"A":3}));
            Ok(())
        })
        .unwrap();
}

#[test]
fn last_response_wave_gets_a_validation_pass() {
    let result = run_request_convergence(1, |can_resolve| {
        Ok(if can_resolve {
            RequestRound::Fulfilled { pending: 1 }
        } else {
            RequestRound::Converged {
                version: 42,
                barriers: 0,
            }
        })
    });
    assert_eq!(result, Ok((42, 0)));
}

#[test]
fn non_convergent_request_loop_returns_error() {
    let mut calls = 0usize;
    let err = run_request_convergence(MAX_REQUEST_ROUNDS, |_| {
        calls += 1;
        Ok(RequestRound::Fulfilled { pending: 3 })
    })
    .unwrap_err();
    assert_eq!(calls, MAX_REQUEST_ROUNDS + 1);
    assert!(err.contains("did not converge"), "{err}");
}

fn minimap_capture_rect(
    physical: [u32; 2],
    logical: [f64; 2],
    bounds: [f64; 4],
) -> (f64, f64, f64, f64) {
    let layout = DisplayLayout::from_metrics(physical, 1., logical, true);
    let rect = Rect::new(bounds[0], bounds[1], bounds[2], bounds[3]);
    let shift = if layout.adaptive {
        openkart_race_hud::adaptive_hud_offset(
            rect,
            layout.canvas_width,
            0.,
            Some("minimap"),
            logical[0],
        )
        .unwrap()
    } else {
        0.
    };
    let [x, y, w, h] = layout.project_rect(rect, shift);
    (x, y, w, h)
}

fn verify_minimap_route_and_sky_pixels(
    rgba: &[u8],
    width: u32,
    height: u32,
    logical_ui: [f64; 2],
    minimap_rect: [f64; 4],
    marker_rgb: [u8; 3],
) -> Result<(), String> {
    let w = width as usize;
    let h = height as usize;
    if rgba.len() != w * h * 4 {
        return Err(format!(
            "unexpected RGBA buffer length {} for {width}x{height}",
            rgba.len()
        ));
    }
    let pixel = |x: usize, y: usize| -> [f64; 3] {
        let at = (y * w + x) * 4;
        [
            f64::from(rgba[at]),
            f64::from(rgba[at + 1]),
            f64::from(rgba[at + 2]),
        ]
    };

    // 1. Verify right-horizon scenery (not blank sky) in upper-right quadrant.
    let mut green_trees = 0usize;
    let mut warm_buildings = 0usize;
    for y in (h * 12 / 100)..(h * 32 / 100) {
        for x in (w * 55 / 100)..(w * 95 / 100) {
            let [r, g, b] = pixel(x, y);
            if g > b + 15.0 && g > 80.0 {
                green_trees += 1;
            }
            if r > b + 20.0 && r > 120.0 {
                warm_buildings += 1;
            }
        }
    }
    if !(green_trees > 200 && warm_buildings > 200) {
        return Err(format!(
            "right horizon missing scenery (green_trees={green_trees}, warm_buildings={warm_buildings})"
        ));
    }

    // 2. Locate the colored player marker and white route in the authored viewport.
    let (left, top, mw, mh) = minimap_capture_rect([width, height], logical_ui, minimap_rect);
    let x0 = (left.round().max(0.0) as usize).min(w.saturating_sub(1));
    let y0 = (top.round().max(0.0) as usize).min(h.saturating_sub(1));
    let x1 = ((left + mw).round() as usize).min(w);
    let y1 = ((top + mh).round() as usize).min(h);
    if !(x1 > x0 + 16 && y1 > y0 + 16) {
        return Err("minimap rect too small".into());
    }

    let mut marker_count = 0usize;
    let mut marker_x_sum = 0usize;
    let mut marker_y_sum = 0usize;
    let marker_rgb = marker_rgb.map(f64::from);
    for y in y0..y1 {
        for x in x0..x1 {
            if pixel(x, y) == marker_rgb {
                marker_count += 1;
                marker_x_sum += x - x0;
                marker_y_sum += y - y0;
            }
        }
    }
    if marker_count <= 100 {
        return Err(format!(
            "minimap player marker missing (marker_count={marker_count})"
        ));
    }
    let cx = marker_x_sum / marker_count;
    let cy = marker_y_sum / marker_count;
    let box_w = x1 - x0;
    let box_h = y1 - y0;

    let scan_y = y0 + cy.saturating_sub(box_h * 18 / 100);
    let luma = |x: usize| {
        let [r, g, b] = pixel(x, scan_y);
        0.299 * r + 0.587 * g + 0.114 * b
    };
    let on_route_max = ((x0 + cx.saturating_sub(box_w / 10))..(x0 + (cx + box_w / 10).min(box_w)))
        .map(luma)
        .fold(0.0_f64, f64::max);
    let mut off_route_samples: Vec<f64> = ((x0 + 4)..(x0 + cx.saturating_sub(box_w / 4).max(8)))
        .map(luma)
        .collect();
    off_route_samples.sort_by(|a, b| a.total_cmp(b));
    let off_route_p25 = off_route_samples
        .get(off_route_samples.len() / 4)
        .copied()
        .unwrap_or(0.0);
    let contrast = on_route_max - off_route_p25;
    if contrast <= 40.0 {
        return Err(format!(
            "white track outline missing in minimap viewport (on_route={on_route_max:.1}, off_route={off_route_p25:.1}, delta={contrast:.1})"
        ));
    }
    Ok(())
}

#[test]
fn minimap_pixel_regression_helper_detects_white_route_and_rejects_black_minimap() {
    let logical_ui = [800.0, 600.0];
    let xml = json!({
        "name": "Window",
        "attributes": [
            {"name": "name", "value": "root"},
            {"name": "windowRect", "value": "0 0 800 600"}
        ],
        "children": [
            {
                "name": "Window",
                "attributes": [
                    {"name": "name", "value": "minimap"},
                    {"name": "windowRect", "value": "560 200 760 400"},
                    {"name": "visible", "value": "false"}
                ],
                "children": []
            }
        ]
    });
    let mut builder = FlatTreeBuilder::new();
    let root_id = builder.emit(&xml, None);
    let minimap_id = builder.first_named("minimap").unwrap();
    let ancestors = builder.ancestors(minimap_id);
    let source = json!({
        "root": root_id,
        "sourceRows": true,
        "coordinateSpace": {"width": 800, "height": 600},
        "resources": {"frames": Value::Null, "assets": {}},
        "defaults": {},
        "nodes": builder.nodes,
    });
    let minimap_rect =
        compile_and_resolve_bounds(&source, minimap_id, &ancestors, logical_ui).unwrap();

    let width = 320u32;
    let height = 180u32;
    let mut rgba = vec![40u8; (width * height * 4) as usize];
    for px in rgba.chunks_exact_mut(4) {
        px[3] = 255;
    }
    for y in (height * 12 / 100)..(height * 32 / 100) {
        for x in (width * 55 / 100)..(width * 75 / 100) {
            let at = ((y * width + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[40, 170, 50, 255]);
        }
        for x in (width * 75 / 100)..(width * 95 / 100) {
            let at = ((y * width + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[210, 160, 90, 255]);
        }
    }
    let (left, top, mw, mh) = minimap_capture_rect([width, height], logical_ui, minimap_rect);
    let x0 = left.round() as u32;
    let y0 = top.round() as u32;
    let cx = x0 + (mw * 0.5).round() as u32;
    let cy = y0 + (mh * 0.5).round() as u32;
    let marker_rgb = [240, 30, 20];
    for y in (cy - 6)..(cy + 6) {
        for x in (cx - 6)..(cx + 6) {
            let at = ((y * width + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[240, 30, 20, 255]);
        }
    }
    // Blank/black minimap without route must be rejected.
    assert!(verify_minimap_route_and_sky_pixels(
        &rgba,
        width,
        height,
        logical_ui,
        minimap_rect,
        marker_rgb,
    )
    .is_err());

    // Paint white route outline inside the compiled minimap bounds -> must pass.
    for y in y0..(y0 + mh.round() as u32) {
        for x in (cx - 3)..(cx + 3) {
            if y >= cy - 6 && y < cy + 6 && x >= cx - 6 && x < cx + 6 {
                continue;
            }
            let at = ((y * width + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[115, 115, 115, 255]);
        }
    }
    verify_minimap_route_and_sky_pixels(&rgba, width, height, logical_ui, minimap_rect, marker_rgb)
        .unwrap();
}

#[test]
#[ignore = "requires OPENKART_VERIFY_CAPTURE_* and OPENKART_TEST_*_DATA env vars"]
fn captured_release_screenshots_verify_sky_and_minimap_route() {
    for (capture_env, pack_env, modern_layout, kart) in [
        (
            "OPENKART_VERIFY_CAPTURE_P3563",
            "OPENKART_TEST_P3563_DATA",
            true,
            "dragonSaberX",
        ),
        (
            "OPENKART_VERIFY_CAPTURE_P872",
            "OPENKART_TEST_P872_DATA",
            false,
            "practiceR4",
        ),
    ] {
        let capture_path = std::env::var(capture_env).unwrap_or_else(|_| {
            panic!(
                "missing required env var {capture_env}; set both {capture_env} and {pack_env} before running with --ignored"
            )
        });
        let pack_path = std::env::var(pack_env).unwrap_or_else(|_| {
            panic!(
                "missing required env var {pack_env}; set both {capture_env} and {pack_env} before running with --ignored"
            )
        });

        let mut client = Client::open(std::path::Path::new(&pack_path))
            .unwrap_or_else(|e| panic!("open pack {pack_path}: {e}"));
        let pack = client.resource_version().unwrap().to_owned();
        let doc = openkart_race_hud::document::build_hud_ui_document(
            &pack,
            |paths| load_bml_xml(&mut client, paths),
            modern_layout,
        )
        .unwrap_or_else(|e| panic!("build HUD UI document for {pack_path}: {e}"));
        let minimap_node = doc
            .minimap_node
            .unwrap_or_else(|| panic!("minimap node missing in {pack_path}"));
        let minimap_rect = compile_and_resolve_bounds(
            &doc.source,
            minimap_node,
            &doc.minimap_ancestors,
            doc.logical_size,
        )
        .unwrap_or_else(|e| panic!("resolve minimap bounds for {pack_path}: {e}"));
        let [_, r, g, b] = crate::discovery::PaintTable::load(&mut client)
            .paint(crate::AssetKind::Kart, kart)
            .expect("capture kart paint missing")
            .primary
            .to_be_bytes();

        let bytes =
            std::fs::read(&capture_path).unwrap_or_else(|e| panic!("read {capture_path}: {e}"));
        let (w, h, rgba) = openkart_resources::image_codecs::decode_png(&bytes)
            .unwrap_or_else(|e| panic!("decode {capture_path}: {e}"));
        verify_minimap_route_and_sky_pixels(&rgba, w, h, doc.logical_size, minimap_rect, [r, g, b])
            .unwrap_or_else(|e| panic!("{capture_env} ({capture_path}): {e}"));
    }
}
