use super::*;
use crate::item_vectors::{check_draws, group, Draw, RULES};
use crate::race_items::test_fixtures::{field, fixed_destination, racer, test_rules, NoCourse};
use crate::race_items::{roll, Draws, Item, ItemState};
use serde_json::json;

#[derive(Deserialize)]
struct Vector {
    id: String,
    operation: String,
    tunes: Value,
    #[serde(default)]
    item: i32,
    context: String,
    draws: Vec<Draw>,
    expected: Value,
}

fn synthetic_rules() -> EnchantRules {
    #[derive(Deserialize)]
    struct Fixture {
        enchant: EnchantRules,
    }
    serde_json::from_str::<Fixture>(RULES).unwrap().enchant
}

impl Vector {
    fn run(&self, rules: &EnchantRules, draw: impl FnMut(u32) -> Choice<u32>) -> Choice<Value> {
        let tunes = Tunes::read(&self.tunes);
        let context = EnchantContext {
            item_game: true,
            ai_game: self.context == "aiGame",
            boss: false,
        };
        let item = self.item;
        Ok(match self.operation.as_str() {
            "defense" | "shield" | "waterEscape" => {
                let outcome = rules.defense(tunes, item, context, draw)?;
                match self.operation.as_str() {
                    "shield" => json!({"blocked":outcome.is_some()}),
                    "waterEscape" => {
                        json!({"escaped":outcome == Some(DefenseOutcome::WaterEscape)})
                    }
                    // Labels used by the synthetic defense cases.
                    _ => json!({"phase":outcome.map(|result| match result {
                        DefenseOutcome::Block => "Escape",
                        DefenseOutcome::WaterEscape => "EscapeAffect",
                    })}),
                }
            }
            "coin" => json!({"coins":rules.coins(tunes, context, draw)?}),
            "twoRocket" => json!({"count":if rules.two_rocket(tunes) {2} else {1}}),
            op => {
                let hook = match op {
                    "acquire" => GainHook::Acquire,
                    "fired" => GainHook::Fired,
                    "firing" => GainHook::Firing,
                    _ => panic!("unknown enchant operation {op}"),
                };
                json!({"gain":rules.gain(tunes, hook, item, context, draw)?})
            }
        })
    }
}

#[test]
fn synthetic_enchant_vectors() {
    let rules = synthetic_rules();
    for mut row in group::<Vector>("enchant") {
        if let Some(coins) = row.expected.get_mut("coins") {
            *coins = json!(coins.as_f64().unwrap());
        }
        check_draws(&row.id, &row.draws, &row.expected, |draw| {
            row.run(&rules, draw)
        });
    }
}

#[test]
fn first_three_valid_slots_preserve_order_and_duplicates() {
    let rules = synthetic_rules();
    let tunes = Tunes::read(&json!([
        {"groupId":1,"tier":3}, {"groupId":116,"tier":4},
        {"groupId":101,"tier":2}, {"groupId":101,"tier":2},
        {"groupId":116,"tier":1}, {"groupId":117,"tier":3}
    ]));
    assert!(!rules.two_rocket(tunes));
    assert_eq!(
        rules.defense(Tunes::default(), 9, Default::default(), Err),
        Ok(None)
    );
    for (draws, outcome) in [
        (&[13, 12][..], DefenseOutcome::Block),
        (&[13, 13, 0][..], DefenseOutcome::WaterEscape),
    ] {
        let mut draws = draws.iter().copied();
        assert_eq!(
            rules.defense(tunes, 9, Default::default(), |limit| draws
                .next()
                .ok_or(limit)),
            Ok(Some(outcome))
        );
        assert_eq!(draws.next(), None);
    }
}

