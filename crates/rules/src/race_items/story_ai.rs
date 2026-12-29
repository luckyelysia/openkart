//! Story stages schedule one NPC action for the whole field.
use super::{
    Item::{self, *},
    Racer,
};
use serde::Serialize;

// The order is also the order of the cumulative draw. Only legacy schedules
// match the cloud entry by name. Mine has no entry in the restricted list.
const TABLE: [(Item, u32, &str); 10] = [
    (Cloud2, 10, ""),
    (Ufo, 3, "Ufo"),
    (Devil, 4, "Devil"),
    (WaterFly, 7, "WaterFly"),
    (Rocket, 13, "Rocket"),
    (Banana, 8, "Banana"),
    (WaterBomb, 11, "WaterBomb"),
    (Shield, 7, "Shield"),
    (Mine, 5, ""),
    (Booster, 15, "Booster"),
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct StoryAi {
    level: u32,
    weights: [u32; 10],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    dark_cloud: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    legacy_cloud: bool,
    anchor: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    standings: Option<(usize, [u8; super::STORY_SEATS])>,
}

#[derive(Clone, Copy)]
pub(super) struct Launch {
    pub actor: usize,
    pub item: Item,
    pub target: usize,
}

pub(super) fn story_roll(seed: &mut u32, bound: u32) -> u32 {
    *seed = seed.wrapping_mul(214013).wrapping_add(2531011);
    (*seed >> 16 & 0x7fff) % bound
}

impl StoryAi {
    pub fn new(level: u16, free: bool, list: &str) -> Self {
        Self::for_pack(level, free, list, true)
    }

    /// P872 through P1616 and P3563 share the draw, but construct different cloud families.
    pub fn for_pack(level: u16, free: bool, list: &str, p3563: bool) -> Self {
        let mut ai = Self::with_basic_cloud(level, free, list);
        // Both mission maps yield ID 0 for their cloud key, but only the
        // legacy selection table contains ID 0. The P3563 entry is 114.
        if !p3563 && !free && list.split(';').any(|key| key == "Cloud") {
            ai.weights[0] = TABLE[0].1;
        }
        if ai.weights[0] > 0 && level > 0 {
            ai.dark_cloud = level > 2;
            ai.legacy_cloud = !p3563;
        }
        ai
    }

    /// Keep the plain Cloud2 schedule for packs without a verified variant.
    pub fn with_basic_cloud(level: u16, free: bool, list: &str) -> Self {
        let weights = TABLE.map(|(_, weight, key)| {
            if free || (!key.is_empty() && list.split(';').any(|s| s == key)) {
                weight
            } else {
                0
            }
        });
        Self {
            level: level.into(),
            weights,
            dark_cloud: false,
            legacy_cloud: false,
            anchor: 0,
            standings: None,
        }
    }

    // The same weighted entry selects a different cloud after the draw.
    fn variant(&self, item: Item) -> Item {
        match (item, self.legacy_cloud, self.dark_cloud) {
            (Cloud2, true, false) => Cloud,
            (Cloud2, true, true) => DarkCloud,
            (Cloud2, false, true) => DarkCloud2,
            _ => item,
        }
    }

    pub fn items(&self) -> impl Iterator<Item = Item> + '_ {
        TABLE
            .iter()
            .zip(self.weights)
            .filter_map(|(&(item, _, _), w)| {
                (self.level > 0 && w > 0).then_some(self.variant(item))
            })
    }

    /// Publish running order after this tick's request. The next request
    /// sees these ranks even if a car changes position on the draw tick.
    pub fn publish_standings(&mut self, progress: &[super::ProgressKeys]) {
        let n = progress.len();
        if self.level == 0 || !(2..=super::STORY_SEATS).contains(&n) {
            self.standings = None;
            return;
        }
        let mut slots: [u8; super::STORY_SEATS] = std::array::from_fn(|i| i as u8);
        let row = |slot: u8| {
            let i = usize::from(slot);
            super::GridStanding {
                progress: progress[i],
                finish_ms: None,
                // NPCs are assigned IDs first, followed by the local car.
                vehicle_id: if i == 0 { n - 1 } else { i - 1 } as u64,
            }
        };
        slots[..n].sort_unstable_by(|&a, &b| row(a).race_order(&row(b)));
        self.standings = Some((n, slots));
    }

    pub(super) fn decide(&mut self, now: u32, field: &[Racer], seed: &mut u32) -> Option<Launch> {
        let n = field.len();
        if self.level == 0 || n < 2 {
            return None;
        }
        if self.anchor == 0 {
            self.anchor = now;
        }
        if now.wrapping_sub(self.anchor) <= 3000 {
            return None;
        }
        self.anchor = now;

        // Advance the race's reproducible state with the client's CRT generator.
        let mut draw = |bound: u32| story_roll(seed, bound);
        if draw(100) > 20 * self.level + 20 {
            return None;
        }
        let mut order: [usize; super::STORY_SEATS] = std::array::from_fn(|i| i);
        if let Some((_, slots)) = self.standings.filter(|(count, _)| *count == n) {
            order = slots.map(usize::from);
        } else {
            order[..n].sort_by(|&a, &b| field[b].distance.total_cmp(&field[a].distance));
        }
        let order = &order[..n];
        let mut rank = [0usize; super::STORY_SEATS];
        for (place, &index) in order.iter().enumerate() {
            rank[index] = place;
        }
        let mut actors = [0; super::STORY_SEATS];
        for i in 1..n {
            // The weight is based on rank separation, independent of storage width.
            let gap = rank[0].abs_diff(rank[i]) as u32;
            actors[i] = (8 - gap) * if gap == 1 { self.level } else { 1 };
        }
        let actor = choose(&actors, &mut draw)?;
        let mut target = 0;
        if draw(100) >= 40 + 10 * self.level && n > 2 {
            target = 1 + draw((n - 1) as u32) as usize;
            if target == actor {
                target = 1 + target % (n - 1);
            }
        }
        let mut weights = self.weights;
        for ((item, _, _), w) in TABLE.into_iter().zip(&mut weights) {
            let behind = rank[target] > rank[actor];
            match item {
                WaterFly | WaterBomb | Rocket if behind => *w = 0,
                Cloud2 | Banana | Mine if !behind => *w = 0,
                Ufo if target == 0 && rank[0] == 0 && *w != 0 => *w += 4 * self.level + 4,
                _ => {}
            }
        }
        let item = self.variant(TABLE[choose(&weights, &mut draw)?].0);
        let target = match item {
            Rocket => target,
            WaterFly => order[rank[actor] - 1],
            Ufo if order[0] == actor => return None,
            Ufo => order[0],
            _ => actor,
        };
        Some(Launch {
            actor,
            item,
            target,
        })
    }
}

fn choose(weights: &[u32], draw: &mut impl FnMut(u32) -> u32) -> Option<usize> {
    let total = weights.iter().sum();
    if total == 0 {
        return None;
    }
    let mut roll = draw(total);
    weights.iter().position(|&weight| {
        if roll < weight {
            return true;
        }
        roll -= weight;
        false
    })
}
