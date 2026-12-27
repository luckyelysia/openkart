use super::*;
use crate::assets::AuthoredAssetError;

#[test]
fn rank_counts_follow_the_roster_and_authored_slash() {
    let panel = |name| hud_xml_node("CharPanel", &[("name", name)], vec![]);
    for ghosts in [0, 1, 4] {
        let mut early = hud_xml_node("Container", &[("name", "rankboard")], vec![panel("myrank")]);
        let original = early.clone();
        bind_classic_count(&mut early, ghosts);
        assert_eq!(early, original);

        let mut wide = early;
        wide["children"]
            .as_array_mut()
            .unwrap()
            .push(panel("riderCount"));
        bind_classic_count(&mut wide, ghosts);
        let count = find_xml_mut(&mut wide, "riderCount").unwrap();
        assert_eq!(
            xml_attr(count, "text"),
            Some(format!("/{}", ghosts + 1).as_str())
        );

        let board = modern_rank_board(ghosts, || {
            assert_ne!(ghosts, 0);
            let slash = hud_xml_node("Panel", &[("texture", "diagonal")], vec![]);
            let children = vec![panel("myrank"), panel("st"), slash, panel("riderCount")];
            Ok(Some((
                RANK_TEMPLATE.into(),
                hud_xml_node("Container", &[], children),
            )))
        })
        .unwrap();
        assert_eq!(board.is_some(), ghosts > 0);
        if let Some(board) = board {
            let nodes = board["children"].as_array().unwrap();
            assert_eq!(xml_attr(&nodes[0], "name"), Some("myrank"));
            assert_eq!(xml_attr(&nodes[1], "name"), Some("st"));
            assert_eq!(xml_attr(&nodes[2], "texture"), Some("diagonal"));
            assert_eq!(
                xml_attr(&nodes[3], "text"),
                Some((ghosts + 1).to_string().as_str())
            );
        }
    }
}

#[test]
fn p3563_vehicle_art_selects_the_authored_slot_and_boost_families() {
    use crate::retained_boost::{
        BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE, TRANSFORMER_SOLO_TEMPLATE,
    };

    for (tachometer, item_slot, boost_gauge, slot, boost) in [
        (None, "", "", "normal", Some(BASE_SOLO_TEMPLATE)),
        (
            Some("gui_/tachometer/bike/tacho.bml"),
            "",
            "",
            "normal",
            Some(BASE_SOLO_TEMPLATE),
        ),
        (
            Some("gui_/tachometer/ht/tacho.bml"),
            "ht",
            "ht",
            "normal",
            Some(BASE_SOLO_TEMPLATE),
        ),
        (
            Some("gui_/tachometer/nine/tacho.bml"),
            "",
            "",
            "nine",
            Some(NINE_SOLO_TEMPLATE),
        ),
        (
            Some("gui_/tachometer/nine_lodi/tacho.bml"),
            "",
            "",
            "nine_lodi",
            Some(NINE_SOLO_TEMPLATE),
        ),
        (Some("gui_/tachometer/dual/tacho.bml"), "", "", "dual", None),
        (Some("gui_/tachometer/v1/tacho.bml"), "", "", "v1", None),
        (
            Some("gui_/tachometer/v1_exceed/tacho.bml"),
            "",
            "",
            "v1",
            None,
        ),
        (Some("gui_/tachometer/Xun/tacho.bml"), "", "", "v2", None),
        (
            None,
            "transformer",
            "",
            "transformer",
            Some(BASE_SOLO_TEMPLATE),
        ),
    ] {
        let art = VehicleHudArt::modern(tachometer, item_slot, boost_gauge);
        assert_eq!(art.slot_frame, Some(slot), "{tachometer:?}");
        assert_eq!(art.solo_boost_template, boost, "{tachometer:?}");
    }

    for folder in [
        "\u{b514}\u{c149}\u{d2f0}\u{cf58}",
        "\u{c624}\u{d1a0}\u{bd07}",
    ] {
        let template = crate::tachometer::template("MqTacho", folder, 5).unwrap();
        let art = VehicleHudArt::modern(Some(&template), "", "");
        assert_eq!(art.slot_frame, Some("transformer"));
        assert_eq!(art.solo_boost_template, Some(TRANSFORMER_SOLO_TEMPLATE));
    }
}

