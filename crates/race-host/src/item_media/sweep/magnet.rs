use super::*;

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
