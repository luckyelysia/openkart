use super::*;

pub(super) fn story_npc_schedule_loads_all_item_missions() -> Result<(), String> {
    for (version, total, enabled, white_count, dark_count) in [
        (872, 39, 32, 20, 9),
        (1141, 47, 40, 26, 11),
        (1243, 48, 41, 27, 11),
        (1616, 64, 57, 43, 11),
        (3563, 91, 80, 55, 4),
    ] {
        let path = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        let missions = item_level_evidence(pack.prepared.as_mut().unwrap())?;
        assert_eq!(missions.len(), total);
        let mut active = 0;
        let mut white = 0;
        let mut misspelled = 0;
        let mut dark = 0;
        for row in missions {
            let id = row.mission;
            let mut items = pack
                .story_mission(&id)
                .map_err(|e| format!("P{version} {id}: {e}"))?
                .items
                .unwrap();
            if matches!(version, 1141 | 1243 | 1616) {
                let tokens = row.items.split(';').filter(|key| !key.is_empty());
                misspelled += usize::from(tokens.clone().any(|key| key == "Shild"));
                let pool: Vec<_> = tokens
                    .filter(|&key| key != "Shild")
                    .map(canonical)
                    .collect();
                assert_eq!(items.bank.rules.draws.tiers[0], pool, "P{version} {id}");
            }
            let ai = items
                .game
                .story_ai
                .unwrap_or_else(|| panic!("P{version} {id}"));
            active += usize::from(ai.items().next().is_some());
            let expected =
                (row.ai_level > 0 && row.free).then_some(match (version, row.ai_level > 2) {
                    (3563, false) => Item::Cloud2,
                    (3563, true) => Item::DarkCloud2,
                    (_, false) => Item::Cloud,
                    (_, true) => Item::DarkCloud,
                });
            assert_eq!(
                ai.items().find(|item| item.cloud()),
                expected,
                "P{version} {id}"
            );
            if version != 3563 {
                assert!(
                    !items.bank.media.models.contains_key("cloud2"),
                    "P{version} {id}"
                );
            }
            if let Some(expected) = expected {
                if row.ai_level > 2 {
                    dark += 1;
                } else {
                    white += 1;
                }
                // A trailing player and seed 19 select the first free-pool entry.
                let rules = &mut items.bank.rules;
                rules.cubes.fill([1e6; 3]);
                let cars: Vec<_> = (0..rules.karts.len())
                    .map(|i| racer(i as u8, 100. * i as f64))
                    .collect();
                items.game.rng = 19;
                for now in [8, 3008, 3016] {
                    items.game.tick(
                        rules,
                        &cars,
                        now,
                        u64::from(now / 16),
                        0,
                        fixed_destination,
                    )?;
                    if now <= 3008 {
                        assert!(items.game.casts.is_empty(), "P{version} {id}");
                        assert_eq!(items.game.rng, 19, "P{version} {id}");
                    }
                }
                assert!(
                    items.game.events.iter().any(|event| event.owner != 0
                        && event.item == expected
                        && event.outcome == Outcome::Cast),
                    "P{version} {id}"
                );
            }
            items.reset();
            assert_eq!(items.game.story_ai, Some(ai), "P{version} {id}");
        }
        assert_eq!(
            misspelled,
            match version {
                1141 => 4,
                1243 | 1616 => 5,
                _ => 0,
            }
        );
        assert_eq!(active, enabled, "P{version}");
        assert_eq!((white, dark), (white_count, dark_count), "P{version}");
    }
    Ok(())
}

struct ItemLevelEvidence {
    mission: String,
    difficulty: String,
    ai_level: u32,
    free: bool,
    items: String,
}

const STORY_AI_SELECTION: [(Item, &str); 10] = [
    (Item::Cloud2, ""),
    (Item::Ufo, "Ufo"),
    (Item::Devil, "Devil"),
    (Item::WaterFly, "WaterFly"),
    (Item::Rocket, "Rocket"),
    (Item::Banana, "Banana"),
    (Item::WaterBomb, "WaterBomb"),
    (Item::Shield, "Shield"),
    (Item::Mine, ""),
    (Item::Booster, "Booster"),
];