#[test]
fn p2626_vehicle_art_keeps_a_separate_solo_boost_and_selects_transformer_frame() {
    use crate::retained_boost::{BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE};
    assert_eq!(
        VehicleHudArt::p2626(Some("gui_/tachometer/nine/tacho.bml")).solo_boost_template,
        Some(NINE_SOLO_TEMPLATE)
    );
    assert_eq!(
        VehicleHudArt::p2626(Some("stage_/speedIndiGame/tachometer.bml")).solo_boost_template,
        Some(BASE_SOLO_TEMPLATE)
    );
    assert_eq!(
        p2626_slot_frame_index("stage_/speedIndiGame/tachometer디셉티콘.bml"),
        Some(7)
    );
    assert_eq!(
        p2626_slot_frame_index("stage_/speedIndiGame/tachometer오토봇.bml"),
        Some(7)
    );
}

#[test]
fn x_dashboard_nearest_aliases_cover_six_masks_in_the_selected_template() {
    let row = |name, template| {
        json!({"kind":"Graduation", "attrs":[
            ["name",name], ["hudSourceTemplate", template], ["texture","ui/X.webp"],
        ]})
    };
    let mut source = json!({"nodes":[
        row("indiBoostMask1", "selected"), row("indiBoostMask2", "selected"),
        row("indiBoostMask3", "selected"), row("teamBoostMask1", "selected"),
        row("teamBoostMask2", "selected"), row("teamBoostMask3", "selected"),
        row("teamBoostMask4", "selected"), row("indiBoostMask2", "foreign"),
    ]});
    let aliases = dashboard_paint_metadata(&mut source, "selected").unwrap();
    assert_eq!(aliases.len(), 2);
    assert_eq!(aliases[0].source_key, "ui/x.webp");
    assert_eq!(aliases[0].filter, 1003);
    assert_eq!(aliases[0].address_mode, 1001);
    assert_eq!((aliases[1].filter, aliases[1].address_mode), (1003, 1000));
    let rows = source["nodes"].as_array().unwrap();
    for row in &rows[..6] {
        assert_eq!(
            row["meta"]["imageAliases"]["ui/X.webp"],
            "hud-nearest:ui/x.webp"
        );
        assert_eq!(row_attr(row, "hudDepthMask"), Some("true"));
    }
    assert_eq!(rows[6]["meta"]["skipPaint"], false);
    assert_eq!(
        rows[6]["meta"]["imageAliases"]["ui/X.webp"],
        "hud-repeat:ui/x.webp"
    );
    assert_eq!(row_attr(&rows[6], "hudDepthMask"), None);
    assert!(rows[7]["meta"].is_null());
}

fn fixture_document(
    pack: &str,
    modern: bool,
    gauge: bool,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    fixture(pack, modern, gauge, None, None, &mut vec![])
}

