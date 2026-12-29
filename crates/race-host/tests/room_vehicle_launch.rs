use openkart_race_host::{
    authority::{Limits, MemoryResults},
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::Action,
    GridPack, InputEdge, RaceMode, RaceOptions, Region,
};
use std::path::Path;

fn launch(data: &Path, items: bool, teams: bool, karts: [&str; 2]) -> Result<[f64; 2], String> {
    let mode = RaceMode::grid(items, teams);
    // Match the ordered, shared course reader used in multi-driver admission.
    let mut grid = GridPack::new(
        data,
        Region::Cn,
        "village_R01",
        RaceOptions {
            mode,
            ..RaceOptions::new(1)
        },
    );
    let mut local = grid.driver(karts[0], "bazzi", None)?;
    let race = RaceId(42);
    let mut roster = Roster::new(
        race,
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(20 - u64::from(slot)),
            })
            .collect(),
    )?;
    if teams {
        roster = roster.with_teams(vec![1, 2])?;
    }
    let mut room = local.authority_with_peers(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 12,
        },
        std::iter::once_with(|| grid.driver(karts[1], "bazzi", None)),
    )?;
    if items {
        // Keep pickups outside the launch corridor.
        room.enable_items(938, vec![[1e5; 3]])?;
    }
    let manifest = room.manifest().clone();
    assert_eq!(manifest.rules.mode, mode);
    assert_eq!(manifest.rules.items.is_some(), items);
    assert_eq!(manifest.rules.teams.is_some(), teams);
    room.begin_loading(0)?;
    assert_eq!(room.loaded(1, race, ParticipantId(1), &manifest)?, None);
    let go = room
        .loaded(2, race, ParticipantId(2), &manifest)?
        .ok_or("missing GO")?;
    let drive = |now: u64| {
        let step = now - 3;
        let action = Action {
            forward: now >= go + 2,
            ..Default::default()
        };
        let previous = Action {
            forward: now > go + 2,
            ..Default::default()
        };
        let mut storage = [InputEdge::default(); 8];
        let edges = action.edges(previous, &mut storage);
        let input = |id| StepInput::from_edges(race, ParticipantId(id), step, step, action, edges);
        Ok::<_, String>([input(1)?, input(2)?])
    };
    for now in 3..go + 2 {
        room.advance(race, now, &drive(now)?)?;
    }
    let saved = room.checkpoint()?;
    for now in go + 2..go + 52 {
        room.advance(race, now, &drive(now)?)?;
    }
    let expected = room.frames().to_vec();
    room.restore(&saved)?;
    for now in go + 2..go + 52 {
        room.advance(race, now, &drive(now)?)?;
    }
    assert_eq!(room.frames(), expected);

    // Drop both streams. A failed single-driver rematch must preserve the
    // committed two-driver result and the original room configuration.
    for now in go + 52..go + 70 {
        if room.pending().is_some() {
            break;
        }
        room.advance(race, now, &[])?;
    }
    let result = room.pending().ok_or("no pending result")?;
    assert_eq!(result.dnf.len(), 2);
    let receipt = MemoryResults::default().commit(result)?;
    room.acknowledge(receipt.clone())?;
    let err = room.rematch(&mut local, RaceId(race.0 + 1)).unwrap_err();
    assert!(err.contains("Independent vehicles"), "{err}");
    assert_eq!(room.receipt(), Some(&receipt));
    assert_eq!(room.manifest(), &manifest);
    Ok([0, 1].map(|slot| expected[slot].speed_kmh))
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and isolated OPENKART_GHOST_DIR"]
fn room_launch_follows_each_kart_across_seats_and_modes() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data")?;
    std::env::var_os("OPENKART_GHOST_DIR").ok_or("missing isolated ghost directory")?;
    for teams in [false, true] {
        for seats in [["dragonSaberX", "888Item9"], ["888Item9", "dragonSaberX"]] {
            let speed = launch(data.as_ref(), false, teams, seats)?;
            let item = launch(data.as_ref(), true, teams, seats)?;
            // The two stock vehicles have opposite launch advantages. A shared
            // per-grid launch policy or a seat-order mixup breaks this comparison.
            for (slot, kart) in seats.iter().enumerate() {
                let (faster, slower) = if *kart == "dragonSaberX" {
                    (speed[slot], item[slot])
                } else {
                    (item[slot], speed[slot])
                };
                assert!(
                    faster > slower && slower > 0.,
                    "teams={teams} seats={seats:?} slot={slot} speed={speed:?} item={item:?}"
                );
            }
        }
    }
    Ok(())
}
