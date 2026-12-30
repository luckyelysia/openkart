use super::*;
use crate::display::DisplayLayout;

fn nodes() -> (PackNodes, OverlayNodes) {
    (
        PackNodes {
            lap: Some(10),
            total_lap: Some(11),
            time: [Some(20), Some(21), Some(22)],
            best: [Some(30), Some(31), Some(32)],
            speed_text: Some(40),
            speed_hand: Some(41),
            mq_gauge: Some(42),
            classic_rank: Some(50),
            finish_panel: Some(51),
            result_panel: Some(52),
            result_times: None,
            new_record: None,
            result_time: [Some(53), Some(54), Some(55)],
            result_best: [Some(56), Some(57), Some(58)],
        },
        OverlayNodes {
            slot_frames: vec![100, 101],
            slot_background: None,
            slot_icons: vec![
                SlotIconNodes {
                    item6: Some(110),
                    item14: Some(111),
                    item_disabled6: Some(112),
                    item_disabled14: Some(113),
                    ..Default::default()
                },
                SlotIconNodes {
                    item6: Some(120),
                    item14: Some(121),
                    item_disabled6: Some(122),
                    item_disabled14: Some(123),
                    ..Default::default()
                },
            ],
            countdown: Some(200),
            rank_number: Some(201),
            rank_suffix: Some(202),
        },
    )
}

fn find<'a>(plan: &'a HudFramePlan, node: u32, kind: AttributeKind) -> Option<&'a str> {
    plan.patches
        .iter()
        .find(|p| p.node == node && p.kind == kind)
        .map(|p| p.value.as_str())
}

#[test]
fn finish_replaces_banner_with_result_time_and_best() {
    let (pack, overlay) = nodes();
    let layout = DisplayLayout::from_metrics([1280, 720], 1., [800., 600.], true);
    let mut hud = RaceHud::new(HudStyle::Classic, pack, overlay, Vec::new());
    let mut input = HudInput {
        phase: 3,
        finished: true,
        elapsed_ms: 64_999.,
        best_lap_ms: 19_330.,
        lap: 3,
        total_laps: 3,
        results: Some(RaceResults {
            finish_ms: 64_230.,
            whole_race_best_ms: 62_450.,
        }),
        ..HudInput::default()
    };
    let visible = |plan: &HudFramePlan, node, value| {
        plan.patches.iter().any(|patch| {
            patch.node == node && patch.kind == AttributeKind::Visible && patch.value == value
        })
    };
    let finish = hud.plan(&input, &layout).unwrap();
    assert!(visible(&finish, 51, "true"));
    assert!(visible(&finish, 52, "false"));
    assert!(finish
        .patches
        .iter()
        .any(|patch| patch.node == 31 && patch.kind == AttributeKind::Text && patch.value == "19"));
    input.phase = 4;
    let result = hud.plan(&input, &layout).unwrap();
    assert!(visible(&result, 51, "false"));
    assert!(visible(&result, 52, "true"));
    for (node, value) in [
        (53, "1"),
        (54, "04"),
        (55, "23"),
        (56, "1"),
        (57, "02"),
        (58, "45"),
    ] {
        assert!(result.patches.iter().any(|patch| patch.node == node
            && patch.kind == AttributeKind::Text
            && patch.value == value));
    }
}

#[test]
fn school_keeps_the_finish_banner_without_time_trial_results() {
    let (pack, overlay) = nodes();
    let mut hud = RaceHud::new(HudStyle::Modern, pack, overlay, Vec::new());
    hud.set_time_trial_panel(false);
    let layout = DisplayLayout::from_metrics([1280, 720], 1., [800., 600.], true);
    let mut input = HudInput {
        phase: 3,
        finished: true,
        results: Some(RaceResults {
            finish_ms: 5736.,
            whole_race_best_ms: 5680.,
        }),
        ..HudInput::default()
    };
    let finish = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&finish, 51, AttributeKind::Visible), Some("true"));
    assert_eq!(find(&finish, 52, AttributeKind::Visible), Some("false"));
    input.phase = 4;
    let result = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&result, 51, AttributeKind::Visible), Some("false"));
    assert!(!result.patches.iter().any(|p| (52..=58).contains(&p.node)));
}

