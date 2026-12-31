//! Project the authoritative receipt into the camera's driver order and the result list.
mod observer;
use crate::host::hud::ParticipantProgress;
use crate::session::feed::{FieldUpdate, FocusSelection};
use crate::{RolloutFrame, TeamScore};
pub(crate) use observer::Spectator;
use openkart_race_hud::finish::FinishOutcome;

impl FocusSelection for Option<&mut Spectator> {
    fn sample(self, update: &FieldUpdate) -> Option<usize> {
        let observer = self?;
        // A retired driver's frame freezes. The first committed input has time zero.
        let now = update.step.saturating_sub(1).wrapping_mul(crate::TICK_MS);
        observer.sample(
            now,
            &update.frames,
            update.receipt.as_deref(),
            update.status.dnf,
        );
        Some(observer.seat().unwrap_or(usize::MAX))
    }
}

#[derive(Debug)]
pub(crate) struct Row {
    pub slot: usize,
    pub rank: Option<u8>,
    pub team: Option<u8>,
    pub name: String,
    pub finish: Option<f64>,
}

impl Row {
    fn outcome(&self, winning_team: Option<u8>) -> FinishOutcome {
        let won = match self.team {
            Some(team) => Some(team) == winning_team && self.rank.is_some(),
            None => self.rank == Some(1),
        };
        if won {
            FinishOutcome::BeatTarget
        } else {
            FinishOutcome::MissedTarget
        }
    }
}

/// The camera driver moves to row zero. Other seats retain grid order.
pub(crate) fn grid_slot(focus: usize, row: usize) -> usize {
    match row {
        0 => focus,
        i if i <= focus => i - 1,
        i => i,
    }
}

/// A natural finish triggers the finish gesture immediately, before the
/// winner is known. The projection owns one-shot delivery per driver.
fn project(
    frames: &mut [RolloutFrame],
    focus: usize,
    ranks: Option<&[Option<u8>]>,
    teams: Option<&[u8]>,
    names: &[String],
    item_reference_team: Option<u8>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for (i, frame) in frames.iter_mut().enumerate() {
        let slot = grid_slot(focus, i);
        let mut motion = if frame.finish_ms.is_some() {
            FinishOutcome::BeatTarget.rider_motion()
        } else {
            0
        };
        if let Some(ranks) = ranks {
            let row = Row {
                slot,
                rank: ranks[slot],
                team: teams.map(|ids| ids[slot]),
                name: names[slot].clone(),
                finish: frame.finish_ms,
            };
            if row.rank.is_none() {
                motion = if item_reference_team.is_some() && row.team == item_reference_team {
                    FinishOutcome::BeatTarget
                } else {
                    FinishOutcome::MissedTarget
                }
                .rider_motion();
            }
            rows.push(row);
        }
        if let Some(pose) = &mut frame.rider {
            pose.finish_motion = motion;
        }
    }
    rows.sort_by_key(|r| (r.rank.unwrap_or(u8::MAX), r.slot));
    rows
}

#[derive(Default)]
pub(crate) struct Results {
    pub observer: Option<Spectator>,
    pub rows: Vec<Row>,
    pub scores: Vec<TeamScore>,
    pub perfect: Option<bool>,
    pub details_by_seat: Vec<crate::ResultDetail>,
    pub slot: Option<usize>,
    pub age_ms: f64,
    pub pages: ResultPages,
    pub native_pages: bool,
    pub live_names: bool,
    pub native_mode: Option<crate::RaceMode>,
    pub podium_positions: [Option<[f64; 2]>; 8],
    pub notice: Option<crate::host::hud::RoomNotice>,
    pub(crate) live_item_leading_team: Option<u8>,
    pub(crate) finish_count_ms: Option<u32>,
    pub(crate) finish_countdown_seen: bool,
    pub(crate) first_crossing: Option<bool>,
}

#[derive(Default)]
pub(crate) struct ResultPages {
    second: bool,
    phase: PagePhase,
    started_at: Option<f64>,
    hold_started_at: Option<f64>,
}

#[derive(Clone, Copy, Default)]
enum PagePhase {
    #[default]
    Waiting,
    Ready,
    Entering,
    Holding,
    Leaving,
    Closed,
}

