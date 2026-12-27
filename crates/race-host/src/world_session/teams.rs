use super::*;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TeamScore {
    pub team_id: u8,
    pub points: u8,
    pub best_rank: Option<u8>,
}

impl TeamScore {
    /// A table with no finishers is ordered by ID for display only.
    pub fn winner(standings: &[Self]) -> Option<u8> {
        standings
            .first()
            .filter(|s| s.best_rank.is_some())
            .map(|s| s.team_id)
    }

    /// The same ranking contract is used for accepted gates and recovered receipts.
    pub fn from_ranked_slots(
        roster: &Roster,
        items: bool,
        ranks: impl IntoIterator<Item = (u8, u8)>,
    ) -> Result<Vec<Self>, String> {
        let mut scores = Self::collect_ranks(roster, ranks, |team, index| {
            team.points += crate::match_rules::TEAM_POINTS[index];
        })?;
        // Item races still report points, but only the first finisher decides the win.
        // In speed races the first finisher breaks a points tie.
        scores.sort_by_key(|s| {
            (
                std::cmp::Reverse(if items { 0 } else { s.points }),
                s.best_rank.unwrap_or(9),
                s.team_id,
            )
        });
        Ok(scores)
    }

    /// Project accepted field finishes into the usual result table. Totals
    /// for teams 1 and 2 must be supplied by the authority. A missing finish
    /// or a split first place cannot be decided from grid order.
    pub fn from_dead_racing_gates(
        roster: &Roster,
        finishers: &[crate::GateEvent],
        totals: [u8; 2],
    ) -> Result<Vec<Self>, String> {
        let ids = roster.teams().ok_or("Missing Dead Racing teams")?;
        if !openkart_rules::dead_racing::valid_teams(ids.iter().copied()) {
            return Err("Invalid Dead Racing teams".into());
        }
        let first = finishers.first().ok_or("No confirmed first finisher")?;
        let mut previous = first.pass.time_ms();
        for gate in finishers {
            let time = gate.pass.time_ms();
            if !time.is_finite() || time < previous {
                return Err("Invalid finish time or order".into());
            }
            previous = time;
        }
        let mut scores = Self::collect_ranks(roster, ranked_slots(finishers), |_, _| {})?;
        for team in &mut scores {
            team.points = totals[usize::from(team.team_id - 1)];
        }
        scores.sort_by_key(|team| team.best_rank.unwrap_or(9));
        if let Some(rank) = scores[1].best_rank {
            let other = &finishers[usize::from(rank - 1)];
            if other.pass.time_ms() == first.pass.time_ms() {
                return Err("Unresolved Dead Racing tie for first".into());
            }
        }
        Ok(scores)
    }

    fn collect_ranks(
        roster: &Roster,
        ranks: impl IntoIterator<Item = (u8, u8)>,
        mut score: impl FnMut(&mut Self, usize),
    ) -> Result<Vec<Self>, String> {
        let Some(ids) = roster.teams() else {
            return Ok(vec![]);
        };
        let mut scores = Vec::new();
        for &team_id in ids {
            if !scores.iter().any(|s: &Self| s.team_id == team_id) {
                scores.push(Self {
                    team_id,
                    points: 0,
                    best_rank: None,
                });
            }
        }
        let mut scored = [false; 8];
        for (index, (slot, rank)) in ranks.into_iter().enumerate() {
            let i = roster
                .entries()
                .iter()
                .position(|e| e.slot == slot)
                .ok_or("Unknown finisher")?;
            if scored[i] || rank != index as u8 + 1 {
                return Err("Invalid team finish order".into());
            }
            scored[i] = true;
            let team = scores.iter_mut().find(|s| s.team_id == ids[i]).unwrap();
            score(team, index);
            team.best_rank.get_or_insert(rank);
        }
        Ok(scores)
    }
}

/// Only a caller with both display totals can project practice results.
/// Abandonment before the first finish leaves the accepted list empty.
pub(super) fn practice_scores(
    roster: &Roster,
    finishers: &[crate::GateEvent],
    totals: Option<[u8; 2]>,
) -> Result<Vec<TeamScore>, String> {
    TeamScore::from_dead_racing_gates(roster, finishers, totals.ok_or("Missing team totals")?)
}

pub(super) fn standings(
    roster: &Roster,
    finishers: &[crate::GateEvent],
    items: bool,
) -> Result<Vec<TeamScore>, String> {
    TeamScore::from_ranked_slots(roster, items, ranked_slots(finishers))
}

fn ranked_slots(finishers: &[crate::GateEvent]) -> impl Iterator<Item = (u8, u8)> + '_ {
    finishers
        .iter()
        .map(|f| (f.slot, f.rank.filter(|_| f.pass.finish).unwrap_or(0)))
}

