use super::*;

#[test]
#[ignore = "P3563"]
fn room_barricade_conversion() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    // Both seeds draw the regular barricade in the 300-gap column.
    for (teams, seed) in [(false, 2281), (true, 2333)] {
        for (kart, item, slot, life) in [
            ("cotton5", Item::Barricade, 113., 500),
            ("mechanicdragon_redV1", Item::AbyssBarricade, 135., 2000),
        ] {
            let load = |name: &str| {
                PreparedRace::load_room_driver(
                    data.as_ref(),
                    "village_R01",
                    name,
                    "bazzi",
                    crate::RaceOptions {
                        mode: RaceMode::grid(true, teams),
                        ..crate::RaceOptions::new(1)
                    },
                    crate::Region::Cn,
                    None,
                )
            };
            let mut primary = load("cotton5")?;
            primary.0.request_digests();
            let mut r = roster(2);
            if teams {
                r = r.with_teams(vec![1, 2])?;
            }
            let mut w = primary.world_with_peers(r, POLICY, None, std::iter::once(load(kart)))?;
            let site = [142.5, 27., -527.5];
            w.enable_items(seed, vec![site])?;
            let bank = &w.item_field.as_ref().unwrap().bank;
            assert_eq!(
                bank.karts[1],
                if item == Item::Barricade { 15 } else { 1500 }
            );
            if item == Item::AbyssBarricade {
                assert_eq!(
                    bank.bonuses[&1500].transforms.get("barricade"),
                    Some(&("abyssBarricade".to_owned(), 100))
                );
            }
            for _ in 0..224 {
                w.advance(&[])?;
            }
            w.grid
                .contact_fixture(0, [site[0] + 6., site[1], site[2]], [0.; 3])?;
            w.grid.contact_fixture(1, site, [0.; 3])?;
            w.item_field.as_mut().unwrap().progress_fixture = Some(vec![400., 100.]);
            w.advance(&[])?;
            w.item_field.as_mut().unwrap().progress_fixture = None;
            assert_eq!(w.items().unwrap().cars[1].slot, Some(item));
            for _ in 225..257 {
                w.advance(&[])?;
            }
            assert_eq!(w.items().unwrap().presentation().slots[1].0[0], slot);
            w.advance(&[tap(257, 2)])?;
            let view = w.items().unwrap().presentation();
            let [launch] = view.active.as_slice() else {
                panic!("expected one launch")
            };
            assert_eq!((launch.item, launch.owner, launch.target), (item, 1, 0));
            assert_eq!(
                (launch.phase.as_str(), launch.until - launch.at),
                ("use", 1000)
            );
            let cast = launch.cast;
            for _ in 258..336 {
                w.advance(&[])?;
            }
            let set = w.items().unwrap().presentation();
            assert_eq!(set.active.len(), 3);
            assert!(set.active.iter().all(|c| c.item == item
                && c.cast == cast
                && c.phase == "set"
                && c.ground.is_some()
                && c.until - c.at == 266));
            let center = set.active[0].from;
            assert_ne!(center, set.active[1].from);
            assert_ne!(center, set.active[2].from);
            assert_ne!(set.active[1].from, set.active[2].from);
            // The update at 5376 ms is still before the 5378 ms arm time.
            let before = w.checkpoint()?;
            w.grid.contact_fixture(0, center, [0.; 3])?;
            w.advance(&[])?;
            assert!(!w.grid.stationary_fixture()?.1);
            assert!(w.items().unwrap().events.is_empty());
            w.restore(&before)?;
            for _ in 336..340 {
                w.advance(&[])?;
            }
            let deployed = w.items().unwrap().presentation();
            assert_eq!(deployed.active.len(), 3);
            assert!(deployed.active.iter().all(|c| c.cast == cast
                && c.phase == "active"
                && c.ground.is_some()
                && c.until - c.at == 5000));
            let save = w.checkpoint()?;
            // Restore the same three posts. Only the converted center post
            // reaches the car between the two contact radii.
            for (offset, hit) in [
                (0., true),
                (4.4, item == Item::AbyssBarricade),
                (4.6, false),
            ] {
                w.restore(&save)?;
                w.grid
                    .contact_fixture(0, [center[0] + offset, center[1], center[2]], [0.; 3])?;
                w.advance(&[])?;
                let state = w.items().unwrap();
                let v = state.presentation();
                assert_eq!(
                    v.active.iter().filter(|c| c.phase == "active").count(),
                    if hit { 2 } else { 3 }
                );
                assert_eq!(w.grid.stationary_fixture()?.1, hit);
                if !hit {
                    assert!(state.events.is_empty());
                    assert_eq!(state.cars[0].hit_until, 0);
                    continue;
                }
                let [event] = state.events.as_slice() else {
                    panic!("expected one contact")
                };
                assert_eq!(
                    (event.outcome, event.item, event.cast, event.target),
                    (Outcome::Hit, item, Some(cast), 0)
                );
                let post = v.active.iter().find(|c| c.phase == "disappear").unwrap();
                assert_eq!((post.from, post.until - post.at), (center, 500));
                let victim = v.active.iter().find(|c| c.phase == "hit").unwrap();
                assert_eq!(
                    (victim.item, victim.target, victim.until - victim.at),
                    (item, 0, life)
                );
                let mut ticks = 0;
                while w.grid.stationary_fixture()?.1 && ticks < 150 {
                    w.advance(&[])?;
                    ticks += 1;
                }
                assert_eq!(ticks, life.div_ceil(crate::TICK_MS));
                let remaining = w.items().unwrap().presentation().active;
                assert_eq!(remaining.len(), 2);
                assert!(remaining
                    .iter()
                    .all(|c| c.cast == cast && c.phase == "active" && c.from != center));
            }
            // With no contacts all three posts expire without a victim.
            w.restore(&save)?;
            for _ in 340..682 {
                w.advance(&[])?;
            }
            assert!(w.items().unwrap().presentation().active.is_empty());
        }
    }
    Ok(())
}
