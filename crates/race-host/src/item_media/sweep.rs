//! Discover the union of scenario pools and the closure under both gear
//! tables from the installed pack. Never copy game data into the fixture.
use super::*;
use crate::item_digest::rules_fingerprint;
use crate::item_tables::{canonical, gains, reachable, variant, ItemTables, Rider};
use game::test_fixtures::{check_balloon, field, fixed_destination, racer, test_rules};
use game::Outcome;
use openkart_race_engine::resources::ResourceAsset;
use openkart_rules::race_items::Bonus;

fn scenario_pool(c: &mut Client<'_>) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let mut pool = BTreeSet::new();
    let mut missions = BTreeSet::new();
    let base = crate::story::root(c);
    let chapters = document(c, &format!("{base}/scenario.bml"))?;
    for chapter in rows(&chapters, "Chapter") {
        let ch = token(required(chapter, "name")?)?;
        let steps = document(c, &format!("{base}/{ch}/scenarioSteps.bml"))?;
        for step in rows(&steps, "Step").filter(|s| matches!(attr(s, "type"), Some("34" | "35"))) {
            let stage = token(required(step, "readyStage")?)?;
            let doc = document(c, &format!("{base}/{ch}/{stage}/aiKart.bml"))?;
            for mode in rows(&doc, "AiKart") {
                for level in rows(mode, "LevelContent") {
                    if attr(level, "gameType").or_else(|| attr(mode, "gameType")) != Some("item") {
                        continue;
                    }
                    let id = required(step, "id")?;
                    let difficulty = required(level, "level")?;
                    assert!(missions.insert(format!("{ch}:{id}:{difficulty}")));
                    pool.extend(
                        required(level, "item")?
                            .split(';')
                            .filter(|s| !s.is_empty())
                            .map(canonical),
                    );
                }
            }
        }
    }
    Ok((missions, pool))
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn story_npc_schedule_loads_all_item_missions() -> Result<(), String> {
    for (version, total, enabled) in [(872, 39, 32), (3563, 91, 80)] {
        let path = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        let (missions, _) = scenario_pool(pack.prepared.as_mut().unwrap())?;
        assert_eq!(missions.len(), total);
        let mut active = 0;
        let mut free = 0;
        let mut dark = 0;
        for id in missions {
            let mut items = pack
                .story_mission(&id)
                .map_err(|e| format!("P{version} {id}: {e}"))?
                .items
                .unwrap();
            let ai = items
                .game
                .story_ai
                .unwrap_or_else(|| panic!("P{version} {id}"));
            active += usize::from(ai.items().next().is_some());
            let cloud = ai
                .items()
                .find(|item| matches!(item, Item::Cloud2 | Item::DarkCloud2));
            if let Some(cloud) = cloud {
                let expected = if version == 3563
                    && matches!(
                        id.as_str(),
                        "extra1:19:0" | "extra1:20:0" | "mecha_2:9:0" | "mecha_3:9:0"
                    ) {
                    dark += 1;
                    Item::DarkCloud2
                } else {
                    Item::Cloud2
                };
                assert_eq!(cloud, expected, "P{version} {id}");
                // A trailing player and seed 19 select the first free-pool
                // entry in every pack, including those with only cloud assets.
                free += 1;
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
                        && event.item == expected
                        && event.outcome == Outcome::Cast),
                    "P{version} {id}"
                );
            }
            items.reset();
            assert_eq!(items.game.story_ai, Some(ai), "P{version} {id}");
        }
        assert_eq!(active, enabled, "P{version}");
        assert_eq!(free, if version == 872 { 29 } else { 59 });
        assert_eq!(dark, if version == 872 { 0 } else { 4 });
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

/// Verify the story item catalog against the authored pack tables. P3563 has
/// 91 item rows, no cloud in any player list, and 59 free-pool AI rows
/// (levels 1-4: 41/14/1/3). Only the four level 3/4 rows select DarkCloud2;
/// the rest of the free rows select Cloud2. The NPC casts come from the real
/// StoryAi free-pool draw, not from an injected slot.
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_story_item_evidence_matches_catalog() -> Result<(), String> {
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

/// Real P3563 cloud sources. Grid draws and kart conversions naturally supply
/// Cloud2, DarkCloud and DarkCloud2. Cloud, RainbowCloud and RainbowCloud2
/// have no natural P3563 pick, conversion, reward or AI source; they remain
/// explicitly injection-only in the inventory binding test.
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_grid_cloud_sources_cover_natural_states() -> Result<(), String> {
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

// Validate all three authored references, including optional equipment and
// defense stages that a clean hit cannot reach. A successful launch alone
// cannot prove that its impact or the opponent's attachment is wired.
fn model_columns(c: &mut Client<'_>, bank: &RaceItems, name: &str) -> Result<usize, String> {
    let (root, index) = variant(name);
    let mut count = 0;
    let mut sources: Vec<(&str, usize, &[&str])> = vec![(root, index, &[])];
    if name == "superMagnet" {
        sources.push(("shield", 1, &["Use", "Shield", "Disappear"]));
    }
    if name == "waterbombFly" {
        sources.push(("timeFlyBomb", 0, &["Set", "Affect"]));
    }
    for (root, index, states) in sources {
        let doc = table(c, root)?;
        let mut seen = BTreeMap::new();
        for row in rows(&doc, "state") {
            let state = required(row, "name")?;
            let n = seen.entry(state).or_insert(0usize);
            *n += 1;
            if *n != index + 1 {
                continue;
            }
            if !states.is_empty() && !states.contains(&state) {
                continue;
            }
            for col in ["item", "firing", "fired"] {
                if attr(row, col).is_none_or(str::is_empty) {
                    continue;
                }
                let path = model_path(c, root, row, &[col])
                    .ok_or_else(|| format!("{name} {state} {col} unresolved"))?;
                let phase = definition::phase(name, root, state)
                    .ok_or_else(|| format!("{name} {state} unhandled"))?;
                if !bank.media.visuals.iter().any(|(key, v)| {
                    v.name == name && v.phase == phase && bank.media.models[key] == path
                }) {
                    return Err(format!("{name} {state} {col} missing from scene bank"));
                }
                count += 1;
            }
        }
        for state in states {
            assert!(seen.contains_key(state), "missing {root} {state}");
        }
    }
    Ok(count)
}

fn bank(c: &mut Client<'_>) -> Result<RaceItems, String> {
    let mut bank = RaceItems::field(c, "village_R01", "cotton_9th", 3, &[[1000.; 3]], false)?;
    bank.load_all_gear(c)?;
    bank.rules.karts = vec![u16::MAX; 3];
    bank.media.focus = 0;
    Ok(bank)
}
#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn all_item_stages() -> Result<(), String> {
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
fn snowman_shrinks_through_protection_without_spending_it() -> Result<(), String> {
    use openkart_simulation::race_driver::ItemReaction;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut cars = field();
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        cars[0].balloon = Some((100, 1));
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 1592, 1],
            &[cars[1].pos],
            teams,
            Purpose::Grid,
        )?;
        bank.rules.gear[0].pet_rocket = Some(100);
        // This rank draws a water bomb with a successful conversion in both modes.
        let mut launch = ItemState::new(3, 1, 868);
        launch.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(launch.cars[1].slot, Some(Item::Snowman));
        cars[1].pressed = true;
        launch.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
        cars[1].pressed = false;
        let step = launch.casts[0].impact.div_ceil(16);
        let at = step * 16;
        assert_eq!(launch.casts[0].target, 0);
        for protection in [Some(Item::Shield), Some(Item::Angel), None] {
            if protection == Some(Item::Angel) && !teams {
                continue;
            }
            let mut before = launch.clone();
            before.cars[0].slot = protection;
            cars[0].pressed = protection.is_some();
            before.tick(&bank.rules, &cars, 160, 10, 0, fixed_destination)?;
            cars[0].pressed = false;
            let shield = before.cars[0].shield_until;
            assert_eq!(shield > u64::from(step), protection == Some(Item::Shield));
            if let Some(item) = protection {
                assert!(before
                    .casts
                    .iter()
                    .any(|c| c.item == item && c.target == 0 && c.end > at));
            }
            for (active, stunned) in [(true, false), (false, false), (true, true)] {
                cars[0].active = active;
                let eligible = active && !stunned;
                let mut state = before.clone();
                if stunned {
                    state.cars[0].hit_until = 200;
                }
                let mut replay = state.clone();
                let tick = |s: &mut ItemState| {
                    s.tick(&bank.rules, &cars, at, step.into(), 0, fixed_destination)
                };
                let actions = tick(&mut state)?;
                assert_eq!(actions.len(), tick(&mut replay)?.len());
                assert_eq!(state, replay);
                let event = state
                    .events
                    .iter()
                    .rev()
                    .find(|e| e.item == Item::Snowman)
                    .unwrap();
                let expected = if eligible {
                    Outcome::Hit
                } else {
                    Outcome::Miss
                };
                assert_eq!((event.owner, event.target, event.outcome), (1, 0, expected));
                assert!(!state.history.events.iter().any(|e| e.phase == "guard"));
                assert_eq!(state.cars[0].shield_until, shield);
                if eligible {
                    let [Action::Impact(i)] = actions.as_slice() else {
                        panic!("missing shrink")
                    };
                    let c = &state.casts[*i];
                    assert_eq!((c.phase, c.end - at), ("hit", 2000));
                    let effect = bank.motion.command(c.item, c.phase, at, c.end - at);
                    assert!(matches!(effect, ItemReaction::Shrink { until } if until == c.end));
                } else {
                    assert!(actions.is_empty());
                }
                assert_eq!(state.cars[0].balloon_ready, 0);
                assert_eq!(state.rng, before.rng);
            }
            cars[0].active = true;
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn observer_item_tracks_follow_the_selected_seat_without_replaying_history() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut media = bank(&mut client)?.media;
    media.spectator = true;
    let mut view = ItemView::default();
    let mut event = |seat, item, phase: &str| {
        let serial = view.cues.len() as u64 + 1;
        view.cues.push(game::PhaseEvent {
            serial,
            item: Some(item),
            phase: phase.into(),
            owner: 1,
            target: 2,
            cast: Some(1),
            time: 0,
            anchor: None,
            cloud_ms: None,
        });
        media.focus = seat;
        media.accept_view(view.clone(), 0);
        // Redelivery on the new camera must not emit a previously filtered cue.
        media.focus = (seat + 1) % 3;
        media.accept_view(view.clone(), 0);
        std::mem::take(&mut media.cues)
    };
    assert!(event(0, Item::Rocket, "use").is_empty());
    assert!(event(1, Item::Rocket, "aiming").is_empty());
    assert_eq!(event(1, Item::Rocket, "use"), ["rocket"]);
    assert_eq!(event(2, Item::Rocket, "use"), ["rocket"]);
    assert!(event(2, Item::Rocket, "warn").is_empty());
    assert_eq!(event(2, Item::Rocket, "hit"), ["rocket-hit"]);
    assert!(event(1, Item::WaterFly, "hit").is_empty());
    assert_eq!(event(2, Item::WaterFly, "hit"), ["waterFly-hit:target"]);
    assert!(event(0, Item::WaterFly, "hit").is_empty());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn teams_equipment_and_late_baseline() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let mut cars = field();
    for (p, t) in cars.iter_mut().zip([1, 2, 1]) {
        p.team = Some(t);
    }
    let mut game = ItemState::new(3, 1, 90);
    game.cars[0].slot = Some(Item::Scanning);
    game.cars[1].slot = Some(Item::WaterFly);
    game.cars[2].slot = Some(Item::TigerGhost);
    cars[0].pressed = true;
    cars[2].pressed = true;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[0].pressed = false;
    cars[2].pressed = false;
    game.tick(&bank.rules, &cars, 512, 32, 0, fixed_destination)?;
    let view = game.presentation();
    assert_eq!(view.scanned(0), Some(vec![vec![], vec![4.], vec![]]));
    assert_eq!(view.scanned(2), view.scanned(0));
    assert!(view.scanned(1).is_none());
    assert!(!view.hidden(0, 2) && view.hidden(1, 2));
    let mut media = ItemMedia::default();
    media.view = view.clone();
    for seat in [0, 1, 2] {
        media.focus = seat;
        media.spectator = false;
        assert_eq!(media.hides_vehicle(2), seat == 1);
        media.spectator = true;
        assert!(media.hides_vehicle(2));
        assert!(!media.hides_vehicle(0));
    }
    let ghost = media
        .view
        .active
        .iter()
        .find(|r| r.item == Item::TigerGhost)
        .unwrap();
    let end = ghost.until;
    media.view.now = end - 1;
    assert!(media.hides_vehicle(2));
    media.view.now = end;
    assert!(!media.hides_vehicle(2));
    assert!(view.validate(3, 33, 1));
    assert!(!view.validate(3, 32, 1));
    let mut wire = serde_json::to_value(&view).unwrap();
    wire["active"][0]["target"] = json!(3);
    let corrupt: ItemView = serde_json::from_value(wire).unwrap();
    assert!(!corrupt.validate(3, 33, 1));
    game.tick(&bank.rules, &cars, 9008, 563, 0, fixed_destination)?;
    assert!(game.presentation().scanned(0).is_none());
    assert!(!game.presentation().hidden(1, 2));

    // A shield used while a rocket is in flight consumes only one hit
    // regardless of the order of the driver and the attacker.
    assert_eq!(bank.rules.defs["shield"].use_ms, 2000);
    for (attacker, victim) in [(0, 1), (1, 0)] {
        let mut cars = field();
        cars[attacker] = racer(attacker as u8, 0.);
        cars[victim] = racer(victim as u8, 20.);
        cars[attacker].pressed = true;
        let mut game = ItemState::new(3, 1, 1);
        game.cars[attacker].slot = Some(Item::Rocket);
        game.cars[victim].slot = Some(Item::Shield);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[attacker].pressed = false;
        cars[victim].pressed = true;
        game.tick(&bank.rules, &cars, 800, 50, 0, fixed_destination)?;
        cars[victim].pressed = false;
        game.tick(&bank.rules, &cars, 912, 57, 0, fixed_destination)?;
        assert!(game
            .casts
            .iter()
            .any(|c| c.item == Item::Shield && !c.hit && c.impact == 2800));
        game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[victim].shield_until, 0);
        let view = game.presentation();
        let shields: Vec<_> = view
            .active
            .iter()
            .filter(|c| c.item == Item::Shield)
            .map(|c| (c.phase.as_str(), c.at, c.until))
            .collect();
        assert_eq!(shields, [("guard", 1504, 2504)]);
        assert_eq!(game.cars[victim].hit_until, 0);
        assert!(game.casts.iter().any(|c| c.phase == "guard"));
    }

    // Headgear does not suppress a successful character bonus.
    cars = field();
    cars[1].pressed = true;
    bank.rules.gear[2].lucci_ufo = 100;
    for chance in [0, 100] {
        bank.rules.gear[2].headband = chance;
        let mut game = ItemState::new(3, 1, 17);
        game.cars[1].slot = Some(Item::Ufo);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        game.tick(&bank.rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.casts[0].phase, "bonus");
        assert_eq!(game.awards, 1);
        #[cfg(feature = "desktop")]
        {
            let media = &mut bank.media;
            let key = media
                .models
                .keys()
                .find(|key| media.lucci_amount(key) == Some(10))
                .unwrap()
                .clone();
            let view = game.presentation();
            media.focus = 2;
            for now in [1504, 1810, 2503, 2504] {
                media.accept_view(view.clone(), now);
                let start = media.placement(&key, 0, now).and_then(|(_, t)| t);
                assert_eq!(start, (now < 2504).then_some(1504));
                assert!(media.placement(&key, 1, now).is_none());
            }
            media.spectator = true;
            assert!(media.placement(&key, 0, 1600).is_none());
            media.spectator = false;
            media.focus = 1;
            assert!(media.placement(&key, 0, 1600).is_none());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn aim_release_defense_and_repeated_traps() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let mut cars = field();
    let mut game = ItemState::new(3, 1, 90);
    game.cars[1].slot = Some(Item::Rocket);
    cars[1].pressed = true;
    cars[1].held = true;
    cars[0].active = false;
    cars[2].active = false;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), Some(None));
    cars[0].active = true;
    cars[1].pressed = false;
    game.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), Some(Some(0)));
    assert_eq!(game.cars[1].slot, None);
    assert!(game.casts.is_empty());
    cars[1].held = false;
    game.tick(&bank.rules, &cars, 32, 2, 0, fixed_destination)?;
    assert_eq!(game.presentation().aim(1), None);
    assert_eq!(game.events[0].outcome, Outcome::Cast);
    assert_eq!(
        game.history
            .events
            .iter()
            .map(|c| c.phase.as_str())
            .filter(|s| matches!(*s, "aiming" | "inrange"))
            .collect::<Vec<_>>(),
        ["aiming", "inrange"]
    );
    // A reset or a finish on the impact step must not spend a balloon.
    cars[0].active = false;
    cars[0].balloon = Some((100, 1));
    assert!(game
        .tick(&bank.rules, &cars, 1536, 96, 0, fixed_destination)?
        .is_empty());
    assert_eq!(game.events[0].outcome, Outcome::Miss);
    assert_eq!(game.cars[0].balloon_ready, 0);

    let mut game = ItemState::new(3, 1, 90);
    cars = field();
    for (i, r) in cars.iter().enumerate() {
        bank.media.poses[i] = r.anchor;
    }
    game.cars[1].slot = Some(Item::WaterBomb);
    game.cars[0].slot = Some(Item::Shield);
    cars[0].pressed = true;
    cars[1].pressed = true;
    game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    game.tick(&bank.rules, &cars, 1008, 63, 0, fixed_destination)?;
    assert_eq!(game.cars[0].shield_until, 0);
    assert_eq!(game.cars[0].hit_until, 0);
    assert!(game.cars[2].hit_until > 63);
    bank.media.accept_view(game.presentation(), 1008);
    assert!(bank.media.placement("waterBomb-special", 0, 1008).is_some());
    assert!(bank
        .media
        .cues
        .iter()
        .any(|k| k.contains("guard") || k.contains("special")));

    let mut game = ItemState::new(3, 1, 90);
    for n in 0..4 {
        game.cars[1].slot = Some(Item::Banana);
        cars[1] = racer(1, -5. * n as f64);
        cars[1].pressed = true;
        game.tick(
            &bank.rules,
            &cars,
            n * 640,
            u64::from(n) * 40,
            0,
            fixed_destination,
        )?;
    }
    game.tick(&bank.rules, &cars, 2560, 160, 0, fixed_destination)?;
    bank.media.accept_view(game.presentation(), 2560);
    #[cfg(feature = "desktop")]
    assert!(bank.media.instances("banana-set") >= 4);
    assert!(bank.media.placement("banana-set", 3, 2560).is_some());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn same_step_ids_and_post_pass_destinations() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let bank = bank(&mut client)?;
    let mut cars = field();
    cars[1].pressed = true;
    let mut game = ItemState::new(3, 1, 17);
    game.cars[1].slot = Some(Item::Booster);
    game.tick(&bank.rules, &cars, 160, 10, 0, fixed_destination)?;
    assert_eq!(game.events[0].id, 10 << 32);
    // In the next revision of step 10 car 0 has passed car 2.
    cars[0] = racer(0, 24.);
    cars[2].pressed = true;
    game.cars[1].slot = Some(Item::Barricade);
    game.cars[2].slot = Some(Item::WaterBomb);
    let mut samples = vec![];
    game.tick(&bank.rules, &cars, 168, 10, 0, |index, ahead| {
        samples.push((index, ahead));
        Ok([0., -cars[index].distance - ahead, 0.])
    })?;
    assert_eq!(samples, [(0, 70.), (2, 200.)]);
    assert_eq!(
        game.events.iter().map(|e| e.id).collect::<Vec<_>>(),
        [(10 << 32) + 1, (10 << 32) + 2]
    );
    assert_eq!(game.casts[0].from, [0., 0., 94.]);
    assert_eq!(game.casts[1].from, [0., 0., 222.]);
    for item in [Item::WaterBomb, Item::Barricade] {
        game.cars[1].slot = Some(item);
        assert_eq!(
            game.tick(&bank.rules, &cars, 176, 11, 0, |_, _| Err("missing sample"))
                .unwrap_err(),
            "missing sample"
        );
        assert_eq!(game.cars[1].slot, Some(item));
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn double_launch_and_optional_audio_are_deterministic() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    bank.media.focus = 1;
    bank.rules
        .bonuses
        .entry(u16::MAX)
        .or_default()
        .chance
        .insert("useTwoRocket".into(), 100);
    bank.media
        .sounds
        .insert("rocket".into(), "test-launch".into());
    let run = |bank: &RaceItems| -> Result<_, String> {
        let mut cars = field();
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 1, 23);
        game.cars[1].slot = Some(Item::Rocket);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        let ids = [game.events[0].id, game.events[1].id];
        assert_ne!(ids[0], ids[1]);
        assert_eq!([game.events[0].target, game.events[1].target], [0, 2]);
        cars[1].pressed = false;
        for (time, step) in [(144, 9), (160, 10)] {
            game.tick(&bank.rules, &cars, time, step, 0, fixed_destination)?;
            let live = serde_json::to_value(game.presentation()).unwrap();
            assert_eq!(live["active"].as_array().unwrap().len(), 2);
            for (i, id) in ids.iter().enumerate() {
                assert_eq!(live["active"][i]["cast"], *id);
                assert_eq!(live["active"][i]["at"], 0);
            }
        }
        let view = game.presentation();
        assert_eq!(
            game.history
                .events
                .iter()
                .filter(|c| c.phase == "use")
                .map(|c| (c.cast, c.time))
                .collect::<Vec<_>>(),
            [(Some(ids[0]), 0), (Some(ids[1]), 0)]
        );
        game.tick(&bank.rules, &cars, 704, 44, 0, fixed_destination)?;
        assert!(game.history.events.iter().any(|c| c.phase == "warn"));
        Ok((view, game.presentation(), game.checksum(45)?))
    };
    let fingerprint = rules_fingerprint(&bank.rules, &bank.motion)?;
    let original = run(&bank)?;
    for _ in 0..2 {
        bank.media.accept_view(original.0.clone(), 160);
    }
    assert_eq!(bank.media.released[1], 2);
    assert_eq!(bank.media.cues.iter().filter(|k| *k == "rocket").count(), 2);
    bank.media.sounds.clear();
    assert_eq!(rules_fingerprint(&bank.rules, &bank.motion)?, fingerprint);
    assert_eq!(run(&bank)?, original);
    Ok(())
}