#[cfg(test)]
mod fixtures {
    use crate::GateEvent;
    use openkart_simulation::race_driver::GatePass;

    pub(super) fn finish(slot: u8, rank: u8, time: f64) -> GateEvent {
        GateEvent {
            id: u64::from(rank - 1),
            step: 0,
            slot,
            rank: Some(rank),
            pass: GatePass {
                gate: 0,
                lap: 1,
                fraction: time,
                t0: 0.,
                t1: 1.,
                finish: true,
            },
        }
    }
}

#[cfg(test)]
mod ordinary {
    use super::fixtures::finish;
    use super::*;
    use crate::host::inputs::{Entry, RaceId, VehicleId};

    const A: u8 = 8;
    const B: u8 = 3;
    const C: u8 = 1;

    fn sparse() -> Roster {
        let entries = [4, 7, 0, 5, 2].map(|slot| Entry {
            slot,
            participant: ParticipantId(20 + u64::from(slot)),
            vehicle: VehicleId(40 - u64::from(slot)),
        });
        // Sorted slots: 0, 2, 4, 5, 7. A has the highest ID to expose ID-based ties.
        Roster::new(RaceId(42), entries.to_vec())
            .unwrap()
            .with_teams(vec![B, A, C, B, A])
            .unwrap()
    }

    fn score(team_id: u8, points: u8, best_rank: Option<u8>) -> TeamScore {
        TeamScore {
            team_id,
            points,
            best_rank,
        }
    }

    fn check(
        field: &Roster,
        ranks: &[(u8, u8)],
        items: bool,
        expected: &[TeamScore],
        winner: Option<u8>,
    ) {
        let gates: Vec<_> = ranks
            .iter()
            .map(|&(slot, rank)| finish(slot, rank, f64::from(rank) / 10.))
            .collect();
        let live = standings(field, &gates, items).unwrap();
        let receipt = TeamScore::from_ranked_slots(field, items, ranks.iter().copied()).unwrap();
        assert_eq!(live, expected, "gates, items={items}");
        assert_eq!(receipt, expected, "receipt, items={items}");
        assert_eq!(TeamScore::winner(&live), winner);
        assert_eq!(TeamScore::winner(&receipt), winner);
    }

    #[test]
    fn speed_rewards_points_but_items_reward_first_place() {
        let field = sparse();
        let ranks = [(7, 1), (0, 2), (5, 3)];
        let mut table = [
            score(B, 14, Some(2)),
            score(A, 10, Some(1)),
            score(C, 0, None),
        ];
        check(&field, &ranks, false, &table, Some(B));
        table.swap(0, 1);
        check(&field, &ranks, true, &table, Some(A));
    }

    #[test]
    fn first_place_breaks_a_points_tie_even_against_a_lower_team_id() {
        let field = sparse();
        let ranks = [(7, 1), (0, 2), (5, 3), (4, 4), (2, 5)];
        let table = [
            score(A, 14, Some(1)),
            score(B, 14, Some(2)),
            score(C, 5, Some(4)),
        ];
        for items in [false, true] {
            check(&field, &ranks, items, &table, Some(A));
        }
    }

    #[test]
    fn no_finishers_show_teams_by_id_and_solo_shows_no_table() {
        let field = sparse();
        let table = [score(C, 0, None), score(B, 0, None), score(A, 0, None)];
        let solo = super::super::m1_world::roster(2);
        for items in [false, true] {
            check(&field, &[], items, &table, None);
            check(&solo, &[(1, 1), (0, 2)], items, &[], None);
        }
    }

    #[test]
    fn all_eight_places_score_in_both_modes() {
        let field = super::super::m1_world::roster(8)
            .with_teams(vec![1, 2, 3, 4, 5, 6, 7, 8])
            .unwrap();
        let ranks: Vec<_> = (0..8).rev().zip(1..=8).collect();
        let table = [
            score(8, 10, Some(1)),
            score(7, 8, Some(2)),
            score(6, 6, Some(3)),
            score(5, 5, Some(4)),
            score(4, 4, Some(5)),
            score(3, 3, Some(6)),
            score(2, 2, Some(7)),
            score(1, 1, Some(8)),
        ];
        for items in [false, true] {
            check(&field, &ranks, items, &table, Some(8));
        }
    }

