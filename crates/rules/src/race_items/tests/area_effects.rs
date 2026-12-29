use super::*;

#[test]
fn unrepresentable_phase_deadline_does_not_publish_state() {
    let mut state = ItemState::new(3, 0, 42);
    let mut cast = Cast {
        id: 1,
        warned: false,
        headband_pending: false,
        launched: true,
        impact_anchor: None,
        contacts: 0,
        siren_guarded: 0,
        phase: "old",
        flight: None,
        owner: 0,
        item: Item::Thunderbolt,
        start: 0,
        from: [0.0; 3],
        owner_trigger_at: None,
        mine_up: None,
        mine_launch: None,
        banana_pose: None,
        cloud: None,
        target: 1,
        impact: 7,
        end: 99,
        hit: false,
    };
    let previous_events = state.history.events.len();

    assert!(!state.phase_at(&mut cast, "pre", 1504, u32::MAX));

    assert_eq!((cast.phase, cast.impact, cast.end), ("old", 7, 99));
    assert_eq!(state.history.events.len(), previous_events);
}

#[test]
fn area_ufo_radius_matches_classic_vectors() {
    #[derive(serde::Deserialize)]
    struct UfoRadiusVector {
        id: String,
        center: [f64; 3],
        point: [f64; 3],
        radius: f64,
        inside: bool,
    }

    for vector in crate::item_vectors::group::<UfoRadiusVector>("ufoRadius") {
        assert_eq!(
            !area_ufo::area_ufo_outside(vector.center, vector.point, vector.radius),
            vector.inside,
            "{}",
            vector.id,
        );
    }
}

#[test]
fn cloud_screen_is_a_local_segment_event_independent_of_set() -> Result<(), String> {
    for (profile, item) in [Item::Cloud2, Item::DarkCloud2, Item::RainbowCloud2]
        .into_iter()
        .enumerate()
    {
        let mut rules = test_rules(item);
        let def = rules.defs.get_mut(item.name()).unwrap();
        def.use_ms = 666;
        def.duration.insert("set", 10000);
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[0].team = Some(1);
        cars[1].team = Some(1);
        cars[2].team = Some(2);
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        cars[2].pos[0] = 20.;
        game.tick(&rules, &cars, 672, 42, 0, fixed_destination)?;
        let center = game.casts[0].from;
        cars[0].pos[2] = center[2] - 1.;
        cars[2].pos[2] = center[2] - 1.;
        game.tick(&rules, &cars, 688, 43, 0, fixed_destination)?;
        let view = game.presentation();
        assert_eq!(view.cloud_screen(0), Some((profile, 688)));
        assert_eq!(view.cloud_screen(1), None);
        // Both triangles include the outer edge.
        assert_eq!(view.cloud_screen(2), Some((profile, 688)));
        assert_eq!(view.active[0].until, 10666);
        for now in [2672, 2688] {
            game.tick(
                &rules,
                &cars,
                now,
                u64::from(now / 16),
                0,
                fixed_destination,
            )?;
            assert_eq!(game.presentation().cloud_screen(0).is_some(), now < 2688);
            assert_eq!(game.casts[0].phase, "set");
        }
    }
    Ok(())
}

#[test]
fn talisman_escape_releases_the_lock_before_motion_and_skips_post() -> Result<(), String> {
    let mut rules = test_rules(Item::Talisman);
    let def = rules.defs.get_mut("talisman").unwrap();
    def.affect_ms = 4000;
    def.duration.extend([("escape", 500), ("post", 500)]);
    let mut game = ItemState::new(3, 0, 42);
    let mut cars = field();
    cars[1].pressed = true;
    game.cars[1].slot = Some(Item::Talisman);
    game.cars[2].slot = Some(Item::Shield);
    let tick = |game: &mut ItemState, cars: &[Racer], now: u32| {
        game.tick(&rules, cars, now, u64::from(now / 16), 0, fixed_destination)
    };
    tick(&mut game, &cars, 0)?;
    cars[1].pressed = false;
    tick(&mut game, &cars, 1504)?;
    let mut timeout = game.clone();
    let keys = game.presentation().talismans[2].unwrap().keys;
    for (i, key) in keys.into_iter().enumerate() {
        let now = 1520 + i as u32 * 128;
        game.talisman_press(2, key.into(), now);
        tick(&mut game, &cars, now)?;
    }
    tick(&mut game, &cars, 2128)?;
    assert_eq!(game.casts[0].phase, "hit");
    assert!(matches!(
        tick(&mut game, &cars, 2144)?.as_slice(),
        [Action::Impact(0)]
    ));
    assert_eq!(game.presentation().talismans[2], None);
    assert_eq!((game.casts[0].phase, game.casts[0].end), ("escape", 2644));
    assert!(game.cars[2].slot_locks.empty());
    assert!(game.presentation().slots[2].1[0]);
    let lock = game.presentation().slot_locks[2].unwrap();
    assert_eq!((lock.art, lock.opacity), (LockArt::Talisman, 0));
    tick(&mut game, &cars, 2394)?;
    assert_eq!(game.presentation().slot_locks[2].unwrap().opacity, 255);
    assert!(game.presentation().slots[2].1[0]);
    tick(&mut game, &cars, 2644)?;
    assert!(game.casts.is_empty() && !game.presentation().slots[2].1[0]);
    assert_eq!(game.presentation().slot_locks[2], None);
    timeout.cars[2].slot = Some(Item::Angel);
    tick(&mut timeout, &cars, 5504)?;
    let view = timeout.presentation();
    assert_eq!(view.slot_locks[2].unwrap().covered, [false, true, true]);
    assert!(!view.slots[2].1[0]);
    assert!(timeout.cars[2].slot_locks.blocks(Item::Shield));
    assert_eq!(timeout.casts[0].phase, "post");
    tick(&mut timeout, &cars, 6016)?;
    assert!(timeout.casts.is_empty() && !timeout.presentation().slots[2].1[0]);
    Ok(())
}

