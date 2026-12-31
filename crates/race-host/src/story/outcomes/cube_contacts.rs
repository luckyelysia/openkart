use super::*;

#[derive(Clone, Copy, Debug)]
enum Arrival {
    PlayerFirst,
    NpcFirst,
    PlayerCloser,
    Tied,
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_cube_contacts_across_launch_and_retry() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (id, ex) in [("mecha_3:9:0", false), ("chapter_tomb:10:0", true)] {
        let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.fleet.as_ref().unwrap().drivers[0].ex, ex);
        let items = m.items.as_mut().unwrap();
        let radius = items.bank.rules.radius;
        assert!(radius > 0. && items.bank.rules.cubes.len() >= 3);
        items.bank.rules.cubes.fill([1e6; 3]);
        // Locate a stationary cube on this driver's actual route. Record the
        // first contact time without intercepting or advancing the AI separately.
        let mut route = Vec::new();
        // Sample GO in both the route probe and retries. The first eligible
        // AI observation starts the driver's clock.
        let frames = |end| {
            (0..=2992)
                .step_by(16)
                .chain([3000])
                .chain((3008..=end).step_by(16))
        };
        for now in frames(4000) {
            s.advance(f64::from(now), &[])?;
            assert_eq!(post_step(Some(m), &mut s)?, (false, None));
            route.push((now, m.items.as_ref().unwrap().bank.media.positions[1]));
        }
        let center = route.last().unwrap().1;
        let distance = |p: [f64; 3]| {
            (0..3)
                .map(|i| (p[i] - center[i]).powi(2))
                .sum::<f64>()
                .sqrt()
        };
        let &(hit, npc) = route.iter().find(|(_, p)| distance(*p) <= radius).unwrap();
        assert!(hit > 3200 && distance(npc) < radius);
        let [x, y, z] = center;
        let away = [x + 12. * radius, y, z];
        let first = [x + 4. * radius, y, z];
        let second = [x + 8. * radius, y, z];
        for full in [false, true] {
            for order in [
                Arrival::PlayerFirst,
                Arrival::NpcFirst,
                Arrival::PlayerCloser,
                Arrival::Tied,
            ] {
                m.restart()?;
                s.restart(0.)?;
                assert!(s.story_fleet.is_none());
                let items = m.items.as_mut().unwrap();
                assert!(items.game.ready.iter().all(|&t| t == 0));
                assert!(items.game.cars[0].names().next().is_none());
                items.bank.rules.cubes[..3].copy_from_slice(&[first, second, center]);
                let touch = match order {
                    Arrival::PlayerFirst => hit - 16,
                    Arrival::NpcFirst => hit + 16,
                    Arrival::PlayerCloser | Arrival::Tied => hit,
                };
                let mut before = None;
                for now in frames(hit + 64) {
                    s.advance(f64::from(now), &[])?;
                    // Keep a player on the first cube during countdown. Only
                    // a positive racing observation may make a pickup.
                    s.last.position = if now <= 3000 || (full && now == 3008) {
                        first
                    } else if full && now == 3072 {
                        second
                    } else if now == touch {
                        match order {
                            Arrival::Tied => npc,
                            _ => center,
                        }
                    } else {
                        away
                    };
                    assert_eq!(post_step(Some(m), &mut s)?, (false, None));
                    let items = m.items.as_ref().unwrap();
                    let game = &items.game;
                    let stats = m.report.items.as_ref().unwrap();
                    assert!(s.story_fleet.is_some());
                    if now <= 3000 {
                        assert_eq!(stats.collected, 0);
                        assert_eq!(game.ready[0], 0);
                    }
                    if now == 3104 {
                        assert_eq!(stats.inventory.len(), if full { 2 } else { 0 });
                        before = Some((game.rng, stats.inventory.clone()));
                    }
                    if now == 3000 {
                        assert_eq!(s.last.elapsed_ms, 0.);
                    }
                    if now == hit {
                        assert_eq!(items.bank.media.positions[1], npc);
                    }
                    if now < touch.min(hit) {
                        assert_eq!(game.ready[2], 0);
                    }
                    if now == hit + 64 {
                        let (rng, held) = before.as_ref().unwrap();
                        if full {
                            assert_eq!(stats.inventory, *held);
                        }
                        if matches!(order, Arrival::NpcFirst) {
                            assert_eq!(game.rng, *rng);
                        } else if !full {
                            assert_ne!(game.rng, *rng);
                        }
                        assert!(game.ready[2] > game.step);
                        assert_eq!(game.capacity[0], 2);
                        assert_eq!(game.capacity[1], 0);
                        assert_eq!(game.cars[1].names().count(), 0);
                        let expected = if full {
                            2
                        } else {
                            usize::from(!matches!(order, Arrival::NpcFirst))
                        };
                        assert_eq!(stats.inventory.len(), expected, "{id} {order:?}");
                        assert_eq!(stats.collected as usize, expected);
                        assert_eq!(game.cars[0].names().collect::<Vec<_>>(), stats.inventory);
                        let repeat = (game.step, game.rng, game.ready[2]);
                        assert_eq!(post_step(Some(m), &mut s)?, (false, None));
                        let game = &m.items.as_ref().unwrap().game;
                        assert_eq!(repeat, (game.step, game.rng, game.ready[2]));
                    }
                }
            }
        }
        s.try_end()?;
    }
    Ok(())
}
