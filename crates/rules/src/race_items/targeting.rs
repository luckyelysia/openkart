//! Held shots reserve distinct candidates. Automatic attacks use standings.
use super::{story_ai, Aim, Item, ItemState, Racer};
use std::cmp::Ordering;

impl ItemState {
    fn rank(&self, field: &[Racer], a: usize, b: usize) -> Ordering {
        let (left, right) = (&field[a], &field[b]);
        match (left.finish_ms, right.finish_ms) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) if left.distance == right.distance => Ordering::Equal,
            (None, None) => right.distance.total_cmp(&left.distance),
        }
        .then_with(|| self.vehicle_ids.get(b).cmp(&self.vehicle_ids.get(a)))
    }

    pub(super) fn lightning_targets(&self, field: &[Racer], owner: usize) -> Vec<usize> {
        let mut targets: Vec<_> = field
            .iter()
            .enumerate()
            .filter(|(i, p)| field[owner].opponent(p) && self.rank(field, *i, owner).is_lt())
            .map(|(i, _)| i)
            .collect();
        targets.sort_by(|&a, &b| self.rank(field, a, b));
        targets
    }

    pub(super) fn automatic_target(
        &mut self,
        item: Item,
        i: usize,
        field: &[Racer],
    ) -> Option<usize> {
        use Item::*;
        let car = &field[i];
        if matches!(item, Ufo | AreaUfo | GuideRocket | Talisman) {
            // Choose the leading racer first. Never substitute the runner-up
            // for the caster or a teammate.
            return (0..field.len())
                .filter(|&j| field[j].active)
                .min_by(|&a, &b| self.rank(field, a, b))
                .filter(|&j| car.opponent(&field[j]));
        }
        if item.fly() || item == RandomRocket {
            let ahead = (0..field.len()).filter(|&j| {
                let p = &field[j];
                (p.active || p.finish_ms.is_some())
                    && (item == WaterbombFly || car.team.is_none() || car.team != p.team)
                    && self.rank(field, j, i).is_lt()
            });
            if item.fly() {
                // Check the chosen car after selection. The bomb carrier can
                // attach to a teammate; the other flies skip teammates.
                return ahead
                    .max_by(|&a, &b| self.rank(field, a, b))
                    .filter(|&j| field[j].active);
            }
            let mut options: Vec<_> = ahead.collect();
            if options.is_empty() {
                return None;
            }
            options.sort_by(|&a, &b| self.rank(field, b, a));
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

    pub(super) fn release(self, field: &[Racer]) -> Option<usize> {
        match self {
            Self::Locked(j) if field.get(j).is_some_and(|p| p.active) => Some(j),
            _ => None,
        }
    }
}