#[test]
fn goggles_only_shorten_the_wearers_ordinary_cloud_screen() -> Result<(), String> {
    use ItemMode::*;
    for (item, mode, scale, ms) in [
        (Item::Cloud2, Ordinary, 0.35, 1400),
        (Item::Cloud2, CrossoverIndi, 0.7, 1400),
        (Item::Cloud2, CrossoverIndi, 0.35, 700),
        (Item::DarkCloud2, CrossoverIndi, 0.35, 2000),
        (Item::RainbowCloud2, Ordinary, 0.35, 2000),
    ] {
        let mut rules = test_rules(item);
        rules.mode = mode;
        rules.gear[0].goggles = Some(Goggles {
            trans: 0.85,
            cloud_time: scale,
        });
        let mut game = ItemState::new(3, 0, 42);
        let mut cars = field();
        cars[1].pressed = true;
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        for i in [0, 2] {
            cars[i].pos[2] = -3.;
        }
        game.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?;
        let view = game.presentation();
        let mut remote: ItemView =
            serde_json::from_slice(&serde_json::to_vec(&view).unwrap()).unwrap();
        assert_eq!(remote, view);
        assert!(remote.validate(3, 96, 0));
        let mut invalid = remote.clone();
        invalid
            .cues
            .iter_mut()
            .find(|c| c.phase == "cloudScreen")
            .unwrap()
            .cloud_ms = Some(2001);
        assert!(!invalid.validate(3, 96, 0));
        remote.now = 1520 + ms - 1;
        assert!(remote.cloud_screen(0).is_some());
        remote.now += 1;
        assert_eq!(remote.cloud_screen(0), None);
        assert_eq!(remote.cloud_screen(2).is_some(), ms < 2000);
        // A second crossing at equality is still suppressed. One tick later
        // the same curtain can be crossed again by the same driver.
        cars[0].pos[2] = 1.;
        game.tick(
            &rules,
            &cars,
            remote.now,
            u64::from(remote.now / 16),
            0,
            fixed_destination,
        )?;
        assert_eq!(game.presentation().cloud_screen(0), None);
        cars[0].pos[2] = -3.;
        game.tick(
            &rules,
            &cars,
            remote.now + 16,
            u64::from(remote.now / 16) + 1,
            0,
            fixed_destination,
        )?;
        assert_eq!(
            game.presentation().cloud_screen(0).unwrap().1,
            remote.now + 16
        );
        assert_eq!(game.casts[0].end, 31500);
    }
    Ok(())
}

#[test]
fn emp_reaches_the_owner_and_active_teammates_only() -> Result<(), String> {
    let mut rules = test_rules(Item::Emp);
    rules.defs.get_mut("emp").unwrap().use_ms = 500;
    rules.defs.extend(test_rules(Item::Ufo).defs);
    rules.defs.get_mut("ufo").unwrap().use_ms = 100;
    for (owner, active, launched) in [
        (0, true, true),
        (2, true, true),
        (0, false, true),
        (0, true, false),
    ] {
        let mut cars = field();
        for (car, team) in cars.iter_mut().zip([1, 2, 1]) {
            car.team = Some(team);
        }
        let mut game = ItemState::new(3, 0, 42);
        if launched {
            game.cars[1].slot = Some(Item::Ufo);
            cars[1].pressed = true;
            game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
            cars[1].pressed = false;
        }
        cars[2].active = active;
        cars[owner].pressed = true;
        game.cars[owner].slot = Some(Item::Emp);
        let actions = game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
        let cleared = active && launched;
        let uses: Vec<_> = game
            .events
            .iter()
            .filter(|e| e.item == Item::Emp && e.outcome == Outcome::Cast)
            .map(|e| (e.owner, e.target))
            .collect();
        assert_eq!(uses, [(owner as u8, owner as u8)]);
        assert_eq!(actions.len(), usize::from(cleared));
        assert_eq!(
            game.casts.iter().any(|c| c.item == Item::Ufo),
            launched && !active
        );
        let phases: Vec<_> = game
            .casts
            .iter()
            .filter(|c| c.item == Item::Emp)
            .map(|c| (c.phase, c.target, c.impact, c.end))
            .collect();
        let mut expected = vec![("use", owner, 16, 516)];
        if cleared {
            expected.push(("hit", 2, 16, 1516));
        }
        assert_eq!(phases, expected);
        if active {
            cars[owner].pressed = false;
            game.cars[1].slot = Some(Item::Ufo);
            cars[1].pressed = true;
            game.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
            cars[1].pressed = false;
            game.tick(&rules, &cars, 144, 9, 0, fixed_destination)?;
            assert!(game
                .events
                .iter()
                .any(|e| e.item == Item::Ufo && e.target == 2 && e.outcome == Outcome::Hit));
        }
    }
    Ok(())
}

#[test]
fn team_blast_can_hit_caster_and_teammate() -> Result<(), String> {
    for item in [Item::WaterBomb, Item::TimeBomb] {
        let rules = test_rules(item);
        let mut cars = [racer(0, 20.), racer(1, 20.5), racer(2, 21.)];
        for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
            car.team = Some(team);
        }
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(
            game.events
                .iter()
                .filter(|event| event.item == item && event.outcome == Outcome::Hit)
                .map(|event| event.target)
                .collect::<Vec<_>>(),
            [0, 1, 2],
            "{item:?}"
        );
    }
    Ok(())
}

