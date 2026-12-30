//! Shared item pack tables for races and missions. Callers choose the mode,
//! the draw pool and whether to load starting items for the selected karts.
use crate::assets::{
    document, read_pack_document, required, rows, table_attr as attr, token, Client,
};
use openkart_rules::race_items::{validation, Bonus, Draws, Item, ItemMode};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod definition;
pub(crate) mod draw;
mod gear;
mod opening;
pub(crate) use gear::{Rider, RiderTable};

pub(crate) struct ItemTables {
    pub focus_opening: bool,
    pub mode: ItemMode,
    pub bonuses: BTreeMap<u16, Bonus>,
    pub accessories: RiderTable,
    pub unresolved_rewards: UnresolvedRewards,
}

impl ItemTables {
    #[cfg(all(test, feature = "desktop"))]
    pub(crate) fn water_fly_sender(
        client: &mut Client<'_>,
        teams: bool,
        target: Item,
    ) -> Result<u16, String> {
        let game = if teams { "ItemTeam" } else { "ItemIndi" };
        Self::load(client, "village_R01", game, None)?
            .bonuses
            .into_iter()
            .find(|(_, bonus)| bonus.convert("waterFly", 99) == target.name())
            .map(|(kart, _)| kart)
            .ok_or_else(|| format!("missing guaranteed water fly conversion to {target:?}"))
    }

    pub(crate) fn load(
        c: &mut Client<'_>,
        track: &str,
        game_type: &str,
        opening_karts: Option<&[u16]>,
    ) -> Result<Self, String> {
        let mut bonuses = BTreeMap::new();
        let region = c.region().to_ascii_lowercase();
        let mut rewards = vec![];
        for suffix in [String::new(), format!("@{region}")] {
            for kind in ["firing", "fired"] {
                if let Some(f) = c.find_exact(&format!("item/slot/{kind}2Gain{suffix}.bml"))? {
                    rewards.push((kind, read_pack_document(&f.bytes)?));
                }
            }
            let path = format!("item/slot/transformByKart{suffix}.bml");
            if let Some(f) = c.find_exact(&path)? {
                conversions(&read_pack_document(&f.bytes)?, &mut bonuses)?;
            }
        }
        let unresolved_rewards = gains(&rewards, game_type, &mut bonuses)?;
        let mut accessories = RiderTable::default();
        for local in [false, true] {
            if let Some(t) = c.race_equipment_table(local)? {
                gear::merge_equipment(&t, &mut bonuses, &mut accessories);
            }
        }
        apply_track(track, &mut bonuses);
        // Only the item room stages own the countdown grant. A scripted
        // mission can have its own ammo or a restricted draw list.
        if let Some(karts) = opening_karts {
            for (id, opening) in opening::load(c, karts)? {
                bonuses.entry(id).or_default().opening = opening;
            }
        }

        Ok(Self {
            focus_opening: false,
            mode: match game_type {
                "CrossoverIndi" | "72" | "0x48" => ItemMode::CrossoverIndi,
                "DeathMatchTeam" => ItemMode::DeathMatchTeam,
                _ => ItemMode::Ordinary,
            },
            // Resistance is a table capability, even if no kart in
            // this particular race has a nonzero chance.
            bonuses,
            accessories,
            unresolved_rewards,
        })
    }
}

fn apply_track(track: &str, bonuses: &mut BTreeMap<u16, Bonus>) {
    // Both banana checks compare the same roll. Resolve the effective
    // threshold after regional overrides so the room digest and every
    // seat use one ordinary banana check, with no extra random draw.
    let ice = track
        .split_once('_')
        .is_some_and(|(theme, _)| theme.eq_ignore_ascii_case("ice"));
    for bonus in bonuses.values_mut() {
        if let Some(chance) = bonus.chance.remove("iceBanana").filter(|_| ice) {
            let normal = bonus.chance.entry("banana".into()).or_default();
            *normal = (*normal).max(chance);
        }
    }
}

