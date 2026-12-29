use crate::race_items::{GridStanding, ProgressKeys};

#[derive(Clone, Copy)]
pub enum KnockoutMode {
    Lap,
    Rank,
}

pub struct Knockout {
    count: usize,
    laps: f64,
    mode: KnockoutMode,
    retired: Vec<usize>,
    threshold: f64,
    previous_routes: Option<[ProgressKeys; 8]>,
    failed: bool,
    complete: bool,
}

impl Knockout {
    pub fn new(mode: KnockoutMode, count: usize, laps: u32) -> Result<Self, String> {
        if !(2..=8).contains(&count) || laps == 0 {
            return Err("Invalid knockout configuration".into());
        }
        Ok(Self {
            count,
            laps: f64::from(laps),
            mode,
            retired: vec![],
            threshold: 1.,
            previous_routes: None,
            failed: false,
            complete: false,
        })
    }

    pub fn reset(&mut self) {
        self.retired.clear();
        self.threshold = 1.;
        self.previous_routes = None;
        self.failed = false;
        self.complete = false;
    }

    pub fn retired(&self) -> &[usize] {
        &self.retired
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    /// Slot order is authoritative (local first), with one (lap, distance) per racer.
    /// Retired racers remain in the input but cannot take a place or trigger a loss.
    pub fn update_from_progress(&mut self, progress: &[(f64, f64)]) -> Result<(), String> {
        self.update(progress, |a, b| {
            progress[b]
                .1
                .total_cmp(&progress[a].1)
                .then_with(|| b.cmp(&a))
        })
    }

    pub fn uses_rank(&self) -> bool {
        matches!(self.mode, KnockoutMode::Rank)
    }

    /// Crossings are live, but elimination reads the standings published at
    /// the end of the preceding tick. GO seeds that order without overtakes.
    pub fn update_from_routes(&mut self, progress: &[(f64, ProgressKeys)]) -> Result<(), String> {
        if !self.uses_rank() || progress.len() != self.count {
            return Err("Invalid knockout rank roster".into());
        }
        let previous = self.previous_routes;
        let standing = |slot: usize| GridStanding {
            progress: previous.as_ref().map_or((0, 0, 0.), |keys| keys[slot]),
            finish_ms: None,
            vehicle_id: slot as u64,
        };
        self.update(progress, |a, b| standing(a).race_order(&standing(b)))?;
        let routes = self.previous_routes.get_or_insert([(0, 0, 0.); 8]);
        for (key, &(_, route)) in routes.iter_mut().zip(progress) {
            *key = route;
        }
        Ok(())
    }

    fn update<T: Copy>(
        &mut self,
        progress: &[(f64, T)],
        order_by: impl Fn(usize, usize) -> std::cmp::Ordering,
    ) -> Result<(), String> {
        let &(lap, _) = progress
            .first()
            .ok_or("Invalid knockout participant roster")?;
        if self.failed || self.complete {
            return Ok(());
        }
        if lap < 0. || lap.fract() != 0. {
            return Err("Knockout requires local lap".into());
        }
        // A local finish wins even if a rival crosses on the same tick.
        if lap > self.laps {
            self.complete = true;
            return Ok(());
        }
        if progress.len() != self.count {
            return Err("Invalid knockout participant roster".into());
        }
        if progress
            .iter()
            .any(|&(lap, _)| lap < 0. || lap.fract() != 0.)
        {
            return Err("Invalid knockout participant route".into());
        }

        let active = (0..self.count).filter(|id| !self.retired.contains(id));
        match self.mode {
            KnockoutMode::Rank => {
                let mut slots = [0; 8];
                let mut len = 0;
                // A rival crossing and other retirements can share a tick.
                // Resolve the verdict only after processing the whole field.
                let mut rival_finished = false;
                for id in active {
                    rival_finished |= progress[id].0 > self.laps;
                    slots[len] = id;
                    len += 1;
                }
                // Higher slots win exact ties, including in the reported retirement order.
                let order = &mut slots[..len];
                order.sort_unstable_by(|&a, &b| order_by(a, b));
                let place = order
                    .iter()
                    .position(|&id| id == 0)
                    .ok_or("Missing knockout local rank")?;
                self.retired.extend_from_slice(&order[place + 1..]);
                self.complete = place == 0;
                self.failed = rival_finished && !self.complete;
            }
            KnockoutMode::Lap => {
                let mut remaining = active.filter(|&id| progress[id].0 <= self.threshold);
                if let (Some(last), None) = (remaining.next(), remaining.next()) {
                    self.threshold += 1.;
                    if last == 0 {
                        self.failed = true;
                    } else {
                        self.retired.push(last);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
