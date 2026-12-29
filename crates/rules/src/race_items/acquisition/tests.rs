use super::*;
use crate::item_vectors::{check_draws, group, Draw, RULES};
use crate::race_items::test_fixtures::{racer, test_rules, NoCourse};
use crate::race_items::{roll, steps, Draws, Item, ItemState, Outcome};
use serde_json::json;

#[derive(Deserialize)]
struct Fixture {
    #[serde(flatten)]
    acquisition: Acquisition,
    enchant: EnchantRules,
}

impl Fixture {
    fn check(&self, id: &str, source: i32, pickup: Pickup<'_>, draws: &[Draw], expected: i32) {
        check_draws(id, draws, &expected, |draw| {
            self.acquisition
                .resolve(source, pickup, &self.enchant, draw)
        });
    }
}

#[test]
fn synthetic_acquisition_vectors() {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Vector {
        id: String,
        operation: String,
        item: i32,
        kart: i32,
        theme: String,
        level: i32,
        draws: Vec<Draw>,
        expected: Value,
    }
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let mut count = 0;
    for row in group::<Vector>("equipment")
        .into_iter()
        .filter(|r| r.operation == "acquire")
    {
        let pickup = Pickup {
            kart: row.kart,
            theme: &row.theme,
            level: row.level,
            ..Default::default()
        };
        fixture.check(
            &row.id,
            row.item,
            pickup,
            &row.draws,
            row.expected["item"].as_i64().unwrap() as i32,
        );
        count += 1;
    }
    assert_eq!(count, 17);
}

#[test]
fn cube_conversions_between_selection_and_coin_draws() {
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let cases = group::<Value>("cubeCollect");
    // Base items are the results of the recorded weight rolls. Only the
    // grove case has a separate coin draw after each inventory write.
    for (id, sources, coins) in [
        ("collect-rolled-infected-water-bomb", &[9][..], 0),
        ("collect-rolled-banana-to-water-mine", &[8][..], 0),
        (
            "collect-grove-at-radius-and-bonus-threshold",
            &[0, 8][..],
            1,
        ),
        ("collect-kart-cloud-conversion-at-level-one", &[0][..], 0),
    ] {
        let row = cases.iter().find(|r| r["id"] == id).unwrap();
        let pickup = Pickup {
            kart: row["kart"].as_i64().unwrap() as i32,
            theme: row["track"].as_str().unwrap().split_once('_').unwrap().0,
            level: row["level"].as_i64().unwrap() as i32,
            tunes: Tunes::read(&row["enchantAbilities"]),
            context: EnchantContext {
                item_game: true,
                ..Default::default()
            },
            fixed: false,
        };
        let steps = row["steps"].as_array().unwrap();
        assert_eq!(steps.len(), sources.len());
        for (&source, step) in sources.iter().zip(steps) {
            let draws: Vec<Draw> = serde_json::from_value(step["draws"].clone()).unwrap();
            fixture.check(
                id,
                source,
                pickup,
                &draws[1..draws.len() - coins],
                step["expected"]["item"].as_i64().unwrap() as i32,
            );
        }
    }
}

#[test]
fn cloud_miss_falls_back_then_each_stage_uses_the_previous_result() {
    let fixture: Fixture = serde_json::from_value(json!({
        "cloudTransforms":{
            "themes":{"ice":{"1":{"item":8,"probability":20}}},
            "karts":{"7":{"item":9,"probability":30}}
        },
        "transforms":{
            "levels":{"9":{"1":{"item":6,"probability":40}}},
            "karts":{"31":{"7":{"item":8,"probability":60}}}
        },
        "animalBoosters":{"7":{"probability":50}},
        "enchant":{"groups":[{"id":115,"tiers":[{"tier":1,"effects":[
            {"type":"gain","item":8,"gain":37,"prob":70},
            {"type":"gain","item":0,"gain":1,"prob":70}
        ]}]}]}
    }))
    .unwrap();
    let pickup = Pickup {
        kart: 7,
        theme: "ice",
        level: 1,
        tunes: Tunes::read(&json!([{"groupId":115,"tier":1}])),
        ..Default::default()
    };
    let draws = [20, 29, 39, 49, 59, 69].map(|value| Draw { limit: 100, value });
    fixture.check("chain", 0, pickup, &draws, 37);
    fixture.check(
        "fixed still enchants",
        0,
        Pickup {
            fixed: true,
            ..pickup
        },
        &draws[5..],
        1,
    );
}

