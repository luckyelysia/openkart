use super::*;
use game::{test_fixtures::NoCourse, DriverRequest};

fn display() -> ItemMedia {
    ItemMedia {
        explicit_fly_actions: true,
        positions: vec![[0.; 3]; 3],
        ..Default::default()
    }
}

fn compare_throws(rules: &ItemRules, team: bool) -> Result<(), String> {
    use Item::*;
    let mut cars = field();
    if team {
        for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
            car.team = Some(team);
        }
    }
    let start = || ItemState::for_grid([1, 2, 3], rules.cubes.len(), 42);
    let mut passive = start();
    let mut active = start();
    cars[1].pressed = true;
    for (state, item) in [(&mut passive, WaterFly), (&mut active, Booster)] {
        state.cars[1].slot = Some(item);
        state.tick_on_course(rules, &cars, 0, 0, 0, &mut NoCourse)?;
    }
    let mut media = display();
    media.accept_view(passive.presentation(), 0);
    assert_eq!(media.take_released(1).collect::<Vec<_>>(), [15]);
    cars[1].pressed = false;
    let step = rules.defs[WaterFly.name()].use_ms.div_ceil(16);
    let now = step * 16;
    passive.tick_on_course(rules, &cars, now, step.into(), 0, &mut NoCourse)?;
    active.cars[0].slot = Some(TimeBomb);
    cars[0].pressed = true;
    active.tick_on_course(rules, &cars, now, step.into(), 0, &mut NoCourse)?;
    let converted = passive.presentation();
    assert!(converted.driver_actions.is_empty());
    assert_eq!(converted.cues.len(), 1);
    let cue = &converted.cues[0];
    assert_eq!(
        (cue.item, cue.owner, cue.target, cue.time, cue.serial, cue.cast),
        (Some(TimeBomb), 0, 0, now, 2, Some(u64::from(step) << 32))
    );
    let mut pressed = active.presentation();
    assert_eq!(pressed.driver_actions.len(), 1);
    let action = pressed.driver_actions[0];
    assert_eq!(
        (
            action.slot,
            action.item,
            action.request,
            action.time,
            action.serial
        ),
        (0, TimeBomb, DriverRequest::Throw, now, 1)
    );
    let mut first = display();
    first.accept_view(converted.clone(), now);
    assert!(first.released.iter().all(Vec::is_empty));
    let mut second = display();
    second.accept_view(pressed.clone(), now);
    assert_eq!(second.take_released(0).collect::<Vec<_>>(), [15]);
    pressed.driver_actions.clear();
    assert_eq!(pressed, converted);
    // A different pack or story retains its existing cue dispatch.
    let mut legacy = ItemMedia::default();
    legacy.accept_view(converted, now);
    assert_eq!(legacy.released[0], [15]);

    let mut idle = start();
    let mut miss = start();
    cars[0].pressed = false;
    idle.tick_on_course(rules, &cars, 0, 0, 0, &mut NoCourse)?;
    cars[2].pressed = true;
    miss.cars[2].slot = Some(WaterFly);
    miss.tick_on_course(rules, &cars, 0, 0, 0, &mut NoCourse)?;
    assert!(idle.events.is_empty());
    assert_eq!(miss.events[0].outcome, Outcome::Miss);
    let mut view = miss.presentation();
    let mut media = display();
    media.accept_view(idle.presentation(), 0);
    assert!(media.released.iter().all(Vec::is_empty));
    media.accept_view(view.clone(), 0);
    assert_eq!(media.released[2], [15]);
    assert_eq!(view.driver_actions.len(), 1);
    view.driver_actions.clear();
    assert_eq!(idle.presentation(), view);
    Ok(())
}

#[test]
fn identical_cues_require_distinct_driver_actions() -> Result<(), String> {
    let mut rules = test_rules(Item::WaterFly);
    rules.explicit_fly_actions = true;
    rules.defs.extend(test_rules(Item::TimeBomb).defs);
    rules
        .bonuses
        .entry(0)
        .or_default()
        .chance
        .insert("allflyToAllBomb".into(), 100);
    for team in [false, true] {
        compare_throws(&rules, team)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pack_fly_and_timer_driver_actions() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        let bank = RaceItems::field_for_grid(
            &mut client,
            "village_R01",
            vec![1174, 1, 1],
            &[[1e5; 3]],
            team,
            Purpose::Grid,
        )?;
        assert!(bank.rules.explicit_fly_actions && bank.media.explicit_fly_actions);
        compare_throws(&bank.rules, team)?;
    }
    Ok(())
}

