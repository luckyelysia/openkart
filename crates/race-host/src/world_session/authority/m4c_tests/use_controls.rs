use super::*;

fn room(team: bool, kart: &str) -> Result<WorldSession, String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut pack = PreparedRace::load(
        data.as_ref(),
        "desert_I01",
        kart,
        "bazzi",
        crate::RaceOptions {
            mode: crate::RaceMode::grid(true, team),
            speed: crate::SpeedGrade::S4,
            ..crate::RaceOptions::new(3)
        },
        crate::Region::Cn,
    )?;
    let entries = if team {
        roster(2).with_teams(vec![1, 2])?
    } else {
        roster(2)
    };
    let mut world = pack.world_session(entries, POLICY, None)?;
    world.enable_items(42, vec![[1e5; 3]])?;
    Ok(world)
}

fn drive(world: &mut WorldSession, prior: &mut Action, held: Action) -> Result<(), String> {
    let step = u64::from(world.steps());
    let mut edges = [InputEdge::default(); 8];
    let input = StepInput::from_edges(
        RACE,
        ParticipantId(1),
        step,
        step,
        held,
        held.edges(*prior, &mut edges),
    )?;
    world.advance(&[input])?;
    *prior = held;
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_swap_cannot_use_an_item_or_hold_a_released_rocket() -> Result<(), String> {
    for team in [false, true] {
        let mut world = room(team, "cotton5")?;
        for _ in 0..210 {
            world.advance(&[])?;
        }
        let origin = world.grid.frames()[0];
        let pos = std::array::from_fn(|j| origin.position[j] + 16. * origin.forward[j]);
        world.grid.contact_fixture(1, pos, [0.; 3])?;
        world.items.as_mut().unwrap().cars[0].slot = Some(Item::Rocket);
        let mut prior = Action::default();
        let swap = Action {
            swap: true,
            ..Default::default()
        };
        drive(&mut world, &mut prior, swap)?;
        let state = world.items().unwrap();
        assert_eq!(state.cars[0].slot, Some(Item::Rocket));
        assert_eq!(state.presentation().aim(0), None);
        drive(
            &mut world,
            &mut prior,
            Action {
                boost: true,
                ..swap
            },
        )?;
        assert!(world.items().unwrap().cars[0].slot.is_none());
        drive(
            &mut world,
            &mut prior,
            Action {
                boost: true,
                ..swap
            },
        )?;
        assert_eq!(world.items().unwrap().presentation().aim(0), Some(Some(1)));
        drive(&mut world, &mut prior, swap)?;
        let state = world.items().unwrap();
        assert_eq!(state.presentation().aim(0), None);
        assert_eq!(state.casts.len(), 1);
        assert_eq!(state.casts[0].target, 1);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_use_arms_a_manual_dual_burst_even_with_an_empty_slot() -> Result<(), String> {
    for team in [false, true] {
        let mut world = room(team, "protoXM")?;
        world.advance(&[])?;
        let initial = world.checkpoint()?;
        for use_key in [false, true] {
            world.restore(&initial)?;
            let mut prior = Action::default();
            let (mut tapped, mut armed, mut burst) = (false, false, false);
            for step in 0..650 {
                if step == 330 {
                    world.items.as_mut().unwrap().cars[0].slot = Some(Item::Booster);
                }
                let tap = !tapped && world.grid.frames()[0].projected_dual_mode() == 1;
                if tap {
                    assert!(world.items().unwrap().cars[0].slot.is_none());
                }
                tapped |= tap;
                drive(
                    &mut world,
                    &mut prior,
                    Action {
                        forward: step >= 190,
                        boost: step == 330 || tap && use_key,
                        swap: tap && !use_key,
                        ..Default::default()
                    },
                )?;
                let frame = world.grid.frames()[0];
                armed |= frame.motion.is_some_and(|m| m.dual_ready);
                burst |= frame.booster_state == 10;
                if burst || tapped && frame.booster_state == 0 {
                    break;
                }
            }
            assert_eq!(
                (tapped, armed, burst),
                (true, use_key, use_key),
                "team={team}"
            );
        }
    }
    Ok(())
}
