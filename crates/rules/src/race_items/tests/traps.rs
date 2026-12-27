use super::*;

#[test]
fn scenario_traps_keep_a_single_rear_site() -> Result<(), String> {
    for item in [
        Item::Banana,
        Item::BigBanana,
        Item::Oil,
        Item::ForceZone,
        Item::Mine,
        Item::WaterMine,
        Item::DuckMine,
        Item::EggMine,
        Item::GoldEggMine,
        Item::SpringMine,
        Item::CogWheelMine,
    ] {
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&test_rules(item), &cars, 0, 0, 0, fixed_destination)?;
        assert!(game.cars[1].slot.is_none());
        assert_eq!(game.casts.len(), 1);
        assert_eq!(game.casts[0].from, [0., 0., -2.]);
        assert!(game.casts[0].mine_launch.is_none());
        // Scenario traps retain their owner exclusion even after arming.
        cars[1] = racer(1, -2.);
        let actions = game.tick(&test_rules(item), &cars, 3008, 188, 0, fixed_destination)?;
        assert!(actions.is_empty(), "{item:?}");
        assert_eq!(game.casts[0].phase, "set", "{item:?}");
    }
    Ok(())
}

#[test]
fn room_mines_match_classic_ground_contacts() -> Result<(), String> {
    use crate::item_vectors::{group, GroundContact};

    for case in group::<GroundContact>("groundContact") {
        let item = match case.item {
            17 => Item::Mine,
            45 => Item::DuckMine,
            id => panic!("unknown mine {id}"),
        };
        let mut bank = test_rules(item);
        bank.defs.get_mut(item.name()).unwrap().use_ms = 1000;
        let mut cars = [racer(0, 0.), racer(1, 0.)];
        cars[0].pos = case.local;
        cars[1].pos = case.enemy;
        let mut game = ItemState::new(2, 0, 42);
        let mut course = FixedSite([0.; 3]);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        game.tick_on_course(&bank, &cars, 0, 0, 0, &mut course)?;
        cars[0].pressed = false;
        for at in [999, 1000, 1001] {
            game.tick_on_course(&bank, &cars, at, steps(at), 0, &mut course)?;
            let hits: Vec<_> = game
                .events
                .iter()
                .filter(|event| event.outcome == Outcome::Hit)
                .map(|event| ["local", "enemy"][usize::from(event.target)])
                .collect();
            if at == 1000 {
                assert_eq!(hits, case.targets, "{}", case.id);
            } else {
                assert!(hits.is_empty(), "{} at {at}", case.id);
            }
        }
    }
    Ok(())
}

#[test]
fn team_placed_trap_can_be_triggered_by_teammate() -> Result<(), String> {
    for item in [Item::Banana, Item::Mine] {
        let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 10.)];
        for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
            car.team = Some(team);
        }
        let rules = test_rules(item);
        let mut game = ItemState::new(3, 0, 42);
        let mut course = FixedSite([0.; 3]);
        cars[0].pressed = true;
        game.cars[0].slot = Some(item);
        game.tick_on_course(&rules, &cars, 0, 0, 0, &mut course)?;
        cars[0].pressed = false;
        game.tick_on_course(&rules, &cars, 1504, 94, 0, &mut course)?;
        assert_eq!(game.events.len(), 1, "{item:?}");
        let hit = &game.events[0];
        assert_eq!((hit.owner, hit.target, hit.outcome), (0, 1, Outcome::Hit));
    }
    Ok(())
}

#[test]
fn placed_mine_requires_strict_up_alignment_at_the_same_distance() -> Result<(), String> {
    let rules = test_rules(Item::Mine);
    for dot in [-1., 0.4999, 0.5, 0.5001, 1.] {
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(Item::Mine);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        // Rotating the owner after placing the mine must not rotate its up axis.
        cars[1].anchor[10] = -1.;
        cars[0] = racer(0, -2.);
        cars[0].anchor[8] = (1_f64 - dot * dot).sqrt();
        cars[0].anchor[10] = dot;
        let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(
            matches!(actions.as_slice(), [Action::Impact(_)]),
            dot > 0.5,
            "{dot}"
        );
        if dot <= 0.5 {
            cars[0] = racer(0, -2.);
            assert!(matches!(
                game.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?
                    .as_slice(),
                [Action::Impact(_)]
            ));
        }
    }
    Ok(())
}

