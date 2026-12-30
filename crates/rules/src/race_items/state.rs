use super::*;

impl ItemState {
    pub(super) fn angel_active(&self, recipient: usize) -> bool {
        self.shields
            .iter()
            .any(|s| s.owner == recipient && s.item == Item::Angel && s.end_ms > self.now)
    }

    pub(super) fn consume_shield(&mut self, owner: usize) {
        // Only called after a consumable protection won the contact.
        let removed = self
            .shields
            .iter()
            .position(|s| s.owner == owner)
            .map(|i| self.shields.remove(i));
        let remaining = self.shields.iter().filter(|s| s.owner == owner);
        if removed.is_some_and(|s| s.item == Item::SirenShield) {
            self.cars[owner].siren_shield_until = remaining
                .filter(|s| s.item == Item::SirenShield)
                .map(|s| s.until)
                .max();
        } else {
            self.cars[owner].shield_until = remaining
                .filter(|s| !s.item.persistent() && s.item != Item::SirenShield)
                .map(|s| s.until)
                .max()
                .unwrap_or_default();
        }
    }

    pub fn new(n: usize, boxes: usize, seed: u32) -> Self {
        Self {
            cars: vec![Inventory::default(); n],
            allies: SeatRows::from_fn(n, |_| 0),
            capacity: SeatRows::from_fn(n, |_| 0),
            ready: vec![0; boxes],
            rng: seed,
            ..Default::default()
        }
    }
    /// Grid vehicle IDs are stable across checkpoint restores and independent of seats.
    pub fn for_grid(ids: impl IntoIterator<Item = u64>, boxes: usize, seed: u32) -> Self {
        let vehicle_ids: Vec<_> = ids.into_iter().collect();
        let n = vehicle_ids.len();
        Self {
            vehicle_ids,
            ..Self::new(n, boxes, seed)
        }
    }

    pub(super) fn flight_deadline(&self, cast: &Cast) -> Option<u64> {
        self.step
            .checked_add(steps(cast.impact.saturating_sub(self.now)))
    }

    pub fn flights(&self) -> impl Iterator<Item = (u64, usize, usize, u64)> + '_ {
        self.casts.iter().filter(|c| !c.hit).map(|c| {
            (
                c.id,
                c.owner,
                c.target,
                self.flight_deadline(c).unwrap_or(u64::MAX),
            )
        })
    }
    pub fn checksum(&self, step: u32) -> Result<u64, String> {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        step.hash(&mut hash);
        serde_json::to_vec(self)
            .map_err(|e| e.to_string())?
            .hash(&mut hash);
        Ok(hash.finish())
    }
    pub(super) fn emit(
        &mut self,
        owner: &Racer,
        target: &Racer,
        item: Item,
        outcome: Outcome,
        cast: Option<u64>,
    ) -> u64 {
        self.record_event(owner, target, item, outcome, cast, None)
    }
    pub(super) fn record_event(
        &mut self,
        owner: &Racer,
        target: &Racer,
        item: Item,
        outcome: Outcome,
        cast: Option<u64>,
        item_uid: Option<std::num::NonZeroU32>,
    ) -> u64 {
        let id = (self.step << 32) | (self.offset + self.events.len()) as u64;
        self.events.push(ItemEvent {
            item_uid,
            id,
            owner: owner.slot,
            target: target.slot,
            item,
            outcome,
            cast,
        });
        id
    }
    pub(super) fn signal(&mut self, item: Item, phase: &str, owner: usize, target: usize) {
        self.signal_at(item, phase, owner, target, self.now, None);
    }
    pub(super) fn signal_at(
        &mut self,
        item: impl Into<Option<Item>>,
        phase: &str,
        owner: usize,
        target: usize,
        time: u32,
        cast: Option<u64>,
    ) {
        self.history.serial += 1;
        if self.history.events.len() >= 1024 {
            self.history.events.remove(0);
        }
        self.history.events.push(PhaseEvent {
            cloud_ms: None,
            anchor: None,
            serial: self.history.serial,
            time,
            cast,
            owner,
            target,
            item: item.into(),
            phase: phase.into(),
        });
    }
    pub(super) fn reward(&mut self, who: usize, car: &Racer, entry: Option<&(String, u32)>) {
        if car.parameters.capacity == 0 {
            return;
        }
        if let Some((name, chance)) = entry {
            if roll(&mut self.rng, 100) < *chance
                && self.cars[who].insert(
                    Item::parse(name).unwrap(),
                    car.parameters.capacity,
                    item_usable_at(self.now),
                )
            {
                self.awards += 1;
            }
        }
    }
}
