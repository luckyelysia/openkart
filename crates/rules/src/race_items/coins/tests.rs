use super::*;
use crate::item_vectors::{check_draws, group, Draw, RULES};
use crate::race_items::test_fixtures::{field, fixed_destination, racer, test_rules, NoCourse};
use crate::race_items::{roll, Draws, Item, ItemState, Outcome};
use serde_json::json;

#[derive(Deserialize)]
struct Fixture {
    coins: Coins,
    capabilities: Value,
    enchant: EnchantRules,
}

impl Fixture {
    fn kart(&self, id: i32) -> KartCoins {
        KartCoins::read(&self.capabilities["kart"][id.to_string()])
    }
}

#[test]
fn equipment_coin_vectors() {
    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Case {
        id: String,
        operation: String,
        item: i32,
        map_placed: bool,
        kart: i32,
        character: i32,
        bonus_card: bool,
        draws: Vec<Draw>,
        expected: Value,
    }

    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let mut count = 0;
    for row in group::<Case>("equipment") {
        if !matches!(row.operation.as_str(), "coin" | "mine" | "forceZone") {
            continue;
        }
        let expected = row.expected["coins"].as_f64().unwrap();
        // These three cases end in a separate resistance roll in the service.
        let draws = match row.id.as_str() {
            "mine-resistance-following-missing-coin-rate"
            | "mine-resistance-miss"
            | "placed-force-zone-skips-coin-draw" => &row.draws[..row.draws.len() - 1],
            _ => &row.draws[..],
        };
        check_draws(&row.id, draws, &expected, |draw| {
            if row.operation == "coin" {
                fixture
                    .coins
                    .ufo(row.item, false, row.character, row.bonus_card, draw)
            } else {
                fixture.coins.trap(
                    row.item,
                    row.map_placed,
                    fixture.kart(row.kart),
                    row.character,
                    row.bonus_card,
                    draw,
                )
            }
        });
        count += 1;
    }
    assert_eq!(count, 7);
}

#[test]
fn timed_ufo_coins_follow_the_recorded_headband_result() {
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let mut count = 0;
    for row in group::<Value>("timedCast")
        .iter()
        .filter(|r| r["item"] == 3)
    {
        let hit = &row["expected"]["events"][1];
        assert_eq!(hit["gear"]["kind"], "headBand");
        let succeeded = hit["gear"]["success"].as_bool().unwrap();
        let character = row["defenderCharacter"].as_i64().unwrap() as i32;
        let card = row["bonusCard"].as_bool().unwrap();
        let expected = hit["bonus"].as_f64().unwrap_or(0.);
        // The first draw belongs to the gear check, before the reward phase.
        let draws: Vec<Draw> = serde_json::from_value(row["draws"].clone()).unwrap();
        check_draws(
            row["id"].as_str().unwrap(),
            &draws[1..],
            &expected,
            |draw| fixture.coins.ufo(3, succeeded, character, card, draw),
        );
        count += 1;
    }
    assert_eq!(count, 3);
}

fn percent(value: u32) -> Draw {
    Draw { limit: 100, value }
}

#[test]
fn character_and_card_share_one_roll_and_pay_once() {
    let coins: Coins = serde_json::from_value(json!({
        "amounts":{"ufo":12},
        "character":{"1":{"lucciUfo":20,"lucciUfoBonusCard":60},
                     "2":{"lucciUfo":60,"lucciUfoBonusCard":20}}
    }))
    .unwrap();
    for (character, card, roll, amount) in [
        (1, true, 0, 12.),
        (1, true, 59, 12.),
        (1, true, 60, 0.),
        (1, false, 20, 0.),
        (2, true, 59, 12.),
    ] {
        check_draws("area ufo", &[percent(roll)], &amount, |draw| {
            coins.ufo(26, false, character, card, draw)
        });
    }
    assert_eq!(coins.ufo(7, false, 1, true, Err), Ok(0.));
}

#[test]
fn trap_requires_a_successful_kart_roll_before_character() {
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let kart = KartCoins::read(&json!({"eatMine":20,"eatForceZone":-1}));
    check_draws("miss", &[percent(20)], &0., |draw| {
        fixture.coins.trap(17, false, kart, 12016, true, draw)
    });
    check_draws("map mine", &[percent(19), percent(99)], &6., |draw| {
        fixture.coins.trap(17, true, kart, 12016, true, draw)
    });
    assert_eq!(
        fixture.coins.trap(25, false, kart, 12016, true, Err),
        Ok(0.)
    );
}