fn expected_story_ai_pool(row: &ItemLevelEvidence) -> Vec<Item> {
    if row.ai_level == 0 {
        return Vec::new();
    }
    STORY_AI_SELECTION
        .iter()
        .filter_map(|&(item, key)| {
            let included =
                row.free || (!key.is_empty() && row.items.split(';').any(|name| name == key));
            included.then(|| {
                if row.free && row.ai_level > 2 && item == Item::Cloud2 {
                    Item::DarkCloud2
                } else {
                    item
                }
            })
        })
        .collect()
}

fn assert_no_unnatural_cloud_outputs(bonuses: &BTreeMap<u16, Bonus>, label: &str) -> usize {
    let mut checked = 0usize;
    for (&kart, bonus) in bonuses {
        for (source, (target, chance)) in &bonus.transforms {
            checked += 1;
            assert!(
                !matches!(target.as_str(), "cloud" | "rainbowCloud" | "rainbowCloud2"),
                "unexpected natural {label} conversion for kart {kart}: \
                 {source} -> {target} ({chance})"
            );
        }
        for (kind, table) in [("fired", &bonus.fired), ("firing", &bonus.firing)] {
            for (source, (target, _)) in table {
                checked += 1;
                assert!(
                    !matches!(target.as_str(), "cloud" | "rainbowCloud" | "rainbowCloud2"),
                    "unexpected natural {label} {kind} reward for kart {kart}: \
                     {source} -> {target}"
                );
            }
        }
    }
    checked
}

fn item_level_evidence(c: &mut Client<'_>) -> Result<Vec<ItemLevelEvidence>, String> {
    let base = crate::story::root(c);
    let chapters = document(c, &format!("{base}/scenario.bml"))?;
    let mut levels = Vec::new();
    for chapter in rows(&chapters, "Chapter") {
        let ch = token(required(chapter, "name")?)?;
        let steps = document(c, &format!("{base}/{ch}/scenarioSteps.bml"))?;
        for step in rows(&steps, "Step").filter(|s| matches!(attr(s, "type"), Some("34" | "35"))) {
            let stage = token(required(step, "readyStage")?)?;
            let doc = document(c, &format!("{base}/{ch}/{stage}/aiKart.bml"))?;
            let id = required(step, "id")?;
            for mode in rows(&doc, "AiKart") {
                for level in rows(mode, "LevelContent") {
                    let get = |key: &str| attr(level, key).or_else(|| attr(mode, key));
                    if get("gameType") != Some("item") {
                        continue;
                    }
                    let difficulty = required(level, "level")?.to_owned();
                    let mission = format!("{ch}:{id}:{difficulty}");
                    let ai_level = get("aiItemLevel")
                        .unwrap_or("0")
                        .parse::<u32>()
                        .map_err(|_| format!("invalid aiItemLevel for {mission}"))?;
                    let free = get("isAiItemFree")
                        .unwrap_or("true")
                        .parse::<bool>()
                        .map_err(|_| format!("invalid isAiItemFree for {mission}"))?;
                    levels.push(ItemLevelEvidence {
                        mission,
                        difficulty,
                        ai_level,
                        free,
                        items: get("item").unwrap_or_default().to_owned(),
                    });
                }
            }
        }
    }
    Ok(levels)
}

fn natural_grid_pickup(
    client: &mut Client<'_>,
    kart: u16,
    teams: bool,
    target: Item,
) -> Result<(ItemState, [Racer; 3], RaceItems), String> {
    let mut cars = field();
    cars[0].distance = 100.;
    let bank = RaceItems::field_for_kart(
        client,
        "village_R01",
        kart,
        3,
        &[cars[0].pos],
        teams,
        Purpose::Grid,
    )?;
    let mut found = None;
    for seed in 0..10_000 {
        let mut state = ItemState::new(3, bank.rules.cubes.len(), seed);
        state.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        if state.cars[0].slot == Some(target) {
            found = Some(state);
            break;
        }
    }
    let state = found
        .ok_or_else(|| format!("no natural {target:?} pickup for kart {kart}, teams={teams}"))?;
    Ok((state, cars, bank))
}

