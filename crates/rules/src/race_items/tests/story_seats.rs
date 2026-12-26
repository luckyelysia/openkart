use super::*;

fn race(count: usize, item: Item) -> (ItemState, ItemRules, Vec<Racer>) {
    let mut bank = test_rules(item);
    bank.karts.resize(count, 0);
    bank.gear.resize(count, Default::default());
    let cars = (0..count).map(|i| racer(i as u8, i as f64 * 10.)).collect();
    (ItemState::new(count, 0, 42), bank, cars)
}

#[test]
fn ninth_seat_crosses_cloud_without_aliasing_the_player() -> Result<(), String> {
    let (mut game, bank, mut cars) = race(9, Item::Cloud2);
    game.cars[1].slot = Some(Item::Cloud2);
    for now in [0, 1488, 1504, 3504] {
        cars[1].pressed = now == 0;
        cars[8].pos[2] = if now < 1504 { 11. } else { 9. };
        game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
        let view = game.presentation();
        assert_eq!(view.cloud_screen(8).is_some(), now == 1504);
        assert_eq!(view.cloud_screen(0), None);
        assert!(view.validate(9, now / 16 + 1, 0));
    }
    Ok(())
}

#[test]
fn smaller_fields_retain_eight_wire_columns_even_for_in_flight_clouds() -> Result<(), String> {
    for n in 1..=8 {
        let (mut game, bank, mut cars) = race(n, Item::Cloud2);
        game.cars[n - 1].slot = Some(Item::Cloud2);
        game.cars[n - 1].scan_until_ms = 2000;
        for now in [0, 1488, 1504, 3504, 32000] {
            cars[n - 1].pressed = now == 0;
            cars[0].pos[2] = if now < 1504 { 11. } else { 9. };
            game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
            let view = game.presentation();
            assert!(view.validate(n, now / 16 + 1, 0));
            let bytes = serde_json::to_vec(&view).unwrap();
            assert_eq!(serde_json::from_slice::<ItemView>(&bytes).unwrap(), view);
            let state = serde_json::to_value(&game).unwrap();
            let snapshot = serde_json::to_value(&view).unwrap();
            for key in ["allies", "capacity"] {
                assert_eq!(state[key].as_array().unwrap().len(), 8);
                assert_eq!(snapshot[key], state[key]);
            }
            for key in ["aims", "balloons"] {
                assert_eq!(snapshot[key].as_array().unwrap().len(), 8);
            }
            for key in ["slot_locks", "secondary_aims", "talismans", "pickups"] {
                assert!(snapshot.get(key).is_none());
            }
            if now < 1500 {
                assert_eq!(
                    state["casts"][0]["cloud"]["previous"]
                        .as_array()
                        .unwrap()
                        .len(),
                    8
                );
            }
        }
    }
    Ok(())
}

#[test]
fn last_story_bot_consumes_a_cube_without_drawing_or_stealing_the_next_box() -> Result<(), String> {
    let (mut game, mut bank, mut cars) = race(9, Item::Shield);
    cars[8].parameters = ItemParameters::STORY_NPC;
    bank.cubes = vec![cars[8].pos, cars[0].pos];
    bank.cube_ms = 3000;
    bank.draws = Draws::list(&["shield".into()]);
    game.ready = vec![0; 2];
    game.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
    assert!(game.ready.iter().all(|&t| t > 0));
    assert_eq!(game.cars[8].slot, None);
    assert_eq!(game.cars[0].slot, Some(Item::Shield));
    assert_eq!(game.events.len(), 1);
    assert_eq!(game.events[0].outcome, Outcome::Pickup(1));
    let view = game.presentation();
    let eaten = &view.cues[0];
    assert_eq!((eaten.owner, eaten.target, eaten.item), (8, 8, None));
    assert!(view.validate(9, 1, 2));
    Ok(())
}

