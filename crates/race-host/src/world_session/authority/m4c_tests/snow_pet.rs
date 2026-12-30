use super::*;

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn snow_bomb_checks_the_recipient_pet_at_the_threshold() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for team in [false, true] {
        let load = |pet, item: Item| {
            let mut race = PreparedRace::load_room_driver(
                data.as_ref(),
                "village_R01",
                "rudolf4",
                "bazzi",
                crate::RaceOptions {
                    mode: RaceMode::grid(true, team),
                    ..crate::RaceOptions::new(1)
                },
                crate::Region::Cn,
                Some(crate::RaceEquipmentSelection {
                    pet_id: Some(crate::EquipmentItem::Id(pet)),
                    ..Default::default()
                }),
            )?;
            race.session_for_grid(0, &mut [])?;
            let (spec, _) = race
                .0
                .legacy_mut()?
                .preparation
                .as_mut()
                .unwrap()
                .driving_fixture();
            spec["startItemId"] = item.item_id().into();
            Ok::<_, String>(race)
        };
        let drivers = if team {
            roster(2).with_teams(vec![1, 2])?
        } else {
            roster(2)
        };
        for (recipient, shooter) in [(178, 1), (1, 178)] {
            let mut primary = load(recipient, Item::Shield)?;
            primary.0.request_digests();
            // The two seeds in each pair align the random stream just before
            // contact. The shield press consumes a draw of its own.
            for (seed, shield, before, draw) in [
                (1_027_220_423, false, 18_026_106, 29),
                (8, true, 18_026_106, 29),
                (1_058_846_398, false, 3_124_883_205, 30),
                (27, true, 3_124_883_205, 30),
            ] {
                let mut world = primary.world_with_peers(
                    drivers.clone(),
                    POLICY,
                    Some("fixture".into()),
                    std::iter::once(load(shooter, Item::SnowBomb)),
                )?;
                world.enable_items(seed, vec![[1e5; 3]])?;
                let gear = &world.item_field.as_ref().unwrap().bank.gear;
                assert_eq!(
                    (gear[0].pet_snow_bomb, gear[1].pet_snow_bomb),
                    if recipient == 178 {
                        (Some(30), Some(0))
                    } else {
                        (Some(0), Some(30))
                    }
                );
                assert_eq!(gear[0].snow_pet_after_shield, recipient == 178);
                assert_eq!(gear[1].snow_pet_after_shield, shooter == 178);
                for _ in 0..210 {
                    world.advance(&[])?;
                }
                assert_eq!(world.items().unwrap().cars[0].slot, Some(Item::Shield));
                world.advance(&[tap(210, 2)])?;
                let bomb = world
                    .items()
                    .unwrap()
                    .casts
                    .iter()
                    .find(|c| c.item == Item::SnowBomb)
                    .ok_or("missing snow bomb")?;
                let blast = bomb.impact.div_ceil(crate::TICK_MS);
                let center = bomb.from;
                while world.steps() + 1 < blast {
                    world.advance(&[])?;
                }
                if shield {
                    world.advance(&[tap(u64::from(blast - 1), 1)])?;
                } else {
                    world.advance(&[])?;
                }
                let approach = world.grid.frames()[0].forward.map(|x| x * 4.);
                world.grid.contact_fixture(0, center, approach)?;
                assert_eq!(world.items().unwrap().rng, before);
                world.advance(&[])?;
                let state = world.items().unwrap();
                let events: Vec<_> = state
                    .events
                    .iter()
                    .filter(|e| e.item == Item::SnowBomb && e.target == 0)
                    .map(|e| e.outcome)
                    .collect();
                let view = state.presentation();
                let pet = recipient == 178 && draw == 29;
                let guards = |item| {
                    view.active
                        .iter()
                        .filter(|c| c.target == 0 && c.item == item && c.phase == "guard")
                        .map(|c| (c.at, c.until))
                        .collect::<Vec<_>>()
                };
                let interval = (view.now, view.now + 1000);
                assert_eq!(
                    guards(Item::Shield),
                    Vec::from_iter(shield.then_some(interval))
                );
                assert_eq!(
                    guards(Item::SnowBomb),
                    Vec::from_iter(pet.then_some(interval)),
                    "team={team} recipient={recipient} shield={shield} draw={draw}"
                );
                if pet {
                    assert_eq!(state.rng, 1_276_464_017);
                }
                assert_eq!(
                    events,
                    [if shield || pet {
                        Outcome::Blocked
                    } else {
                        Outcome::Hit
                    }]
                );
                assert_eq!(state.cars[0].shield_until, 0);
            }
        }
    }
    Ok(())
}