pub(crate) fn field_pool(c: &mut Client<'_>, teams: bool) -> Result<(Vec<String>, Draws), String> {
    let draws = Draws::for_field(teams, |name| draw::read(c, name))?;
    let pool = draws
        .names()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok((pool, draws))
}

fn probability(raw: &str) -> Option<u32> {
    raw.split(',')
        .next()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= 100)
}

// Observe only the current test's parse, without redirecting process stderr.
#[cfg(test)]
thread_local! {
    static SOURCE_TRACES: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn source_traces(run: impl FnOnce()) -> Vec<String> {
    SOURCE_TRACES.set(Some(Vec::new()));
    run();
    SOURCE_TRACES.take().unwrap()
}

// Some shipped tables contain malformed overrides for unselected karts.
// Keep pack diagnostics out of the normal host warning count.
fn trace_source(message: std::fmt::Arguments<'_>) {
    if cfg!(any(test, feature = "capture")) {
        #[cfg(test)]
        SOURCE_TRACES.with_borrow_mut(|traces| {
            if let Some(lines) = traces {
                lines.push(message.to_string());
            }
        });
        eprintln!("{message}");
    }
}

// Missing fields inherit silently. An authored zero is a successful parse,
// even where its effect (clearing a reward) matches an invalid override.
pub(crate) fn override_value<T>(
    raw: Option<&str>,
    field: std::fmt::Arguments<'_>,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
    parse(raw?).or_else(|| {
        trace_source(format_args!("invalid item override: {field}"));
        None
    })
}

pub(crate) fn number(v: &Value, key: &str) -> Option<u32> {
    attr(v, key)?.parse().ok()
}

pub(crate) fn canonical(name: &str) -> String {
    if name == "Shild" {
        return "shield".into();
    }
    let mut s = name.to_owned();
    if let Some(first) = s.get_mut(..1) {
        first.make_ascii_lowercase()
    }
    s
}

pub(crate) fn table(c: &mut Client<'_>, key: &str) -> Result<Value, String> {
    document(c, &format!("item/{}/item.bml", token(key)?))
}

/// Keep the Eaten row available for optional media binding.
pub(crate) fn cube_parameters(cube: &Value) -> Result<(f64, u32, &Value), String> {
    let stay = rows(cube, "state")
        .find(|x| attr(x, "name") == Some("Stay"))
        .ok_or("invalid cube")?;
    let eaten = rows(cube, "state")
        .find(|x| attr(x, "name") == Some("Eaten"))
        .ok_or("invalid cube")?;
    let radius = required(stay, "size")?
        .parse::<f64>()
        .map_err(|_| "invalid cube radius")?;
    validation::radius("itemCube", radius)?;
    let cube_ms = number(eaten, "life").ok_or("missing cube recovery")?;
    Ok((radius, cube_ms, eaten))
}

pub(crate) fn balloon_states(table: &Value) -> [Option<&Value>; 2] {
    ["Affect", "Reborn"].map(|state| rows(table, "state").find(|r| attr(r, "name") == Some(state)))
}

pub(crate) fn model_path(
    c: &mut Client<'_>,
    kind: &str,
    node: &Value,
    fields: &[&str],
) -> Option<String> {
    for key in fields {
        let Some(name) = attr(node, key).filter(|s| !s.contains(['.', '/', '\\'])) else {
            continue;
        };
        for root in [kind, "common"] {
            let path = format!("item/{root}/{name}.1s");
            match c.find_exact(&path) {
                Ok(Some(_)) => return Some(path),
                Ok(None) => {}
                // Archive errors can contain absolute paths to local packs.
                Err(_) => trace_source(format_args!("item {kind}: failed to look up {key}")),
            }
        }
    }
    None
}

pub(crate) fn variant(name: &str) -> (&str, usize) {
    match name {
        "bigBanana" => ("banana", 3),
        "duckMine" => ("mine", 2),
        "eggMine" => ("mine", 3),
        "goldEggMine" => ("mine", 4),
        "springMine" => ("mine", 7),
        "cogWheelMine" => ("mine", 8),
        "darkCloud2" => ("cloud2", 1),
        "rainbowCloud2" => ("cloud2", 2),
        "tigerGhost" => ("ghost", 1),
        "guideRocket" | "randomRocket" => ("rocket", 0),
        "darkCloud" => ("cloud", 1),
        "rainbowCloud" => ("cloud", 2),
        "superMagnet" => ("magnet", 0),
        "blockRocket" => ("lockdownRocket", 1),
        "protectShield" => ("goldShield", 1),
        "superShield" => ("shield", 0),
        "candyRocket" => ("goldRocket", 1),
        "dinoEggRocket" => ("goldRocket", 2),
        "foxTailRocket" => ("goldRocket", 3),
        "cokeRocketWorldCup" => ("cokeRocket", 1),
        "prisonBomb" => ("waterBomb", 2),
        "pumpkinBomb" => ("infectedBomb", 1),
        _ => (name, 0),
    }
}

pub(crate) fn reachable<'a>(
    pool: impl IntoIterator<Item = &'a String>,
    bonuses: impl Iterator<Item = &'a Bonus> + Clone,
) -> BTreeSet<String> {
    let pool = pool.into_iter().cloned().collect::<BTreeSet<_>>();
    let mut needed: BTreeSet<_> = pool.iter().cloned().collect();
    for b in bonuses.clone() {
        needed.extend(b.opening.iter().map(|item| item.name().to_owned()));
        for src in &pool {
            if let Some((dst, _)) = b.transforms.get(src) {
                needed.insert(dst.clone());
            }
        }
    }
    loop {
        let before = needed.len();
        let incoming = needed
            .iter()
            .filter_map(|name| Item::parse(name))
            .map(Item::recipient_key)
            .collect::<BTreeSet<_>>();
        for b in bonuses.clone() {
            // A transformed or awarded fly can arm another rider's timer.
            for fly in [
                Item::WaterFly,
                Item::WaterbombFly,
                Item::InfectedWaterFly,
                Item::SnowWaterFly,
            ] {
                if needed.contains(fly.name()) {
                    if let Some((timer, _)) = b.fly_timer(fly) {
                        needed.insert(timer.name().into());
                    }
                }
            }
            for (src, (dst, _)) in &b.fired {
                if incoming.contains(src.as_str()) {
                    needed.insert(dst.clone());
                }
            }
            for (src, (dst, _)) in &b.firing {
                if needed.contains(src) {
                    needed.insert(dst.clone());
                }
            }
        }
        if needed.len() == before {
            break;
        }
    }
    needed
}

