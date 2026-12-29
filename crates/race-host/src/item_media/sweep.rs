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
mod driver_actions;
mod emp;
mod inventory;
mod launch;
mod magnet;
mod magnet_rewards_can_strike_during_launch;
mod pack;
mod mission_prizes;
mod room_identity;
mod track_draw_tests;
mod variant_lifecycle;
mod water_receiver_tests;

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA, P1141, P1243, P1616 and P2626"]
fn area_ufo_uses_the_rank_pool_and_the_recipients_bonus() -> Result<(), String> {
    area_ufo::area_ufo_uses_the_rank_pool_and_the_recipients_bonus()
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn optional_media_preserves_definitions_and_hit_motion() -> Result<(), String> {
    launch::optional_media_preserves_definitions_and_hit_motion()
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn rocket_pair_never_grants_resistance_in_either_pack() -> Result<(), String> {
    launch::rocket_pair_never_grants_resistance_in_either_pack()
}

#[test]
#[ignore = "requires CN packs P872, P1141, P1243, P1616 and P3563"]
fn story_npc_schedule_loads_all_item_missions() -> Result<(), String> {
    catalog::story_npc_schedule_loads_all_item_missions()
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn all_item_stages() -> Result<(), String> {
    catalog::all_item_stages()
}

/// Verify the story item catalog against the authored pack tables. P3563 has
/// 91 item rows, no cloud in any player list, and 59 free-pool AI rows
/// (levels 1-4: 41/14/1/3). Only the four level 3/4 rows select DarkCloud2;
/// the rest of the free rows select Cloud2. The NPC casts come from the real
/// StoryAi free-pool draw, not from an injected slot.
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_story_item_evidence_matches_catalog() -> Result<(), String> {
    catalog::p3563_story_item_evidence_matches_catalog()
}

/// Real P3563 cloud sources. Grid draws and kart conversions naturally supply
/// Cloud2, DarkCloud and DarkCloud2. Cloud, RainbowCloud and RainbowCloud2
/// have no natural P3563 pick, conversion, reward or AI source; they remain
/// explicitly injection-only in the inventory binding test.
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_grid_cloud_sources_cover_natural_states() -> Result<(), String> {
    catalog::p3563_grid_cloud_sources_cover_natural_states()
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_optional_media_preserves_definitions_and_hit_motion() -> Result<(), String> {
    launch::p3563_optional_media_preserves_definitions_and_hit_motion()
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_rocket_pair_never_grants_resistance() -> Result<(), String> {
    launch::p3563_rocket_pair_never_grants_resistance()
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
    area_ufo::p3563_ordinary_and_area_emp()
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
    inventory::pack_inventory_consumes_one_press_and_binds_the_selected_variant()
}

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