#[test]
fn mines_share_egg_defenses_but_only_plain_mines_can_award_lucci() -> Result<(), String> {
    for item in [
        Item::Mine,
        Item::DuckMine,
        Item::EggMine,
        Item::GoldEggMine,
        Item::SpringMine,
        Item::CogWheelMine,
        Item::WaterMine,
    ] {
        for (keys, lucci, shield) in [
            (&["mineWithEggMine"][..], 0, false),
            (&["mineWithKindOfEgg"][..], 0, false),
            (&["mine"][..], 0, false),
            (&["eatMine"][..], 0, false),
            (&["eatMine", "mine"][..], 0, false),
            (&["eatMine", "mine"][..], 100, false),
            (&["eatMine", "mineWithEggMine"][..], 100, true),
            (&["waterMine"][..], 0, false),
        ] {
            let mut rules = test_rules(item);
            rules.karts[0] = 1;
            let d = rules.defs.get_mut(item.name()).unwrap();
            d.duration.extend([
                ("eat", 800),
                ("eatBonus", 900),
                ("guard", 500),
                ("explode", 1000),
            ]);
            d.blast = 1.;
            for key in keys {
                rules
                    .bonuses
                    .entry(1)
                    .or_default()
                    .chance
                    .insert((*key).into(), 100);
            }
            rules.gear[0].lucci_mine = lucci;
            let mut cars = field();
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(item);
            cars[1].pressed = true;
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            cars[0] = racer(0, -2.);
            cars[0].balloon = Some((100, 1));
            if shield {
                game.cars[0].shield_until = 200;
            }
            let before = game.rng;
            let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
            let award = item == Item::Mine && lucci == 100;
            let eat = (item == Item::Mine && keys.contains(&"mine"))
                || (item != Item::WaterMine && keys.iter().any(|s| s.starts_with("mineWith")));
            let blocked = shield || eat || (item == Item::WaterMine && keys.contains(&"waterMine"));
            assert_eq!(
                game.events[0].outcome,
                if blocked {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                },
                "{item:?} {keys:?}"
            );
            assert_eq!(game.awards, u32::from(award));
            if award {
                // A qualifying mine rolls once for the kart and once for
                // the character, including when protection hides the effect.
                let expected = (0..2).fold(before, |seed, _| {
                    seed.wrapping_mul(1664525).wrapping_add(1013904223)
                });
                assert_eq!(game.rng, expected);
            }
            assert_eq!(game.cars[0].shield_until, 0);
            assert_eq!(game.cars[0].slot, None);
            assert_eq!(actions.is_empty(), blocked);
            if eat {
                let phase = game.casts.iter().find(|c| c.target == 0).map(|c| c.phase);
                assert_eq!(
                    phase,
                    if shield {
                        None
                    } else if award {
                        Some("eatBonus")
                    } else {
                        Some("eat")
                    }
                );
            }
        }
    }
    Ok(())
}

