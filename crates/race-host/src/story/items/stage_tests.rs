use super::*;
use game::{Item::*, Outcome};

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn story_npc_schedule_keeps_the_players_pool_separate_in_both_packs() -> Result<(), String> {
    for version in [872, 3563] {
        let path = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        // Neither mission list matches the misspelled shield token.
        let items = pack.story_mission("chapter_nymph:17:0")?.items.unwrap();
        assert!(!items.bank.rules.draws.names().any(|name| name == "shield"));
        let ai = items.game.story_ai.unwrap();
        assert_eq!(
            ai.items().collect::<Vec<_>>(),
            [Ufo, WaterFly, Rocket, WaterBomb]
        );

        if version == 872 {
            continue;
        }
        // Omitted isAiItemFree defaults to true, even for a shorter player list.
        let free = pack.story_mission("mecha_3:9:0")?.items.unwrap();
        assert_eq!(free.game.story_ai, Some(game::StoryAi::new(4, true, "")));
        assert!(!free.bank.rules.draws.names().any(|name| name == "mine"));
        // A disabled schedule still selects the zero-capacity NPC path.
        let disabled = pack.story_mission("chapter3:5:0")?.items.unwrap();
        assert_eq!(disabled.game.story_ai.unwrap().items().count(), 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_stage_items() -> Result<(), String> {
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (level, cases) in [
        ("chapter3:5:0", &[(19, true, None)][..]),
        (
            "chapter_tomb:10:0",
            &[
                (19, false, Some(Rocket)),
                (23, false, Some(WaterFly)),
                (22, false, Some(Booster)),
                (19, true, Some(Booster)),
                (1, false, None),
            ][..],
        ),
        (
            "chapter_fengshen2:13:0",
            &[(19, false, Some(Rocket)), (115, false, Some(WaterFly))][..],
        ),
        ("mecha_3:9:0", &[(26, true, Some(Shield))][..]),
    ] {
        let (mut pack, catalog) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        let mut m = pack.story_mission(level)?;
        let model = catalog.resolve_item(
            crate::AssetKind::Kart,
            &crate::EquipmentItem::Id(m.kart.unwrap()),
        )?;
        pack.prepare_story_kart(&mut m, &model)?;
        let mut race = crate::Race::load_from_pack(
            pack.with_records(crate::Records::Disabled),
            &m.track,
            &model,
            "taki",
            crate::RaceOptions::new(m.laps),
            None,
            None,
            &mut |_| {},
        )?;
        race.attach_story(m)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for tick in 0..=188 {
            s.advance(f64::from(tick * 16), &[])?;
            m.update(&mut s)?;
        }
        assert_eq!(s.last.elapsed_ms, 8.);
        let id = s.story_fleet.unwrap();
        let mut others = s
            .engine
            .story_fleet_command(id, ScenarioRequest::story_tick(24, false, false))
            .map_err(|e| e.to_string())?
            .into_observations()?;
        let items = m.items.as_mut().unwrap();
        // Preserve the loaded fleet poses and definitions. Force one box
        // contact outside the player's aim cone and control only race order.
        if others.len() == 2 {
            others[1].route.distance = s.last.continuous_distance - 60.;
        }
        let [x, y, z] = others[0].position.values();
        items.bank.rules.cubes.fill([1e6; 3]);
        items.bank.rules.cubes[0] = [x, z, -y];
        s.last.position = [1e4; 3];
        for &(seed, leading, expected) in cases {
            items.reset();
            let mut stats = Stats::default();
            let inventory = (!level.starts_with("chapter3")).then_some(Magnet);
            s.item_parameters = Ok(game::ItemParameters::new(
                if leading { 1. } else { 3. },
                640.,
                960.,
            )?);
            others[0].route.distance =
                s.last.continuous_distance + if leading { 120. } else { -120. };
            for now in [8, 24, 40, 3008, 3016, 3032] {
                s.last.elapsed_ms = f64::from(now);
                if now == 40 {
                    items.game.cars[1].slot = inventory;
                    items.game.cars[0].slot = Some(Rocket);
                    s.story_use = true;
                }
                if now == 3008 {
                    items.game.rng = seed;
                }
                items.step(&mut s, id, &others, true, &mut stats)?;
                if now == 3008 || (now == 3016 && level.starts_with("chapter3")) {
                    assert_eq!(items.game.rng, seed);
                }
                assert_eq!(stats.input_masks, (u16::from(now == 40), 0));
                assert!(items.game.ready[0] > items.game.step);
                assert_eq!(items.game.capacity[1], 0);
                assert_eq!(items.game.capacity[0], 2);
                assert_eq!(s.last.slot_count, 2);
                assert_eq!(s.item_parameters?.capacity, if leading { 1 } else { 3 });
                assert_eq!(
                    items.game.cars[1].slot,
                    if now < 40 { None } else { inventory }
                );
                assert_eq!(items.game.cars[0].slot, None);
                let cast = expected.filter(|_| now == 3016);
                assert_eq!(
                    stats.npc_boost,
                    cast.filter(|&i| i == Booster).map(|_| (1, 3000))
                );
                let events = items
                    .game
                    .events
                    .iter()
                    .map(|e| (e.owner, e.target, e.item, e.outcome))
                    .collect::<Vec<_>>();
                if now == 40 {
                    assert_eq!(events, [(0, 0, Rocket, Outcome::Miss)]);
                } else if let Some(item) = cast {
                    let target = match item {
                        Rocket => 0,
                        WaterFly if others.len() == 2 => 2,
                        WaterFly => 0,
                        _ => 1,
                    };
                    assert_eq!(
                        events,
                        [(1, target, item, Outcome::Cast)],
                        "{level} seed {seed}"
                    );
                    eprintln!("{level} seed {seed} leading {leading} at {now} {events:?}");
                } else {
                    assert!(events.is_empty(), "{level} at {now}: {events:?}");
                }
            }
            assert_eq!(stats.ai_used, u32::from(expected.is_some()));
            if matches!(expected, Some(Rocket | WaterFly)) {
                let impact = items
                    .game
                    .casts
                    .iter()
                    .find(|c| c.owner == 1)
                    .unwrap()
                    .impact;
                s.last.elapsed_ms = f64::from(impact);
                items.step(&mut s, id, &others, true, &mut stats)?;
                let target = if expected == Some(WaterFly) && others.len() == 2 {
                    2
                } else {
                    0
                };
                assert_eq!(
                    impact,
                    if expected == Some(WaterFly) {
                        5016
                    } else {
                        4516
                    }
                );
                assert!(items.game.events.iter().any(|e| e.owner == 1
                    && e.target == target
                    && Some(e.item) == expected
                    && e.outcome == Outcome::Hit));
                eprintln!("{level} impact {impact} {:?}", items.game.events);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_cubes_keep_their_own_prize_across_ranks_and_respawns() -> Result<(), String> {
    use game::test_fixtures::{fixed_destination, racer};
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
    for team in [false, true] {
        let (_, draws) = crate::item_tables::field_pool(pack.prepared.as_mut().unwrap(), team)?;
        assert_eq!(draws.names().any(|s| s == Angel.name()), team);
        assert!(!draws.tiers[0].iter().any(|s| s == Booster.name()));
        assert!(draws.tiers[3].iter().any(|s| s == Booster.name()));
    }

    let mut items = pack.story_mission("chapter2:19")?.items.unwrap();
    assert_eq!(items.cube_pool.len(), 8);
    assert_eq!(items.bank.rules.karts.len(), 4);
    items.bank.rules.cubes = vec![[1e6; 3]; 10];
    for (cube, expected) in [(3, Angel), (8, Booster)] {
        items.bank.rules.cubes[cube] = [0.; 3];
        items.reset();
        let mut step = 1;
        for rank in 1..=4 {
            let cars: [_; 4] = std::array::from_fn(|i| {
                racer(
                    i as u8,
                    if i < rank {
                        600. * i as f64
                    } else {
                        -600. * i as f64
                    },
                )
            });
            items.game.cars[0] = Default::default();
            items.game.rng = rank as u32 * 103;
            items.game.tick(
                &items.bank.rules,
                &cars,
                16 * step as u32,
                step,
                0,
                fixed_destination,
            )?;
            assert_eq!(items.game.cars[0].slot, Some(expected));
            assert!(items.game.ready[cube] > step);
            step = items.game.ready[cube];
        }
        items.bank.rules.cubes[cube] = [1e6; 3];
    }

    // Two boxes can refresh in one frame for separate racers. A stage reset
    // must restore both deadlines and reassign the full per-box prize table.
    items.bank.rules.cubes[3] = [0.; 3];
    items.bank.rules.cubes[8] = [0.; 3];
    items.reset();
    let reset_rng = items.game.rng;
    let cars: [_; 4] = std::array::from_fn(|i| racer(i as u8, 0.));
    items
        .game
        .tick(&items.bank.rules, &cars, 16, 1, 0, fixed_destination)?;
    assert_eq!(
        items
            .game
            .events
            .iter()
            .map(|event| event.outcome)
            .collect::<Vec<_>>(),
        [Outcome::Pickup(3), Outcome::Pickup(8)]
    );
    assert_eq!(
        items
            .game
            .events
            .iter()
            .map(|event| event.owner)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    let refreshed_until = items.game.step + game::steps(items.bank.rules.cube_ms);
    assert_eq!(items.game.ready[3], refreshed_until);
    assert_eq!(items.game.ready[8], refreshed_until);
    assert_ne!(items.game.rng, reset_rng);
    items.reset();
    assert_eq!(items.game.ready, vec![0; items.bank.rules.cubes.len()]);
    assert_eq!(items.game.step, 0);
    assert_eq!(items.game.rng, reset_rng);
    Ok(())
}

#[test]
#[ignore = "requires CN packs P872, P1141, P1243, P1616 and P3563"]
fn story_prizes_require_an_exact_shield_token() -> Result<(), String> {
    use game::test_fixtures::{fixed_destination, racer};
    for version in [872, 1141, 1243, 1616, 3563] {
        let path = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        for (id, expected, first) in [
            ("chapter_nymph:6:0", &[7, 9, 6, 5, 4, 3][..], Ufo),
            ("chapter_nymph:11:0", &[7, 9, 6, 5, 4, 3], Ufo),
            ("chapter_nymph:17:0", &[7, 9, 5, 4, 3], WaterBomb),
            ("chapter_pirate:20:0", &[7, 9, 6, 5, 4, 3], Ufo),
            ("chapter3:13:0", &[7, 9, 6, 5, 4], WaterBomb),
            ("chapter_themePark:9:0", &[7, 9, 6, 4], WaterBomb),
        ] {
            if (version != 3563 && id == "chapter3:13:0")
                || (version <= 1141 && id == "chapter_themePark:9:0")
            {
                continue;
            }
            let mut items = pack.story_mission(id)?.items.unwrap();
            let ids = items.bank.rules.draws.tiers[0]
                .iter()
                .map(|name| game::Item::parse(name).unwrap().slot_id())
                .collect::<Vec<_>>();
            assert_eq!(ids, expected, "P{version} {id}");
            // Seed 1 gives P3563 a fixed prize at setup. The other packs
            // draw on contact and draw again after the cube respawns.
            let prizes = if version == 3563 {
                [first, first]
            } else {
                match ids.len() {
                    4 => [Rocket, Booster],
                    5 | 6 => [WaterBomb, Magnet],
                    _ => unreachable!(),
                }
            };
            items.bank.rules.cubes = vec![[0.; 3]];
            items.reset();
            let cars: Vec<_> = (0..items.bank.rules.karts.len())
                .map(|i| racer(i as u8, 100. * i as f64))
                .collect();
            for prize in prizes {
                items.game.cars[0] = Default::default();
                let step = items.game.ready[0].max(1);
                items.game.tick(
                    &items.bank.rules,
                    &cars,
                    16 * step as u32,
                    step,
                    0,
                    fixed_destination,
                )?;
                assert_eq!(items.game.cars[0].slot, Some(prize), "P{version} {id}");
                assert!(items.game.ready[0] > step);
            }
        }
        let shield = pack.story_mission("chapter2:19:0")?.items.unwrap();
        assert!(shield
            .bank
            .rules
            .draws
            .names()
            .any(|name| name == Shield.name()));
    }
    Ok(())
}

#[test]
#[ignore = "requires CN packs P872, P1141, P1243, P1616 and P2626"]
fn story_cloud_crossings_follow_the_cast_variant() -> Result<(), String> {
    check_cloud_crossings([
        (872, Cloud, DarkCloud),
        (1141, Cloud, DarkCloud),
        (1243, Cloud, DarkCloud),
        (1616, Cloud, DarkCloud),
        (2626, Cloud2, Cloud2),
    ])
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_cloud_crossings_follow_the_cast_variant() -> Result<(), String> {
    check_cloud_crossings([(3563, Cloud2, DarkCloud2)])
}

fn check_cloud_crossings(
    cases: impl IntoIterator<Item = (u32, game::Item, game::Item)>,
) -> Result<(), String> {
    use game::test_fixtures::racer;
    for (version, white, dark) in cases {
        let path = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        let mut missions = vec![("chapter_nymph:6:0", white), ("extra1:19:0", dark)];
        if version == 3563 {
            missions.extend([
                ("extra1:20:0", dark),
                ("mecha_2:9:0", dark),
                ("mecha_3:9:0", dark),
            ]);
        }
        for (id, expected) in missions {
            let mut items = pack.story_mission(id)?.items.unwrap();
            let rules = &mut items.bank.rules;
            rules.cubes.fill([1e6; 3]);
            // Model two eligible receivers on one side of a fixed curtain.
            // Actual story NPCs cannot trigger a curtain.
            let mut cars: Vec<_> = (0..rules.karts.len())
                .map(|i| Racer {
                    pos: [0., 0., 1.],
                    ..racer(i as u8, 100. * i as f64)
                })
                .collect();
            let frame = |_, _| Ok([0., 0., 0., 0., 0., 1., 0., 1., 0.]);
            let state = &mut items.game;
            state.rng = 19;
            for now in [8, 3008, 3016] {
                state.tick_story(rules, &cars, now, u64::from(now / 16), 0, frame)?;
                if now <= 3008 {
                    assert!(state.casts.is_empty());
                    assert_eq!(state.rng, 19);
                }
            }
            let cast = &state.casts[0];
            assert_eq!(cast.item, expected, "P{version} {id}");
            assert_eq!(cast.impact, 3682);
            for now in [3688, 3704, 3720] {
                if now == 3704 {
                    cars[0].pos[2] -= 2.;
                }
                if now == 3720 {
                    cars[1].pos[2] -= 2.;
                }
                state.tick_story(rules, &cars, now, u64::from(now / 16), 0, frame)?;
                let cast = &state.casts[0];
                let view = state.presentation();
                let profile = match expected {
                    Cloud2 => Some(0),
                    DarkCloud2 => Some(1),
                    _ => None,
                };
                if profile.is_none() && now >= 3704 {
                    assert_eq!((cast.phase, cast.end), ("disappear", 4370));
                } else {
                    assert_eq!(
                        (cast.phase, cast.end),
                        ("set", if profile.is_none() { 33682 } else { 13682 })
                    );
                }
                for (slot, at) in [(0, 3704), (1, 3720)] {
                    assert_eq!(
                        view.cloud_screen(slot),
                        profile.filter(|_| now >= at).map(|p| (p, at))
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn nine_seat_cast_weights_follow_rank_gap_and_level() -> Result<(), String> {
    use game::test_fixtures::{fixed_destination, racer, test_rules};
    let mut rules = test_rules(Booster);
    rules.karts.resize(9, 0);
    rules.gear.resize(9, Default::default());
    // Player leads, slot 1 trails by eight places, slot 8 is adjacent.
    // Cumulative weights are 0, 1, 3, 6, 10, 15, 21, 21 + 7 * level.
    let field: [_; 9] = std::array::from_fn(|i| racer(i as u8, if i == 0 { 9. } else { i as f64 }));
    // For each level the actor rolls are zero, 20, 21 and the final ticket.
    // The zero seeds also roll zero if the last-place weight is clamped to 1.
    for (level, seeds) in [
        (1, [21, 23, 212, 30]),
        (3, [2438, 23, 178, 39]),
        (4, [469, 271, 269, 478]),
    ] {
        for (seed, slot) in seeds.into_iter().zip([2, 7, 8, 8]) {
            let mut state = ItemState::new(9, 0, seed);
            state.story_ai = Some(game::StoryAi::with_basic_cloud(level, false, "Booster"));
            for now in [8, 3008, 3016] {
                state.tick(
                    &rules,
                    &field,
                    now,
                    u64::from(now / 16),
                    0,
                    fixed_destination,
                )?;
                if now <= 3008 {
                    assert!(state.events.is_empty());
                }
            }
            let [event] = state.events.as_slice() else {
                panic!("expected a single cast at level {level}, seed {seed}")
            };
            assert_eq!(
                (event.owner, event.item, event.outcome),
                (slot, Booster, Outcome::Cast),
                "level {level}, seed {seed}"
            );
        }
    }
    Ok(())
}