#[test]
fn matching_course_theme_shadows_level_even_on_miss() {
    let rules = Acquisition::from(json!({"transforms":{
        "themes":{"8":{"ice":{"1":{"item":3,"probability":20},"2":{"item":3,"probability":0},"3":{"item":3}}}},
        "levels":{"8":{"1":{"item":4,"probability":100},"2":{"item":4,"probability":100},"3":{"item":4,"probability":100}}}
    }}));
    for level in 1..=3 {
        let pickup = Pickup {
            theme: "ice",
            level,
            ..Default::default()
        };
        let mut draws = (level == 1).then_some(20);
        assert_eq!(
            rules.convert(8, pickup, |limit| draws.take().ok_or(limit)),
            Ok(8)
        );
        assert!(draws.is_none());
    }
}

#[test]
fn ordinary_pickups_match_one_kart_rule_in_cube_order() -> Result<(), String> {
    // Equal distances, reversed roster. The lower seat wins the first cube
    // and cannot claim the second. Each selected base has one positive rule.
    let cars = [racer(1, 0.), racer(0, 0.)];
    let mut rules = test_rules(Item::Banana);
    rules.cubes = vec![[0.; 3]; 2];
    rules.draws = Draws::list(&["banana".into(), "waterBomb".into()]);
    rules.bonuses.entry(0).or_default().transforms.extend([
        ("banana".into(), ("mine".into(), 9)),
        ("waterBomb".into(), ("infectedBomb".into(), 22)),
    ]);
    let reference = Acquisition::from(json!({"transforms":{"karts":{
        "8":{"0":{"item":17,"probability":9}},
        "9":{"0":{"item":27,"probability":22}}
    }}}));
    let mut rng = 42;
    let mut live = ItemState::new(2, 2, rng);
    live.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
    assert_eq!(live.events.len(), 2);
    for (cube, event) in live.events.iter().enumerate() {
        // Selection then conversion: index 0, 8 < 9, then index 1, 22 == 22.
        let source = [8, 9][roll(&mut rng, 2) as usize];
        let id = reference
            .resolve(
                source,
                Pickup::default(),
                &EnchantRules::default(),
                |limit| Ok(roll(&mut rng, limit)),
            )
            .unwrap();
        let expected = [(17, Item::Mine), (9, Item::WaterBomb)][cube];
        assert_eq!((id, event.item), expected);
        assert_eq!(event.owner, cube as u8);
        assert_eq!(event.outcome, Outcome::Pickup(cube as u32));
        assert_eq!(live.cars[1 - cube].slot, Some(event.item));
    }
    assert_eq!(live.rng, rng);
    Ok(())
}

#[test]
fn missing_chained_and_fixed_rules_have_distinct_draw_budgets() -> Result<(), String> {
    // The level rule converts 13 to 9, then kart 10042 converts 9 to 20.
    // Live pickups only consult the original name, even for a fixed prize.
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let mut rules = test_rules(Item::TimeBomb);
    rules.cubes.push([0.; 3]);
    rules.karts[0] = 10042;
    rules.bonuses.entry(10042).or_default().transforms.extend([
        ("timeBomb".into(), ("waterBomb".into(), 100)),
        ("waterBomb".into(), ("cokeBomb".into(), 100)),
    ]);
    for (source, base, fixed, reference_id, conversions, live_item) in [
        (8, Item::Banana, false, 8, 0, Item::Banana),
        (13, Item::TimeBomb, false, 20, 2, Item::WaterBomb),
        (13, Item::TimeBomb, true, 13, 0, Item::WaterBomb),
    ] {
        let pickup = Pickup {
            kart: 10042,
            level: 1,
            fixed,
            ..Default::default()
        };
        let mut live = ItemState::new(1, 1, 42);
        let mut rng = live.rng;
        if fixed {
            live.assign_fixed_prizes(&[base])?;
        } else {
            rules.draws = Draws::list(&[base.name().into()]);
            roll(&mut rng, 1);
        }
        let mut after_live = rng;
        roll(&mut after_live, 100);
        let mut draws = 0;
        let result = fixture
            .acquisition
            .resolve(source, pickup, &fixture.enchant, |limit| {
                draws += 1;
                Ok(roll(&mut rng, limit))
            });
        live.tick_on_course(&rules, &[racer(0, 0.)], 0, 0, 0, &mut NoCourse)?;
        assert_eq!((result, draws), (Ok(reference_id), conversions));
        assert_eq!(live.cars[0].slot, Some(live_item));
        assert_eq!(live.rng, after_live);
        assert_ne!(live.rng, rng);
    }
    Ok(())
}