#[test]
fn room_projected_trap_owner_and_slope_contacts() -> Result<(), String> {
    struct Course;
    impl ItemCourse for Course {
        fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
            unreachable!()
        }
        fn traps(
            &mut self,
            _: usize,
            car: &Racer,
            item: Item,
        ) -> Result<Option<Vec<TrapSite>>, &'static str> {
            Ok(Some(vec![TrapSite::banana(
                [0.; 3],
                [0.8, 0., 0.6],
                &car.anchor,
                (item == Item::BigBanana).then_some([0., 1., 0.]),
            )]))
        }
    }
    for item in [Item::Banana, Item::BigBanana, Item::Oil, Item::ForceZone] {
        let mut rules = test_rules(item);
        rules.defs.get_mut(item.name()).unwrap().use_ms = 500;
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick_on_course(&rules, &cars, 0, 0, 0, &mut Course)?;
        assert_eq!(game.casts[0].from, [0.; 3], "{item:?}");
        let pose = game.presentation().active[0].ground.unwrap();
        let grace = item == Item::BigBanana;
        if item == Item::BigBanana {
            assert!((pose[8] - 0.8).abs() < 1e-6 && (pose[10] - 0.6).abs() < 1e-6);
            assert!(pose[0] < -0.59 && pose[5] < -0.99 && pose[2] > 0.79);
        }
        for (time, owner, up, expected) in [
            (499, true, 1., false),
            (500, true, 1., !grace),
            (1499, true, 1., !grace),
            (1500, true, 1., true),
            (500, false, -1., item == Item::ForceZone),
            (500, false, 0.5, item == Item::ForceZone),
            (500, false, 1., true),
        ] {
            let mut copy = game.clone();
            let mut field = field();
            let target = if owner { 1 } else { 0 };
            if !owner {
                field[0] = racer(0, 0.);
                field[1] = racer(1, 20.);
            }
            field[target].anchor[10] = up;
            let actions =
                copy.tick_on_course(&rules, &field, time, (time / 16).into(), 0, &mut Course)?;
            assert_eq!(
                matches!(actions.as_slice(), [Action::Impact(_)]),
                expected,
                "{item:?} {time} {target} {up}"
            );
            if expected {
                assert_eq!(copy.events.last().unwrap().target as usize, target);
            }
        }
    }
    Ok(())
}

#[test]
fn banana_contact_reward_is_not_a_generic_shield_bonus() -> Result<(), String> {
    for (resist, shield, full, awards) in [
        (true, false, false, 1),
        (true, true, false, 1),
        (true, false, true, 0),
        (false, true, false, 0),
        (false, false, false, 1),
    ] {
        let mut rules = test_rules(Item::Banana);
        rules
            .defs
            .get_mut("banana")
            .unwrap()
            .duration
            .extend([("eat", 2000), ("disappear", 500)]);
        rules.karts[0] = 1;
        let bonus = rules.bonuses.entry(1).or_default();
        bonus.fired.insert("banana".into(), ("booster".into(), 100));
        if resist {
            bonus.chance.insert("banana".into(), 100);
        }
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(Item::Banana);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        if shield {
            game.cars[0].shield_until = 200;
        }
        if full {
            cars[0].parameters.capacity = 1;
            game.cars[0].slot = Some(Item::Rocket);
        }
        let mut expected = game.rng;
        let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        let outcome = if shield || resist {
            Outcome::Blocked
        } else {
            Outcome::Hit
        };
        let events: Vec<_> = game.events.iter().map(|e| (e.target, e.outcome)).collect();
        assert_eq!(events, [(0, outcome)]);
        // Resistance always rolls the reward, even with a shield or a full inventory.
        let (result, draws) = match (shield, resist) {
            (true, true) => (None, 2),
            (true, false) => (Some((0, "guard", 2004)), 1),
            (false, true) => (Some((0, "eat", 3504)), 2),
            (false, false) => (Some((0, "hit", 3004)), 4),
        };
        for _ in 0..draws {
            roll(&mut expected, 100);
        }
        assert_eq!(game.rng, expected);
        let casts: Vec<_> = game
            .casts
            .iter()
            .map(|c| (c.target, c.phase, c.end))
            .collect();
        assert_eq!(casts, result.as_slice());
        if outcome == Outcome::Hit {
            assert!(matches!(actions.as_slice(), [Action::Impact(0)]));
        } else {
            assert!(actions.is_empty());
        }
        assert_eq!(game.cars[0].shield_expiry(), 0);
        game.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?;
        assert_eq!(game.awards, awards);
        // Contact at 1504 ms grants the item, independently of the launch at 0.
        assert_eq!(
            game.cars[0].usable_at[0],
            if awards == 1 { 2004 } else { 0 }
        );
        assert_eq!(
            game.cars[0].slot,
            if full {
                Some(Item::Rocket)
            } else {
                (awards == 1).then_some(Item::Booster)
            }
        );
        assert_eq!(
            game.cars[0].names().count(),
            usize::from(full || awards == 1)
        );
    }
    Ok(())
}

