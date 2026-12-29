use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_p3563_knockout_riders_keep_their_recorded_slots_and_motion() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let client = pack.prepared.as_mut().unwrap();
    let folder = format!("{}/chapter_tomb/1-1", root(client));
    let mut definition = document(client, &format!("{folder}/knockout.bml"))?;
    let level = rows(mission_mode(&definition)?, "LevelContent")
        .find(|row| attr(row, "level") == Some("0"))
        .unwrap();
    let file = client
        .find_exact(&format!("{folder}/{}.ksv", required(level, "ksv")?))?
        .unwrap();
    let original = GhostPlayback::from_ksv_bytes(&file.bytes)?;
    let id = "chapter_tomb:1:0";
    let assigned = pack.story_mission(id)?.opponent.unwrap();
    assert_eq!(assigned.drivers().len(), 3);
    assert_eq!(assigned.drivers().len(), original.drivers().len());
    for (index, (kart, character, paint, dye, name)) in [
        (1518, 2, 4, 6, "皮蛋"),
        (1532, 3, 2, 2, "黑妞"),
        (1528, 5, 5, 7, "胖墩"),
    ]
    .into_iter()
    .enumerate()
    {
        let (motion, player) = assigned.drivers().nth(index).unwrap();
        let (stamps, before) = original.drivers().nth(index).unwrap();
        assert_eq!(motion, stamps);
        assert_eq!(player["playerName"], name);
        let equipment = &player["equipment"];
        assert_eq!(equipment["startSlot"], before["equipment"]["startSlot"]);
        assert_eq!(equipment["kart"], kart);
        assert_eq!(equipment["character"], character);
        assert_eq!(equipment["kartPaint"], paint);
        assert_eq!(equipment["characterColor"], dye);
        assert_eq!(assigned.story_opponent_uniform_at(index), Some(0));
    }

    // A partial roster must leave the remaining KSV seats untouched.
    let mode = definition["children"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["name"] == "KnockOut")
        .unwrap();
    let level = mode["children"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| attr(node, "level") == Some("0"))
        .unwrap();
    let seats = level["children"].as_array_mut().unwrap();
    seats.truncate(2);
    seats[1]["attributes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|a| a["name"] == "uniformId")
        .unwrap()["value"] = json!("27");
    let mut checks = admission::Checks::default();
    checks.drive_fixture = Some(definition.clone());
    let partial = pack.load_story(id, &mut checks)?.opponent.unwrap();
    assert_eq!(partial.story_opponent_uniform_at(0), Some(0));
    assert_eq!(partial.story_opponent_uniform_at(1), Some(27));
    assert_eq!(partial.story_opponent_uniform_at(2), None);
    assert_eq!(partial.drivers().nth(2), original.drivers().nth(2));

    let mode = definition["children"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["name"] == "KnockOut")
        .unwrap();
    let level = mode["children"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| attr(node, "level") == Some("0"))
        .unwrap();
    level["children"] = json!([]);
    checks.drive_fixture = Some(definition);
    let untouched = pack.load_story(id, &mut checks)?.opponent.unwrap();
    assert!(untouched.drivers().eq(original.drivers()));
    assert_eq!(untouched.story_opponent_uniform_at(0), None);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_p3563_knockout_rider_defaults_and_individual_uniforms() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let riders = pack.story_mission("chapter4:2:0")?.opponent.unwrap();
    assert_eq!(riders.story_opponent_uniform_at(0), Some(0));
    assert_eq!(riders.story_opponent_uniform_at(2), Some(59));
    assert_eq!(riders.drivers().nth(2).unwrap().1["playerName"], "神奇车手");

    let unnamed = pack.story_mission("chapter2:8:0")?.opponent.unwrap();
    let client = pack.prepared.as_mut().unwrap();
    let locales = crate::discovery::region_order(client.region(), true);
    let names = crate::discovery::load_item_names(client, &locales);
    for (index, id) in ["8", "7"].into_iter().enumerate() {
        let expected = &names[&("1".to_owned(), id.to_owned())];
        assert_eq!(
            unnamed.drivers().nth(index).unwrap().1["playerName"],
            expected.as_str()
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_p3563_knockout_riders_across_all_chapters() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    #[cfg(feature = "desktop")]
    let mut names = Vec::new();
    let (mut missions, mut authored, mut assigned) = (0, 0, 0);
    for chapter in list(data.as_ref(), Region::Cn, None)? {
        let chapter = chapter["id"].as_str().unwrap();
        let client = pack.prepared.as_mut().unwrap();
        let base = format!("{}/{chapter}", root(client));
        let steps = document(client, &format!("{base}/scenarioSteps.bml"))?;
        for step in rows(&steps, "Step").filter(|s| attr(s, "type") == Some("31")) {
            let folder = required(step, "readyStage")?;
            let doc = document(
                pack.prepared.as_mut().unwrap(),
                &format!("{base}/{folder}/knockout.bml"),
            )?;
            for level in rows(mission_mode(&doc)?, "LevelContent") {
                let id = format!(
                    "{chapter}:{}:{}",
                    required(step, "id")?,
                    required(level, "level")?
                );
                let mission = pack.story_mission(&id)?;
                let playback = mission.opponent.unwrap();
                let seats: Vec<_> = rows(level, "ShadowKart").collect();
                assert!(!seats.is_empty(), "{id}");
                assert_eq!(mission.report.opponents, playback.drivers().len(), "{id}");
                missions += 1;
                authored += seats.len();
                for (i, (_, player)) in playback.drivers().enumerate() {
                    let seat = seats
                        .get(i)
                        .ok_or_else(|| format!("{id} missing rider {i}"))?;
                    for (key, slot) in [
                        ("characterId", "character"),
                        ("kartId", "kart"),
                        ("colorId", "kartPaint"),
                        ("dyeId", "characterColor"),
                    ] {
                        let expected = required(seat, key)?.parse::<u16>().unwrap();
                        assert_eq!(player["equipment"][slot], expected, "{id} rider {i} {key}");
                    }
                    if let Some(name) = attr(seat, "characterName") {
                        assert_eq!(player["playerName"], name, "{id} rider {i}");
                    }
                    let uniform = attr(seat, "uniformId")
                        .filter(|s| !s.is_empty())
                        .map_or(0, |s| s.parse::<u16>().unwrap());
                    assert_eq!(
                        playback.story_opponent_uniform_at(i),
                        Some(uniform),
                        "{id} rider {i}"
                    );
                    #[cfg(feature = "desktop")]
                    names.push(
                        player["playerName"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .ok_or_else(|| format!("{id} missing name {i}"))?
                            .to_owned(),
                    );
                    assigned += 1;
                }
                assert_eq!(
                    playback.story_opponent_uniform_at(playback.drivers().len()),
                    None,
                    "{id}"
                );
            }
        }
    }
    // One authored rider has no recording. It must not create an extra racer.
    assert_eq!((missions, authored, assigned), (111, 323, 322));
    #[cfg(feature = "desktop")]
    crate::host::hud::HudRenderer::check_knockout_names(pack.prepared.as_mut().unwrap(), &names)?;
    Ok(())
}