#[test]
fn classic_plan_updates_lap_time_speed_and_rank() {
    let (pack, overlay) = nodes();
    let mut hud = RaceHud::new(HudStyle::Classic, pack, overlay, Vec::new());
    let layout = DisplayLayout::from_metrics([800, 600], 1.0, [800.0, 600.0], true);
    let input = HudInput {
        phase: 1,
        elapsed_ms: 1500.0,
        best_lap_ms: 0.0,
        results: None,
        lap: 1,
        total_laps: 2,
        speed_kmh: 123.4,
        gauge_ratio: 0.4,
        slots: [6.0, -1.0, 0.0],
        slot_count: 2,
        rank: 1,
        time_ms: 100.0,
        ..Default::default()
    };
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 10, AttributeKind::Text), Some("1"));
    assert_eq!(find(&plan, 11, AttributeKind::Text), Some("2"));
    assert_eq!(find(&plan, 20, AttributeKind::Text), Some("0"));
    assert_eq!(find(&plan, 22, AttributeKind::Text), Some("50"));
    assert_eq!(find(&plan, 40, AttributeKind::Text), Some("123"));
    assert_eq!(find(&plan, 41, AttributeKind::DefaultValue), Some("123.4"));
    assert_eq!(find(&plan, 50, AttributeKind::Text), Some("0"));
    assert_eq!(find(&plan, 110, AttributeKind::Visible), Some("true"));
    assert_eq!(
        find(&plan, 100, AttributeKind::WindowRect),
        Some("94 10 166 82")
    );
    // Second identical frame emits no duplicate cache entries.
    let plan2 = hud.plan(&input, &layout).unwrap();
    assert!(plan2.patches.is_empty());
}

#[test]
fn dynamic_slot_icon_bindings_support_arbitrary_and_disabled_items() {
    let nodes = SlotIconNodes {
        extra_items: BTreeMap::from([(31, 301), (-31, 302)]),
        ..Default::default()
    };
    assert_eq!(nodes.for_icon(SlotIcon::Item(31)), Some(301));
    assert_eq!(nodes.for_icon(SlotIcon::Item(-31)), Some(302));
    assert!(nodes.all().contains(&Some(301)));
    assert!(nodes.all().contains(&Some(302)));
}

#[test]
fn locked_modern_slots_keep_the_item_face_instead_of_showing_nitro() {
    let (pack, mut overlay) = nodes();
    overlay.slot_icons[0].extra_items =
        BTreeMap::from([(0, 301), (i32::MIN, 302), (24, 303), (-24, 304)]);
    let mut hud = RaceHud::new(HudStyle::Modern, pack, overlay, Vec::new());
    let layout = DisplayLayout::from_metrics([800, 600], 1., [800., 600.], true);
    for (id, face, disabled_face) in [(0., 301, 302), (24., 303, 304)] {
        let mut input = HudInput {
            slots: [id, -1., -1.],
            slot_count: 1,
            time_ms: 10_000.,
            ..Default::default()
        };
        let plan = hud.plan(&input, &layout).unwrap();
        assert_eq!(find(&plan, face, AttributeKind::Visible), Some("true"));
        input.slot_disabled[0] = true;
        let plan = hud.plan(&input, &layout).unwrap();
        assert_eq!(
            find(&plan, disabled_face, AttributeKind::Visible),
            Some("true")
        );
    }
}