#[test]
fn ground_traps_only_roll_a_configured_hit_reward() -> Result<(), String> {
    for item in [Item::BigBanana, Item::Oil] {
        let mut rules = test_rules(item);
        let bonus = rules.bonuses.entry(0).or_default();
        bonus.chance.insert("banana".into(), 100);
        bonus
            .fired
            .insert(item.name().into(), ("booster".into(), 100));
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        let next = game.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.cars[0].slot, Some(Item::Booster));
        assert_eq!(game.awards, 1);
        assert_eq!(game.rng, next);
    }
    Ok(())
}

#[test]
fn force_zone_skips_only_the_explicit_zero_character_draw() -> Result<(), String> {
    // Seed 42 yields 8, 57, 22 after launch. The shield prevents impact
    // draws and still gives guard feedback when resistance fails.
    for (zero_id, chance, guard, awards, draws) in [
        (true, 0, true, 0, 2),
        (true, 100, true, 0, 2),
        (false, 0, false, 0, 3),
        (false, 100, false, 1, 2),
    ] {
        let mut rules = test_rules(Item::ForceZone);
        rules.karts[0] = 153;
        rules
            .bonuses
            .entry(153)
            .or_default()
            .chance
            .extend([("eatForceZone".into(), 100), ("forceZone".into(), 23)]);
        rules.gear[0].zero_character_id = zero_id;
        rules.gear[0].lucci_force_zone = chance;
        let wire = serde_json::to_value(rules.gear[0]).unwrap();
        assert_eq!(
            wire.get("zero_character_id").and_then(|v| v.as_bool()),
            zero_id.then_some(true)
        );
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(Item::ForceZone);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        game.cars[0].shield_until = 200;
        let mut expected = game.rng;
        for _ in 0..draws {
            roll(&mut expected, 100);
        }
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.rng, expected, "{zero_id} {chance}");
        assert_eq!(game.awards, awards);
        assert_eq!(
            game.casts.first().map(|c| c.phase),
            guard.then_some("guard")
        );
        assert_eq!(game.cars[0].shield_expiry(), 0);
    }
    Ok(())
}

#[test]
fn force_zone_resistance_and_bonus_are_separate_checks() -> Result<(), String> {
    for (eat, character, resist, shield, phase, awards, draws) in [
        // After launch, seed 42 rolls 8, 57, 22. A failed first check
        // skips the character roll, leaving 57 for ordinary resistance.
        // Unblocked hits also take two impact rolls.
        (8, 100, 57, false, Some("hit"), 0, 4),
        (8, 100, 58, false, Some("eat"), 0, 2),
        (9, 57, 22, false, Some("hit"), 0, 5),
        (9, 57, 23, false, Some("eat"), 0, 3),
        (9, 58, 0, false, Some("eatBonus"), 1, 2),
        (9, 57, 23, true, None, 0, 3),
        (9, 58, 0, true, None, 1, 2),
        (0, 100, 100, false, Some("eat"), 0, 2),
        (100, 0, 0, false, Some("hit"), 0, 5),
        (100, 0, 100, false, Some("eat"), 0, 3),
        (100, 100, 0, false, Some("eatBonus"), 1, 2),
        (100, 100, 100, true, None, 1, 2),
        (0, 0, 100, true, None, 0, 2),
        (0, 0, 0, true, Some("guard"), 0, 2),
    ] {
        let mut rules = test_rules(Item::ForceZone);
        rules.defs.get_mut("forceZone").unwrap().duration.extend([
            ("eat", 3000),
            ("eatBonus", 3000),
            ("disappear", 500),
        ]);
        rules.karts[0] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .extend([("eatForceZone".into(), eat), ("forceZone".into(), resist)]);
        rules.gear[0].lucci_force_zone = character;
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        game.cars[1].slot = Some(Item::ForceZone);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        if shield {
            game.cars[0].shield_until = 200;
        }
        let expected_rng = (0..draws).fold(game.rng, |seed, _| {
            seed.wrapping_mul(1664525).wrapping_add(1013904223)
        });
        let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert!(game.casts.iter().all(|c| c.phase != "disappear"));
        assert_eq!(game.casts.first().map(|c| c.phase), phase);
        assert_eq!(actions.is_empty(), phase != Some("hit"));
        assert_eq!(
            game.rng, expected_rng,
            "{eat} {character} {resist} {shield}"
        );
        assert_eq!(game.awards, awards);
        assert_eq!(game.cars[0].shield_expiry(), 0);
    }
    Ok(())
}