fn fixture(
    pack: &str,
    modern: bool,
    gauge: bool,
    localized_frames: Option<(&str, bool)>,
    room: Option<RoomHudStage>,
    trace: &mut Vec<String>,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    let panel = |name| hud_xml_node("Panel", &[("name", name)], vec![]);
    let time = |name| {
        hud_xml_node(
            "Container",
            &[
                ("name", name),
                ("windowRect", "0 0 180 25"),
                ("texture", "clock_bg"),
            ],
            vec![
                panel("min"),
                panel("sec"),
                panel("mil"),
                hud_xml_node(
                    "Panel",
                    &[("name", "clock_trim"), ("texture", "trim")],
                    vec![],
                ),
                hud_xml_node(
                    "Panel",
                    &[
                        ("name", "hidden_trim"),
                        ("texture", "unused"),
                        ("visible", "false"),
                    ],
                    vec![],
                ),
            ],
        )
    };
    let dial = || {
        hud_xml_node("Container", &[("name", "tachometer")], {
            let mut children = vec![panel("kmh")];
            if gauge {
                children.push(hud_xml_node(
                    "Panel",
                    &[
                        ("name", if modern { "speedGauge" } else { "hand" }),
                        ("texture", "dial"),
                    ],
                    vec![],
                ));
            }
            children
        })
    };
    let item = matches!(room, Some(RoomHudStage::ItemSolo));
    let observer = matches!(room, Some(RoomHudStage::Observer));
    let group = |name, children| hud_xml_node("Container", &[("name", name)], children);
    let board = || group("rankboard", vec![panel("riderCount"), panel("ranklist")]);
    let art = if room.is_some() {
        VehicleHudArt::modern(None, "", "")
    } else {
        VehicleHudArt::default()
    };
    let art = art
        .with_room_stage(room)
        .with_race_roster(room.is_some())
        .with_item_mode(item);
    build_solo_hud_document_with_ghost_count(
        pack,
        |paths| {
            trace.push(paths[0].clone());
            let path = &paths[0];
            let tree = if let Some((frame_path, _)) = localized_frames
                .filter(|(frame_path, _)| paths.iter().any(|path| path == frame_path))
            {
                let frame = if frame_path.starts_with("gui_/revolution/") {
                    "DefaultCaptionWindow"
                } else {
                    "CaptionWindow"
                };
                return Ok(Some((
                    frame_path.to_owned(),
                    hud_xml_node("Frames", &[], vec![hud_xml_node(frame, &[], vec![])]),
                )));
            } else if path.ends_with("slot_template.bml") {
                let slot = |kind| {
                    hud_xml_node(
                        "Slot",
                        &[
                            ("type", kind),
                            ("rc", "0 0 40 40"),
                            ("uvRc", "0 0 40 40"),
                            ("adjustValue", "0"),
                        ],
                        vec![],
                    )
                };
                hud_xml_node("Slots", &[], vec![slot("1"), slot("2")])
            } else if path.ends_with("slot_frameResource.bml") {
                hud_xml_node(
                    "Frames",
                    &[],
                    vec![hud_xml_node(
                        "Panel",
                        &[("name", "normal"), ("texture", "slot")],
                        vec![],
                    )],
                )
            } else if path.ends_with("tachometer.bml") {
                dial()
            } else if path.ends_with("speedIndiGame/timeInfo@zz.bml") {
                hud_xml_node("Container", &[], vec![time("timeinfo"), time("bestinfo")])
            } else if path.ends_with("speedIndiGame/action2d@zz.bml") {
                hud_xml_node(
                    "Container",
                    &[],
                    vec![hud_xml_node(
                        "ControlWindow",
                        &[("name", "start@zz"), ("visible", "false")],
                        vec![hud_xml_node(
                            "TonCharPanel",
                            &[("texture", "s_03@zz")],
                            vec![],
                        )],
                    )],
                )
            } else if path == RANK_TEMPLATE {
                board()
            } else if path.contains("/ranklist_") {
                group("row", vec![panel("rid"), panel("rankStr")])
            } else if path.ends_with("/minimap_observer.bml") {
                panel("map")
            } else if path.ends_with("/charge") {
                panel("indiBoostMask1")
            } else if path.contains("timeAttack/") || room.is_some_and(|s| s.path() == path) {
                let mut children = if localized_frames.is_some_and(|(_, combined)| combined) {
                    vec![hud_xml_node(
                        "CharPanel",
                        &[("name", "myLap"), ("text", "0/0")],
                        vec![],
                    )]
                } else {
                    vec![panel("myLap"), panel("totalLap")]
                };
                if observer {
                    children.extend([panel("dashboard"), time("timeinfo"), board()]);
                } else if item {
                    children.push(hud_xml_node("XmlFile", &[("file", "charge")], vec![]));
                } else if modern {
                    children.push(group(
                        "resultPanel",
                        vec![time("timeinfo"), time("bestinfo")],
                    ));
                } else {
                    children.extend([dial(), time("timeinfo"), time("bestinfo")]);
                }
                let mut stage = vec![group("ScreenUI", children)];
                if observer {
                    stage.push(hud_xml_node(
                        "XmlFile",
                        &[("file", "minimap_observer")],
                        vec![],
                    ));
                }
                if pack == "p2626" {
                    stage.push(hud_xml_node(
                        "Panel",
                        &[],
                        vec![hud_xml_node(
                            "CaptionWindow",
                            &[("caption", "#sb(menu)")],
                            vec![hud_xml_node(
                                "ImageButton",
                                &[("name", "cancelButton"), ("autoLoadImage", "close_")],
                                vec![],
                            )],
                        )],
                    ));
                }
                hud_xml_node("Window", &[], stage)
            } else {
                return Ok(None);
            };
            let path = if localized_frames.is_some() && path.ends_with("/stage_window.bml") {
                paths
                    .iter()
                    .find(|path| path.ends_with("/stage_window@zz.bml"))
                    .unwrap()
            } else {
                path
            };
            Ok(Some((path.clone(), tree)))
        },
        modern,
        false,
        if room.is_some() { 2 } else { 0 },
        None,
        art,
        if item { &[109] } else { &[] },
    )
}