impl ResultPages {
    fn advance(&mut self, now: f64, staged: bool) -> bool {
        use PagePhase::*;
        if matches!(self.phase, Waiting) {
            if now < Results::RACE_OVER_MS {
                return false;
            }
            self.phase = Ready;
            // Local speed races dispatch the result stage on the next update,
            // even when the last racing frame arrived past the deadline.
            if staged {
                return false;
            }
        }
        if matches!(self.phase, Ready) {
            self.phase = Entering;
            self.started_at = Some(now);
            return false;
        }
        let start = *self.started_at.get_or_insert(now);
        let elapsed = now - start;
        self.phase = match self.phase {
            Entering if elapsed > Results::SLIDE_MS => Holding,
            Holding if elapsed > Results::HOLD_MS => Leaving,
            Leaving if elapsed > Results::SLIDE_MS && !self.second => {
                self.second = true;
                self.hold_started_at = None;
                Entering
            }
            Leaving if elapsed > Results::SLIDE_MS => Closed,
            Holding => {
                self.hold_started_at.get_or_insert(now);
                return false;
            }
            Closed => return true,
            _ => return false,
        };
        self.started_at = None;
        matches!(self.phase, Closed)
    }

    fn current(&self, now: f64) -> Option<(bool, f64)> {
        let travel = ((now - self.started_at.unwrap_or(now)) / Results::SLIDE_MS).min(1.);
        let slide = match self.phase {
            PagePhase::Entering => 1. - travel,
            PagePhase::Holding => 0.,
            PagePhase::Leaving => travel,
            PagePhase::Waiting | PagePhase::Ready | PagePhase::Closed => return None,
        };
        Some((self.second, slide))
    }
}

impl Results {
    pub(crate) fn bind_presentation(
        &mut self,
        pages: bool,
        names: bool,
        mode: Option<crate::RaceMode>,
    ) {
        self.native_pages = pages;
        self.live_names = names;
        self.native_mode = mode;
    }

    pub(crate) fn crossing_cue(&self) -> Option<bool> {
        self.first_crossing.filter(|_| self.native_mode.is_some())
    }

    pub(super) fn speed_results(&self) -> bool {
        self.native_pages && self.native_mode.is_some_and(crate::RaceMode::is_grid_speed)
    }

    pub(super) fn project_driver_audio(&self, frame: &mut crate::AudioFrame) {
        frame.room_first_crossing = self.crossing_cue();
        if self.speed_results() {
            // The receipt can arrive on the same draw as the crossing. Keep the
            // crossing cue until the result stage, even if this driver's team lost.
            if !frame.retired {
                frame.finish_outcome = None;
            }
            frame.room_result_perfect = self.page().map(|_| {
                self.native_mode == Some(crate::RaceMode::SpeedTeam) && self.perfect == Some(true)
            });
        }
    }

    pub const SLIDE_MS: f64 = 250.;

    pub(crate) fn observed_seat(&self) -> Option<usize> {
        self.observer.as_ref()?.seat()
    }

    const HOLD_MS: f64 = 7000.;
    // Direct races use the final receipt as the race-over signal.
    pub(crate) const RACE_OVER_MS: f64 = 3000.;

    fn observe_crossing(&mut self, frames: &[RolloutFrame], countdown: Option<u32>) {
        self.finish_countdown_seen |= countdown.is_some();
        if let [local, peers @ ..] = frames {
            if let Some(crossed) = local.finish_ms {
                self.first_crossing.get_or_insert_with(|| {
                    // A coalesced update can skip the countdown before this car crosses.
                    !self.finish_countdown_seen
                        && !peers
                            .iter()
                            .any(|peer| peer.finish_ms.is_some_and(|ms| ms < crossed))
                });
            }
        }
    }

    pub(crate) fn on_podium(&self, slot: usize) -> bool {
        self.rows
            .iter()
            .find(|r| r.slot == slot)
            .is_some_and(|r| match r.team {
                None => matches!(r.rank, Some(1..=3)),
                Some(team) => TeamScore::winner(&self.scores) == Some(team),
            })
    }

    /// Both columns travel their own width. The left column owns advancement.
    pub(crate) fn page(&self) -> Option<(bool, f64)> {
        if !self.native_pages {
            return (!self.rows.is_empty()).then_some((false, 0.));
        }
        self.pages.current(self.age_ms)
    }

    pub(crate) fn score_roll_age(&self) -> Option<f64> {
        self.pages.hold_started_at.map(|start| self.age_ms - start)
    }

