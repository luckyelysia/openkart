//! A story inventory limit must not leak into ordinary item grids.
use openkart_race_host::{
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::Action,
    AssetKind, EquipmentItem, InputEdge, PreparedRace, RaceMode, RaceOptions, RacePack, Region,
};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated ghost storage"]
fn ordinary_grids_keep_the_third_slot_on_story_karts() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    for mission in [
        "chapter_penguin:12:0",
        "chapter_fengshen2:13:0",
        "chapter_mabinogi:14:0",
        "chapter_camelot:9:0",
    ] {
        let id = pack
            .story_mission(mission)?
            .kart
            .ok_or("expected a fixed kart")?;
        let kart = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?;
        for teams in [false, true] {
            let mut race = PreparedRace::load_room_driver(
                data.as_ref(),
                "village_R01",
                &kart,
                "bazzi",
                RaceOptions {
                    mode: RaceMode::grid(true, teams),
                    ..RaceOptions::new(1)
                },
                Region::Cn,
                None,
            )?;
            check_pickups(&mut race, teams, &kart)?;
        }
    }
    Ok(())
}

fn check_pickups(race: &mut PreparedRace, teams: bool, kart: &str) -> Result<(), String> {
    let id = RaceId(42);
    let mut roster = Roster::new(
        id,
        (0..4)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
            })
            .collect(),
    )?;
    if teams {
        roster = roster.with_teams(vec![1, 2, 1, 2])?;
    }
    let policy = Policy {
        ahead: 2,
        hold_steps: 1,
    };
    let drive = |tick| {
        let held = Action {
            forward: tick > 0,
            ..Default::default()
        };
        let prior = Action {
            forward: tick > 1,
            ..Default::default()
        };
        let mut storage = [InputEdge::default(); 8];
        let edges = held.edges(prior, &mut storage);
        StepInput::from_edges(id, ParticipantId(1), tick, tick, held, edges)
    };
    // Measure a reachable spot with the same loadout. No inventory writes
    // or simulated item receipts, including for karts with a starting item.
    let mut probe = race.world_session(roster.clone(), policy, None)?;
    probe.enable_items(42, vec![[1e5; 3]])?;
    for tick in 0..209 {
        probe.advance(&[drive(tick)?])?;
    }
    let position = probe.advance(&[drive(209)?])?[0].position;
    let initial = probe.items().unwrap().cars[0].names().count();
    assert!(initial < 3);
    let mut world = race.world_session(roster, policy, None)?;
    world.enable_items(42, vec![position; 3])?;
    for tick in 0..222 {
        world.advance(&[drive(tick)?])?;
    }
    let state = world.items().unwrap();
    assert_eq!(state.capacity[0], 3, "{kart} teams={teams}");
    assert!(
        state.ready.iter().all(|&ready| ready > 222),
        "{kart} teams={teams}"
    );
    assert_eq!(state.cars[0].names().count(), 3, "{kart} teams={teams}");
    Ok(())
}
