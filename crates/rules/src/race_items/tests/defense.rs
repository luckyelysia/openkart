use super::*;

#[test]
fn siren_boost_is_independent_of_the_launch_and_contact_clocks() -> Result<(), String> {
    for (item, launch, boost) in [(Item::SirenShield, 200, 2000), (Item::Siren, 3000, 3000)] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.use_ms = launch;
        d.affect_ms = 2000;
        if item == Item::SirenShield {
            d.duration.insert("siren", 2000);
        }
        let mut cars = field();
        cars[1].pressed = true;
        let mut run = ItemState::new(3, 0, 42);
        run.cars[1].slot = Some(item);
        let actions = run.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        assert!(
            matches!(actions.as_slice(), [Action::SirenBoost(1, life)] if *life == boost),
            "{item:?} {actions:?}"
        );
        assert!(run.cars[1].slot.is_none());
        assert_eq!(run.casts[0].impact, launch);
        if item == Item::SirenShield {
            assert_eq!(run.cars[1].siren_shield_until, Some(steps(2200)));
        }
    }
    Ok(())
}

#[test]
fn siren_shield_uses_body_contacts_across_launch() -> Result<(), String> {
    struct Course(bool);
    impl ItemCourse for Course {
        fn contact_sources(&self) -> Option<[u8; 8]> {
            let mut sources = [0; 8];
            if self.0 {
                sources[0] = 1 << 1;
                sources[2] = 1 << 1;
            }
            Some(sources)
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
    let mut rules = test_rules(Item::SirenShield);
    let d = rules.defs.get_mut("sirenShield").unwrap();
    d.use_ms = 200;
    d.duration.insert("siren", 2000);
    let mut cars = field();
    cars[0].team = Some(2);
    cars[1].team = Some(1);
    cars[2].team = Some(1);
    for contact in [0, 12, 13, 14] {
        let mut run = ItemState::new(3, 0, 42);
        run.cars[1].slot = Some(Item::SirenShield);
        for step in 0..16u32 {
            cars[1].pressed = step == 0;
            run.tick_on_course(
                &rules,
                &cars,
                step * 16,
                step.into(),
                0,
                &mut Course(step >= contact),
            )?;
            let mut events = run.events.iter();
            if step == 0 {
                assert_eq!(events.next().unwrap().outcome, Outcome::Cast);
            }
            if step == contact {
                let e = events.next().unwrap();
                assert_eq!(
                    (e.owner, e.target, e.item, e.outcome),
                    (1, 0, Item::SirenShield, Outcome::Hit)
                );
            }
            assert!(events.next().is_none());
        }
    }
    Ok(())
}

#[test]
fn siren_checks_the_receiver_after_existing_defenses() -> Result<(), String> {
    use ItemMode::*;
    for item in [Item::Siren, Item::SirenShield] {
        for (mode, defense, resistant, blocked) in [
            (Ordinary, None, false, false),
            (Ordinary, None, true, true),
            (DeathMatchTeam, None, true, false),
            (Ordinary, Some(Item::Shield), true, true),
            (Ordinary, Some(Item::GoldShield), false, true),
            (Ordinary, Some(Item::Angel), false, true),
            (Ordinary, Some(Item::SirenShield), false, false),
        ] {
            let mut rules = test_rules(item);
            rules.mode = mode;
            rules.karts = vec![if resistant { 1 } else { 2 }, 1, 1];
            rules
                .bonuses
                .entry(1)
                .or_default()
                .chance
                .insert("siren".into(), 100);
            if let Some(d) = defense {
                rules.defs.extend(test_rules(d).defs);
            }
            for d in rules.defs.values_mut() {
                d.duration.insert("siren", 2000);
            }
            let mut game = ItemState::new(3, 0, 42);
            let mut cars = field();
            cars[0] = racer(0, 1.);
            cars[0].balloon = Some((100, 1));
            cars[0].pressed = defense.is_some();
            cars[1].pressed = true;
            cars[1].team = Some(1);
            cars[2] = racer(2, 1.);
            cars[2].team = Some(1);
            game.cars[0].slot = defense;
            game.cars[1].slot = Some(item);
            let actions = game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            assert!(actions
                .iter()
                .any(|a| matches!(a, Action::SirenBoost(1, _))));
            let event = game
                .events
                .iter()
                .find(|e| e.owner == 1 && e.target == 0)
                .unwrap();
            assert_eq!(
                event.outcome,
                if blocked {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                },
                "{item:?} {mode:?} {defense:?}"
            );
            assert_eq!(game.cars[0].hit_until > 0, !blocked);
            assert!(game.events.iter().all(|e| e.owner != 1 || e.target != 2));
            assert_eq!(game.presentation().balloons[0], 0);
            if defense == Some(Item::Shield) {
                assert!(game.cars[0].shield_until > game.step);
            }
        }
    }
    Ok(())
}

#[test]
fn disabling_the_ordinary_siren_roll_leaves_shielded_sirens_unchanged() -> Result<(), String> {
    for item in [Item::Siren, Item::SirenShield] {
        let mut rules = test_rules(item);
        rules.siren_kart_roll = false;
        rules
            .defs
            .get_mut(item.name())
            .unwrap()
            .duration
            .insert("siren", 2000);
        rules.karts[0] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .insert("siren".into(), 100);
        let mut cars = field();
        let mut state = ItemState::new(3, 0, 42);
        state.cars[1].slot = Some(item);
        cars[1].pressed = true;
        state.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        let mut expected = state.rng;
        let outcome = if item == Item::Siren {
            Outcome::Hit
        } else {
            roll(&mut expected, 100);
            Outcome::Blocked
        };
        cars[1].pressed = false;
        cars[0].pos[2] = 1.;
        state.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
        assert_eq!(state.events[0].outcome, outcome);
        assert_eq!(state.rng, expected);
    }
    Ok(())
}

#[test]
fn special_shield_bypasses_siren_but_mines_still_check_the_kart() -> Result<(), String> {
    for item in [Item::Siren, Item::Mine, Item::EggMine] {
        let run = |resistant: bool| -> Result<_, String> {
            let mut rules = test_rules(item);
            if item == Item::Siren {
                // At 1504 ms the real siren is still active and mines have armed.
                rules.defs.get_mut(item.name()).unwrap().use_ms = 3000;
            }
            rules.karts[0] = 1;
            if resistant {
                let bonus = rules.bonuses.entry(1).or_default();
                bonus.chance.insert("siren".into(), 100);
                bonus.chance.insert("mineWithEggMine".into(), 100);
            }
            let mut game = ItemState::new(3, 0, 42);
            let mut cars = field();
            cars[1].pressed = true;
            game.cars[1].slot = Some(item);
            game.cars[0].special_shield_until = 200;
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
            cars[0] = racer(0, -2.);
            assert!(game
                .tick(&rules, &cars, 1504, 94, 0, fixed_destination)?
                .is_empty());
            assert_eq!(game.events[0].outcome, Outcome::Blocked);
            assert_eq!(game.cars[0].special_shield_until, 200);
            assert_eq!(game.awards, 0);
            Ok(game.rng)
        };
        assert_eq!(run(false)? == run(true)?, item == Item::Siren);
    }
    Ok(())
}

#[test]
fn siren_contact_keeps_overlapping_shields_independent() -> Result<(), String> {
    for defenses in [
        [Item::Shield, Item::SirenShield],
        [Item::SirenShield, Item::Shield],
    ] {
        let mut rules = test_rules(Item::Siren);
        rules.defs.extend(test_rules(Item::Shield).defs);
        rules.defs.extend(test_rules(Item::SirenShield).defs);
        let shield = rules.defs.get_mut("shield").unwrap();
        shield.use_ms = 200;
        shield.affect_ms = 0;
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[0].pressed = true;
        // The returning siren can spin the two attackers during launch.
        // Keep them able to fire while testing the first car's shields.
        game.cars[1].shield_until = 30;
        game.cars[2].shield_until = 30;
        for (step, item) in defenses.into_iter().enumerate() {
            game.cars[0].slot = Some(item);
            game.tick(
                &rules,
                &cars,
                step as u32 * 16,
                step as u64,
                0,
                fixed_destination,
            )?;
        }
        cars[0] = racer(0, 1.);
        cars[1].pressed = true;
        game.cars[1].slot = Some(Item::Siren);
        game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
        assert!(game
            .events
            .iter()
            .any(|e| e.owner == 1 && e.target == 0 && e.outcome == Outcome::Blocked));
        // The ordinary shield has now expired. The longer siren shield alone
        // must not block another siren, even though it still protects from mines.
        cars[1].pressed = false;
        cars[2] = racer(2, 3.);
        cars[2].pressed = true;
        game.cars[2].slot = Some(Item::Siren);
        game.tick(&rules, &cars, 240, 15, 0, fixed_destination)?;
        assert!(game
            .events
            .iter()
            .any(|e| e.owner == 2 && e.target == 0 && e.outcome == Outcome::Hit));
        assert_eq!(game.cars[0].shield_until, 0);
        assert!(game.cars[0].shield_expiry() > game.step);
        rules.defs.extend(test_rules(Item::EggMine).defs);
        cars[1].pressed = true;
        cars[2].pressed = false;
        game.cars[1].slot = Some(Item::EggMine);
        game.tick(&rules, &cars, 256, 16, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[0] = racer(0, -2.);
        game.tick(&rules, &cars, 1760, 110, 0, fixed_destination)?;
        assert!(game
            .events
            .iter()
            .any(|e| e.item == Item::EggMine && e.target == 0 && e.outcome == Outcome::Blocked));
        assert_eq!(game.cars[0].shield_expiry(), 0);
    }
    Ok(())
}

#[test]
fn pet_blocks_are_per_target_and_do_not_spend_a_balloon() -> Result<(), String> {
    for item in [
        Item::Rocket,
        Item::CokeRocket,
        Item::CokeRocketWorldCup,
        Item::WaterBomb,
        Item::SnowBomb,
        Item::WaterFly,
        Item::GuideRocket,
        Item::RandomRocket,
        Item::PrisonBomb,
        Item::InfectedWaterFly,
    ] {
        let mut rules = test_rules(item);
        rules.defs.get_mut(item.name()).unwrap().blast = 5.;
        let gear = &mut rules.gear[0];
        gear.pet_rocket = Some(100);
        gear.pet_water_fly = Some(100);
        // Give the other target only the opposite bomb defense.
        gear.pet_snow_bomb = (item == Item::SnowBomb).then_some(100);
        gear.pet_water_bomb = (item != Item::SnowBomb).then_some(100);
        rules.gear[2].pet_snow_bomb = (item == Item::WaterBomb).then_some(100);
        rules.gear[2].pet_water_bomb = (item == Item::SnowBomb).then_some(100);
        let mut cars = field();
        let protected = matches!(
            item,
            Item::Rocket
                | Item::CokeRocket
                | Item::CokeRocketWorldCup
                | Item::WaterBomb
                | Item::SnowBomb
                | Item::WaterFly
        );
        if protected {
            cars[0].balloon = Some((100, 1));
        }
        cars[2].active = matches!(item, Item::WaterBomb | Item::SnowBomb);
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        let mut replay = game.clone();
        let mut shield = game.clone();
        shield.cars[0].shield_until = 200;
        for state in [&mut game, &mut replay, &mut shield] {
            state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        }
        assert_eq!(game, replay);
        assert_eq!(game.cars[0].balloon_ready, 0);
        assert_eq!(game.awards, 0);
        let expected = if protected {
            Outcome::Blocked
        } else {
            Outcome::Hit
        };
        assert!(
            game.events
                .iter()
                .any(|e| e.target == 0 && e.outcome == expected),
            "{item:?} {:?}",
            game.events
        );
        if protected {
            assert_eq!(shield.cars[0].shield_until, 0);
        }
        if matches!(item, Item::WaterBomb | Item::SnowBomb) {
            // Only the water bomb skips the pet roll on a shield contact.
            assert_eq!(shield.rng == game.rng, item == Item::SnowBomb);
            assert!(game
                .events
                .iter()
                .any(|e| e.target == 2 && e.outcome == Outcome::Hit));
        }
    }
    Ok(())
}

#[test]
fn rocket_kart_resistance_gets_its_own_roll_after_the_pet_misses() -> Result<(), String> {
    for item in [Item::Rocket, Item::CokeRocket, Item::CokeRocketWorldCup] {
        let mut rules = test_rules(item);
        rules.karts[0] = 1;
        rules.gear[0].pet_rocket = Some(20);
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .insert("rocket".into(), 55);
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        cars[1].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        game.rng = 1800; // 93 for the pet, 54 for the kart.
        let mut plain = game.clone();
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        rules.gear[0].pet_rocket = None;
        plain.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(plain.events[0].outcome, Outcome::Hit);
    }
    Ok(())
}

#[test]
fn active_shield_is_spent_even_on_a_kart_with_contact_resistance() -> Result<(), String> {
    for (item, key) in [
        (Item::Rocket, "rocket"),
        (Item::CokeRocket, "rocket"),
        (Item::CokeRocketWorldCup, "rocket"),
        (Item::WaterFly, "waterfly"),
        (Item::WaterBomb, "onlyWaterBomb"),
    ] {
        let mut rules = test_rules(item);
        rules.karts[0] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .insert(key.into(), 100);
        let mut cars = field();
        cars[2].active = false;
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        game.cars[0].shield_until = 200;
        let before = game.rng;
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.events[0].outcome, Outcome::Blocked);
        assert_eq!(game.cars[0].shield_until, 0, "{item:?}");
        assert_eq!(
            game.rng == before,
            matches!(item, Item::WaterBomb | Item::WaterFly)
        );
    }
    Ok(())
}

#[test]
fn simultaneous_bomb_contacts_keep_defense_draws_and_impact_indices() -> Result<(), String> {
    use Outcome::{Blocked, Hit};
    let mut rules = test_rules(Item::WaterBomb);
    let bomb = rules.defs.get_mut("waterBomb").unwrap();
    bomb.duration.insert("post", 500);
    rules.karts = vec![1, 1, 0, 0];
    rules.gear.push(Default::default());
    rules.gear[0].pet_water_bomb = Some(100);
    rules.gear[1].pet_water_bomb = Some(8);
    let bonus = rules.bonuses.entry(1).or_default();
    bonus.chance.insert("onlyWaterBomb".into(), 58);
    let mut cars = (0..4).map(|i| racer(i, 20.)).collect::<Vec<_>>();
    let mut game = ItemState::new(4, 0, 42);
    game.cars[0].shield_until = 200;
    game.cars[1].slot = Some(Item::WaterBomb);
    cars[1].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    let actions = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    // The shield skips both draws. The caster's pet misses on 8 and the kart resists on 57.
    assert_eq!(game.rng, 2_479_403_867);
    let mut expected = vec![Inventory::default(); 4];
    expected[2].hit_until = 188;
    expected[3].hit_until = 188;
    assert_eq!(game.cars, expected);
    let events: Vec<_> = game.events.iter().map(|e| (e.target, e.outcome)).collect();
    assert_eq!(events, [(0, Blocked), (1, Blocked), (2, Hit), (3, Hit)]);
    assert!(matches!(
        actions.as_slice(),
        [Action::Impact(2), Action::Impact(3)]
    ));
    let phases = |game: &ItemState| {
        game.casts
            .iter()
            .map(|c| (c.target, c.phase, c.end))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        phases(&game),
        [
            (0, "guard", 2004),
            (1, "guard", 2004),
            (2, "hit", 3004),
            (3, "hit", 3004),
            (1, "set", 31500)
        ]
    );
    game.tick(&rules, &cars, 3008, 188, 0, fixed_destination)?;
    assert_eq!(
        phases(&game),
        [(2, "post", 3508), (3, "post", 3508), (1, "set", 31500)]
    );
    assert!(game.events.is_empty());
    assert_eq!(game.rng, 2_479_403_867);
    Ok(())
}

#[test]
fn water_mine_checks_escape_only_after_shield_and_resistance() -> Result<(), String> {
    let mut rules = test_rules(Item::WaterMine);
    let d = rules.defs.get_mut("waterMine").unwrap();
    d.blast = 1.;
    d.duration.insert("explode", 1000);
    rules.karts[0] = 1;
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    cars[1].pressed = true;
    game.cars[1].slot = Some(Item::WaterMine);
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    cars[0] = racer(0, -2.);
    for (shield, resistance, angel, phase) in [
        (true, 100, 100, "guard"),
        (false, 100, 100, "guard"),
        (false, 0, 100, "escape"),
        (false, 0, 0, "hit"),
    ] {
        let bonus = rules.bonuses.entry(1).or_default();
        bonus.chance.insert("waterMine".into(), resistance);
        bonus.chance.insert("waterAngel".into(), angel);
        let mut state = game.clone();
        if shield {
            state.cars[0].shield_until = 200;
        }
        let actions = state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(state.cars[0].shield_until, 0);
        assert_eq!(state.rng == game.rng, shield);
        assert_eq!(actions.is_empty(), phase == "guard");
        let hit = state.casts.iter().find(|c| c.target == 0).unwrap();
        assert_eq!(hit.phase, phase);
        if phase != "guard" {
            let life = if phase == "escape" { 600 } else { 1500 };
            assert_eq!(hit.end, 1504 + life);
            assert_eq!(state.cars[0].hit_until, 94 + steps(life));
        }
    }
    Ok(())
}

#[test]
fn hit_expiry_unlocks_before_input_even_within_one_step() -> Result<(), String> {
    let (mut game, rules, mut cars) = water_fly_hit()?;
    game.cars[0].slot = Some(Item::WaterFly);
    cars[0].pressed = true;
    for now in [3003, 3004] {
        game.tick(&rules, &cars, now, 187, 0, fixed_destination)?;
        assert_eq!(game.cars[0].slot.is_some(), now < 3004);
        assert_eq!(game.cars[0].hit_until != 0, now < 3004);
    }
    assert_eq!(game.events[0].outcome, Outcome::Cast);
    Ok(())
}

#[test]
fn second_hit_cannot_extend_the_first_but_can_land_after_escape() -> Result<(), String> {
    let (mut game, mut rules, mut cars) = water_fly_hit()?;
    rules.defs.get_mut("waterFly").unwrap().use_ms = 800;
    game.cars[1].slot = Some(Item::WaterFly);
    cars[1].pressed = true;
    game.tick_on_course(&rules, &cars, 1504, 94, 0, &mut NoCourse)?;
    cars[1].pressed = false;
    for escaped in [false, true] {
        let mut state = game.clone();
        if escaped {
            state.casts[0].end = 2304;
        }
        let actions = state.tick_on_course(&rules, &cars, 2304, 144, 0, &mut NoCourse)?;
        let (outcome, until) = if escaped {
            (Outcome::Hit, 238)
        } else {
            (Outcome::Miss, 188)
        };
        assert_eq!(state.events[0].outcome, outcome);
        assert_eq!(state.cars[0].hit_until, until);
        assert_eq!(actions.len(), usize::from(escaped));
    }
    Ok(())
}

#[test]
fn super_shield_requests_its_own_boost_independent_of_shield_life() -> Result<(), String> {
    let rules = test_rules(Item::SuperShield);
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(Item::SuperShield);
    let mut cars = field();
    cars[1].pressed = true;
    let actions = game.tick_on_course(&rules, &cars, 16, 1, 0, &mut NoCourse)?;
    assert!(matches!(
        actions.as_slice(),
        [Action::SuperShieldBoost(1, 3000)]
    ));
    assert_eq!(game.casts.len(), 1);
    Ok(())
}

#[test]
fn overlapping_devils_resolve_each_axis_and_resistance_independently() -> Result<(), String> {
    use Item::*;
    let mut rules = test_rules(Devil);
    for (item, life) in [(Devil, 3000), (NewDevil, 5000)] {
        rules.defs.insert(
            item.name().into(),
            Definition {
                use_ms: 500,
                affect_ms: life,
                duration: BTreeMap::from([("pre", 1000), ("escape", 2000), ("special", 2000)]),
                ..Default::default()
            },
        );
    }
    rules.karts[2] = 7;
    for pair in [[Devil, NewDevil], [NewDevil, Devil]] {
        for gap in [0, 1] {
            for (kart, pet, special, phase, draws) in [
                (100, Some(100), true, "escape", 1),
                (0, Some(100), true, "escape", 2),
                (0, Some(0), true, "special", 2),
                (0, None, false, "hit", 1),
                (0, Some(0), false, "hit", 2),
            ] {
                rules
                    .bonuses
                    .entry(7)
                    .or_default()
                    .chance
                    .insert("devil".into(), kart);
                rules.gear[2].pet_devil = pet;
                let mut game = ItemState::new(3, 0, 73);
                let mut cars = field();
                for (i, car) in cars.iter_mut().enumerate() {
                    car.team = Some(u8::from(i == 2));
                }
                game.cars[2].shield_until = 500;
                game.cars[2].special_shield_until = if special { 500 } else { 0 };
                for (i, item) in pair.into_iter().enumerate() {
                    game.cars[i].slot = Some(item);
                }
                let mut expected = game.rng;
                for now in [
                    31, 32, 1030, 1031, 1032, 3030, 3031, 3032, 4030, 4031, 4032, 6030, 6031, 6032,
                ] {
                    cars[0].pressed = now == 31;
                    cars[1].pressed = now == 31 + gap;
                    let actions = game.tick(
                        &rules,
                        &cars,
                        now,
                        (now / TICK_MS).into(),
                        0,
                        fixed_destination,
                    )?;
                    if now == 32 {
                        expected = game.rng;
                        assert!(game.cars[..2].iter().all(|c| c.slot.is_none()));
                    }
                    if now < 1030 {
                        continue;
                    }
                    let mut hits = Vec::new();
                    for (i, item) in pair.into_iter().enumerate() {
                        let at = 1031 + i as u32 * gap;
                        if now == at {
                            for _ in 0..draws {
                                roll(&mut expected, 100);
                            }
                            if phase == "hit" {
                                hits.push(item);
                            }
                        }
                        let end = at
                            + if phase == "hit" {
                                rules.defs[item.name()].affect_ms
                            } else {
                                2000
                            };
                        let cast = game.casts.iter().find(|c| c.item == item && c.target == 2);
                        assert_eq!(
                            cast.map(|c| c.phase),
                            if now < at {
                                Some("pre")
                            } else if now < end {
                                Some(phase)
                            } else {
                                None
                            }
                        );
                    }
                    let actual: Vec<_> = actions
                        .iter()
                        .map(|a| {
                            let Action::Impact(index) = a else {
                                panic!("unexpected action")
                            };
                            let c = &game.casts[*index];
                            assert!(
                                phase_impact(c.item, c.phase)
                                    == Impact::Reverse(c.item == NewDevil)
                            );
                            c.item
                        })
                        .collect();
                    assert_eq!(actual, hits);
                    assert_eq!(game.rng, expected, "{pair:?} {phase} at {now}");
                    assert_eq!(game.cars[2].shield_until, 500);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn invisibility_deadline_overflow_preserves_the_pending_cast() -> Result<(), String> {
    let rules = test_rules(Item::TigerGhost);
    let mut game = ItemState::new(3, 0, 73);
    let mut cars = field();
    game.cars[1].slot = Some(Item::TigerGhost);
    cars[1].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    let before = game.clone();
    let last = u64::MAX - steps(1500);
    let result = game.tick(&rules, &cars, 1500, last + 1, 0, fixed_destination);
    assert!(matches!(result, Err("Item phase deadline overflow")));
    assert_eq!(game, before);
    game.tick(&rules, &cars, 1500, last, 0, fixed_destination)?;
    assert_eq!(game.cars[1].invisible_until, u64::MAX);
    Ok(())
}

#[test]
fn scan_and_invisibility_keep_separate_windows_and_team_visibility() -> Result<(), String> {
    use Item::*;
    let mut rules = test_rules(Scanning);
    for (item, affect_ms) in [(Scanning, 8000), (TigerGhost, 7000)] {
        rules.defs.insert(
            item.name().into(),
            Definition {
                use_ms: 500,
                affect_ms,
                ..Default::default()
            },
        );
    }
    for (scanner, ghost) in [(0, 1), (1, 0)] {
        let mut game = ItemState::new(3, 0, 73);
        let mut cars = field();
        cars[scanner].team = Some(1);
        cars[2].team = Some(1);
        cars[ghost].team = Some(2);
        game.cars[scanner].slot = Some(Scanning);
        game.cars[ghost].slot = Some(TigerGhost);
        game.cars[ghost].reserve[0] = Some(Shield);
        for now in [31, 530, 531, 532, 7530, 7531, 7532, 8030, 8031, 8032] {
            cars[scanner].pressed = now == 31;
            cars[ghost].pressed = now == 31;
            game.tick(
                &rules,
                &cars,
                now,
                (now / TICK_MS).into(),
                0,
                fixed_destination,
            )?;
            let view = game.presentation();
            for focus in [scanner, 2] {
                assert_eq!(view.hidden(focus, ghost), (531..7531).contains(&now));
                assert_eq!(
                    view.scanned(focus).map(|s| s[ghost].clone()),
                    (now < 8031).then(|| vec![slot_icon("shield")])
                );
            }
            assert!(!view.hidden(ghost, ghost));
            assert!(view.scanned(ghost).is_none());
        }
    }
    Ok(())
}

#[test]
fn unavailable_boosters_keep_both_slots_through_the_ready_edge() -> Result<(), String> {
    assert_eq!(slot_icon("teamBooster"), 14.);
    assert_eq!(Item::parse("teamBooster"), None);
    for item in [Item::Booster, Item::AnimalBooster] {
        let rules = test_rules(item);
        let mut car = racer(0, 0.);
        car.pressed = true;
        car.booster_ready = false;
        let mut game = ItemState::new(1, 0, 73);
        game.cars[0].insert(item, 2, 32);
        game.cars[0].insert(Item::Angel, 2, 33);
        let before = game.cars[0];
        let seed = game.rng;
        for now in [31, 32, 33] {
            assert!(game
                .tick(
                    &rules,
                    std::slice::from_ref(&car),
                    now,
                    (now / TICK_MS).into(),
                    0,
                    fixed_destination
                )?
                .is_empty());
            assert_eq!(game.cars[0].slot, before.slot);
            assert_eq!(game.cars[0].reserve, before.reserve);
            assert_eq!(game.cars[0].usable_at, before.usable_at);
            assert_eq!(game.rng, seed);
            assert!(game.events.is_empty());
        }
    }
    Ok(())
}

#[test]
fn angel_expiry_filters_each_devil_axis_before_receiver_rolls() -> Result<(), String> {
    use Item::*;
    for (item, longitudinal) in [(Devil, false), (NewDevil, true)] {
        for target in [0, 2] {
            for (kart, resistance, pet, special, phase, draws) in [
                (7, 100, Some(100), true, "escape", 1),
                (7, 0, Some(100), true, "escape", 2),
                (7, 0, Some(0), true, "special", 2),
                (0, 0, Some(0), false, "hit", 1),
                (0, 0, None, false, "hit", 0),
            ] {
                let mut rules = test_rules(item);
                rules.defs.get_mut(item.name()).unwrap().duration =
                    BTreeMap::from([("pre", 1000), ("escape", 2000), ("special", 2000)]);
                rules.defs.insert(
                    Angel.name().into(),
                    Definition {
                        use_ms: 500,
                        affect_ms: 4000,
                        ..Default::default()
                    },
                );
                rules.karts[target] = kart;
                rules
                    .bonuses
                    .entry(7)
                    .or_default()
                    .chance
                    .insert("devil".into(), resistance);
                rules.gear[target].pet_devil = pet;
                for launch in [4030, 4031, 4032] {
                    check_devil_recipient(
                        &rules,
                        item,
                        longitudinal,
                        target,
                        launch,
                        special,
                        (phase, draws),
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn check_devil_recipient(
    rules: &ItemRules,
    item: Item,
    longitudinal: bool,
    target: usize,
    launch: u32,
    special: bool,
    (phase, draws): (&str, usize),
) -> Result<(), String> {
    use Item::Angel;
    let mut game = ItemState::new(3, 0, 73);
    let mut cars = field();
    for (i, car) in cars.iter_mut().enumerate() {
        car.team = Some(if i == target { 1 } else { 2 });
    }
    game.cars[target].slot = Some(Angel);
    game.cars[1].slot = Some(item);
    cars[target].pressed = true;
    game.tick(rules, &cars, 31, 1, 0, fixed_destination)?;
    cars[target].pressed = false;
    cars[1].pressed = true;
    game.tick(
        rules,
        &cars,
        launch,
        (launch / TICK_MS).into(),
        0,
        fixed_destination,
    )?;
    cars[1].pressed = false;
    let selected = launch >= 4031;
    assert_eq!(game.angel_active(target), !selected);
    assert_eq!(
        game.casts
            .iter()
            .any(|c| c.item == item && c.target == target && c.phase == "pre"),
        selected
    );
    game.cars[target].shield_until = 500;
    game.cars[target].special_shield_until = if special { 500 } else { 0 };
    let mut expected = game.rng;
    for now in [launch + 999, launch + 1000] {
        let actions = game.tick(
            rules,
            &cars,
            now,
            (now / TICK_MS).into(),
            0,
            fixed_destination,
        )?;
        if selected && now == launch + 1000 {
            for _ in 0..draws {
                roll(&mut expected, 100);
            }
            let [e] = game.events.as_slice() else {
                panic!("expected one devil result")
            };
            let outcome = if phase == "hit" {
                Outcome::Hit
            } else {
                Outcome::Blocked
            };
            assert_eq!(
                (e.owner, e.target, e.item, e.outcome),
                (1, target as u8, item, outcome)
            );
            let c = game
                .casts
                .iter()
                .find(|c| c.item == item && c.target == target)
                .unwrap();
            assert_eq!((c.phase, Some(c.id)), (phase, e.cast));
            if phase == "hit" {
                let [Action::Impact(index)] = actions.as_slice() else {
                    panic!("expected reversal")
                };
                let hit = &game.casts[*index];
                assert_eq!((hit.item, hit.target), (item, target));
                assert!(phase_impact(hit.item, hit.phase) == Impact::Reverse(longitudinal));
            } else {
                assert!(actions.is_empty());
            }
        } else {
            assert!(actions.is_empty() && game.events.is_empty());
        }
        assert_eq!(game.rng, expected, "{item:?} {phase} at {now}");
        assert_eq!(game.cars[target].shield_until, 500);
    }

    Ok(())
}
