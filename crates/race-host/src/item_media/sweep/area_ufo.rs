use super::*;

pub(super) fn area_ufo_uses_the_rank_pool_and_the_recipients_bonus() -> Result<(), String> {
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

pub(super) fn p3563_ordinary_and_area_emp() -> Result<(), String> {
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

#[test]
fn ufo_impact_selects_one_victim_sound_before_the_headband_transition() -> Result<(), String> {
    for (band, bonus) in [(0, 0), (100, 0), (0, 100), (100, 100)] {
        let mut rules = test_rules(Item::Ufo);
        let def = rules.defs.get_mut("ufo").unwrap();
        def.affect_ms = 3000;
        def.duration.extend([("bonus", 3000), ("headband", 1500)]);
        rules.gear[0].headband = band;
        rules.gear[0].lucci_ufo = bonus;
        let mut state = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[2] = racer(2, 10.);
        state.cars[1].slot = Some(Item::Ufo);
        cars[1].pressed = true;
        state.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        let mut media = ItemMedia::default();
        for phase in ["hit", "bonus", "headband"] {
            media
                .sounds
                .insert(format!("ufo-{phase}:target"), format!("{phase}.ogg"));
        }
        media.accept_view(state.presentation(), 1504);
        let mut expected = vec![];
        if bonus != 0 {
            expected.push("ufo-bonus:target");
        }
        expected.push(if band == 0 {
            "ufo-hit:target"
        } else {
            "ufo-headband:target"
        });
        assert_eq!(media.cues, expected, "band={band}, bonus={bonus}");
        media.cues.clear();
        media.accept_view(state.presentation(), 1520);
        assert!(media.cues.is_empty());
        state.tick(&rules, &cars, 3216, 201, 0, fixed_destination)?;
        if band != 0 {
            assert_eq!(state.casts[0].phase, "headband");
        }
        media.accept_view(state.presentation(), 3216);
        assert!(media.cues.is_empty());
    }
    Ok(())
}