#[test]
fn team_area_ufo_can_slow_a_teammate_near_the_enemy_target() -> Result<(), String> {
    let item = Item::AreaUfo;
    let mut rules = test_rules(item);
    rules
        .defs
        .get_mut(item.name())
        .unwrap()
        .duration
        .insert("area", 1000);
    let mut cars = [racer(0, 0.), racer(1, 21.), racer(2, 22.)];
    for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
        car.team = Some(team);
    }
    let mut game = ItemState::new(3, 0, 42);
    game.cars[0].slot = Some(item);
    cars[0].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(game.casts[0].target, 2);
    cars[0].pressed = false;
    game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert!(game
        .casts
        .iter()
        .any(|c| c.target == 1 && c.phase == "area"));
    assert!(game.casts.iter().any(|c| c.target == 2 && c.phase == "hit"));
    assert!(!game.casts.iter().any(|c| c.target == 0));
    Ok(())
}

#[test]
fn area_ufo_miss_and_secondary_emp_are_local_to_the_recipient() -> Result<(), String> {
    let item = Item::AreaUfo;
    let mut rules = test_rules(item);
    rules.defs.extend(test_rules(Item::Emp).defs);
    rules
        .defs
        .get_mut(item.name())
        .unwrap()
        .duration
        .insert("area", 1000);
    let mut cars = field();
    let mut state = ItemState::new(3, 0, 42);
    state.cars[2].slot = Some(item);
    cars[2].pressed = true;
    state.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    assert_eq!(state.cars[2].slot, None);
    assert_eq!(state.events[0].outcome, Outcome::Miss);
    assert!(state.casts.is_empty());
    cars[2].pressed = false;
    cars[1].pressed = true;
    state.cars[1].slot = Some(item);
    state.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
    cars[1].pressed = false;
    cars[0].pressed = true;
    state.cars[0].slot = Some(Item::Emp);
    state.tick(&rules, &cars, 32, 2, 0, fixed_destination)?;
    cars[0].pressed = false;
    state.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?;
    let child = |s: &ItemState| {
        s.presentation()
            .active
            .iter()
            .any(|c| c.item == item && c.target == 0)
    };
    assert!(child(&state));
    for reverse in [false, true] {
        let mut replay = state.clone();
        if reverse {
            replay.casts.reverse();
        }
        replay.tick(&rules, &cars, 1536, 96, 0, fixed_destination)?;
        assert!(child(&replay));
        assert!(!replay.events.iter().any(|e| e.item == item));
        let after_emp = replay.rng;
        replay.tick(&rules, &cars, 1552, 97, 0, fixed_destination)?;
        assert!(child(&replay));
        assert_eq!(replay.rng, after_emp);
    }
    Ok(())
}

#[test]
fn area_ufo_tracks_the_leader_and_refreshes_one_child_per_kart() -> Result<(), String> {
    let item = Item::AreaUfo;
    let mut rules = test_rules(item);
    rules.defs.extend(test_rules(Item::Emp).defs);
    let def = rules.defs.get_mut(item.name()).unwrap();
    def.affect_ms = 3000;
    def.radius = 10.;
    def.blast = 10.;
    def.duration
        .extend([("area", 1000), ("bonus", 3000), ("post", 500)]);
    for (team, bonus) in [(false, 0), (true, 100)] {
        let mut cars = field();
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(1);
            cars[2].team = Some(2);
        }
        let mut game = ItemState::new(3, 0, 42);
        rules.gear[2].lucci_ufo = bonus;
        for i in 0..2 {
            cars[i].pressed = true;
            game.cars[i].slot = Some(item);
            game.cars[i].shield_until = 500;
            rules.gear[i].lucci_ufo = 100;
        }
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        cars[1].pressed = false;
        cars[0].pos = [6., 8., 22.];
        cars[1].pos = [6., 8.01, 22.];
        game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
        assert_eq!(game.awards, if team { 2 } else { 0 });
        let children = |s: &ItemState| {
            s.casts
                .iter()
                .filter(|c| c.phase == "area")
                .map(|c| (c.target, c.end))
                .collect::<Vec<_>>()
        };
        assert_eq!(children(&game), [(0, 2504)]);
        assert_eq!(game.cars[0].shield_until, 500);
        let rng = game.rng;
        let mut replay = game.clone();
        for s in [&mut game, &mut replay] {
            cars[2].pos = [0., 0., 22.];
            cars[1].pos = [0., 0., 22.];
            cars[1].active = false;
            assert_eq!(
                s.tick(&rules, &cars, 1520, 95, 0, fixed_destination)?.len(),
                1
            );
            assert!(s.events.is_empty());
            assert_eq!(children(s), [(0, 2520)]);
            cars[1].active = true;
            cars[2].pos = [0., 0., 32.];
            s.tick(&rules, &cars, 1536, 96, 0, fixed_destination)?;
            assert_eq!(children(s), [(0, 2520), (1, 2536)]);
            assert_eq!(s.rng, rng);
            cars[2].pos = [0., 0., 80.];
            s.tick(&rules, &cars, 2528, 158, 0, fixed_destination)?;
            assert_eq!(children(s), [(1, 2536)]);
            s.tick(&rules, &cars, 2544, 159, 0, fixed_destination)?;
            assert!(children(s).is_empty());
        }
        assert_eq!(game, replay);
        cars[0].pos = cars[2].pos;
        game.tick(&rules, &cars, 2560, 160, 0, fixed_destination)?;
        assert_eq!(children(&game), [(0, 3560)]);
        game.cars[2].slot = Some(Item::Emp);
        cars[2].pressed = true;
        game.tick(&rules, &cars, 2576, 161, 0, fixed_destination)?;
        cars[2].pressed = false;
        game.tick(&rules, &cars, 3504, 219, 0, fixed_destination)?;
        game.tick(&rules, &cars, 4080, 255, 0, fixed_destination)?;
        assert!(game
            .presentation()
            .active
            .iter()
            .any(|c| c.item == item && c.target == 2));
        assert_eq!(children(&game), [(0, 5080)]);
        game.tick(&rules, &cars, 4512, 282, 0, fixed_destination)?;
        assert_eq!(children(&game), [(0, 5080)]);
        game.tick(&rules, &cars, 5088, 318, 0, fixed_destination)?;
        assert!(!game.casts.iter().any(|c| c.item == item));
    }
    Ok(())
}

