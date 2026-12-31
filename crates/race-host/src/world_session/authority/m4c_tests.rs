use super::super::{
    items::{Item, Outcome},
    m1_world::*,
    m2_checkpoint::pilot,
};
use super::*;
use crate::{session::Action, InputEdge};
mod barricade_room;
mod guard_order_tests;
mod kart_rewards;
#[cfg(feature = "desktop")]
mod keyboard_queue;
mod rank_distance;
mod rank_room;
mod retired_objects;
mod room_cube_admission;
mod snow_pet;
mod use_controls;
mod water_pet_overlap;

fn tap(t: u64, i: u64) -> StepInput {
    StepInput::from_edges(
        RACE,
        ParticipantId(i),
        t,
        t,
        Action::default(),
        &[true, false].map(|down| InputEdge {
            action: crate::action::BOOST,
            down,
        }),
    )
    .unwrap()
}

fn item_field(
    bank: openkart_rules::race_items::ItemRules,
    cars: &[openkart_rules::race_items::Racer; 3],
) -> (super::super::items::Field, [RolloutFrame; 3]) {
    let frames = cars.each_ref().map(|car| RolloutFrame {
        position: car.pos,
        continuous_distance: car.distance,
        right: [1., 0., 0.],
        forward: [0., 0., 1.],
        up: [0., 1., 0.],
        ..Default::default()
    });
    for (car, frame) in cars.iter().zip(&frames) {
        assert_eq!(
            car.anchor,
            crate::item_media::kart_pose(frame.position, frame.right, frame.forward, frame.up)
        );
    }
    let field = super::super::items::Field {
        progress_fixture: None,
        seed: 42,
        bank,
        parameters: cars.iter().map(|car| car.parameters).collect(),
        balloons: vec![None; 3],
        motion: Default::default(),
    };
    (field, frames)
}