#[test]
fn ex_contacts_share_one_window_before_defense_and_trap_consumption() -> Result<(), String> {
    let items = [Item::Banana, Item::Oil, Item::Siren, Item::SirenShield];
    let mut rules = test_rules(Item::Oil);
    for item in items {
        let mut def = test_rules(item).defs.remove(item.name()).unwrap();
        def.use_ms = if item.siren() { 128 } else { 0 };
        def.affect_ms = 64;
        rules.defs.insert(item.name().into(), def);
    }
    for first in items {
        for next in items {
            let mut cars = [racer(0, 0.), racer(1, -2.), racer(2, 50.)];
            cars[1].parameters = ItemParameters::story_npc(true);
            let mut game = ItemState::new(3, 0, 42);
            for (now, launch, expected) in [
                (0, Some(first), Some(first)),
                (16, Some(next), None),
                (63, None, None),
                (64, None, Some(next)),
            ] {
                cars[0].pressed = launch.is_some();
                game.cars[0].slot = launch;
                let actions = game.tick(
                    &rules,
                    &cars,
                    now,
                    u64::from(now / 16),
                    0,
                    fixed_destination,
                )?;
                let hits: Vec<_> = game
                    .events
                    .iter()
                    .filter(|e| e.target == 1 && e.outcome == Outcome::Hit)
                    .map(|e| e.item)
                    .collect();
                assert_eq!(
                    hits,
                    expected.as_slice(),
                    "{first:?} then {next:?} at {now}"
                );
                assert_eq!(
                    actions
                        .iter()
                        .filter(|a| matches!(a, Action::Impact(_)))
                        .count(),
                    hits.len()
                );
                assert_eq!(game.cars[1].hit_until, 0);
                assert_eq!(
                    game.cars[1].contact_until,
                    Some(if now < 64 { 64 } else { 128 })
                );
                assert!(!game
                    .casts
                    .iter()
                    .any(|c| c.target == 1 && c.is_anchored_hit()));
            }
        }
    }
    Ok(())
}

#[test]
fn simultaneous_ex_traps_leave_the_second_trap_for_another_driver() -> Result<(), String> {
    let mut rules = test_rules(Item::Oil);
    rules.defs.extend(test_rules(Item::Banana).defs);
    for def in rules.defs.values_mut() {
        def.use_ms = 0;
        def.radius = 1.;
    }
    let mut cars = [racer(0, 0.), racer(1, -2.), racer(2, 0.)];
    cars[1].parameters = ItemParameters::story_npc(true);
    let mut game = ItemState::new(3, 0, 42);
    for (owner, item) in [(0, Item::Oil), (2, Item::Banana)] {
        cars[owner].pressed = true;
        game.cars[owner].slot = Some(item);
    }
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.cars[1].contact_until, Some(1500));
    assert_eq!(
        game.events
            .iter()
            .filter(|e| e.outcome == Outcome::Hit)
            .count(),
        1
    );
    cars[0] = racer(0, -2.);
    cars[2].pressed = false;
    game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
    assert!(game
        .events
        .iter()
        .any(|e| e.target == 0 && e.item == Item::Banana && e.outcome == Outcome::Hit));
    assert!(game.cars[0].hit_until > 1);
    Ok(())
}