pub(super) fn p3563_story_item_evidence_matches_catalog() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let levels = item_level_evidence(&mut client)?;
    assert_eq!(levels.len(), 91);
    let missions: BTreeSet<_> = levels.iter().map(|row| row.mission.as_str()).collect();
    assert_eq!(missions.len(), 91);
    assert_eq!(levels.iter().filter(|row| row.ai_level == 0).count(), 11);
    for row in &levels {
        assert_eq!(row.difficulty, "0", "{}", row.mission);
        for token in row.items.split(';').filter(|s| !s.is_empty()) {
            let name = canonical(token);
            assert!(
                !Item::parse(&name).is_some_and(|item| item.cloud()),
                "P3563 {} player list contains cloud {token}",
                row.mission
            );
        }
    }
    let mut free_levels = [0usize; 5];
    let mut free_count = 0;
    let mut dark = BTreeSet::new();
    for row in &levels {
        if row.free && row.ai_level > 0 {
            assert!(row.ai_level <= 4, "{}", row.mission);
            free_levels[row.ai_level as usize] += 1;
            free_count += 1;
            if row.ai_level > 2 {
                dark.insert(row.mission.clone());
            }
        }
    }
    assert_eq!(free_count, 59);
    assert_eq!(free_levels, [0, 41, 14, 1, 3]);
    assert_eq!(
        dark,
        BTreeSet::from([
            "extra1:19:0".to_owned(),
            "extra1:20:0".to_owned(),
            "mecha_2:9:0".to_owned(),
            "mecha_3:9:0".to_owned(),
        ])
    );
    for row in levels.iter().filter(|row| dark.contains(&row.mission)) {
        let expected_level = if row.mission == "extra1:19:0" { 3 } else { 4 };
        assert_eq!(row.ai_level, expected_level, "{}", row.mission);
        assert_eq!(row.difficulty, "0", "{}", row.mission);
    }

    let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let mut cloud_casts = 0;
    let mut active = 0;
    let mut restricted_active = 0;
    for row in &levels {
        assert!(row.ai_level <= 4, "{}", row.mission);
        let mut items = pack
            .story_mission(&row.mission)
            .map_err(|e| format!("P3563 {}: {e}", row.mission))?
            .items
            .unwrap();
        assert!(
            !items
                .bank
                .pool()
                .iter()
                .any(|name| Item::parse(name).is_some_and(|item| item.cloud())),
            "P3563 {} loaded player pool contains cloud",
            row.mission
        );
        let ai = items.game.story_ai.unwrap();
        let expected = expected_story_ai_pool(row);
        let actual: Vec<_> = ai.items().collect();
        assert_eq!(actual, expected, "{}", row.mission);
        let cloud = actual.iter().copied().find(|item| item.cloud());
        if row.ai_level == 0 {
            assert!(actual.is_empty(), "{}", row.mission);
            assert!(cloud.is_none(), "{}", row.mission);
        } else {
            assert!(!actual.is_empty(), "{}", row.mission);
            active += 1;
            if row.free {
                let expected_cloud = if row.ai_level > 2 { DarkCloud2 } else { Cloud2 };
                assert_eq!(cloud, Some(expected_cloud), "{}", row.mission);
                let rules = &mut items.bank.rules;
                rules.cubes.fill([1e6; 3]);
                let cars: Vec<_> = (0..rules.karts.len())
                    .map(|i| racer(i as u8, 100. * i as f64))
                    .collect();
                items.game.rng = 19;
                for now in [8, 3016] {
                    items.game.tick(
                        rules,
                        &cars,
                        now,
                        u64::from(now / 16),
                        0,
                        fixed_destination,
                    )?;
                }
                assert!(
                    items.game.events.iter().any(|event| event.owner != 0
                        && event.item == expected_cloud
                        && event.outcome == Outcome::Cast),
                    "{}",
                    row.mission
                );
                cloud_casts += 1;
            } else {
                restricted_active += 1;
                assert!(cloud.is_none(), "restricted {} exposes cloud", row.mission);
            }
        }
        items.reset();
        assert_eq!(items.game.story_ai, Some(ai), "{}", row.mission);
    }
    assert_eq!(active, 80);
    assert_eq!(restricted_active, 21);
    assert_eq!(cloud_casts, 59);
    Ok(())
}