#[test]
fn ninth_column_survives_projection_and_stays_out_of_rooms() -> Result<(), String> {
    let (mut game, bank, mut cars) = race(9, Item::Rocket);
    let before = game.clone();
    assert!(game
        .tick_on_course(&bank, &cars, 0, 0, 0, &mut NoCourse)
        .is_err());
    assert_eq!(game, before);
    cars[8].team = Some(1);
    cars[1].team = Some(1);
    cars[8].held = true;
    cars[8].pressed = true;
    game.cars[8].slot = Some(Item::Rocket);
    game.cars[8].scan_until_ms = 16;
    game.cars[0].slot = Some(Item::Shield);
    game.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
    let view = game.presentation();
    assert_eq!(view.allies[8], 0x102);
    assert_eq!(view.allies[1], 0x102);
    assert_eq!(view.allies[0], 1);
    assert_eq!(view.scan_mask, 0x100);
    assert_eq!(view.aiming_rockets, 0x100);
    assert!(view.scanned(0).is_none());
    assert!(!view.scanned(8).unwrap()[0].is_empty());
    assert!(view.validate(9, 1, 0));
    assert!(!view.validate(8, 1, 0));
    let encoded = serde_json::to_vec(&view).unwrap();
    assert_eq!(serde_json::from_slice::<ItemView>(&encoded).unwrap(), view);
    let mut broken = view.clone();
    broken.aims = Default::default();
    assert!(!broken.validate(9, 1, 0));
    let mut bad_mask = view;
    bad_mask.scan_mask |= 1 << 9;
    assert!(!bad_mask.validate(9, 1, 0));
    cars[8].pressed = false;
    cars[8].held = false;
    game.tick(&bank, &cars, 16, 1, 0, fixed_destination)?;
    let view = game.presentation();
    assert_eq!((view.scan_mask, view.aiming_rockets), (0, 0));
    Ok(())
}

#[test]
fn story_blast_hits_either_end_once_per_cast() -> Result<(), String> {
    for (first, second) in [(0, 8), (8, 0)] {
        let (mut game, bank, mut cars) = race(9, Item::WaterBomb);
        cars[2].pos = [100.; 3];
        game.cars[1].slot = Some(Item::WaterBomb);
        cars[1].pressed = true;
        game.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
        cars[1].pressed = false;
        for (now, target, mask) in [(1504, first, 1 << first), (1520, second, 0x101)] {
            cars[target].pos = [0., 0., 20.];
            game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
            let blast = game.casts.iter().find(|c| c.phase == "set").unwrap();
            assert_eq!(blast.contacts, mask);
            let hits: Vec<_> = game
                .events
                .iter()
                .filter(|e| e.outcome == Outcome::Hit)
                .map(|e| e.target)
                .collect();
            assert_eq!(hits, [target as u8]);
        }
    }
    Ok(())
}

#[test]
fn area_ufo_keeps_a_separate_last_child_and_expires_it() -> Result<(), String> {
    let (mut game, mut bank, mut cars) = race(9, Item::AreaUfo);
    let def = bank.defs.get_mut("areaUfo").unwrap();
    def.duration
        .extend([("area", 1000), ("bonus", 3000), ("post", 500)]);
    cars[7].distance = 100.;
    cars[8].pos = cars[7].pos;
    game.cars[1].slot = Some(Item::AreaUfo);
    cars[1].pressed = true;
    game.tick(&bank, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    for now in [1504, 1520, 2520] {
        game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
        let children: Vec<_> = game
            .casts
            .iter()
            .filter(|c| c.phase == "area")
            .map(|c| (c.target, c.end))
            .collect();
        if now == 2520 {
            assert!(children.is_empty());
        } else {
            assert_eq!(children, [(8, now + 1000)]);
        }
        if now == 1520 {
            cars[8].pos = [500.; 3];
        }
    }
    Ok(())
}

#[test]
fn last_bot_can_fire_from_second_and_be_targeted_in_first() -> Result<(), String> {
    for (player, bot, owner, target) in [(100., 90., 8, 0), (90., 100., 0, 8)] {
        let (mut game, bank, mut cars) = race(9, Item::WaterFly);
        for car in &mut cars[1..] {
            car.parameters = ItemParameters::STORY_NPC;
        }
        cars[0].distance = player;
        cars[8].distance = bot;
        if owner == 8 {
            // One command for the entire fleet. The last NPC has no inventory.
            game.story_ai = Some(StoryAi::new(4, false, "WaterFly"));
            game.rng = 1;
        } else {
            game.cars[0].slot = Some(Item::WaterFly);
        }
        for now in [8, 3016, 4520] {
            cars[0].pressed = owner == 0 && now == 3016;
            game.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
            if now != 8 {
                assert_eq!(game.events.len(), 1);
                let e = game.events[0];
                assert_eq!((e.owner, e.target), (owner, target));
                assert_eq!(
                    e.outcome,
                    if now == 3016 {
                        Outcome::Cast
                    } else {
                        Outcome::Hit
                    }
                );
            }
        }
        assert!(game.cars[target as usize].hit_until > game.step);
        assert_eq!(game.cars[owner as usize].hit_until, 0);
    }
    Ok(())
}