#[cfg(feature = "desktop")]
fn lightning_roster(ids: &[u64]) -> Roster {
    use crate::host::inputs::{Entry, VehicleId};
    Roster::new(
        RACE,
        ids.iter()
            .enumerate()
            .map(|(i, &id)| Entry {
                slot: i as u8,
                participant: ParticipantId(i as u64 + 1),
                vehicle: VehicleId(id),
            })
            .collect(),
    )
    .unwrap()
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn grid_lightning_hits_the_hud_leader_on_the_course() -> Result<(), String> {
    use crate::host::hud::ParticipantProgress;
    let mut race = load("village_R01")?;
    for ids in [[12, 41], [41, 12]] {
        let roster = lightning_roster(&ids);
        let mut world = race.world_session(roster.clone(), POLICY, None)?;
        world.enable_items(42, vec![[1e5; 3]])?;
        for _ in 0..210 {
            world.advance(&[])?;
        }
        let owner = ids.iter().position(|&id| id == 12).unwrap();
        world.items.as_mut().unwrap().cars[owner].slot = Some(Item::Thunderbolt);
        let position = world.grid.frames()[0].position;
        for i in 0..2 {
            world.grid.contact_fixture(i, position, [0.; 3])?;
        }
        let mut frames = world.advance(&[tap(210, owner as u64 + 1)])?.to_vec();
        assert_eq!(frames[0].grid_progress(), frames[1].grid_progress());
        crate::session::feed::bind_vehicle_ids(&mut frames, &roster);
        let ranks = ParticipantProgress::grid_ranks(&frames, 0, None, [false; 8]);
        let leader = ranks.iter().position(|&r| r == Some(1)).unwrap();
        assert_eq!(ids[leader], 41);
        let mut target = None;
        for _ in 0..200 {
            world.advance(&[])?;
            let state = world.items().unwrap();
            if let Some(hit) = state
                .events
                .iter()
                .find(|e| e.item == Item::Thunderbolt && e.outcome == Outcome::Hit)
            {
                target = Some(hit.target as usize);
                break;
            }
        }
        assert_eq!(target, Some(leader));
        assert!(world.items().unwrap().cars[leader].hit_until > u64::from(world.steps()));
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
fn lightning_hits_the_hud_leader_across_grid_and_camera_swaps() -> Result<(), String> {
    use super::super::items::{advance, ItemState};
    use crate::host::hud::ParticipantProgress;
    use openkart_rules::race_items::test_fixtures::{racer, test_rules, NoCourse};

    for ids in [[12, 41, 7], [41, 12, 7]] {
        let roster = lightning_roster(&ids);
        for (distance, leader) in [
            (1., 41),
            (1.0_f64.next_up(), 41),
            (f64::from(1.0_f32.next_up()), 12),
        ] {
            let mut bank = test_rules(Item::Thunderbolt);
            let def = bank.defs.get_mut(Item::Thunderbolt.name()).unwrap();
            def.use_ms = 500;
            def.duration
                .extend([("warn", 1000), ("pre", 600), ("special", 1000)]);
            let mut cars = [racer(0, 1.), racer(1, 1.), racer(2, 0.)];
            cars[ids.iter().position(|&id| id == 12).unwrap()].distance = distance;
            let (field, frames) = item_field(bank, &cars);
            let mut state =
                ItemState::for_grid(roster.entries().iter().map(|e| e.vehicle.0), 0, field.seed);
            let owner = ids.iter().position(|&id| id != leader).unwrap();
            state.cars[owner].slot = Some(Item::Thunderbolt);
            for step in [1, 101] {
                advance(
                    &mut state,
                    &field,
                    &roster,
                    &[tap(step, 1), tap(step, 2), tap(step, 3)],
                    &frames,
                    [true; 8],
                    0,
                    [false; 8],
                    &mut NoCourse,
                )?;
            }
            let hits = state
                .events
                .iter()
                .filter(|e| e.outcome == Outcome::Hit)
                .map(|e| ids[e.target as usize])
                .collect::<Vec<_>>();
            assert_eq!(hits, [leader]);
            for focus in 0..frames.len() {
                let mut projected = frames;
                crate::session::feed::bind_vehicle_ids(&mut projected, &roster);
                projected[..=focus].rotate_right(1);
                let ranks = ParticipantProgress::grid_ranks(&projected, focus, None, [false; 8]);
                let first = ranks.iter().position(|&r| r == Some(1)).unwrap();
                assert_eq!(
                    ids[first], hits[0],
                    "HUD vs hit, ids={ids:?}, focus={focus}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn room_escape_unlocks_before_the_next_tap() -> Result<(), String> {
    use super::super::items::advance;
    use openkart_rules::race_items::test_fixtures::{water_fly_hit, NoCourse};

    let (mut game, bank, cars) = water_fly_hit()?;
    let (field, frames) = item_field(bank, &cars);
    let roster = roster(3);
    game.cars[0].slot = Some(Item::WaterFly);
    let mut stunned = [false; 8];
    for step in [143, 144] {
        stunned[0] = step == 143;
        advance(
            &mut game,
            &field,
            &roster,
            &[tap(step, 1), tap(step, 2), tap(step, 3)],
            &frames,
            [true; 8],
            0,
            stunned,
            &mut NoCourse,
        )?;
        assert_eq!(game.cars[0].slot.is_some(), stunned[0]);
        assert_eq!(game.cars[0].hit_until != 0, stunned[0]);
    }
    assert_eq!(game.events[0].outcome, Outcome::Cast);
    Ok(())
}

#[test]
fn room_item_taps_respect_pickup_delay_and_the_receivers_boost_duration() -> Result<(), String> {
    use super::super::items::{advance, ItemState};
    use openkart_rules::race_items::{test_fixtures::*, Draws, ItemParameters};
    use openkart_simulation::race_driver::ItemReaction;

    let roster = roster(3);
    let cars = field();
    let mut bank = test_rules(Item::Booster);
    bank.draws = Draws::list(&[Item::Booster.name().into()]);
    bank.cubes.push(cars[1].pos);
    bank.cube_ms = 3000;
    let (mut field, mut frames) = item_field(bank, &cars);
    frames[1].item_booster_ready = true;
    field.parameters[1] = ItemParameters::new(1., 850., 0.)?;
    let mut state = ItemState::new(3, 1, field.seed);
    // The pickup is at step 1. Steps 32 and 33 are 496 and 512 ms later.
    for step in [1, 32, 33, 34] {
        let batch = [tap(step, 1), tap(step, 2), tap(step, 3)];
        let reactions = advance(
            &mut state,
            &field,
            &roster,
            &batch,
            &frames,
            [true; 8],
            0,
            [false; 8],
            &mut NoCourse,
        )?;
        let view = state.presentation();
        assert_eq!(view.pickups[1], (step == 32).then_some(6));
        assert_eq!(view.slots[1].0, [-1.; 3]);
        if step == 33 {
            assert!(matches!(
                reactions.as_slice(),
                [(1, ItemReaction::Boost { life_ms: 850 })]
            ));
        } else {
            assert!(reactions.is_empty());
        }
        let events: Vec<_> = state.events.iter().map(|e| (e.owner, e.outcome)).collect();
        match step {
            1 => assert_eq!(events, [(1, Outcome::Pickup(0))]),
            33 => assert_eq!(events, [(1, Outcome::Cast)]),
            _ => assert!(events.is_empty()),
        }
    }
    Ok(())
}

fn point(p: &mut PreparedRace, n: u8) -> Result<[f64; 3], String> {
    let mut w = p.world_session(roster(n), POLICY, None)?;
    for _ in 0..210 {
        w.advance(&[])?;
    }
    Ok(w.grid.frames()[0].position)
}
#[test]
#[ignore = "P3563"]
fn m4c_unique_pickup_respawn() -> Result<(), String> {
    let mut p = load("village_R01")?;
    for n in [2, 8] {
        let mut pos = point(&mut p, n)?;
        pos[0] += 10.;
        let mut w = p.world_session(roster(n), POLICY, None)?;
        w.enable_items(683, vec![pos])?;
        for _ in 0..210 {
            w.advance(&[])?;
        }
        for i in (0..n).rev() {
            w.grid.contact_fixture(i.into(), pos, [0.; 3])?;
        }
        let saved = w.checkpoint()?;
        assert_eq!(
            saved.header.rules.items.as_ref().unwrap().revision,
            crate::match_rules::ITEM_REVISION
        );
        let mut old = saved.clone();
        for revision in 0..crate::match_rules::ITEM_REVISION {
            old.header.rules.items.as_mut().unwrap().revision = revision;
            assert_eq!(
                w.restore(&old).unwrap_err(),
                "Incompatible rules.items.revision"
            );
        }
        for reverse in [false, true] {
            w.restore(&saved)?;
            let mut batch: Vec<_> = (1..=n).map(|i| tap(210, i.into())).collect();
            if reverse {
                batch.reverse();
            }
            w.advance(&batch)?;
            let s = w.items().unwrap();
            assert_eq!(s.events.len(), 1);
            assert_eq!(s.events[0].owner, 0);
            assert_eq!(s.cars[0].slot, Some(s.events[0].item));
            assert!(s.cars[1..].iter().all(|c| c.slot.is_none()));
            assert_eq!(s.ready, [335]);
        }
        for _ in 211..335 {
            w.advance(&[])?;
            assert!(w.items().unwrap().events.is_empty());
        }
        // Multi-slot karts may still collect a second item. Move the first
        // winner out of the respawn before testing participant 2.
        w.grid
            .contact_fixture(0, [pos[0] - 10., pos[1], pos[2]], [0.; 3])?;
        w.grid.contact_fixture(1, pos, [0.; 3])?;
        w.advance(&[])?;
        assert_eq!(w.items().unwrap().events[0].owner, 1);
    }
    Ok(())
}
#[test]
#[ignore = "P3563"]
fn m4c_shield_hit_reset_dnf() -> Result<(), String> {
    let mut p = load("village_R01")?;
    let pos = point(&mut p, 2)?;
    let mut a = p.authority(
        roster(2),
        POLICY,
        Limits {
            loading_steps: 20,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 50,
        },
    )?;
    let old = a.manifest.clone();
    // The scripted inventory below is ready immediately. Keep live cubes
    // off the racing line so neither driver inherits a pickup deadline.
    a.enable_items(683, vec![[1e5; 3]])?;
    assert!(a.manifest.validate(&old).is_err());
    super::m2_authority::start(&mut a)?;
    for t in 0..210 {
        a.advance(
            RACE,
            t + 3,
            &[
                super::m2_authority::neutral(RACE, t, 1),
                super::m2_authority::neutral(RACE, t, 2),
            ],
        )?;
    }
    a.world.grid.contact_fixture(1, pos, [0.; 3])?;
    a.advance(RACE, 213, &[])?;
    // Isolate the timing of a targeted attack from the rank lottery.
    let owner = a.frames()[0];
    a.world.grid.contact_fixture(
        1,
        std::array::from_fn(|k| owner.position[k] + owner.forward[k] * 12.),
        [0.; 3],
    )?;
    let inventory = &mut a.world.items.as_mut().unwrap().cars;
    inventory[0].slot = Some(Item::Rocket);
    inventory[1].slot = Some(Item::Shield);
    let before = a.checkpoint()?;
    for outcome in [Outcome::Blocked, Outcome::Hit, Outcome::Miss, Outcome::Miss]
        .into_iter()
        .enumerate()
    {
        let (branch, expected) = outcome;
        a.restore(&before)?;
        let mut batch = vec![tap(211, 1)];
        if branch == 0 {
            batch.push(tap(211, 2));
        }
        a.advance(RACE, 214, &batch)?;
        assert_eq!(a.items().unwrap().events[0].item, Item::Rocket);
        for t in 212..=305 {
            let mut inputs = vec![super::m2_authority::neutral(RACE, t, 1)];
            if branch != 3 || t < 301 {
                inputs.push(super::m2_authority::neutral(RACE, t, 2));
            }
            if t == 305 && branch == 2 {
                assert!(a.world.request_reset(ParticipantId(2))?);
            }
            a.advance(RACE, t + 3, &inputs)?;
        }
        assert_eq!(a.is_dnf(ParticipantId(2))?, branch == 3);
        let s = a.items().unwrap();
        assert_eq!(s.events.len(), 1);
        assert_eq!(s.events[0].outcome, expected);
        assert_eq!(s.cars[1].shield_until, 0);
        assert_eq!(s.cars[1].hit_until > 0, branch == 1);
        a.advance(RACE, 309, &[])?;
        assert!(a.items().unwrap().events.is_empty());
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn item_rooms_aim_guard_and_resolve_friendly_blasts() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut options = crate::RaceOptions::new(1);
        options.mode = if teams {
            crate::RaceMode::ItemTeam
        } else {
            crate::RaceMode::ItemSolo
        };
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "cotton5",
            "bazzi",
            options,
            crate::Region::Cn,
        )?;
        let mut roster = roster(4);
        if teams {
            roster = roster.with_teams(vec![1, 1, 2, 2])?;
        }
        let mut world = prepared.world_session(roster, POLICY, None)?;
        world.enable_items(42, vec![[1e5; 3]])?;
        for _ in 0..210 {
            world.advance(&[])?;
        }
        let origin = world.grid.frames()[0];
        assert_eq!(origin.phase, 2);
        let target = if teams { 2 } else { 1 };
        let defender = if teams { 3 } else { 1 };
        let defense = if teams { Item::Angel } else { Item::Shield };
        let state = world.items.as_mut().unwrap();
        // Stage the inventory. The room still handles all item input edges,
        // aiming, flight, collision checks, protection and item reactions.
        state.cars[0].slot = Some(Item::Rocket);
        state.cars[defender].slot = Some(defense);
        for (step, held, down) in [
            (210, true, Some(true)),
            (211, true, None),
            (212, false, Some(false)),
        ] {
            for (i, (ahead, side)) in [(0., 0.), (9., 0.), (16., 1.5), (-10., 0.)]
                .into_iter()
                .enumerate()
            {
                let position = std::array::from_fn(|j| {
                    origin.position[j] + ahead * origin.forward[j] + side * origin.right[j]
                });
                world.grid.contact_fixture(i, position, [0.; 3])?;
            }
            let edges = down.map(|down| {
                [InputEdge {
                    action: crate::action::BOOST,
                    down,
                }]
            });
            let input = StepInput::from_edges(
                RACE,
                ParticipantId(1),
                step,
                step,
                Action {
                    boost: held,
                    ..Default::default()
                },
                edges.as_ref().map_or(&[], |row| row.as_slice()),
            )?;
            world.advance(&[input])?;
            let state = world.items().unwrap();
            assert!(state.cars[0].slot.is_none());
            if held {
                assert_eq!(
                    state.presentation().aim(0),
                    Some(Some(target)),
                    "teams={teams} step={step}"
                );
                assert!(state.casts.is_empty());
            }
        }
        let rocket = &world.items().unwrap().casts[0];
        assert_eq!(
            (rocket.owner, rocket.target, rocket.item),
            (0, target, Item::Rocket)
        );
        let impact = u64::from(rocket.impact.div_ceil(crate::TICK_MS));
        while u64::from(world.steps()) < impact {
            world.advance(&[])?;
        }
        world.advance(&[tap(impact, defender as u64 + 1)])?;
        let state = world.items().unwrap();
        assert!(
            state.events.iter().any(|e| {
                e.owner == 0
                    && e.target == target as u8
                    && e.item == Item::Rocket
                    && e.outcome == Outcome::Blocked
            }),
            "teams={teams} {:?}",
            state.events
        );
        assert_eq!(state.cars[target].hit_until, 0);
        assert_eq!(state.cars[target].shield_expiry(), 0);
        if teams {
            assert!(state
                .casts
                .iter()
                .any(|c| c.item == defense && c.owner == defender && c.target == target));
        }

        let throw = u64::from(world.steps());
        world.items.as_mut().unwrap().cars[0].slot = Some(Item::WaterBomb);
        world.advance(&[tap(throw, 1)])?;
        let bomb = world
            .items()
            .unwrap()
            .casts
            .iter()
            .find(|c| c.item == Item::WaterBomb)
            .unwrap();
        let blast = bomb.impact.div_ceil(crate::TICK_MS);
        let center = bomb.from;
        while world.steps() < blast {
            world.advance(&[])?;
        }
        let approach = origin.forward.map(|axis| axis * 4.);
        for i in [1, 2] {
            world.grid.contact_fixture(i, center, approach)?;
        }
        world.advance(&[])?;
        let state = world.items().unwrap();
        let outcomes: Vec<_> = state
            .events
            .iter()
            .filter(|e| e.item == Item::WaterBomb)
            .map(|e| (e.owner, e.target, e.outcome))
            .collect();
        let other = if teams {
            Outcome::Blocked
        } else {
            Outcome::Hit
        };
        assert_eq!(
            outcomes,
            [(0, 1, Outcome::Hit), (0, 2, other)],
            "teams={teams}"
        );
        assert!(state.cars[1].hit_until > u64::from(blast));
        assert_eq!(state.cars[2].hit_until > u64::from(blast), !teams);
        // The grid must apply the hit to the vehicle, too. Only the kart
        // protected by its teammate's Angel keeps moving.
        assert_eq!(world.grid.frames()[1].velocity, [0.; 3]);
        assert_eq!(world.grid.frames()[2].velocity != [0.; 3], teams);
    }
    Ok(())
}

#[test]
fn m4c_team_scores() {
    for bad in [vec![1; 4], vec![0, 2, 2, 1], vec![1, 9, 1, 2], vec![1, 2]] {
        assert!(roster(4).with_teams(bad).is_err());
    }
    let mut finishers: Vec<_> = (0..8)
        .map(|slot| GateEvent {
            id: slot as u64,
            slot,
            step: 0,
            rank: Some(slot + 1),
            pass: openkart_simulation::race_driver::GatePass {
                gate: 0,
                lap: 1,
                t0: 0.,
                t1: 1.,
                fraction: 0.,
                finish: true,
            },
        })
        .collect();
    let four = roster(4).with_teams(vec![1, 2, 2, 1]).unwrap();
    let scores = teams::standings(&four, &finishers[..3], false).unwrap();
    assert_eq!(
        (scores[0].team_id, scores[0].points, scores[1].points),
        (2, 14, 10)
    );
    assert_eq!(TeamScore::winner(&scores), Some(2));
    let item_scores = teams::standings(&four, &finishers[..3], true).unwrap();
    assert_eq!(TeamScore::winner(&item_scores), Some(1));
    assert_eq!(item_scores, [scores[1].clone(), scores[0].clone()]);
    let eight = roster(8).with_teams(vec![2, 1, 1, 2, 2, 1, 1, 2]).unwrap();
    let individual = roster(8).with_teams((1..=8).collect()).unwrap();
    let table = teams::standings(&individual, &finishers, false).unwrap();
    assert_eq!(
        table.iter().map(|s| s.points).collect::<Vec<_>>(),
        [10, 8, 6, 5, 4, 3, 2, 1]
    );
    finishers.pop();
    let scores = teams::standings(&eight, &finishers, false).unwrap();
    assert_eq!(
        (scores[0].team_id, scores[0].points, scores[1].points),
        (2, 19, 19)
    );
    assert_eq!(TeamScore::winner(&scores), Some(2));
    for items in [true, false] {
        let dnf = teams::standings(&eight, &[], items).unwrap();
        assert_eq!(dnf.len(), 2);
        assert!(dnf.iter().all(|s| s.points == 0 && s.best_rank.is_none()));
        assert_eq!(TeamScore::winner(&dnf), None);
        assert!(teams::standings(&roster(4), &finishers[..3], items)
            .unwrap()
            .is_empty());
    }
    finishers[2].slot = 0;
    assert!(teams::standings(&eight, &finishers, false).is_err());
}

#[test]
#[ignore = "P3563"]
fn m4c_eight_combined_branches() -> Result<(), String> {
    let mut p = load("village_R01")?;
    let pos = point(&mut p, 8)?;
    let r = roster(8).with_teams(vec![1, 2, 1, 2, 1, 2, 1, 2])?;
    let mut a = p.authority(
        r,
        POLICY,
        Limits {
            loading_steps: 20,
            first_finish_steps: None,
            grace_steps: 10,
            finish_steps: 6000,
        },
    )?;
    a.enable_items(683, vec![pos])?;
    a.enable_car_contact()?;
    let m = a.manifest.clone();
    a.begin_loading(0)?;
    for i in 1..=8 {
        a.loaded(1, RACE, ParticipantId(i), &m)?;
    }
    let mut prior = [Action::default(); 8];
    let mut history = vec![];
    let mut branches = vec![];
    let mut shooter = 0;
    for t in 0..15000 {
        let previous = prior[shooter];
        let mut batch = pilot(&mut a.world, &mut prior, t)?;
        if t == 210 {
            let mut storage = [InputEdge::default(); 8];
            let mut edges = prior[shooter].edges(previous, &mut storage).to_vec();
            edges.extend([true, false].map(|down| InputEdge {
                action: crate::action::BOOST,
                down,
            }));
            batch[shooter] = StepInput::from_edges(
                RACE,
                ParticipantId(shooter as u64 + 1),
                t,
                t,
                prior[shooter],
                &edges,
            )?;
        }
        a.advance(RACE, t + 2, &batch)?;
        if t == 209 {
            let leader = a
                .frames()
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.continuous_distance.total_cmp(&b.continuous_distance))
                .unwrap()
                .0;
            shooter = (leader + 1) % 8;
            a.world.items.as_mut().unwrap().cars[shooter].slot = Some(Item::GuideRocket);
        }
        let state = a.items().unwrap();
        if t == 210 {
            assert_eq!(state.events[0].outcome, Outcome::Cast);
        }
        if t == 304 {
            assert_eq!(state.events[0].outcome, Outcome::Hit);
        }
        history.push((
            batch,
            a.frames().to_vec(),
            state.clone(),
            a.events().to_vec(),
            a.contact_events().to_vec(),
            a.world.finishers().to_vec(),
        ));
        if matches!(t, 209 | 210 | 304) || (branches.len() == 3 && a.world.finishers().len() == 1) {
            branches.push((history.len(), a.checkpoint()?));
        }
        if a.phase() == Phase::Settling {
            break;
        }
    }
    let result = a.pending().ok_or("Missing 8-car result")?;
    eprintln!(
        "finishers {} steps {} teams {:?}",
        result.finishers.len(),
        result.steps,
        result.teams
    );
    assert_eq!(branches.len(), 4);
    assert_eq!(result.finishers.len(), 8);
    assert_eq!(
        result.winning_team(),
        Some(result.manifest.roster.teams().unwrap()[result.finishers[0].slot as usize])
    );
    let mut store = MemoryResults::default();
    let receipt = store.commit(result.clone())?;
    assert_eq!(store.commit(result.clone())?, receipt);
    let mut invalid = (*result).clone();
    invalid.teams.reverse();
    assert!(MemoryResults::default().commit(Arc::new(invalid)).is_err());
    let mut invalid = (*result).clone();
    invalid.teams[0].points += 1;
    assert!(MemoryResults::default().commit(Arc::new(invalid)).is_err());
    assert_eq!(result.teams.iter().map(|s| s.points).sum::<u8>(), 39);
    assert!(a.restore(&branches[0].1).is_err());
    // Consume the settled authority. Only its underlying world may branch.
    let mut world = a.world;
    for (start, saved) in branches {
        let original = world.checkpoint()?;
        for field in 0..7 {
            let mut bad = saved.clone();
            let state = bad.items.as_mut().unwrap();
            match field {
                0 => state.rng ^= 1,
                1 => state.ready[0] = u64::MAX,
                2 => state.cars[0].shield_until = u64::MAX,
                3 => state.last_resolved = Some(u64::MAX),
                4 => bad.teams[0].points += 1,
                5 => state.awards ^= 1,
                _ => {
                    if let Some(event) = state.events.first_mut() {
                        event.id ^= 1
                    } else {
                        state.cars.clear()
                    }
                }
            }
            assert!(world.restore(&bad).is_err());
            assert_eq!(world.steps(), original.grid.steps());
            assert_eq!(world.items(), original.items.as_ref());
            assert_eq!(world.grid.frames(), history.last().unwrap().1);
            assert_eq!(world.finishers(), result.finishers);
        }
        world.restore(&saved)?;
        for (inputs, frames, state, gates, contacts, ranks) in &history[start..] {
            let mut reversed = inputs.clone();
            reversed.reverse();
            assert_eq!(world.advance(&reversed)?, frames);
            assert_eq!(world.items(), Some(state));
            assert_eq!(world.gate_events(), gates);
            assert_eq!(world.contact_events(), contacts);
            assert_eq!(world.finishers(), ranks);
        }
        assert_eq!(world.checkpoint()?.teams, result.teams);
    }
    world.items.as_mut().unwrap().cars[0].slot = Some(Item::Shield);
    let t = u64::from(world.steps());
    let input = StepInput::from_edges(
        RACE,
        ParticipantId(1),
        t,
        t,
        prior[0],
        &[true, false].map(|down| InputEdge {
            action: crate::action::BOOST,
            down,
        }),
    )?;
    world.advance(&[input])?;
    assert!(world.items().unwrap().events.is_empty());
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4c_impact_after_finish_and_contact_order() -> Result<(), String> {
    let mut p = load("village_R01")?;
    let mut w = p.world_session(roster(2), POLICY, Some("items".into()))?;
    w.enable_car_contact()?;
    w.enable_items(683, vec![[1e5; 3]])?;
    let mut prior = [Action::default()];
    let mut history = vec![];
    let mut recent = std::collections::VecDeque::new();
    for t in 0..12000 {
        if t > 200 {
            recent.push_back(w.checkpoint()?);
            if recent.len() > 94 {
                recent.pop_front();
            }
        }
        let batch = pilot(&mut w, &mut prior, t)?;
        w.advance(&batch)?;
        history.push(batch);
        if !w.finishers().is_empty() {
            break;
        }
    }
    assert_eq!(w.finishers().len(), 1);
    let finish = w.finishers()[0];
    w.restore(&recent[0])?;
    w.items.as_mut().unwrap().cars[1].slot = Some(Item::GuideRocket);
    let mut batch = history[w.steps() as usize].clone();
    batch.push(tap(w.steps().into(), 2));
    w.advance(&batch)?;
    assert_eq!(w.items().unwrap().events[0].target, 0);
    for batch in &history[w.steps() as usize..] {
        w.advance(batch)?;
    }
    assert_eq!(w.finishers(), [finish]);
    w.advance(&[])?;
    assert_eq!(w.items().unwrap().events[0].outcome, Outcome::Miss);
    assert_eq!(w.items().unwrap().cars[0].hit_until, 0);

    w.restore(recent.back().unwrap())?;
    closing_pair(&mut w)?;
    w.items.as_mut().unwrap().cars[1].slot = Some(Item::Shield);
    let mut batch = history.last().unwrap().clone();
    batch.push(tap(w.steps().into(), 2));
    w.advance(&batch)?;
    assert_eq!(w.finishers(), [finish]);
    assert_eq!(w.contact_events().len(), 1);
    assert_eq!(
        w.items().unwrap().events[0].id,
        w.contact_events()[0].id + 1
    );
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn full_contact_hides_cube_until_follower_can_collect() -> Result<(), String> {
    use crate::item_media::RaceItems;
    let mut p = load("village_R01")?;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let start = point(&mut p, 2)?;
    let mut stage = start;
    stage[0] -= 10.;
    let mut pos = start;
    pos[0] += 10.;
    let boxes = [stage, stage, pos];
    for teams in [false, true] {
        let mut r = roster(2);
        if teams {
            r = r.with_teams(vec![1, 2])?;
        }
        let mut w = p.world_session(r, POLICY, None)?;
        w.enable_items(938, boxes.to_vec())?;
        for _ in 0..210 {
            w.advance(&[])?;
        }
        // The first two placements share a contact pass. A second visit
        // must not be necessary to grant the second slot, even after rewind.
        let start_of_contact = w.checkpoint()?;
        w.grid.contact_fixture(0, stage, [0.; 3])?;
        w.advance(&[])?;
        let first = w.items().unwrap().clone();
        assert_eq!(first.cars[0].names().count(), 2);
        assert_eq!(first.events.len(), 2);
        assert_eq!(first.events[0].outcome, Outcome::Pickup(0));
        assert_eq!(first.events[1].outcome, Outcome::Pickup(1));
        assert!(first.presentation().validate(2, 211, boxes.len()));
        w.restore(&start_of_contact)?;
        w.grid.contact_fixture(0, stage, [0.; 3])?;
        w.advance(&[])?;
        assert_eq!(w.items().unwrap(), &first);
        w.advance(&[])?;
        let before = w.checkpoint()?;
        let full = w.items().unwrap();
        assert_eq!(full.cars[0].names().count(), 2);
        let inventory = full.cars.clone();
        let rng = full.rng;
        let mut history = vec![];
        for focus in 0..2 {
            w.restore(&before)?;
            let mut media =
                RaceItems::field(&mut client, "village_R01", "dragonSaberX", 2, &boxes, teams)?
                    .media;
            media.focus = focus;
            let initial = w.items().unwrap().presentation();
            media.accept_view(initial.clone(), initial.now);
            media.cues.clear();
            for t in 212..=337 {
                match t {
                    212 => w.grid.contact_fixture(0, pos, [0.; 3])?,
                    213 => {
                        w.grid.contact_fixture(0, start, [0.; 3])?;
                        w.grid.contact_fixture(1, pos, [0.; 3])?;
                    }
                    270 if focus == 1 => {
                        // Resume after the short sound cue has expired.
                        let mid = w.checkpoint()?;
                        w.advance(&[])?;
                        w.restore(&mid)?;
                    }
                    336 | 337 => w.grid.contact_fixture(1, pos, [0.; 3])?,
                    _ => (),
                }
                w.advance(&[])?;
                let state = w.items().unwrap();
                let view = state.presentation();
                if focus == 0 {
                    history.push(view.clone());
                } else {
                    assert_eq!(view, history[t - 212]);
                }
                if t < 337 {
                    assert_eq!(state.cars, inventory);
                    assert_eq!(state.rng, rng);
                    assert!(state.events.is_empty());
                    assert_eq!(state.ready[2], 337);
                } else {
                    assert_eq!(state.events.len(), 1);
                    assert_eq!(state.events[0].owner, 1);
                    assert_eq!(state.events[0].outcome, Outcome::Pickup(2));
                    assert_eq!(state.cars[1].slot, Some(state.events[0].item));
                }
                if t == 212 {
                    assert!(view.validate(2, 213, boxes.len()));
                    let mut bad = view.clone();
                    let cue = bad.cues.last_mut().unwrap();
                    assert_eq!(cue.item, None);
                    cue.phase = "hit".into();
                    assert!(!bad.validate(2, 213, boxes.len()));
                    media.accept_view(view.clone(), view.now);
                    media.accept_view(view.clone(), view.now);
                    assert!(media.placement("cube", 2, view.now).is_none());
                    assert!(media.placement("eaten", 2, view.now).is_some());
                    assert_eq!(media.cues.len(), usize::from(focus == 0));
                } else if t == 270 {
                    media.cues.clear();
                    media.accept_view(view.clone(), view.now);
                    assert!(media.cues.is_empty());
                    assert!(media.placement("cube", 2, view.now).is_none());
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn room_ground_trap_release() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (kart, item, offsets) in [
        ("dragonSaberX", Item::Banana, &[0.][..]),
        ("spinteacupV1", Item::Banana, &[0.][..]),
        ("gorillaX", Item::BigBanana, &[0.][..]),
        ("drmad5", Item::Mine, &[0., 6., -6.][..]),
        ("panda13", Item::WaterMine, &[3., -3.][..]),
        ("chicken2", Item::EggMine, &[0., 6., -6.][..]),
        ("chicken3", Item::GoldEggMine, &[0., 6., -6.][..]),
        ("duck3", Item::DuckMine, &[0., 6., -6.][..]),
        ("SteamIV1", Item::CogWheelMine, &[0., 6., -6.][..]),
        ("skunaV1", Item::SpringMine, &[0., 6., -6.][..]),
    ] {
        let mut p = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            kart,
            "bazzi",
            crate::RaceOptions::new(1),
            crate::Region::Cn,
        )?;
        for teams in [false, true] {
            let owner = usize::from(teams);
            let mut r = roster(2);
            if teams {
                r = r.with_teams(vec![1, 2])?;
            }
            let mut w = p.world_session(r, POLICY, None)?;
            // The leader draws a banana. Only the registered kart converts it.
            w.enable_items(1, vec![[144.65, 27., -539.]])?;
            // The pickup can occur just before step 300. Wait 32 ticks
            // (512 ms) for inventory readiness before testing trap timing.
            let fire = 300 + 32;
            let drive = |t: u64| {
                let action = |step| Action {
                    forward: (210..300).contains(&step),
                    boost: step == fire,
                    ..Default::default()
                };
                let mut edges = [InputEdge::default(); 8];
                StepInput::from_edges(
                    RACE,
                    ParticipantId(owner as u64 + 1),
                    t,
                    t,
                    action(t),
                    action(t).edges(action(t.saturating_sub(1)), &mut edges),
                )
                .unwrap()
            };
            for t in 0..300 {
                w.advance(&[drive(t)])?;
            }
            assert_eq!(
                w.items().unwrap().cars[owner].slot,
                Some(item),
                "{kart} {owner} {:?}",
                w.grid.frames()[owner].position
            );
            for t in 300..fire {
                w.advance(&[drive(t)])?;
            }
            let saved = w.checkpoint()?;
            if matches!(item, Item::Banana | Item::BigBanana) {
                // No road within the launch ray: spend the slot without a floating trap.
                let mut high = w.grid.frames()[owner].position;
                high[1] += 150.;
                w.grid.contact_fixture(owner, high, [0.; 3])?;
                w.advance(&[drive(fire)])?;
                assert!(w.grid.frames()[owner].position[1] > 150.);
                let state = w.items().unwrap();
                assert!(state.cars[owner].slot.is_none());
                assert!(state.casts.is_empty() && state.events.is_empty());
                w.restore(&saved)?;
            }
            // Put the owner back on the first site before arming and on
            // each protected step. Other sites in the spread must survive.
            let first = fire + if item == Item::BigBanana { 94 } else { 32 };
            for t in fire..=first {
                if t >= fire + 31 {
                    let position = w.items().unwrap().casts[0].from;
                    w.grid.contact_fixture(owner, position, [0.; 3])?;
                }
                w.advance(&[drive(t)])?;
                let s = w.items().unwrap();
                let contacts = s
                    .events
                    .iter()
                    .filter(|e| {
                        e.owner as usize == owner
                            && e.target as usize == owner
                            && matches!(e.outcome, Outcome::Hit | Outcome::Blocked)
                    })
                    .count();
                assert_eq!(
                    contacts,
                    usize::from(t == first),
                    "{kart} {teams} {t} {:?}",
                    s.events
                );
                if t == first {
                    if kart == "spinteacupV1" {
                        assert_eq!(s.events[0].outcome, Outcome::Blocked);
                        assert_eq!(s.cars[owner].slot, Some(Item::GuideRocket));
                    }
                    assert_eq!(
                        s.presentation()
                            .active
                            .iter()
                            .filter(|a| a.phase == "set")
                            .count(),
                        offsets.len() - 1
                    );
                }
            }
            w.restore(&saved)?;
            let mut history = vec![];
            for replay in [false, true] {
                if replay {
                    w.restore(&saved)?;
                }
                for elapsed in 0..=45 {
                    let t = fire + elapsed;
                    if elapsed == 44 && item == Item::Banana {
                        // Within reach of the old rear offset, outside the actual radius.
                        let mut behind = w.items().unwrap().casts[0].from;
                        behind[2] += 3.;
                        w.grid.contact_fixture(1 - owner, behind, [0.; 3])?;
                    }
                    if elapsed == 45 {
                        let site = w.items().unwrap().casts.last().unwrap().from;
                        w.grid.contact_fixture(1 - owner, site, [0.; 3])?;
                    }
                    w.advance(&[drive(t)])?;
                    let s = w.items().unwrap();
                    let v = s.presentation();
                    if replay {
                        assert_eq!(history[elapsed as usize], v);
                    } else {
                        history.push(v.clone());
                    }
                    if elapsed == 0 {
                        assert!(s.cars[owner].slot.is_none());
                        assert_eq!(v.cues.iter().filter(|c| c.phase == "use").count(), 1);
                        assert_eq!(s.events.len(), offsets.len());
                        assert_eq!(v.active.len(), offsets.len());
                        assert!(s.events.iter().all(|e| e.outcome == Outcome::Cast
                            && e.owner as usize == owner
                            && e.item == item));
                        let frame = &w.grid.frames()[owner];
                        for (idx, (&distance, site)) in offsets.iter().zip(&v.active).enumerate() {
                            assert_eq!(site.cast, s.events[idx].id);
                            assert_eq!(site.at, v.now);
                            assert_eq!(site.until, v.active[0].until);
                            assert_eq!(site.phase, "use");
                            let lateral: f64 = (0..3)
                                .map(|a| (site.from[a] - frame.position[a]) * frame.right[a])
                                .sum();
                            assert!((lateral - distance).abs() < 0.01);
                            if item == Item::Banana {
                                let [x, y, z] = frame.up;
                                assert_eq!(s.casts[idx].mine_up, Some([x, -z, y]));
                            }
                            if matches!(item, Item::Banana | Item::BigBanana) {
                                // A banana lands vertically under the release pose.
                                for axis in [0, 2] {
                                    assert!(
                                        (site.from[axis] - frame.position[axis]).abs() < 0.01,
                                        "{kart} {:?} {:?}",
                                        site.from,
                                        frame.position
                                    );
                                }
                            }
                        }
                    } else if elapsed == 16 && offsets.len() == 3 {
                        // During Use the rendered mines rise from a common
                        // point while their armed positions stay fixed.
                        for (idx, site) in v.active.iter().enumerate() {
                            let pose = site.ground.unwrap();
                            assert!(pose[14] > site.from[1] + 2.);
                            assert_ne!(&pose[..12], &history[0].active[idx].ground.unwrap()[..12]);
                        }
                    } else if elapsed >= 44 {
                        assert!(v
                            .active
                            .iter()
                            .filter(|a| a.phase == "set")
                            .all(|a| a.ground.is_some() == (item != Item::WaterMine)));
                        let remaining = v
                            .active
                            .iter()
                            .filter(|a| a.item == item && a.phase == "set")
                            .count();
                        assert_eq!(remaining, offsets.len() - usize::from(elapsed == 45));
                        if elapsed == 45 {
                            if kart == "spinteacupV1" {
                                assert_eq!(s.cars[1 - owner].slot, Some(Item::GuideRocket));
                                assert!(s.cars[owner].slot.is_none());
                            }
                            assert!(s.events.iter().any(|e| e.target as usize != owner
                                && matches!(e.outcome, Outcome::Hit | Outcome::Blocked)));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn advance_pair(
    a: &mut Authority,
    t: u64,
    held: impl Fn(u64, u64) -> Action,
) -> Result<(), String> {
    let race = a.manifest().roster.race();
    let inputs = [1, 2].map(|id| {
        let current = held(id, t);
        let previous = held(id, t.saturating_sub(1));
        let mut edges = [InputEdge::default(); 8];
        StepInput::from_edges(
            race,
            ParticipantId(id),
            t,
            t,
            current,
            current.edges(previous, &mut edges),
        )
        .unwrap()
    });
    a.advance(race, t + 3, &inputs)
}

#[test]
#[ignore = "P3563"]
fn ice_banana_in_mixed_rooms() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (track, kart, expected) in [
        ("ice_I01", "rudolf1", Outcome::Blocked),
        ("ice_I01", "waveX", Outcome::Hit),
        ("village_R01", "rudolf1", Outcome::Hit),
        ("ice_I01", "rabbit2", Outcome::Blocked),
        ("village_R01", "rabbit2", Outcome::Blocked),
    ] {
        let load = |id: &str| {
            PreparedRace::load(
                data.as_ref(),
                track,
                id,
                "bazzi",
                crate::RaceOptions::new(1),
                crate::Region::Cn,
            )
        };
        let mut owner = load("DolphintubeXUN")?;
        for teams in [false, true] {
            let mut r = roster(2);
            if teams {
                r = r.with_teams(vec![1, 2])?;
            }
            let mut a = owner.authority_with_peers(
                r,
                POLICY,
                Limits {
                    loading_steps: 20,
                    first_finish_steps: None,
                    grace_steps: 4,
                    finish_steps: 50,
                },
                std::iter::once(load(kart)),
            )?;
            // Use the opening slot and drive across the placed banana.
            // Keep pickups off the racing line so only the kart can defend.
            a.enable_items(42, vec![[1e5; 3]])?;
            super::m2_authority::start(&mut a)?;
            let held = |id, n| Action {
                forward: n >= if id == 1 { 210 } else { 313 },
                right: id == 1 && (258..263).contains(&n),
                boost: id == 1 && n == 304,
                ..Default::default()
            };
            for t in 0..304 {
                advance_pair(&mut a, t, held)?;
            }
            assert_eq!(a.items().unwrap().cars[0].slot, Some(Item::Banana));
            let saved = a.checkpoint()?;
            let mut history = vec![];
            for replay in [false, true] {
                if replay {
                    a.restore(&saved)?;
                }
                let mut outcomes = vec![];
                for t in 304..470 {
                    advance_pair(&mut a, t, held)?;
                    let state = a.items().unwrap();
                    if state.events.iter().any(|e| {
                        e.item == Item::Banana && e.target == 1 && e.outcome == Outcome::Blocked
                    }) {
                        assert!(state.presentation().active.iter().any(|v| {
                            v.item == Item::Banana && v.target == 1 && v.phase == "eat"
                        }));
                    }
                    outcomes.extend(
                        state
                            .events
                            .iter()
                            .filter(|e| e.item == Item::Banana && e.target == 1 && e.owner == 0)
                            .map(|e| e.outcome),
                    );
                    if replay {
                        assert_eq!(state, &history[(t - 304) as usize]);
                    } else {
                        history.push(state.clone());
                    }
                }
                assert_eq!(outcomes, [expected], "{track} {kart} teams={teams}");
            }
        }
    }
    Ok(())
}

fn water_fly_driver(teams: bool, kart: &str, pet: Option<u16>) -> Result<PreparedRace, String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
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
        Some(crate::RaceEquipmentSelection {
            pet_id: pet.map(crate::EquipmentItem::Id),
            ..Default::default()
        }),
    )
}

fn water_fly_room(
    teams: bool,
    owner: &mut PreparedRace,
    target: PreparedRace,
) -> Result<Authority, String> {
    let mut r = roster(2);
    if teams {
        r = r.with_teams(vec![1, 2])?;
    }
    let mut a = owner.authority_with_peers(
        r,
        POLICY,
        Limits {
            loading_steps: 20,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 50,
        },
        std::iter::once(Ok(target)),
    )?;
    a.enable_items(
        if teams { 841 } else { 553 },
        vec![
            [146.5, 27., -529.],
            [146.5, 27., -533.],
            [142.5, 27., -539.],
            [142.5, 27., -543.],
        ],
    )?;
    Ok(a)
}

fn first_water_fly_contact(a: &mut Authority) -> Result<(u64, u32, u32, Outcome), String> {
    super::m2_authority::start(a)?;
    // The leader keeps both shields in inventory. Fire only the first fly.
    let mut cast = None;
    let mut contact = None;
    for t in 0..520 {
        let before = a.items().unwrap().rng;
        advance_pair(a, t, |id, n| Action {
            forward: n >= if id == 1 { 204 } else { 195 },
            boost: id == 1 && n == 313,
            ..Default::default()
        })?;
        let state = a.items().unwrap();
        for event in &state.events {
            if event.item != Item::WaterFly || event.owner != 0 || event.target != 1 {
                continue;
            }
            match event.outcome {
                Outcome::Cast => cast = Some(event.id),
                Outcome::Hit | Outcome::Blocked => {
                    assert!(cast.is_some());
                    assert_eq!(event.cast, cast);
                    contact = Some((t, before, state.rng, event.outcome));
                }
                _ => (),
            }
        }
        if contact.is_some() {
            break;
        }
    }
    contact.ok_or_else(|| "Expected a water-fly contact on the peer".into())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_water_fly_draws_for_equipped_pets_even_without_a_defense_entry() -> Result<(), String> {
    for teams in [false, true] {
        let mut owner = water_fly_driver(teams, "chariotX", None)?;
        let mut samples = vec![];
        // No pet, a pet without water-fly defense, and an explicit zero.
        for pet in [None, Some(1), Some(178)] {
            let mut a = water_fly_room(teams, &mut owner, water_fly_driver(teams, "waveX", pet)?)?;
            let gear = &a.world.item_field.as_ref().unwrap().bank.gear;
            assert_eq!(gear[0].pet_water_fly, None);
            assert_eq!(gear[1].pet_devil.is_some(), pet.is_some());
            let (tick, before, after, outcome) = first_water_fly_contact(&mut a)?;
            assert_eq!(outcome, Outcome::Hit);
            samples.push((tick, before, after));
        }
        let [bare, missing, zero] = samples[..] else {
            unreachable!()
        };
        assert_eq!((bare.0, bare.1), (zero.0, zero.1));
        assert_ne!(bare.2, zero.2, "teams={teams}");
        assert_eq!(missing, zero, "teams={teams}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_kart_fly_equipment() -> Result<(), String> {
    for teams in [false, true] {
        let mut owner = water_fly_driver(teams, "chariotX", None)?;
        // The contact rolls are 35 in solo and 89 in teams.
        for (kart, id, rate) in [
            ("kitty4", 432, None),
            ("pig7", 487, Some(20)),
            ("magmaV1", 1497, Some(80)),
        ] {
            let mut a = water_fly_room(teams, &mut owner, water_fly_driver(teams, kart, None)?)?;
            let bank = &a.world.item_field.as_ref().unwrap().bank;
            assert_eq!(bank.karts[1], id);
            assert_eq!(bank.bonuses[&id].chance.get("waterfly").copied(), rate);
            let contact = first_water_fly_contact(&mut a)?;
            let expected = match (teams, rate) {
                (true, _) => (438, 1_448_285_756, 2_854_436_821, Outcome::Hit),
                (false, Some(80)) => (438, 3_552_998_300, 1_506_736_715, Outcome::Blocked),
                (false, _) => (438, 3_552_998_300, 1_884_182_709, Outcome::Hit),
            };
            assert_eq!(contact, expected, "{kart} teams={teams}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn two_shields_survive_mixed_room_rollback() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let track = "village_R01";
    let kart = "waveX";
    let load = |id: &str, pet| {
        PreparedRace::load_with_equipment(
            data.as_ref(),
            track,
            id,
            "bazzi",
            crate::RaceOptions::new(1),
            crate::Region::Cn,
            Some(crate::RaceEquipmentSelection {
                pet_id: Some(crate::EquipmentItem::Id(pet)),
                ..Default::default()
            }),
        )
    };
    let mut owner = load("chariotX", 87)?;
    for teams in [false, true] {
        let mut r = roster(2);
        if teams {
            r = r.with_teams(vec![1, 2])?;
        }
        let mut a = owner.authority_with_peers(
            r,
            POLICY,
            Limits {
                loading_steps: 20,
                first_finish_steps: None,
                grace_steps: 4,
                finish_steps: 50,
            },
            std::iter::once(load(kart, 178)),
        )?;
        // The leader takes two shields and the pursuer takes two water flies.
        a.enable_items(
            if teams { 841 } else { 553 },
            vec![
                [146.5, 27., -529.],
                [146.5, 27., -533.],
                [142.5, 27., -539.],
                [142.5, 27., -543.],
            ],
        )?;
        super::m2_authority::start(&mut a)?;
        let held = |id, n| Action {
            forward: n >= if id == 1 { 204 } else { 195 },
            boost: if id == 1 {
                // First water fly at 281. The press at +400 ms is too early.
                matches!(n, 306 | 313 | 336)
            } else {
                n == 370 || n == 390
            },
            ..Default::default()
        };
        for t in 0..304 {
            advance_pair(&mut a, t, held)?;
        }
        let cars = &a.items().unwrap().cars;
        assert_eq!(cars[0].names().collect::<Vec<_>>(), ["waterFly"; 2]);
        assert_eq!(cars[1].names().collect::<Vec<_>>(), ["shield"; 2]);
        for t in 304..400 {
            advance_pair(&mut a, t, held)?;
            if matches!(t, 306 | 313 | 336) {
                let remaining = a.items().unwrap().cars[0].names().count();
                let expected = match t {
                    306 => 2,
                    313 => 1,
                    _ => 0,
                };
                assert_eq!(remaining, expected, "step={t} teams={teams}");
            }
        }
        assert_eq!(
            a.items()
                .unwrap()
                .casts
                .iter()
                .filter(|c| c.item == Item::Shield)
                .count(),
            2
        );
        let saved = a.checkpoint()?;
        let mut history = vec![];
        for replay in [false, true] {
            if replay {
                a.restore(&saved)?;
            }
            let mut outcomes = vec![];
            for t in 400..520 {
                advance_pair(&mut a, t, held)?;
                let state = a.items().unwrap();
                outcomes.extend(
                    state
                        .events
                        .iter()
                        .filter(|e| e.item == Item::WaterFly && e.target == 1 && e.owner == 0)
                        .map(|e| e.outcome),
                );
                if replay {
                    assert_eq!(state, &history[(t - 400) as usize]);
                } else {
                    history.push(state.clone());
                }
            }
            assert_eq!(
                outcomes,
                [Outcome::Blocked, Outcome::Blocked],
                "{track} {kart} teams={teams}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn siren_uses_grid_contacts_in_mixed_rooms() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let load = |id: &str, pet| {
        PreparedRace::load_with_equipment(
            data.as_ref(),
            "village_R01",
            id,
            "bazzi",
            crate::RaceOptions::new(1),
            crate::Region::Cn,
            Some(crate::RaceEquipmentSelection {
                pet_id: Some(crate::EquipmentItem::Id(pet)),
                ..Default::default()
            }),
        )
    };
    let mut owner = load("gorillaV1", 87)?;
    let mut room = |team: Option<u8>, kart: &str, contact: bool| -> Result<Authority, String> {
        let mut r = roster(3);
        if let Some(id) = team {
            r = r.with_teams(vec![1, id, 2])?;
        }
        let mut a = owner.authority_with_peers(
            r,
            POLICY,
            Limits {
                loading_steps: 20,
                first_finish_steps: None,
                grace_steps: 4,
                finish_steps: 50,
            },
            [load(kart, 178), load("chariotX", 87)].into_iter(),
        )?;
        if contact {
            a.enable_car_contact()?;
        }
        a.enable_items(42, vec![[1e5; 3]])?;
        let manifest = a.manifest().clone();
        a.begin_loading(0)?;
        for id in 1..=3 {
            a.loaded(2, RACE, ParticipantId(id), &manifest)?;
        }
        let input = |t, id| super::m2_authority::neutral(RACE, t, id);
        for t in 0..210 {
            a.advance(RACE, t + 3, &[input(t, 1), input(t, 2), input(t, 3)])?;
        }
        Ok(a)
    };
    for (team, kart) in [
        (None, "waveX"),
        (Some(2), "waveX"),
        (Some(1), "waveX"),
        (Some(2), "spinteacupV1"),
    ] {
        let mut a = room(team, kart, true)?;
        let input = |t, id| super::m2_authority::neutral(RACE, t, id);
        let origin = a.frames()[0].position;
        let axis = a.frames()[0].right;
        let place = |a: &mut Authority, gap, speed| {
            a.world.grid.contact_fixture(
                2,
                std::array::from_fn(|k| origin[k] - axis[k] * 6.),
                [0.; 3],
            )?;
            a.world
                .grid
                .contact_fixture(0, origin, axis.map(|x| x * speed))?;
            a.world.grid.contact_fixture(
                1,
                std::array::from_fn(|k| origin[k] + axis[k] * gap),
                [0.; 3],
            )
        };
        let initial = a.checkpoint()?;
        let item = Item::Siren;
        for shield in [false, true] {
            a.restore(&initial)?;
            a.world.items.as_mut().unwrap().cars[0].slot = Some(item);
            if shield {
                a.world.items.as_mut().unwrap().cars[1].slot = Some(Item::Shield);
            }
            for t in 210..230 {
                place(&mut a, 2.35, 0.)?;
                a.advance(
                    RACE,
                    t + 3,
                    &[
                        if t == 210 { tap(t, 1) } else { input(t, 1) },
                        if shield && t == 210 {
                            tap(t, 2)
                        } else {
                            input(t, 2)
                        },
                        input(t, 3),
                    ],
                )?;
                assert!(a.contact_events().is_empty());
                assert!(
                    !a.items()
                        .unwrap()
                        .events
                        .iter()
                        .any(|e| e.outcome == Outcome::Hit),
                    "{item:?} near miss at {t}"
                );
            }
            let before = a.checkpoint()?;
            let mut previous = None;
            for _ in 0..2 {
                a.restore(&before)?;
                place(&mut a, 0.5, 10.)?;
                a.advance(RACE, 233, &[input(230, 1), input(230, 2), input(230, 3)])?;
                assert_eq!(a.contact_events().len(), 1);
                let outcome = |a: &Authority| {
                    a.items()
                        .unwrap()
                        .events
                        .iter()
                        .find(|e| e.item == item && e.target == 1)
                        .map(|e| e.outcome)
                };
                let expected = |protected| {
                    if team == Some(1) {
                        None
                    } else if protected || kart == "spinteacupV1" {
                        Some(Outcome::Blocked)
                    } else {
                        Some(Outcome::Hit)
                    }
                };
                assert_eq!(outcome(&a), expected(shield));
                if shield {
                    assert!(a.items().unwrap().cars[1].shield_until > 230);
                }
                // Repeat contact immediately, then separate until both the
                // ordinary shield and a clean hit's spin would have expired.
                for t in 231..360 {
                    if t == 231 {
                        place(&mut a, 0.5, 10.)?;
                    } else {
                        place(&mut a, 4., 0.)?;
                    }
                    a.advance(RACE, t + 3, &[input(t, 1), input(t, 2), input(t, 3)])?;
                    assert_eq!(outcome(&a), None);
                }
                place(&mut a, 0.5, 10.)?;
                a.advance(RACE, 363, &[input(360, 1), input(360, 2), input(360, 3)])?;
                assert_eq!(a.contact_events().len(), 1);
                if !shield && kart == "spinteacupV1" {
                    assert_eq!(outcome(&a), None);
                } else {
                    assert_eq!(outcome(&a), expected(false));
                }
                let hash = a.items().unwrap().checksum(361)?;
                if let Some(old) = previous.replace(hash) {
                    assert_eq!(old, hash);
                }
            }
        }
    }

    // At the same longitudinal gap the boat touches and the smaller kart
    // misses. A proximity-only room keeps its legacy radius for both.
    for (kart, gap, contact, hit) in [
        ("patrolBoat", 2.60, true, true),
        ("waveX", 2.60, true, false),
        ("patrolBoat", 2.60, false, false),
        ("waveX", 2.51, false, true),
        ("waveX", 2.51, true, false),
    ] {
        let mut a = room(None, kart, contact)?;
        let f = a.frames()[0];
        a.world.grid.contact_fixture(0, f.position, f.forward)?;
        a.world.grid.contact_fixture(
            1,
            std::array::from_fn(|k| f.position[k] + f.forward[k] * gap),
            [0.; 3],
        )?;
        a.world.items.as_mut().unwrap().cars[0].slot = Some(Item::Siren);
        a.advance(
            RACE,
            213,
            &[
                tap(210, 1),
                super::m2_authority::neutral(RACE, 210, 2),
                super::m2_authority::neutral(RACE, 210, 3),
            ],
        )?;
        let cars = a.frames();
        let distance = (0..3)
            .map(|k| (cars[0].position[k] - cars[1].position[k]).powi(2))
            .sum::<f64>()
            .sqrt();
        assert_eq!(distance > 2.5, gap == 2.60);
        assert_eq!(
            a.contact_events().iter().any(|e| e.slots == [0, 1]),
            contact && hit
        );
        assert_eq!(
            a.items()
                .unwrap()
                .events
                .iter()
                .any(|e| e.item == Item::Siren && e.target == 1 && e.outcome == Outcome::Hit),
            hit,
            "{kart} {contact} {distance}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn resistant_traps_replay_the_same_shield_contact_in_mixed_rooms() -> Result<(), String> {
    use crate::item_media::RaceItems;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let load = |kart: &str, rider: &str| {
        PreparedRace::load(
            data.as_ref(),
            "village_R01",
            kart,
            rider,
            crate::RaceOptions::new(1),
            crate::Region::Cn,
        )
    };
    for (sender, receiver, rider, trap, effect) in [
        ("dragonSaberX", "spinteacupV1", "bazzi", Item::Banana, "eat"),
        ("zongziV1", "indust2", "brodi", Item::ForceZone, "eatBonus"),
        ("zongziV1", "indust2", "bazzi", Item::ForceZone, "eat"),
        ("drmad5", "indust2", "brodi", Item::Mine, "eatBonus"),
        ("drmad5", "indust2", "bazzi", Item::Mine, "eat"),
    ] {
        let mut owner = load(sender, "bazzi")?;
        for teams in [false, true] {
            let mut r = roster(2);
            if teams {
                r = r.with_teams(vec![1, 2])?;
            }
            let mut a = owner.authority_with_peers(
                r,
                POLICY,
                Limits {
                    loading_steps: 20,
                    first_finish_steps: None,
                    grace_steps: 4,
                    finish_steps: 50,
                },
                std::iter::once(load(receiver, rider)),
            )?;
            // Seed 2 draws a leader banana, then a pursuer shield. Only the
            // sender's actual kart can convert the banana into another trap.
            let second = [150., 27., -525.];
            let boxes = [[144.65, 27., -539.], second];
            a.enable_items(2, boxes.to_vec())?;
            super::m2_authority::start(&mut a)?;
            let neutral = |t, id| super::m2_authority::neutral(RACE, t, id);
            // Both karts have their items by step 300. Allow 32 more ticks
            // for the last pickup, then wait 500 ms for the trap to arm.
            let fire = 332;
            let arm = fire + 32;
            let drive = |t: u64| {
                let buttons = |step| Action {
                    forward: (210..300).contains(&step),
                    boost: step == fire,
                    ..Default::default()
                };
                let mut edges = [InputEdge::default(); 8];
                StepInput::from_edges(
                    RACE,
                    ParticipantId(1),
                    t,
                    t,
                    buttons(t),
                    buttons(t).edges(buttons(t.saturating_sub(1)), &mut edges),
                )
                .unwrap()
            };
            for t in 0..300 {
                if t == 298 {
                    a.world.grid.contact_fixture(1, second, [0.; 3])?;
                }
                a.advance(RACE, t + 3, &[drive(t), neutral(t, 2)])?;
            }
            assert_eq!(
                a.items().unwrap().cars[0].slot,
                Some(trap),
                "{sender} {teams}"
            );
            assert_eq!(a.items().unwrap().cars[1].slot, Some(Item::Shield));
            for t in 300..=fire {
                a.advance(RACE, t + 3, &[drive(t), neutral(t, 2)])?;
            }
            let site = a
                .items()
                .unwrap()
                .casts
                .iter()
                .find(|c| c.owner == 0 && c.item == trap)
                .ok_or_else(|| format!("missing {trap:?} launch for {sender} teams={teams}"))?
                .from;
            for t in fire + 1..arm - 1 {
                a.advance(RACE, t + 3, &[drive(t), neutral(t, 2)])?;
            }
            let before = a.checkpoint()?;
            // Use the stock shield just before arming, on the contact tick,
            // or keep it in the inventory to exercise kart resistance alone.
            for trigger in [Some(arm - 1), Some(arm), None] {
                let mut history = vec![];
                for replay in [false, true] {
                    let mut media =
                        RaceItems::field(&mut client, "village_R01", sender, 2, &boxes, teams)?
                            .media;
                    media.focus = usize::from(!replay);
                    a.restore(&before)?;
                    a.world.grid.contact_fixture(1, site, [0.; 3])?;
                    for t in arm - 1..=arm + 3 {
                        let mut inputs = [
                            neutral(t, 1),
                            if trigger == Some(t) {
                                tap(t, 2)
                            } else {
                                neutral(t, 2)
                            },
                        ];
                        if replay {
                            inputs.reverse();
                        }
                        a.advance(RACE, t + 3, &inputs)?;
                        let state = a.items().unwrap();
                        let earns_reward = trap == Item::Banana || rider == "brodi";
                        assert_eq!(
                            state.awards,
                            u32::from(t >= arm && earns_reward),
                            "{sender} {rider} {teams} {trigger:?} {t}"
                        );
                        let contacts: Vec<_> = state
                            .events
                            .iter()
                            .filter(|e| e.item == trap)
                            .map(|e| (e.owner, e.target, e.outcome))
                            .collect();
                        if t == arm - 1 {
                            assert_eq!(state.cars[1].shield_expiry() > t, trigger == Some(t));
                        }
                        if t == arm {
                            assert_eq!(
                                contacts,
                                [(0, 1, Outcome::Blocked)],
                                "{sender} {teams} {trigger:?}"
                            );
                            // A protected pickup retires the trap. Only the
                            // shield itself supplies the receiver's guard cue.
                            let phase = if trigger.is_some() { "guard" } else { effect };
                            check_trap_audio(&mut media, state.presentation(), trap, phase);
                            assert_eq!(state.cars[1].shield_expiry(), 0);
                            assert_eq!(
                                state.cars[1].names().collect::<Vec<_>>(),
                                [
                                    trigger.is_none().then_some("shield"),
                                    (trap == Item::Banana).then_some("guideRocket")
                                ]
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                            );
                        } else {
                            assert!(contacts.is_empty());
                        }
                        if replay {
                            assert_eq!(state, &history[(t - (arm - 1)) as usize]);
                        } else {
                            history.push(state.clone());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn check_trap_audio(
    media: &mut crate::item_media::ItemMedia,
    view: openkart_rules::race_items::ItemView,
    trap: Item,
    phase: &str,
) {
    let cues: Vec<_> = view
        .cues
        .iter()
        .filter(|e| e.item == Some(trap) && e.target == 1)
        .map(|e| e.phase.as_str())
        .collect();
    if phase == "guard" {
        assert!(cues.is_empty(), "{trap:?} {cues:?}");
        assert_eq!(
            view.cues
                .iter()
                .filter(|e| e.item == Some(Item::Shield)
                    && e.phase == "guard"
                    && e.owner == 1
                    && e.target == 1)
                .count(),
            1
        );
    } else {
        assert_eq!(cues, [phase]);
    }
    let now = view.now;
    media.accept_view(view.clone(), now);
    if media.focus == 0 {
        // The sender never hears the receiver's local feedback.
        assert!(media.cues.is_empty(), "{:?}", media.cues);
    } else {
        let key = if phase == "guard" {
            "shield-guard:owner".to_owned()
        } else {
            format!("{}-{phase}:target", trap.name())
        };
        assert_eq!(media.cues, [key.as_str()]);
        let sample = if phase == "guard" {
            "shield/shield"
        } else if trap == Item::Mine {
            "mine/eat"
        } else if trap == Item::Banana {
            "banana/eat"
        } else {
            "forceZone/eat"
        };
        assert_eq!(media.sounds[&key], format!("sound_/fx/item/{sample}.ogg"));
    }
    media.cues.clear();
    media.accept_view(view, now + 16);
    assert!(media.cues.is_empty());
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn team_protection_on_fresh_and_late_display_snapshots() -> Result<(), String> {
    use crate::item_media::{kart_pose, Purpose, RaceItems};
    use openkart_rules::{item_presentation::place_world_matrix, race_items::ItemView};

    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let track = "village_R01";
    let boxes = [[145., 27., -557.]];
    // Each seed selects a real team pickup for the trailing car, including
    // the kart's conversion. The teammate precedes the caster in slot order.
    for (kart, seed, item, life) in [
        ("dragonSaberX", 3_541_994_911, Item::Angel, 4000),
        ("saintV1", 1_788_458_060, Item::GoldShield, 2500),
        ("bear1", 147_926_525, Item::ProtectShield, 4000),
    ] {
        let mut race = PreparedRace::load(
            data.as_ref(),
            track,
            kart,
            "bazzi",
            crate::RaceOptions::new(1),
            crate::Region::Cn,
        )?;
        let id = race.0.loadout.kart_item_id.unwrap();
        let mut w = race.world_session(roster(3).with_teams(vec![1, 2, 1])?, POLICY, None)?;
        w.enable_items(seed, boxes.to_vec())?;
        drive_to_rear_pickup(&mut w, boxes[0])?;
        assert_eq!(w.items().unwrap().cars[2].slot, Some(item), "{kart}");
        let launch_step = REAR_PICKUP_STEP + PICKUP_WAIT_STEPS;
        let launch_ms = launch_step as u32 * crate::TICK_MS;
        for _ in REAR_PICKUP_STEP + 1..launch_step - 1 {
            w.advance(&[])?;
        }
        w.advance(&[tap(launch_step - 1, 3)])?;
        assert_eq!(w.items().unwrap().cars[2].slot, Some(item), "{kart}");
        w.advance(&[tap(launch_step, 3)])?;
        let launched = w.checkpoint()?;
        let targets: &[usize] = if item == Item::Angel { &[0, 2] } else { &[2] };
        let name = item.name();
        let key = format!("{name}-hit");
        let mut displays = Vec::new();
        let mut history = vec![];
        for step in 0..=250 {
            if step > 0 {
                w.advance(&[])?;
            }
            if ![0, 15, 16, 31, 32, 156, 157, 249, 250].contains(&step) {
                continue;
            }
            let state = w.items().unwrap();
            history.push((step, state.clone()));
            let wire = serde_json::to_vec(&state.presentation()).unwrap();
            let view: ItemView = serde_json::from_slice(&wire).unwrap();
            assert!(view.validate(3, launch_step as u32 + 1 + step, boxes.len()));
            let age = view.now - launch_ms;
            assert_eq!(age, step * crate::TICK_MS);
            let launches: Vec<_> = view
                .active
                .iter()
                .filter(|row| row.phase == "use")
                .map(|row| (row.owner, row.target, row.at))
                .collect();
            assert_eq!(
                launches,
                (age < 500).then_some((2, 2, launch_ms)).as_slice()
            );
            // Rebuild on both sides of the 250 ms audio window, then keep
            // the last displays alive across Use and Affect expiry.
            if step <= 16 {
                displays.clear();
                for focus in 0..3 {
                    let mut media = RaceItems::field_for_kart(
                        &mut client,
                        track,
                        id,
                        3,
                        &boxes,
                        true,
                        Purpose::Display,
                    )?
                    .media;
                    media.focus = focus;
                    displays.push(media);
                }
            }
            for media in &mut displays {
                for (pose, f) in media.poses.iter_mut().zip(w.grid.frames()) {
                    *pose = kart_pose(f.position, f.right, f.forward, f.up);
                }
                media.accept_view(view.clone(), view.now);
                let mut expected = Vec::new();
                if age <= 250 {
                    if media.focus == 2 {
                        expected.push(name.to_owned());
                    }
                    if targets.contains(&media.focus) {
                        expected.push(format!("{key}:target"));
                    }
                }
                media.cues.retain(|cue| cue != "eaten");
                assert_eq!(media.cues, expected, "{kart} {age} {}", media.focus);
                assert_eq!(media.take_released(2).count(), usize::from(age <= 250));
                media.cues.clear();
                media.accept_view(view.clone(), view.now);
                assert!(media.cues.is_empty());
                assert_eq!(media.take_released(2).count(), 0);
                assert_ne!(media.poses[0], media.poses[2]);
                for (i, &target) in targets.iter().enumerate() {
                    assert_eq!(
                        media.placement(&key, i, view.now),
                        (age < life)
                            .then_some((place_world_matrix(media.poses[target]), Some(launch_ms))),
                    );
                }
                assert!(media.placement(&key, targets.len(), view.now).is_none());
            }
        }
        w.restore(&launched)?;
        let mut elapsed = 0;
        for (step, state) in history {
            while elapsed < step {
                w.advance(&[])?;
                elapsed += 1;
            }
            assert_eq!(w.items().unwrap(), &state);
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
const REAR_PICKUP_STEP: u64 = 299;
// The 500 ms window spans 32 whole 16 ms racing steps.
#[cfg(feature = "desktop")]
const PICKUP_WAIT_STEPS: u64 = 32;

#[cfg(feature = "desktop")]
fn drive_to_rear_pickup(w: &mut WorldSession, pos: [f64; 3]) -> Result<(), String> {
    for t in 0..REAR_PICKUP_STEP {
        w.advance(&[rear_pickup_input(t)?])?;
    }
    w.grid.contact_fixture(2, pos, [0.; 3])?;
    w.advance(&[rear_pickup_input(REAR_PICKUP_STEP)?])?;
    Ok(())
}

#[cfg(feature = "desktop")]
fn rear_pickup_input(t: u64) -> Result<StepInput, &'static str> {
    let drive = |step| Action {
        forward: step >= 210,
        ..Default::default()
    };
    let mut edges = [InputEdge::default(); 8];
    StepInput::from_edges(
        RACE,
        ParticipantId(1),
        t,
        t,
        drive(t),
        drive(t).edges(drive(t.saturating_sub(1)), &mut edges),
    )
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn skipped_display_keeps_both_fly_payloads() -> Result<(), String> {
    use crate::item_media::{Purpose, RaceItems};
    use openkart_rules::race_items::ItemView;

    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let track = "village_R01";
    let boxes = [[145., 27., -557.], [145., 27., -565.]];
    let mut race = PreparedRace::load(
        data.as_ref(),
        track,
        "skunaX",
        "bazzi",
        crate::RaceOptions::new(1),
        crate::Region::Cn,
    )?;
    let id = race.0.loadout.kart_item_id.unwrap();
    // Both draws happen before the first cast. The second roll must use
    // the pickup sequence without a firing reward between rolls.
    for (teams, seed) in [(false, 1218), (true, 1053)] {
        let mut r = roster(3);
        if teams {
            r = r.with_teams(vec![1, 1, 2])?;
        }
        let mut w = race.world_session(r, POLICY, None)?;
        w.enable_items(seed, boxes.to_vec())?;
        let second_pickup = REAR_PICKUP_STEP + 5;
        let first_launch = REAR_PICKUP_STEP + PICKUP_WAIT_STEPS;
        let second_launch = second_pickup + PICKUP_WAIT_STEPS;
        let before_timers = first_launch + 124;
        drive_to_rear_pickup(&mut w, boxes[0])?;
        for _ in REAR_PICKUP_STEP + 1..second_pickup {
            w.advance(&[])?;
        }
        w.grid.contact_fixture(2, boxes[1], [0.; 3])?;
        w.advance(&[])?;
        assert!(w.items().unwrap().cars[2].names().eq(["waterbombFly"; 2]));
        for t in second_pickup + 1..=before_timers {
            if t == first_launch || t == second_launch {
                assert_eq!(w.items().unwrap().cars[2].slot, Some(Item::WaterbombFly));
                w.advance(&[tap(t, 3)])?;
                assert!(w.items().unwrap().events.iter().any(|e| {
                    e.owner == 2 && e.item == Item::WaterbombFly && e.outcome == Outcome::Cast
                }));
            } else {
                w.advance(&[])?;
            }
        }
        // The two timers start five steps apart. A skipped display receives
        // both events in a single view, without another launch.
        let saved = w.checkpoint()?;
        let mut views = vec![];
        for t in before_timers..=before_timers + 22 {
            if t != before_timers {
                w.advance(&[])?;
            }
            let wire = serde_json::to_vec(&w.items().unwrap().presentation()).unwrap();
            let view: ItemView = serde_json::from_slice(&wire).unwrap();
            assert!(view.validate(3, t as u32 + 1, boxes.len()));
            views.push(view);
        }
        let timers: Vec<_> = views[6]
            .active
            .iter()
            .filter(|c| c.item == Item::WaterbombFly && c.phase == "countdown")
            .map(|c| (c.cast, c.target, c.at))
            .collect();
        assert_eq!(timers.len(), 2);
        assert_ne!(timers[0].0, timers[1].0);
        assert_eq!((timers[0].1, timers[1].1), (0, 0));
        assert_eq!(timers[1].2 - timers[0].2, 80);

        let mut display = |focus| -> Result<_, String> {
            let mut media = RaceItems::field_for_kart(
                &mut client,
                track,
                id,
                3,
                &boxes,
                teams,
                Purpose::Display,
            )?
            .media;
            media.focus = focus;
            Ok(media)
        };
        let consume = |media: &mut crate::item_media::ItemMedia, view: &ItemView| {
            media.accept_view(view.clone(), view.now);
            let mut cues = std::mem::take(&mut media.cues);
            cues.retain(|c| c != "eaten");
            assert!(cues.iter().all(|c| c == "waterbombFly-countdown:target"));
            assert_eq!(media.take_released(2).count(), 0);
            media.accept_view(view.clone(), view.now);
            assert!(media.cues.is_empty());
            cues.len()
        };
        let mut live = display(0)?;
        let mut skipped = display(0)?;
        for (i, view) in views.iter().enumerate() {
            assert_eq!(consume(&mut live, view), usize::from(i == 1 || i == 6));
        }
        assert_eq!(consume(&mut skipped, &views[0]), 0);
        assert_eq!(consume(&mut skipped, &views[6]), 2);
        assert_eq!(consume(&mut skipped, &views[7]), 0);
        // First delivery at ages 80/0, 240/160, 256/176, 320/240, 336/256.
        for (i, count) in [(6, 2), (16, 2), (17, 1), (21, 1), (22, 0)] {
            assert_eq!(consume(&mut display(0)?, &views[i]), count);
        }
        assert_eq!(consume(&mut display(1)?, &views[6]), 0);
        assert_eq!(consume(&mut display(2)?, &views[6]), 0);
        w.restore(&saved)?;
        for expected in &views[1..] {
            w.advance(&[])?;
            let replay = w.items().unwrap().presentation();
            assert_eq!(&replay, expected);
            assert_eq!(consume(&mut skipped, &replay), 0);
        }

        // Separate the launcher from the blast. The carrier still owns both
        // attacks, but the payload's sounds follow the receiving kart.
        let mut blasts = vec![];
        for t in before_timers + 23..=before_timers + 101 {
            if t == before_timers + 81 {
                w.grid.contact_fixture(0, [145., 27., -610.], [0.; 3])?;
                w.grid.contact_fixture(2, [145., 27., -560.], [0.; 3])?;
            }
            w.advance(&[])?;
            if [before_timers + 94, before_timers + 100, before_timers + 101].contains(&t) {
                blasts.push(w.items().unwrap().presentation());
            }
        }
        let events = blasts[1]
            .cues
            .iter()
            .filter(|e| e.item == Some(Item::WaterbombFly) && e.phase == "set")
            .map(|e| (e.owner, e.target))
            .collect::<Vec<_>>();
        assert_eq!(events, [(2, 0); 2]);
        for focus in 0..3 {
            let mut media = display(focus)?;
            for view in &blasts {
                media.accept_view(view.clone(), view.now);
                media.accept_view(view.clone(), view.now);
            }
            let payload: Vec<_> = media
                .cues
                .iter()
                .filter(|k| k.starts_with("waterbombFly-set"))
                .map(String::as_str)
                .collect();
            if focus == 0 {
                assert_eq!(payload, ["waterbombFly-set:target"; 2]);
            } else {
                assert!(payload.is_empty());
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P1141_DATA, P1243 and P1616"]
fn area_ufo_pools_allow_individual_and_team_rooms() -> Result<(), String> {
    for version in [1141, 1243, 1616] {
        let dir =
            std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).ok_or("missing fixture")?;
        let mut race = PreparedRace::load(
            dir.as_ref(),
            "village_R01",
            "solid4",
            "bazzi",
            crate::RaceOptions::new(1),
            crate::Region::Cn,
        )?;
        for r in [roster(2), roster(2).with_teams(vec![1, 2])?] {
            let mut world = race.world_session(r, POLICY, None)?;
            world.enable_items(8, vec![[1000.; 3]])?;
            for _ in 0..210 {
                world.advance(&[])?;
            }
            let saved = world.checkpoint()?;
            world.advance(&[])?;
            let expected = world.items().unwrap().clone();
            world.restore(&saved)?;
            world.advance(&[])?;
            assert_eq!(world.items().unwrap(), &expected);
        }
    }
    Ok(())
}

// Only identified pre-lock packs can omit this breakpoint. Check every
// decoded definition, including item names, before accepting that boundary.
fn pre_lock_pack(client: &mut crate::assets::Client<'_>, p219: bool) -> Result<bool, String> {
    let expected = if p219 {
        36
    } else if client.is_p872() {
        56
    } else {
        match client.legacy_time_attack().map(|pack| pack.records) {
            Some("p1141-cn" | "p1243-cn") => 68,
            Some("p1616-cn") => 76,
            _ => return Ok(false),
        }
    };
    let mut count = 0;
    for path in client.entries_with_prefix("item")? {
        let key = path.to_ascii_lowercase();
        assert!(!key.starts_with("item/slotlock/"), "{path}");
        if !key.ends_with("/item.bml") {
            continue;
        }
        let file = client
            .find_exact(&path)?
            .ok_or_else(|| format!("missing {path}"))?;
        assert!(
            file.source_name.eq_ignore_ascii_case("item.rho"),
            "{path} {}",
            file.source_name
        );
        let doc = crate::assets::read_pack_document(&file.bytes)?;
        assert!(
            !doc.to_string().to_ascii_lowercase().contains("slotlock"),
            "{path}"
        );
        count += 1;
    }
    assert_eq!(count, expected);
    println!("lock N/A item.rho definitions={count} slotLock=absent");
    Ok(true)
}

#[test]
#[ignore = "local Data directory, run through direct/tests/item_continuity.py"]
fn item_continuity_breakpoints() -> Result<(), String> {
    use super::m2_authority::neutral;
    use crate::item_media::ItemMedia;
    use crate::{RaceMode, RaceOptions, Region, SpeedGrade};
    let env = |name| std::env::var(name).map_err(|e| format!("{name}: {e}"));
    let count: u8 = env("OPENKART_TEST_SEATS")?.parse().unwrap();
    let teams = env("OPENKART_TEST_TEAM")? == "1";
    let mut options = RaceOptions::new(2);
    options.mode = RaceMode::grid(true, teams);
    if std::env::var_os("OPENKART_TEST_L1").is_some() {
        options.speed = SpeedGrade::L1;
    }
    let data = env("OPENKART_TEST_DATA")?;
    let kart = env("OPENKART_TEST_KART")?;
    // P219 predates the named client indices. Never infer it from a label
    // or an unsuccessful lookup in an otherwise unknown pack.
    use sha2::{Digest, Sha256};
    let index =
        std::fs::read(std::path::Path::new(&data).join("aaa.pk")).map_err(|e| e.to_string())?;
    let p219 = format!("{:x}", Sha256::digest(index))
        == "7850d362ea9b67c7a0bc861ccf70915da7d6d5ebdd790bdf37b79aaaf094d15c";
    if p219 {
        let mut client = crate::assets::Client::open_with_region(data.as_ref(), Region::Cn)?;
        let identity = crate::host::bootstrap::kart_item_identity(&mut client, &kart)?;
        let param = client.find_parameter(&format!("kart/{kart}"))?;
        match kart.as_str() {
            "practice0" => {
                assert!(identity.is_none() && param.is_none());
                println!("practice0 unregistered param=absent");
            }
            "burst1" | "cotton1" => {
                let id = if kart == "burst1" { 1 } else { 11 };
                assert_eq!(identity, Some((id, kart.clone())));
                assert!(param.is_some());
                println!("registered {kart} #{id}");
            }
            _ => {}
        }
    }
    let mut race = PreparedRace::load_room_driver(
        data.as_ref(),
        "village_R01",
        &kart,
        "dao",
        options,
        Region::Cn,
        None,
    )?;
    let mut drivers = roster(count);
    if teams {
        drivers = drivers.with_teams((0..count).map(|i| 1 + i % 2).collect())?;
    }
    let mut a = race.authority(
        drivers,
        POLICY,
        Limits {
            loading_steps: 20,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 50,
        },
    )?;
    a.enable_items(42, vec![[1e5; 3]])?;
    let m = a.manifest().clone();
    a.begin_loading(0)?;
    for e in m.roster.entries() {
        a.loaded(0, RACE, e.participant, &m)?;
    }
    let inputs = |step, skip| {
        (1..=u64::from(count))
            .filter(|&i| i != skip)
            .map(|i| neutral(RACE, step, i))
            .collect::<Vec<_>>()
    };
    for t in 0..220 {
        a.advance(RACE, t + 1, &inputs(t, 0))?;
    }
    let start = a.checkpoint()?;
    let owner = usize::from(count) - 1;

    for point in ["flight", "control", "gift", "lock"] {
        a.restore(&start)?;
        let item = if point == "lock" {
            Item::SlotLock
        } else {
            Item::WaterFly
        };
        let bank = &mut a.world.item_field.as_mut().unwrap().bank;
        // A mode may omit the padlock from its draw pool. Exercise only
        // the same pack's authored definition, without changing its draws.
        if item == Item::SlotLock {
            use crate::item_tables::definition::{parse, sources, Profile};
            let mut client = crate::assets::Client::open_with_region(data.as_ref(), Region::Cn)?;
            let in_pool = bank.defs.contains_key(item.name());
            if pre_lock_pack(&mut client, p219)? {
                assert!(!in_pool);
                continue;
            }
            assert_eq!(in_pool, teams, "unexpected slotLock draw pool");
            if !in_pool {
                let docs = sources(&mut client, item.name())?;
                let profiles = docs
                    .iter()
                    .map(|(root, index, doc)| Profile::new(root, *index, doc))
                    .collect::<Vec<_>>();
                bank.defs
                    .insert(item.name().into(), parse(item.name(), &profiles)?);
                println!("fixture lock outside draw pool");
            } else {
                println!("team lock in draw pool");
            }
            bank.defs
                .get(item.name())
                .ok_or("missing slotLock definition")?
                .validate(item)?;
        }
        // Force the award branch independently of the selected kart's odds.
        if point == "gift" {
            bank.bonuses
                .entry(bank.karts[owner])
                .or_default()
                .firing
                .insert(item.name().into(), ("shield".into(), 100));
        }
        a.world.items.as_mut().unwrap().cars[owner].slot = Some(item);
        let mut batch = inputs(220, u64::from(count));
        batch.push(tap(220, u64::from(count)));
        a.advance(RACE, 221, &batch)?;
        let target = loop {
            let s = a.items().unwrap();
            let view = s.presentation();
            let found = match point {
                "flight" => s
                    .casts
                    .iter()
                    .find(|c| c.item == item && !c.hit && c.impact > view.now)
                    .map(|c| c.target),
                "control" => s
                    .cars
                    .iter()
                    .position(|c| c.hit_until > u64::from(a.steps())),
                "lock" => view.slot_locks.iter().position(Option::is_some),
                _ => (s.cars[owner].slot == Some(Item::Shield)).then_some(owner),
            };
            if let Some(i) = found {
                break i;
            }
            let t = u64::from(a.steps());
            if t >= 450 {
                return Err(format!("breakpoint not reached: {point}"));
            }
            a.advance(RACE, t + 1, &inputs(t, 0))?;
        };
        let saved = a.checkpoint()?;
        let t = u64::from(a.steps());
        let id = target as u64 + 1;
        let mut media = ItemMedia::default();
        media.spectator = true;
        media.focus = owner;
        for phase in ["", "-hit", "-set"] {
            media
                .sounds
                .insert(format!("{}{phase}", item.name()), "test".into());
        }
        let first = a.items().unwrap().presentation();
        media.accept_view(first.clone(), first.now);
        if point == "flight" {
            assert!(!media.cues.is_empty());
        }
        media.cues.clear();
        // A deterministic loss on disconnect would also recur on rollback.
        // Compare both runs with uninterrupted neutral input from every seat.
        let mut connected = Vec::new();
        for offset in 0..10 {
            a.advance(RACE, t + offset + 1, &inputs(t + offset, 0))?;
            connected.push(a.items().unwrap().clone());
        }
        for replay in [false, true] {
            a.restore(&saved)?;
            assert_eq!(a.items().unwrap().presentation(), first);
            for offset in 0..10 {
                let missing = offset < 8;
                let batch = a.advance_reconnecting(
                    RACE,
                    t + offset + 1,
                    &inputs(t + offset, if missing { id } else { 0 }),
                    if (2..8).contains(&offset) {
                        1 << target
                    } else {
                        0
                    },
                )?;
                if !missing {
                    assert!(matches!(
                        batch[target].decision,
                        crate::host::inputs::Decision::Received(_)
                    ));
                }
                assert!(!a.is_dnf(ParticipantId(id))?);
                let state = a.items().unwrap();
                let view = state.presentation();
                let wire = serde_json::to_vec(&view).unwrap();
                let received = serde_json::from_slice(&wire).unwrap();
                assert_eq!(view, received);
                assert_eq!(
                    state, &connected[offset as usize],
                    "{point} offset={offset} replay={replay}"
                );
                // Only the first delivery of a new frame can enqueue fresh cues.
                // In particular, check the return to the target before draining.
                for (delivery, focus) in [target, (target + 1) % usize::from(count), target]
                    .into_iter()
                    .enumerate()
                {
                    media.focus = focus;
                    media.accept_view(received.clone(), view.now);
                    if replay || delivery != 0 {
                        assert!(
                            media.cues.is_empty(),
                            "{point} offset={offset} delivery={delivery}: {:?}",
                            media.cues
                        );
                    }
                    media.cues.clear();
                    media.accept_view(received.clone(), view.now);
                    assert!(media.cues.is_empty());
                }
            }
        }
        println!("observed {point} step={t} seat={id}");
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn item_room_cancels_aim_on_explicit_cancel_and_input_timeout() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let policy = crate::host::inputs::Policy {
        hold_steps: 2,
        ..POLICY
    };
    let action = crate::action::BOOST;
    for team in [false, true] {
        let mut options = crate::RaceOptions::new(1);
        options.mode = crate::RaceMode::grid(true, team);
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "cotton5",
            "bazzi",
            options,
            crate::Region::Cn,
        )?;
        let drivers = if team {
            roster(2).with_teams(vec![1, 2])?
        } else {
            roster(2)
        };
        let mut world = prepared.world_session(drivers, policy, None)?;
        world.enable_items(42, vec![[1e5; 3]])?;
        for _ in 0..210 {
            world.advance(&[])?;
        }
        let origin = world.grid.frames()[0];
        assert_eq!(origin.phase, 2);
        let edge = |step: u64, down| {
            let mut held = Action::default();
            held.apply_edge(action, down);
            StepInput::from_edges(
                RACE,
                ParticipantId(1),
                step,
                step,
                held,
                &[InputEdge { action, down }],
            )
        };
        // Keep the target in range so a mistaken key-up would actually fire.
        for explicit in [true, false] {
            let step = u64::from(world.steps());
            for (slot, ahead) in [0., 16.].into_iter().enumerate() {
                let pos = std::array::from_fn(|j| origin.position[j] + ahead * origin.forward[j]);
                world.grid.contact_fixture(slot, pos, [0.; 3])?;
            }
            world.items.as_mut().unwrap().cars[0].slot = Some(Item::Rocket);
            world.advance(&[edge(step, true)?])?;
            // Compare cancellation and silence on the last grace step.
            // On the following step both would clear the reticle automatically.
            for _ in 1..policy.hold_steps {
                world.advance(&[])?;
            }
            assert_eq!(world.items().unwrap().presentation().aim(0), Some(Some(1)));
            if explicit {
                let now = u64::from(world.steps());
                let packet = [now as f64 * f64::from(crate::TICK_MS), 1., 0.];
                world.advance(&[StepInput::decode(
                    RACE,
                    ParticipantId(1),
                    now,
                    now,
                    0,
                    &packet,
                )?])?;
            } else {
                world.advance(&[])?;
            }
            let state = world.items().unwrap();
            assert_eq!(
                state.presentation().aim(0),
                (!explicit).then_some(Some(1)),
                "last grace step: action={action} explicit={explicit}"
            );
            assert!(state.casts.is_empty());
            world.advance(&[])?;
            let state = world.items().unwrap();
            assert_eq!(state.presentation().aim(0), None);
            assert!(state.cars[0].slot.is_none());
            assert!(state.casts.is_empty());
        }
        // A new press and a real key-up must still launch exactly once.
        let step = u64::from(world.steps());
        world.items.as_mut().unwrap().cars[0].slot = Some(Item::Rocket);
        world.advance(&[edge(step, true)?])?;
        world.advance(&[])?;
        world.advance(&[edge(step + 2, false)?])?;
        let state = world.items().unwrap();
        assert_eq!(state.presentation().aim(0), None);
        assert_eq!(state.casts.len(), 1);
        let rocket = &state.casts[0];
        assert_eq!(
            (rocket.item, rocket.owner, rocket.target),
            (Item::Rocket, 0, 1)
        );
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn item_room_scan_filters_live_inventories_and_expires_after_restore() -> Result<(), String> {
    use openkart_rules::race_items::ItemView;

    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();

    let mut options = crate::RaceOptions::new(1);
    options.mode = crate::RaceMode::ItemTeam;
    let mut prepared = PreparedRace::load(
        data.as_ref(),
        "village_R01",
        "cotton5",
        "bazzi",
        options,
        crate::Region::Cn,
    )?;
    let drivers = roster(4).with_teams(vec![1, 2, 1, 2])?;
    let mut world = prepared.world_session(drivers, POLICY, None)?;
    world.enable_items(42, vec![[1e5; 3]])?;
    for _ in 0..210 {
        world.advance(&[])?;
    }
    assert_eq!(world.grid.frames()[2].phase, 2);
    let cars = &mut world.items.as_mut().unwrap().cars;
    cars[0].slot = Some(Item::Rocket);
    cars[1].slot = Some(Item::WaterFly);
    cars[2].slot = Some(Item::Scanning);
    cars[3].slot = Some(Item::Shield);
    assert_eq!(world.items().unwrap().presentation().scan_mask, 0);
    let start = world.steps();
    world.advance(&[tap(start.into(), 3)])?;
    assert!(world.items().unwrap().cars[2].slot.is_none());

    // Slot 2 casts. In teams, slot 0 shares the scan but its rocket is hidden.
    let check = |view: ItemView, age: u32| {
        let wire = serde_json::to_vec(&view).unwrap();
        let received: ItemView = serde_json::from_slice(&wire).unwrap();
        assert_eq!(received.now, start * crate::TICK_MS + age);
        assert!(received.scanned(1).is_none());
        assert!(received.scanned(3).is_none());
        if age < 8000 {
            let expected = vec![vec![], vec![4.], vec![], vec![10.]];
            assert_eq!(received.scan_mask, 0b0101);
            assert_eq!(received.scanned(2).as_ref(), Some(&expected));
            assert_eq!(received.scanned(0), Some(expected));
        } else {
            assert_eq!(received.scan_mask, 0);
            assert!(received.scanned.is_empty());
            assert!(received.scanned(0).is_none());
            assert!(received.scanned(2).is_none());
        }
    };
    check(world.items().unwrap().presentation(), 0);
    for _ in 0..498 {
        world.advance(&[])?;
    }
    let saved = world.checkpoint()?;
    for replay in [false, true] {
        if replay {
            world.restore(&saved)?;
        }
        for age in [7984, 8000, 8016] {
            world.advance(&[])?;
            check(world.items().unwrap().presentation(), age);
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn natural_item_finish_publishes_the_crossing_gesture_before_settlement() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut prepared = PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            crate::RaceOptions {
                mode: RaceMode::grid(true, teams),
                ..crate::RaceOptions::new(1)
            },
            crate::Region::Cn,
            None,
        )?;
        let mut drivers = roster(2);
        if teams {
            drivers = drivers.with_teams(vec![1, 2])?;
        }
        let mut world = prepared.world_session(drivers, POLICY, None)?;
        world.enable_items(683, vec![[1e5; 3]])?;
        let mut prior = [Action::default()];
        // Drive one seat to a crossing. Leave the second in the race so that
        // the finish gesture cannot come from a terminal result or receipt.
        for tick in 0..12000 {
            let batch = pilot(&mut world, &mut prior, tick)?;
            let frames = world.advance(&batch)?;
            let motion = frames[0].rider.as_ref().unwrap().finish_motion;
            assert!(frames[1].finish_ms.is_none());
            assert_eq!(frames[1].rider.as_ref().unwrap().finish_motion, 0);
            if frames[0].finish_ms.is_some() {
                assert_eq!((frames[0].phase, motion), (3, 12));
                assert_eq!(world.finishers().len(), 1);
                assert_eq!(world.finishers()[0].slot, 0);
                let next = world.advance(&[])?;
                assert_eq!(next[0].rider.as_ref().unwrap().finish_motion, 12);
                break;
            }
            assert_eq!(motion, 0);
        }
        assert_eq!(
            world.finishers().len(),
            1,
            "no natural crossing, teams={teams}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn room_water_bomb_draws_for_a_pet_without_a_defense_entry() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut samples = vec![];
        for pet in [None, Some(1), Some(35)] {
            let mut prepared = PreparedRace::load_room_driver(
                data.as_ref(),
                "village_R01",
                "cotton5",
                "bazzi",
                crate::RaceOptions {
                    mode: RaceMode::grid(true, teams),
                    ..crate::RaceOptions::new(1)
                },
                crate::Region::Cn,
                Some(crate::RaceEquipmentSelection {
                    pet_id: pet.map(crate::EquipmentItem::Id),
                    ..Default::default()
                }),
            )?;
            let mut r = roster(2);
            if teams {
                r = r.with_teams(vec![1, 2])?;
            }
            let mut world = prepared.world_session(r, POLICY, None)?;
            world.enable_items(48, vec![[1e5; 3]])?;
            for _ in 0..210 {
                world.advance(&[])?;
            }
            // Supply the prize and the collision, leaving the blast, pet and
            // vehicle checks to the ordinary room.
            world.items.as_mut().unwrap().cars[1].slot = Some(Item::WaterBomb);
            world.advance(&[tap(210, 2)])?;
            let bomb = world
                .items()
                .unwrap()
                .casts
                .iter()
                .find(|c| c.item == Item::WaterBomb)
                .unwrap();
            let blast = bomb.impact.div_ceil(crate::TICK_MS);
            let center = bomb.from;
            while world.steps() < blast {
                world.advance(&[])?;
            }
            let approach = world.grid.frames()[0].forward.map(|axis| axis * 4.);
            world.grid.contact_fixture(0, center, approach)?;
            let before = world.items().unwrap().rng;
            world.advance(&[])?;
            let state = world.items().unwrap();
            assert!(state
                .events
                .iter()
                .any(|e| e.item == Item::WaterBomb && e.target == 0 && e.outcome == Outcome::Hit));
            samples.push((before, state.rng));
        }
        let [bare, missing, declared] = samples[..] else {
            unreachable!()
        };
        assert_eq!(bare.0, declared.0);
        assert_ne!(bare.1, declared.1);
        assert_eq!(missing, declared, "teams={teams}");
    }
    Ok(())
}

fn room_after_emp_and_ufo_pickups() -> Result<(WorldSession, [Action; 1]), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut prepared = PreparedRace::load_room_driver(
        data.as_ref(),
        "village_R01",
        "cotton5",
        "bazzi",
        crate::RaceOptions {
            mode: RaceMode::ItemTeam,
            ..crate::RaceOptions::new(1)
        },
        crate::Region::Cn,
        None,
    )?;
    let drivers = roster(4).with_teams(vec![1, 2, 1, 2])?;
    let mut world = prepared.world_session(drivers, POLICY, None)?;
    // Seat 2 leads at the first box. Seat 0 then overtakes it while
    // seat 1 waits to reach the trailing draw pool at the second box.
    let boxes = vec![[140.6, 26.85, -532.], [146.9, 26.85, -535.]];
    world.enable_items(1474, boxes)?;
    let mut prior = [Action::default()];
    let drive = |id, t, release| {
        let action = Action {
            forward: true,
            ..Default::default()
        };
        let mut storage = [InputEdge::default(); 8];
        let current = if t == release {
            Action::default()
        } else {
            action
        };
        let previous = if matches!(t, 210 | 1100) {
            Action::default()
        } else {
            action
        };
        StepInput::from_edges(
            RACE,
            ParticipantId(id),
            t,
            t,
            current,
            current.edges(previous, &mut storage),
        )
    };
    let mut pickups = vec![];
    for t in 0..1209 {
        let mut batch = if t >= 300 {
            pilot(&mut world, &mut prior, t)?
        } else {
            vec![]
        };
        if (210..=270).contains(&t) {
            batch.push(drive(3, t, 270)?);
        }
        if (1100..=1180).contains(&t) {
            batch.push(drive(2, t, 1180)?);
        }
        world.advance(&batch)?;
        for event in &world.items().unwrap().events {
            if let Outcome::Pickup(index) = event.outcome {
                pickups.push((index, event.owner, event.item));
            }
        }
    }
    assert_eq!(pickups, [(0, 2, Item::Emp), (1, 1, Item::Ufo)]);
    let cars = &world.items().unwrap().cars;
    assert_eq!(cars[1].slot, Some(Item::Ufo));
    assert_eq!(cars[2].slot, Some(Item::Emp));
    Ok((world, prior))
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn team_emp_checks_the_launch_batch_without_granting_future_immunity() -> Result<(), String> {
    let (mut world, prior) = room_after_emp_and_ufo_pickups()?;
    let saved = world.checkpoint()?;
    // A pulse before launch cannot help. A pulse in the launch batch sees
    // the projectile in either input order, including on the impact step.
    for (press, reverse, rescue, hit) in [
        (1209, false, false, true),
        (1210, false, true, false),
        (1210, true, true, false),
        (1211, false, true, false),
        (1304, false, true, false),
        (1305, false, true, true),
    ] {
        world.restore(&saved)?;
        let mut controls = prior;
        let mut launches = vec![];
        let mut pulses = vec![];
        let mut rescues = vec![];
        let mut impacts = vec![];
        for tick in 1209..=1305 {
            let mut batch = pilot(&mut world, &mut controls, tick)?;
            if tick == 1210 {
                batch.push(tap(tick, 2));
            }
            if tick == press {
                batch.push(tap(tick, 3));
                if reverse {
                    batch.reverse();
                }
            }
            world.advance(&batch)?;
            for event in &world.items().unwrap().events {
                match (event.item, event.outcome, event.owner, event.target) {
                    (Item::Ufo, Outcome::Cast, 1, 0) => launches.push(tick),
                    (Item::Emp, Outcome::Cast, 2, 2) => pulses.push(tick),
                    (Item::Emp, Outcome::Hit, 2, 0) => rescues.push(tick),
                    (Item::Ufo, Outcome::Hit, 1, 0) => impacts.push(tick),
                    _ => panic!("unexpected event {event:?} at {tick}"),
                }
            }
        }
        assert_eq!(launches, [1210]);
        assert_eq!(pulses, [press]);
        assert_eq!(rescues, if rescue { vec![press] } else { vec![] });
        assert_eq!(impacts, if hit { vec![1304] } else { vec![] });
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn team_emp_removes_ufo_drag_after_a_room_pickup() -> Result<(), String> {
    let (mut world, mut prior) = room_after_emp_and_ufo_pickups()?;
    for tick in 1209..=1304 {
        let mut batch = pilot(&mut world, &mut prior, tick)?;
        if tick == 1210 {
            batch.push(tap(tick, 2));
        }
        world.advance(&batch)?;
    }
    let hit = |world: &WorldSession| {
        world.items().unwrap().casts.iter().any(|c| {
            c.item == Item::Ufo && c.hit && c.owner == 1 && c.target == 0 && c.phase == "hit"
        })
    };
    assert!(hit(&world));
    // Fork after the hit. Replay the same steering and throttle inputs,
    // changing only the teammate's EMP press on the first step.
    let saved = world.checkpoint()?;
    let start = u64::from(world.steps());
    let mut driving = vec![];
    for tick in start..start + 12 {
        let batch = pilot(&mut world, &mut prior, tick)?;
        world.advance(&batch)?;
        driving.push(batch);
    }
    assert!(hit(&world));
    let speed_squared = |world: &WorldSession| {
        world.grid.frames()[0]
            .velocity
            .iter()
            .map(|v| v * v)
            .sum::<f64>()
    };
    let slowed = speed_squared(&world);
    world.restore(&saved)?;
    driving[0].push(tap(start, 3));
    world.advance(&driving[0])?;
    assert!(!hit(&world));
    assert!(world
        .items()
        .unwrap()
        .events
        .iter()
        .any(|e| e.item == Item::Emp
            && e.owner == 2
            && e.target == 0
            && e.outcome == Outcome::Hit));
    for batch in &driving[1..] {
        world.advance(batch)?;
    }
    let rescued = speed_squared(&world);
    assert!(rescued > slowed, "rescued={rescued} slowed={slowed}");
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn room_rocket_draws_for_a_pet_without_a_defense_entry() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut samples = vec![];
        for pet in [None, Some(1), Some(114)] {
            let mut prepared = PreparedRace::load_room_driver(
                data.as_ref(),
                "village_R01",
                "cotton5",
                "bazzi",
                crate::RaceOptions {
                    mode: RaceMode::grid(true, teams),
                    ..crate::RaceOptions::new(1)
                },
                crate::Region::Cn,
                Some(crate::RaceEquipmentSelection {
                    pet_id: pet.map(crate::EquipmentItem::Id),
                    ..Default::default()
                }),
            )?;
            let mut r = roster(2);
            if teams {
                r = r.with_teams(vec![1, 2])?;
            }
            let mut world = prepared.world_session(r, POLICY, None)?;
            world.enable_items(48, vec![[1e5; 3]])?;
            for _ in 0..210 {
                world.advance(&[])?;
            }

            // The second driver fires a staged rocket at the equipped leader.
            let origin = world.grid.frames()[1];
            world.items.as_mut().unwrap().cars[1].slot = Some(Item::Rocket);
            for step in 210..=212 {
                let held = step < 212;
                let position =
                    std::array::from_fn(|j| origin.position[j] + origin.forward[j] * 10.);
                world.grid.contact_fixture(0, position, [0.; 3])?;
                world.grid.contact_fixture(1, origin.position, [0.; 3])?;
                let action = Action {
                    boost: held,
                    ..Default::default()
                };
                let prior = Action {
                    boost: step != 210,
                    ..Default::default()
                };
                let mut buf = [InputEdge::default(); 8];
                world.advance(&[StepInput::from_edges(
                    RACE,
                    ParticipantId(2),
                    step,
                    step,
                    action,
                    action.edges(prior, &mut buf),
                )?])?;
                if held {
                    assert_eq!(world.items().unwrap().presentation().aim(1), Some(Some(0)));
                }
            }
            let impact = world.items().unwrap().casts[0]
                .impact
                .div_ceil(crate::TICK_MS);
            while world.steps() < impact {
                world.advance(&[])?;
            }
            let before = world.items().unwrap().rng;
            world.advance(&[])?;
            let state = world.items().unwrap();
            assert!(state
                .events
                .iter()
                .any(|e| e.item == Item::Rocket && e.target == 0 && e.outcome == Outcome::Hit));
            samples.push((before, state.rng));
        }
        let [bare, missing, zero] = samples[..] else {
            unreachable!()
        };
        assert_eq!(bare.0, zero.0);
        assert_ne!(bare.1, zero.1);
        assert_eq!(missing, zero, "teams={teams}");
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn item_room_retirement_and_first_finish_timeout_clear_inventory_on_rematch() -> Result<(), String>
{
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let mut prepared = PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            "cotton5",
            "bazzi",
            crate::RaceOptions {
                mode: RaceMode::grid(true, teams),
                ..crate::RaceOptions::new(1)
            },
            crate::Region::Cn,
            None,
        )?;
        let mut drivers = roster(2);
        if teams {
            drivers = drivers.with_teams(vec![1, 2])?;
        }
        for timeout in [false, true] {
            let mut a = prepared.authority(
                drivers.clone(),
                POLICY,
                Limits {
                    loading_steps: 20,
                    first_finish_steps: timeout.then_some(300),
                    grace_steps: 4,
                    finish_steps: 50,
                },
            )?;
            a.enable_items(88, vec![[142.5, 27., -527.5]])?;
            let fresh = a.items().unwrap().clone();
            let drive = |id, t| Action {
                forward: t > if id == 1 { 204 } else { 195 },
                ..Default::default()
            };
            super::m2_authority::start(&mut a)?;
            for t in 0..283 {
                advance_pair(&mut a, t, drive)?;
            }
            let acquired = a.items().unwrap().clone();
            assert!(acquired.cars[0].slot.is_some());
            assert!(acquired.ready[0] > 283);
            let end = if timeout { 300 } else { 288 };
            for t in 283..end {
                assert_eq!(a.phase(), Phase::Racing);
                assert!(a.pending().is_none());
                if timeout {
                    advance_pair(&mut a, t, drive)?;
                } else {
                    a.advance(RACE, t + 3, &[])?;
                }
            }
            assert_eq!(a.phase(), Phase::Settling);
            let pending = a.pending().unwrap();
            assert_eq!(u64::from(pending.steps), end);
            assert_eq!(pending.dnf, [ParticipantId(1), ParticipantId(2)]);
            assert!(pending.finishers.is_empty());
            assert_eq!(TeamScore::winner(&pending.teams), None);
            assert!(a.advance(RACE, end + 3, &[]).is_err());
            let next = RaceId(43);
            assert!(a.rematch(&mut prepared, next).is_err());
            let receipt = MemoryResults::default().commit(pending)?;
            a.acknowledge(receipt)?;
            a.rematch(&mut prepared, next)?;
            assert_eq!(a.phase(), Phase::Preparing);
            assert!(a.receipt().is_none() && a.pending().is_none());
            assert_eq!(a.items(), Some(&fresh));
            super::m2_authority::start(&mut a)?;
            assert!(a.advance(RACE, 3, &[]).is_err());
            for t in 0..283 {
                advance_pair(&mut a, t, drive)?;
            }
            assert_eq!(a.items(), Some(&acquired));
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn room_snow_bomb_draws_for_a_pet_without_a_defense_entry() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let run = |pet: Option<u16>, seed| -> Result<_, String> {
            let mut prepared = PreparedRace::load_room_driver(
                data.as_ref(),
                "village_R01",
                "rudolf4",
                "bazzi",
                crate::RaceOptions {
                    mode: RaceMode::grid(true, teams),
                    ..crate::RaceOptions::new(1)
                },
                crate::Region::Cn,
                Some(crate::RaceEquipmentSelection {
                    pet_id: pet.map(crate::EquipmentItem::Id),
                    ..Default::default()
                }),
            )?;
            let mut r = roster(2);
            if teams {
                r = r.with_teams(vec![1, 2])?;
            }
            let mut world = prepared.world_session(r, POLICY, None)?;
            world.enable_items(seed, vec![[1e5; 3]])?;
            for _ in 0..210 {
                world.advance(&[])?;
            }
            // Supply the prize and the collision, leaving the blast, pet and
            // vehicle checks to the ordinary room.
            world.items.as_mut().unwrap().cars[1].slot = Some(Item::SnowBomb);
            world.advance(&[tap(210, 2)])?;
            let bomb = world
                .items()
                .unwrap()
                .casts
                .iter()
                .find(|c| c.item == Item::SnowBomb)
                .unwrap();
            let blast = bomb.impact.div_ceil(crate::TICK_MS);
            let center = bomb.from;
            while world.steps() + 1 < blast {
                world.advance(&[])?;
            }
            let saved = world.checkpoint()?;
            let mut samples = vec![];
            for protected in [false, true] {
                if protected {
                    world.restore(&saved)?;
                    world.items.as_mut().unwrap().cars[0].slot = Some(Item::Shield);
                    world.advance(&[tap(u64::from(blast - 1), 1)])?;
                } else {
                    world.advance(&[])?;
                }
                let approach = world.grid.frames()[0].forward.map(|axis| axis * 4.);
                world.grid.contact_fixture(0, center, approach)?;
                let before = world.items().unwrap().rng;
                world.advance(&[])?;
                let state = world.items().unwrap();
                let outcome = state
                    .events
                    .iter()
                    .find(|e| e.item == Item::SnowBomb && e.target == 0)
                    .ok_or("missing snow bomb contact")?
                    .outcome;
                assert_eq!(state.cars[0].shield_until, 0);
                samples.push((before, state.rng, outcome));
            }
            Ok(samples)
        };
        // Align the pre-contact random state with and without a shield.
        // The exposed pet blocks on this draw. A shield must be consumed
        // first and must not suppress the same successful pet check.
        let guarded = run(Some(178), 8)?;
        let exposed = run(Some(178), 1_027_220_423)?;
        let bare = run(None, 1_027_220_423)?;
        assert_eq!(exposed[0].0, bare[0].0);
        assert_eq!(bare[0].2, Outcome::Hit);
        assert_eq!(exposed[0].2, Outcome::Blocked);
        assert_ne!(exposed[0].0, exposed[0].1);
        assert_eq!(guarded[1], exposed[0]);
        let mut samples = [vec![], vec![]];
        for pet in [None, Some(1), Some(178)] {
            for (i, (before, after, outcome)) in run(pet, 48)?.into_iter().enumerate() {
                assert_eq!(
                    outcome,
                    if i == 0 {
                        Outcome::Hit
                    } else {
                        Outcome::Blocked
                    }
                );
                samples[i].push((before, after));
            }
        }
        // The declared chance misses with this seed. Snow bombs check
        // the pet even if a real shield has already stopped the attack.
        for group in samples {
            let [bare, missing, declared] = group[..] else {
                unreachable!()
            };
            assert_eq!(bare.0, declared.0);
            assert_ne!(bare.1, declared.1);
            assert_eq!(missing, declared, "teams={teams}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn room_devil_checks_each_opponents_own_pet_after_registration() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for teams in [false, true] {
        let load = |pet: Option<u16>| {
            PreparedRace::load_room_driver(
                data.as_ref(),
                "village_R01",
                "dragonSaberX",
                "bazzi",
                crate::RaceOptions {
                    mode: RaceMode::grid(true, teams),
                    ..crate::RaceOptions::new(1)
                },
                crate::Region::Cn,
                Some(crate::RaceEquipmentSelection {
                    pet_id: pet.map(crate::EquipmentItem::Id),
                    ..Default::default()
                }),
            )
        };
        let mut owner = load(None)?;
        let mut drivers = roster(4);
        if teams {
            drivers = drivers.with_teams(vec![1, 2, 1, 2])?;
        }
        // Guaranteed resistance, missing defense, and a zero first column.
        let peers = [87, 1, 110].into_iter().map(|pet| load(Some(pet)));
        let mut room = owner.authority_with_peers(
            drivers,
            POLICY,
            Limits {
                loading_steps: 20,
                first_finish_steps: None,
                grace_steps: 4,
                finish_steps: 50,
            },
            peers,
        )?;
        room.enable_items(42, vec![[1e5; 3]])?;
        let manifest = room.manifest().clone();
        room.begin_loading(0)?;
        for id in 1..=4 {
            room.loaded(2, RACE, ParticipantId(id), &manifest)?;
        }
        let advance = |room: &mut Authority, tick| {
            let mut inputs = [1, 2, 3, 4].map(|id| super::m2_authority::neutral(RACE, tick, id));
            if tick == 210 {
                inputs[0] = tap(tick, 1);
            }
            room.advance(RACE, tick + 3, &inputs)
        };
        for tick in 0..210 {
            advance(&mut room, tick)?;
        }
        room.world.items.as_mut().unwrap().cars[0].slot = Some(Item::Devil);
        advance(&mut room, 210)?;
        let pending = room
            .items()
            .unwrap()
            .casts
            .iter()
            .filter(|c| c.item == Item::Devil && c.phase == "pre")
            .map(|c| c.target)
            .collect::<Vec<_>>();
        assert_eq!(pending, if teams { vec![1, 3] } else { vec![1, 2, 3] });
        for tick in 211..=275 {
            advance(&mut room, tick)?;
        }
        let view = room.items().unwrap().presentation();
        for (target, phase) in [
            (1, Some("escape")),
            (2, (!teams).then_some("hit")),
            (3, Some("hit")),
        ] {
            let row = view
                .active
                .iter()
                .find(|c| c.item == Item::Devil && c.target == target);
            assert_eq!(
                row.map(|c| c.phase.as_str()),
                phase,
                "teams={teams}, target={target}"
            );
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn room_full_cube_display_and_pickup_share_the_restored_deadline() -> Result<(), String> {
    use crate::item_media::{Purpose, RaceItems};

    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = crate::assets::Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    for teams in [false, true] {
        let mut prepared = PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            "cotton5",
            "bazzi",
            crate::RaceOptions {
                mode: RaceMode::grid(true, teams),
                ..crate::RaceOptions::new(1)
            },
            crate::Region::Cn,
            None,
        )?;
        let mut r = roster(2);
        if teams {
            r = r.with_teams(vec![1, 2])?;
        }
        let start = {
            let mut probe = prepared.world_session(r.clone(), POLICY, None)?;
            probe.enable_items(938, vec![[1e5; 3]])?;
            for _ in 0..210 {
                probe.advance(&[])?;
            }
            probe.grid.frames()[0].position
        };
        let mut fill = start;
        fill[0] -= 10.;
        let mut site = start;
        site[0] += 10.;
        let boxes = [fill, fill, fill, site];
        let mut world = prepared.world_session(r, POLICY, None)?;
        world.enable_items(938, boxes.to_vec())?;
        let field = world.item_field.as_ref().unwrap();
        let karts = field.bank.karts.clone();
        let capacity = field.parameters[0].capacity;
        assert_eq!(field.bank.cube_ms, 2000);
        while world.steps() < 210 {
            world.advance(&[])?;
        }
        // Consecutive contacts fill the queue, then consume boxes without awards.
        for _ in 0..3 {
            world.grid.contact_fixture(0, fill, [0.; 3])?;
            world.advance(&[])?;
        }
        let full = world.items().unwrap();
        assert_eq!(full.cars[0].names().count(), capacity);
        let seed = full.rng;
        world.grid.contact_fixture(0, site, [0.; 3])?;
        world.advance(&[])?;
        let state = world.items().unwrap();
        assert!(state.events.is_empty());
        assert_eq!(state.rng, seed);
        let deadline = 338 * crate::TICK_MS;
        assert_eq!(state.presentation().taken[3], deadline);
        world.grid.contact_fixture(0, start, [0.; 3])?;
        while world.steps() < 338 {
            world.advance(&[])?;
        }
        let saved = world.checkpoint()?;
        for collect in [false, true] {
            world.restore(&saved)?;
            let mut media = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                karts.clone(),
                &boxes,
                teams,
                Purpose::Display,
            )?
            .media;
            let view = world.items().unwrap().presentation();
            assert_eq!(view.taken, [0, 0, 0, deadline]);
            media.accept_view(view, deadline - 1);
            assert!(media.placement("cube", 3, deadline - 1).is_none());
            assert!(media.placement("cube", 3, deadline).is_some());
            assert!(media.cues.is_empty());
            if collect {
                world.grid.contact_fixture(1, site, [0.; 3])?;
            }
            world.advance(&[])?;
            let state = world.items().unwrap();
            let view = state.presentation();
            assert_eq!(view.now, deadline);
            media.accept_view(view, deadline);
            if collect {
                assert_eq!(state.events.len(), 1);
                assert_eq!(state.events[0].owner, 1);
                assert_eq!(state.events[0].outcome, Outcome::Pickup(3));
                assert_eq!(media.cubes[3].ready, deadline + 2000);
            } else {
                assert!(state.events.is_empty());
                assert_eq!(state.rng, seed);
                assert_eq!(media.cubes[3].ready, 0);
            }
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
impl Authority {
    pub(crate) fn place_for_pickup(&mut self, at: [f64; 3], item: Item) -> Result<(), String> {
        self.world.item_field.as_mut().unwrap().bank.draws =
            openkart_rules::race_items::Draws::list(&[item.name().into()]);
        self.world.grid.contact_fixture(0, at, [0.; 3])?;
        Ok(())
    }
}