    pub(crate) fn advance(&mut self, elapsed_ms: f64) -> bool {
        self.age_ms += elapsed_ms;
        if !self.native_pages {
            self.age_ms = self.age_ms.min(Self::RACE_OVER_MS);
            return false;
        }
        let staged = self.slot.is_some() && self.speed_results();
        !self.rows.is_empty() && self.pages.advance(self.age_ms, staged)
    }

    fn item_reference_team(
        &mut self,
        frames: &[RolloutFrame],
        focus: usize,
        teams: &[u8],
        dnf: [bool; 8],
        settled: bool,
    ) -> Option<u8> {
        let leading_team = |frames: &[RolloutFrame], dnf| {
            ParticipantProgress::grid_ranks(frames, focus, None, dnf)
                .iter()
                .position(|&rank| rank == Some(1))
                .map(|slot| teams[slot])
        };
        if !settled {
            // The final stage reads the last displayed live leader even if no one finished.
            if let Some(team) = leading_team(frames, dnf) {
                self.live_item_leading_team = Some(team);
            }
            return None;
        }
        self.live_item_leading_team
            .or_else(|| leading_team(frames, dnf))
            .or_else(|| {
                // A late viewer may receive only settled frames. Recover the leader from
                // their race distances when terminal flags make every driver ineligible.
                let mut running = frames.to_vec();
                for frame in &mut running {
                    if frame.phase == 4 && frame.finish_ms.is_none() {
                        frame.phase = 2;
                    }
                }
                leading_team(&running, [false; 8])
            })
    }

    pub(super) fn accept(
        &mut self,
        frames: &mut [RolloutFrame],
        ranks: Option<&[Option<u8>]>,
        feed: &crate::session::feed::Subscription,
        names: &[String],
    ) -> Option<FinishOutcome> {
        self.finish_count_ms = feed.status.finish_count_ms.filter(|_| ranks.is_none());
        if feed.slot.is_some() {
            self.observe_crossing(frames, self.finish_count_ms);
        }
        let focus = feed.slot.unwrap_or(0);
        let winner = TeamScore::winner(&feed.status.scores);
        let teams = feed.teams();
        let item_reference_team = teams.filter(|_| feed.items.is_some()).and_then(|teams| {
            self.item_reference_team(frames, focus, teams, feed.status.dnf, ranks.is_some())
        });
        let rows = project(frames, focus, ranks, teams, names, item_reference_team);
        if rows.is_empty() {
            return None;
        }
        let outcome = feed
            .slot
            .and_then(|slot| rows.iter().find(|row| row.slot == slot))
            .map(|row| row.outcome(winner));
        self.rows = rows;
        self.scores.clone_from(&feed.status.scores);
        self.perfect = feed.status.perfect;
        self.details_by_seat
            .clone_from(&feed.status.details_by_seat);
        self.slot = feed.slot;
        self.age_ms = 0.;
        self.pages = ResultPages::default();
        outcome
    }
}

#[cfg(test)]
mod retirement_receipt;

#[cfg(test)]
mod tests {
    mod finish_motion;
    use super::*;

    #[test]
    fn crossing_prefers_the_room_countdown_and_recovers_a_skipped_update() {
        let mut frames = [RolloutFrame::default(), RolloutFrame::default()];
        let mut room = Results::default();
        room.observe_crossing(&frames, Some(0));
        frames[0].finish_ms = Some(2000.);
        room.observe_crossing(&frames, None);
        assert_eq!(room.first_crossing, Some(false));

        let mut room = Results::default();
        frames[1].finish_ms = Some(1900.);
        room.observe_crossing(&frames, None);
        assert_eq!(room.first_crossing, Some(false));

        let mut room = Results::default();
        frames[1].finish_ms = Some(2000.);
        room.observe_crossing(&frames, None);
        room.observe_crossing(&frames, Some(1));
        assert_eq!(room.first_crossing, Some(true));
    }
    use openkart_race_engine::RiderPose;

    fn driver(time: Option<f64>) -> RolloutFrame {
        RolloutFrame {
            rider: Some(RiderPose {
                resetting: false,
                visible: true,
                visual_mode: 0,
                scale: [1.; 3],
                secondary: [1.; 3],
                finish_motion: 12,
                affect: None,
                pose_revision: 0,
            }),
            finish_ms: time,
            best_lap_ms: time.unwrap_or(0.) / 2.,
            ..Default::default()
        }
    }

