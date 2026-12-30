use super::*;

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_stay_priority() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_maple:8:0", None)?;
    let mut session = race.start_headless(race.start_slot())?;
    let mission = race.story.as_mut().unwrap();
    let limit = mission.report.limit_ms.unwrap();
    for (attempt, (finish, reason)) in [(limit, "heldZone"), (limit + 1, "timeout")]
        .into_iter()
        .enumerate()
    {
        if attempt != 0 {
            mission.restart()?;
            session.restart(0.)?;
        }
        // Use the bound goal regardless of which marker was selected.
        let (goal, _) = mission.zone.as_ref().unwrap().test_centers();
        session.last.position = goal;
        session.last.position[0] += 20.;
        frame(mission, &mut session, finish - 4501)?;
        session.last.position = goal;
        frame(mission, &mut session, 1000)?;
        assert!(!mission.report.zone.as_ref().unwrap().counting);
        frame(mission, &mut session, 1)?;
        assert!(mission.report.zone.as_ref().unwrap().counting);
        frame(mission, &mut session, 3499)?;
        assert_eq!(mission.report.zone.as_ref().unwrap().held_ms, 4500);
        assert_eq!(mission.report.passed, None);
        frame(mission, &mut session, 1)?;
        assert_eq!(mission.report.reason, Some(reason));
        assert_eq!(mission.report.finish_ms, Some(finish));
        assert!(!session.last.finished);
    }
    session.try_end()?;
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn stay_updates_the_last_zone_sample_before_timing_out() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_maple:8:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    let limit = m.report.limit_ms.unwrap();
    let observe = |m: &mut Mission, s: &mut HeadlessSession, ms: u32, inside: bool| {
        s.last.position = m.zone.as_ref().unwrap().test_centers().0;
        if !inside {
            s.last.position[0] += 20.;
        }
        s.last.revision.simulation += 1;
        s.last.elapsed_ms = f64::from(ms);
        s.last.time_ms = s.last.elapsed_ms + 3000.;
        post_step(Some(m), s)
    };
    // Leave during the countdown, stay short of completion, or reach
    // the hold threshold and the timeout on the same observation.
    for (inside, previous, held, action, cleared) in [
        (false, 4500, 0, None, false),
        (true, 1000, 1001, None, false),
        (true, 1499, 1500, Some(0), false),
        (true, 4499, 4500, Some(3000), false),
        (true, 4500, 4501, Some(3001), true),
    ] {
        m.restart()?;
        s.restart(0.)?;
        assert!(m.report.zone.is_none() && m.report.passed.is_none());
        assert_eq!(observe(m, &mut s, limit - previous, false)?, (false, None));
        assert_eq!(observe(m, &mut s, limit, true)?, (false, None));
        let before = m.report.zone.as_ref().unwrap();
        assert_eq!(before.held_ms, previous);
        assert_eq!(before.counting, previous > 1000);
        assert_eq!(observe(m, &mut s, limit + 1, inside)?, (true, Some(false)));
        assert_eq!(m.report.reason, Some("timeout"));
        assert_eq!(m.report.finish_ms, Some(limit + 1));
        assert!(!s.last.finished);
        // Later motion during the result must not replace the last sample.
        for delta in [17, 33] {
            let status = m.report.zone.as_ref().unwrap();
            assert_eq!(status.held_ms, held);
            assert_eq!(status.counting, inside);
            assert_eq!(status.action_elapsed(), action);
            assert_eq!(status.cleared, cleared);
            assert_eq!(
                observe(m, &mut s, limit + delta, !inside)?,
                (false, Some(false))
            );
        }
    }
    s.try_end()
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_stay_markers() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, target) in [
        ("chapter_maple:8:0", "redzone008"),
        ("chapter_camelot2:9:0", "redzone"),
        ("chapter_camelot:15:0", "redzone"),
        ("chapter_flowerBazzi:13:0", "redzone"),
        ("chapter_black3:6:0", "redzone"),
    ] {
        let mut mission = pack.story_mission(id)?;
        mission.set_zone_seed(42);
        let read = pack.prepared.as_mut().unwrap().read_track(&mission.track)?;
        let mut graph = openkart_resources::parse_track(&read.bytes)?;
        let mut rings = BTreeMap::new();
        for object in graph.object_ids() {
            if let Some(node) = graph.track_node_view(object) {
                let name = node.name().split('@').next().unwrap_or_default();
                if name.starts_with("redzone") {
                    let [x, y, z] = node.transform().translation;
                    rings.insert(name.to_owned(), [x, z, -y]);
                }
            }
        }
        mission.prepare(&graph)?;
        let zone = mission.zone.as_mut().unwrap();
        for _ in 0..4 {
            assert_eq!(zone.test_centers().0, rings[target], "{id}");
            for (name, &point) in &rings {
                assert_eq!(
                    zone.update(point, 16.).wrong_ring,
                    name != target,
                    "{id} {name}"
                );
            }
            zone.reset();
        }
        if rings.len() == 1 {
            continue;
        }
        // Exchange the two end markers without changing scene or mesh order.
        let mut markers = BTreeMap::new();
        for object in graph.root_course().ok_or("missing course")?.placement_ids() {
            let row = graph.object(object).ok_or("missing placement")?;
            if row["kind"] == "ToDummy" {
                if let Some(name) = row["name"].as_str() {
                    markers.insert(name.to_owned(), object);
                }
            }
        }
        let first = markers["portal0"];
        let last = markers["portal7"];
        graph.object_mut(first).unwrap()["name"] = json!("portal7");
        graph.object_mut(last).unwrap()["name"] = json!("portal0");
        mission.prepare(&graph)?;
        assert_eq!(
            mission.zone.as_ref().unwrap().test_centers().0,
            rings["redzone001"]
        );

        // A missing lower number does not break the search. A suffix with
        // leading zeroes is not a numbered marker.
        graph.object_mut(markers["portal2"]).unwrap()["name"] = json!("unused");
        graph.object_mut(first).unwrap()["name"] = json!("portal07");
        mission.prepare(&graph)?;
        assert_eq!(
            mission.zone.as_ref().unwrap().test_centers().0,
            rings["redzone007"]
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_stay_uses_grounded_portal_for_range() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
    for (id, name) in [
        ("chapter_camelot2:9:0", "portal1"),
        ("chapter_maple:8:0", "portal7"),
        ("chapter_camelot:15:0", "portal1"),
        ("chapter_flowerBazzi:13:0", "portal1"),
        ("chapter_black3:6:0", "portal1"),
    ] {
        let mission = pack.story_mission(id)?;
        let read = pack.prepared.as_mut().unwrap().read_track(&mission.track)?;
        let mut graph = openkart_resources::parse_track(&read.bytes)?;
        let key = graph
            .root_course()
            .unwrap()
            .placement_ids()
            .find(|&key| graph.object(key).unwrap()["name"] == name)
            .unwrap();
        let marker = graph.object(key).unwrap();
        let [x, y, z]: [f64; 3] =
            serde_json::from_value(marker["transform"]["position"].clone()).unwrap();
        let mut race = assemble(pack, &catalog, mission)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        // The floor here is just over half a unit below the authored marker.
        // Probe both poles of the sphere, including a point beyond the reach
        // of a sphere centred on the unprojected marker. Side probes also
        // distinguish the marker from the decorative ring on offset courses.
        for (attempt, (dy, dz, inside)) in [
            (12.5, 0., false),
            (-13.5, 0., true),
            (-0.62, 12.999, true),
            (-0.62, -13.01, false),
        ]
        .into_iter()
        .enumerate()
        {
            if attempt > 0 {
                m.restart()?;
                s.restart(0.)?;
            }
            for tick in 0..=200 {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                assert!(!post_step(Some(m), &mut s)?.0);
            }
            s.last.position = [x, z + dy, -y + dz];
            frame(m, &mut s, 1001)?;
            let counting = m.report.zone.as_ref().unwrap().counting;
            assert_eq!(counting, inside, "{id} at {dy}/{dz}");
            if counting {
                frame(m, &mut s, 3500)?;
                assert_eq!(m.report.reason, Some("heldZone"));
            }
        }
        // Raise the authored marker beyond the reach of the floor. A miss
        // retains the marker and must not reuse the previous attempt's hit.
        graph.object_mut(key).unwrap()["transform"]["position"][2] = json!(z + 3.);
        m.prepare(&graph)?;
        m.restart()?;
        s.restart(0.)?;
        s.advance(0., &[])?;
        post_step(Some(m), &mut s)?;
        assert_eq!(m.zone.as_ref().unwrap().test_centers().0, [x, z + 3., -y]);
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_stay_moving_road() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
    let mission = pack.story_mission("chapter_camelot2:9:0")?;
    let read = pack.prepared.as_mut().unwrap().read_track(&mission.track)?;
    let mut race = assemble(pack, &catalog, mission)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    let handle = s.story_track.as_ref().unwrap().moving_roads[0];
    // The first moving triangle overlaps the fixed road. Move the marker
    // and its decorative ring together, keeping the loaded collision intact.
    let center = s
        .engine
        .simulation_read(s.session, 5, 1, handle, 15, 3)
        .unwrap();
    let (x, z) = (center[0], center[2]);
    let marker = [x, -z, 127.5];
    let mut bytes = read.bytes.to_vec();
    let original = openkart_resources::parse_track(&bytes)?;
    let ring = original
        .object_ids()
        .into_iter()
        .filter_map(|id| original.track_node_view(id))
        .find(|n| n.name().split('@').next() == Some("redzone"))
        .unwrap();
    // Track node views are read-only. Replace just the unique translation
    // in this test's in-memory copy before parsing the fixture again.
    let encode = |point: [f64; 3]| {
        point
            .into_iter()
            .flat_map(|v| (v as f32).to_le_bytes())
            .collect::<Vec<_>>()
    };
    let old = encode(ring.transform().translation);
    let mut matches = bytes
        .windows(old.len())
        .enumerate()
        .filter(|(_, v)| *v == old);
    let (offset, _) = matches.next().unwrap();
    assert!(matches.next().is_none());
    bytes[offset..offset + old.len()].copy_from_slice(&encode(marker));
    let mut graph = openkart_resources::parse_track(&bytes)?;
    let key = graph
        .root_course()
        .unwrap()
        .placement_ids()
        .find(|&id| graph.object(id).unwrap()["name"] == "portal1")
        .unwrap();
    graph.object_mut(key).unwrap()["transform"]["position"] = json!(marker);
    m.prepare(&graph)?;
    // Delay the first story observation on one retry until the platform has
    // moved clear. A normal start must keep the original contact even after
    // the same motion. A second retry must acquire the moving road again.
    for (attempt, delayed) in [false, true, false].into_iter().enumerate() {
        if attempt > 0 {
            m.restart()?;
            s.restart(0.)?;
        }
        for tick in 0..=200 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            if !delayed || tick == 200 {
                assert!(!post_step(Some(m), &mut s)?.0);
            }
        }
        let moved = s
            .engine
            .simulation_read(s.session, 5, 1, handle, 15, 1)
            .unwrap();
        assert!(moved[0] < x - 20.);
        let [gx, height, gz] = m.zone.as_ref().unwrap().test_centers().0;
        assert_eq!([gx, gz], [x, z]);
        let expected = if delayed { 128. } else { center[1] };
        assert!(
            (height - expected).abs() < 0.01,
            "attempt {attempt}: {height}"
        );
        // A point above the fixed road's reach only counts on the platform.
        s.last.position = [x, 141.25, z];
        frame(m, &mut s, 1001)?;
        assert_eq!(m.report.zone.as_ref().unwrap().counting, !delayed);
        s.last.position = [x, height + 13.01, z];
        frame(m, &mut s, 1)?;
        assert!(!m.report.zone.as_ref().unwrap().counting);
        s.last.position = [x, height + 13., z];
        frame(m, &mut s, 1001)?;
        assert!(m.report.zone.as_ref().unwrap().counting);
        frame(m, &mut s, 3500)?;
        assert_eq!(m.report.reason, Some("heldZone"));
    }
    s.try_end()?;
    Ok(())
}

#[cfg(feature = "desktop")]
impl Mission {
    pub(crate) fn stay_center(&self) -> [f64; 3] {
        self.zone.as_ref().unwrap().test_centers().0
    }
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_stay_boundary_restarts_only_after_leaving() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_camelot2:9:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    // Both offsets are representable at this portal. The second distinguishes
    // accumulation in track coordinates from accumulation in display axes.
    for (attempt, offset) in [
        [13., 1. / 1024., 0.],
        [10., 8947., 9857.].map(|v| v / 1024.),
    ]
    .into_iter()
    .enumerate()
    {
        if attempt > 0 {
            m.restart()?;
            s.restart(0.)?;
        }
        for tick in 0..=200 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            assert!(!post_step(Some(m), &mut s)?.0);
        }
        let [x, y, z] = m.zone.as_ref().unwrap().test_centers().0;
        let edge = [x + offset[0], y + offset[1], z + offset[2]];
        let outside = [x + 13., y + 1. / 256., z];
        for p in [edge, outside] {
            assert_eq!(p, p.map(|v| f64::from(v as f32)));
        }
        let start = s.last.elapsed_ms as u32 + 1;
        for (delta, position, held, counting) in [
            (0, outside, 0, false),
            (1001, [x, y, z], 1001, true),
            (1500, edge, 1500, true),
            (1501, outside, 0, false),
            (2501, edge, 1000, false),
            (2502, edge, 1001, true),
            (6001, edge, 4500, true),
            (6002, edge, 4501, true),
        ] {
            s.last.revision.simulation += 1;
            s.last.elapsed_ms = f64::from(start + delta);
            s.last.time_ms = s.last.elapsed_ms + 3000.;
            s.last.position = position;
            let result = post_step(Some(m), &mut s)?;
            let status = m.report.zone.as_ref().unwrap();
            assert_eq!(
                (status.held_ms, status.counting),
                (held, counting),
                "{attempt} {delta}"
            );
            assert_eq!(
                result,
                if delta == 6002 {
                    (true, Some(true))
                } else {
                    (false, None)
                }
            );
        }
        assert_eq!(m.report.reason, Some("heldZone"));
    }
    s.try_end()
}