#[test]
fn overlapping_ufos_switch_each_cast_to_headband_once() -> Result<(), String> {
    let mut rules = test_rules(Item::Ufo);
    let def = rules.defs.get_mut("ufo").unwrap();
    def.affect_ms = 3000;
    def.duration = BTreeMap::from([("bonus", 3000), ("headband", 1500), ("post", 500)]);
    let mut cars = field();
    rules.gear[2].headband = 100;
    rules.gear[2].lucci_ufo = 100;
    let mut state = ItemState::new(3, 0, 17);
    for (owner, step) in [(0, 0), (1, 25)] {
        state.cars[owner].slot = Some(Item::Ufo);
        cars[owner].pressed = true;
        state.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
        cars[owner].pressed = false;
    }
    for step in [94, 119] {
        state.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
        assert_eq!(state.events.len(), 1);
        assert_eq!(state.events[0].target, 2);
    }
    let mut replay = state.clone();
    for run in [&mut state, &mut replay] {
        for (step, phases) in [
            (200, vec![(0, "bonus"), (1, "bonus")]),
            (201, vec![(0, "headband"), (1, "bonus")]),
            (226, vec![(0, "headband"), (1, "headband")]),
            (295, vec![(1, "headband")]),
            (320, vec![]),
        ] {
            let actions = run.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
            assert!(actions.is_empty() && run.events.is_empty());
            assert_eq!(
                run.casts
                    .iter()
                    .map(|c| (c.owner, c.phase))
                    .collect::<Vec<_>>(),
                phases
            );
            assert_eq!(run.awards, 2);
        }
    }
    assert_eq!(state, replay);
    Ok(())
}

#[test]
fn race_blast_windows_compare_classic_contacts() -> Result<(), String> {
    use crate::item_vectors::{group, RULES};
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Blast {
        id: String,
        item: u8,
        cast_at: u32,
        position: Point,
        due: Option<u32>,
        until: Option<u32>,
        steps: Vec<Sample>,
    }
    #[derive(Deserialize)]
    struct Sample {
        at: u32,
        local: Point,
        enemy: Point,
        hits: Vec<String>,
        shots: usize,
    }

    let rules: serde_json::Value = serde_json::from_str(RULES).unwrap();
    let mut checked = 0;
    for case in group::<Blast>("blastWindows") {
        let item = match case.item {
            9 => Item::WaterBomb,
            13 => Item::TimeBomb,
            20 => Item::CokeBomb,
            21 => Item::TimeCokeBomb,
            27 => Item::InfectedBomb,
            28 => Item::TimeInfectedBomb,
            34 => Item::SnowBomb,
            35 => Item::TimeSnowBomb,
            37 => Item::WaterMine,
            44 => Item::PumpkinBomb,
            19 | 22 | 29 => continue, // Rolling projectiles only exist in the old service.
            other => panic!("unknown blast {other}"),
        };
        let mut bank = test_rules(item);
        let d = bank.defs.get_mut(item.name()).unwrap();
        let stages = rules["definitions"][case.item.to_string()]["states"]
            .as_array()
            .unwrap();
        let stage = |name: &str| stages.iter().find(|row| row["name"] == name).unwrap();
        let life = |name: &str| stage(name)["life"].as_u64().unwrap() as u32;
        d.use_ms = case.due.map_or_else(|| life("Use"), |at| at - case.cast_at);
        d.radius = stage("Set")["size"].as_f64().unwrap();
        let set_ms = case
            .until
            .map_or_else(|| life("Set"), |until| until - case.due.unwrap());
        d.duration.insert("set", set_ms);
        let expires = case.cast_at + d.use_ms + set_ms;
        if item == Item::WaterMine {
            d.blast = stage("Explode")["size"].as_f64().unwrap();
            d.duration.insert("explode", life("Explode"));
        }

        let mut cars = [racer(0, 0.), racer(1, 0.)];
        let mut game = ItemState::new(2, 0, 42);
        game.cars[0].slot = Some(item);
        cars[0].pressed = true;
        let mut course = FixedSite(case.position);
        let start = case.cast_at;
        game.tick_on_course(&bank, &cars, start, steps(start), 0, &mut course)?;
        cars[0].pressed = false;
        for sample in case.steps {
            cars[0].pos = sample.local;
            cars[1].pos = sample.enemy;
            let at = sample.at;
            game.tick_on_course(&bank, &cars, at, steps(at), 0, &mut course)?;
            let hits: Vec<_> = game
                .events
                .iter()
                .filter(|e| e.outcome == Outcome::Hit)
                .map(|e| ["local", "enemy"][usize::from(e.target)])
                .collect();
            // Race blasts remain after the first contact. The service retired
            // this one at 1050, before the caster entered the blast at 1100.
            if case.id == "route-bomb-consumes-the-first-blast" && at == 1100 {
                assert!(sample.hits.is_empty());
                assert_eq!(hits, ["local"]);
            } else {
                assert_eq!(hits, sample.hits, "{} at {at}", case.id);
            }
            let live = game
                .casts
                .iter()
                .filter(|c| !c.hit || matches!(c.phase, "set" | "explode"))
                .count();
            let expected = if item.bomb() {
                usize::from(at < expires)
            } else {
                sample.shots
            };
            assert_eq!(live, expected, "{} at {at}", case.id);
        }
        checked += 1;
    }
    assert_eq!(checked, 12);
    Ok(())
}

