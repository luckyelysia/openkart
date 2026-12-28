//! The requested place survives overtakes. Only its resolved grid seat
//! feeds the camera, the rank highlight and the audio listener.
use super::{ParticipantProgress, RolloutFrame};
use openkart_race_hud::presentation::ObserverView;
use winit::keyboard::{KeyCode, ModifiersState};

#[derive(Default)]
pub(crate) struct Spectator {
    ranks: Vec<Option<u32>>,
    requested: Option<u32>,
    seat: Option<usize>,
    follow_driver: bool,
    ranks_changed: bool,
    refreshed_ms: u32,
    reset_generation: u32,
    pub(crate) modifiers: ModifiersState,
}

impl Spectator {
    pub(crate) fn seat(&self) -> Option<usize> {
        self.seat
    }

    pub(crate) fn view(&self, settled: bool) -> ObserverView {
        ObserverView {
            // Spot still needs a valid primary sample for the race clock.
            seat: self.seat.unwrap_or(0),
            fixed_camera: self.seat.is_none(),
            settled,
            reset_generation: self.reset_generation,
        }
    }

    fn select(&mut self, rank: u32) {
        if rank == 0 || rank > self.ranks.len() as u32 {
            return;
        }
        let seat = self.ranks.iter().position(|&r| r == Some(rank));
        if seat.is_some() && (self.seat.is_none() || self.modifiers.shift_key()) {
            self.reset_generation = self.reset_generation.wrapping_add(1);
        }
        self.requested = Some(rank);
        self.seat = seat;
    }

    pub(crate) fn key(&mut self, key: KeyCode) -> bool {
        use KeyCode::*;
        match key {
            Space => self.follow_driver = !self.follow_driver,
            NumpadAdd | NumpadSubtract => {
                // With no car, the native cursor sits one beyond the field.
                // Only the eight-car sentinel has a jump to first place.
                let cursor = self.requested.unwrap_or(self.ranks.len() as u32 + 1);
                self.select(if cursor == 9 {
                    1
                } else if key == NumpadAdd {
                    cursor + 1
                } else {
                    cursor - 1
                });
            }
            _ if self.modifiers.control_key() => return false,
            Digit0 => {
                self.requested = None;
                self.seat = None;
            }
            _ => {
                let digits = [
                    Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8,
                ];
                let Some(i) = digits.iter().position(|&digit| digit == key) else {
                    return false;
                };
                self.select(i as u32 + 1);
            }
        }
        true
    }

