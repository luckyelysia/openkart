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

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_water_fly_target_hears_launch_once_before_approach() -> Result<(), String> {
    check_launch_sound(Item::WaterFly, 0, "/firing.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_rocket_target_hears_launch_once_before_approach() -> Result<(), String> {
    check_launch_sound(Item::Rocket, 2, "/shooting.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_snow_fly_target_hears_launch_once_before_approach() -> Result<(), String> {
    check_launch_sound(Item::SnowWaterFly, 0, "/firing.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_infected_fly_target_hears_launch_once_before_approach() -> Result<(), String> {
    check_launch_sound(Item::InfectedWaterFly, 0, "/firing.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_bomb_fly_target_hears_launch_once_before_approach() -> Result<(), String> {
    check_launch_sound(Item::WaterbombFly, 0, "/firing.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_bee_target_hears_launch_once_before_approach() -> Result<(), String> {
    check_launch_sound(Item::HoneyBee, 0, "/firing.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_gold_rocket_launch_motion_and_target_sound() -> Result<(), String> {
    check_launch_sound(Item::GoldRocket, 2, "/shooting.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_candy_rocket_launch_motion_and_target_sound() -> Result<(), String> {
    check_launch_sound(Item::CandyRocket, 2, "/shooting.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_fox_tail_rocket_launch_motion_and_target_sound() -> Result<(), String> {
    check_launch_sound(Item::FoxTailRocket, 2, "/shooting.ogg")
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_dino_egg_rocket_launch_motion_and_target_sound() -> Result<(), String> {
    check_launch_sound(Item::DinoEggRocket, 2, "/shooting.ogg")
}

#[cfg(feature = "desktop")]
fn check_launch_sound(item: Item, release: u32, clip: &str) -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for team in [false, true] {
        let converted_rocket = release != 0 && item != Item::Rocket;
        let sender = match item {
            _ if converted_rocket => {
                let mode = if team { "ItemTeam" } else { "ItemIndi" };
                ItemTables::load(&mut client, "village_R01", mode, None)?
                    .bonuses
                    .into_iter()
                    .find(|(_, bonus)| bonus.convert("rocket", 0) == item.name())
                    .map(|(kart, _)| kart)
                    .ok_or_else(|| format!("missing rocket conversion to {item:?}"))?
            }
            Item::Rocket | Item::WaterFly => 1,
            _ => ItemTables::water_fly_sender(&mut client, team, item)?,
        };
        let mut cars = field();
        let cube = if sender == 1 { [1e5; 3] } else { cars[1].pos };
        let mut load = |purpose| {
            RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1, sender, 1],
                &[cube],
                team,
                purpose,
            )
        };
        let rules = load(Purpose::Grid)?.rules;
        let mut media = load(Purpose::Display)?.media;
        media.focus = 0;
        if release != 0 || item == Item::WaterbombFly {
            cars[2].active = false;
        }
        if team {
            for (car, id) in cars.iter_mut().zip([1, 2, 2]) {
                car.team = Some(id);
            }
        }
        let mut state = if sender == 1 {
            let mut state = ItemState::for_grid([1, 2, 3], rules.cubes.len(), 42);
            state.cars[1].slot = Some(item);
            state
        } else {
            // Let the pack choose the draw and roll the conversion, including
            // vehicles with less than a guaranteed chance of upgrading.
            let mut picked = None;
            let base = if converted_rocket {
                "rocket"
            } else {
                "waterFly"
            };
            for seed in 1..10000 {
                let mut rng = seed;
                if rules.draws.choose(&mut rng, &cars, &cars[1]).0 != base {
                    continue;
                }
                let mut candidate = ItemState::for_grid([1, 2, 3], rules.cubes.len(), seed);
                candidate.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
                if !converted_rocket {
                    assert_eq!(candidate.cars[1].slot, Some(item));
                }
                if candidate.cars[1].slot == Some(item) {
                    picked = Some(candidate);
                    break;
                }
            }
            picked.ok_or_else(|| format!("missing pickup for {item:?}"))?
        };
        let first = if sender == 1 { 0 } else { 500u32.div_ceil(16) };
        for step in 1..first {
            state.tick_on_course(&rules, &cars, step * 16, step.into(), 0, &mut NoCourse)?;
            media.accept_view(state.presentation(), step * 16);
            media.cues.clear();
        }
        let mut warned = false;
        for step in 0..release + rules.defs[item.name()].use_ms.div_ceil(16) {
            let now = (step + first) * 16;
            cars[1].pressed = step == 0;
            cars[1].held = step < release;
            state.tick_on_course(&rules, &cars, now, (step + first).into(), 0, &mut NoCourse)?;
            let view = state.presentation();
            let current = |phase| {
                view.cues.iter().any(|cue| {
                    cue.item == Some(item)
                        && cue.owner == 1
                        && cue.target == 0
                        && cue.time == now
                        && cue.phase == phase
                })
            };
            assert_eq!(
                current("use"),
                step == release,
                "{item:?} {now} {:?}",
                view.cues
            );
            warned |= current("warn");
            media.accept_view(view, now);
            let cues = std::mem::take(&mut media.cues);
            if step == release {
                assert_eq!(cues, [item.name()], "team={team}");
                assert!(media.sounds[item.name()].ends_with(clip));
                if item == Item::WaterFly || converted_rocket {
                    assert_eq!(media.take_released(1).collect::<Vec<_>>(), [15]);
                }
            } else {
                assert!(cues.is_empty(), "team={team} now={now} cues={cues:?}");
            }
        }
        assert!(warned, "missing approach event, team={team}");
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

#[cfg(all(feature = "desktop", unix))]
#[test]
fn cold_subscription_skips_only_consumed_driver_actions_and_sounds() -> Result<(), String> {
    use crate::{
        authority::{Limits, Manifest},
        host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, VehicleId},
        session::{
            feed::{FieldUpdate, RaceFeed},
            live::DrivingInput,
            FieldStatus,
        },
        PreparedRace, Race,
    };

    struct Replay {
        manifest: Manifest,
        file: std::path::PathBuf,
        updates: std::vec::IntoIter<FieldUpdate>,
    }
    impl RaceFeed for Replay {
        fn item_teams(&self) -> bool {
            false
        }
        fn item_boxes(&self) -> Option<&[[f64; 3]]> {
            Some(&[])
        }
        fn manifest(&self) -> Option<&Manifest> {
            Some(&self.manifest)
        }
        fn driver_action_file(&self) -> Option<&Path> {
            Some(&self.file)
        }
        fn start(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn drive(&mut self, _: crate::session::Action) -> Result<(), String> {
            unreachable!()
        }
        fn reset(&mut self) -> Result<(), String> {
            unreachable!()
        }
        fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
            Ok(self.updates.next())
        }
    }

    let (dir, path) = crate::world_session::content::fixture();
    let mut prepared = PreparedRace::load_content(&path, "ring", "box", "pilot", None)?;
    let actions = dir.path().join("seat.actions");
    let sounds = actions.with_added_extension("sounds");
    let mut connect = |id, batches: &[(u32, u64)], serials: &[u64]| -> Result<Vec<_>, String> {
        let roster = Roster::new(
            RaceId(id),
            (0..2)
                .map(|slot| Entry {
                    slot,
                    participant: ParticipantId(u64::from(slot) + 1),
                    vehicle: VehicleId(u64::from(slot) + 1),
                })
                .collect(),
        )?;
        let mut grid = prepared.authority(
            roster,
            Policy {
                ahead: 2,
                hold_steps: 1,
            },
            Limits {
                loading_steps: 10,
                grace_steps: 60,
                first_finish_steps: None,
                finish_steps: 100,
            },
        )?;
        let mut manifest = grid.manifest().clone();
        grid.begin_loading(0)?;
        for entry in manifest.roster.entries() {
            grid.loaded(0, RaceId(id), entry.participant, &manifest)?;
        }
        manifest.rules.items = Some(crate::match_rules::ItemRules {
            revision: crate::match_rules::ITEM_REVISION,
            seed: 42,
            layout: crate::items::layout_digest(std::iter::empty()),
            digest: [0; 32],
        });
        let updates = batches
            .iter()
            .map(|&(step, last)| {
                // Before the first commit the grid holds zero-axis placeholder frames.
                for tick in grid.steps() + 1..=step {
                    grid.advance(RaceId(id), u64::from(tick), &[])?;
                }
                let mut view = ItemState::new(2, 0, 42).presentation();
                view.now = (step - 1) * 16;
                view.driver_actions = (1..=last)
                    .map(|serial| game::DriverAction {
                        serial,
                        time: (serial as u32 - 1) * 16,
                        slot: 1,
                        item: Item::WaterFly,
                        request: DriverRequest::Throw,
                    })
                    .collect();
                view.cues = view
                    .driver_actions
                    .iter()
                    .enumerate()
                    .map(|(i, action)| game::PhaseEvent {
                        serial: serials[i],
                        time: action.time,
                        owner: action.slot,
                        target: 0,
                        item: Some(action.item),
                        phase: "use".into(),
                        cast: Some(action.serial),
                        cloud_ms: None,
                        anchor: None,
                    })
                    .collect();
                Ok(FieldUpdate {
                    step,
                    frames: grid.frames().to_vec(),
                    receipt: None,
                    status: FieldStatus {
                        item_view: Some(view),
                        ..Default::default()
                    },
                })
            })
            .collect::<Result<Vec<_>, String>>()?
            .into_iter();
        let mut race = Race::load_content(&path, "ring", "box", "pilot", None)?;
        race.loadout.kart_item_id = Some(1);
        race.follow_field(
            2,
            Some(1),
            Replay {
                manifest,
                file: actions.clone(),
                updates,
            },
        )?;
        let feed = race.feed.as_mut().unwrap();
        assert!(feed.items.is_none());
        let mut media = display();
        media.focus = 1;
        media.sounds.insert("waterFly".into(), "launch.ogg".into());
        media.poses = vec![identity_mat4(); 2];
        feed.items = Some(media);
        feed.start()?;
        let mut input = DrivingInput::new(Default::default());
        let mut releases = Vec::new();
        while feed.poll(&mut input, None)?.is_some() {
            let media = feed.items.as_mut().unwrap();
            let motions = media.take_released(1).collect::<Vec<_>>();
            releases.push((motions, std::mem::take(&mut media.cues)));
        }
        Ok(releases)
    };
    let launch = || (vec![15], vec!["waterFly".to_owned()]);
    // The phase stream includes events unrelated to throws. A malformed
    // first baseline must not advance either display cursor.
    for serial in [0, u64::from(u32::MAX) + 1, u64::MAX] {
        assert_eq!(
            connect(42, &[(1, 1)], &[serial]).unwrap_err(),
            "Invalid field item presentation"
        );
    }
    for serials in [[7, 7], [8, 7]] {
        assert_eq!(
            connect(42, &[(2, 2)], &serials).unwrap_err(),
            "Invalid field item presentation"
        );
        assert!(!actions.exists() && !sounds.exists());
    }
    assert_eq!(connect(42, &[(1, 1)], &[7])?, [launch()]);
    assert!(actions.is_file() && sounds.is_file());
    // Cold reload at 48 ms. The first serial is still present in every baseline.
    assert_eq!(
        connect(42, &[(4, 1), (5, 2)], &[7, 8])?,
        [(vec![], vec![]), launch()]
    );
    assert_eq!(connect(42, &[(6, 3)], &[7, 8, 9])?, [launch()]);
    // A new race can reuse the exact sound serial just consumed above.
    assert_eq!(connect(43, &[(1, 1)], &[9])?, [launch()]);
    Ok(())
}

#[test]
fn opening_boost_and_earned_timer_bypass_pickup_conversions() -> Result<(), String> {
    use Item::*;
    for teams in [false, true] {
        for boost in [Booster, AnimalBooster] {
            let mut rules = test_rules(TimeBomb);
            rules.explicit_fly_actions = true;
            rules.karts[1] = 1;
            let bonus = rules.bonuses.entry(1).or_default();
            bonus.opening.push(boost);
            for item in [boost, TimeBomb] {
                bonus
                    .transforms
                    .insert(item.name().into(), ("shield".into(), 100));
            }
            // The use roll (89) would miss. The following reward roll (80) wins.
            bonus
                .firing
                .insert(boost.name().into(), ("timeBomb".into(), 81));
            let mut cars = field();
            for car in &mut cars {
                car.team = teams.then_some(car.slot % 2);
            }
            let mut state = ItemState::for_grid([1, 2, 3], 0, 73);
            state.grant_opening_items(&rules);
            let mut media = display();
            cars[1].pressed = true;
            cars[1].booster_ready = false;
            let tick = |state: &mut ItemState, cars: &[Racer], now: u32| {
                state.tick_on_course(&rules, cars, now, (now / 16).into(), 0, &mut NoCourse)
            };
            assert!(tick(&mut state, &cars, 0)?.is_empty());
            assert_eq!(state.cars[1].slot, Some(boost));
            assert_eq!((state.rng, state.awards), (1_135_414_548, 0));
            assert!(state.events.is_empty());
            media.accept_view(state.presentation(), 0);
            assert!(media.take_released(1).next().is_none());

            cars[1].booster_ready = true;
            let actions = tick(&mut state, &cars, 16)?;
            assert!(matches!(
                (boost, actions.as_slice()),
                (Booster, [Action::Boost(1, 2400)])
                    | (AnimalBooster, [Action::AnimalBoost(1, 3600)])
            ));
            assert_eq!(state.cars[1].names().collect::<Vec<_>>(), ["timeBomb"]);
            assert_eq!((state.rng, state.awards), (3_449_879_398, 1));
            media.accept_view(state.presentation(), 16);
            assert!(media.take_released(1).next().is_none());

            // A timer has its own deadline and does not require boost readiness.
            cars[1].booster_ready = false;
            assert!(tick(&mut state, &cars, 515)?.is_empty());
            assert_eq!(state.cars[1].slot, Some(TimeBomb));
            assert_eq!(state.rng, 3_449_879_398);
            media.accept_view(state.presentation(), 515);
            assert!(media.take_released(1).next().is_none());
            tick(&mut state, &cars, 516)?;
            assert_eq!(state.cars[1].slot, None);
            assert_eq!((state.rng, state.awards), (1_589_402_509, 1));
            media.accept_view(state.presentation(), 516);
            assert_eq!(media.take_released(1).collect::<Vec<_>>(), [15]);
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_missed_rockets_with_different_samples_keep_both_releases() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut load = |purpose| {
            RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![123, 1],
                &[[0.; 3], [0., 0., 10.]],
                teams,
                purpose,
            )
        };
        let rules = load(Purpose::Grid)?.rules;
        let mut screen = load(Purpose::Display)?.media;
        screen.focus = 0;
        let mut cars = [racer(0, 0.), racer(1, 30.)];
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
        }
        let bonus = &rules.bonuses[&123];
        for order in [
            [Item::GoldRocket, Item::Rocket],
            [Item::Rocket, Item::GoldRocket],
        ] {
            screen.reset();
            let seed = (1..=100_000)
                .find(|&seed| {
                    let mut rng = seed;
                    order.iter().all(|item| {
                        let (name, roll) = rules.draws.choose(&mut rng, &cars, &cars[0]);
                        name == "rocket" && bonus.convert(name, roll) == item.name()
                    })
                })
                .ok_or("no alternating rocket pair")?;
            let mut state = ItemState::for_grid([1, 2], 2, seed);
            for step in 0..=56u32 {
                let now = step * 16;
                cars[0].pos[2] = if step == 0 { 0. } else { 10. };
                cars[1].active = step < 32;
                cars[0].pressed = matches!(step, 34 | 50);
                cars[0].held = matches!(step,34..=35|50..=51);
                state.tick_on_course(&rules, &cars, now, step.into(), 0, &mut NoCourse)?;
                let view = state.presentation();
                if step == 33 {
                    assert_eq!(
                        view.slots[0].0,
                        [order[0].slot_id() as f64, order[1].slot_id() as f64, -1.]
                    );
                }
                screen.accept_view(view, now);
                let cues = std::mem::take(&mut screen.cues);
                if matches!(step, 36 | 52) {
                    let item = order[usize::from(step == 52)];
                    assert!(state
                        .events
                        .iter()
                        .any(|e| e.item == item && e.outcome == Outcome::Miss));
                    let key = format!("{}-misfire", item.name());
                    assert_eq!(cues, [key.clone()], "{teams} {step} {order:?}");
                    assert!(screen.sounds[&key].ends_with(&format!("/{}/misfire.ogg", item.name())));
                } else {
                    assert!(!cues.iter().any(|key| key.ends_with("-misfire")));
                }
            }
            cars[1].active = true;
        }
    }
    Ok(())
}