#[test]
fn area_ufo_compares_classic_refresh_and_expiry() -> Result<(), String> {
    use crate::item_vectors::{group, AreaContact};
    for case in group::<AreaContact>("areaContact") {
        let mut bank = test_rules(Item::AreaUfo);
        let d = bank.defs.get_mut("areaUfo").unwrap();
        d.use_ms = 1000;
        d.affect_ms = case.source_until - d.use_ms;
        d.duration.insert("area", 1000);
        d.radius = 10.;
        let mut cars = field();
        cars[0].pos = [100., 0., 0.];
        cars[2].pos = [0.; 3]; // Leader and center.
        cars[0].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].slot = Some(Item::AreaUfo);
        game.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
        cars[0].pressed = false;
        let mut entered = false;
        for step in case.steps {
            let at = step.at;
            cars[1].pos = step.position;
            cars[1].active = step.active;
            game.tick(&bank, &cars, at, steps(at), 0, fixed_destination)?;
            let parents = game.casts.iter().filter(|c| c.phase == "hit").count();
            assert_eq!(parents, step.parents, "{} at {at}", case.id);
            let mut children = game.casts.iter().filter(|c| c.phase == "area");
            let until = children.next().map_or(0, |child| {
                assert_eq!(child.target, 1);
                child.end
            });
            assert!(children.next().is_none());
            // At 1099 the service is still inside its 100 ms throttle.
            let expected = if case.id == "area-refresh-and-parent-expiry" && at == 1099 {
                assert_eq!(step.child_until, 2000);
                2099
            } else {
                step.child_until
            };
            assert_eq!(until, expected, "{} at {at}", case.id);
            let new_hit = game
                .events
                .iter()
                .any(|event| event.target == 1 && event.outcome == Outcome::Hit);
            assert_eq!(new_hit, !entered && step.hit, "{} at {at}", case.id);
            entered = until != 0;
        }
    }
    Ok(())
}

#[test]
fn thunderbolt_includes_hidden_opponents_in_race_order() -> Result<(), String> {
    for grid in [false, true] {
        for (distance, team, active, expected) in [
            (-10., Some(2), true, vec![0]),
            (22., Some(2), true, vec![2, 0]),
            (22., Some(1), true, vec![0]),
            (22., Some(2), false, vec![0]),
        ] {
            let mut rules = test_rules(Item::Thunderbolt);
            rules.defs.extend(test_rules(Item::TigerGhost).defs);
            let ghost = rules.defs.get_mut("tigerGhost").unwrap();
            ghost.use_ms = 16;
            ghost.affect_ms = 5000;
            rules
                .defs
                .get_mut("thunderbolt")
                .unwrap()
                .duration
                .extend([("warn", 160), ("pre", 160)]);
            let mut cars = field();
            cars[2] = racer(2, distance);
            cars[2].active = active;
            if grid {
                cars[0].team = Some(2);
                cars[1].team = Some(1);
                cars[2].team = team;
            } else if team == Some(1) {
                continue;
            }
            let mut game = ItemState::new(3, 0, 42);
            game.cars[0].slot = Some(Item::TigerGhost);
            game.cars[1].slot = Some(Item::Thunderbolt);
            let mut hits = vec![];
            for step in 0..=120 {
                cars[0].pressed = step == 0;
                cars[1].pressed = step == 2;
                let now = step as u32 * 16;
                if grid {
                    game.tick_on_course(&rules, &cars, now, step, 0, &mut NoCourse)?;
                } else {
                    game.tick(&rules, &cars, now, step, 0, fixed_destination)?;
                }
                let targets = |outcome| {
                    game.events
                        .iter()
                        .filter(|e| e.item == Item::Thunderbolt && e.outcome == outcome)
                        .map(|e| e.target)
                        .collect::<Vec<_>>()
                };
                if step == 2 {
                    assert!(game.presentation().hidden(1, 0));
                    assert_eq!(targets(Outcome::Cast), expected);
                    assert_eq!(game.cars[1].slot, None);
                }
                hits.extend(targets(Outcome::Hit));
            }
            assert_eq!(hits, expected);
        }
    }
    Ok(())
}

#[test]
fn thunderbolt_without_an_opponent_ahead_spends_only_the_front_slot() -> Result<(), String> {
    let rules = test_rules(Item::Thunderbolt);
    for reserve in [false, true] {
        let mut cars = field();
        let mut game = ItemState::new(3, 0, 42);
        game.cars[2].slot = Some(Item::Thunderbolt);
        if reserve {
            assert!(game.cars[2].insert(Item::Shield, 2, 500));
        }
        cars[2].pressed = true;
        game.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
        assert!(game.casts.is_empty());
        assert_eq!(game.cars[2].count(), usize::from(reserve));
        assert_eq!(game.cars[2].slot, reserve.then_some(Item::Shield));
        assert_eq!(game.cars[2].front_ready(499), !reserve);
        assert!(game.cars[2].front_ready(500));
        assert_eq!(game.events.len(), 1);
        assert_eq!(game.events[0].outcome, Outcome::Miss);
    }
    Ok(())
}

