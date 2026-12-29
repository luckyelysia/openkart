use super::*;
use crate::{
    authority::{Limits, MemoryResults, Phase},
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    item_media::{Purpose, RaceItems},
    session::{live::DrivingInput, Action, FieldStatus},
    InputEdge, PreparedRace, RaceOptions, Region,
};

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn room_leader_retirement_changes_the_last_live_projection() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let load = || {
        PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            "cotton5",
            "bazzi",
            RaceOptions {
                mode: crate::RaceMode::ItemTeam,
                ..RaceOptions::new(1)
            },
            Region::Cn,
            None,
        )
    };
    let mut prepared = load()?;
    let roster = Roster::new(
        RaceId(42),
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(20 - u64::from(slot)),
            })
            .collect(),
    )?
    .with_teams(vec![1, 2])?;
    let mut grid = prepared.authority(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 20,
            grace_steps: 4,
            first_finish_steps: Some(300),
            finish_steps: 50,
        },
    )?;
    let boxes = [[142.5, 27., -527.5]];
    grid.enable_items(88, boxes.to_vec())?;
    let mut store = MemoryResults::default();
    let mut prior_receipt = None;
    for (race, leader) in [(RaceId(42), 1usize), (RaceId(43), 0)] {
        let manifest = grid.manifest().clone();
        assert_eq!(manifest.roster.race(), race);
        assert!(grid.receipt().is_none());
        grid.begin_loading(0)?;
        for seat in manifest.roster.entries() {
            grid.loaded(0, race, seat.participant, &manifest)?;
        }
        let mut prev = [Action::default(); 2];
        let mut samples = Vec::new();
        for tick in 1..=300 {
            let mut batch = Vec::new();
            for seat in manifest.roster.entries() {
                let slot = seat.slot as usize;
                if slot == leader && tick >= 295 {
                    continue;
                }
                let held = Action {
                    forward: slot == leader && tick > 195,
                    ..Default::default()
                };
                let mut edges = [InputEdge::default(); 8];
                batch.push(StepInput::from_edges(
                    race,
                    seat.participant,
                    tick - 1,
                    tick - 1,
                    held,
                    held.edges(prev[slot], &mut edges),
                )?);
                prev[slot] = held;
            }
            grid.advance(race, tick, &batch)?;
            if tick < 298 {
                continue;
            }
            let mut dnf = [false; 8];
            for seat in manifest.roster.entries() {
                dnf[seat.slot as usize] = grid.is_dnf(seat.participant)?;
            }
            assert!(
                grid.frames()[leader].continuous_distance
                    > grid.frames()[1 - leader].continuous_distance
            );
            assert_eq!(dnf[leader], tick >= 299);
            assert_eq!(dnf[1 - leader], tick == 300);
            let mut update = FieldUpdate {
                step: grid.steps(),
                frames: grid.frames().to_vec(),
                receipt: None,
                status: FieldStatus {
                    team: Some(2),
                    dnf,
                    scores: grid.team_scores()?,
                    item_view: Some(grid.items().unwrap().presentation()),
                    ..Default::default()
                },
            };
            let receipt = if let Some(result) = grid.pending() {
                assert_eq!(grid.phase(), Phase::Settling);
                assert!(grid.receipt().is_none());
                samples.push(update.clone());
                assert_eq!(tick, 300);
                assert_eq!(result.dnf, [ParticipantId(1), ParticipantId(2)]);
                assert!(result.finishers.is_empty());
                assert_eq!(TeamScore::winner(&result.teams), None);
                if let Some(old) = prior_receipt.take() {
                    assert!(grid.acknowledge(old).is_err());
                    assert_eq!(grid.phase(), Phase::Settling);
                    assert_eq!(grid.pending().as_ref(), Some(&result));
                }
                let receipt = store.commit(result)?;
                grid.acknowledge(receipt.clone())?;
                let results = receipt.results();
                let ranks = results
                    .manifest
                    .roster
                    .entries()
                    .iter()
                    .map(|seat| {
                        results
                            .finishers
                            .iter()
                            .find(|f| f.slot == seat.slot)
                            .and_then(|f| f.rank)
                    })
                    .collect();
                prior_receipt = Some(receipt);
                Some(ranks)
            } else {
                None
            };
            update.receipt = receipt;
            samples.push(update);
        }
        assert_eq!(grid.phase(), Phase::Settled);
        // Deliver the same receipt with and without the live retirement frame.
        for (skip, wait) in [(false, false), (true, false), (false, true), (true, true)] {
            let updates = samples
                .iter()
                .filter(|s| {
                    !(skip && s.step == 299) && (wait || s.step != 300 || s.receipt.is_some())
                })
                .cloned()
                .collect::<Vec<_>>()
                .into_iter();
            let feed = super::super::room_pets::Feed {
                manifest: manifest.clone(),
                updates,
            };
            let mut race = load()?.0;
            race.follow_field(2, Some(1), feed)?;
            let kart = race.loadout.kart_item_id.ok_or("missing kart")?;
            let mut client = crate::assets::Client::open_with_region(data.as_ref(), Region::Cn)?;
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![kart; 2],
                &boxes,
                true,
                Purpose::Display,
            )?;
            bank.equip(race.loadout.rider, 2)?;
            bank.media.focus = 1;
            let sub = race.feed.as_mut().unwrap();
            sub.items = Some(bank.media);
            sub.start()?;
            let mut input = DrivingInput::new(Default::default());
            let mut results = Results::default();
            let names = ["A", "B"].map(str::to_owned);
            let mut seen = Vec::new();
            while let Some(mut update) = sub.poll(&mut input, None)? {
                seen.push((update.step, update.receipt.is_some()));
                let ranks = ParticipantProgress::grid_ranks(
                    &update.frames,
                    1,
                    update.receipt.as_deref(),
                    sub.status.dnf,
                );
                let outcome =
                    results.accept(&mut update.frames, update.receipt.as_deref(), sub, &names);
                if update.receipt.is_none() {
                    assert_eq!(outcome, None);
                    assert!(results.rows.is_empty());
                    if update.step == 300 {
                        assert!(wait);
                        assert_eq!(ranks, [None, None]);
                        continue;
                    }
                    assert_eq!(ranks[leader], (update.step == 298).then_some(1));
                    assert_eq!(
                        ranks[1 - leader],
                        Some(if update.step == 298 { 2 } else { 1 })
                    );
                } else {
                    assert_eq!(outcome, Some(FinishOutcome::MissedTarget));
                    assert_eq!(ranks, [None, None]);
                    let reference = if skip { leader } else { 1 - leader };
                    assert_eq!(results.live_item_leading_team, Some(reference as u8 + 1));
                    for (row, frame) in update.frames.iter().enumerate() {
                        assert_eq!(
                            frame.rider.as_ref().unwrap().finish_motion,
                            if grid_slot(1, row) == reference {
                                12
                            } else {
                                13
                            }
                        );
                    }
                }
            }
            let mut expected = vec![(298, false)];
            if !skip {
                expected.push((299, false));
            }
            if wait {
                expected.push((300, false));
            }
            expected.push((300, true));
            assert_eq!(seen, expected);
            assert_eq!(
                results
                    .rows
                    .iter()
                    .map(|r| (r.slot, r.rank, r.finish))
                    .collect::<Vec<_>>(),
                [(0, None, None), (1, None, None)]
            );
        }
        if race == RaceId(42) {
            grid.rematch(&mut prepared, RaceId(43))?;
        }
    }
    Ok(())
}
