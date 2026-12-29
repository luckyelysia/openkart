use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_water_fly_checks_the_first_registered_team_guard() -> Result<(), String> {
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
    let drivers = roster(4).with_teams(vec![1, 1, 2, 2])?;
    let mut world = prepared.world_session(drivers, POLICY, None)?;
    world.enable_items(42, vec![[1e5; 3]])?;
    for _ in 0..210 {
        world.advance(&[])?;
    }
    let origin = world.grid.frames()[0];
    for (i, ahead) in [0., 9., 16., -10.].into_iter().enumerate() {
        let position = std::array::from_fn(|j| origin.position[j] + ahead * origin.forward[j]);
        world.grid.contact_fixture(i, position, [0.; 3])?;
    }
    world.items.as_mut().unwrap().cars[0].slot = Some(Item::WaterFly);
    world.advance(&[tap(210, 1)])?;
    let flight = world
        .items()
        .unwrap()
        .casts
        .iter()
        .find(|c| c.item == Item::WaterFly)
        .ok_or("no water fly in flight")?;
    let target = flight.target;
    assert!(matches!(target, 2 | 3));
    let ally = target ^ 1;
    let impact = u64::from(flight.impact.div_ceil(crate::TICK_MS));
    while u64::from(world.steps()) + 4 < impact {
        world.advance(&[])?;
    }
    let before = world.checkpoint()?;
    for shield_first in [true, false] {
        world.restore(&before)?;
        let state = world.items.as_mut().unwrap();
        state.cars[target].slot = Some(Item::Shield);
        state.cars[ally].slot = Some(Item::Angel);
        let order = if shield_first {
            [target, ally]
        } else {
            [ally, target]
        };
        for seat in order {
            world.advance(&[tap(world.steps().into(), seat as u64 + 1)])?;
        }
        while u64::from(world.steps()) < impact {
            world.advance(&[])?;
        }
        let state = world.items().unwrap();
        let expiry = state.cars[target].shield_expiry();
        assert!(expiry > impact);
        assert!(state
            .casts
            .iter()
            .any(|c| c.item == Item::Angel && c.owner == ally && c.target == target));
        world.advance(&[])?;
        let state = world.items().unwrap();
        assert!(state.events.iter().any(|e| e.item == Item::WaterFly
            && e.target == target as u8
            && e.outcome == Outcome::Blocked));
        assert_eq!(state.cars[target].hit_until, 0);
        assert_eq!(
            state.cars[target].shield_expiry(),
            if shield_first { 0 } else { expiry }
        );
    }
    Ok(())
}