#[test]
fn lock_overlays_follow_frames_and_preserve_underlying_faces_during_blinks() {
    use crate::slots::{LockArt, SlotLockOverlay};
    let (pack, mut overlay) = nodes();
    overlay.slot_icons[0].locks = [Some(301), Some(302), Some(303)];
    overlay.slot_icons[1].locks = [Some(311), Some(312), Some(313)];
    overlay.slot_icons[0].extra_items.insert(11, 304);
    let layout = DisplayLayout::from_metrics([800, 600], 1., [800., 600.], true);
    let mut hud = RaceHud::new(HudStyle::Modern, pack, overlay, Vec::new());
    let mut input = HudInput {
        slots: [11., 6., -1.],
        slot_disabled: [true, true, false],
        slot_count: 2,
        slot_reordered: true,
        slot_lock: Some(SlotLockOverlay {
            art: LockArt::Freeze,
            covered: [false, true, true],
            opacity: 255,
        }),
        ..Default::default()
    };
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 304, AttributeKind::Visible), Some("true"));
    assert_eq!(find(&plan, 301, AttributeKind::Visible), Some("false"));
    assert_eq!(find(&plan, 120, AttributeKind::Visible), Some("true"));
    assert_eq!(find(&plan, 311, AttributeKind::Visible), Some("true"));
    // The lock travels with its slot, which starts on the right.
    assert_eq!(
        find(&plan, 311, AttributeKind::WindowRect),
        Some("106 24 198 116")
    );
    input.slot_reordered = false;
    input.time_ms = 100.;
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(
        find(&plan, 311, AttributeKind::WindowRect),
        Some("65 44 147 126")
    );
    input.time_ms = 351.;
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(
        find(&plan, 311, AttributeKind::WindowRect),
        Some("24 24 96 96")
    );
    input.slot_lock.as_mut().unwrap().opacity = 0;
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 311, AttributeKind::Visible), Some("false"));
    assert_eq!(find(&plan, 120, AttributeKind::Visible), None);
    input.slot_lock = Some(SlotLockOverlay {
        art: LockArt::Pumpkin,
        covered: [true; 3],
        opacity: 127,
    });
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 302, AttributeKind::Visible), Some("true"));
    assert_eq!(find(&plan, 312, AttributeKind::Visible), Some("true"));
    assert!(find(&plan, 302, AttributeKind::Opacity)
        .unwrap()
        .starts_with("0.49"));
    input.slot_count = 1;
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 312, AttributeKind::Visible), Some("false"));
    input.slot_lock = None;
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 302, AttributeKind::Visible), Some("false"));
}

#[test]
fn cached_icons_preserve_patch_order_movement_and_invalidation() {
    let (pack, mut overlay) = nodes();
    overlay.slot_icons[0].extra_items.insert(31, 301);
    let mut hud = RaceHud::new(HudStyle::Classic, pack, overlay, Vec::new());
    let rect = Rect::new(1., 2., 3., 4.);
    let moved = Rect::new(2., 2., 3., 4.);
    let mut patches = Vec::new();
    hud.update_icons(&mut patches, 0, Some((301, rect)));
    let first = std::mem::take(&mut patches);
    assert_eq!(first.len(), 6);
    hud.update_icons(&mut patches, 0, Some((301, rect)));
    assert!(patches.is_empty());
    hud.update_icons(&mut patches, 0, Some((301, moved)));
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].kind, AttributeKind::WindowRect);
    patches.clear();
    hud.update_icons(&mut patches, 0, Some((110, rect)));
    let changes = patches
        .iter()
        .map(|p| (p.node, p.kind, p.value.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        changes,
        [
            (110, AttributeKind::Visible, "true"),
            (110, AttributeKind::WindowRect, "1 2 4 6"),
            (301, AttributeKind::Visible, "false"),
        ]
    );
    patches.clear();
    hud.update_icons(&mut patches, 0, None);
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].node, 110);
    assert_eq!(patches[0].value, "false");
    patches.clear();
    hud.invalidate_patches();
    hud.update_icons(&mut patches, 0, Some((301, rect)));
    assert_eq!(patches, first);
    patches.clear();
    hud.reset();
    hud.update_icons(&mut patches, 0, Some((301, rect)));
    assert_eq!(patches, first);
}

