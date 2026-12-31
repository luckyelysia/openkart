//! Held shots reserve distinct candidates. Automatic attacks use standings.
use super::{story_ai, Aim, Item, ItemState, Racer};
use std::cmp::Ordering;

/// Running progress in descending priority. The fields are independent.
pub type ProgressKeys = (i32, u32, f32);

fn finish_order(left: Option<f64>, right: Option<f64>) -> Option<Ordering> {
    match (left, right) {
        (Some(x), Some(y)) => Some(x.total_cmp(&y)),
        (Some(_), None) => Some(Ordering::Less),
        (None, Some(_)) => Some(Ordering::Greater),
        (None, None) => None,
    }
}

/// A grid row in race order. Vehicle IDs keep their full protocol width.
#[derive(Clone, Copy)]
pub struct GridStanding {
    pub progress: ProgressKeys,
    pub finish_ms: Option<f64>,
    pub vehicle_id: u64,
}

impl GridStanding {
    /// The integer keys are UNKNOWN for distance-only samples. Tie both
    /// rather than inferring either from lap or section counters.
    pub fn distance_progress(distance: f64) -> ProgressKeys {
        (0, 0, distance as f32)
    }

    /// Sort leaders first. Exact single-precision ties include signed zero.
    pub fn race_order(&self, other: &Self) -> Ordering {
        let (a, b) = (self.progress, other.progress);
        finish_order(self.finish_ms, other.finish_ms)
            .unwrap_or_else(|| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.2.partial_cmp(&a.2).unwrap_or_else(|| b.2.total_cmp(&a.2)))
            })
            .then_with(|| other.vehicle_id.cmp(&self.vehicle_id))
    }
}

impl ItemState {
    fn rank(&self, field: &[Racer], keys: Option<&[ProgressKeys]>, a: usize, b: usize) -> Ordering {
        if self.vehicle_ids.is_empty() {
            // Story has no grid IDs. Keep its distance ordering and unresolved ties.
            let (left, right) = (&field[a], &field[b]);
            return finish_order(left.finish_ms, right.finish_ms).unwrap_or_else(|| {
                right
                    .distance
                    .partial_cmp(&left.distance)
                    .unwrap_or_else(|| right.distance.total_cmp(&left.distance))
            });
        }
        let row = |i: usize| GridStanding {
            progress: keys.map_or_else(
                || GridStanding::distance_progress(field[i].distance),
                |keys| keys[i],
            ),
            finish_ms: field[i].finish_ms,
            vehicle_id: self.vehicle_ids[i],
        };
        row(a).race_order(&row(b))
    }

    pub(super) fn lightning_targets(
        &self,
        field: &[Racer],
        owner: usize,
        keys: Option<&[ProgressKeys]>,
    ) -> Vec<usize> {
        let car = &field[owner];
        let mut targets: Vec<_> = field
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                // Grid finishers still have a place. Dispatch checks separately
                // whether each listed car can receive a warning and a hit.
                let ranked = p.active || (!self.vehicle_ids.is_empty() && p.finish_ms.is_some());
                ranked
                    && car.slot != p.slot
                    && (car.team.is_none() || car.team != p.team)
                    && self.rank(field, keys, *i, owner).is_lt()
            })
            .map(|(i, _)| i)
            .collect();
        targets.sort_by(|&a, &b| self.rank(field, keys, a, b));
        targets
    }

    pub(super) fn automatic_target(
        &mut self,
        item: Item,
        i: usize,
        field: &[Racer],
        keys: Option<&[ProgressKeys]>,
    ) -> Option<usize> {
        use Item::*;
        let car = &field[i];
        if matches!(item, Ufo | AreaUfo | GuideRocket | Talisman) {
            // Choose the leading racer first. Never substitute the runner-up
            // for the caster or a teammate.
            return (0..field.len())
                .filter(|&j| field[j].active)
                .min_by(|&a, &b| self.rank(field, keys, a, b))
                .filter(|&j| car.opponent(&field[j]));
        }
        if item.fly() || item == RandomRocket {
            let ahead = (0..field.len()).filter(|&j| {
                let p = &field[j];
                (p.active || p.finish_ms.is_some())
                    && (item == WaterbombFly || car.team.is_none() || car.team != p.team)
                    && self.rank(field, keys, j, i).is_lt()
            });
            if item.fly() {
                // Check the chosen car after selection. The bomb carrier can
                // attach to a teammate; the other flies skip teammates.
                return ahead
                    .max_by(|&a, &b| self.rank(field, keys, a, b))
                    .filter(|&j| field[j].active);
            }
            let mut options: Vec<_> = ahead.collect();
            if options.is_empty() {
                return None;
            }
            options.sort_by(|&a, &b| self.rank(field, keys, b, a));
            let pick = story_ai::story_roll(&mut self.rng, options.len() as u32);
            return Some(options[pick as usize]);
        }
        Some(i)
    }
}

impl Aim {
    pub(super) fn idle(&self) -> bool {
        *self == Self::Idle
    }

    pub(super) fn candidate(self) -> Option<usize> {
        match self {
            Self::Locked(j) | Self::Tracking(j, _) => Some(j),
            _ => None,
        }
    }

    pub fn locked(self) -> Option<usize> {
        match self {
            Self::Locked(j) => Some(j),
            _ => None,
        }
    }

    pub(super) fn release(self, field: &[Racer]) -> Option<usize> {
        self.locked()
            .filter(|&j| field.get(j).is_some_and(|p| p.active))
    }
}