#[test]
fn barricades_sample_the_original_leader_at_deployment_and_hit_independently() -> Result<(), String>
{
    for (item, radius, hit) in [
        (Item::Barricade, 4.3, 500),
        (Item::AbyssBarricade, 4.5, 2000),
    ] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.use_ms = 1000;
        d.use_size = 70.;
        d.affect_ms = hit;
        d.radius = 10.;
        d.blast = radius;
        d.duration
            .extend([("set", 266), ("active", 5000), ("disappear", 500)]);
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick_story(&rules, &cars, 0, 0, 0, |i, ahead| {
            assert_eq!((i, ahead), (2, 70.));
            Ok([0., 0., 92., 0., 0., 1., 0., 1., 0.])
        })?;
        assert_eq!(game.casts.len(), 1);
        assert!(game.cars[1].slot.is_none());
        cars[1].pressed = false;
        cars[0].distance = 300.;
        game.tick_story(&rules, &cars, 1000, 63, 0, |i, ahead| {
            assert_eq!((i, ahead), (2, 70.));
            Ok([0., 0., 100., 0., 0., 1., 0., 1., 0.])
        })?;
        assert_eq!(game.casts.len(), 3, "{item:?}");
        for (i, c) in game.casts.iter().enumerate() {
            assert_eq!(c.phase, "set");
            assert_eq!(c.end, 1266);
            cars[i].pos = c.from;
        }
        assert_eq!(cars[0].pos, [0., 0., 100.]);
        assert_eq!(cars[1].pos, [-10., 0., 110.]);
        assert_eq!(cars[2].pos, [10., 0., 110.]);
        let before = game.tick(&rules, &cars, 1265, 79, 0, fixed_destination)?;
        assert!(before.is_empty());
        let mut idle = game.clone();
        for shield in [false, true] {
            let mut one = game.clone();
            let mut stacked = field();
            // The first two receivers touch the same post. Its f32 radius
            // includes this distance, even though f64 would reject it.
            stacked[0].pos = [radius + 1e-8, 0., 100.];
            stacked[1].pos = cars[0].pos;
            if shield {
                one.cars[0].shield_until = 300;
            }
            let actions = one.tick(&rules, &stacked, 1266, 79, 0, fixed_destination)?;
            assert_eq!(actions.len(), usize::from(!shield));
            assert_eq!(one.events[0].target, 0);
            assert_eq!(one.casts.iter().filter(|c| c.phase == "active").count(), 2);
            assert_eq!(
                one.casts.iter().filter(|c| c.phase == "disappear").count(),
                1
            );
        }
        let actions = game.tick(&rules, &cars, 1266, 79, 0, fixed_destination)?;
        assert_eq!(actions.len(), 3);
        assert_eq!(
            game.casts.iter().filter(|c| c.phase == "disappear").count(),
            3
        );
        for action in actions {
            let Action::Impact(i) = action else {
                panic!("expected impact")
            };
            assert_eq!(game.casts[i].end, 1266 + hit);
        }
        cars = field();
        game.tick(&rules, &cars, 3266, 205, 0, fixed_destination)?;
        assert!(game.casts.is_empty());
        idle.tick(&rules, &cars, 6266, 392, 0, fixed_destination)?;
        assert_eq!(idle.casts.len(), 3);
        assert!(idle.casts.iter().all(|c| c.phase == "disappear"));
        idle.tick(&rules, &cars, 6766, 423, 0, fixed_destination)?;
        assert!(idle.casts.is_empty());
    }
    Ok(())
}

#[test]
fn projected_traps_keep_the_launch_deadline_and_draw_for_missing_kart_rows() -> Result<(), String> {
    for (item, draws) in [
        (Item::Banana, 1),
        (Item::BigBanana, 0),
        (Item::Oil, 0),
        (Item::ForceZone, 2),
    ] {
        for kart in [0, 777] {
            let mut rules = test_rules(item);
            rules.karts[0] = kart;
            rules.defs.get_mut(item.name()).unwrap().use_ms = 500;
            let mut cars = field();
            let mut game = ItemState::new(3, 0, 42);
            cars[1].pressed = true;
            game.cars[1].slot = Some(item);
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            cars[0] = racer(0, 20.);
            game.tick(&rules, &cars, 512, 32, 0, fixed_destination)?;
            assert_eq!((game.casts[0].impact, game.casts[0].end), (500, 30500));
            // A shield isolates the defensive draws from impact rewards.
            game.cars[0].shield_until = 300;
            cars[0] = racer(0, -2.);
            let mut expected = game.rng;
            for _ in 0..if kart == 0 { 0 } else { draws } {
                roll(&mut expected, 100);
            }
            game.tick(&rules, &cars, 528, 33, 0, fixed_destination)?;
            assert_eq!(game.events[0].outcome, Outcome::Blocked);
            assert_eq!(game.rng, expected, "{item:?} {kart}");
        }
    }
    Ok(())
}

