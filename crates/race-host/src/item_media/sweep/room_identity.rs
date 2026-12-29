use super::*;
use game::test_fixtures::NoCourse;
use std::collections::BTreeSet;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_identity_covers_the_effective_pickup_table() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mode = if teams { "ItemTeam" } else { "ItemIndi" };
        let track = "village_R01";
        let ids = (0..=u16::MAX).collect::<Vec<_>>();
        let tables = ItemTables::load(&mut client, track, mode, Some(&ids))?;
        let pool = crate::item_tables::field_pool(&mut client, teams)?;
        let needed = reachable(&pool.0, tables.bonuses.values());
        let (mut bank, _) = RaceItems::from_tables(
            &mut client,
            track,
            vec![1, 1],
            teams,
            Purpose::Grid,
            tables,
            pool,
        )?;
        bank.place(vec![[0.; 3]]);
        // Load this mode's union once, without importing the other mode's draw list.
        bank.rules.karts = bank.rules.bonuses.keys().copied().collect();
        bank.load_gear(&mut client)?;
        let rules = &mut bank.rules;
        rules.karts = vec![1, 1];
        for name in &needed {
            let item = Item::parse(name).ok_or_else(|| format!("unknown item {name}"))?;
            assert!(
                item.booster() || rules.defs.contains_key(name),
                "{mode} {name}"
            );
        }
        let mut issued = BTreeSet::new();
        let mut conversions = BTreeSet::new();
        let mut checks = 0;
        for (tier, gap) in [-20., 20., 300., 500.].into_iter().enumerate() {
            let mut cars = [racer(0, 0.), racer(1, gap)];
            if teams {
                cars[0].team = Some(1);
                cars[1].team = Some(2);
            }
            // Use the live draw to locate input seeds for threshold neighbours.
            let mut seeds = BTreeMap::new();
            for seed in 1..=100_000 {
                let mut rng = seed;
                let (name, roll) = rules.draws.choose(&mut rng, &cars, &cars[0]);
                seeds.entry((name, roll)).or_insert(seed);
            }
            for name in rules.draws.tiers[tier].iter().collect::<BTreeSet<_>>() {
                let mut cases = vec![(1, 0, name.as_str())];
                for (&kart, b) in &rules.bonuses {
                    let Some((dst, p)) = b.transforms.get(name) else {
                        continue;
                    };
                    cases.push((kart, p - 1, dst));
                    if *p < 100 {
                        cases.push((kart, *p, name));
                    }
                    conversions.insert((kart, name.as_str()));
                }
                for (kart, roll, expected) in cases {
                    let seed = seeds
                        .get(&(name.as_str(), roll))
                        .ok_or_else(|| format!("missing seed {mode} {tier} {name} {roll}"))?;
                    rules.karts[0] = kart;
                    let mut state = ItemState::for_grid([1, 2], 1, *seed);
                    state.tick_on_course(rules, &cars, 0, 0, 0, &mut NoCourse)?;
                    let item = state.cars[0].slot.ok_or("pickup missing")?;
                    assert_eq!(item.name(), expected, "{mode} {tier} {kart} {name} {roll}");
                    assert!(state.events.iter().any(|e| e.item == item
                        && e.owner == 0
                        && e.outcome == Outcome::Pickup(0)));
                    state.tick_on_course(rules, &cars, 512, 32, 0, &mut NoCourse)?;
                    assert_eq!(
                        state.presentation().slots[0].0[0],
                        f64::from(item.slot_id())
                    );
                    assert!(state.cars[1].slot.is_none());
                    issued.insert(item.name());
                    checks += 1;
                }
            }
        }
        let opening = rules
            .bonuses
            .values()
            .flat_map(|b| b.opening.iter().map(|item| item.name()))
            .collect::<BTreeSet<_>>();
        let rows = rules
            .bonuses
            .values()
            .map(|b| b.transforms.len())
            .sum::<usize>();
        let expected = if teams {
            (577, 1941, 66, 68)
        } else {
            (519, 1604, 58, 63)
        };
        assert_eq!(
            (conversions.len(), checks, issued.len(), needed.len()),
            expected
        );
        assert_eq!((rows, opening.len()), (609, 15));
        let mut grants = 0;
        let mut opening_karts = 0;
        for (&kart, b) in &rules.bonuses {
            if b.opening.is_empty() {
                continue;
            }
            opening_karts += 1;
            rules.karts[0] = kart;
            let mut found = BTreeSet::new();
            let expected = b
                .opening
                .iter()
                .map(|item| item.name())
                .collect::<BTreeSet<_>>();
            for seed in 1..=4096 {
                let mut state = ItemState::for_grid([1, 2], 1, seed);
                state.grant_opening_items(rules);
                let item = state.cars[0].slot.ok_or("opening missing")?;
                assert!(state.cars[1].slot.is_none());
                assert!(expected.contains(item.name()));
                assert_eq!(
                    state.presentation().slots[0].0[0],
                    f64::from(item.slot_id())
                );
                found.insert(item.name());
                if found == expected {
                    break;
                }
            }
            assert_eq!(found, expected, "{mode} {kart}");
            grants += found.len();
        }
        println!("OPENING {mode} {opening_karts} {grants}");
        println!(
            "ROOM {mode} {} {rows} {} {checks} {} {} {}",
            rules.bonuses.len(),
            conversions.len(),
            issued.len(),
            needed.len(),
            opening.len()
        );
        for name in needed {
            println!(
                "ITEM {mode} {name} {} {} {}",
                rules.draws.names().any(|n| n == &name),
                issued.contains(name.as_str()),
                opening.contains(name.as_str())
            );
        }
    }
    Ok(())
}
