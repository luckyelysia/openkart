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