#[test]
fn late_siren_samples_do_not_extend_contact() -> Result<(), String> {
    for (item, launch, deadline) in [(Item::Siren, 3000, 3000), (Item::SirenShield, 200, 2200)] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.use_ms = launch;
        d.affect_ms = 2000;
        if item == Item::SirenShield {
            d.duration.insert("siren", 2000);
        }
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        game.tick(&rules, &cars, 208, 13, 0, fixed_destination)?;
        if item == Item::SirenShield {
            assert_eq!((game.casts[0].impact, game.casts[0].end), (200, deadline));
        }
        cars[0] = racer(0, 1.);
        for (now, hits) in [(deadline - 1, 1), (deadline, 0), (deadline + 1, 0)] {
            let actions =
                game.clone()
                    .tick(&rules, &cars, now, steps(now), 0, fixed_destination)?;
            assert_eq!(actions.len(), hits, "{item:?} {now}");
        }
    }
    Ok(())
}

#[test]
fn projected_traps_consume_only_the_first_contact_at_the_radius() -> Result<(), String> {
    use Item::*;
    for (item, radius) in [
        (Banana, 2.),
        (BigBanana, 7.5),
        (Oil, 2.),
        (ForceZone, 3.),
        (Mine, 2.),
    ] {
        let mut rules = test_rules(item);
        rules.defs.get_mut(item.name()).unwrap().radius = radius;
        for target in 0..3 {
            let mut game = ItemState::new(3, 0, 42);
            let mut cars = field();
            let mut course = FixedSite([0.; 3]);
            for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
                car.team = Some(team);
                car.pos = [radius + 0.01, 0., 0.];
            }
            game.cars[0].slot = Some(item);
            for now in [0, 2500, 2512, 2528, 2544] {
                cars[0].pressed = now == 0;
                if now == 2512 {
                    cars[target].pos[0] = radius;
                }
                if now == 2528 {
                    cars[target].pos[0] = radius + 0.01;
                }
                if now == 2544 {
                    for car in &mut cars {
                        car.pos = [0.; 3];
                    }
                }
                game.tick_on_course(&rules, &cars, now, steps(now), 0, &mut course)?;
                if now == 0 {
                    continue;
                }
                let hits: Vec<_> = game.events.iter().map(|e| (e.target, e.outcome)).collect();
                let expected = (now == 2512).then_some((target as u8, Outcome::Hit));
                assert_eq!(
                    hits,
                    expected.as_slice(),
                    "{item:?} target {target} at {now}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn siren_body_contacts_skip_the_team_and_repeat_after_recovery() -> Result<(), String> {
    struct Contact;
    impl ItemCourse for Contact {
        fn contact_sources(&self) -> Option<[u8; 8]> {
            Some([2, 0, 2, 0, 0, 0, 0, 0])
        }
        fn ahead(&mut self, _: usize, _: f64) -> Result<Point, &'static str> {
            unreachable!()
        }
        fn traps(
            &mut self,
            _: usize,
            _: &Racer,
            _: Item,
        ) -> Result<Option<Vec<TrapSite>>, &'static str> {
            unreachable!()
        }
    }
    for item in [Item::Siren, Item::SirenShield] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.use_ms = if item == Item::Siren { 3000 } else { 200 };
        d.affect_ms = 2000;
        d.duration.insert("siren", 2000);
        for enemy in [0, 2] {
            let mut cars = field();
            for car in &mut cars {
                car.team = Some(1);
            }
            cars[enemy].team = Some(2);
            let mut game = ItemState::new(3, 0, 42);
            game.cars[1].slot = Some(item);
            for step in [0, 1, 124, 125] {
                cars[1].pressed = step == 0;
                game.tick_on_course(&rules, &cars, step * 16, step.into(), 0, &mut Contact)?;
                let hits: Vec<_> = game
                    .events
                    .iter()
                    .filter(|e| e.outcome == Outcome::Hit)
                    .map(|e| e.target)
                    .collect();
                let expected = matches!(step, 0 | 125).then_some(enemy as u8);
                assert_eq!(hits, expected.as_slice(), "{item:?} step {step}");
            }
        }
    }
    Ok(())
}