    #[test]
    fn result_order_and_gestures_follow_receipt_even_when_camera_is_last() {
        let names = ["A", "B", "B", "D"].map(str::to_owned);
        let mut frames = [
            driver(None),
            driver(Some(2345.)),
            driver(Some(2345.)),
            driver(None),
        ];
        let motions = |frames: &[RolloutFrame; 4]| frames.map(|f| f.rider.unwrap().finish_motion);
        assert!(project(&mut frames, 3, None, None, &[], None).is_empty());
        assert_eq!(motions(&frames), [0, 12, 12, 0]);
        let ranks = [Some(2), Some(1), None, None];
        let rows = project(&mut frames, 3, Some(&ranks), None, &names, None);
        assert_eq!(
            rows.iter().map(|r| r.slot).collect::<Vec<_>>(),
            [1, 0, 2, 3]
        );
        assert_eq!(motions(&frames), [13, 12, 12, 13]);
        assert_eq!(rows[0].name, "B");
        assert_eq!(rows[3].finish, None);
        // Team item grants the finish gesture to an unfinished teammate.
        let teams = [2, 1, 1, 2];
        let rows = project(&mut frames, 3, Some(&ranks), Some(&teams), &names, Some(1));
        assert_eq!(motions(&frames), [13, 12, 12, 12]);
        let podium = Results {
            rows,
            scores: vec![TeamScore {
                team_id: 1,
                points: 10,
                best_rank: Some(1),
            }],
            ..Default::default()
        };
        assert!(podium.on_podium(2));
        assert!(!podium.on_podium(0));
    }

    #[test]
    fn watching_eight_retirements_has_no_winner_or_invented_times() {
        let mut frames = [driver(None); 8];
        let names = (1..=8).map(|i| format!("Player {i}")).collect::<Vec<_>>();
        let rows = project(
            &mut frames,
            0,
            Some(&[None; 8]),
            Some(&[1, 2, 1, 2, 1, 2, 1, 2]),
            &names,
            None,
        );
        assert_eq!(rows.len(), 8);
        assert!(rows
            .iter()
            .all(|row| row.finish.is_none() && row.outcome(None) == FinishOutcome::MissedTarget));
        assert!(frames.iter().all(|f| f.rider.unwrap().finish_motion == 13));
    }

    #[cfg(unix)]
    #[test]
    fn item_room_uses_last_live_leader_through_mass_retirement() -> Result<(), String> {
        use crate::{
            session::{live::DrivingInput, FieldStatus},
            world_session::content::{mixed_fixture, mixed_grid},
            PreparedRace,
        };
        use openkart_rules::race_items::ItemState;

        let (_dir, path) = mixed_fixture();
        let grid = mixed_grid(&path)?;
        let mut manifest = grid.manifest().clone();
        manifest.rules.items = Some(crate::match_rules::ItemRules {
            revision: crate::match_rules::ITEM_REVISION,
            seed: 42,
            layout: crate::items::layout_digest(std::iter::empty()),
            digest: [0; 32],
        });
        let sample = |step: u32, distances: [f64; 2], retired: [bool; 2], settled: bool| {
            let mut view = ItemState::new(2, 0, 42).presentation();
            view.now = (step - 1) * crate::TICK_MS;
            let mut frames = grid.frames().to_vec();
            for (frame, distance) in frames.iter_mut().zip(distances) {
                frame.phase = if settled { 4 } else { 2 };
                frame.continuous_distance = distance;
                frame.rider = driver(None).rider;
                frame.rider.as_mut().unwrap().finish_motion = 0;
            }
            let mut dnf = [false; 8];
            dnf[..2].copy_from_slice(&retired);
            FieldUpdate {
                step,
                frames,
                receipt: settled.then(|| vec![None; 2]),
                status: FieldStatus {
                    team: Some(2),
                    dnf,
                    item_view: Some(view),
                    ..Default::default()
                },
            }
        };

        // Seat 1 is the camera driver. Only a live, eligible pass should
        // override seat 0's lead in the identical all-retired receipt.
        let first = sample(300, [90., 20.], [false; 2], false);
        let pass = sample(301, [90., 120.], [false; 2], false);
        let retired = sample(301, [90., 120.], [false, true], false);
        for (mut updates, motions) in [
            (vec![first.clone(), pass], [12, 13]),
            (vec![first, retired], [13, 12]),
            (vec![], [13, 12]),
        ] {
            updates.push(sample(302, [150., 120.], [true; 2], true));
            let feed = super::super::room_pets::Feed {
                manifest: manifest.clone(),
                updates: updates.into_iter(),
            };
            let load = |kart| PreparedRace::load_static_driver(&path, "ring", kart, "pilot", true);
            let mut race = load("sprint")?.0;
            race.loadout.kart_item_id = Some(1);
            race.follow_field_with_peers(2, Some(1), feed, std::iter::once(load("box")))?;
            let sub = race.feed.as_mut().unwrap();
            let mut bank = crate::item_media::ItemMedia::default();
            bank.positions.resize(2, [0.; 3]);
            bank.poses.resize(2, [0.; 16]);
            sub.items = Some(bank);
            sub.start()?;
            let mut input = DrivingInput::new(Default::default());
            let mut results = Results::default();
            let names = ["A", "B"].map(str::to_owned);
            while let Some(mut update) = sub.poll(&mut input, None)? {
                let outcome =
                    results.accept(&mut update.frames, update.receipt.as_deref(), sub, &names);
                if update.receipt.is_none() {
                    assert_eq!(outcome, None);
                    assert!(results.rows.is_empty());
                    continue;
                }
                assert_eq!(outcome, Some(FinishOutcome::MissedTarget));
                for (frame, motion) in update.frames.iter().zip(motions) {
                    assert_eq!(frame.rider.as_ref().unwrap().finish_motion, motion);
                }
            }
            assert_eq!(results.rows.len(), 2);
            assert!(results
                .rows
                .iter()
                .all(|row| row.rank.is_none() && row.finish.is_none()));
        }
        Ok(())
    }