fn conversions(t: &Value, bonuses: &mut BTreeMap<u16, Bonus>) -> Result<(), String> {
    for r in rows(t, "item") {
        // Missing mode covers all modes, including ordinary races.
        if !matches!(attr(r, "gitType"), None | Some("" | "no_flag")) {
            continue;
        }
        let kart = required(r, "kartId")?
            .parse()
            .map_err(|_| "invalid kart identity")?;
        let p = required(r, "probability")?
            .parse()
            .map_err(|_| "invalid probability")?;
        if p > 100 {
            return Err("invalid conversion probability".into());
        }
        let m = &mut bonuses.entry(kart).or_default().transforms;
        let key = required(r, "srcIdx")?;
        if p == 0 {
            m.remove(key);
        } else {
            m.insert(key.into(), (token(required(r, "dstIdx")?)?.into(), p));
        }
    }
    Ok(())
}

// A mission selects its driver after loading the opponents. Retain ambiguous
// legacy rows until a regional or mode override replaces them, then validate
// every selected vehicle, including a subsequently bound driver.
#[derive(Default)]
pub(crate) struct UnresolvedRewards(BTreeMap<(u16, String), String>);

impl UnresolvedRewards {
    pub(crate) fn check(&self, karts: &[u16], needed: &BTreeSet<String>) -> Result<(), String> {
        for ((id, src), value) in &self.0 {
            if karts.contains(id)
                && needed
                    .iter()
                    .filter_map(|s| Item::parse(s))
                    .any(|item| item.recipient_key() == src)
            {
                // Keep numeric legacy rolls useful without printing arbitrary pack text.
                let value = value.parse::<u32>().map_or("<invalid>", |_| value.as_str());
                return Err(format!(
                    "fired2Gain: kart {id} hit by {src} has no probability (ambiguous probabiliity={value:?})"
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn gains(
    docs: &[(&str, Value)],
    game_type: &str,
    bonuses: &mut BTreeMap<u16, Bonus>,
) -> Result<UnresolvedRewards, String> {
    let mut unresolved = UnresolvedRewards::default();
    // Overlay regional rows within each scope. An explicit mode override
    // wins even when a regional default or a later row names the same kart.
    let mut defaults = Vec::new();
    let mut overrides = Vec::new();
    for &(kind, ref doc) in docs {
        for row in rows(doc, "item") {
            match attr(row, "gameType") {
                None => defaults.push((kind, row)),
                Some(mode) if mode == game_type => overrides.push((kind, row)),
                _ => {}
            }
        }
    }
    for (kind, row) in defaults.into_iter().chain(overrides) {
        let id = required(row, "kartId")?
            .parse()
            .map_err(|_| "invalid reward kart id")?;
        let b = bonuses.entry(id).or_default();
        let m = if kind == "firing" {
            &mut b.firing
        } else {
            &mut b.fired
        };
        let src = required(row, &format!("{kind}ItemIdx"))?;
        let dst = token(required(row, "gainItemIdx")?)?;
        let mut raw = attr(row, "probability");
        if kind == "fired" {
            let key = (id, src.to_owned());
            unresolved.0.remove(&key);
            if let (None, Some(legacy)) = (raw, attr(row, "probabiliity")) {
                // Only accept the legacy spelling where the stored
                // value and the original missing-key default agree.
                // Other interpretations can change an actual roll.
                if legacy != "100" {
                    unresolved.0.insert(key, legacy.to_owned());
                    m.remove(src);
                    continue;
                }
                raw = Some(legacy);
            }
        }
        // Keep the original lookup key even if it is unsafe to display.
        let label = token(src).unwrap_or("<invalid>");
        let raw =
            raw.ok_or_else(|| format!("{kind}2Gain: kart {id} missing probability for {label}"))?;
        let field = format_args!("{kind}2Gain kart {id} {label} probability");
        match override_value(Some(raw), field, probability) {
            Some(0) => {
                trace_source(format_args!("zero item override: {field}"));
                m.remove(src);
            }
            None => {
                m.remove(src);
            }
            Some(p) => {
                m.insert(src.into(), (dst.into(), p));
            }
        }
    }
    Ok(unresolved)
}

#[test]
fn reward_diagnostics_redact_paths_and_skip_other_modes() {
    let row = |src: &str, raw: Option<&str>, mode: &str| {
        let mut attrs = vec![
            ("kartId", "7"),
            ("gameType", mode),
            ("firingItemIdx", src),
            ("gainItemIdx", "booster"),
        ];
        if let Some(raw) = raw {
            attrs.push(("probability", raw));
        }
        json!({"name":"item", "attributes":attrs.into_iter()
            .map(|(name,value)| json!({"name":name,"value":value})).collect::<Vec<_>>()})
    };
    let src = r"C:\packs\items.bml";
    let doc = json!({"children":[
        row("rocket", Some("45"), "ItemIndi"),
        row("rocket", Some("bad"), "ItemTeam"),
        row("banana", Some("60"), "ItemIndi"),
        row("banana", Some("0,80"), "ItemIndi"),
        row(src, Some("/packs/local.bml"), "ItemIndi")
    ]});
    let mut table = BTreeMap::new();
    let traces = source_traces(|| {
        gains(&[("firing", doc)], "ItemIndi", &mut table).unwrap();
    });
    assert_eq!(
        traces,
        [
            "zero item override: firing2Gain kart 7 banana probability",
            "invalid item override: firing2Gain kart 7 <invalid> probability",
        ]
    );
    assert_eq!(
        table[&7].firing,
        BTreeMap::from([("rocket".into(), ("booster".into(), 45))])
    );

    let docs = [("firing", json!({"children":[row(src, None, "ItemIndi")]}))];
    assert_eq!(
        gains(&docs, "ItemIndi", &mut table).err().as_deref(),
        Some("firing2Gain: kart 7 missing probability for <invalid>")
    );
}

#[test]
fn legacy_reward_error_requires_selected_kart_and_reachable_recipient() {
    let doc = json!({"children":[{"name":"item", "attributes":[
        {"name":"kartId","value":"7"},
        {"name":"firedItemIdx","value":"rocket"},
        {"name":"gainItemIdx","value":"booster"},
        {"name":"probabiliity","value":"/packs/private.bml"}
    ]}]});
    let needed = BTreeSet::from(["guideRocket".to_string()]);
    let traces = source_traces(|| {
        let issues = gains(&[("fired", doc)], "ItemIndi", &mut BTreeMap::new()).unwrap();
        issues.check(&[8], &needed).unwrap();
        issues
            .check(&[7], &BTreeSet::from(["banana".to_string()]))
            .unwrap();
        assert_eq!(
            issues.check(&[7], &needed).unwrap_err(),
            r#"fired2Gain: kart 7 hit by rocket has no probability (ambiguous probabiliity="<invalid>")"#
        );
    });
    assert!(traces.is_empty());
}

#[test]
fn effective_reward_rows_preserve_regional_zero_and_reject_ambiguous_rolls() {
    let row = |id: &str, key: &str, value: &str, mode: Option<&str>| {
        let mut attrs = vec![
            ("kartId", id),
            ("firedItemIdx", "banana"),
            ("gainItemIdx", "booster"),
            (key, value),
        ];
        if let Some(mode) = mode {
            attrs.push(("gameType", mode));
        }
        json!({"name":"item", "attributes": attrs.into_iter().map(|(name,value)|
            json!({"name":name, "value":value})).collect::<Vec<_>>()})
    };
    let base = json!({"children":[
        row("1", "probabiliity", "100", None),
        row("2", "probabiliity", "50", None),
        row("3", "probability", "33", None),
        row("4", "probabiliity", "50", None),
        row("5", "probability", "42", None),
        row("6", "probability", "15", Some("ItemTeam")),
        row("7", "probability", "65", Some("ItemTeam")),
        row("8", "probability", "15", Some("")),
        row("2", "probability", "25", Some("ItemTeam"))
    ]});
    let region = json!({"children":[
        row("3", "probability", "0", None),
        row("4", "probability", "0", None),
        row("5", "probability", "101", None),
        row("6", "probability", "90", None),
        row("7", "probability", "0,80", Some("ItemTeam"))
    ]});
    let docs = [("fired", base), ("fired", region)];
    let mut table = BTreeMap::new();
    let needed = BTreeSet::from(["banana".to_string()]);
    let issues = gains(&docs, "ItemIndi", &mut table).unwrap();
    issues.check(&[1, 3, 4], &needed).unwrap();
    issues
        .check(&[2], &BTreeSet::from(["rocket".to_string()]))
        .unwrap();
    assert_eq!(
        issues.check(&[1, 2], &needed).unwrap_err(),
        r#"fired2Gain: kart 2 hit by banana has no probability (ambiguous probabiliity="50")"#
    );
    assert_eq!(table[&1].fired["banana"], ("booster".into(), 100));
    for id in 2..=5 {
        assert!(table[&id].fired.is_empty());
    }
    assert_eq!(table[&6].fired["banana"].1, 90);
    assert!(!table.contains_key(&8));
    let issues = gains(&docs, "ItemTeam", &mut table).unwrap();
    issues.check(&[2], &needed).unwrap();
    assert_eq!(table[&2].fired["banana"], ("booster".into(), 25));
    assert_eq!(table[&6].fired["banana"].1, 15);
    assert!(table[&7].fired.is_empty());
    let mut wrong = row("1", "probabiliity", "100", None);
    wrong["attributes"][1]["name"] = json!("firingItemIdx");
    assert!(gains(
        &[("firing", json!({"children":[wrong]}))],
        "ItemIndi",
        &mut table
    )
    .is_err());
    let missing = row("1", "unrelated", "100", None);
    assert!(gains(
        &[("fired", json!({"children":[missing]}))],
        "ItemIndi",
        &mut table
    )
    .is_err());
}

#[test]
fn kart_conversion_rolls_and_region_override() {
    let mut b = Bonus::default();
    b.transforms
        .insert("rocket".into(), ("goldRocket".into(), 50));
    b.chance.insert("useTwoRocket".into(), 100);
    assert!(b.applies("useTwoRocket", 99));
    assert!(!b.applies("useTwoGoldRocket", 0));
    assert_eq!(b.convert("rocket", 49), "goldRocket");
    assert_eq!(b.convert("rocket", 50), "rocket");
    assert_eq!(canonical("Shild"), "shield");
    let mut table = BTreeMap::from([(1, b)]);
    let doc = json!({"children":[{"name":"item","attributes":[{"name":"kartId","value":"1"},{"name":"srcIdx","value":"rocket"},{"name":"probability","value":"0"},{"name":"gitType","value":"no_flag"}]}]});
    conversions(&doc, &mut table).unwrap();
    assert_eq!(table[&1].convert("rocket", 0), "rocket");
}

#[test]
fn ordinary_kart_conversions_include_unrestricted_rows() {
    let row = |kart: &str, src: &str, dst: &str, probability: &str, mode: Option<&str>| {
        let mut attrs = vec![
            ("kartId", kart),
            ("srcIdx", src),
            ("dstIdx", dst),
            ("probability", probability),
        ];
        if let Some(mode) = mode {
            attrs.push(("gitType", mode));
        }
        json!({"name":"item", "attributes":attrs.into_iter()
            .map(|(name,value)| json!({"name":name,"value":value})).collect::<Vec<_>>()})
    };
    let doc = json!({"children":[
        row("1", "waterBomb", "infectedBomb", "20", None),
        row("1", "banana", "waterMine", "100", Some("no_flag")),
        row("2", "banana", "mine", "100", None),
        row("2", "banana", "waterMine", "100", Some("bossOnly"))
    ]});
    let mut table = BTreeMap::new();
    conversions(&doc, &mut table).unwrap();
    assert_eq!(table[&1].convert("waterBomb", 19), "infectedBomb");
    assert_eq!(table[&1].convert("waterBomb", 20), "waterBomb");
    assert_eq!(table[&1].convert("banana", 99), "waterMine");
    assert_eq!(table[&2].convert("banana", 99), "mine");
}

#[test]
fn special_kart_water_conversion_and_resistance() {
    let mut bonus = Bonus::default();
    bonus.chance.insert("waterflyToWaterBomb".into(), 100);
    bonus
        .chance
        .insert("waterfly".into(), probability("20,80").unwrap());
    assert_eq!(bonus.convert("waterFly", 99), "waterFly");
    assert_eq!(bonus.fly_timer(Item::WaterFly), Some((Item::TimeBomb, 100)));
    assert!(bonus.resists("waterFly", 19));
    assert!(!bonus.resists("waterFly", 20));
    assert!(!bonus.resists("waterBomb", 0));
    assert_eq!(probability("-1,80"), None);
}
