//! Discover the union of scenario pools and the closure under both gear
//! tables from the installed pack. Never copy game data into the fixture.
use super::*;
use crate::item_digest::rules_fingerprint;
use crate::item_tables::{canonical, gains, reachable, variant, ItemTables, Rider};
use game::test_fixtures::{check_balloon, field, fixed_destination, racer, test_rules};
use game::Outcome;
use openkart_race_engine::resources::ResourceAsset;
use openkart_rules::race_items::Bonus;

mod area_ufo;
mod bombs;
mod catalog;
mod contact;
mod emp;
mod inventory;
mod launch;
mod magnet;
mod magnet_rewards_can_strike_during_launch;
mod pack;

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
