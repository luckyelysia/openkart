use crate::{story::items::Stats, RacePack, Region};
use openkart_rules::{
    race_items::{
        Item::{Rocket, WaterFly},
        Outcome,
    },
    scenario_ai::ScenarioRequest,
};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_assigned_prizes_survive_kart_conversions_respawn_and_reset() -> Result<(), String> {
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (level, kart, cube, expected) in [
        ("chapter_fengshen2:13:0", 1563, 3, Rocket),
        ("chapter_mabinogi:14:0", 1380, 1, WaterFly),
        ("chapter_jurassic:13:0", 868, 3, Rocket),
    ] {
        let (mut pack, catalog) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
        let mut mission = pack.story_mission(level)?;
        let model =
            catalog.resolve_item(crate::AssetKind::Kart, &crate::EquipmentItem::Id(kart))?;
        pack.prepare_story_kart(&mut mission, &model)?;
        let mut race = crate::Race::load_from_pack(
            pack.with_records(crate::Records::Disabled),
            &mission.track,
            &model,
            "taki",
            crate::RaceOptions::new(mission.laps),
            None,
            None,
            &mut |_| {},
        )?;
        race.attach_story(mission)?;
        let mut s = race.start_headless(race.start_slot())?;
        let mission = race.story.as_mut().unwrap();
        for tick in 0..=188 {
            s.advance(f64::from(tick * 16), &[])?;
            mission.update(&mut s)?;
        }
        let id = s.story_fleet.unwrap();
        let others = s
            .engine
            .story_fleet_command(id, ScenarioRequest::story_tick(24, false, false))
            .map_err(|e| e.to_string())?
            .into_observations()?;
        let items = mission.items.as_mut().unwrap();
        assert_eq!(items.bank.rules.karts[0], kart);
        assert_eq!(items.bank.rules.cube_ms, 2000);
        assert!(!others.is_empty());
        // Preserve the authored prize across solo pickups and a contested restart.
        items.bank.rules.cubes.fill([1e6; 3]);
        s.last.position = [1e4; 3];
        items.bank.rules.cubes[cube] = s.last.position;
        for attempt in 0..3 {
            if attempt != 0 {
                items.reset();
            }
            if attempt == 2 {
                let [x, y, z] = others[0].position.values();
                let radius = items.bank.rules.radius;
                assert!(radius > 0.);
                items.bank.rules.cubes[cube] = [x, z, -y];
                s.last.position = [x + radius / 2., z, -y];
            }
            assert!(items.game.cars[0].slot.is_none());
            assert_eq!(items.game.ready[cube], 0);
            let mut stats = Stats::default();
            for (now, count) in [(8, 0), (24, 1), (1992, 1), (2008, 1), (2024, 2)] {
                let before = items.game.rng;
                s.last.elapsed_ms = f64::from(now);
                items.step(&mut s, id, &others, true, &mut stats)?;
                for i in 1..=others.len() {
                    assert_eq!(items.game.capacity[i], 0);
                    assert!(items.game.cars[i].slot.is_none());
                }
                assert!(items.game.ready[cube] > items.game.step);
                assert_eq!(
                    items.game.cars[0].names().collect::<Vec<_>>(),
                    vec![expected.name(); count],
                    "{level} attempt={attempt} now={now}"
                );
                let event = items
                    .game
                    .events
                    .iter()
                    .find(|e| e.owner == 0 && e.outcome == Outcome::Pickup(cube as u32))
                    .map(|e| e.item);
                let delivered = matches!(now, 24 | 2024);
                assert_eq!(event, delivered.then_some(expected));
                assert_eq!(items.game.rng != before, delivered);
            }
            // A fresh contact at capacity consumes a draw but grants no item.
            let extra = (cube + 1) % items.bank.rules.cubes.len();
            assert_ne!(extra, cube);
            items.bank.rules.cubes[extra] = s.last.position;
            let rng = items.game.rng;
            let held = items.game.cars[0];
            s.last.elapsed_ms = 2040.;
            items.step(&mut s, id, &others, true, &mut stats)?;
            assert!(items.game.ready[extra] > items.game.step);
            assert_eq!(items.game.rng, rng);
            assert_eq!(items.game.cars[0], held);
            if attempt == 1 {
                // Restart between contact and delivery. The next attempt must
                // still have no item or draw on its first observation.
                items.bank.rules.cubes[extra] = [1e6; 3];
                continue;
            }
            s.last.elapsed_ms = 2056.;
            items.step(&mut s, id, &others, true, &mut stats)?;
            assert_ne!(items.game.rng, rng, "{level} attempt={attempt}");
            assert_eq!(items.game.cars[0], held);
            assert!(!items
                .game
                .events
                .iter()
                .any(|e| matches!(e.outcome, Outcome::Pickup(_))));
            items.bank.rules.cubes[extra] = [1e6; 3];
        }
    }
    Ok(())
}