#[test]
fn localized_legacy_hud_reads_window_and_frame_layout_from_the_pack() {
    for (frame_path, combined, size) in [
        ("gui_/revolution/frame.bml", false, [800., 600.]),
        ("gui_/revolution/frame.bml", true, [800., 600.]),
        ("gui_/frame/frame.bml", true, [1024., 768.]),
    ] {
        let doc = fixture(
            "fixture",
            false,
            true,
            Some((frame_path, combined)),
            None,
            &mut vec![],
        )
        .unwrap();
        assert_eq!(doc.stage_path, "stage_/timeAttack/stage_window@zz.bml");
        assert_eq!(doc.logical_size, size);
        assert_eq!(doc.combined_lap, combined);
        assert_eq!(doc.pack_nodes.total_lap.is_none(), combined);
    }
}

#[test]
fn pause_text_resolves_the_authored_locale_and_falls_back_per_key() {
    let mut doc = fixture_document("fixture", false, true).unwrap();
    let rows = doc.source["nodes"].as_array_mut().unwrap();
    let first = rows.len();
    let labels = [
        ("pauseCaption", "caption", "#sb(menu)"),
        ("pauseRetry", "stateText", "#sb(retry)"),
        ("pauseLeave", "stateText", "#sb(goToMenu)"),
    ];
    for (name, field, key) in labels {
        rows.push(json!({"attrs": [["name", name], [field, key]], "meta": {}}));
    }
    let entry = |key, text| {
        hud_xml_node(
            "k",
            &[("n", key)],
            vec![hud_xml_node("m", &[("c", "us"), ("v", text)], vec![])],
        )
    };
    let mut load = |paths: &[String]| {
        let path = &paths[0];
        let entries = if path.starts_with("etc/") {
            vec![entry("menu", "Menu"), entry("retry", "Base retry")]
        } else {
            vec![entry("retry", "Stage retry")]
        };
        Ok(Some((
            path.clone(),
            hud_xml_node("StringBag", &[], entries),
        )))
    };
    let sources = doc.bind_pause_text("en", "cn", &mut load).unwrap();
    assert!(sources["pauseCaption"].starts_with("etc/"));
    assert!(sources["pauseRetry"].ends_with("stage_stringBag@zz.bml"));
    assert!(!sources.contains_key("pauseLeave"));
    assert_eq!(doc.source["nodes"][first]["meta"]["displayText"], "Menu");
    assert_eq!(doc.source["nodes"][first + 1]["attrs"][1][1], "Stage retry");
    assert_eq!(
        doc.source["nodes"][first + 1]["meta"]["displayText"],
        "Stage retry"
    );
    assert_eq!(doc.source["nodes"][first + 2]["meta"]["displayText"], "");
}

#[test]
fn pause_uses_string_bag_roles_and_the_authored_icon_variants() {
    for label in ["stateText", "text"] {
        let popup = |caption, button| {
            hud_xml_node(
                "Container",
                &[],
                vec![
                    hud_xml_node("CaptionWindow", &[("caption", caption)], vec![]),
                    hud_xml_node(
                        "StateButton",
                        &[(label, "#sb(retry)"), ("iconSet", button)],
                        vec![],
                    ),
                ],
            )
        };
        let mut root = hud_xml_node(
            "Window",
            &[],
            vec![
                popup("#sb(other)", "other@zz"),
                popup("#sb(menu)", "again@zz"),
            ],
        );
        let pause = pause_popup_mut(&mut root).unwrap();
        let retry = pause_button_mut(pause, label, "#sb(retry)").unwrap();
        let mut builder = FlatTreeBuilder::new();
        builder.emit(retry, None);
        assert_eq!(
            openkart_native_ui::tree_source::state_icon_tokens(&builder.nodes[0])
                .map(|token| token.unwrap()),
            ["again_1@zz", "again_2@zz", "again_3@zz", "again_4@zz"]
        );
        assert!(pause_button_mut(pause, label, "#sb(goToMenu)").is_none());
    }
}

