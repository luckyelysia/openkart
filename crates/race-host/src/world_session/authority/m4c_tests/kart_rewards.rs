use super::*;

fn room(teams: bool, target: &str, shooter: &str, seed: u32) -> Result<WorldSession, String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let load = |kart: &str| {
        PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            kart,
            "bazzi",
            crate::RaceOptions {
                mode: RaceMode::grid(true, teams),
                ..crate::RaceOptions::new(1)
            },
            crate::Region::Cn,
            None,
        )
    };
    let mut drivers = roster(2);
    if teams {
        drivers = drivers.with_teams(vec![1, 2])?;
    }
    let mut primary = load(target)?;
    primary.0.request_digests();
    let mut world =
        primary.world_with_peers(drivers, POLICY, None, std::iter::once(load(shooter)))?;
    world.enable_items(seed, vec![[1e5; 3]])?;
    for _ in 0..210 {
        world.advance(&[])?;
    }
    Ok(world)
}

fn position(world: &mut WorldSession, ahead: f64) -> Result<(), String> {
    let origin = world.grid.frames()[1];
    let pos = std::array::from_fn(|j| origin.position[j] + origin.forward[j] * ahead);
    world.grid.contact_fixture(0, pos, [0.; 3])?;
    world.grid.contact_fixture(1, origin.position, [0.; 3])?;
    Ok(())
}