    #[test]
    fn both_modes_reject_incomplete_or_inconsistent_finishes() {
        let field = sparse();
        let first = finish(7, 1, 0.1);
        let mut missing = finish(0, 2, 0.2);
        missing.rank = None;
        let mut crossing = finish(0, 2, 0.2);
        crossing.pass.finish = false;
        for items in [false, true] {
            for (gate, rank) in [
                (missing, (0, 0)),
                (crossing, (0, 0)),
                (finish(7, 2, 0.2), (7, 2)),
                (finish(0, 1, 0.2), (0, 1)),
                (finish(0, 3, 0.2), (0, 3)),
                (finish(1, 2, 0.2), (1, 2)),
            ] {
                let live = standings(&field, &[first, gate], items);
                let receipt = TeamScore::from_ranked_slots(&field, items, [(7, 1), rank]);
                assert!(live.is_err(), "gates, items={items}, slot/rank={rank:?}");
                assert!(
                    receipt.is_err(),
                    "receipt, items={items}, slot/rank={rank:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod dead_racing {
    use super::fixtures::finish;
    use super::*;
    use crate::GateEvent;

    #[test]
    fn first_team_wins_with_supplied_totals_even_when_points_disagree() {
        let field = super::super::m1_world::roster(4)
            .with_teams(vec![2, 1, 1, 2])
            .unwrap();
        let gates = [finish(0, 1, 0.1), finish(1, 2, 0.2), finish(2, 3, 0.3)];
        let scores = TeamScore::from_dead_racing_gates(&field, &gates, [31, 7]).unwrap();
        assert_eq!(TeamScore::winner(&scores), Some(2));
        assert_eq!((scores[0].points, scores[1].points), (7, 31));
        assert_eq!(
            (scores[0].best_rank, scores[1].best_rank),
            (Some(1), Some(2))
        );
        assert_eq!(
            TeamScore::winner(&standings(&field, &gates, false).unwrap()),
            Some(1)
        );
    }

    #[test]
    fn sparse_grid_uses_roster_identity_and_keeps_unranked_opponents() {
        use crate::host::inputs::{Entry, RaceId, VehicleId};
        let entries = [7, 2, 4, 0].map(|slot| Entry {
            slot,
            participant: ParticipantId(u64::from(slot)),
            vehicle: VehicleId(u64::from(slot)),
        });
        let field = Roster::new(RaceId(42), entries.to_vec()).unwrap();
        let score = |field: &Roster, slot| {
            TeamScore::from_dead_racing_gates(field, &[finish(slot, 1, 0.5)], [4, 9])
        };
        assert!(score(&field, 7).is_err());
        assert!(score(&field.clone().with_teams(vec![1, 1, 1, 2]).unwrap(), 7).is_err());
        let field = field.with_teams(vec![1, 2, 1, 2]).unwrap();
        assert!(score(&field, 3).is_err());
        let scores = score(&field, 7).unwrap();
        assert_eq!(TeamScore::winner(&scores), Some(2));
        assert_eq!((scores[1].best_rank, scores[1].points), (None, 4));
    }

    #[test]
    fn practice_requires_external_totals_and_a_decidable_first_team() {
        let field = super::super::m1_world::roster(4)
            .with_teams(vec![2, 2, 1, 1])
            .unwrap();
        let first = finish(0, 1, 0.5);
        let totals = Some([255, 0]);
        assert!(practice_scores(&field, &[], totals).is_err());
        assert!(practice_scores(&field, &[first], None).is_err());
        assert!(practice_scores(&field, &[first, finish(2, 2, 0.5)], totals).is_err());
        let scores = practice_scores(&field, &[first], totals).unwrap();
        assert_eq!(TeamScore::winner(&scores), Some(2));
        assert_eq!((scores[0].points, scores[1].points), (0, 255));
    }

    #[test]
    fn slot_order_cannot_resolve_an_unknown_outcome() {
        let field = super::super::m1_world::roster(4)
            .with_teams(vec![1, 1, 2, 2])
            .unwrap();
        let score = |gates: &[GateEvent]| TeamScore::from_dead_racing_gates(&field, gates, [0, 0]);
        assert!(score(&[]).is_err());
        let mut gates = [finish(0, 1, 0.1), finish(1, 2, 0.1), finish(2, 3, 0.1)];
        assert!(score(&gates).is_err());
        gates[2].pass.fraction = 0.2;
        assert_eq!(TeamScore::winner(&score(&gates).unwrap()), Some(1));
        gates[2].pass.fraction = 0.05;
        assert!(score(&gates).is_err());
        gates[2].pass.fraction = f64::NAN;
        assert!(score(&gates).is_err());
        gates[2] = finish(0, 3, 0.2);
        assert!(score(&gates).is_err());
        gates[2] = finish(2, 4, 0.2);
        assert!(score(&gates).is_err());
        gates[2] = finish(2, 3, 0.2);
        gates[2].pass.finish = false;
        assert!(score(&gates).is_err());
    }
}