#[test]
fn p2626_uses_monocoque_race_canvas_and_classic_slot_geometry() {
    let early = fixture_document("p2626", true, true).unwrap();
    let later = fixture_document("p3553", true, true).unwrap();
    assert_eq!(early.logical_size, [1024.0, 768.0]);
    assert_eq!(early.slots, SlotDefinitions::classic());
    assert_eq!(early.slot_style, SlotStyle::Classic);
    assert!(early.pause_buttons.resume.is_some());
    for state in 1..=4 {
        let token = format!("close_{state}");
        assert!(early.asset_tokens.contains(&token));
        assert_eq!(early.required_sources[&token].widget, "cancelButton");
    }
    assert_eq!(later.logical_size, [1024.0, 768.0]);
    assert_eq!(later.slot_style, SlotStyle::Modern);
    assert_eq!(
        p2626_slot_frame_index("gui_/tachometer/nine/tacho.bml"),
        Some(8)
    );
    assert_eq!(
        p2626_slot_frame_index("gui_/tachometer/nine_lodi/tacho.bml"),
        Some(9)
    );
    assert_eq!(
        p2626_slot_frame_index("gui_/tachometer/dual/tacho.bml"),
        Some(10)
    );
}

#[test]
fn gauge_and_visible_panel_subtree_are_required_in_both_layouts() {
    for (pack, modern, layout, gauge, template) in [
        (
            "P3563",
            true,
            "Monocoque",
            "speedGauge",
            "stage_/speedIndiGame/tachometer.bml",
        ),
        (
            "P872",
            false,
            "Classic2009",
            "speed hand",
            "stage_/timeAttack/stage_window.bml",
        ),
    ] {
        let error = fixture_document(pack, modern, false).err().unwrap();
        let error = error
            .downcast_ref::<AuthoredAssetError>()
            .unwrap_or_else(|| panic!("{error}"));
        assert_eq!(error.pack, pack);
        assert_eq!(error.source.layout, layout);
        assert_eq!(error.source.widget, gauge);
        assert_eq!(error.source.template, template);

        let doc = fixture_document(pack, modern, true).unwrap();
        assert!(doc.required_sources.contains_key("dial"));
        assert!(doc.required_sources.contains_key("clock_bg"));
        assert_eq!(doc.required_sources.contains_key("s_03@zz"), modern);
        assert!(doc.optional_sources.contains("unused"));
        let trim = &doc.required_sources["trim"];
        let error = trim.resolve::<u32>(pack, Ok(None)).unwrap_err();
        assert_eq!(error.pack, pack);
        assert_eq!(error.source.layout, layout);
        assert_eq!(error.source.widget, "clock_trim");
        assert_eq!(error.source.token, "trim");
        assert_eq!(error.source.template, doc.stage_path);
    }
}

