use super::*;

#[test]
fn result_pages_switch_canvas_only_after_race_over_and_refit_on_resize() {
    let mut room = Results {
        native_pages: true,
        rows: vec![crate::desktop::room::Row {
            slot: 0,
            name: "A".into(),
            rank: Some(1),
            finish: Some(1000.),
            team: None,
        }],
        ..Default::default()
    };
    let fit = |size, room: &Results| {
        display_layout(
            ViewportMetrics::from_physical(size, 2.),
            [1024., 768.],
            room,
        )
    };
    let live = fit([1600, 900], &room);
    assert_eq!(live.ratio, 900. / 768.);
    assert!(!room.advance(Results::RACE_OVER_MS - 1.));
    assert_eq!(fit([1600, 900], &room), live);
    assert!(!room.advance(1.));
    assert_eq!(room.page(), Some((false, 1.)));
    for (size, canvas, ratio) in [
        ([1600, 900], [1600., 900.], 1.),
        ([1920, 1080], [1920., 1080.], 1.),
        ([1400, 1050], [1400., 1050.], 1.),
        ([960, 540], [1600., 900.], 0.6),
        ([2560, 1440], [1920., 1080.], 4. / 3.),
        ([2560, 1080], [2560., 1080.], 1.),
    ] {
        let layout = fit(size, &room);
        assert_eq!([layout.canvas_width, layout.canvas_height], canvas);
        assert_eq!(layout.ratio, ratio);
        assert_eq!([layout.origin_x, layout.origin_y], [0., 0.]);
    }
    for dt in [251., 1., 7001., 1., 251.] {
        assert!(!room.advance(dt));
    }
    assert_eq!(room.page(), Some((true, 1.)));
    let page_two = fit([1600, 900], &room);
    assert_eq!(page_two.ratio, 1.);
    assert_eq!(fit([1280, 800], &room).origin_y, 50.);
    assert_eq!(fit([1600, 900], &Results::default()), live);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_receipt_binds_original_results_in_all_four_modes() -> Result<(), String> {
    use crate::desktop::room::Row;
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&data))?;
    for (items, teams) in [(false, false), (true, false), (false, true), (true, true)] {
        let mode = RaceMode::grid(items, teams);
        let pack = client.resource_version()?;
        let stage = window(&mut client, mode, 2)?;
        let mut doc = vehicle_document(
            &[stage],
            &mut client,
            pack,
            true,
            Some("gui_/tachometer/dual/tacho.bml"),
            1,
            None,
            VehicleHudArt::default()
                .with_item_mode(items)
                .with_race_roster(true),
            &[],
        )?;
        let mut b = Bindings::bind(&mut client, &mut doc, mode, &[None, Some(1170)])?;
        assert!(doc.lap_action_nodes.contains_key("raceover"));
        assert_eq!(b.lines.len(), 2);
        assert_eq!(b.scores.is_some(), teams && !items);
        let mut room = Results {
            native_mode: Some(mode),
            slot: Some(0),
            native_pages: true,
            details_by_seat: vec![
                crate::ResultDetail::default(),
                crate::ResultDetail {
                    rp: Some(20),
                    lucci: Some(0),
                    guild: Some("车队".into()),
                },
            ],
            rows: vec![
                Row {
                    slot: 1,
                    name: "A".into(),
                    rank: Some(1),
                    finish: Some(61239.),
                    team: teams.then_some(2),
                },
                Row {
                    slot: 0,
                    name: "A".into(),
                    rank: None,
                    finish: None,
                    team: teams.then_some(1),
                },
            ],
            ..Default::default()
        };
        room.scores = vec![
            crate::TeamScore {
                team_id: 2,
                points: 10,
                best_rank: Some(1),
            },
            crate::TeamScore {
                team_id: 1,
                points: 0,
                best_rank: None,
            },
        ];
        let mut attrs = HashMap::new();
        let mut offsets = BTreeMap::new();
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        assert_eq!(attrs[&(b.root, "visible")], "false");
        assert!(!room.advance(Results::RACE_OVER_MS));
        if !items {
            assert_eq!(room.page(), None);
            assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
            assert_eq!(attrs[&(b.root, "visible")], "false");
            assert!(!room.advance(16.));
        }
        let roll = b.patch(&room, &mut attrs, &mut offsets);
        assert_eq!(offsets[&b.list.id], -702.);
        // Ask NativeUI for the pack's own left/center and right/center
        // anchors. The slide width is not the painted row width.
        use openkart_native_ui::tree;
        let mut world = bevy_ecs::world::World::new();
        let handle =
            tree::create(&mut world, &doc.source.to_string()).map_err(|e| e.to_string())?;
        let tree = tree::get(&world, handle).map_err(|e| e.to_string())?;
        let second = b.teams.as_ref().map_or(b.personal, |t| t.two.list);
        for [w, h] in [[1600, 900], [1920, 1080], [1400, 1050]] {
            let layout = display_layout(
                ViewportMetrics::from_physical([w, h], 1.),
                doc.logical_size,
                &room,
            );
            let canvas = tree::Rect {
                x: 0.,
                y: 0.,
                w: layout.canvas_width,
                h: layout.canvas_height,
            };
            let bounds = |id| tree.intrinsic(id, canvas, 0).unwrap().array();
            let top = ((f64::from(h) - 535.) * 0.5).floor();
            assert_eq!(bounds(b.list.id), [0., top, 702., 535.]);
            assert_eq!(bounds(second.id), [0., top, 900., 535.]);
            if let Some([boards, _]) = &b.scores {
                assert_eq!(
                    bounds(boards.column.id),
                    [f64::from(w) - 674., 0., 674., f64::from(h)]
                );
            }
        }
        if let Some([boards, _]) = &b.scores {
            assert_eq!(offsets[&boards.column.id], 674.);
            assert_eq!(boards.glyph_metrics(), (11, 40.));
            let board = doc.source["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == boards.nodes[0].unwrap())
                .unwrap();
            assert_eq!(row_attr(board, "texture"), Some("teamNum"));
            assert_eq!(row_attr(board, "fontSize"), Some("30 40"));
            assert_eq!(row_attr(board, "fontStr"), Some("0123456789-"));
            assert_eq!(
                roll.unwrap()
                    .into_iter()
                    .flatten()
                    .map(|(_, glyphs)| glyphs.map(|g| g.current))
                    .collect::<Vec<_>>(),
                [[0; 3]; 2]
            );
        }
        assert_eq!(roll.is_some(), teams && !items);
        assert!(!room.advance(Results::SLIDE_MS));
        for slot in [None, Some(0), Some(1)] {
            room.slot = slot;
            let _ = b.patch(&room, &mut attrs, &mut offsets);
            assert_eq!(attrs[&(b.root, "visible")], "true");
            assert_eq!(
                attrs[&(b.rank_group, "visible")],
                (!teams && slot == Some(1)).to_string()
            );
            if let Some(kart) = &b.lines[0].kart {
                assert_eq!(attrs[&(b.lines[0].time_panel, "visible")], "false");
                assert_eq!(attrs[&(kart.panel, "visible")], "true");
                assert_eq!(attrs[&(kart.name, "text")], "尖锋 X烈焰祥龙");
                assert_eq!(attrs[&(kart.time, "text")], "1:01:23");
                let fallback = b.lines[1].kart.as_ref().unwrap();
                assert_eq!(attrs[&(b.lines[1].time_panel, "visible")], "true");
                assert_eq!(attrs[&(fallback.panel, "visible")], "false");
            } else {
                assert_eq!(attrs[&(b.lines[0].time, "text")], "1:01:23");
                assert_eq!(attrs[&(b.lines[0].points.unwrap(), "text")], "10");
            }
            if !teams && slot == Some(1) {
                assert_eq!(attrs[&(b.rank, "text")], "1");
            }
            if let Some([boards, _]) = &b.scores {
                let [Some(blue), Some(red), None, None] = boards.nodes else {
                    unreachable!()
                };
                assert_eq!(attrs[&(boards.column.id, "visible")], "true");
                assert_eq!(attrs[&(blue, "text")], "10");
                assert_eq!(attrs[&(red, "text")], "0");
            }
            assert_eq!(attrs[&(b.lines[1].rank, "text")], "x");
            assert_eq!(attrs[&(b.lines[1].time, "text")], b.retire);
            assert_eq!(
                attrs[&(b.lines[1].highlight.frame, "visible")],
                (slot == Some(0)).to_string()
            );
        }
        assert!(!room.advance(1.));
        assert!(!room.advance(1.));
        if b.scores.is_some() {
            let roll = b.patch(&room, &mut attrs, &mut offsets).unwrap();
            assert_eq!(
                roll.into_iter()
                    .flatten()
                    .map(|(_, glyphs)| glyphs.map(|g| g.current))
                    .collect::<Vec<_>>(),
                [[0, 1, 5], [0, 0, 5]]
            );
        }
        for dt in [7001., 1., 251., 1., 125.] {
            assert!(!room.advance(dt));
        }
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        let left = b.teams.as_ref().map_or(b.personal, |t| t.two.list);
        assert_eq!(offsets[&left.id], -450.);
        if let Some(t) = &b.teams {
            assert_eq!(offsets[&t.right.id], t.right.width / 2.);
        }
        assert!(!room.advance(Results::SLIDE_MS / 2.));
        assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
        assert_eq!(attrs[&(b.list.id, "visible")], "false");
        assert_eq!(attrs[&(b.personal.id, "visible")], (!teams).to_string());
        assert_eq!(attrs[&(b.rank_group, "visible")], (!teams).to_string());
        if let Some(t) = &b.teams {
            assert_eq!(attrs[&(t.two.list.id, "visible")], "true");
            assert_eq!(attrs[&(t.four.list.id, "visible")], "false");
            assert_eq!(attrs[&(t.winner, "texture")], "blueWin@zz");
            let local = &t.two.groups[1][0];
            assert_eq!(attrs[&(local.highlight.frame, "visible")], "true");
            assert_eq!(
                attrs[&(local.highlight.panels[0], "hudTint")],
                "255 0 134 246"
            );
            assert_eq!(attrs[&(local.rp[1], "text")], "+ 20");
            assert_eq!(attrs[&(local.lucci[1], "text")], "+ 0");
            assert_eq!(attrs[&(local.guild, "guildText")], "车队");
            assert_eq!(attrs[&(t.two.groups[0][0].rp[0], "visible")], "false");
            assert_eq!(attrs[&(t.two.groups[0][1].root, "visible")], "false");
            assert_eq!(attrs[&(t.perfect, "visible")], "false");
            let perfect = t.perfect;
            room.scores[0].best_rank = None;
            let right = t.right.id;
            assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
            assert_eq!(attrs[&(right, "visible")], "false");
            room.scores[0].best_rank = Some(1);
            room.perfect = Some(true);
            assert!(b.patch(&room, &mut attrs, &mut offsets).is_none());
            assert_eq!(attrs[&(perfect, "visible")], "true");
        } else {
            assert_eq!(attrs[&(b.details[1].rank.unwrap(), "text")], "x");
            assert_eq!(
                attrs[&(b.details[0].highlight.panels[1], "hudTint")],
                PERSONAL_RANK_TINT
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn four_team_receipt_uses_duo_groups_and_the_authoritative_score_columns() -> Result<(), String> {
    use crate::desktop::room::Row;
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&data))?;
    let pack = client.resource_version()?;
    let mode = RaceMode::SpeedTeam;
    let mut stage = window(&mut client, mode, 4)?;
    let groups = children(node(&mut stage, "final.teams4")?)?;
    for (group, color) in groups.iter_mut().zip(FOUR_TEAMS) {
        assert_eq!(xml_attr(group, "leftTopWH"), Some("0 0 702 130"));
        let bg = node(group, "backPanel")?;
        assert_eq!(
            xml_attr(bg, "image"),
            Some(format!("{color}Box_duo@zz").as_str())
        );
    }
    let mut doc = vehicle_document(
        &[stage],
        &mut client,
        pack,
        true,
        Some("gui_/tachometer/dual/tacho.bml"),
        3,
        None,
        VehicleHudArt::default().with_race_roster(true),
        &[],
    )?;
    let mut bindings = Bindings::bind(&mut client, &mut doc, mode, &[])?;
    let scores = [
        (4, 21, Some(1)),
        (3, 13, Some(2)),
        (2, 9, Some(3)),
        (1, 1, Some(4)),
    ];
    let mut room = Results {
        native_pages: true,
        scores: scores
            .map(|(team_id, points, best_rank)| crate::TeamScore {
                team_id,
                points,
                best_rank,
            })
            .to_vec(),
        rows: scores
            .into_iter()
            .enumerate()
            .map(|(slot, (team, _, rank))| Row {
                slot,
                rank,
                team: Some(team),
                name: format!("seat {slot}"),
                finish: Some(12_000. + slot as f64),
            })
            .collect(),
        slot: Some(2),
        ..Default::default()
    };
    let mut attrs = HashMap::new();
    let mut offsets = BTreeMap::new();
    assert!(!room.advance(Results::RACE_OVER_MS));
    let roll = bindings.patch(&room, &mut attrs, &mut offsets).unwrap();
    let [two, four] = bindings.scores.as_ref().unwrap();
    assert_eq!(attrs[&(two.column.id, "visible")], "false");
    assert_eq!(attrs[&(four.column.id, "visible")], "true");
    assert_eq!(
        roll.map(|entry| &attrs[&(entry.unwrap().0, "text")]),
        ["1", "9", "13", "21"]
    );
    for dt in [251., 1., 7001., 1., 251.] {
        assert!(!room.advance(dt));
    }
    attrs.clear();
    assert!(bindings.patch(&room, &mut attrs, &mut offsets).is_none());
    let teams = bindings.teams.as_ref().unwrap();
    assert_eq!(attrs[&(teams.two.list.id, "visible")], "false");
    assert_eq!(attrs[&(teams.four.list.id, "visible")], "true");
    assert_eq!(attrs[&(teams.winner, "texture")], "blueWin@zz");
    let own = &teams.four.groups[1][0];
    assert_eq!(attrs[&(own.name, "text")], "seat 2");
    assert_eq!(
        attrs[&(own.highlight.panels[0], "hudTint")],
        "255 255 204 27"
    );
    Ok(())
}