#[test]
fn cube_roll_precedes_and_stacks_with_enchantment() {
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let tunes = Tunes::read(&json!([{"groupId":103,"tier":2}]));
    let kart = fixture.kart(10273);
    for (base, enchant, amount) in [(12, 22, 31.), (13, 22, 20.), (12, 23, 11.), (13, 23, 0.)] {
        check_draws(
            "cube",
            &[percent(base), percent(enchant)],
            &amount,
            |draw| {
                fixture
                    .coins
                    .cube(kart, &fixture.enchant, tunes, Default::default(), draw)
            },
        );
    }
    check_draws("enchantment only", &[percent(22)], &20., |draw| {
        fixture.coins.cube(
            KartCoins::default(),
            &fixture.enchant,
            tunes,
            Default::default(),
            draw,
        )
    });
}

#[test]
fn balloon_amount_distinguishes_no_pop_from_zero() {
    assert_eq!(balloon_amount(2, false, Err), Ok(None));
    for (effect, amount) in [(0, 5), (3, 10), (4, 88), (5, 0)] {
        assert_eq!(balloon_amount(effect, true, Err), Ok(Some(amount)));
    }
    for (effect, success, limit, value, amount) in [
        (1, false, 6, 0, 0),
        (1, true, 6, 5, 5),
        (2, true, 5, 0, 1),
        (2, true, 5, 4, 5),
    ] {
        check_draws("balloon", &[Draw { limit, value }], &Some(amount), |draw| {
            balloon_amount(effect, success, draw)
        });
    }
}

#[test]
fn mine_gates_match_but_live_counts_awards_instead_of_amounts() -> Result<(), String> {
    let coins = Coins::from(json!({
        "amounts":{"mine":6}, "character":{"1":{"lucciMine":58}}
    }));
    let mut rules = test_rules(Item::Mine);
    rules.karts[0] = 1;
    rules
        .bonuses
        .entry(1)
        .or_default()
        .chance
        .insert("eatMine".into(), 9);
    rules.gear[0].lucci_mine = 58;
    let mut cars = field();
    let mut live = ItemState::new(3, 0, 42);
    live.cars[1].slot = Some(Item::Mine);
    cars[1].pressed = true;
    live.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;

    // Start at contact, after the launch roll. Swapping the kart (8 < 9)
    // and character (57 < 58) checks would fail the kart gate.
    let mut rng = live.rng;
    let kart = KartCoins::read(&json!({"eatMine":9}));
    let amount = coins.trap(17, false, kart, 1, false, |limit| Ok(roll(&mut rng, limit)));
    cars[1].pressed = false;
    cars[0] = racer(0, -2.);
    live.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert_eq!(live.events[0].outcome, Outcome::Blocked);
    assert_eq!((amount, live.awards), (Ok(6.), 1));
    assert_eq!(live.rng, rng);
    Ok(())
}

#[test]
fn ordinary_cube_stops_before_reference_coin_and_tune_rolls() -> Result<(), String> {
    let fixture: Fixture = serde_json::from_str(RULES).unwrap();
    let mut rules = test_rules(Item::Cloud);
    rules.karts[0] = 10273;
    rules.cubes.push([0.; 3]);
    rules.draws = Draws::list(&["cloud".into()]);
    rules
        .bonuses
        .entry(10273)
        .or_default()
        .transforms
        .insert("cloud".into(), ("rainbowCloud".into(), 100));
    let mut live = ItemState::new(1, 1, 12);
    let mut rng = live.rng;
    live.tick_on_course(&rules, &[racer(0, 0.)], 0, 0, 0, &mut NoCourse)?;
    roll(&mut rng, 1);
    roll(&mut rng, 100);
    assert_eq!(live.cars[0].slot, Some(Item::RainbowCloud));
    assert_eq!((live.rng, live.awards), (rng, 0));

    // After the same selection and conversion, the reference pays 11 + 20.
    let tunes = Tunes::read(&json!([{"groupId":103,"tier":2}]));
    let mut rolls = Vec::new();
    let amount = fixture.coins.cube(
        fixture.kart(10273),
        &fixture.enchant,
        tunes,
        Default::default(),
        |limit| {
            let value = roll(&mut rng, limit);
            rolls.push((limit, value));
            Ok(value)
        },
    );
    assert_eq!(amount, Ok(31.));
    assert_eq!(rolls, [(100, 3), (100, 11)]);
    Ok(())
}
