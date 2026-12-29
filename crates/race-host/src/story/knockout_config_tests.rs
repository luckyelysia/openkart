use super::*;

fn set(node: &mut Value, key: &str, value: Option<&str>) {
    let attrs = node["attributes"].as_array_mut().unwrap();
    attrs.retain(|a| a["name"] != key);
    if let Some(value) = value {
        attrs.push(json!({"name":key,"value":value}));
    }
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_knockout_config() -> Result<(), String> {
    let data = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&data), Region::Cn, &mut |_| {})?;
    let client = pack.prepared.as_mut().unwrap();
    let base = format!("{}/chapter1", root(client));
    let steps = document(client, &format!("{base}/scenarioSteps.bml"))?;
    let step = rows(&steps, "Step")
        .find(|s| attr(s, "id") == Some("11"))
        .unwrap();
    let stage = required(step, "readyStage")?;
    let original = document(client, &format!("{base}/{stage}/knockout.bml"))?;
    let mut checks = Checks::default();
    for (parent, child, laps, rank) in [
        ([Some("rank"), Some("2")], [Some("lap"), Some("3")], 3, true),
        ([Some("lap"), Some("2")], [Some("rank"), None], 2, false),
        ([None, None], [Some("rank"), None], 1, false),
        ([Some("other"), None], [None, Some("4")], 4, false),
        ([Some("rank"), Some("3")], [None, Some("")], 3, true),
        ([Some("Rank"), Some(" 2 ")], [None, Some("2x")], 2, false),
        ([None, Some("0")], [None, Some("2")], 2, false),
        ([None, Some("3")], [None, Some("0")], 0, false),
    ] {
        let mut doc = original.clone();
        let mode = doc["children"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["name"] == "KnockOut")
            .unwrap();
        set(mode, "type", parent[0]);
        set(mode, "laps", parent[1]);
        let row = mode["children"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| attr(r, "level") == Some("0"))
            .unwrap();
        set(row, "type", child[0]);
        set(row, "laps", child[1]);
        if laps == 1 {
            let mut summary = json!({"mission":"chapter1:11:0"});
            checks.drive_fixture = Some(doc.clone());
            checks.inspect(&mut pack, &catalog, &mut summary)?;
            assert_eq!(summary["laps"], "1");
        }
        checks.drive_fixture = Some(doc);
        let loaded = pack.load_story("chapter1:11:0", &mut checks);
        if laps == 0 {
            assert_eq!(
                loaded.err().as_deref(),
                Some("Invalid knockout configuration")
            );
            continue;
        }
        let mut mission = loaded?;
        assert_eq!(mission.laps, laps);
        let mut progress = vec![(1., 0.); mission.rivals.len() + 1];
        let ko = mission.knockout.as_mut().unwrap();
        // Leading the field before the first crossing only wins in rank mode.
        progress[0].1 = 1.;
        ko.update_from_progress(&progress)?;
        assert_eq!(ko.complete(), rank, "{parent:?} {child:?}");
        ko.reset();
        progress.fill((laps as f64, 0.));
        ko.update_from_progress(&progress)?;
        assert!(!ko.complete());
        progress[0].0 += 1.;
        ko.update_from_progress(&progress)?;
        assert!(ko.complete());
    }
    Ok(())
}
