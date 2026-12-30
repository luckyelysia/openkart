use super::*;

impl Inventory {
    pub fn front_uid(&self) -> Option<std::num::NonZeroU32> {
        self.item_uids[0]
    }

    pub(super) fn no_item_uids(uids: &[Option<std::num::NonZeroU32>; 3]) -> bool {
        *uids == [None; 3]
    }

    /// Direct snapshots expose the combined protection window.
    pub fn shield_expiry(&self) -> u64 {
        self.shield_until
            .max(self.siren_shield_until.unwrap_or_default())
    }

    pub(super) fn no_pending_pickups(times: &[u32; 3]) -> bool {
        *times == [0; 3]
    }
    pub(super) fn count(&self) -> usize {
        usize::from(self.slot.is_some()) + self.reserve.iter().flatten().count()
    }
    pub(super) fn next_slot(&self, capacity: usize) -> Option<usize> {
        let index = self.count();
        (index < capacity.min(3)).then_some(index)
    }
    // Always write the item and its absolute deadline together. Zero is immediate.
    pub(super) fn insert(&mut self, item: Item, capacity: usize, usable_at: u32) -> bool {
        self.insert_instance(item, capacity, usable_at, 0)
    }
    pub(super) fn insert_instance(
        &mut self,
        item: Item,
        capacity: usize,
        usable_at: u32,
        uid: u32,
    ) -> bool {
        let Some(index) = self.next_slot(capacity) else {
            return false;
        };
        if index == 0 {
            self.slot = Some(item);
        } else {
            self.reserve[index - 1] = Some(item);
        }
        self.usable_at[index] = usable_at;
        self.item_uids[index] = std::num::NonZeroU32::new(uid);
        true
    }
    pub(super) fn front_ready(&self, now: u32) -> bool {
        now >= self.usable_at[0]
    }
    pub(super) fn pop(&mut self) {
        self.slot = self.reserve[0];
        self.reserve = [self.reserve[1], None];
        self.item_uids = [self.item_uids[1], self.item_uids[2], None];
        self.usable_at = [self.usable_at[1], self.usable_at[2], 0];
    }
    pub(super) fn items(&self) -> impl Iterator<Item = Item> {
        [self.slot, self.reserve[0], self.reserve[1]]
            .into_iter()
            .flatten()
    }
    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.items().map(Item::name)
    }
    pub(super) fn blocks_use(&self, step: u64, item: Item) -> bool {
        // Talisman immobilizes the driver, but the slot still accepts Angel.
        // Other stuns and the escape motion keep their ordinary action gate.
        let stunned = self.hit_until > step && !(self.talisman.is_some() && item == Item::Angel);
        stunned || self.slot_locks.blocks(item)
    }
    pub(super) fn hud(
        &self,
        step: u64,
        now: u32,
        earlier: &mut Vec<Option<u8>>,
    ) -> ([f64; 3], [bool; 3], Option<u8>) {
        let items = [self.slot, self.reserve[0], self.reserve[1]];
        let mut slots = items.map(|s| s.map_or(-1., |i| f64::from(i.slot_id())));
        let mut notice = None;
        for (icon, deadline) in slots.iter_mut().zip(self.usable_at) {
            if deadline > now && *icon >= 0. {
                // A dark flash still occupies a panel. Keep the final panel
                // in the original wire field, and retain any preceding ones.
                let visible = ((deadline - now) % 300 < 200).then_some(*icon as u8);
                if let Some(previous) = notice.replace(visible) {
                    earlier.push(previous);
                }
                *icon = -1.;
            }
        }
        let disabled = std::array::from_fn(|i| {
            slots[i] >= 0. && items[i].is_some_and(|item| self.blocks_use(step, item))
        });
        (slots, disabled, notice.flatten())
    }
}