#[test]
fn simultaneous_bomb_blasts_share_a_sample_but_not_a_sound_event() {
    let mut media = ItemMedia::default();
    let mut view = ItemView::default();
    // These two variants share a sound bank. Merge duplicate roles within
    // one blast, even when both blasts reach the listener at the same time.
    for (serial, item) in [(1, Item::InfectedBomb), (2, Item::PumpkinBomb)] {
        for role in ["", ":owner"] {
            media
                .sounds
                .insert(format!("{}-set{role}", item.name()), "set.ogg".into());
        }
        view.cues.push(game::PhaseEvent {
            serial,
            item: Some(item),
            phase: "set".into(),
            owner: 0,
            target: 0,
            time: 0,
            cast: Some(serial),
            cloud_ms: None,
            anchor: Some([0.; 3]),
        });
    }
    media.accept_view(view.clone(), 250);
    media.accept_view(view, 250);
    assert_eq!(media.cues, ["infectedBomb-set", "pumpkinBomb-set"]);
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn prison_bomb_checks_water_angel_per_receiver_after_shields() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (teams, seed) in [(false, 698), (true, 671)] {
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![64, 341, 1],
            &[[0.; 3]],
            teams,
            Purpose::Story,
        )?;
        let mut cars = field();
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(1);
        }
        let mut game = ItemState::new(3, 1, seed);
        for step in 0..64 {
            cars[1].pressed = step == 1;
            if cars[1].pressed {
                assert_eq!(game.cars[1].slot, Some(Item::PrisonBomb));
            }
            game.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
        }
        for shield in [false, true] {
            let mut state = game.clone();
            if shield {
                state.cars[0].shield_until = 200;
            }
            let mut replay = state.clone();
            let tick =
                |s: &mut ItemState| s.tick(&bank.rules, &cars, 1024, 64, 0, fixed_destination);
            let actions = tick(&mut state)?;
            assert_eq!(actions.len(), tick(&mut replay)?.len());
            assert_eq!(state, replay);
            // One Water Angel draw per unprotected nonzero kart. The
            // ordinary water bomb's resistance roll is not used here.
            let draws = if shield { 1 } else { 2 };
            let expected = (0..draws).fold(game.rng, |seed, _| {
                seed.wrapping_mul(1664525).wrapping_add(1013904223)
            });
            assert_eq!(state.rng, expected);
            assert_eq!(actions.len(), if shield { 1 } else { 2 });
            let mut media = ItemMedia {
                focus: 0,
                sounds: bank.media.sounds.clone(),
                ..Default::default()
            };
            media.accept_view(state.presentation(), state.now);
            media.accept_view(replay.presentation(), state.now);
            let key = "prisonBomb-escape:target";
            assert!(media.sounds[key].ends_with("/trapped.ogg"));
            assert_eq!(
                media.cues.iter().filter(|k| *k == key).count(),
                usize::from(!shield)
            );
            let phase = if shield { "special" } else { "escape" };
            let contact = state.casts.iter().find(|c| c.target == 0).unwrap();
            assert_eq!(contact.phase, phase);
            if !shield {
                assert_eq!((contact.impact, contact.end), (1024, 3024));
                assert!(matches!(
                    bank.motion
                        .command(contact.item, phase, state.now, contact.end - state.now),
                    openkart_simulation::race_driver::ItemReaction::Hit {
                        escape: None,
                        life_ms: 600,
                        recovery: Some((1400, _)),
                        ..
                    }
                ));
            }
            assert!(state
                .casts
                .iter()
                .any(|c| c.target == 2 && c.phase == "hit"));
            assert_eq!(state.cars[0].shield_until, 0);
            assert_eq!(state.cars[0].hit_until == 0, shield);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn paired_bomb_blasts_survive_display_gaps() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let boxes = [[0.; 3], [0., 0., 8.]];
    for (teams, water, fly) in [(false, 698, 1217), (true, 671, 1053)] {
        // The two boxes give the same item. A receiver can convert incoming
        // flies to self-cast timers, or carry the fly's own payload.
        for (karts, seed, pickup, bomb, first, sender) in [
            ([1, 1], water, WaterBomb, WaterBomb, 64, 1),
            ([1, 1173], fly, WaterbombFly, WaterbombFly, 220, 1),
            ([1173, 1], fly, WaterbombFly, WaterbombFly, 220, 0),
            ([1174, 1], fly, WaterFly, TimeBomb, 314, 1),
            (
                [1424, 1149],
                fly,
                InfectedWaterFly,
                TimeInfectedBomb,
                314,
                1,
            ),
            ([1627, 1089], fly, SnowWaterFly, TimeSnowBomb, 314, 1),
            ([1, 1], 1900, TimeBomb, TimeBomb, 189, 1),
        ] {
            if pickup == TimeBomb && !teams {
                continue;
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![karts[0], karts[1], 1],
                &boxes,
                teams,
                Purpose::Story,
            )?;
            let mut state = ItemState::new(3, boxes.len(), seed);
            let receiver = 1 - sender;
            let mut cars = [racer(0, 0.), racer(1, 0.), racer(2, -15.)];
            cars[receiver] = racer(receiver as u8, 20.);
            if teams {
                cars[receiver].team = Some(1);
                cars[sender].team = Some(2);
                cars[2].team = Some(2);
            }
            let tick = |s: &mut ItemState, cars: &[Racer], step: u32| {
                s.tick(
                    &bank.rules,
                    cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )
            };
            for step in 0..first {
                if step == 5 {
                    let team = cars[sender].team;
                    cars[sender] = racer(sender as u8, 8.);
                    cars[sender].team = team;
                }
                cars[sender].pressed = matches!(step, 1 | 6);
                if cars[sender].pressed {
                    assert_eq!(state.cars[sender].slot, Some(pickup));
                }
                tick(&mut state, &cars, step)?;
            }
            let mut replay = state.clone();
            let mut views = vec![state.presentation()];
            for step in first..=first + 5 {
                tick(&mut state, &cars, step)?;
                tick(&mut replay, &cars, step)?;
                assert_eq!(state, replay);
                let view = state.presentation();
                assert!(view.validate(3, step + 1, boxes.len()));
                views.push(view);
            }
            let last = views.last().unwrap();
            let times = last
                .cues
                .iter()
                .filter(|c| c.item == Some(bomb) && c.phase == "set")
                .map(|c| c.time)
                .collect::<Vec<_>>();
            // Independent fuses start on presses at 16 and 96 ms. A fly
            // converted to a timer starts its fuse at the 2016 ms impact.
            let onset: u32 = match (pickup, bomb) {
                (WaterBomb, _) => 1016,
                (TimeBomb, _) => 3016,
                (WaterbombFly, WaterbombFly) => 3520,
                _ => 5016,
            };
            assert_eq!(times, [onset, onset + 80], "{pickup:?} -> {bomb:?}");
            assert_eq!(onset.div_ceil(16), first);
            let (key, listener) = if bomb == WaterbombFly {
                assert!(!bank.media.sounds.contains_key("waterbombFly-set"));
                ("waterbombFly-set:target".to_owned(), receiver)
            } else {
                (
                    format!("{}-set", bomb.name()),
                    if pickup == bomb { sender } else { receiver },
                )
            };
            assert!(bank.media.sounds[&key].ends_with("/set.ogg"));
            for focus in 0..3 {
                let fresh = || ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                for (skip, drain) in [(false, true), (false, false), (true, true)] {
                    let mut media = fresh();
                    let mut cues = vec![];
                    for view in &views {
                        if skip && view.now != views[0].now && view.now != last.now {
                            continue;
                        }
                        media.accept_view(view.clone(), view.now);
                        if drain {
                            cues.append(&mut media.cues);
                        }
                    }
                    cues.append(&mut media.cues);
                    let count = cues.iter().filter(|k| **k == key).count();
                    assert_eq!(
                        count,
                        if focus == listener { 2 } else { 0 },
                        "{teams} {pickup:?} {focus} {skip} {drain}"
                    );
                    for view in &views {
                        media.accept_view(view.clone(), view.now);
                    }
                    assert!(media.cues.is_empty());
                    assert_eq!(media.released, [0; 8]);
                }
                // Keep the 250 ms sound limit relative to each true event,
                // even when the display observes it later in the step.
                for age in [162, 163, 170, 171, 242, 243, 250, 251] {
                    let expected = [onset, onset + 80]
                        .into_iter()
                        .filter(|&t| last.now + age <= t + 250)
                        .count();
                    let mut media = fresh();
                    media.accept_view(last.clone(), last.now + age);
                    assert_eq!(
                        media.cues.iter().filter(|k| **k == key).count(),
                        if focus == listener { expected } else { 0 }
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn fly_payloads_deduplicate_roles_per_timer_even_in_one_tick() -> Result<(), String> {
    let item = Item::WaterbombFly;
    let rules = test_rules(item);
    let mut cars = field();
    // Two independent carriers can reach the same kart on the same tick.
    cars[2] = racer(2, 0.);
    let mut state = ItemState::new(3, 0, 42);
    for i in [1, 2] {
        cars[i].pressed = true;
        state.cars[i].slot = Some(item);
    }
    state.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    for car in &mut cars {
        car.pressed = false;
    }
    state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    let view = state.presentation();
    assert_eq!(
        view.cues
            .iter()
            .map(|c| (c.phase.as_str(), c.target, c.time))
            .collect::<Vec<_>>(),
        [("countdown", 0, 1504); 2]
    );
    let mut media = ItemMedia::default();
    // The same clip on two roles must still play just once per event.
    for key in ["waterbombFly-countdown", "waterbombFly-countdown:target"] {
        media.sounds.insert(key.into(), "timer.ogg".into());
    }
    media.accept_view(view.clone(), view.now + 250);
    assert_eq!(media.cues.len(), 2);
    assert_eq!(media.released, [0; 8]);
    media.cues.clear();
    media.accept_view(view.clone(), view.now + 250);
    assert!(media.cues.is_empty());
    media.last_sound = None;
    media.accept_view(view.clone(), view.now + 251);
    assert!(media.cues.is_empty());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_balloon_and_mode_rewards() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut c = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut c)?;
    let shield = &bank.media.models["waterBomb-escape"];
    assert_eq!(shield, &bank.media.models["waterFly-escape"]);
    assert_eq!(shield, &bank.media.models["waterMine-escape"]);
    let graph = openkart_resources::parse_track(&c.find_exact(shield)?.unwrap().bytes)?;
    let shell = graph
        .object_ids()
        .into_iter()
        .filter_map(|id| graph.track_node_view(id))
        .find(|node| node.name() == "Box01")
        .unwrap()
        .children()
        .nth(1)
        .unwrap();
    assert_eq!(graph.track_node_view(shell).unwrap().class(), "ReToonRigid");
    for item in [
        Item::Rocket,
        Item::GuideRocket,
        Item::CokeRocket,
        Item::CokeRocketWorldCup,
        Item::LockdownRocket,
        Item::BlockRocket,
        Item::RandomRocket,
    ] {
        let life = 1000;
        assert_eq!(bank.rules.defs[item.name()].small_ms, Some(life));
        check_balloon(&bank.rules, item, life)?;
    }
    for name in ["lockdownRocket", "blockRocket"] {
        let d = &bank.rules.defs[name];
        assert_eq!(d.life("rocketSpecial"), 2000);
        assert_eq!(d.life("empSpecial"), 2000);
    }
    let mut docs = vec![];
    for suffix in ["", "@cn"] {
        let file = c
            .find_exact(&format!("item/slot/firing2Gain{suffix}.bml"))?
            .unwrap();
        docs.push(("firing", read_pack_document(&file.bytes)?));
    }
    let expected = [(898, 33), (899, 33), (1450, 100), (1467, 45), (1496, 60)];
    for _ in 0..2 {
        for mode in ["ItemIndi", "ItemTeam", "FlagTeam", "FlagIndi"] {
            let mut bonuses = BTreeMap::new();
            gains(&docs, mode, &mut bonuses)?;
            let enabled = !mode.starts_with("Flag");
            for (id, p) in expected {
                assert_eq!(
                    bonuses[&id].firing.get("magnet").cloned(),
                    enabled.then(|| ("siren".into(), p))
                );
            }
            bank.rules.bonuses = bonuses;
            bank.rules.karts[1] = 1450;
            let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
            game.cars[1].slot = Some(Item::Magnet);
            let mut cars = field();
            cars[1].pressed = true;
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(game.cars[1].slot, enabled.then_some(Item::Siren));
        }
        for (_, doc) in &mut docs {
            doc["children"].as_array_mut().unwrap().reverse();
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn double_lockdown_timers_survive_display_gaps() -> Result<(), String> {
    use openkart_simulation::race_driver::ItemReaction;
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (teams, seed) in [(false, 98), (true, 398)] {
        let boxes = [[0.; 3], [0., 0., 8.]];
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 843, 1],
            &boxes,
            teams,
            Purpose::Story,
        )?;
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, -15.)];
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        // Two pickups transform into shots at the same driver, 80 ms apart.
        let mut state = ItemState::new(3, boxes.len(), seed);
        for step in 0..=94 {
            if step == 5 {
                let team = cars[1].team;
                cars[1] = racer(1, 8.);
                cars[1].team = team;
            }
            cars[1].pressed = step == 1 || step == 6;
            if cars[1].pressed {
                assert_eq!(state.cars[1].slot, Some(Item::LockdownRocket));
            }
            state.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
        }
        // Move a third driver into both pulses after the shots have locked.
        // In team mode this driver is on the launcher's team.
        cars[2] = racer(2, 25.);
        cars[2].team = cars[1].team;
        let saved = state.clone();
        let mut views = vec![];
        let mut impacts = vec![];
        for step in 95..=132 {
            let actions = state.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
            for action in actions {
                if let Action::Impact(i) = action {
                    let c = &state.casts[i];
                    impacts.push((step, c.target, c.phase));
                    if c.phase == "sub" {
                        assert!(matches!(
                            bank.motion.command(c.item, c.phase, state.now, c.end - state.now),
                            ItemReaction::LockdownDrag(Some(end)) if end == state.now + 3000
                        ));
                    }
                }
            }
            views.push(state.presentation());
        }
        assert_eq!(impacts, [(127, 0, "hit"), (127, 2, "sub"), (132, 2, "sub")]);
        let timers: Vec<_> = views[5]
            .active
            .iter()
            .filter(|c| c.item == Item::LockdownRocket && c.phase == "countdown")
            .map(|c| (c.cast, c.target, c.at))
            .collect();
        assert_eq!(timers.len(), 2);
        assert_ne!(timers[0].0, timers[1].0);
        assert_eq!((timers[0].1, timers[1].1), (0, 0));
        assert_eq!(timers[1].2 - timers[0].2, 80);
        let last = views.last().unwrap();
        let shield = "lockdownRocket-empIgnore";
        let media = &mut bank.media;
        media.poses = cars.iter().map(|car| car.anchor).collect();
        media.accept_view(last.clone(), last.now);
        assert_eq!(media.models[shield], media.models["lockdownRocket-guard"]);
        assert_eq!(
            media.sounds["lockdownRocket-empIgnore:target"],
            "sound_/fx/item/lockdownRocket/shield.ogg"
        );
        assert_eq!(
            media.sounds["lockdownRocket-sub:target"],
            "sound_/fx/item/lockdownRocket/shock.ogg"
        );
        for (i, at) in [2032, 2112].into_iter().enumerate() {
            assert_eq!(
                media.placement(shield, i, last.now),
                Some((place_world_matrix(cars[1].anchor), Some(at)))
            );
        }

        let mut replay = saved;
        for (step, view) in (95..=132).zip(&views) {
            replay.tick(
                &bank.rules,
                &cars,
                step * 16,
                step.into(),
                0,
                fixed_destination,
            )?;
            assert_eq!(&replay.presentation(), view);
        }
        assert_eq!(state, replay);
        for (focus, expected) in [(0, [2, 2, 0, 0]), (1, [2, 2, 0, 2]), (2, [0, 0, 2, 0])] {
            // Compare drained, accumulated and skipped display frames.
            for (skip, drain) in [(false, true), (false, false), (true, true)] {
                let mut media = ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                let mut cues = vec![];
                for (step, view) in (95..=132).zip(&views) {
                    if skip && !matches!(step, 100 | 132) {
                        continue;
                    }
                    media.accept_view(view.clone(), view.now);
                    if drain {
                        cues.append(&mut media.cues);
                    }
                }
                cues.append(&mut media.cues);
                let counts = [
                    "lockdownRocket-countdown",
                    "lockdownRocket-set",
                    "lockdownRocket-sub:target",
                    "lockdownRocket-empIgnore:target",
                ]
                .map(|key| cues.iter().filter(|k| *k == key).count());
                assert_eq!(counts, expected, "{teams} {focus} {skip} {drain}");
                for view in &views {
                    media.accept_view(view.clone(), view.now);
                }
                assert!(media.cues.is_empty());
                assert_eq!(media.released, [0; 8]);
            }
        }
    }
    Ok(())
}

#[test]
fn lockdown_shields_merge_roles_only_within_one_contact() {
    let mut view = ItemView::default();
    let mut media = ItemMedia::default();
    // Different launchers, one listener. Even a non-launcher can receive
    // empIgnore. Duplicate role bindings should still yield one key per cue.
    for (i, phase) in ["empShield", "empIgnore", "guard"].into_iter().enumerate() {
        for role in ["", ":target"] {
            media
                .sounds
                .insert(format!("lockdownRocket-{phase}{role}"), "shield.ogg".into());
        }
        view.cues.push(game::PhaseEvent {
            serial: i as u64 + 1,
            item: Some(Item::LockdownRocket),
            phase: phase.into(),
            owner: i + 1,
            target: 0,
            time: 0,
            cast: None,
            cloud_ms: None,
            anchor: None,
        });
    }
    media.accept_view(view.clone(), 250);
    media.accept_view(view.clone(), 250);
    assert_eq!(
        media.cues,
        [
            "lockdownRocket-empShield",
            "lockdownRocket-empIgnore",
            "lockdownRocket-guard"
        ]
    );
    media.cues.clear();
    media.last_sound = None;
    media.accept_view(view, 251);
    assert!(media.cues.is_empty());
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn lockdown_crossfire_keeps_both_shield_contacts() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let boxes = [[-3., 0., 0.], [3., 0., 0.], [-3., 0., 8.], [3., 0., 8.]];
    let path = "sound_/fx/item/lockdownRocket/shield.ogg";
    let own = "lockdownRocket-empIgnore:target";
    let other = "lockdownRocket-empShield:target";
    for (teams, seed) in [(false, 239), (true, 404)] {
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 843, 843],
            &boxes,
            teams,
            Purpose::Story,
        )?;
        for key in [own, other, "lockdownRocket-guard:target"] {
            assert_eq!(bank.media.sounds[key], path);
        }
        let at = |slot, pos: [f64; 3]| {
            let mut car = racer(slot, pos[2]);
            car.pos = pos;
            car.anchor = kart_pose(pos, [1., 0., 0.], [0., 0., 1.], [0., 1., 0.]);
            car.team = teams.then_some(if slot == 0 { 1 } else { 2 });
            car
        };
        for fire in [[1, 1], [1, 6], [6, 1]] {
            let first = if fire[0] <= fire[1] { 1 } else { 2 };
            let last = if fire[0] == fire[1] { 127 } else { 132 };
            let pickup = last - 31;
            let mut cars = [at(0, [0., 0., 20.]), at(1, boxes[0]), at(2, boxes[1])];
            let mut state = ItemState::new(3, boxes.len(), seed);
            let tick = |s: &mut ItemState, cars: &[Racer], step: u32| {
                s.tick(
                    &bank.rules,
                    cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )
            };
            // Each launcher picks up a second box and shields after both locks.
            for step in 0..=126 {
                for i in 1..=2 {
                    if step == pickup {
                        cars[i] = at(i as u8, boxes[i + 1]);
                    }
                    cars[i].pressed = step == fire[i - 1] || step == pickup + 1;
                    if cars[i].pressed {
                        let item = if step == pickup + 1 {
                            Item::Shield
                        } else {
                            Item::LockdownRocket
                        };
                        assert_eq!(state.cars[i].slot, Some(item));
                    }
                }
                tick(&mut state, &cars, step)?;
            }
            assert!(state.cars[1..].iter().all(|c| c.shield_until > 126));
            let mut replay = state.clone();
            let mut views = vec![state.presentation()];
            for step in 127..=last {
                tick(&mut state, &cars, step)?;
                tick(&mut replay, &cars, step)?;
                assert_eq!(state, replay);
                let view: ItemView =
                    serde_json::from_slice(&serde_json::to_vec(&state.presentation()).unwrap())
                        .unwrap();
                assert!(view.validate(3, step + 1, boxes.len()));
                // Only the other driver's pulse consumes a shield.
                assert_eq!(state.cars[first].shield_until == 0, step == last);
                assert_eq!(state.cars[3 - first].shield_until, 0);
                views.push(view);
            }
            for focus in 0..3 {
                let fresh = || ItemMedia {
                    focus,
                    sounds: bank.media.sounds.clone(),
                    ..Default::default()
                };
                let expected = match focus {
                    0 => vec![],
                    i if i == first => vec![own, other],
                    _ => vec![other, own],
                };
                for (skip, drain) in [(false, true), (false, false), (true, true)] {
                    let mut media = fresh();
                    let mut cues = vec![];
                    for view in &views {
                        if skip && view.now != views[0].now && view.now != last * 16 {
                            continue;
                        }
                        media.accept_view(view.clone(), view.now);
                        if drain {
                            cues.append(&mut media.cues);
                        }
                    }
                    cues.append(&mut media.cues);
                    cues.retain(|k| media.sounds[k] == path);
                    assert_eq!(cues, expected, "{teams} {fire:?} {focus} {skip} {drain}");
                    for view in &views {
                        media.accept_view(view.clone(), view.now);
                    }
                    assert!(media.cues.is_empty());
                    assert_eq!(media.released, [0; 8]);
                }
            }
        }
    }
    Ok(())
}

mod magnet_rewards_can_strike_during_launch {
    use super::*;

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn p3563() -> Result<(), String> {
        check(3563)
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn p2626() -> Result<(), String> {
        check(2626)
    }

    fn check(version: u32) -> Result<(), String> {
        let path =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing package")?;
        let mut client = Client::open_with_region(path.as_ref(), Region::Cn)?;
        for team in [false, true] {
            for (kart, reward) in [(856, Item::SirenShield), (1008, Item::Siren)] {
                for receiver in [1, 1457] {
                    if receiver == 1457 && version != 3563 {
                        continue;
                    }
                    let mut cars = field();
                    if team {
                        cars[0].team = Some(1);
                        cars[1].team = Some(2);
                        cars[2].team = Some(2);
                    }
                    let bank = RaceItems::field_for_grid(
                        &mut client,
                        "village_R01",
                        vec![receiver, kart, 1],
                        &[cars[1].pos],
                        team,
                        Purpose::Grid,
                    )?;
                    let rules = &bank.rules;
                    // The packs differ in resistance data, but ordinary races
                    // use the same contact roll even when the column is absent.
                    assert_eq!(
                        rules
                            .bonuses
                            .values()
                            .any(|b| b.chance.contains_key("siren")),
                        version == 3563
                    );
                    let seed = (1..10000)
                        .find(|&seed| {
                            let mut rng = seed;
                            rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "magnet"
                        })
                        .ok_or("missing magnet draw")?;
                    let mut earned = ItemState::new(3, 1, seed);
                    earned.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
                    assert_eq!(earned.cars[1].slot, Some(Item::Magnet));
                    cars[1].pressed = true;
                    earned.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                    assert_eq!(earned.cars[1].slot, Some(reward));
                    cars[1].pressed = false;
                    cars[1].pos[2] = -10.;
                    let end = 1 + rules.defs["magnet"].use_ms.div_ceil(16);
                    earned.tick(rules, &cars, end * 16, end.into(), 0, fixed_destination)?;
                    let step = end + 1;
                    cars[1].pressed = true;
                    earned.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                    cars[1].pressed = false;
                    assert!(earned.cars[1].slot.is_none());
                    assert_eq!(
                        earned.cars[1].shield_expiry() > u64::from(step),
                        reward == Item::SirenShield
                    );
                    // A brief encounter during launch or after the shield transition.
                    for (guard, contact) in [(false, 1), (true, 1), (false, 14)] {
                        let mut run = earned.clone();
                        if guard {
                            run.cars[0].shield_until = u64::from(step) + 30;
                        }
                        let mut replay = run.clone();
                        for game in [&mut run, &mut replay] {
                            for offset in 1..=15 {
                                let t = step + offset;
                                cars[0].pos[2] = if offset == contact { -9. } else { 20. };
                                game.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
                                if offset == contact {
                                    let outcome = if guard || receiver == 1457 {
                                        Outcome::Blocked
                                    } else {
                                        Outcome::Hit
                                    };
                                    assert_eq!(
                                        game.events
                                            .iter()
                                            .map(|e| (e.owner, e.target, e.item, e.outcome))
                                            .collect::<Vec<_>>(),
                                        [(1, 0, reward, outcome)]
                                    );
                                    assert_eq!(game.cars[0].hit_until > 0, outcome == Outcome::Hit);
                                } else {
                                    assert!(game.events.is_empty());
                                }
                            }
                            let expected = if guard {
                                earned.rng
                            } else {
                                earned.rng.wrapping_mul(1664525).wrapping_add(1013904223)
                            };
                            assert_eq!(game.rng, expected);
                            assert_eq!(game.cars[0].shield_until > 0, guard);
                            assert_eq!(game.awards, earned.awards);
                        }
                        assert_eq!(run, replay);
                    }
                }
            }
        }
        Ok(())
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_goggles_and_kart_contact_columns() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    let bonuses = &bank.rules.bonuses;
    for (key, count) in [
        ("siren", 2),
        ("mine", 32),
        ("eatMine", 4),
        ("eatForceZone", 2),
        ("forceZone", 2),
        ("mineWithKindOfEgg", 2),
        ("mineWithEggMine", 8),
    ] {
        assert_eq!(
            bonuses
                .values()
                .filter(|b| b.chance.contains_key(key))
                .count(),
            count,
            "{key}"
        );
    }
    for id in [1457, 1482] {
        assert!(bonuses[&id].applies("siren", 99));
    }
    let cup = &bonuses[&1457];
    for id in [153, 154] {
        assert!(bonuses[&id].applies("eatForceZone", 99));
        assert!(bonuses[&id].applies("forceZone", 99));
    }
    assert!(cup.applies("banana", 99));
    assert_eq!(cup.fired["banana"], ("guideRocket".into(), 100));
    assert_eq!(bonuses[&62].chance["mine"], 70);
    assert!(bonuses[&610].applies("mineWithEggMine", 99));
    assert!(!bonuses[&610].applies("mine", 0));
    for key in ["mine", "eatMine", "mineWithEggMine", "mineWithKindOfEgg"] {
        assert!(bonuses[&799].applies(key, 99));
    }
    let gear = ItemTables::load(&mut client, "village_R01", "ItemIndi", None)?.accessories;
    for name in ["cloud", "darkCloud", "rainbowCloud", "cloud2"] {
        bank.load_items(&mut client, vec![name.into()])?;
        assert!(model_columns(&mut client, &bank, name)? > 0);
    }
    for (kart, id, alpha, time) in [
        (19, 0, None, None),
        (61, 0, Some(0.7), None),
        (182, 3, Some(0.7), Some(0.7)),
        (61, 115, Some(0.5), Some(0.7)),
        (19, 3, Some(0.85), Some(0.7)),
        (19, 251, Some(0.7), Some(0.35)),
        (19, 252, Some(0.7), Some(0.35)),
    ] {
        let actor = json!({"attributes":[{"name":"goggleId","value":id.to_string()}]});
        let outfit = gear.opponent(&actor);
        assert_eq!(outfit.goggles.map(|g| g.cloud_time), time);
        bank.rules.karts[0] = kart;
        bank.equip(
            Rider {
                character: Some(1),
                gear: outfit,
                ..Default::default()
            },
            3,
        )?;
        assert_eq!(bank.rules.gear[2], outfit);
        for key in ["cloud", "cloud-set", "cloud-disappear"] {
            assert_eq!(bank.media.texture_alpha(key), alpha, "{key} {kart} {id}");
        }
        for key in ["darkCloud-set", "rainbowCloud-set", "cloud2-set"] {
            assert_eq!(bank.media.texture_alpha(key), None);
        }
    }
    bank.media.spectator = true;
    assert_eq!(bank.media.texture_alpha("cloud-set"), Some(0.5));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_reward_sources_keep_normal_grid_pickups() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let table = client
        .race_equipment_table(true)?
        .ok_or("missing local equipment table")?;
    // A raw reward field alone does not establish a payout or a roll.
    let mut karts = BTreeSet::new();
    for row in rows(&table, "kart").filter(|r| attr(r, "lucciItemCube").is_some()) {
        assert_eq!(number(row, "lucciItemCube"), Some(10));
        karts.insert(
            required(row, "id")?
                .parse::<u16>()
                .map_err(|e| e.to_string())?,
        );
    }
    assert_eq!(karts, BTreeSet::from([273, 430, 784, 983, 1128, 1230]));
    let cars = field();
    for kart in karts {
        let bank = RaceItems::field_for_kart(
            &mut client,
            "village_R01",
            kart,
            3,
            &[cars[1].pos],
            false,
            Purpose::Grid,
        )?;
        let mut game = ItemState::new(3, 1, 90);
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        let [event] = game.events.as_slice() else {
            return Err(format!("expected one grid pickup for kart {kart}"));
        };
        assert_eq!(event.outcome, Outcome::Pickup(0));
        assert_eq!(game.cars[1].slot, Some(event.item));
        let rng = game.rng;
        game.tick(&bank.rules, &cars, 16, 1, 0, fixed_destination)?;
        assert!(game.events.is_empty(), "{kart}");
        assert_eq!(game.rng, rng);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_reward_sources_reference_existing_coin_placements() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for id in [
        "village_B01",
        "village_B02",
        "village_B03",
        "village_B04",
        "ice_B01",
        "forest_B01",
    ] {
        let read = client.read_track(id)?;
        let graph = openkart_resources::parse_track(&read.bytes)?;
        assert!(
            openkart_resources::track_admission::story_cubes(&graph)?.is_empty(),
            "{id}"
        );
        let coins =
            openkart_resources::track_summary::run(&graph, "coinPositions", None, false, true)?;
        let coins = coins.as_array().ok_or("missing coin list")?;
        assert_eq!(coins.len(), 164, "{id}");
        let doc = document(&mut client, &format!("track_/{id}/track.bml"))?;
        let mut seen = BTreeSet::new();
        let mut ranks = BTreeSet::new();
        for row in rows(&doc, "bonusItem") {
            let ordinal = number(row, "id").ok_or("missing bonus ordinal")?;
            assert!(seen.insert(ordinal), "{id} {ordinal}");
            assert_eq!(number(row, "netId"), Some(0xf000_0000 | ordinal));
            let coin = coins
                .iter()
                .find(|c| c["ordinal"] == ordinal)
                .ok_or("missing placement")?;
            assert_eq!(coin["name"], required(row, "name")?);
            if attr(row, "isForce") == Some("true") {
                assert_eq!(attr(row, "alwaysJewel"), Some("false"));
                assert!(ranks.insert(number(row, "riderRank").ok_or("missing rider rank")?));
            } else {
                assert_eq!(attr(row, "alwaysJewel"), Some("true"));
            }
        }
        assert_eq!(seen.len() - ranks.len(), 14, "{id}");
        let seats = if id == "village_B04" { 8 } else { 0 };
        assert!(ranks.into_iter().eq(0..seats), "{id}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_ground_traps_skip_unrelated_defense_rolls() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        for (kart, item) in [(548, Item::BigBanana), (336, Item::Oil)] {
            let mut cars = field();
            cars[1].distance = 24.;
            if teams {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                cars[2].team = Some(2);
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1457, kart, 1],
                &[cars[1].pos],
                teams,
                Purpose::Grid,
            )?;
            let rules = &bank.rules;
            assert_eq!(rules.bonuses[&1457].chance["banana"], 100);
            let mut start = ItemState::new(3, 1, 8);
            start.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(start.cars[1].slot, Some(item));
            for shield in [false, true] {
                let mut game = start.clone();
                cars[0] = racer(0, 20.);
                cars[0].team = teams.then_some(1);
                if shield {
                    game.cars[0].slot = Some(Item::Shield);
                    cars[0].pressed = true;
                }
                cars[1].pressed = true;
                game.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(game.cars[0].shield_expiry() > 1, shield);
                cars[1].pressed = false;
                cars[0] = racer(0, -2.);
                cars[0].team = teams.then_some(1);
                game.tick(rules, &cars, 512, 32, 0, fixed_destination)?;
                let mut replay = game.clone();
                let rng = game.rng;
                for state in [&mut game, &mut replay] {
                    let actions = state.tick(rules, &cars, 528, 33, 0, fixed_destination)?;
                    assert_eq!(actions.len(), usize::from(!shield));
                }
                assert_eq!(game, replay);
                let expected = if shield {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                };
                assert_eq!(game.events.len(), 1);
                let e = &game.events[0];
                assert_eq!((e.item, e.target, e.outcome), (item, 0, expected));
                assert_eq!(game.cars[0].shield_expiry(), 0);
                assert_eq!(game.cars[0].slot, None);
                assert_eq!(game.awards, 0);
                assert_eq!(game.rng, rng, "{item:?} {teams} {shield}");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn banana_resistance_uses_the_receivers_eat_effect_unless_protected() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for shield in [false, true] {
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1457, 1, 1],
            &[[1000.; 3]],
            false,
            Purpose::Story,
        )?;
        let mut game = ItemState::new(3, 1, 42);
        let mut cars = field();
        game.cars[1].slot = Some(Item::Banana);
        cars[1].pressed = true;
        if shield {
            game.cars[0].slot = Some(Item::Shield);
            cars[0].pressed = true;
        }
        game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[0].shield_expiry() > 0, shield);
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        assert!(game
            .tick(&bank.rules, &cars, 512, 32, 0, fixed_destination)?
            .is_empty());
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[0].slot, Some(Item::GuideRocket));
        assert_eq!(game.cars[0].shield_expiry(), 0);
        let media = &mut bank.media;
        media.poses[0] = cars[0].anchor;
        media.accept_view(game.presentation(), 512);
        assert!(!media.cues.iter().any(|key| key == "banana-guard:target"));
        assert_eq!(
            media.cues.iter().any(|key| key == "banana-eat:target"),
            !shield
        );
        if shield {
            assert!(game.casts.iter().all(|c| c.item != Item::Banana));
            assert!(game
                .casts
                .iter()
                .any(|c| c.item == Item::Shield && c.phase == "guard"));
        }
        assert_eq!(
            media.placement("banana-eat", 0, 2511),
            (!shield).then_some((place_world_matrix(cars[0].anchor), Some(512)))
        );
        assert!(media.placement("banana-eat", 0, 2512).is_none());
        media.cues.clear();
        media.accept_view(game.presentation(), 528);
        assert!(media.cues.is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn converted_force_zone_respects_protection_and_character_bonus() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let gear = ItemTables::load(&mut client, "village_R01", "ItemIndi", None)?.accessories;
    for (sender, receiver) in [(1407, 153), (1551, 154)] {
        let mut cars = field();
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![receiver, 1, sender],
            &[cars[2].pos],
            false,
            Purpose::Grid,
        )?;
        let rules = &mut bank.rules;
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[2]).0 == "banana"
            })
            .ok_or("missing banana draw")?;
        let mut game = ItemState::new(3, 1, seed);
        game.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(game.cars[2].slot, Some(Item::ForceZone));
        cars[2].pressed = true;
        game.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
        cars[2].pressed = false;
        for (character, shield, phase) in [
            (1, false, Some("eat")),
            (1, true, None),
            (16, false, Some("eatBonus")),
            (16, true, None),
        ] {
            rules.gear[0] = gear.opponent(
                &json!({"attributes":[{"name":"characterId","value":character.to_string()}]}),
            );
            let mut contact = game.clone();
            if shield {
                contact.cars[0].shield_until = 100;
            }
            assert!(contact
                .tick(rules, &cars, 528, 33, 0, fixed_destination)?
                .is_empty());
            assert_eq!(
                contact.casts.first().map(|c| (c.target, c.phase)),
                phase.map(|p| (0, p))
            );
            assert_eq!(contact.cars[0].shield_expiry(), 0);
            assert_eq!(contact.awards, u32::from(character == 16));
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_pet_contact_defenses() -> Result<(), String> {
    use crate::host::cosmetics::{equipment_catalog, resolve_rows};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let catalog = equipment_catalog(&mut client)?;
    for (pet, kart, item, chance) in [
        (3, 1, Item::Rocket, 20),
        (3, 69, Item::CokeRocket, 20),
        (3, 77, Item::CokeRocketWorldCup, 20),
        (35, 1, Item::WaterBomb, 40),
        (178, 113, Item::SnowBomb, 30),
        (5, 1, Item::WaterFly, 20),
    ] {
        let selection = crate::RaceEquipmentSelection {
            pet_id: Some(crate::EquipmentItem::Id(pet)),
            ..Default::default()
        };
        for team in [false, true] {
            let mut bank = RaceItems::field_for_kart(
                &mut client,
                "village_R01",
                kart,
                3,
                &[[1000.; 3]],
                team,
                Purpose::Grid,
            )?;
            let (rider, _) = resolve_rows(&catalog, "bazzi", &selection, Some(1), |_| Ok(false))?;
            bank.equip(rider, 3)?;
            let mut cars = field();
            cars[2].active = false;
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
            }
            let mut game = ItemState::new(3, 1, 42);
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            let step = bank.rules.defs[item.name()].use_ms.div_ceil(16);
            for t in 1..step {
                game.tick(&bank.rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
            }
            // Rewind to the instant before contact and bracket the exact threshold.
            for (roll, expected) in [(chance - 1, Outcome::Blocked), (chance, Outcome::Hit)] {
                let mut copy = game.clone();
                copy.rng = (0..3000u32)
                    .find(|s| {
                        (u64::from(s.wrapping_mul(1664525).wrapping_add(1013904223)) * 100 >> 32)
                            == roll
                    })
                    .unwrap();
                let actions = copy.tick(
                    &bank.rules,
                    &cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )?;
                assert!(
                    copy.events
                        .iter()
                        .any(|e| e.target == 0 && e.outcome == expected),
                    "{pet} {item:?} {team} {roll} {:?}",
                    copy.events
                );
                assert_eq!(actions.is_empty(), expected == Outcome::Blocked);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn flies_arm_the_receivers_timer_after_defenses() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (sender, receiver, fly, timer) in [
            (1, 1174, WaterFly, Some(TimeBomb)),
            (1, 1422, WaterFly, Some(TimeBomb)),
            (1174, 1, WaterFly, None),
            (1, 1189, WaterFly, Some(TimeBomb)),
            (1173, 1423, WaterbombFly, Some(TimeBomb)),
            (1173, 1, WaterbombFly, None),
            (1505, 1, WaterbombFly, None),
            (1149, 1424, InfectedWaterFly, Some(TimeInfectedBomb)),
            (1089, 1627, SnowWaterFly, Some(TimeSnowBomb)),
            (1089, 1174, SnowWaterFly, None),
        ] {
            let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 30.)];
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                // Only the bomb carrier can select the nearer teammate.
                cars[2] = racer(2, 5.);
                cars[2].team = Some(2);
            }
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![receiver, sender, 1],
                &[cars[1].pos],
                team,
                Purpose::Grid,
            )?;
            let rules = &mut bank.rules;
            if fly == WaterbombFly {
                // Ordinary fly and thrown bomb protections are distinct.
                rules.gear[0].pet_water_fly = Some(100);
                rules.gear[0].pet_water_bomb = Some(100);
            }
            let seed = (1..10000)
                .find(|&seed| {
                    let mut rng = seed;
                    rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "waterFly"
                })
                .ok_or("missing water fly draw")?;
            let mut state = ItemState::new(3, 1, seed);
            state.cars[0].slot = Some(Shield);
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[1].slot, Some(fly));
            cars[1] = racer(1, -10.);
            cars[1].team = team.then_some(2);
            cars[1].pressed = true;
            if team && fly == WaterbombFly {
                let mut ally = state.clone();
                ally.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(ally.casts[0].target, 2);
                let step = 1 + rules.defs[fly.name()].use_ms.div_ceil(16);
                cars[1].pressed = false;
                ally.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                assert!(ally
                    .casts
                    .iter()
                    .any(|c| c.phase == "countdown" && c.target == 2));
                cars[1].pressed = true;
                // Keep the independent enemy reward and defense matrix below.
                cars[2].distance = 15.;
            }
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            let step = 1 + rules.defs[fly.name()].use_ms.div_ceil(16);
            let before = state.clone();
            let contact = |state: &mut ItemState, rules: &ItemRules| {
                state.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)
            };
            contact(&mut state, rules)?;
            assert_eq!(state.cars[0].slot, Some(Shield));
            if fly == WaterbombFly {
                let mut blocked = before.clone();
                blocked.cars[0].shield_until = u64::from(step) + 1;
                contact(&mut blocked, rules)?;
                assert_eq!(blocked.events[0].outcome, Outcome::Blocked);
                assert!(!blocked.casts.iter().any(|c| c.phase == "countdown"));
                let mut media = RaceItems::field_for_grid(
                    &mut client,
                    "village_R01",
                    vec![receiver, sender, 1],
                    &[cars[1].pos],
                    team,
                    Purpose::Story,
                )?
                .media;
                assert_eq!(
                    media.sounds["waterbombFly"],
                    "sound_/fx/item/waterbombFly/firing.ogg"
                );
                assert_eq!(
                    media.sounds["waterbombFly-set:target"],
                    "sound_/fx/item/timeFlyBomb/set.ogg"
                );
                // The carrier warns during flight. Only the receiving driver
                // hears the attached payload arm, and only on a real countdown.
                let key = "waterbombFly-countdown:target";
                for (candidate, armed) in [(&state, timer.is_none()), (&blocked, false)] {
                    let view = candidate.presentation();
                    for focus in 0..3 {
                        media.focus = focus;
                        media.last_sound = None;
                        media.cues.clear();
                        media.accept_view(view.clone(), view.now);
                        assert_eq!(
                            media.cues.iter().filter(|c| c.as_str() == key).count(),
                            usize::from(armed && focus == 0),
                        );
                        if armed {
                            assert_eq!(media.cues.len(), usize::from(focus == 0));
                        }
                        media.cues.clear();
                        media.accept_view(view.clone(), view.now);
                        assert!(media.cues.is_empty());
                    }
                }
                // A blocked or converted fly never reaches its own payload blast.
                for mut candidate in [Some(blocked), timer.map(|_| state.clone())]
                    .into_iter()
                    .flatten()
                {
                    let end = step + 1500u32.div_ceil(16);
                    candidate.tick(rules, &cars, end * 16, end.into(), 0, fixed_destination)?;
                    assert!(!candidate
                        .presentation()
                        .cues
                        .iter()
                        .any(|c| { c.item == Some(WaterbombFly) && c.phase == "set" }));
                }
                if timer.is_none() {
                    assert_eq!(media.sounds[key], "sound_/fx/item/timeFlyBomb/firing.ogg");
                }
            }
            if fly == WaterbombFly && timer.is_none() {
                let def = &rules.defs[fly.name()];
                assert_eq!(def.use_ms, 2000);
                let fuse = state.casts.iter().find(|c| c.phase == "countdown").unwrap();
                assert_eq!(fuse.end, step * 16 + 1500);
                let end = step + 1500u32.div_ceil(16);
                let mut moved = [racer(0, 80.), racer(1, -10.), racer(2, 30.)];
                moved[1].team = cars[1].team;
                moved[2].team = cars[2].team;
                moved[0].team = cars[0].team;
                let mut replay = state.clone();
                for run in [&mut state, &mut replay] {
                    for t in [end - 1, end] {
                        run.tick(rules, &moved, t * 16, t.into(), 0, fixed_destination)?;
                        assert_eq!(
                            run.casts
                                .iter()
                                .any(|c| c.phase == "set" && c.from == moved[0].pos),
                            t == end
                        );
                    }
                    assert_eq!(run.events.len(), 1);
                    assert_eq!(
                        (run.events[0].outcome, run.events[0].target),
                        (Outcome::Hit, 0)
                    );
                }
                assert_eq!(state, replay);
                continue;
            }
            let Some(timer) = timer else {
                assert!(state
                    .events
                    .iter()
                    .any(|e| e.item == fly && e.outcome == Outcome::Hit));
                continue;
            };
            assert_eq!(state.events.len(), 1, "{:?}", state.events);
            let event = state.events[0];
            assert_eq!(
                (event.item, event.owner, event.target, event.outcome),
                (timer, 0, 0, Outcome::Cast)
            );
            let mut replay = before.clone();
            contact(&mut replay, rules)?;
            assert_eq!(state, replay);
            let end = step + rules.defs[timer.name()].use_ms.div_ceil(16);
            // The timer travels with the receiver until the fuse expires.
            let mut moved = [racer(0, 80.), racer(1, -10.), racer(2, 30.)];
            moved[1].team = cars[1].team;
            moved[2].team = cars[2].team;
            moved[0].team = cars[0].team;
            state.tick(rules, &moved, end * 16, end.into(), 0, fixed_destination)?;
            assert_eq!(
                state.casts.iter().find(|c| c.phase == "set").unwrap().from,
                moved[0].pos
            );
            assert!(state
                .events
                .iter()
                .any(|e| e.item == timer && e.target == 0 && e.outcome == Outcome::Hit));
            let mut shield = before.clone();
            shield.cars[0].shield_until = u64::from(step) + 1;
            contact(&mut shield, rules)?;
            assert_eq!(shield.cars[0].shield_until, 0);
            assert_eq!(shield.events[0].outcome, Outcome::Blocked);
            if fly == WaterFly {
                rules.gear[0].pet_water_fly = Some(100);
                let mut both = before.clone();
                both.cars[0].shield_until = u64::from(step) + 1;
                contact(&mut both, rules)?;
                assert_eq!(both.cars[0].shield_until, 0);
                assert_eq!(both.events[0].outcome, Outcome::Blocked);
                assert!(!both.casts.iter().any(|c| c.item == timer));

                let mut pet = before;
                contact(&mut pet, rules)?;
                assert_eq!(pet.events[0].outcome, Outcome::Blocked);
                assert!(!pet.casts.iter().any(|c| c.item == timer));
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn magnet_recipient_gets_one_reward_per_attack() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (sender, item) in [(799, SuperMagnet), (1, Magnet), (856, Magnet)] {
            let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 15.)];
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                cars[2] = racer(2, 5.);
                cars[2].team = Some(2);
            }
            let bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1432, sender, 1432],
                &[cars[1].pos],
                team,
                Purpose::Grid,
            )?;
            let rules = &bank.rules;
            let seed = (1..10000)
                .find(|&seed| {
                    let mut rng = seed;
                    rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "magnet"
                })
                .ok_or("missing magnet draw")?;
            let mut state = ItemState::new(3, 1, seed);
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[1].slot, Some(item));
            cars[1].pressed = true;
            if team {
                let mut ally = state.clone();
                ally.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(ally.casts[0].target, 2);
                assert_eq!(ally.cars[2].slot, Some(Siren));
                assert_eq!(ally.cars[0].slot, None);
                // Keep the independent enemy reward and defense matrix below.
                cars[2].pos[0] = 20.;
            }
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            // Kart 856 gains a siren shield for firing a magnet. This is
            // separate from the ordinary siren awarded to the target.
            let reward = (sender == 856).then_some(SirenShield);
            if reward.is_some() {
                // Leave the cube before it respawns during the magnet pull.
                cars[1].pos = racer(1, -10.).pos;
            }
            assert_eq!(state.cars[1].slot, reward);
            assert_eq!(state.cars[0].slot, Some(Siren));
            assert_eq!(state.cars[2].slot, None);
            // Gifts use launch time. Only the gold magnet grants its owner a shield.
            assert_eq!(rules.defs[item.name()].use_ms, 3000);
            if item == SuperMagnet {
                assert_eq!(rules.defs[item.name()].life("shield"), 3000);
                assert_eq!(state.cars[1].shield_expiry(), 189);
                assert!(state
                    .casts
                    .iter()
                    .any(|c| c.phase == "shield" && c.target == 1));
            } else {
                assert_eq!(state.cars[1].shield_expiry(), 0);
            }
            for (step, ready) in [(32, false), (33, true)] {
                let mut attempt = state.clone();
                cars[0].pressed = true;
                cars[1].pressed = reward.is_some();
                attempt.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                assert_eq!(attempt.cars[0].slot, (!ready).then_some(Siren));
                assert_eq!(attempt.cars[1].slot, reward.filter(|_| !ready));
            }
            cars[0].pressed = false;
            cars[1].pressed = false;
            let def = &rules.defs[item.name()];
            let set = 1 + def.use_ms.div_ceil(16);
            state.tick(rules, &cars, set * 16, set.into(), 0, fixed_destination)?;
            assert_eq!(state.awards, if reward.is_some() { 2 } else { 1 });
            if reward.is_some() {
                cars[1].pressed = true;
                let next = set + 1;
                state.tick(rules, &cars, next * 16, next.into(), 0, fixed_destination)?;
                assert_eq!(state.cars[1].slot, None);
                assert!(state.cars[1].shield_expiry() > u64::from(next));
                assert_eq!(state.cars[0].slot, Some(Siren));
            }
            if item == SuperMagnet {
                assert_eq!(state.cars[1].shield_expiry(), 0);
                assert!(state
                    .casts
                    .iter()
                    .any(|c| c.item == item && c.phase == "disappear"));
                for special in [false, true] {
                    let mut spent = state.clone();
                    let until = u64::from(set) + 100;
                    spent.cars[0].shield_until = until;
                    if special {
                        spent.cars[0].special_shield_until = until;
                    }
                    cars[0].pressed = true;
                    spent.tick(
                        rules,
                        &cars,
                        (set + 1) * 16,
                        (set + 1).into(),
                        0,
                        fixed_destination,
                    )?;
                    cars[0].pressed = false;
                    spent.tick(
                        rules,
                        &cars,
                        (set + 63) * 16,
                        (set + 63).into(),
                        0,
                        fixed_destination,
                    )?;
                    assert!(!spent.events.iter().any(|e| e.item == item));
                    assert!(!spent.casts.iter().any(|c| c.item == item));
                    assert_eq!(spent.cars[0].shield_until, until);
                    assert_eq!(spent.cars[0].slot, None);
                    assert_eq!(spent.cars[2].slot, None);
                    assert_eq!(spent.awards, 1);
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn full_magnet_recipient_cannot_defer_the_reward_to_impact() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        let mut cars = [racer(0, 10.), racer(1, 0.)];
        cars[0].parameters.capacity = 3;
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
        }
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1432, 799],
            &[cars[0].pos; 2],
            team,
            Purpose::Grid,
        )?;
        let rules = &bank.rules;
        let mut state = ItemState::new(2, 2, 42);
        state.cars[0].slot = Some(Item::Siren);
        // Each step can claim one box. Fill both reserve slots before launch.
        for t in 0..2 {
            state.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
        }
        let full = state.cars[0].names().collect::<Vec<_>>();
        assert_eq!(full.len(), 3);
        // Drive off the boxes before they respawn during the pull.
        for car in &mut cars {
            car.pos[0] += 50.;
            car.anchor = matrix(car.pos);
        }
        state.cars[1].slot = Some(Item::SuperMagnet);
        cars[1].pressed = true;
        state.tick(rules, &cars, 32, 2, 0, fixed_destination)?;
        assert_eq!(state.cars[0].names().collect::<Vec<_>>(), full);
        cars[1].pressed = false;
        cars[0].pressed = true;
        state.tick(rules, &cars, 48, 3, 0, fixed_destination)?;
        cars[0].pressed = false;
        let def = &rules.defs[Item::SuperMagnet.name()];
        let set = 2 + def.use_ms.div_ceil(16);
        for t in [set, set + 63] {
            state.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
        }
        assert!(!state.casts.iter().any(|c| c.item == Item::SuperMagnet));
        assert!(!state.events.iter().any(|e| e.item == Item::SuperMagnet));
        assert_eq!(state.cars[0].names().collect::<Vec<_>>(), full[1..]);
        assert_eq!(state.awards, 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn coke_hits_use_the_recipients_rocket_reward() -> Result<(), String> {
    use Item::*;
    #[derive(Clone, Copy, PartialEq)]
    enum Contact {
        Normal,
        Reduced,
        Protected,
        Pet,
        Full,
    }
    use Contact::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        for (sender, shot, receiver, reward) in [
            (69, CokeRocket, 1220, Some(GoldRocket)),
            (77, CokeRocketWorldCup, 1115, Some(Oil)),
            (96, CokeRocket, 1417, Some(Magnet)),
            (69, CokeRocket, 1, None),
            (1, Rocket, 1220, Some(GoldRocket)),
            (419, GoldRocket, 1220, None),
        ] {
            let mut cars = [
                racer(0, 10.),
                racer(1, 0.),
                racer(2, if team { 5. } else { 15. }),
            ];
            if team {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
                cars[2].team = Some(2);
            }
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![receiver, sender, 1220],
                &[cars[1].pos],
                team,
                Purpose::Grid,
            )?;
            let rules = &mut bank.rules;
            let seed = (1..10000)
                .find(|&seed| {
                    let mut rng = seed;
                    rules.draws.choose(&mut rng, &cars, &cars[1]).0 == "rocket"
                })
                .ok_or("missing rocket draw")?;
            if matches!(shot, CokeRocket | CokeRocketWorldCup) {
                let mut room = ItemState::new(3, 1, seed);
                for (step, now) in [(0, 0), (31, 499), (32, 500), (33, 528)] {
                    cars[1].pressed = step == 31 || step == 32;
                    cars[1].held = cars[1].pressed;
                    room.tick_on_course(
                        rules,
                        &cars,
                        now,
                        step,
                        0,
                        &mut game::test_fixtures::NoCourse,
                    )?;
                    assert_eq!(room.cars[1].slot, (now < 500).then_some(shot));
                    assert!(room.casts.is_empty());
                    assert_eq!(room.presentation().aim(1), None);
                    if now == 500 {
                        assert_eq!(room.events[0].outcome, Outcome::Miss);
                    }
                }
            }
            // The separate story path still exercises both projectile variants.
            let mut state = ItemState::new(3, 1, seed);
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[1].slot, Some(shot));
            cars[1].pressed = true;
            if team && matches!(shot, CokeRocket | CokeRocketWorldCup) {
                let mut ally = state.clone();
                ally.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert_eq!(ally.casts[0].target, 2);
                let step = 1 + rules.defs[shot.name()].use_ms.div_ceil(16);
                cars[1].pressed = false;
                ally.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                assert_eq!(ally.events[0].target, 2);
                assert_eq!(ally.cars[2].slot, Some(GoldRocket));
                cars[1].pressed = true;
                // Keep the independent enemy reward and defense matrix below.
                cars[2].pos[0] = 20.;
            }
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[1].pressed = false;
            assert_eq!(state.cars[1].slot, None);
            assert_eq!(state.awards, 0);
            let step = 1 + rules.defs[shot.name()].use_ms.div_ceil(16);
            if let Some(gain) = reward {
                let pool = [shot.name().to_owned()];
                assert!(reachable(&pool, rules.bonuses.values()).contains(gain.name()));
            }
            let parameters = cars[0].parameters;
            for contact in [Normal, Reduced, Protected, Pet, Full] {
                if shot == GoldRocket && matches!(contact, Reduced | Pet) {
                    continue;
                }
                let mut hit = state.clone();
                cars[0].balloon = None;
                cars[0].parameters = parameters;
                rules.gear[0].pet_rocket = (contact == Pet).then_some(100);
                match contact {
                    Reduced => cars[0].balloon = Some((100, 1)),
                    Protected => hit.cars[0].shield_until = u64::from(step) + 1,
                    Full => {
                        cars[0].parameters =
                            crate::host::session::ItemParameters::new(1., 2400., 3600.)?;
                        hit.cars[0].slot = Some(Shield);
                    }
                    _ => {}
                }
                hit.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
                assert_eq!(hit.cars[0].balloon_ready > 0, contact == Reduced);
                let blocked = matches!(contact, Protected | Pet);
                let full = contact == Full;
                assert_eq!(
                    hit.events[0].outcome,
                    if blocked {
                        Outcome::Blocked
                    } else {
                        Outcome::Hit
                    }
                );
                assert_eq!(hit.events[0].target, 0);
                assert_eq!(hit.cars[0].shield_until, 0);
                let gain = reward.filter(|_| !blocked && !full);
                assert_eq!(hit.cars[0].slot, if full { Some(Shield) } else { gain });
                assert_eq!(hit.awards, u32::from(gain.is_some()));
                assert_eq!(hit.cars[2].slot, None);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn automatic_rockets_reward_the_actual_recipient() -> Result<(), String> {
    use Item::*;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for (team, sender, source, shot) in [
        (true, 1, "randomRocket", RandomRocket),
        (true, 1439, "randomRocket", GuideRocket),
        (false, 1390, "rocket", GuideRocket),
    ] {
        let mut cars = [racer(0, 20.), racer(1, 0.), racer(2, 10.)];
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(2);
        }
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![873, sender, 1220],
            &[cars[1].pos],
            team,
            Purpose::Grid,
        )?;
        // Supply the visibility fixture from the pack without changing draws.
        bank.load_items(&mut client, vec![TigerGhost.name().into()])?;
        let rules = &mut bank.rules;
        // Rocket resistance is specific to direct shots. It must not
        // follow the recipient reward alias.
        rules.gear[0].pet_rocket = Some(100);
        assert_eq!(rules.bonuses[&873].chance["rocket"], 40);
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[1]).0 == source
            })
            .ok_or("missing rocket draw")?;
        if team {
            // A queued automatic shot must survive use of the shield in front.
            let mut queued = ItemState::new(3, 1, seed);
            queued.cars[1].slot = Some(Shield);
            queued.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert!(queued.cars[1].names().eq([Shield.name(), shot.name()]));
            cars[1].pressed = true;
            queued.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            assert!(queued.cars[1].names().eq([shot.name()]));
            cars[1].pressed = false;
        }
        let mut state = ItemState::new(3, 1, seed);
        state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = true;
        let start = if team {
            1
        } else {
            // The nearer kart takes the aimed shot. Firing it grants
            // a guided shot which targets the leader instead.
            assert_eq!(state.cars[1].slot, Some(LockdownRocket));
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            assert_eq!(state.events[0].target, 2);
            cars[1].pressed = false;
            state.tick(rules, &cars, 32, 2, 0, fixed_destination)?;
            cars[1].pressed = true;
            // Awarded at 16 ms. On the 16 ms clock the first usable step is 33.
            let mut early = state.clone();
            early.tick(rules, &cars, 512, 32, 0, fixed_destination)?;
            assert_eq!(early.cars[1].slot, Some(shot));
            assert!(early.events.iter().all(|event| event.item != shot));
            33
        };
        assert_eq!(state.cars[1].slot, Some(shot));
        // Rank-based rockets still target the leader while hidden.
        let mut hidden = state.clone();
        hidden.ready[0] = u64::MAX; // Keep the respawning box out of both shots.
        hidden.cars[0].slot = Some(TigerGhost);
        cars[0].pressed = true;
        cars[1].pressed = false;
        cars[2].distance = -5.;
        hidden.tick(rules, &cars, start * 16, start.into(), 0, fixed_destination)?;
        cars[0].pressed = false;
        let hide = start + rules.defs[TigerGhost.name()].use_ms.div_ceil(16);
        hidden.tick(rules, &cars, hide * 16, hide.into(), 0, fixed_destination)?;
        assert!(hidden.presentation().hidden(1, 0));
        let mut visible = hidden.clone();
        cars[1].pressed = true;
        hidden.tick(
            rules,
            &cars,
            (hide + 1) * 16,
            (hide + 1).into(),
            0,
            fixed_destination,
        )?;
        assert!(hidden.cars[1].slot.is_none());
        assert!(hidden
            .events
            .iter()
            .any(|e| e.item == shot && e.target == 0 && e.outcome == Outcome::Cast));
        visible.tick(rules, &cars, 9008, 563, 0, fixed_destination)?;
        assert!(!visible.presentation().hidden(1, 0));
        assert!(visible
            .events
            .iter()
            .any(|e| e.item == shot && e.target == 0 && e.outcome == Outcome::Cast));
        cars[2].distance = 10.;
        for ally_leads in [false, true] {
            if ally_leads && !team {
                continue;
            }
            let mut field = cars.each_ref().map(|c| Racer {
                team: c.team,
                pressed: c.pressed,
                ..racer(c.slot, c.distance)
            });
            if ally_leads {
                field[2].distance = 50.;
                // Guided shots cannot substitute the runner-up. Random
                // shots need every opponent behind the shooter to miss.
                if shot == RandomRocket {
                    field[0].distance = -5.;
                }
            } else {
                field[1].distance = 50.;
            }
            let mut miss = state.clone();
            miss.cars[0].shield_until = 100;
            let mut fire = start;
            if ally_leads {
                // Collect a reserve item before firing to check slot order.
                field[1].pressed = false;
                miss.ready[0] = 0;
                miss.tick(
                    rules,
                    &field,
                    start * 16,
                    start.into(),
                    0,
                    fixed_destination,
                )?;
                field[1].pressed = true;
                fire += 1;
            }
            let reserve = miss.cars[1].names().nth(1);
            assert_eq!(reserve.is_some(), ally_leads);
            let before = (miss.casts.len(), miss.awards, miss.rng);
            miss.tick(rules, &field, fire * 16, fire.into(), 0, fixed_destination)?;
            assert!(miss.cars[1].names().eq(reserve));
            assert_eq!(miss.cars[0].shield_until, 100);
            assert_eq!((miss.casts.len(), miss.awards, miss.rng), before);
            assert_eq!(miss.events.len(), 1);
            let e = &miss.events[0];
            assert_eq!((e.item, e.outcome, e.cast), (shot, Outcome::Miss, None));
            assert_eq!((e.owner, e.target), (1, 1));
        }
        state.tick(rules, &cars, start * 16, start.into(), 0, fixed_destination)?;
        cars[1].pressed = false;
        assert_eq!(state.cars[1].slot, None);
        assert_eq!(state.cars[0].slot, None);
        let step = start + rules.defs[shot.name()].use_ms.div_ceil(16);
        for (shield, balloon) in [(false, false), (false, true), (true, true)] {
            let mut hit = state.clone();
            if shield {
                hit.cars[0].shield_until = u64::from(step) + 1;
            }
            cars[0].balloon = balloon.then_some((100, 1));
            hit.tick(rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            let outcome = if shield {
                Outcome::Blocked
            } else {
                Outcome::Hit
            };
            assert!(hit
                .events
                .iter()
                .any(|e| e.item == shot && e.target == 0 && e.outcome == outcome));
            assert_eq!(hit.cars[0].shield_until, 0);
            assert_eq!(hit.cars[0].balloon_ready > 0, balloon && !shield);
            assert_eq!(hit.cars[0].slot, (!shield).then_some(Booster));
            assert_eq!(hit.cars[2].slot, None);
            assert_eq!(hit.awards, state.awards + u32::from(!shield));
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA, P1141, P1243, P1616 and P2626"]
fn area_ufo_uses_the_rank_pool_and_the_recipients_bonus() -> Result<(), String> {
    for (v, weight) in [(872, 0), (1141, 4), (1243, 5), (1616, 2), (2626, 0)] {
        check_area_ufo(v, weight)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn area_ufo_can_be_loaded_without_adding_a_normal_pickup() -> Result<(), String> {
    check_area_ufo(3563, 0)
}

fn check_area_ufo(v: u32, weight: usize) -> Result<(), String> {
    let data = std::env::var_os(format!("OPENKART_TEST_P{v}_DATA")).ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut cars = [racer(0, 0.), racer(1, 350.), racer(2, 380.)];
    cars[2].distance = 100.;
    let mut bank = RaceItems::field_for_grid(
        &mut client,
        "village_R01",
        vec![1; 3],
        &[cars[0].pos],
        false,
        Purpose::Story,
    )?;
    let item = Item::AreaUfo;
    assert_eq!(
        bank.rules.draws.tiers[2]
            .iter()
            .filter(|k| *k == item.name())
            .count(),
        weight
    );
    let mut start = ItemState::new(3, 1, 42);
    if weight == 0 {
        assert!(!bank.rules.draws.names().any(|name| name == item.name()));
        bank.load_items(&mut client, vec![item.name().into()])?;
        start.cars[0].slot = Some(item);
        start.ready[0] = 1000;
    } else {
        start.rng = (0..10000)
            .find(|&seed| bank.rules.draws.choose(&mut { seed }, &cars, &cars[0]).0 == item.name())
            .ok_or("unreachable midrank item")?;
        start.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
    }
    assert_eq!(start.cars[0].slot, Some(item));
    let rules = &mut bank.rules;
    let d = &rules.defs[item.name()];
    assert_eq!(
        (
            d.use_ms,
            d.affect_ms,
            d.life("bonus"),
            d.life("post"),
            d.life("area"),
            d.life("guard")
        ),
        (1500, 3000, 3000, 500, 1000, 100)
    );
    assert_eq!((d.radius, d.blast), (10., 10.));
    cars[0].pressed = true;
    start.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
    assert_eq!(start.cars[0].slot, None);
    assert_eq!(start.casts[0].target, 1);
    cars[0].pressed = false;
    for focus in 0..3 {
        bank.media.focus = focus;
        bank.media.last_sound = None;
        bank.media.cues.clear();
        bank.media.accept_view(start.presentation(), 16);
        let expected = ["areaUfo:owner", "areaUfo:target", ""][focus];
        assert_eq!(
            bank.media
                .cues
                .iter()
                .filter(|k| k.starts_with("areaUfo"))
                .count(),
            usize::from(focus != 2)
        );
        if focus != 2 {
            assert!(bank.media.cues.iter().any(|k| k == expected));
        }
        bank.media.cues.clear();
        bank.media.accept_view(start.presentation(), 16);
        assert!(bank.media.cues.is_empty());
    }
    let mut nearby = field();
    nearby[0].pos = nearby[1].pos;
    nearby[2].pos = [100.; 3];
    let mut area = start.clone();
    area.tick(rules, &nearby, 1520, 95, 0, fixed_destination)?;
    assert!(area
        .casts
        .iter()
        .any(|c| c.phase == "area" && c.target == 0 && c.end == 2520));
    rules.gear[1].headband = 100;
    rules.gear[1].pet_rocket = Some(100);
    start.cars[1].shield_until = 500;
    for (bonus, protected, phase) in [
        (0, false, "hit"),
        (100, false, "bonus"),
        (100, true, "guard"),
    ] {
        let mut state = start.clone();
        rules.gear[1].lucci_ufo = bonus;
        if protected {
            state.cars[1].special_shield_until = 500;
        }
        let rng = state.rng;
        state.tick(rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert!(!state.casts[0].hit);
        let actions = state.tick(rules, &cars, 1520, 95, 0, fixed_destination)?;
        assert_eq!(state.casts[0].phase, phase);
        assert_eq!(state.awards, u32::from(phase == "bonus"));
        assert_eq!(state.cars[1].shield_until, 500);
        assert_eq!(
            state.rng,
            if protected {
                rng
            } else {
                rng.wrapping_mul(1664525).wrapping_add(1013904223)
            }
        );
        if protected {
            assert!(actions.is_empty());
            assert_eq!(state.casts[0].end, 1620);
            continue;
        }
        assert_eq!(actions.len(), 1);
        assert_eq!(state.casts[0].end, 4520);
        state.tick(rules, &cars, 4528, 283, 0, fixed_destination)?;
        assert_eq!(state.casts[0].phase, "post");
        state.tick(rules, &cars, 5040, 315, 0, fixed_destination)?;
        assert!(state.casts.is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ufo_headband_shortens_drag_then_plays_once() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        let mut cars = [racer(0, 0.), racer(1, 350.), racer(2, 300.)];
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
            cars[2].team = Some(1);
        }
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1, 724, 1],
            &[cars[0].pos],
            team,
            Purpose::Grid,
        )?;
        bank.load_items(&mut client, vec!["emp".into()])?;
        let rules = &mut bank.rules;
        let seed = (1..10000)
            .find(|&seed| rules.draws.choose(&mut { seed }, &cars, &cars[0]).0 == "ufo")
            .unwrap();
        for (band, bonus) in [(100, 0), (100, 100), (0, 0), (0, 100)] {
            rules.gear[0].headband = 100 - band;
            rules.gear[1].headband = band;
            rules.gear[1].lucci_ufo = bonus;
            rules.gear[1].pet_water_fly = Some(100);
            let mut state = ItemState::new(3, 1, seed);
            cars[0].pressed = false;
            state.tick(rules, &cars, 0, 0, 0, fixed_destination)?;
            assert_eq!(state.cars[0].slot, Some(Item::Ufo));
            cars[0].pressed = true;
            if team {
                let mut ally_first = state.clone();
                cars[2].distance = 400.;
                ally_first.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
                assert!(ally_first.casts.is_empty());
                assert_eq!(ally_first.cars[0].slot, None);
                assert_eq!(ally_first.events[0].outcome, Outcome::Miss);
                cars[2].distance = 300.;
            }
            state.tick(rules, &cars, 16, 1, 0, fixed_destination)?;
            cars[0].pressed = false;
            state.cars[1].shield_until = 500;
            let mut special = state.clone();
            special.cars[1].special_shield_until = 500;
            special.tick(rules, &cars, 1520, 95, 0, fixed_destination)?;
            assert_eq!(special.events[0].outcome, Outcome::Blocked);
            assert_eq!(special.cars[1].shield_until, 500);
            assert_eq!(special.awards, 0);
            // Start the dispel branch with a ready EMP. Replacing the reward
            // after impact would inherit its 500 ms slot deadline.
            let mut dispelled = state.clone();
            dispelled.cars[1].slot = Some(Item::Emp);
            dispelled.tick(rules, &cars, 1520, 95, 0, fixed_destination)?;
            state.tick(rules, &cars, 1520, 95, 0, fixed_destination)?;
            let phase = if bonus == 100 { "bonus" } else { "hit" };
            let c = &state.casts[0];
            assert_eq!((c.phase, c.target), (phase, 1));
            assert_eq!(c.end - c.impact, if band == 100 { 1701 } else { 3000 });
            assert_eq!(state.cars[1].shield_until, 500);
            assert_eq!(state.cars[1].slot, Some(Item::Shield));
            // Dispel the active drag before the scheduled headband effect.
            assert_eq!(dispelled.casts[0].phase, phase);
            cars[1].pressed = true;
            dispelled.tick(rules, &cars, 1536, 96, 0, fixed_destination)?;
            cars[1].pressed = false;
            assert!(dispelled
                .events
                .iter()
                .any(|e| e.item == Item::Emp && e.outcome == Outcome::Cast));
            for t in [128, 202] {
                dispelled.tick(rules, &cars, t * 16, t.into(), 0, fixed_destination)?;
                assert!(
                    !dispelled
                        .presentation()
                        .active
                        .iter()
                        .any(|v| v.item == Item::Ufo && v.phase != "post"),
                    "{t} {:?}",
                    dispelled.presentation().active
                );
            }
            let mut replay = state.clone();
            for run in [&mut state, &mut replay] {
                run.tick(rules, &cars, 3216, 201, 0, fixed_destination)?;
                assert_eq!(run.casts[0].phase, phase);
                run.tick(rules, &cars, 3232, 202, 0, fixed_destination)?;
                assert_eq!(
                    run.casts[0].phase,
                    if band == 100 { "headband" } else { phase }
                );
                assert!(run.events.is_empty());
                // One shield from the receiving kart, plus any character bonus.
                assert_eq!(run.awards, 1 + bonus / 100);
                if band == 100 {
                    run.tick(rules, &cars, 4736, 296, 0, fixed_destination)?;
                    assert!(run.casts.is_empty());
                    assert_eq!(run.cars[1].names().count(), 1);
                }
            }
            assert_eq!(state, replay);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_persistent_protection_keeps_the_original_recipient_clock() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let mut bank = bank(&mut client)?;
    for (item, life) in [
        (Item::Angel, 4000u32),
        (Item::GoldShield, 2500),
        (Item::ProtectShield, 4000),
    ] {
        let mut cars = field();
        let mut game = ItemState::new(3, 1, 42);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        let media = &mut bank.media;
        media.last_sound = None;
        media.poses[0] = cars[0].anchor;
        let key = format!("{}-hit", item.name());
        for now in [0, 496, 512, life.div_ceil(16) * 16] {
            game.tick(
                &bank.rules,
                &cars,
                now,
                (now / 16).into(),
                0,
                fixed_destination,
            )?;
            cars[0].pressed = false;
            let view = game.presentation();
            media.accept_view(view.clone(), now);
            if now == 0 {
                assert_eq!(
                    media.cues,
                    [item.name().to_owned(), format!("{key}:target")]
                );
                media.cues.clear();
            }
            media.accept_view(view, now);
            assert!(media.cues.is_empty());
            let start = media.placement(&key, 0, now).and_then(|(_, at)| at);
            assert_eq!(start, (now < life).then_some(0), "{item:?} {now}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_team_angel_filters_converted_devil_at_launch() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for swapped in [false, true] {
        let mut cars = field();
        for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
            car.team = Some(team);
        }
        let (devil, angel) = if swapped {
            cars.swap(0, 1);
            cars[0].slot = 0;
            cars[1].slot = 1;
            (1, 0)
        } else {
            (0, 1)
        };
        // Keep kart, pose and pickup order with each driver when swapping seats.
        let mut karts = vec![1; 3];
        karts[devil] = 1511;
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            karts,
            &[cars[angel].pos, cars[devil].pos],
            true,
            Purpose::Grid,
        )?;
        let mut picked = ItemState::new(3, 2, 1870);
        picked.tick(&bank.rules, &cars, 0, 0, 0, fixed_destination)?;
        assert_eq!(picked.cars[devil].slot, Some(Item::NewDevil));
        assert_eq!(picked.cars[angel].slot, Some(Item::Angel));
        for (devil_step, angel_step) in [(2, 1), (1, 1), (1, 2)] {
            let mut game = picked.clone();
            for step in [1, 2] {
                cars[devil].pressed = step == devil_step;
                cars[angel].pressed = step == angel_step;
                game.tick(
                    &bank.rules,
                    &cars,
                    step * 16,
                    step.into(),
                    0,
                    fixed_destination,
                )?;
            }
            let view = game.presentation();
            for (owner, item) in [(devil, Item::NewDevil), (angel, Item::Angel)] {
                assert_eq!(
                    view.cues
                        .iter()
                        .filter(|e| e.owner == owner && e.item == Some(item) && e.phase == "use")
                        .count(),
                    1
                );
            }
            let recipients: Vec<_> = game
                .casts
                .iter()
                .filter(|c| c.item == Item::NewDevil && c.phase == "pre")
                .map(|c| c.target)
                .collect();
            let expected = if devil_step < angel_step {
                vec![angel, 2]
            } else {
                vec![]
            };
            assert_eq!(
                recipients, expected,
                "swapped={swapped} devil={devil_step} angel={angel_step}"
            );
        }
    }
    Ok(())
}

mod emp;

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn rocket_pair_never_grants_resistance_in_either_pack() -> Result<(), String> {
    for version in [872, 3563] {
        let data =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing pack")?;
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        for teams in [false, true] {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![85, 85],
                &[[1000.; 3]],
                teams,
                Purpose::Grid,
            )?;
            let rules = &mut bank.rules;
            assert_eq!(rules.bonuses[&85].chance.get("useTwoRocket"), Some(&100));
            assert!(!rules.bonuses[&85].chance.contains_key("rocket"));
            let original = rules_fingerprint(rules, &bank.motion)?;
            let chance = &mut rules.bonuses.get_mut(&85).unwrap().chance;
            chance.insert("rocket".into(), 100);
            assert_ne!(original, rules_fingerprint(rules, &bank.motion)?);
            rules.bonuses.get_mut(&85).unwrap().chance.remove("rocket");
            let mut cars = [racer(0, 20.), racer(1, 0.)];
            if teams {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
            }
            let mut game = ItemState::new(2, 1, 42);
            game.cars[1].slot = Some(Item::Rocket);
            cars[1].pressed = true;
            game.tick_on_course(rules, &cars, 0, 0, 0, &mut game::test_fixtures::NoCourse)?;
            assert_eq!(game.casts.len(), 1, "P{version}");
            assert_eq!(
                game.events
                    .iter()
                    .filter(|e| e.outcome == Outcome::Miss)
                    .count(),
                1,
                "P{version}"
            );
            cars[1].pressed = false;
            let step = rules.defs["rocket"].use_ms.div_ceil(16);
            game.tick_on_course(
                rules,
                &cars,
                step * 16,
                step.into(),
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
            assert!(
                game.events
                    .iter()
                    .any(|e| e.item == Item::Rocket && e.target == 0 && e.outcome == Outcome::Hit),
                "P{version}: {:?}",
                game.events
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn optional_media_preserves_definitions_and_hit_motion() -> Result<(), String> {
    for version in [872, 3563] {
        let data =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing pack")?;
        let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
        for teams in [false, true] {
            let mut load = |purpose| -> Result<_, String> {
                let mut bank = RaceItems::field_for_grid(
                    &mut client,
                    "village_R01",
                    vec![1; 3],
                    &[[0.; 3]],
                    teams,
                    purpose,
                )?;
                if version == 3563 {
                    bank.load_all_gear(&mut client)?;
                }
                Ok(bank)
            };
            let grid = load(Purpose::Grid)?;
            let story = load(Purpose::Story)?;
            assert!(grid.media.models.is_empty() && grid.media.sounds.is_empty());
            assert!(!story.media.models.is_empty() && !story.media.sounds.is_empty());
            let expected = rules_fingerprint(&grid.rules, &grid.motion)?;
            let actual = rules_fingerprint(&story.rules, &story.motion)?;
            assert!(expected == actual, "P{version} teams={teams}");
            #[cfg(feature = "desktop")]
            {
                let display = load(Purpose::Display)?;
                assert!(display.motion.0.is_empty());
                assert!(!display.media.models.is_empty() && !display.media.sounds.is_empty());
                // Hold the simulation motion constant while comparing the display's definitions.
                assert!(expected == rules_fingerprint(&display.rules, &grid.motion)?);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn lightning_use_and_warnings_start_together_in_race_order() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let bank = bank(&mut client)?;
    let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
    let mut cars = field();
    game.cars[1].slot = Some(Item::Thunderbolt);
    for step in 1..=195 {
        let now = step * 16;
        cars[1].pressed = step == 1;
        game.tick(&bank.rules, &cars, now, step.into(), 0, fixed_destination)?;
        let view = game.presentation();
        let stages = view
            .active
            .iter()
            .filter(|c| c.item == Item::Thunderbolt)
            .map(|c| (c.phase.as_str(), c.target, c.at, c.until))
            .collect::<Vec<_>>();
        let mut expected = vec![];
        if now < 516 {
            expected.push(("use", 1, 16, 516));
        }
        for target in [2, 0] {
            if now < 1016 {
                expected.push(("warn", target, 16, 1016));
            } else if now < 1616 {
                expected.push(("pre", target, 1016, 1616));
            } else if now < 3116 {
                expected.push(("hit", target, 1616, 3116));
            }
        }
        assert_eq!(stages, expected, "t={now}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn scanner_starts_on_press_and_ghost_after_use() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing fixture")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    let bank = bank(&mut client)?;
    let mut cars = field();
    for (car, team) in cars.iter_mut().zip([1, 2, 1]) {
        car.team = Some(team);
    }
    let mut game = ItemState::new(3, bank.rules.cubes.len(), 42);
    game.cars[2].slot = Some(Item::Scanning);
    game.cars[1].slot = Some(Item::TigerGhost);
    for step in 1..=501 {
        let now = step * 16;
        cars[1].pressed = step == 1;
        cars[2].pressed = step == 1;
        game.tick_on_course(
            &bank.rules,
            &cars,
            now,
            step.into(),
            0,
            &mut game::test_fixtures::NoCourse,
        )?;
        let view = game.presentation();
        for stage in &view.active {
            let (at, until) = match (stage.item, stage.phase.as_str()) {
                (Item::Scanning | Item::TigerGhost, "use") => (16, 516),
                (Item::TigerGhost, "hit") => (516, 7516),
                (Item::Scanning, "hit") => (16, 8016),
                _ => panic!("unexpected {:?} {}", stage.item, stage.phase),
            };
            assert_eq!((stage.at, stage.until), (at, until));
        }
        for slot in [0, 2] {
            assert_eq!(
                view.scanned(slot).is_some(),
                now < 8016,
                "scan {slot} at {now}"
            );
            assert_eq!(
                view.hidden(slot, 1),
                (516..7516).contains(&now),
                "ghost at {now}"
            );
        }
        assert!(view.scanned(1).is_none());
    }
    // Story time can be offset from the simulation tick grid.
    let mut offset = ItemState::new(3, bank.rules.cubes.len(), 42);
    offset.cars[2].slot = Some(Item::Scanning);
    for now in [1512u32, 9504, 9512] {
        cars[2].pressed = now == 1512;
        offset.tick(
            &bank.rules,
            &cars,
            now,
            (now / 16).into(),
            0,
            fixed_destination,
        )?;
        assert_eq!(offset.presentation().scanned(0).is_some(), now < 9512);
    }
    Ok(())
}

/// A fixed landing point isolates inventory handling from terrain tests.
struct InventoryCourse;

impl game::ItemCourse for InventoryCourse {
    fn ahead(&mut self, owner: usize, distance: f64) -> Result<Point, &'static str> {
        fixed_destination(owner, distance)
    }

    fn cloud_frame(&mut self, _: usize) -> Result<[f64; 9], &'static str> {
        Ok([0., 0., 0., 0., 0., 1., 0., 1., 0.])
    }

    fn traps(
        &mut self,
        _: usize,
        _: &Racer,
        _: Item,
    ) -> Result<Option<Vec<game::TrapSite>>, &'static str> {
        Ok(Some(vec![game::TrapSite {
            point: [0., -2., 0.],
            normal: [0., 0., 1.],
            launch: None,
            fixed: None,
        }]))
    }
}

/// Injected inventory-only coverage: each ready slot is assigned directly,
/// the course uses a fixed landing point, kart conversions are disabled and
/// only two ticks are run. This checks one-press consumption and authored
/// variant binding; it is not evidence of natural drop reachability.
///
/// Real P3563 cloud sources are checked separately by
/// `p3563_story_item_evidence_matches_catalog` and
/// `p3563_grid_cloud_sources_cover_natural_states`. Cloud, RainbowCloud and
/// RainbowCloud2 have no natural P3563 source and remain marked as
/// injection-only here.
#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn pack_inventory_consumes_one_press_and_binds_the_selected_variant() -> Result<(), String> {
    use Item::*;
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let items = [
        WaterBomb,
        CokeBomb,
        SnowBomb,
        InfectedBomb,
        PrisonBomb,
        PumpkinBomb,
        TimeBomb,
        TimeCokeBomb,
        TimeInfectedBomb,
        TimeSnowBomb,
        Banana,
        BigBanana,
        Oil,
        ForceZone,
        Barricade,
        AbyssBarricade,
        Siren,
        SirenShield,
        Devil,
        NewDevil,
        Angel,
        GoldShield,
        ProtectShield,
        SlotLock,
        Booster,
        AnimalBooster,
        Cloud,
        DarkCloud,
        RainbowCloud,
        Cloud2,
        DarkCloud2,
        RainbowCloud2,
    ];
    for teams in [false, true] {
        for room in [false, true] {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1; 3],
                &[[1000.; 3]],
                teams,
                if room { Purpose::Grid } else { Purpose::Story },
            )?;
            // Exclude kart conversions from both paths.
            bank.rules.karts.fill(u16::MAX);
            bank.load_items(
                &mut client,
                items.iter().map(|i| i.name().to_owned()).collect(),
            )?;
            for item in items {
                let name = item.name();
                if !item.booster() {
                    let def = &bank.rules.defs[name];
                    def.validate(item)?;
                    // Grid deliberately omits presentation assets.
                    if !room {
                        assert!(model_columns(&mut client, &bank, name)? > 0, "{name}");
                    }
                    if item.cloud() {
                        assert_eq!(def.use_ms, 666);
                        assert_eq!(def.life("disappear"), 666);
                        assert_eq!(
                            def.life("set"),
                            if item.cloud_profile().is_some() {
                                10000
                            } else {
                                30000
                            }
                        );
                    }
                }
                let mut state = if room {
                    ItemState::for_grid([101, 102, 103], bank.rules.cubes.len(), 42)
                } else {
                    ItemState::new(3, bank.rules.cubes.len(), 42)
                };
                // Injection only; natural drop tests live in the P3563 tests above.
                state.cars[1].slot = Some(item);
                let mut cars = field();
                for car in &mut cars {
                    car.team = teams.then_some(car.slot % 2);
                }
                cars[1].pressed = true;
                let tick = |state: &mut ItemState, cars: &[Racer], step: u64| {
                    let now = step as u32 * 16;
                    if room {
                        state.tick_on_course(&bank.rules, cars, now, step, 0, &mut InventoryCourse)
                    } else {
                        state.tick(&bank.rules, cars, now, step, 0, fixed_destination)
                    }
                };
                let actions = tick(&mut state, &cars, 1)?;
                assert_eq!(
                    state.cars[1].slot, None,
                    "{name}, teams={teams}, room={room}"
                );
                // Slot 1 has no teammate here, so even Angel has just one recipient.
                let casts = state
                    .events
                    .iter()
                    .filter(|e| e.outcome == Outcome::Cast)
                    .map(|e| (e.item, e.owner))
                    .collect::<Vec<_>>();
                assert_eq!(casts, [(item, 1)], "{name}, teams={teams}, room={room}");
                match item {
                    Booster => assert!(matches!(actions.as_slice(), [Action::Boost(1, 2400)])),
                    AnimalBooster => {
                        assert!(matches!(actions.as_slice(), [Action::AnimalBoost(1, 3600)]))
                    }
                    _ => assert!(state.casts.iter().any(|c| c.item == item), "{name}"),
                }
                cars[1].pressed = false;
                tick(&mut state, &cars, 2)?;
                assert!(
                    !state.events.iter().any(|e| e.outcome == Outcome::Cast),
                    "{name}"
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_optional_media_preserves_definitions_and_hit_motion() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing P3563 package")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut load = |purpose| -> Result<_, String> {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1; 3],
                &[[0.; 3]],
                teams,
                purpose,
            )?;
            bank.load_all_gear(&mut client)?;
            Ok(bank)
        };
        let grid = load(Purpose::Grid)?;
        let story = load(Purpose::Story)?;
        assert!(grid.media.models.is_empty() && grid.media.sounds.is_empty());
        assert!(!story.media.models.is_empty() && !story.media.sounds.is_empty());
        let expected = rules_fingerprint(&grid.rules, &grid.motion)?;
        let actual = rules_fingerprint(&story.rules, &story.motion)?;
        assert!(expected == actual, "P3563 teams={teams}");
        #[cfg(feature = "desktop")]
        {
            let display = load(Purpose::Display)?;
            assert!(display.motion.0.is_empty());
            assert!(!display.media.models.is_empty() && !display.media.sounds.is_empty());
            assert!(expected == rules_fingerprint(&display.rules, &grid.motion)?);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_rocket_pair_never_grants_resistance() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing P3563 package")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut cars = [racer(0, 20.), racer(1, 0.)];
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
        }
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![85, 85],
            &[cars[1].pos],
            teams,
            Purpose::Grid,
        )?;
        let rules = &mut bank.rules;
        assert_eq!(rules.bonuses[&85].chance.get("useTwoRocket"), Some(&100));
        assert!(!rules.bonuses[&85].chance.contains_key("rocket"));
        let original = rules_fingerprint(rules, &bank.motion)?;
        let chance = &mut rules.bonuses.get_mut(&85).unwrap().chance;
        chance.insert("rocket".into(), 100);
        assert_ne!(original, rules_fingerprint(rules, &bank.motion)?);
        rules.bonuses.get_mut(&85).unwrap().chance.remove("rocket");

        let mut found = None;
        for seed in 0..100_000 {
            let mut game = ItemState::new(2, bank.rules.cubes.len(), seed);
            game.tick_on_course(
                &bank.rules,
                &cars,
                0,
                0,
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
            if game.cars[1].slot == Some(Item::Rocket) {
                found = Some(game);
                break;
            }
        }
        let mut game = found.ok_or_else(|| format!("no natural rocket pickup teams={teams}"))?;
        // Ordinary rooms wait 500 ms after pickup before the front slot is usable.
        for step in 1..=32u64 {
            game.tick_on_course(
                &bank.rules,
                &cars,
                (step * 16) as u32,
                step,
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
        }
        cars[1].pressed = true;
        game.tick_on_course(
            &bank.rules,
            &cars,
            33 * 16,
            33,
            0,
            &mut game::test_fixtures::NoCourse,
        )?;
        assert_eq!(game.casts.len(), 1, "P3563 teams={teams}");
        assert_eq!(
            game.events
                .iter()
                .filter(|event| event.outcome == Outcome::Miss)
                .count(),
            1,
            "P3563 teams={teams}"
        );
        cars[1].pressed = false;
        let use_ms = bank.rules.defs["rocket"].use_ms;
        let cast_impact = u64::from(33 * 16 + use_ms);
        assert_eq!(
            u64::from(game.casts[0].impact),
            cast_impact,
            "P3563 teams={teams}"
        );
        let hit_step = cast_impact.div_ceil(16);
        assert!(hit_step > 33, "P3563 teams={teams}");
        for step in 34..hit_step {
            game.tick_on_course(
                &bank.rules,
                &cars,
                (step * 16) as u32,
                step,
                0,
                &mut game::test_fixtures::NoCourse,
            )?;
            assert!(
                !game.events.iter().any(|event| {
                    event.item == Item::Rocket && event.target == 0 && event.outcome == Outcome::Hit
                }),
                "P3563 rocket hit early at step {step}, use_ms={use_ms}"
            );
        }
        game.tick_on_course(
            &bank.rules,
            &cars,
            (hit_step * 16) as u32,
            hit_step,
            0,
            &mut game::test_fixtures::NoCourse,
        )?;
        assert!(
            game.events.iter().any(|event| {
                event.item == Item::Rocket && event.target == 0 && event.outcome == Outcome::Hit
            }),
            "P3563 rocket missed expected hit step {hit_step}, use_ms={use_ms}: {:?}",
            game.events
        );
    }
    Ok(())
}

fn p3563_check_emp_window(
    state: &ItemState,
    rules: &ItemRules,
    cars: &[Racer],
    owner: usize,
    pressed_at: u32,
    cleared: bool,
) -> Result<(), String> {
    let mut probe = state.clone();
    for elapsed in [0, 499, 500, 1499, 1500] {
        let now = pressed_at + elapsed;
        if elapsed != 0 {
            probe.tick(rules, cars, now, u64::from(now / 16), 0, fixed_destination)?;
        }
        let view = probe.presentation();
        let stages: Vec<_> = view
            .active
            .iter()
            .filter(|cast| cast.item == Item::Emp)
            .map(|cast| {
                (
                    cast.phase.as_str(),
                    cast.owner,
                    cast.target,
                    cast.at,
                    cast.until,
                )
            })
            .collect();
        let mut expected = vec![];
        if elapsed < 500 {
            expected.push(("use", owner, owner, pressed_at, pressed_at + 500));
        }
        if cleared && elapsed < 1500 {
            expected.push(("hit", owner, owner, pressed_at, pressed_at + 1500));
        }
        assert_eq!(stages, expected, "EMP at {now} ms");
    }
    Ok(())
}

/// P3563 branch of the cross-pack EMP/area-UFO state check. `areaUfo` has no
/// ordinary P3563 draw entry and `emp` is explicitly loaded alongside it; this
/// test assigns their slots directly to isolate state clocks and defenses.
/// It uses the non-room `tick` path, whereas ordinary rooms (`tick_on_course`)
/// apply a 500 ms pickup delay before a drawn slot can be used, so this is not
/// a natural-drop or ordinary-room timing claim.
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_ordinary_and_area_emp() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing P3563 package")?;
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1; 3],
            &[[1000.; 3]],
            teams,
            Purpose::Grid,
        )?;
        bank.load_items(
            &mut client,
            vec!["areaUfo".into(), "ufo".into(), "emp".into()],
        )?;
        for step in [1, 63, 95, 96] {
            let mut cars = field();
            if teams {
                cars[0].team = Some(1);
                cars[1].team = Some(1);
                cars[2].team = Some(2);
            }
            let mut state = ItemState::new(3, 1, 42);
            state.cars[0].slot = Some(Item::Ufo);
            state.cars[1].slot = Some(Item::AreaUfo);
            state.cars[2].slot = Some(Item::Emp);
            for tick in 1..=129 {
                cars[0].pressed = tick == 1;
                cars[1].pressed = tick == 1;
                cars[2].pressed = tick == step;
                state.tick(
                    &bank.rules,
                    &cars,
                    tick * 16,
                    tick.into(),
                    0,
                    fixed_destination,
                )?;
                if tick < step {
                    assert!(state
                        .casts
                        .iter()
                        .any(|cast| cast.item == Item::Ufo && cast.hit == (tick >= 95)));
                } else {
                    assert!(!state.casts.iter().any(|cast| cast.item == Item::Ufo));
                }
                if tick == step {
                    cars.iter_mut().for_each(|car| car.pressed = false);
                    p3563_check_emp_window(&state, &bank.rules, &cars, 2, tick * 16, true)?;
                }
                if tick == 95 {
                    assert_eq!(
                        state
                            .events
                            .iter()
                            .any(|event| event.item == Item::Ufo && event.outcome == Outcome::Hit),
                        step == 96
                    );
                }
            }
            assert!(!state.casts.iter().any(|cast| cast.item == Item::Ufo));
            assert!(state
                .casts
                .iter()
                .any(|cast| cast.item == Item::AreaUfo && cast.target == 2 && cast.phase == "hit"));
            assert!(state.casts.iter().any(|cast| cast.item == Item::AreaUfo
                && cast.target == 0
                && cast.phase == "area"));
        }
    }
    Ok(())
}