#[test]
fn shared_icons_are_rechecked_after_another_slot_changes_visibility() {
    let (pack, mut overlay) = nodes();
    overlay.slot_icons[1].item6 = Some(110);
    let mut hud = RaceHud::new(HudStyle::Classic, pack, overlay, Vec::new());
    let icon = Some((110, Rect::new(1., 2., 3., 4.)));
    let mut patches = Vec::new();
    hud.update_icons(&mut patches, 0, icon);
    hud.update_icons(&mut patches, 1, None);
    patches.clear();
    hud.update_icons(&mut patches, 0, icon);
    hud.update_icons(&mut patches, 1, None);
    assert_eq!(patches.len(), 2);
    assert_eq!(patches[0].value, "true");
    assert_eq!(patches[1].value, "false");
    assert!(patches
        .iter()
        .all(|p| p.node == 110 && p.kind == AttributeKind::Visible));
}

#[test]
fn solo_presented_plan_requests_the_classic_scene_effect_on_settlement() {
    use crate::presentation::{HudPresentation, HudTiming};
    use crate::scene::{scene_updates, SceneUpdate};

    let (pack, overlay) = nodes();
    let mut hud = RaceHud::new(HudStyle::Classic, pack, overlay, Vec::new());
    let layout = DisplayLayout::from_metrics([800, 600], 1., [800., 600.], false);
    let mut frame = |tick, gauge_ratio, gauge_full| {
        let input = HudInput {
            gauge_ratio,
            gauge_full,
            ..Default::default()
        };
        let timing = HudTiming {
            time_ms: f64::from(tick),
            ..Default::default()
        };
        let presentation = HudPresentation::new(timing, true, Default::default());
        let dashboard = crate::tachometer::Input {
            frame_tick_ms: tick,
            ..Default::default()
        };
        let plan = hud
            .plan_solo_presented(input, &dashboard, &layout, presentation, Default::default())
            .unwrap();
        let operations = scene_updates(Some(1), plan.request_gauge_full, None, timing.time_ms)
            .into_iter()
            .map(|update| match update {
                SceneUpdate::Command { operation, .. } => operation,
                _ => panic!("unexpected scene update"),
            })
            .collect::<Vec<_>>();
        (plan.gauge_ratio, operations)
    };

    assert_eq!(frame(100, 1., false), (1., vec![4]));
    assert_eq!(frame(300, 1., false), (1., vec![4]));
    assert_eq!(frame(400, 0., true), (0., vec![2, 4]));
    assert_eq!(frame(420, 0., false), (0., vec![4]));
}

#[test]
fn modern_place_and_suffix_follow_overtakes() {
    let (pack, overlay) = nodes();
    let mut hud = RaceHud::new(HudStyle::Modern, pack, overlay, Vec::new());
    let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], false);
    for (rank, glyph) in [(1, "1"), (2, "2"), (1, "1")] {
        let input = HudInput {
            rank,
            ..Default::default()
        };
        let plan = hud.plan(&input, &layout).unwrap();
        assert_eq!(find(&plan, 201, AttributeKind::Text), Some(glyph));
        assert_eq!(find(&plan, 202, AttributeKind::Text), Some(glyph));
    }
}