#[test]
fn driver_actions_survive_gaps_focus_and_display_rebuild_until_retry() -> Result<(), String> {
    let mut rules = test_rules(Item::WaterFly);
    rules.explicit_fly_actions = true;
    let mut cars = field();
    cars[2].pressed = true;
    let mut state = ItemState::new(3, 0, 42);
    let mut views = vec![];
    for step in 0..2 {
        state.cars[2].slot = Some(Item::WaterFly);
        state.tick_on_course(&rules, &cars, step * 16, step.into(), 0, &mut NoCourse)?;
        views.push(state.presentation());
    }
    let mut media = display();
    media.spectator = true;
    media.accept_view(views[1].clone(), 250);
    assert_eq!(media.take_released(2).collect::<Vec<_>>(), [15, 15]);
    for focus in [2, 1, 0] {
        media.focus = focus;
        for view in &views {
            media.accept_view(view.clone(), view.now);
        }
    }
    assert!(media.released.iter().all(Vec::is_empty));
    let mut rebuilt = display();
    rebuilt.resume_from(&mut media);
    rebuilt.accept_view(views[1].clone(), 16);
    assert!(rebuilt.released.iter().all(Vec::is_empty));
    rebuilt.reset();
    rebuilt.accept_view(views[0].clone(), 251);
    rebuilt.accept_view(views[0].clone(), 0);
    assert!(rebuilt.released.iter().all(Vec::is_empty));
    rebuilt.reset();
    rebuilt.accept_view(views[0].clone(), 250);
    assert_eq!(rebuilt.released[2], [15]);
    Ok(())
}

#[test]
fn mixed_missiles_and_throws_keep_press_order() -> Result<(), String> {
    let mut rules = test_rules(Item::WaterFly);
    rules.explicit_fly_actions = true;
    rules.defs.extend(test_rules(Item::Rocket).defs);
    let mut cars = field();
    cars[2].pressed = true;
    for (items, expected) in [
        ([Item::WaterFly, Item::Rocket], [15, 17]),
        ([Item::Rocket, Item::WaterFly], [17, 15]),
    ] {
        let mut state = ItemState::new(3, 0, 42);
        for (step, item) in items.into_iter().enumerate() {
            state.cars[2].slot = Some(item);
            state.tick_on_course(
                &rules,
                &cars,
                step as u32 * 16,
                step as u64,
                0,
                &mut NoCourse,
            )?;
        }
        let mut media = display();
        media.accept_view(state.presentation(), 16);
        assert_eq!(media.released[2], expected);
    }
    Ok(())
}

#[test]
fn story_direct_fly_still_uses_the_npc_launch_cue_once() -> Result<(), String> {
    let mut state = ItemState::new(3, 0, 483);
    state.story_ai = Some(game::StoryAi::new(1, false, "WaterFly"));
    let cars = [racer(0, 20.), racer(1, 0.), racer(2, 10.)];
    let rules = test_rules(Item::WaterFly);
    for now in [8, 3009] {
        state.tick(
            &rules,
            &cars,
            now,
            u64::from(now / 16),
            0,
            fixed_destination,
        )?;
    }
    let view = state.presentation();
    assert!(view.driver_actions.is_empty());
    let mut media = ItemMedia {
        story: true,
        ..Default::default()
    };
    media.accept_view(view, 3009);
    assert_eq!(media.released[1], [15]);
    assert!(media.released[0].is_empty() && media.released[2].is_empty());
    Ok(())
}

#[test]
fn only_usable_ordinary_grid_presses_emit_actions() -> Result<(), String> {
    let mut rules = test_rules(Item::WaterFly);
    rules.explicit_fly_actions = true;
    let mut cars = field();
    for (active, pressed, cancel, mode) in [
        (true, false, false, game::ItemMode::Ordinary),
        (true, true, true, game::ItemMode::Ordinary),
        (false, true, false, game::ItemMode::Ordinary),
        (true, true, false, game::ItemMode::DeathMatchTeam),
        (true, true, false, game::ItemMode::CrossoverIndi),
    ] {
        rules.mode = mode;
        cars[2].active = active;
        cars[2].pressed = pressed;
        cars[2].cancel = cancel;
        let mut state = ItemState::new(3, 0, 42);
        state.cars[2].slot = Some(Item::WaterFly);
        state.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
        assert!(state.presentation().driver_actions.is_empty());
    }
    Ok(())
}

#[test]
fn a_booster_icon_disappearing_cannot_request_a_throw() {
    // 60 is display-only here. It has no playable Item variant.
    for id in [6., 31., 60.] {
        let mut view = ItemState::new(1, 0, 42).presentation();
        let mut media = display();
        view.slots[0].0[0] = id;
        media.accept_view(view.clone(), 0);
        view.slots[0].0[0] = -1.;
        media.accept_view(view, 16);
        assert!(media.released.iter().all(Vec::is_empty));
    }
}