#[test]
fn full_inventory_matches_the_no_draw_cube_vector_across_respawn() -> Result<(), String> {
    // Capacity is a caller gate, outside Acquisition::resolve. Use the
    // complete collection vector so the reference includes that gate.
    let case = group::<Value>("cubeCollect")
        .into_iter()
        .find(|case| case["id"] == "collect-full-inventory-eats-cube-without-drawing")
        .unwrap();
    let mut rules = test_rules(Item::Banana);
    rules.cubes.push([0.; 3]);
    rules.cube_ms = 2000;
    rules.karts[0] = case["kart"].as_u64().unwrap() as u16;
    rules.draws = Draws::list(&["banana".into()]);
    let mut live = ItemState::new(1, 1, 42);
    assert_eq!(case["initialSlots"], json!([7, 10]));
    for item in [Item::Rocket, Item::Shield] {
        assert!(live.cars[0].insert(item, 2, 0));
    }
    let before = live.cars[0];
    for row in case["steps"].as_array().unwrap() {
        let now = row["time"].as_u64().unwrap() as u32;
        let expected = &row["expected"];
        live.tick_on_course(&rules, &[racer(0, 0.)], now, steps(now), 0, &mut NoCourse)?;
        assert_eq!(row["draws"], json!([]));
        assert_eq!(live.rng, 42);
        assert_eq!(expected["slots"], case["initialSlots"]);
        assert_eq!(live.cars[0], before);
        assert!(live.events.is_empty());
        let cue = live.history.events.last().unwrap();
        assert_eq!(
            (cue.time, cue.phase.as_str(), cue.item),
            (now, "eaten", None)
        );
        assert_eq!(
            live.ready,
            [steps(expected["cubeReadyAt"].as_u64().unwrap() as u32)]
        );
    }
    Ok(())
}

#[test]
fn mission_prizes_bypass_kart_conversion_without_changing_fixed_lesson_boxes() -> Result<(), String>
{
    let mut rules = test_rules(Item::Rocket);
    rules.cube_ms = 2000;
    rules.cubes.push([0.; 3]);
    rules.karts[0] = 1410;
    rules
        .bonuses
        .entry(1410)
        .or_default()
        .transforms
        .insert("rocket".into(), ("waterBomb".into(), 100));
    let mut state = ItemState::new(1, 1, 42);
    for mission in [true, false, true] {
        if mission {
            state.assign_story_prizes(&[Item::Rocket]);
        } else {
            state.assign_fixed_prizes(&[Item::Rocket])?;
        }
        for _ in 0..2 {
            let step = state.ready[0];
            state.cars[0] = Default::default();
            state.tick_on_course(
                &rules,
                &[racer(0, 0.)],
                step as u32 * 16,
                step,
                0,
                &mut NoCourse,
            )?;
            let prize = if mission {
                Item::Rocket
            } else {
                Item::WaterBomb
            };
            assert_eq!(state.cars[0].slot, Some(prize));
            assert!(state
                .events
                .iter()
                .any(|e| e.outcome == Outcome::Pickup(0) && e.item == prize));
            assert!(state.ready[0] > step);
        }
    }
    Ok(())
}