    /// Only committed samples advance the refresh clock. A change stays
    /// pending until strictly more than 500 ms after the preceding refresh.
    pub(crate) fn sample(
        &mut self,
        now: u32,
        frames: &[RolloutFrame],
        receipt: Option<&[Option<u8>]>,
        dnf: [bool; 8],
    ) {
        let ranks = ParticipantProgress::grid_ranks(frames, 0, receipt, dnf);
        self.ranks_changed |= ranks != self.ranks;
        self.ranks = ranks;
        if !self.ranks_changed || now.wrapping_sub(self.refreshed_ms) <= 500 {
            return;
        }
        self.ranks_changed = false;
        self.refreshed_ms = now;
        if let (Some(seat), Some(rank)) = (self.seat, self.requested) {
            if !self.follow_driver && self.ranks[seat] != Some(rank) {
                self.select(rank);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    fn sample(s: &mut Spectator, now: u32, distances: &[u32]) {
        let frames: Vec<_> = distances
            .iter()
            .map(|&d| RolloutFrame {
                time_ms: now.into(),
                phase: 2,
                continuous_distance: d.into(),
                ..Default::default()
            })
            .collect();
        s.sample(now, &frames, None, [false; 8]);
    }

    #[test]
    fn rank_changes_wait_for_a_refresh_but_manual_selection_never_waits() {
        let mut s = Spectator::default();
        sample(&mut s, 1000, &[20, 10, 30]);
        assert!(s.view(false).fixed_camera);
        assert_eq!(s.seat(), None);
        s.key(Digit1);
        assert_eq!(s.seat(), Some(2));
        let first = s.view(false);
        assert!(!first.fixed_camera);
        sample(&mut s, 1490, &[31, 10, 30]);
        sample(&mut s, 1500, &[32, 10, 30]);
        assert_eq!(s.seat(), Some(2));
        sample(&mut s, 1501, &[32, 10, 30]);
        assert_eq!(s.seat(), Some(0));
        assert_eq!(s.view(false).reset_generation, first.reset_generation);
        s.key(Digit3);
        assert_eq!(s.seat(), Some(1));
        s.key(Digit4);
        assert_eq!(s.seat(), Some(1));
        s.key(Space);
        sample(&mut s, 2100, &[32, 50, 30]);
        assert_eq!(s.seat(), Some(1));
        s.key(Space);
        sample(&mut s, 2700, &[32, 50, 30]);
        assert_eq!(s.seat(), Some(1), "no new rank change");
        sample(&mut s, 2701, &[60, 50, 30]);
        assert_eq!(s.seat(), Some(2));
    }

    #[test]
    fn modified_switches_and_spot_reentry_reset_without_reordering_the_roster() {
        let mut s = Spectator::default();
        sample(&mut s, 900, &[5, 5, 20]);
        s.key(Digit2);
        let initial = s.view(false);
        assert_eq!(initial.seat, 0, "ties break in grid order");
        s.key(Digit3);
        assert_eq!(s.seat(), Some(1));
        assert_eq!(s.view(false).reset_generation, initial.reset_generation);
        s.modifiers = ModifiersState::SHIFT;
        s.key(Digit3);
        assert_eq!(s.view(false).reset_generation, initial.reset_generation + 1);
        sample(&mut s, 1420, &[2, 6, 20]);
        assert_eq!(s.view(false).reset_generation, initial.reset_generation + 2);
        s.modifiers = ModifiersState::CONTROL;
        assert!(!s.key(Digit0));
        assert!(!s.key(Digit1));
        assert_eq!(s.seat(), Some(0));
        s.modifiers = ModifiersState::empty();
        assert!(!s.key(Backspace));
        s.key(Digit0);
        assert!(s.view(false).fixed_camera);
        sample(&mut s, 2000, &[3, 25, 10]);
        assert_eq!(s.seat(), None);
        s.key(Digit1);
        assert_eq!(s.seat(), Some(1));
        assert_eq!(s.view(false).reset_generation, initial.reset_generation + 3);
    }

    #[test]
    fn keypad_moves_the_requested_place_without_wrapping() {
        let mut s = Spectator::default();
        sample(&mut s, 500, &[40, 30, 20, 10]);
        s.key(NumpadAdd);
        assert_eq!(s.seat(), None);
        s.key(NumpadSubtract);
        assert_eq!(s.seat(), Some(3));
        s.key(NumpadAdd);
        assert_eq!(s.seat(), Some(3));
        s.key(Digit1);
        s.key(NumpadSubtract);
        assert_eq!(s.seat(), Some(0));
        s.key(Space);
        sample(&mut s, 1100, &[1, 30, 20, 10]);
        assert_eq!(s.seat(), Some(0));
        s.key(NumpadAdd);
        assert_eq!(s.seat(), Some(2));
        for key in [NumpadAdd, NumpadSubtract] {
            let mut full = Spectator::default();
            sample(&mut full, 1000, &[1, 2, 3, 4, 5, 6, 7, 8]);
            full.key(key);
            assert_eq!(full.seat(), Some(7));
        }
    }

    #[test]
    fn first_seat_retirement_does_not_stop_rank_following() {
        use super::super::{FieldUpdate, FocusSelection};

        let mut s = Spectator::default();
        let mut update = FieldUpdate {
            step: 64,
            frames: [10., 30., 20.]
                .map(|distance| RolloutFrame {
                    phase: 2,
                    time_ms: 1008.,
                    continuous_distance: distance,
                    ..Default::default()
                })
                .to_vec(),
            receipt: None,
            status: Default::default(),
        };
        Some(&mut s).sample(&update);
        s.key(Digit1);
        assert_eq!(s.seat(), Some(1));

        update.status.dnf[0] = true;
        update.frames[2].continuous_distance = 40.;
        for (step, expected) in [(95, 1), (96, 2)] {
            update.step = step;
            for frame in &mut update.frames[1..] {
                frame.time_ms = f64::from((step - 1) * crate::TICK_MS);
            }
            assert_eq!(Some(&mut s).sample(&update), Some(expected));
        }
    }

    #[test]
    fn ranks_follow_retirements_and_final_receipts() {
        let mut s = Spectator::default();
        sample(&mut s, 1000, &[10, 30, 20]);
        s.key(Digit1);
        let mut frames = [RolloutFrame::default(); 3];
        frames[0].time_ms = 1600.;
        frames[1].continuous_distance = 30.;
        frames[2].continuous_distance = 20.;
        let mut dnf = [false; 8];
        dnf[1] = true;
        s.sample(1600, &frames, None, dnf);
        assert_eq!(s.seat(), Some(2));
        s.key(Digit3);
        assert_eq!(s.seat(), None);
        s.key(Digit1);
        frames[0].time_ms = 2200.;
        s.sample(2200, &frames, Some(&[Some(1), None, Some(2)]), dnf);
        assert_eq!(s.seat(), Some(0));
        assert!(s.view(true).settled);
    }
}