#[test]
fn team_lightning_checks_angel_at_dispatch_and_again_at_impact() -> Result<(), String> {
    for (angel_step, angel_ms, warned, hit) in [
        (0, 16, true, true),
        (0, 32, false, false),
        (1, 32, false, false),
        (2, 16, true, true),
        (2, 128, true, false),
    ] {
        let mut rules = test_rules(Item::Thunderbolt);
        rules.defs.extend(test_rules(Item::Angel).defs);
        rules.defs.get_mut("angel").unwrap().affect_ms = angel_ms;
        let lightning = rules.defs.get_mut("thunderbolt").unwrap();
        lightning.use_ms = 32;
        lightning.duration.extend([("warn", 16), ("pre", 16)]);
        let mut cars = field();
        cars[0].team = Some(2);
        cars[1].team = Some(1);
        cars[2].team = Some(1);
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(Item::Thunderbolt);
        game.cars[0].slot = Some(Item::Angel);
        for step in 0..=3 {
            cars[0].pressed = step == angel_step;
            cars[1].pressed = step == 1;
            game.tick_on_course(&rules, &cars, step as u32 * 16, step, 0, &mut NoCourse)?;
            let event = |outcome| {
                game.events
                    .iter()
                    .any(|e| e.item == Item::Thunderbolt && e.outcome == outcome && e.target == 0)
            };
            match step {
                1 => {
                    assert!(event(Outcome::Cast));
                    assert_eq!(
                        game.casts
                            .iter()
                            .any(|c| c.item == Item::Thunderbolt && c.phase == "warn"),
                        warned
                    );
                }
                3 => {
                    assert_eq!(event(Outcome::Hit), hit);
                    assert_eq!(event(Outcome::Blocked), warned && !hit);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[test]
fn thunderbolt_orders_tied_grid_progress_by_vehicle_id() -> Result<(), String> {
    let rules = test_rules(Item::Thunderbolt);
    let mut cars = field();
    // Signed zero still means equal progress.
    for (car, distance) in cars.iter_mut().zip([-0., 0., 0.]) {
        car.distance = distance;
    }
    cars[1].pressed = true;
    for (ids, expected) in [([40, 30, 20], vec![0]), ([30, 20, 40], vec![2, 0])] {
        let mut game = ItemState::for_grid(ids, 0, 42);
        game.cars[1].slot = Some(Item::Thunderbolt);
        game.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
        assert_eq!(
            game.events
                .iter()
                .filter(|e| e.outcome == Outcome::Cast)
                .map(|e| e.target)
                .collect::<Vec<_>>(),
            expected
        );
    }
    Ok(())
}

#[test]
fn lightning_checks_a_late_shield_after_crossing_both_warning_deadlines() -> Result<(), String> {
    let mut rules = test_rules(Item::Thunderbolt);
    rules.defs.extend(test_rules(Item::Shield).defs);
    let d = rules.defs.get_mut("thunderbolt").unwrap();
    d.use_ms = 500;
    d.duration
        .extend([("warn", 1000), ("pre", 600), ("special", 1000)]);
    let mut game = ItemState::new(3, 0, 42);
    let mut cars = field();
    game.cars[1].slot = Some(Item::Thunderbolt);
    game.cars[0].slot = Some(Item::Shield);
    cars[1].pressed = true;
    game.tick_on_course(&rules, &cars, 16, 1, 0, &mut NoCourse)?;
    cars[1].pressed = false;
    cars[0].pressed = true;
    game.tick_on_course(&rules, &cars, 1616, 101, 0, &mut NoCourse)?;
    let phases = game
        .casts
        .iter()
        .filter(|c| c.item == Item::Thunderbolt)
        .map(|c| (c.target, c.phase, c.impact, c.end))
        .collect::<Vec<_>>();
    assert_eq!(phases, [(2, "hit", 1616, 3116), (0, "special", 1616, 2616)]);
    assert_eq!(game.cars[0].shield_until, 0);
    Ok(())
}

#[test]
fn emp_does_not_cancel_a_headband_when_a_second_ufo_is_still_flying() -> Result<(), String> {
    let mut rules = test_rules(Item::Ufo);
    rules.defs.extend(test_rules(Item::Emp).defs);
    rules
        .defs
        .get_mut("ufo")
        .unwrap()
        .duration
        .insert("headband", 1500);
    rules.gear[2].headband = 100;
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    for (step, input) in [
        (0, Some((0, Item::Ufo))),
        (94, None),
        (190, Some((1, Item::Ufo))),
        (201, Some((2, Item::Emp))),
    ] {
        if let Some((seat, item)) = input {
            game.cars[seat].slot = Some(item);
            cars[seat].pressed = true;
        }
        game.tick(&rules, &cars, step * 16, step.into(), 0, fixed_destination)?;
        for car in &mut cars {
            car.pressed = false;
        }
    }
    assert!(game
        .casts
        .iter()
        .any(|c| c.item == Item::Ufo && c.owner == 0 && c.phase == "headband"));
    assert!(!game
        .casts
        .iter()
        .any(|c| c.item == Item::Ufo && c.owner == 1));
    assert!(game
        .casts
        .iter()
        .any(|c| c.item == Item::Emp && c.phase == "hit"));
    Ok(())
}

const BOMBS: [Item; 10] = [
    Item::WaterBomb,
    Item::CokeBomb,
    Item::InfectedBomb,
    Item::SnowBomb,
    Item::PrisonBomb,
    Item::PumpkinBomb,
    Item::TimeBomb,
    Item::TimeCokeBomb,
    Item::TimeInfectedBomb,
    Item::TimeSnowBomb,
];

#[test]
fn bomb_set_window_starts_at_fuse_end_even_between_updates() -> Result<(), String> {
    for item in BOMBS {
        let mut rules = test_rules(item);
        let def = rules.defs.get_mut(item.name()).unwrap();
        let fuse = if item.timer() { 3000 } else { 1000 };
        def.use_ms = fuse;
        def.duration.insert("set", 1000);
        let mut cars = [racer(0, 0.), racer(1, 50.)];
        let mut game = ItemState::new(2, 0, 42);
        game.cars[0].slot = Some(item);
        assert!(game.cars[0].insert(Item::Shield, 2, 500));
        cars[0].pressed = true;
        game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
        assert_eq!(game.cars[0].slot, Some(Item::Shield));
        assert_eq!(game.cars[0].usable_at, [500, 0, 0]);
        cars[0].pressed = false;
        let due = 16 + fuse;
        cars[0].pos = [0., 0., 10.];
        game.tick(&rules, &cars, due + 8, steps(due + 8), 0, fixed_destination)?;
        let blast = game.casts.iter().find(|c| c.phase == "set").unwrap();
        assert_eq!((blast.impact, blast.end), (due, due + 1000), "{item:?}");
        let center = [0., 0., if item.timer() { 10. } else { 20. }];
        assert_eq!(blast.from, center);
        cars[1].pos = center;
        game.tick(
            &rules,
            &cars,
            due + 1000,
            steps(due + 1000),
            0,
            fixed_destination,
        )?;
        assert!(!game.events.iter().any(|e| e.outcome == Outcome::Hit));
        assert!(!game.casts.iter().any(|c| c.phase == "set"));
    }
    Ok(())
}

#[test]
fn bomb_radius_includes_the_rounded_three_dimensional_boundary() -> Result<(), String> {
    for item in BOMBS {
        let mut rules = test_rules(item);
        let radius = if item.timer() { 15. } else { 10. };
        rules.defs.get_mut(item.name()).unwrap().radius = radius;
        let mut cars = [racer(0, 20.), racer(1, 20.), racer(2, 20.)];
        cars[0].pressed = true;
        cars[1].pos = [radius, 0.001, 20.];
        cars[2].pos = [radius, 0.01, 20.];
        let mut game = ItemState::new(3, 0, 42);
        game.cars[0].slot = Some(item);
        game.tick(&rules, &cars, 16, 1, 0, fixed_destination)?;
        cars[0].pressed = false;
        game.tick(&rules, &cars, 1516, 95, 0, fixed_destination)?;
        let hit = |slot| {
            game.events
                .iter()
                .any(|e| e.outcome == Outcome::Hit && e.target == slot)
        };
        assert!(hit(1), "{item:?}");
        assert!(!hit(2), "{item:?}");
    }
    Ok(())
}

#[test]
fn bomb_escape_requires_positive_duration() {
    for item in [Item::WaterBomb, Item::PrisonBomb] {
        let mut d = Definition {
            use_ms: 1000,
            affect_ms: 2000,
            radius: 10.,
            duration: BTreeMap::from([("use", 1000), ("set", 1000), ("hit", 2000)]),
            ..Default::default()
        };
        assert!(d.validate(item).unwrap_err().contains("escape"));
        d.duration.insert("escape", 0);
        assert!(d.validate(item).unwrap_err().contains("escape"));
        d.duration.insert("escape", 2000);
        d.validate(item).unwrap();
    }
}

#[test]
fn overflowing_escape_deadline_rejects_the_entire_tick() -> Result<(), String> {
    for item in [Item::WaterBomb, Item::PrisonBomb] {
        let mut rules = test_rules(item);
        rules
            .defs
            .get_mut(item.name())
            .unwrap()
            .duration
            .insert("escape", u32::MAX);
        rules.karts[0] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .insert("waterAngel".into(), 100);
        let mut cars = field();
        cars[1].pressed = true;
        cars[2].active = false;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        let before = game.clone();

        let result = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination);

        assert!(
            matches!(result, Err("Item phase deadline overflow")),
            "{item:?}"
        );
        assert_eq!(game, before, "{item:?}");
        assert!(!game.events.iter().any(|e| e.outcome == Outcome::Hit));
    }
    Ok(())
}

#[test]
fn overflowing_launch_deadline_rejects_the_entire_tick() -> Result<(), String> {
    let item = Item::WaterBomb;
    let mut rules = test_rules(item);
    rules.defs.get_mut(item.name()).unwrap().use_ms = 1000;
    let mut cars = field();
    cars[1].pressed = true;
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(item);
    let before = game.clone();

    let result = game.tick(&rules, &cars, u32::MAX - 500, 94, 0, fixed_destination);

    assert!(matches!(result, Err("Item phase deadline overflow")));
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn non_finite_area_sizes_reject_the_entire_tick() -> Result<(), String> {
    for size in [f64::NAN, f64::INFINITY] {
        let item = Item::WaterBomb;
        let mut rules = test_rules(item);
        rules.defs.get_mut(item.name()).unwrap().radius = size;
        let mut cars = field();
        cars[1].pressed = true;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        let before = game.clone();

        let result = game.tick(&rules, &cars, 0, 0, 0, fixed_destination);

        assert!(matches!(result, Err("Invalid item area size")));
        assert_eq!(game, before);
        assert!(!game.events.iter().any(|e| e.outcome == Outcome::Hit));
    }
    Ok(())
}

#[test]
fn overflowing_area_ufo_refresh_rejects_the_entire_tick() -> Result<(), String> {
    let item = Item::AreaUfo;
    let mut rules = test_rules(item);
    let def = rules.defs.get_mut(item.name()).unwrap();
    def.use_ms = 1504;
    def.radius = 10.;
    def.duration.insert("area", u32::MAX - 1504);
    let mut cars = [racer(0, 0.), racer(1, 1.), racer(2, 2.)];
    let mut game = ItemState::new(3, 0, 42);
    game.cars[0].slot = Some(item);
    cars[0].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[0].pressed = false;
    game.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
    assert!(game
        .casts
        .iter()
        .any(|c| c.phase == "area" && c.end == u32::MAX));
    let before = game.clone();

    let result = game.tick(&rules, &cars, 1520, 95, 0, fixed_destination);

    assert!(matches!(result, Err("Item phase deadline overflow")));
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn fly_to_timer_rejects_non_finite_transformed_definition() -> Result<(), String> {
    let item = Item::WaterFly;
    let mut rules = test_rules(item);
    rules.defs.extend(test_rules(Item::TimeBomb).defs);
    rules.defs.get_mut(Item::TimeBomb.name()).unwrap().radius = f64::NAN;
    rules.karts[2] = 1;
    rules
        .bonuses
        .entry(1)
        .or_default()
        .chance
        .insert("allflyToAllBomb".into(), 100);
    let mut cars = field();
    cars[0].pressed = true;
    let mut game = ItemState::new(3, 0, 42);
    game.cars[0].slot = Some(item);
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[0].pressed = false;
    let before = game.clone();

    let result = game.tick(&rules, &cars, 1504, 94, 0, fixed_destination);

    assert!(matches!(result, Err("Invalid item area size")));
    assert_eq!(game, before);
    assert!(!game.events.iter().any(|e| e.outcome == Outcome::Hit));
    Ok(())
}

#[test]
fn bomb_water_angel_releases_the_driver_before_the_effect_ends() -> Result<(), String> {
    for item in [Item::WaterBomb, Item::PrisonBomb] {
        let mut rules = test_rules(item);
        let d = rules.defs.get_mut(item.name()).unwrap();
        d.duration.extend([("escape", 2000), ("set", 1000)]);
        rules.karts[0] = 1;
        rules
            .bonuses
            .entry(1)
            .or_default()
            .chance
            .insert("waterAngel".into(), 100);
        let mut cars = field();
        cars[1].pressed = true;
        cars[2].active = false;
        let mut game = ItemState::new(3, 0, 42);
        game.cars[1].slot = Some(item);
        game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        // A story hit late in step 94 must still block a new hit
        // in step 132 until the actual motion deadline.
        let mut offset = game.clone();
        for now in [1518u32, 2112, 2116, 2118] {
            let step = u64::from(now / 16);
            offset.tick(&rules, &cars, now, step, 0, fixed_destination)?;
            assert_eq!(
                offset.cars[0].hit_until > step,
                now < 2118,
                "{item:?} at {now}"
            );
        }
        for (kart, shield) in [(0, false), (1, true), (1, false), (2, false)] {
            let mut state = game.clone();
            rules.karts[0] = kart;
            if shield {
                state.cars[0].shield_until = 120;
            }
            state.tick(&rules, &cars, 1504, 94, 0, fixed_destination)?;
            let mut expected = game.rng;
            if !shield && kart != 0 {
                if item == Item::WaterBomb {
                    roll(&mut expected, 100);
                }
                roll(&mut expected, 100);
            }
            assert_eq!(state.rng, expected, "{item:?} {kart} {shield}");
            if shield || kart != 1 {
                assert!(state.casts.iter().all(|c| c.phase != "escape"));
                continue;
            }
            let hit = state.casts.iter().find(|c| c.phase == "escape").unwrap();
            assert_eq!((hit.impact, hit.end), (1504, 3504));
            for now in [2103, 2104] {
                state.tick(&rules, &cars, now, 131, 0, fixed_destination)?;
                let effect = state.casts.iter().find(|c| c.phase == "escape").unwrap();
                assert_eq!(effect.is_anchored_hit(), now < 2104);
                assert_eq!(state.cars[0].hit_until != 0, now < 2104);
            }
            // A later stun belongs to a different impact.
            state.cars[0].hit_until = 300;
            state.tick(&rules, &cars, 3504, 219, 0, fixed_destination)?;
            assert!(state.casts.iter().all(|c| c.phase != "escape"));
            assert_eq!(state.cars[0].hit_until, 300);
        }
    }
    Ok(())
}

#[test]
fn overlapping_cloud_curtains_keep_receiver_and_profile_deadlines_on_grid() -> Result<(), String> {
    use Item::{Cloud2, DarkCloud2};
    use ItemMode::{CrossoverIndi, DeathMatchTeam, Ordinary};

    // Two white curtains and a dark curtain share a route plane. Only one
    // receiver has goggles, and the two receivers are on different teams.
    for (mode, teams, duration, next) in [
        (Ordinary, false, 1400, 2928),
        (Ordinary, true, 1400, 2928),
        (DeathMatchTeam, true, 1400, 2928),
        (CrossoverIndi, false, 700, 2224),
    ] {
        let mut rules = test_rules(Cloud2);
        rules.defs.extend(test_rules(DarkCloud2).defs);
        rules.mode = mode;
        rules.gear[0].goggles = Some(Goggles {
            trans: 0.7,
            cloud_time: 0.35,
        });
        let mut cars = field();
        let mut game = ItemState::for_grid([1, 2, 3], 0, 42);
        for (i, item) in [Cloud2, Cloud2, DarkCloud2].into_iter().enumerate() {
            game.cars[i].slot = Some(item);
            cars[i].team = teams.then_some([1, 1, 2][i]);
            cars[i].pressed = true;
        }
        let mut plane = Routes(|_, _| Ok([0., 0., 0., 0., 0., 1., 0., 1., 0.]));
        game.tick_on_course(&rules, &cars, 0, 0, 0, &mut plane)?;
        for car in &mut cars {
            car.pressed = false;
        }
        game.tick_on_course(&rules, &cars, 1504, 94, 0, &mut plane)?;
        assert_eq!(game.casts.len(), 3);
        for (now, z) in [
            (1520, -1.),
            (next - 16, 1.),
            (next, -1.),
            (3520, 1.),
            (3536, -1.),
        ] {
            cars[0].pos[2] = z;
            cars[2].pos[2] = z;
            let step = now / 16;
            game.tick_on_course(&rules, &cars, now, u64::from(step), 0, &mut plane)?;
            let wire = serde_json::to_vec(&game.presentation()).unwrap();
            let view: ItemView = serde_json::from_slice(&wire).unwrap();
            assert!(view.validate(3, step + 1, 0));
            let screens = |seat, item| {
                view.cues
                    .iter()
                    .filter(|c| {
                        c.target == seat && c.item == Some(item) && c.phase == "cloudScreen"
                    })
                    .map(|c| (c.time, c.cloud_ms))
                    .collect::<Vec<_>>()
            };
            let white = match now {
                t if t < next => 1520,
                3520 | 3536 if mode == CrossoverIndi => 3520,
                _ => next,
            };
            assert_eq!(screens(0, Cloud2), [(white, Some(duration))]);
            // At equality the old cue still blocks a fresh crossing.
            let full = if now <= 3520 { 1520 } else { 3536 };
            assert_eq!(screens(2, Cloud2), [(full, None)]);
            for seat in [0, 2] {
                assert_eq!(screens(seat, DarkCloud2), [(full, None)]);
            }
            if now == 3520 {
                assert_eq!(view.cloud_screen(2), None);
            }
        }
    }
    Ok(())
}