fn aim(step: u64, held: bool, previous: bool) -> Result<StepInput, &'static str> {
    let action = Action {
        boost: held,
        ..Default::default()
    };
    let prior = Action {
        boost: previous,
        ..Default::default()
    };
    StepInput::from_edges(
        RACE,
        ParticipantId(2),
        step,
        step,
        action,
        action.edges(prior, &mut [InputEdge::default(); 8]),
    )
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_kart_rewards_separate_held_cancel_miss_and_impact() -> Result<(), String> {
    for teams in [false, true] {
        // The first draw after release for a single rocket is 32 or 33.
        for (seed, earned) in [(217, true), (243, false)] {
            let mut world = room(teams, "chariotX", "shurikenV1", seed)?;
            let bank = &world.item_field.as_ref().unwrap().bank;
            assert_eq!(bank.karts, [1220, 1450]);
            assert_eq!(bank.bonuses[&1450].firing["rocket"], ("magnet".into(), 33));
            assert_eq!(
                bank.bonuses[&1220].fired["rocket"],
                ("goldRocket".into(), 100)
            );
            let start = world.checkpoint()?;
            for (lost, cancel, shield) in [
                (false, true, false),
                (true, false, false),
                (false, false, true),
                (false, false, false),
            ] {
                world.restore(&start)?;
                // Stage only the held weapon and the racers' positions.
                world.items.as_mut().unwrap().cars[1].slot = Some(Item::Rocket);
                position(&mut world, 10.)?;
                world.advance(&[aim(210, true, false)?])?;
                let state = world.items().unwrap();
                assert_eq!(state.presentation().aim(1), Some(Some(0)));
                assert_eq!(state.awards, 0);
                position(&mut world, if lost { -15. } else { 10. })?;
                world.advance(&[aim(211, true, true)?])?;
                let state = world.items().unwrap();
                assert_eq!(state.presentation().aim(1), Some((!lost).then_some(0)));
                assert_eq!(state.awards, 0);
                assert_eq!(state.rng, seed);
                // Returning inside the cone on key-up cannot repair a lost lock.
                position(&mut world, 10.)?;
                if cancel {
                    let packet = [212. * f64::from(crate::TICK_MS), 1., 0.];
                    world.advance(&[StepInput::decode(
                        RACE,
                        ParticipantId(2),
                        212,
                        212,
                        0,
                        &packet,
                    )?])?;
                } else {
                    world.advance(&[aim(212, false, true)?])?;
                }
                let state = world.items().unwrap();
                assert_eq!(state.presentation().aim(1), None);
                let gift = (!cancel && earned).then_some(Item::Magnet);
                assert_eq!(state.cars[1].slot, gift);
                assert_eq!(state.cars[0].slot, None);
                assert_eq!(state.awards, u32::from(gift.is_some()));
                if cancel || lost {
                    assert!(state.casts.is_empty());
                    assert_eq!(
                        state
                            .events
                            .iter()
                            .filter(|e| e.item == Item::Rocket && e.outcome == Outcome::Miss)
                            .count(),
                        usize::from(lost)
                    );
                    continue;
                }
                let rocket = state
                    .casts
                    .iter()
                    .find(|c| c.item == Item::Rocket && c.target == 0)
                    .ok_or("missing aimed rocket")?;
                let impact = rocket.impact.div_ceil(crate::TICK_MS);
                while world.steps() < impact - 1 {
                    world.advance(&[])?;
                }
                if shield {
                    world.items.as_mut().unwrap().cars[0].slot = Some(Item::Shield);
                    world.advance(&[tap(u64::from(impact - 1), 1)])?;
                } else {
                    world.advance(&[])?;
                }
                assert_eq!(world.items().unwrap().cars[0].slot, None);
                world.advance(&[])?;
                let state = world.items().unwrap();
                let outcome = if shield {
                    Outcome::Blocked
                } else {
                    Outcome::Hit
                };
                assert!(
                    state.events.iter().any(|e| e.item == Item::Rocket
                        && e.owner == 1
                        && e.target == 0
                        && e.outcome == outcome),
                    "{:?}",
                    state.events
                );
                assert_eq!(state.cars[1].slot, gift);
                assert_eq!(state.cars[0].slot, (!shield).then_some(Item::GoldRocket));
                assert_eq!(state.awards, u32::from(earned) + u32::from(!shield));
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_kart_magnet_grants_both_on_launch_but_only_sender_on_miss() -> Result<(), String> {
    for teams in [false, true] {
        let mut world = room(teams, "chariotX", "shurikenV1", 42)?;
        let bank = &world.item_field.as_ref().unwrap().bank;
        assert_eq!(bank.bonuses[&1450].firing["magnet"], ("siren".into(), 100));
        assert_eq!(
            bank.bonuses[&1220].fired["magnet"],
            ("goldRocket".into(), 100)
        );
        let start = world.checkpoint()?;
        for lost in [false, true] {
            world.restore(&start)?;
            world.items.as_mut().unwrap().cars[1].slot = Some(Item::Magnet);
            position(&mut world, if lost { -15. } else { 10. })?;
            world.advance(&[tap(210, 2)])?;
            let state = world.items().unwrap();
            assert_eq!(state.cars[1].slot, Some(Item::Siren));
            assert_eq!(state.cars[0].slot, (!lost).then_some(Item::GoldRocket));
            assert_eq!(state.awards, if lost { 1 } else { 2 });
            let result = if lost { Outcome::Miss } else { Outcome::Cast };
            assert!(state
                .events
                .iter()
                .any(|e| e.item == Item::Magnet && e.outcome == result));
            // The gift stays in inventory but cannot be used after 496ms.
            while world.steps() < 241 {
                world.advance(&[])?;
            }
            world.advance(&[tap(241, 2)])?;
            assert_eq!(world.items().unwrap().cars[1].slot, Some(Item::Siren));
            world.advance(&[tap(242, 2)])?;
            let state = world.items().unwrap();
            assert_eq!(state.cars[1].slot, None);
            assert!(state
                .events
                .iter()
                .any(|e| e.item == Item::Siren && e.outcome == Outcome::Cast));
            assert_eq!(state.awards, if lost { 1 } else { 2 });
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_kart_reward_rows_cover_registered_models_in_both_modes() -> Result<(), String> {
    use std::collections::{BTreeMap, BTreeSet};
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let docs = crate::discovery::item_table_roots(&mut client);
    let ids = client
        .available_ids(crate::AssetKind::Kart)?
        .iter()
        .filter_map(|name| {
            crate::assets::registered_kart(docs.iter().map(AsRef::as_ref), name).map(|row| row.0)
        })
        .collect::<BTreeSet<_>>();
    let mut rows = |mode| -> Result<_, String> {
        let tables = crate::item_tables::ItemTables::load(&mut client, "village_R01", mode, None)?;
        Ok(tables
            .bonuses
            .into_iter()
            .filter(|(id, b)| ids.contains(id) && !(b.firing.is_empty() && b.fired.is_empty()))
            .map(|(id, b)| (id, (b.firing, b.fired)))
            .collect::<BTreeMap<_, _>>())
    };
    let solo = rows("ItemIndi")?;
    assert_eq!(solo, rows("ItemTeam")?);
    assert_eq!(solo.len(), 159);
    let mut firing = BTreeSet::new();
    let mut fired = BTreeSet::new();
    for (&id, (outgoing, incoming)) in &solo {
        for (table, seen) in [(outgoing, &mut firing), (incoming, &mut fired)] {
            for (name, (gift, chance)) in table {
                assert!(Item::parse(gift).is_some(), "{id} {name} -> {gift}");
                assert!((1..=100).contains(chance));
                seen.insert((id, name));
            }
        }
    }
    assert_eq!((firing.len(), fired.len()), (60, 157));
    Ok(())
}