    #[test]
    fn unfinished_item_drivers_follow_the_last_displayed_leaders_team() {
        let mut results = Results::default();
        let teams = [2, 1, 1, 2];
        let names = ["A", "B", "C", "D"].map(str::to_owned);
        let focus = 2;
        let mut frames = [30., 80., 50., 1000.].map(|distance| RolloutFrame {
            phase: 2,
            continuous_distance: distance,
            ..driver(None)
        });
        frames[..=focus].rotate_right(1);
        let mut dnf = [false; 8];
        dnf[3] = true;
        assert_eq!(
            results.item_reference_team(&frames, focus, &teams, dnf, false),
            None
        );
        assert_eq!(results.live_item_leading_team, Some(1));

        // Slot 0 finishes and takes the official win after the last live view.
        frames[1].finish_ms = Some(2000.);
        frames.iter_mut().for_each(|frame| frame.phase = 4);
        let ranks = [Some(1), None, None, None];
        let reference = results.item_reference_team(&frames, focus, &teams, dnf, true);
        assert_eq!(reference, Some(1));
        let rows = project(
            &mut frames,
            focus,
            Some(&ranks),
            Some(&teams),
            &names,
            reference,
        );
        assert_eq!(rows[0].rank, Some(1));
        assert_eq!(rows[0].outcome(Some(2)), FinishOutcome::BeatTarget);
        assert!(rows[1..]
            .iter()
            .all(|row| row.rank.is_none() && row.finish.is_none()));
        assert_eq!(
            frames.map(|f| f.rider.unwrap().finish_motion),
            [12, 12, 12, 13]
        );
    }

    #[test]
    fn first_item_result_can_find_a_leader_without_any_finishers() {
        let mut frames = [20., 40., 90., 10.].map(|distance| RolloutFrame {
            phase: 4,
            continuous_distance: distance,
            ..driver(None)
        });
        let teams = [1, 1, 2, 2];
        let names = ["A", "B", "C", "D"].map(str::to_owned);
        let focus = 3;
        frames[..=focus].rotate_right(1);
        let ranks = [None; 4];
        let mut results = Results::default();
        let reference = results.item_reference_team(&frames, focus, &teams, [true; 8], true);
        assert_eq!(reference, Some(2));
        let rows = project(
            &mut frames,
            focus,
            Some(&ranks),
            Some(&teams),
            &names,
            reference,
        );
        assert!(rows
            .iter()
            .all(|row| row.rank.is_none() && row.finish.is_none()));
        assert_eq!(
            frames.map(|f| f.rider.unwrap().finish_motion),
            [12, 13, 13, 12]
        );
    }

