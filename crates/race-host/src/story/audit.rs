//! Resolve each chapter/step/difficulty without launching a race or writing progress.
use super::*;
use std::collections::BTreeMap;

pub fn audit(data: &Path, region: Region) -> Result<Value, String> {
    let (mut pack, catalog) = RacePack::discover(data, region, &mut |_| {})?;
    let c = pack.prepared.as_mut().ok_or("missing pack")?;
    let base = root(c);
    let chapters = document(c, &format!("{base}/scenario.bml"))?;
    let mut all = Vec::new();

    let mut checks = admission::Checks::default();
    let mut step_count = 0;
    for chapter in rows(&chapters, "Chapter") {
        let ch = required(chapter, "name")?;
        for mut step in checks.chapter(&mut pack, &catalog, ch)? {
            step_count += 1;
            all.append(
                step["admissions"]
                    .as_array_mut()
                    .ok_or("missing story admissions")?,
            );
        }
    }
    let c = pack.prepared.as_mut().ok_or("missing pack")?;
    // Audit includes every installed course, even if all its missions were
    // rejected before reading the track (for example, an oversized grid).
    checks
        .track_checks
        .retain(|track, _| checks.tracks.get(track) == Some(&true));
    for (track, found) in &checks.tracks {
        if *found {
            checks.track_checks.entry(track.clone()).or_insert_with(|| {
                admission::check_track(c, track).unwrap_or_else(|e| json!({"error":e}))
            });
        }
    }
    let mut balloons = BTreeMap::new();
    let equipment = crate::host::cosmetics::equipment_catalog(c)?;
    for item in equipment.items(openkart_resources::equipment::catalog::EquipmentSlot::Balloon)? {
        let result = (|| -> Result<Value, String> {
            let name = item
                .internal
                .as_deref()
                .filter(|s| crate::host::cosmetics::decoration_name(s))
                .ok_or("invalid balloon name")?;
            let motion = crate::host::cosmetics::balloon_parameters(|k| item.row.attr(k))?;
            let mut count = 0;
            for root in ["stuff2_", "stuff"] {
                if let Some(f) = c.find_exact(&format!("{root}/balloon/{name}/balloon.1s"))? {
                    let g = openkart_resources::parse_track(&f.bytes)?;
                    openkart_resources::scene_settings(&g)?;
                    count += 1;
                }
            }
            if count != 1 {
                return Err(format!("{count} exact balloon models"));
            }
            Ok(
                json!({"motion":motion,"effect":item.row.attr("effect"),"prob":item.row.attr("prob")}),
            )
        })();
        balloons.insert(item.id,result.unwrap_or_else(|e|json!({"error":e,"motion":crate::host::cosmetics::balloon_parameters(|k|item.row.attr(k)).ok(),"effect":item.row.attr("effect"),"prob":item.row.attr("prob")})));
    }

    Ok(
        json!({"chapters":rows(&chapters,"Chapter").count(),"steps":step_count,
        "tracks":checks.tracks,"track_checks":checks.track_checks,"balloons":balloons,
        "item_models":checks.models,"missions":all}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(test)]
    fn absolute_data_roots(data_root: &Path) -> Result<Vec<String>, String> {
        let absolute = if data_root.is_absolute() {
            data_root.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|error| error.to_string())?
                .join(data_root)
        };
        let mut roots = vec![absolute.to_string_lossy().replace('\\', "/")];
        if let Ok(canonical) = absolute.canonicalize() {
            roots.push(canonical.to_string_lossy().replace('\\', "/"));
        }
        roots.sort();
        roots.dedup();
        Ok(roots)
    }

    #[cfg(test)]
    fn redact_diagnostic(error: &str, absolute_roots: &[String]) -> String {
        let mut redacted = error.replace('\\', "/");
        for root in absolute_roots {
            let root = root.trim_end_matches('/');
            if root.is_empty() {
                continue;
            }
            let mut from = 0;
            while let Some(offset) = redacted[from..].find(root) {
                let start = from + offset;
                let end = start + root.len();
                let boundary = redacted[end..]
                    .chars()
                    .next()
                    .is_none_or(|ch| matches!(ch, '/' | ':' | ' ' | '\t' | '"' | '\''));
                if boundary {
                    redacted.replace_range(start..end, "<Data>");
                    from = start + "<Data>".len();
                } else {
                    from = end;
                }
                if from >= redacted.len() {
                    break;
                }
            }
        }
        redacted
    }

    #[cfg(test)]
    fn redact_result<T: Clone>(result: &Result<T, String>, roots: &[String]) -> Result<T, String> {
        result
            .as_ref()
            .cloned()
            .map_err(|error| redact_diagnostic(error, roots))
    }

    use crate::{AssetKind, Catalog, EquipmentItem};

    fn model(
        c: &mut Client<'_>,
        catalog: &Catalog,
        kind: AssetKind,
        id: u16,
    ) -> Result<String, String> {
        let name = catalog
            .resolve_item(kind, &EquipmentItem::Id(id))
            .map_err(|e| e.split("; examples from").next().unwrap().to_owned())?;
        let (path, bytes) = match kind {
            AssetKind::Kart => c.read_kart(&name)?,
            AssetKind::Character => c.read_character(&name)?,
            AssetKind::Track => unreachable!(),
        };
        openkart_resources::parse_model(&bytes, "model").map_err(|e| format!("{path}: {e}"))?;
        // Shared karts keep their logical path for equipment lookups. Verify the
        // bytes against the provider independently of the returned path.
        let provider = match (kind, id) {
            (AssetKind::Kart, 740) => {
                assert_eq!(name, "kart/250gtBlack1");
                assert_eq!(path, format!("{name}/model.1s"));
                assert_eq!(
                    c.shared_model_folder(&name)?.as_deref(),
                    Some("kart/250gtN")
                );
                "kart/250gtN/model.1s"
            }
            (AssetKind::Kart, _) => {
                assert_eq!(path, format!("{name}/model.1s"));
                &path
            }
            (AssetKind::Character, 84) => {
                assert_eq!(name, "invisible");
                assert_eq!(path, "character_/bazzi/model.1s");
                &path
            }
            (AssetKind::Character, _) => {
                if id == 1 {
                    assert_eq!(name, "bazzi");
                }
                assert_eq!(path, format!("character_/{name}/model.1s"));
                &path
            }
            (AssetKind::Track, _) => unreachable!(),
        };
        let file = c
            .find_exact(provider)?
            .ok_or_else(|| format!("missing {provider}"))?;
        assert!(
            bytes == file.bytes,
            "{name}: wrong model provider {provider}"
        );
        Ok(path)
    }

    #[test]
    fn crazy_course_selection_is_pack_and_folder_specific() {
        assert_eq!(
            track_asset("factory_I04_crz", true),
            "factory_I04:track_crz"
        );
        assert_eq!(track_asset("factory_I04_crz", false), "factory_I04_crz");
        assert_eq!(track_asset("factory_I04", true), "factory_I04");
        assert_eq!(track_asset("forest_I07_crz", true), "forest_I07_crz");
        assert_eq!(
            track_asset("factory_I04_rvs", true),
            "factory_I04:track_rvs"
        );
    }

    #[test]
    #[ignore = "requires the P2626 CN client pack"]
    fn story_p2626_crazy_courses() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let mut c = Client::open_with_region(Path::new(&data), Region::Cn)?;
        assert!(c.is_p2626());
        for (base, regular, crazy) in [
            ("factory_I04", 51, 66),
            ("world_I03", 41, 75),
            ("gold_I03", 37, 66),
            ("ice_I03", 41, 52),
        ] {
            let route = track_asset(&format!("{base}_crz"), c.is_p2626());
            let normal = c.read_track(base)?;
            let variant = c.read_track(&route)?;
            assert_eq!(normal.path, format!("track_/{base}/track.1s"));
            assert_eq!(variant.path, format!("track_/{base}/track_crz.1s"));
            let cubes = |bytes: &[u8]| {
                openkart_resources::track_admission::story_cubes(&openkart_resources::parse_track(
                    bytes,
                )?)
            };
            let normal = cubes(&normal.bytes)?;
            let variant = cubes(&variant.bytes)?;
            assert_eq!((normal.len(), variant.len()), (regular, crazy), "{base}");
            assert!(variant.iter().all(|p| !normal.contains(p)), "{base}");
        }
        Ok(())
    }

    #[cfg(feature = "desktop")]
    #[test]
    #[ignore = "requires the P2626 CN client pack"]
    fn story_p2626_invisible_driver_assembly() -> Result<(), String> {
        use crate::{Race, RaceEquipmentSelection, RaceOptions};
        use openkart_race_engine::{resources::ResourceAsset, HeadlessRaceHost};

        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let mut snapshots = Vec::new();
        for (id, name) in [(1, "bazzi"), (84, "invisible")] {
            let (pack, catalog) = RacePack::discover(Path::new(&data), Region::Cn, &mut |_| {})?;
            let actor = catalog.resolve_item(AssetKind::Character, &EquipmentItem::Id(id))?;
            assert_eq!(actor, name);
            let kart = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(873))?;
            let race = Race::load_from_pack(
                pack.for_story_sweep(),
                "transFormer_I01",
                &kart,
                &actor,
                RaceOptions::new(2),
                Some(RaceEquipmentSelection {
                    character_id: Some(EquipmentItem::Id(id)),
                    ..Default::default()
                }),
                None,
                &mut |_| {},
            )?;
            assert_eq!(race.loadout.rider.character, Some(id));
            let v = race.legacy()?.visuals.as_ref().ok_or("missing visuals")?;
            assert_eq!(v.character_root, "character_/bazzi");
            let mut client = Client::open_with_region(Path::new(&data), Region::Cn)?;
            let boot = race.bootstrap(
                &mut HeadlessRaceHost::new(),
                &mut client,
                v,
                0,
                true,
                None,
                &mut [],
            )?;
            let mut options = v.driver_options(&boot.driver_options);
            let (clips, motions, award, _) = openkart_race_hud::character_motion::bind_character(
                &v.character_root,
                options.character_animation_type,
                |path| {
                    client
                        .find(path)?
                        .map(|bytes| {
                            ResourceAsset::new("characterAnimation", &bytes)
                                .map_err(|e| e.to_string())
                        })
                        .transpose()
                },
            )?;
            options.award_motions = award;
            let asset = |a: &crate::VisualAsset| {
                ResourceAsset::from_shared_graph(a.graph.clone(), a.len).map_err(|e| e.to_string())
            };
            let mut snapshot = openkart_race_engine::driver_assembly_snapshot(
                &asset(&v.kart)?,
                &asset(&v.character)?,
                &clips.iter().collect::<Vec<_>>(),
                &motions,
                &options,
                None,
                None,
            )
            .map_err(|e| e.to_string())?;
            assert_eq!(snapshot["riderMountVisible"], true);
            assert_eq!(snapshot["riderRootVisible"].take(), id == 1);
            assert_eq!(snapshot["models"][1]["nodes"].as_array().unwrap().len(), 16);
            snapshots.push(snapshot);
        }
        assert_eq!(snapshots[0], snapshots[1]);
        Ok(())
    }

    fn id(node: &Value, key: &str) -> Result<u16, String> {
        required(node, key)?
            .parse()
            .ok()
            .filter(|n| *n != 0)
            .ok_or_else(|| format!("invalid {key}"))
    }

    // Inspect the authored roster before any capacity check. A model can be shared,
    // but each occurrence still occupies its own slot, including identical pairs.
    #[test]
    #[ignore = "requires the P2626 CN client pack"]
    fn story_p2626_item_resources() -> Result<(), String> {
        let data = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let roots = absolute_data_roots(Path::new(&data))?;
        let absolute_data = Path::new(roots.first().ok_or("missing absolute data root")?);
        let (mut pack, catalog) = RacePack::discover(absolute_data, Region::Cn, &mut |_| {})?;
        let c = pack.prepared.as_mut().ok_or("missing pack")?;
        assert!(c.is_p2626());
        let base = format!("{}/chapter_item", root(c));
        let steps = document(c, &format!("{base}/scenarioSteps.bml"))?;
        let mut keys = std::collections::BTreeSet::new();
        let mut models = std::collections::HashMap::new();
        let mut fixed_karts = 0;
        let mut variants = 0;
        for step in rows(&steps, "Step") {
            let number = required(step, "id")?
                .parse::<u16>()
                .map_err(|_| "invalid step")?;
            assert!((1..=30).contains(&number));
            assert_eq!(required(step, "type")?, "34");
            let stage = token(required(step, "readyStage")?)?;
            assert_eq!(stage, format!("1-{number}"));
            let doc = document(c, &format!("{base}/{stage}/aiKart.bml"))?;
            let mode = mission_mode(&doc)?;
            assert_eq!(mode["name"], "AiKart");
            assert_eq!(required(mode, "gameType")?, "item");
            let levels = rows(mode, "LevelContent").collect::<Vec<_>>();
            assert_eq!(levels.len(), 1);
            let level = levels[0];
            assert_eq!(required(level, "level")?, "0");
            let key = format!("chapter_item:{number}:0");
            assert!(keys.insert(key.clone()));
            let track = token(required(mode, "track")?)?;
            let laps = id(mode, "laps")?;
            let difficulty = id(level, "aiItemLevel")?;
            assert_eq!(required(mode, "isFixedChar")?, "true");
            let player = id(mode, "fixedCharId")?;
            let kart = (attr(mode, "isFixedKart") == Some("true"))
                .then(|| id(mode, "fixedKartId"))
                .transpose()?;
            let npc = rows(level, "AiKart")
                .map(|r| Ok((id(r, "kartId")?, id(r, "characterId")?)))
                .collect::<Result<Vec<_>, String>>()?;
            assert_eq!(npc.len(), 8);
            let mut inspect = |kind, item| {
                models
                    .entry((kind, item))
                    .or_insert_with(|| model(c, &catalog, kind, item))
                    .clone()
            };
            let mut seats = Vec::new();
            fixed_karts += usize::from(kart.is_some());
            let roster =
                std::iter::once((kart, player)).chain(npc.iter().map(|&(k, d)| (Some(k), d)));
            for (vehicle, driver) in roster.clone() {
                let vehicle_model = vehicle.map(|k| inspect(AssetKind::Kart, k));
                let character_model = inspect(AssetKind::Character, driver);
                seats.push(json!({
                    "kart": vehicle, "character": driver,
                    "kart_model": vehicle_model.as_ref().map(|result| redact_result(result, &roots)),
                    "character_model": redact_result(&character_model, &roots),
                }));
            }
            if number < 30 {
                assert_eq!(player, 84);
            }
            let source = items::source("AiKart", mode, level).ok_or("missing item mission")?;
            let item_media = items::StoryItems::load(c, source, track).and_then(|items| {
                if items.bank.media.models.contains_key("cube") {
                    Ok(())
                } else {
                    Err("missing cube model".to_owned())
                }
            });
            let route = track_asset(track, c.is_p2626());
            let check = admission::check_track(c, &route);
            let resource = json!({
                "key": key, "track": track, "laps": laps, "ai": difficulty,
                "seats": seats,
                "route": redact_result(&check, &roots),
                "items": redact_result(&item_media, &roots),
            });
            let encoded = resource.to_string();
            let decoded: Value = serde_json::from_str(&encoded).map_err(|e| e.to_string())?;
            let output = decoded["seats"].as_array().ok_or("missing seats")?;
            assert_eq!(output.len(), 1 + npc.len());
            for (seat, (vehicle, driver)) in output.iter().zip(roster) {
                assert_eq!(seat["kart"], json!(vehicle));
                assert_eq!(seat["character"], driver);
                for (kind, item) in [("kart_model", vehicle), ("character_model", Some(driver))] {
                    let model = &seat[kind];
                    if item.is_none() {
                        assert!(model.is_null());
                    } else {
                        assert!(
                            model["Ok"]
                                .as_str()
                                .is_some_and(|path| path.ends_with("/model.1s")),
                            "{key}: {seat}"
                        );
                    }
                }
            }
            let decoded = decoded.to_string().replace('\\', "/");
            for root in &roots {
                let root = root.trim_end_matches('/');
                assert!(
                    !decoded.contains(root),
                    "RESOURCE leaked absolute root {root} for {key}: {decoded}"
                );
            }
            println!("RESOURCE {encoded}");
            item_media?;
            let geometry = check?;
            if let Some(base) = track.strip_suffix("_crz") {
                variants += 1;
                assert_eq!(route, format!("{base}:track_crz"));
                let expected = match number {
                    9 => ("factory_I04", 66),
                    11 => ("world_I03", 75),
                    15 => ("gold_I03", 66),
                    17 => ("ice_I03", 52),
                    _ => panic!("unexpected crazy course {key}"),
                };
                assert_eq!((base, geometry["cubes"].as_u64().unwrap()), expected);
                assert_eq!(
                    geometry["blocks"],
                    json!(["crazy course race mechanics are unsupported"])
                );
            } else {
                assert_eq!(geometry["blocks"], json!([]));
            }
            assert!(geometry["cubes"].as_u64().unwrap() > 0);
            let expected = match number {
                6 => Some(("god_I01", 38)),
                8 => Some(("camelot_I02", 39)),
                20 => Some(("forest_I07:track_rvs", 37)),
                23 => Some(("village_I13:track_rvs", 40)),
                26 => Some(("camelot_I01", 30)),
                _ => None,
            };
            if let Some((id, cubes)) = expected {
                assert_eq!(catalog.resolve(AssetKind::Track, id)?, id);
                assert_eq!(route, id);
                assert_eq!(geometry["cubes"], cubes);
            }
            if number == 30 {
                assert_eq!(
                    (track, laps, kart, player, difficulty),
                    ("transFormer_I01", 2, Some(873), 1, 4)
                );
                assert_eq!(
                    npc,
                    [116, 117, 124, 128, 130, 134, 137, 144].map(|d| (946, d))
                );
                assert_eq!(geometry["cubes"], 61);
            }
        }
        assert_eq!(keys.len(), 30);
        assert_eq!((fixed_karts, variants), (8, 4));
        let count = |kind| models.keys().filter(|(k, _)| *k == kind).count();
        assert_eq!(count(AssetKind::Kart), 70);
        assert_eq!(count(AssetKind::Character), 84);
        let wrong = c.read_track("forest_I07:track_nonexistent").err();
        assert_eq!(
            wrong.as_deref(),
            Some("Missing authored track variant forest_I07:track_nonexistent")
        );
        let (_, bytes) =
            c.read_kart(&catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(873))?)?;
        assert!(openkart_resources::parse_model(&bytes[..bytes.len() / 2], "model").is_err());
        let capacity = admission::fleet_size(8).unwrap_err();
        for key in keys {
            assert_eq!(pack.story_mission(&key).err(), Some(capacity.clone()));
        }
        assert_eq!(
            pack.story_mission("chapter_item:30:1").err().as_deref(),
            Some("story level missing")
        );
        Ok(())
    }

    #[test]
    fn resource_output_redacts_data_roots_and_keeps_diagnostics() {
        for data_root in [Path::new("."), Path::new("Data"), Path::new("Data/")] {
            let roots = absolute_data_roots(data_root).unwrap();
            let absolute = &roots[0];
            let windows_path = absolute.replace('/', "\\");
            let diagnostic =
                format!("missing track asset \"{windows_path}\\track\\pirate_R02\\course.1s\"");
            let resource = json!({
                "key": "chapter_item:7:0",
                "track": "pirate_R02",
                "route": redact_diagnostic(&diagnostic, &roots),
            });
            let encoded = resource.to_string();
            let decoded: Value = serde_json::from_str(&encoded).unwrap();
            let route = decoded["route"].as_str().unwrap();
            assert!(!route.contains(absolute), "absolute root leaked: {route}");
            assert!(
                !route.contains(&windows_path),
                "Windows root leaked: {route}"
            );
            assert!(route.contains("missing track asset"));
            assert!(route.contains("pirate_R02"));
            assert!(route.contains("course.1s"));
            assert_eq!(decoded["key"], "chapter_item:7:0");
        }
    }
}