pub(super) fn p3563_grid_cloud_sources_cover_natural_states() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for table in ["indi2", "team2"] {
        let draws = draw::read(&mut client, table)?;
        let mut clouds = BTreeSet::new();
        for (tier, pool) in draws.tiers.iter().enumerate() {
            for name in pool {
                if let Some(item) = Item::parse(name) {
                    if item.cloud() {
                        assert_eq!(item, Cloud2, "{table} tier {tier}");
                        assert_eq!(tier, 0, "{table} {item:?}");
                        clouds.insert(item.name());
                    }
                }
            }
        }
        assert_eq!(clouds, BTreeSet::from(["cloud2"]), "{table}");
        assert_eq!(
            draws.tiers[0]
                .iter()
                .filter(|name| name.as_str() == "cloud2")
                .count(),
            20,
            "{table}"
        );
    }
    let gear = bank(&mut client)?;
    assert_eq!(
        gear.rules
            .bonuses
            .get(&972)
            .map(|bonus| bonus.convert("cloud2", 99)),
        Some("darkCloud".to_owned())
    );
    assert_eq!(
        gear.rules
            .bonuses
            .get(&1263)
            .map(|bonus| bonus.convert("cloud2", 99)),
        Some("darkCloud".to_owned())
    );
    assert_eq!(
        gear.rules
            .bonuses
            .get(&28)
            .map(|bonus| bonus.convert("cloud2", 99)),
        Some("darkCloud2".to_owned())
    );
    assert_eq!(
        gear.rules
            .bonuses
            .get(&1465)
            .map(|bonus| bonus.convert("cloud2", 99)),
        Some("darkCloud2".to_owned())
    );
    let baseline_kart = gear
        .rules
        .bonuses
        .iter()
        .find_map(|(&id, bonus)| (bonus.convert("cloud2", 99) == "cloud2").then_some(id))
        .ok_or("no kart keeps cloud2 unchanged")?;
    // Both Grid modes use separate reward scopes, and only Grid loads the
    // stock opening catalog. Check every one of the 47 opening catalogs with
    // all stock kart ids so the check is not vacuous.
    let stock_ids: Vec<u16> = (0..=1639).collect();
    let mut opening_catalogs = 0usize;
    let mut opening_items = 0usize;
    let mut cloud2_openings = 0usize;
    for (label, game_type, teams) in [
        ("individual", "ItemIndi", false),
        ("team", "ItemTeam", true),
    ] {
        let grid = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1; 3],
            &[[0.; 3]],
            teams,
            Purpose::Grid,
        )?;
        let checked = assert_no_unnatural_cloud_outputs(&grid.rules.bonuses, label);
        assert!(checked > 0, "{label} Grid rewards are empty");
        let tables = ItemTables::load(&mut client, "village_R01", game_type, Some(&stock_ids))?;
        let checked = assert_no_unnatural_cloud_outputs(&tables.bonuses, label);
        assert!(checked > 0, "{label} Grid tables rewards are empty");
        let mut catalogs = 0usize;
        for (kart, bonus) in &tables.bonuses {
            if bonus.opening.is_empty() {
                continue;
            }
            catalogs += 1;
            for item in &bonus.opening {
                opening_items += 1;
                assert!(
                    !matches!(item, Cloud | RainbowCloud | RainbowCloud2),
                    "unexpected {label} opening item for kart {kart}: {item:?}"
                );
                if *item == Cloud2 {
                    cloud2_openings += 1;
                }
            }
        }
        assert_eq!(catalogs, 47, "{label} opening catalog count");
        opening_catalogs += catalogs;
    }
    assert_eq!(opening_catalogs, 94);
    assert!(opening_items > 0);
    assert!(
        cloud2_openings > 0,
        "opening catalog must contain Cloud2 so the check is not vacuous"
    );
    for (kart, teams, expected) in [
        (baseline_kart, false, Cloud2),
        (baseline_kart, true, Cloud2),
        (972, false, DarkCloud),
        (1263, true, DarkCloud),
        (28, false, DarkCloud2),
        (1465, true, DarkCloud2),
    ] {
        let (mut state, cars, bank) = natural_grid_pickup(&mut client, kart, teams, expected)?;
        assert_eq!(state.cars[0].slot, Some(expected), "{kart} {teams}");
        let def = &bank.rules.defs[expected.name()];
        assert_eq!(def.use_ms, 666, "{expected:?}");
        assert_eq!(def.life("disappear"), 666, "{expected:?}");
        assert_eq!(
            def.life("set"),
            if expected.cloud_profile().is_some() {
                10_000
            } else {
                30_000
            },
            "{expected:?}"
        );
        let mut cars = cars;
        cars[0].pressed = true;
        state.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
        assert_eq!(state.cars[0].slot, None, "{expected:?}");
        assert!(
            state.events.iter().any(|event| event.owner == 0
                && event.item == expected
                && event.outcome == Outcome::Cast),
            "{expected:?}"
        );
        cars[0].pressed = false;
        state.tick(&bank.rules, &cars, 32, 2, 0, fixed_destination)?;
        assert!(
            !state
                .events
                .iter()
                .any(|event| event.owner == 0 && event.item == expected),
            "{expected:?}"
        );
    }
    Ok(())
}
pub(super) fn all_item_stages() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let (missions, pool) = scenario_pool(&mut client)?;
    let levels = missions.len();
    let mut bank = bank(&mut client)?;
    assert!(pool.iter().all(|s| bank.pool.contains(s)));
    assert_eq!(pool.len(), 8);
    let direct = [&bank.rules.draws, &draw::read(&mut client, "team2")?]
        .map(|d| d.names().cloned().collect::<BTreeSet<_>>());
    assert_eq!([direct[0].len(), direct[1].len()], [14, 19]);
    assert_eq!(levels, 91);
    let names = reachable(&bank.pool, bank.rules.bonuses.values());
    let supported = direct
        .each_ref()
        .map(|p| reachable(p, bank.rules.bonuses.values()));
    assert_eq!(names.len(), 68, "{names:?}");
    let mut models = BTreeSet::new();
    for path in bank.media.models.values() {
        if models.insert(path.clone()) {
            let bytes = client
                .find_exact(path)?
                .ok_or_else(|| format!("missing {path}"))?
                .bytes;
            ResourceAsset::new("track", &bytes)
                .and_then(|model| model.scene_requirements())
                .map_err(|e| format!("{path}: {e}"))?;
        }
    }
    let sounds = bank.media.sounds.values().collect::<BTreeSet<_>>().len();
    println!(
        "{levels} levels, {} base items, {} reachable, {} models, {sounds} clips",
        pool.len(),
        names.len(),
        models.len()
    );
    let mut report = vec![];
    let mut columns = 0;
    let story_names = reachable(&pool, bank.rules.bonuses.values());
    assert_eq!(story_names.len(), 46);
    for timer in ["timeBomb", "timeSnowBomb", "timeInfectedBomb"] {
        assert!(story_names.contains(timer));
    }
    assert!(story_names.is_subset(&names));
    for name in &names {
        let item = Item::parse(name).unwrap();
        assert!(slot_icon(name) >= 0., "no slot icon for {name}");
        if matches!(
            item,
            Item::HoneyBee
                | Item::TigerRocket
                | Item::LionMaskRocket
                | Item::DinoClawRocket
                | Item::DeliveryRocket
                | Item::PantherRocket
                | Item::Oil
        ) {
            assert!(bank.media.has_screen(name), "missing screen effect {name}");
        }
        let bindings = if bank.rules.defs.contains_key(name) {
            model_columns(&mut client, &bank, name)?
        } else {
            0
        };
        if item == Item::SuperMagnet {
            // One beam and two shield models (active and consumed).
            assert_eq!(bindings, 3);
        }
        columns += bindings;
        let mut game = ItemState::new(3, 1, 42);
        let mut cars = field();
        if item == Item::Emp {
            // A successful pulse requires an ordinary UFO already in flight.
            cars[1].distance = 30.;
            cars[0].pressed = true;
            game.cars[0].slot = Some(Item::Ufo);
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            assert!(game
                .casts
                .iter()
                .any(|c| c.item == Item::Ufo && c.target == 1));
            cars[0].pressed = false;
        }
        // Injection-only state/model probe; natural P3563 cloud and rocket
        // acquisition states are covered by the dedicated tests above.
        game.cars[1].slot = Some(item);
        if matches!(item, Item::Siren | Item::SirenShield) {
            cars[0] = racer(0, -2.);
        }
        for (i, r) in cars.iter().enumerate() {
            bank.media.poses[i] = r.anchor;
        }
        bank.media.last_sound = None;
        let mut stages = BTreeSet::new();
        let mut event_count = 0;
        let mut sounds = vec![];
        let mut outcomes = vec![];
        let mut path = vec![];
        for tick in 0..=800 {
            if item.ground() && !item.barrier() && tick == 64 {
                cars[0] = racer(0, -2.);
                bank.media.poses[0] = cars[0].anchor;
            }
            let now = (tick + u32::from(item == Item::Emp)) * 16;
            cars[1].pressed = tick == 0;
            let actions = game.tick(
                &bank.rules,
                &cars,
                now,
                (now / 16).into(),
                0,
                fixed_destination,
            )?;
            outcomes.extend(game.events.iter().map(|e| e.outcome));
            for a in actions {
                if let Action::Impact(index) = a {
                    assert!(index < game.casts.len(), "{name}");
                }
                event_count += 1;
            }
            for c in &game.casts {
                if let Some(f) = &c.flight {
                    assert!(
                        f.matrix.iter().all(|v| v.is_finite()),
                        "nonfinite flight {name} at {now}"
                    );
                    path.push([f.matrix[12], f.matrix[13], f.matrix[14]]);
                }
            }
            if tick % 3 != 0 {
                continue;
            }
            let view = game.presentation();
            let wire = serde_json::to_vec(&view).unwrap();
            let incoming: ItemView = serde_json::from_slice(&wire).unwrap();
            assert!(incoming.validate(3, now / 16 + 1, 1));
            assert_eq!(incoming, view);
            bank.media.accept_view(incoming.clone(), now);
            sounds.append(&mut bank.media.cues);
            bank.media.accept_view(incoming, now);
            assert!(
                bank.media.cues.is_empty(),
                "repeated snapshot replayed {name} cue"
            );
            for key in bank.media.models.keys().filter(|k| k.starts_with(name)) {
                if let Some((m, _)) = bank.media.placement(key, 0, now) {
                    assert!(m.iter().all(|v| v.is_finite()), "nonfinite transform {key}");
                    stages.insert(key.clone());
                }
            }
            if game.casts.is_empty() {
                break;
            }
        }
        println!("{name} {outcomes:?} actions={event_count} {stages:?} {sounds:?}");
        assert!(outcomes.contains(&Outcome::Cast), "{name} was not cast");
        if !matches!(item, Item::Booster | Item::AnimalBooster) {
            assert!(!stages.is_empty(), "no visible stage for {name}");
        }
        match item {
            Item::Booster | Item::AnimalBooster | Item::Magnet | Item::SuperMagnet => {
                assert!(event_count > 0)
            }
            Item::Shield
            | Item::Angel
            | Item::SuperShield
            | Item::GoldShield
            | Item::ProtectShield
            | Item::DarkCloud
            | Item::Cloud
            | Item::RainbowCloud
            | Item::Cloud2
            | Item::DarkCloud2 => (),
            _ => assert!(outcomes.contains(&Outcome::Hit), "no impact for {name}"),
        }
        if matches!(item, Item::WaterFly | Item::Rocket | Item::WaterBomb) {
            assert!(path.windows(2).any(|p| p[0] != p[1]));
            assert!(stages.contains(name) && stages.contains(&format!("{name}-hit")));
            if item == Item::WaterBomb {
                assert!(stages.contains("waterBomb-set"));
                assert_eq!(outcomes.iter().filter(|&&x| x == Outcome::Hit).count(), 2);
            } else {
                assert_eq!(sounds.iter().filter(|s| s.ends_with("-warn")).count(), 1);
                assert!(sounds.iter().any(|s| s.contains("-hit")));
            }
        }
        if matches!(item, Item::BlockRocket | Item::LockdownRocket) {
            assert_eq!(outcomes, [Outcome::Cast, Outcome::Hit, Outcome::Hit]);
            for phase in ["hit", "sub", "set"] {
                assert!(stages.contains(&format!("{name}-{phase}")));
            }
            for phase in ["countdown", "set", "hit"] {
                assert!(sounds.contains(&format!("{name}-{phase}")));
            }
        }
        if item.ground() {
            assert!(
                stages.contains(&format!("{name}-set")),
                "{name} missing stationary stage"
            );
        }
        report.push(json!({
            "item":name,
            "inStoryClosure":story_names.contains(name),
            "inIndividualClosure":supported[0].contains(name),
            "inTeamClosure":supported[1].contains(name),
            "authoredModelColumns":bindings,
            "visible":stages,
            "soundsAtSlot0":sounds,
            "actions":event_count,
            "outcomes":outcomes
        }));
    }
    assert_eq!(columns, 298, "unexpected number of authored model bindings");
    if let Some(path) = std::env::var_os("OPENKART_ITEM_REPORT") {
        let summary = json!({
            "levels":levels,"missions":missions,"storyPool":pool,"individualPool":direct[0],"teamPool":direct[1],
            "storyReachable":story_names.len(),"individualReachable":supported[0].len(),"teamReachable":supported[1].len(),
            "authoredModelColumns":columns,"models":models.len(),"soundClips":sounds,"items":report
        });
        std::fs::write(path, serde_json::to_vec_pretty(&summary).unwrap())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn unrestricted_conversions_reach_grid_pickups() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let cars = field();
    for (kart, source, chance, expected) in [
        (773, "waterBomb", 19, Item::InfectedBomb),
        (773, "waterBomb", 20, Item::WaterBomb),
        (773, "banana", 99, Item::WaterMine),
        (1030, "banana", 99, Item::Mine),
    ] {
        let slot = if source == "banana" { 2 } else { 1 };
        let bank = RaceItems::field_for_kart(
            &mut client,
            "village_R01",
            kart,
            3,
            &[cars[slot].pos],
            false,
            Purpose::Grid,
        )?;
        let seed = (0..100_000)
            .find(|&seed| {
                let mut rng = seed;
                bank.rules.draws.choose(&mut rng, &cars, &cars[slot]) == (source, chance)
            })
            .ok_or_else(|| format!("missing {source} roll {chance}"))?;
        let mut game = ItemState::new(3, 1, seed);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[slot].slot, Some(expected));
        assert!(bank.rules.defs.contains_key(expected.name()));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ordinary_draws_exclude_display_only_items_and_indirect_rewards() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let opening = (1513..=1639).collect::<Vec<_>>();
    for (team, mode) in [(false, "ItemIndi"), (true, "ItemTeam")] {
        let (pool, draws) = item_tables::field_pool(&mut client, team)?;
        let tables = ItemTables::load(&mut client, "village_R01", mode, Some(&opening))?;
        let needed = reachable(&pool, tables.bonuses.values());
        assert!(needed.contains("timeBomb"));
        assert!(!pool.iter().any(|key| key == "animalBooster"), "{mode}");
        assert!(needed.contains("animalBooster"));
        assert!(tables
            .bonuses
            .values()
            .any(|b| b.opening.contains(&Item::TimeBomb)));
        for name in ["timeBomb", "randomRocket"] {
            assert_eq!(draws.names().any(|key| key == name), team, "{mode} {name}");
        }
        for name in [
            "rollingBomb",
            "rollingCokeBomb",
            "rollingInfectedBomb",
            "drmad",
        ] {
            assert!(slot_icon(name) >= 0.);
            assert_eq!(Item::parse(name), None);
            assert!(!needed.contains(name));
        }
        for name in &needed {
            let item = Item::parse(name).ok_or_else(|| format!("unexpected {mode} item {name}"))?;
            assert_ne!(item.slot_id(), 60);
            assert_ne!(item.recipient_key(), "drrMine");
        }
        for name in ["cloud", "rainbowCloud", "rainbowCloud2", "drrMine"] {
            assert!(!needed.contains(name), "{mode} {name}");
        }
        assert!(pool.iter().any(|key| key == "cloud2"));
    }
    Ok(())
}