#[test]
fn ineligible_effects_skip_draws_and_eligible_extremes_still_roll() {
    let rules = EnchantRules::read(&json!({"groups":[{"id":106,"tiers":[{"tier":1,"effects":[
        {"type":"gain","item":2,"gain":8,"prob":100},
        {"type":"gain","item":1,"gain":9,"prob":100,"gameType":"unknown"},
        {"type":"gain","item":1,"gain":2,"prob":0},
        {"type":"gain","item":1,"gain":3,"prob":100,"gameType":"BossGame"},
        {"type":"gain","item":1,"gain":4,"prob":100,"gameType":"withoutBossFlag"},
        {"type":"gain","item":1,"gain":5,"prob":100,"gameType":"withoutBoss"}
    ]}]}]}));
    let tunes = Tunes::read(&json!([{"groupId":106,"tier":1}]));
    for (boss, expected) in [(true, 3), (false, 4)] {
        let context = EnchantContext {
            boss,
            ..Default::default()
        };
        let mut draws = [0, 99].into_iter();
        assert_eq!(
            rules.gain(tunes, GainHook::Acquire, 1, context, |limit| draws
                .next()
                .ok_or(limit)),
            Ok(Some(expected))
        );
        assert_eq!(draws.next(), None);
    }
}

#[test]
fn acquisition_tune_changes_the_reference_only() -> Result<(), String> {
    let mut rules = test_rules(Item::Banana);
    rules.cubes.push([0.; 3]);
    rules.draws = Draws::list(&["banana".into()]);
    let mut live = ItemState::new(1, 1, 42);
    let mut rng = live.rng;
    roll(&mut rng, 1);
    // With no kart transform the reference spends its next roll on the
    // tune. Live spends the same roll on conversion and has no tune slot.
    let tunes = Tunes::read(&json!([{"groupId":115,"tier":1}]));
    let gain = synthetic_rules().gain(
        tunes,
        GainHook::Acquire,
        8,
        EnchantContext {
            item_game: true,
            ..Default::default()
        },
        |limit| Ok(roll(&mut rng, limit)),
    );
    live.tick_on_course(&rules, &[racer(0, 0.)], 0, 0, 0, &mut NoCourse)?;
    assert_eq!(gain, Ok(Some(37)));
    assert_eq!(live.cars[0].slot, Some(Item::Banana));
    assert_eq!(live.rng, rng);
    Ok(())
}

#[test]
fn fired_gain_matches_a_kart_gift_that_rolls_even_at_capacity() -> Result<(), String> {
    let reference = synthetic_rules();
    let tunes = Tunes::read(&json!([{"groupId":109,"tier":3}]));
    let mut rules = test_rules(Item::Banana);
    rules.karts[0] = 1;
    let bonus = rules.bonuses.entry(1).or_default();
    bonus.chance.insert("banana".into(), 100);
    bonus.fired.insert("banana".into(), ("booster".into(), 30));
    for full in [false, true] {
        let mut cars = field();
        let mut live = ItemState::new(3, 0, 8);
        live.cars[1].slot = Some(Item::Banana);
        cars[1].pressed = true;
        live.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        cars[0].parameters.capacity = 1;
        live.cars[0].slot = full.then_some(Item::Shield);

        let mut rng = live.rng;
        roll(&mut rng, 100); // Banana resistance precedes the recipient gift.
        let gain = reference.gain(tunes, GainHook::Fired, 8, Default::default(), |limit| {
            Ok(roll(&mut rng, limit))
        });
        live.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(gain, Ok(Some(6)));
        assert_eq!(live.rng, rng);
        assert_eq!(live.awards, u32::from(!full));
        assert_eq!(
            live.cars[0].slot,
            Some(if full { Item::Shield } else { Item::Booster })
        );
    }
    Ok(())
}

#[test]
fn paired_rockets_use_tune_presence_in_reference_and_kart_presence_in_race() -> Result<(), String> {
    let reference = synthetic_rules();
    let tunes = Tunes::read(&json!([{"groupId":117,"tier":3}]));
    assert!(reference.two_rocket(tunes));
    let mut rules = test_rules(Item::Rocket);
    let mut cars = field();
    cars[1].pressed = true;
    for enabled in [false, true] {
        if enabled {
            rules
                .bonuses
                .entry(0)
                .or_default()
                .chance
                .insert("useTwoRocket".into(), 0);
        }
        let mut live = ItemState::new(3, 0, 42);
        live.cars[1].slot = Some(Item::Rocket);
        live.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
        assert_eq!(live.casts.len(), if enabled { 2 } else { 1 });
        assert_eq!(live.rng, 42);
    }
    Ok(())
}