#[test]
fn missing_and_malformed_required_templates_report_authored_paths() {
    for (modern, expected) in [
        (true, "item/slot/slot_template.bml"),
        (false, "stage_/timeAttack/stage_window.bml"),
    ] {
        let missing = build_hud_ui_document("fixture", |_| Ok(None), modern)
            .err()
            .unwrap();
        assert!(missing.to_string().contains(expected), "{missing}");
        let malformed = build_hud_ui_document(
            "fixture",
            |candidates| Err(format!("{}: truncated BML", candidates[0])),
            modern,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(
            malformed.contains(expected) && malformed.contains("truncated BML"),
            "{malformed}"
        );
    }
}

#[test]
fn malformed_required_classic_result_geometry_does_not_disappear() {
    let mut root = hud_xml_node(
        "Window",
        &[],
        vec![
            hud_xml_node(
                "Container",
                &[("name", "bestinfo"), ("windowRect", "0 0 180 25")],
                Vec::new(),
            ),
            hud_xml_node(
                "Container",
                &[("name", "timeinfo"), ("windowRect", "incomplete")],
                Vec::new(),
            ),
        ],
    );
    let err = classic_finish_overlays(&mut root, 800.).unwrap_err();
    assert!(err.contains("timeinfo windowRect"), "{err}");
}

#[test]
fn stage_load_order_and_live_timing_bindings() {
    let legacy = "gui_/revolution/frame.bml";
    let classic = "stage_/timeAttack/stage_window.bml";
    let race = "stage_/speedIndiGame";
    let start = "stage_/timeAttack/mq_window@zz.bml gui_/monocoque/frame.bml";
    let mq = format!("{start} {race}/tachometer.bml {race}/timeInfo@zz.bml {race}/action2d@zz.bml");
    let slots = "item/slot/slot_template.bml item/slot/slot_frameResource.bml";
    let later = format!("{slots} {mq} {race}/retryPopup_2btn.bml");
    let early = format!("{classic} gui_/frame/frame.bml");
    let themed = format!("{classic} {legacy}");
    for (pack, modern, frames, minute, paths) in [
        ("p872", false, None, 9, early),
        ("p1141", false, Some((legacy, true)), 8, themed),
        ("p2626", true, None, 23, mq),
        ("p3553", true, None, 23, later),
    ] {
        let mut trace = vec![];
        let doc = fixture(pack, modern, true, frames, None, &mut trace).unwrap();
        assert_eq!(trace.join(" "), paths);
        assert_eq!(
            doc.pack_nodes.time,
            [minute, minute + 1, minute + 2].map(Some)
        );
        let rows = doc.source["nodes"].as_array().unwrap();
        let result = doc.pack_nodes.result_panel.unwrap();
        let panel = rows.iter().find(|r| r["id"] == result).unwrap();
        assert_eq!(row_attr(panel, "visible"), Some("false"));
        trace.clear();
        let err = fixture(pack, modern, false, frames, None, &mut trace)
            .err()
            .unwrap();
        let source = &err.downcast_ref::<AuthoredAssetError>().unwrap().source;
        let gauge = if modern { "speedGauge" } else { "speed hand" };
        assert_eq!(source.widget, gauge);
        let template = if modern {
            format!("{race}/tachometer.bml")
        } else {
            doc.stage_path
        };
        assert_eq!(source.template, template);
        assert_eq!(trace.join(" "), paths);
    }
}

#[test]
fn room_templates_preserve_rank_order_and_hidden_nodes() {
    for stage in [RoomHudStage::Observer, RoomHudStage::ItemSolo] {
        let mut trace = vec![];
        let doc = fixture("p3553", true, true, None, Some(stage), &mut trace).unwrap();
        assert_eq!(doc.stage_path, stage.path());
        let rows = doc.source["nodes"].as_array().unwrap();
        assert!(doc.has_rank_rows);
        let names = rows.iter().filter_map(|r| row_attr(r, "name"));
        let order = names.filter_map(|n| n.strip_prefix("openkartRiderRow"));
        assert_eq!(order.collect::<Vec<_>>(), ["0", "1", "2"]);
        let race = "stage_/speedIndiGame";
        let action = format!("{race}/action2d@zz.bml");
        let (hidden, paths) = if matches!(stage, RoomHudStage::ItemSolo) {
            assert_eq!(doc.overlay_nodes.slot_icons[0].extra_items[&109], 40);
            let dial = format!("{race}/tachometer.bml {RANK_TEMPLATE} {race}/timeInfo@zz.bml");
            let rank = format!("{race}/ranklist_spot.bml {race}/ranklist_mySpot.bml");
            (
                "indiBoostMask1",
                format!("{dial} {action} stage_/itemIndiGame/charge {rank}"),
            )
        } else {
            assert_eq!(doc.minimap_ancestors, [1, 2, 3]);
            assert!(doc.overlay_nodes.slot_frames.is_empty());
            let map = format!("{race}/minimap_observer.bml");
            (
                "minimap",
                format!("{map} {action} {race}/ranklist_spot_observer.bml"),
            )
        };
        let row = rows
            .iter()
            .find(|r| row_attr(r, "name") == Some(hidden))
            .unwrap();
        assert_eq!(row_attr(row, "visible"), Some("false"));
        let slots = "item/slot/slot_template.bml item/slot/slot_frameResource.bml";
        let prefix = format!("{slots} {} gui_/monocoque/frame.bml", stage.path());
        assert_eq!(trace.join(" "), format!("{prefix} {paths}"));
    }
}