    #[test]
    fn ui_fallback_keeps_legacy_dnf_receipt_visible_until_exit() {
        let mut room = Results::default();
        assert_eq!(room.page(), None);
        room.rows = project(
            &mut [driver(None), driver(Some(1234.))],
            0,
            Some(&[None, Some(1)]),
            None,
            &["A".into(), "B".into()],
            None,
        );
        assert!(!room.advance(Results::RACE_OVER_MS));
        assert_eq!(room.page(), Some((false, 0.)));
        assert!(!room.advance(30000.));
        assert!(room.page().is_some());
    }

    #[test]
    fn native_pages_slide_hold_and_return_only_after_the_second_exit() {
        let mut r = Results {
            native_pages: true,
            rows: project(
                &mut [driver(None)],
                0,
                Some(&[None]),
                None,
                &["A".into()],
                None,
            ),
            ..Default::default()
        };
        assert_eq!(r.page(), None);
        assert!(!r.advance(Results::RACE_OVER_MS));
        assert_eq!(r.page(), Some((false, 1.)));
        for second in [false, true] {
            for (ms, slide) in [
                (125., 0.5),
                (125., 0.),
                (1., 0.),
                (1., 0.),
                (7000., 0.),
                (1., 0.),
                (1., 0.),
                (125., 0.5),
                (125., 1.),
            ] {
                assert!(!r.advance(ms));
                assert_eq!(r.page(), Some((second, slide)));
            }
            if !second {
                assert!(!r.advance(1.));
                assert_eq!(r.page(), Some((true, 1.)));
                assert!(!r.advance(1.));
            }
        }
        assert!(r.advance(1.));
        assert_eq!(r.page(), None);
        r.native_pages = false;
        assert!(!r.advance(30000.));
    }

    #[test]
    fn native_result_phases_survive_a_frame_longer_than_a_page() {
        let mut room = Results {
            native_pages: true,
            rows: project(
                &mut [driver(None)],
                0,
                Some(&[None]),
                None,
                &["A".into()],
                None,
            ),
            ..Default::default()
        };
        assert!(!room.advance(20_000.));
        assert_eq!(room.page(), Some((false, 1.)));
        assert!(!room.advance(20_000.));
        assert_eq!(room.page(), Some((false, 0.)));
        assert_eq!(room.score_roll_age(), None);
        assert!(!room.advance(20_000.));
        assert_eq!(room.score_roll_age(), Some(0.));
        assert_eq!(room.page(), Some((false, 0.)));
    }
}

#[cfg(test)]
#[test]
fn speed_crossing_and_retirement_keep_their_cues_until_the_result_page() {
    use crate::{AudioDirector, AudioEvent, AudioFrame, RaceMode};
    for (mode, perfect, retired) in [
        (RaceMode::SpeedSolo, None, false),
        (RaceMode::SpeedTeam, Some(false), true),
        (RaceMode::SpeedTeam, Some(true), false),
    ] {
        let mut room = Results {
            perfect,
            slot: Some(0),
            rows: vec![Row {
                slot: 0,
                name: "driver".into(),
                finish: (!retired).then_some(1200.),
                rank: (!retired).then_some(1),
                team: perfect.map(|_| 1),
            }],
            ..Default::default()
        };
        room.bind_presentation(true, true, Some(mode));
        let mut audio = AudioDirector::default();
        let mut frame = AudioFrame::default();
        if retired {
            frame.retire();
        } else {
            let driver = RolloutFrame {
                finish_ms: Some(1200.),
                ..Default::default()
            };
            room.observe_crossing(&[driver], None);
            frame.finished = true;
            frame.finish_outcome = Some(FinishOutcome::BeatTarget);
        }
        room.project_driver_audio(&mut frame);
        let first = if retired {
            AudioEvent::ResultMusic(FinishOutcome::MissedTarget)
        } else {
            AudioEvent::RoomCrossing { first: true }
        };
        assert_eq!(audio.frame(&frame), [first]);
        room.advance(Results::RACE_OVER_MS);
        room.project_driver_audio(&mut frame);
        assert!(audio.frame(&frame).is_empty());
        room.advance(16.);
        room.project_driver_audio(&mut frame);
        assert_eq!(
            audio.frame(&frame),
            [AudioEvent::RoomResults {
                perfect: perfect == Some(true)
            }]
        );
        assert!(audio.frame(&frame).is_empty());
    }
}
