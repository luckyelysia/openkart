use openkart_race_host::{
    authority::{Authority, Limits, MemoryResults, Phase},
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::Action,
    InputEdge, PreparedRace, RaceMode, RaceOptions, Region,
};

const RACE: RaceId = RaceId(42);

fn start(
    prepared: &mut PreparedRace,
    limit: Option<u32>,
    window: u32,
    mode: RaceMode,
) -> Result<Authority, String> {
    let roster = Roster::new(
        RACE,
        vec![
            Entry {
                slot: 1,
                participant: ParticipantId(2),
                vehicle: VehicleId(99),
            },
            Entry {
                slot: 0,
                participant: ParticipantId(1),
                vehicle: VehicleId(77),
            },
        ],
    )?;
    let roster = if mode == RaceMode::SpeedTeam {
        roster.with_teams(vec![1, 2])?
    } else {
        roster
    };
    let mut room = prepared.authority(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 30,
            grace_steps: 4,
            first_finish_steps: limit,
            finish_steps: window,
        },
    )?;
    let manifest = room.manifest().clone();
    room.begin_loading(0)?;
    assert!(room.loaded(0, RACE, ParticipantId(2), &manifest)?.is_none());
    assert!(room.loaded(0, RACE, ParticipantId(1), &manifest)?.is_some());
    Ok(room)
}
// Feed only input edges. Capture the commands so both deadline runs
// repeat the same race even if the original submission order changes.
fn drive(room: &mut Authority, prior: &mut [Action; 2]) -> Result<Vec<StepInput>, String> {
    let tick = room.steps() as u64;
    let mut batch = vec![];
    for (i, prev) in prior.iter_mut().enumerate() {
        let id = ParticipantId(i as u64 + 1);
        let x = if tick == 0 {
            0.
        } else {
            let o = room.observe(id)?;
            o.ahead[1].or(o.ahead[0]).or(o.ahead[2]).unwrap_or_default()[0]
        };

        let new = Action {
            forward: tick > 0,
            left: x > 2.,
            right: x < -2.,
            ..Default::default()
        };
        batch.push(StepInput::from_edges(
            RACE,
            id,
            tick,
            tick,
            new,
            new.edges(*prev, &mut [InputEdge::default(); 8]),
        )?);
        *prev = new;
    }
    batch.reverse();
    room.advance(RACE, tick + 1, &batch)?;
    Ok(batch)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn same_step_finishers_are_ranked_before_the_deadline_and_settled_once() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for mode in [RaceMode::SpeedSolo, RaceMode::SpeedTeam] {
        check_finish(data.as_ref(), mode)?;
    }
    Ok(())
}

fn check_finish(data: &std::path::Path, mode: RaceMode) -> Result<(), String> {
    let mut prepared = PreparedRace::load(
        data,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        RaceOptions {
            mode,
            ..RaceOptions::new(1)
        },
        Region::Cn,
    )?;
    let mut room = start(&mut prepared, None, 600, mode)?;
    let mut prior = [Action::default(); 2];

    let mut inputs = vec![];
    while room.steps() < 10000 && room.pending().is_none() {
        inputs.push(drive(&mut room, &mut prior)?);
    }
    let end = room.steps();
    let baseline = room.pending().ok_or("no result")?;
    assert_eq!(baseline.finishers.len(), 2);
    assert!(baseline.dnf.is_empty());
    assert_eq!(baseline.finishers[0].step, baseline.finishers[1].step);
    assert_eq!(baseline.finishers[0].step + 1, end);
    assert!(baseline.finishers[0].pass.time_ms() < baseline.finishers[1].pass.time_ms());
    assert!(room.frames()[0].finish_ms.is_some());
    assert_eq!(room.frames()[0].finish_ms, room.frames()[1].finish_ms);
    assert_eq!(baseline.finishers[0].rank, Some(1));
    assert_eq!(baseline.finishers[1].rank, Some(2));
    if mode == RaceMode::SpeedTeam {
        assert_eq!(
            baseline.winning_team(),
            Some(baseline.finishers[0].slot + 1)
        );
    } else {
        assert!(baseline.teams.is_empty());
    }
    for (deadline, window, success) in [(end, 0, true), (end - 1, 600, false)] {
        let mut test = start(&mut prepared, Some(deadline), window, mode)?;
        for (step, batch) in inputs.iter().take(deadline as usize).enumerate() {
            assert!(test.pending().is_none());
            let mut reordered = batch.clone();
            reordered.reverse();
            test.advance(RACE, step as u64 + 1, &reordered)?;
        }
        assert_eq!(test.phase(), Phase::Settling);
        let result = test.pending().ok_or("no settlement")?;
        assert_eq!(result.steps, deadline);
        if success {
            assert_eq!(result.winning_team(), baseline.winning_team());
            assert_eq!(baseline.finishers, result.finishers);
            assert!(result.dnf.is_empty());
        } else {
            assert_eq!(result.winning_team(), None);
            assert!(result.finishers.is_empty());
            assert_eq!(result.dnf, vec![ParticipantId(1), ParticipantId(2)]);
        }
        assert!(test.advance(RACE, deadline as u64 + 1, &[]).is_err());
        let mut store = MemoryResults::default();
        let receipt = store.commit(result.clone())?;
        assert_eq!(receipt, store.commit(result.clone())?);
        test.acknowledge(receipt)?;
        assert_eq!(test.phase(), Phase::Settled);
        assert_eq!(test.receipt().unwrap().results(), result.as_ref());
    }
    Ok(())
}