#[test]
fn limited_place_badge_hides_only_the_number_and_recovers_after_retry() {
    let (pack, overlay) = nodes();
    let mut hud = RaceHud::new(HudStyle::Modern, pack, overlay, Vec::new());
    let layout = DisplayLayout::from_metrics([1024, 768], 1., [1024., 768.], false);
    let input = |rank| HudInput {
        rank,
        ..Default::default()
    };
    let unrestricted = hud.plan(&input(9), &layout).unwrap();
    assert_eq!(find(&unrestricted, 201, AttributeKind::Text), Some("9"));
    assert_eq!(find(&unrestricted, 201, AttributeKind::Visible), None);
    hud.set_rank_number_limit(8);
    for rank in [1, 8, 1] {
        if rank == 1 {
            hud.reset();
        }
        let shown = hud.plan(&input(rank), &layout).unwrap();
        assert_eq!(find(&shown, 201, AttributeKind::Visible), Some("true"));
        assert_eq!(
            find(&shown, 201, AttributeKind::Text),
            Some(rank.to_string().as_str())
        );
        assert_eq!(
            find(&shown, 202, AttributeKind::Text),
            Some(rank_suffix_code(rank))
        );
        let hidden = hud.plan(&input(9), &layout).unwrap();
        assert_eq!(find(&hidden, 201, AttributeKind::Visible), Some("false"));
        assert_eq!(find(&hidden, 201, AttributeKind::Text), None);
        assert!(!hidden.patches.iter().any(|p| p.node == 202));
    }
}

#[test]
fn modern_plan_drives_mq_speedometer_and_countdown_start() {
    let (pack, overlay) = nodes();
    let mut hud = RaceHud::new(HudStyle::Modern, pack, overlay, Vec::new());
    let layout = DisplayLayout::from_metrics([2560, 1440], 2.0, [1024.0, 768.0], true);
    let input = HudInput {
        countdown_start_ms: Some(3000.),
        phase: 2,
        elapsed_ms: 500.0,
        lap: 2,
        total_laps: 2,
        speed_kmh: 210.0,
        gauge_ratio: 1.0,
        rank: 2,
        ..Default::default()
    };
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 40, AttributeKind::Text), Some("210"));
    let (_, gauge) = mq_speed_text(210.0);
    assert_eq!(find(&plan, 42, AttributeKind::Text), Some(gauge.as_str()));
    assert_eq!(find(&plan, 200, AttributeKind::Visible), Some("true"));
    assert_eq!(
        find(&plan, 200, AttributeKind::ControlStartMs),
        Some("3000")
    );
    assert_eq!(find(&plan, 201, AttributeKind::Text), Some("2"));
    assert_eq!(find(&plan, 202, AttributeKind::Text), Some("2"));
    assert!(plan.request_gauge_full);
    assert_eq!(plan.gauge_ratio, 1.0);
}

#[test]
fn hidden_countdown_and_adaptive_offsets_only_emit_on_change() {
    let (pack, overlay) = nodes();
    let groups = vec![
        HudGroup {
            node: 1,
            authored_rect: Rect::new(0.0, 0.0, 100.0, 40.0),
            anchor: None,
        },
        HudGroup {
            node: 2,
            authored_rect: Rect::new(700.0, 10.0, 100.0, 20.0),
            anchor: None,
        },
        HudGroup {
            node: 3,
            authored_rect: Rect::new(576.0, 209.0, 192.0, 192.0),
            anchor: Some("minimap"),
        },
    ];
    let mut hud = RaceHud::new(HudStyle::Classic, pack, overlay, groups);
    let layout = DisplayLayout::from_metrics([1600, 600], 1.0, [800.0, 600.0], true);
    let input = HudInput {
        phase: 2,
        elapsed_ms: 2000.0,
        ..Default::default()
    };
    let plan = hud.plan(&input, &layout).unwrap();
    assert_eq!(find(&plan, 200, AttributeKind::Visible), Some("false"));
    assert_eq!(plan.horizontal_offsets.len(), 3);
    let right = plan
        .horizontal_offsets
        .iter()
        .find(|(n, _)| *n == 2)
        .unwrap()
        .1;
    assert!((right - 800.0).abs() < 1e-9);
    let minimap = plan.minimap_rect.unwrap();
    // Classified as a right-side group, the minimap shifts with the window.
    assert!(minimap[0] > 576.0 * 1.0);
    let plan2 = hud.plan(&input, &layout).unwrap();
    assert!(plan2.horizontal_offsets.is_empty());
}
