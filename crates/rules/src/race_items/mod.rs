//! One item clock for the whole field. The caller supplies poses, team IDs and
//! button edges. Story stages can also issue direct NPC casts.
use crate::item_presentation::{identity_mat4, place_world_matrix, FlightKind, ItemFlightState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[cfg(test)]
mod acquisition;
pub(crate) mod area_ufo;
mod cloud;
#[cfg(test)]
mod coins;
pub use cloud::{Cloud, Goggles};
mod advance_cast;
mod contact;
mod devil;
mod draw;
#[cfg(test)]
mod enchant;
pub mod geometry;
mod hit;
mod identity;
mod inventory;
mod item_behavior;
mod mine;
mod pickup;
mod state;
mod tick;
pub use mine::MineMotion;
pub mod recovery;
mod rocket;
mod seats;
use seats::GRID_SEATS;
pub use seats::{SeatRows, STORY_SEATS};
mod slot_lock;
use slot_lock::SlotLocks;
mod story_ai;
pub use story_ai::StoryAi;
mod talisman;
mod targeting;
pub use talisman::Talisman;
pub use targeting::{GridStanding, ProgressKeys};
#[cfg(any(test, feature = "test-fixtures"))]
pub mod test_fixtures;
#[cfg(test)]
mod tests;
pub mod validation;
mod view;
pub use draw::Draws;
pub use identity::{slot_icon, Item};
pub use view::{ItemView, LockArt, SlotLockView, Visible};
pub type Point = [f64; 3];
use crate::TICK_MS;

// Ordinary room pickups and all inventory gifts use the same race clock.
pub(crate) const ITEM_DELAY_MS: u32 = 500;

fn item_usable_at(now: u32) -> u32 {
    now.saturating_add(ITEM_DELAY_MS)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum ItemMode {
    #[default]
    Ordinary,
    CrossoverIndi,
    DeathMatchTeam,
}

/// Prepared input to the shared clock. No asset paths, playback or scene handles.
pub struct ItemRules {
    pub mode: ItemMode,
    /// Ordinary siren contact can roll even without a resistance row.
    /// The shielded siren has its own contact rule.
    pub siren_kart_roll: bool,
    /// Ordinary grids that distinguish active throws from fly conversions.
    pub explicit_fly_actions: bool,
    pub cubes: Vec<Point>,
    pub cube_ms: u32,
    pub radius: f64,
    pub balloon: Option<(u32, u32)>,
    pub balloon_lives: [u32; 2],
    pub defs: BTreeMap<String, Definition>,
    pub bonuses: BTreeMap<u16, Bonus>,
    pub karts: Vec<u16>,
    pub gear: Vec<Accessories>,
    pub draws: Draws,
}
/// Resolved once from the prepared kart, before any mission or room is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ItemParameters {
    pub capacity: usize,
    pub boost_ms: u32,
    pub animal_ms: u32,
    /// Selected for this driver before the room countdown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opening: Option<(Item, u32)>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    story_ex: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reduce_rocket: bool,
}
impl ItemParameters {
    /// No inventory on the stage command path. Neither duration
    /// comes from a kart. AnimalBooster is not a stage candidate.
    pub const STORY_NPC: Self = Self {
        capacity: 0,
        boost_ms: 3000,
        animal_ms: 0,
        opening: None,
        story_ex: false,
        reduce_rocket: false,
    };

    /// Team school opponents always take the short, speed-limited rocket hit.
    pub const SCHOOL_RIVAL: Self = Self {
        reduce_rocket: true,
        ..Self::STORY_NPC
    };

    pub fn story_npc(ex: bool) -> Self {
        Self {
            story_ex: ex,
            ..Self::STORY_NPC
        }
    }

    pub fn contact_drag(self, item: Item) -> bool {
        self.story_ex
            && matches!(
                item,
                Item::Banana | Item::Oil | Item::Siren | Item::SirenShield
            )
    }

    pub fn new(slots: f64, boost: f64, animal: f64) -> Result<Self, &'static str> {
        // A zero animal duration means the kart uses its ordinary item boost.
        let animal = if animal == 0. { boost } else { animal };
        if ![1., 2., 3.].contains(&slots)
            || [boost, animal]
                .iter()
                .any(|v| !(1.0..=f64::from(u32::MAX)).contains(v))
        {
            return Err("Invalid kart item capacity or booster duration");
        }
        Ok(Self {
            capacity: slots as usize,
            boost_ms: boost as u32,
            animal_ms: animal as u32,
            opening: None,
            story_ex: false,
            reduce_rocket: false,
        })
    }
}

#[derive(Default)]
pub struct Definition {
    pub use_size: f64,
    pub use_ms: u32,
    pub affect_ms: u32,
    pub small_ms: Option<u32>,
    pub duration: BTreeMap<&'static str, u32>,
    pub radius: f64,
    pub blast: f64,
}
impl Definition {
    pub fn life(&self, phase: &str) -> u32 {
        self.duration.get(phase).copied().unwrap_or_default()
    }
}
#[derive(Default, Serialize)]
pub struct Bonus {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opening: Vec<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_alpha: Option<f32>,
    pub firing: BTreeMap<String, (String, u32)>,
    pub fired: BTreeMap<String, (String, u32)>,
    pub transforms: BTreeMap<String, (String, u32)>,
    pub chance: BTreeMap<String, u32>,
}
impl Bonus {
    // Only a plain mine has the character bonus gate. Missing columns
    // consume no rolls, and the two egg columns cover the whole family.
    fn eat_mine(&self, item: Item, gear: Accessories, rng: &mut u32) -> Option<&'static str> {
        let check =
            |key: &str, rng: &mut u32| self.chance.get(key).is_some_and(|p| roll(rng, 100) < *p);
        if item == Item::Mine && check("eatMine", rng) && roll(rng, 100) < gear.lucci_mine {
            return Some("eatBonus");
        }
        ((item == Item::Mine && check("mine", rng))
            || check("mineWithKindOfEgg", rng)
            || check("mineWithEggMine", rng))
        .then_some("eat")
    }

    pub fn resists(&self, name: &str, roll: u32) -> bool {
        self.applies(
            match name {
                "waterFly" => "waterfly",
                "waterBomb" => "onlyWaterBomb",
                _ => name,
            },
            roll,
        )
    }
    pub fn applies(&self, key: &str, roll: u32) -> bool {
        self.chance.get(key).is_some_and(|p| roll < *p)
    }
    /// A fly that gets past the receiver's defenses can arm a timer on
    /// that kart. The broader column takes precedence, even at zero.
    pub fn fly_timer(&self, item: Item) -> Option<(Item, u32)> {
        let all = self.chance.get("allflyToAllBomb");
        let (bomb, chance) = match item {
            Item::WaterFly => (
                Item::TimeBomb,
                all.or_else(|| self.chance.get("waterflyToWaterBomb"))?,
            ),
            Item::WaterbombFly => (Item::TimeBomb, all?),
            Item::InfectedWaterFly => (Item::TimeInfectedBomb, all?),
            Item::SnowWaterFly => (Item::TimeSnowBomb, all?),
            _ => return None,
        };
        Some((bomb, *chance))
    }

    pub fn convert(&self, item: &str, roll: u32) -> String {
        self.transforms
            .get(item)
            .filter(|(_, p)| roll < *p)
            .map_or_else(|| item.to_owned(), |(v, _)| v.clone())
    }
}
fn no_guards(mask: &u16) -> bool {
    *mask == 0
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cast {
    pub id: u64,
    pub warned: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub headband_pending: bool,
    pub launched: bool,
    pub impact_anchor: Option<[f64; 16]>,
    pub contacts: u16,
    /// Suppress duplicate guard cues while the same protection is active.
    #[serde(skip_serializing_if = "no_guards")]
    pub siren_guarded: u16,
    pub phase: &'static str,
    pub flight: Option<ItemFlightState>,
    pub owner: usize,
    #[serde(rename = "name", serialize_with = "Item::serialize_name")]
    pub item: Item,
    pub start: u32,
    pub from: Point,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_trigger_at: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mine_up: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mine_launch: Option<Box<MineMotion>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banana_pose: Option<Box<[f64; 16]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud: Option<Box<Cloud>>,
    pub target: usize,
    pub impact: u32,
    pub end: u32,
    pub hit: bool,
}

impl Cast {
    fn can_dispel(&self, now: u32) -> bool {
        self.item == Item::Ufo
            && self.start <= now
            && (!self.hit || (self.end > now && matches!(self.phase, "hit" | "bonus")))
    }

    /// Only hits with a kart pose can release the stun when they end.
    pub fn is_anchored_hit(&self) -> bool {
        self.hit && self.impact_anchor.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Accessories {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goggles: Option<Goggles>,
    pub headband: u32,
    /// An equipped ordinary pet gets a separate draw after the kart fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_devil: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_rocket: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_water_bomb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_snow_bomb: Option<u32>,
    /// A successful snow defense still shows after a normal shield is spent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub snow_pet_after_shield: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pet_water_fly: Option<u32>,
    pub lucci_ufo: u32,
    pub lucci_mine: u32,
    pub lucci_force_zone: u32,
    /// Only an explicit character ID of zero skips the force-zone reward draw.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub zero_character_id: bool,
}

pub fn diff(a: Point, b: Point) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>()
}
// Shared draw order, including gear rolls on karts without bonuses.
fn roll(seed: &mut u32, n: u32) -> u32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    ((*seed as u64 * n as u64) >> 32) as u32
}
fn draw(seed: &mut u32, n: u32) -> (usize, u32) {
    (roll(seed, n) as usize, roll(seed, 100))
}
fn impact_rolls(seed: &mut u32) -> (u32, u32) {
    (roll(seed, 100), roll(seed, 100))
}
fn shield_blocks(until: u64, now: u64) -> bool {
    until > now
}
pub fn should_warn(cast: &Cast, now: u32) -> bool {
    // The standard fly and rocket clips are about one second long. Compare
    // an interval so a skipped display frame cannot lose or duplicate the cue.
    // Lightning starts a separate Warning on each target alongside Use.
    cast.item != Item::Thunderbolt
        && !cast.warned
        && !cast.hit
        && now >= cast.start
        && now < cast.impact
        && cast.impact - now <= 1_000
        && cast.item != Item::LionMaskRocket
        && (cast.flight.is_some() || cast.item == Item::Snowman)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Impact {
    Other,
    Drag,
    LockdownDrag,
    ClearLockdown,
    Shrink,
    Stun,
    Spin,
    Reverse(bool),
    Push,
    ClearUfo,
}

// Keep this exhaustive. Adding an item to the pool requires choosing its
// on-contact behaviour even when its only effect is handled by the item clock.
fn impact(item: Item) -> Impact {
    use Item::*;
    match item {
        Shield | Magnet | SuperMagnet | Angel | Booster | GoldShield | ProtectShield
        | SuperShield | AnimalBooster | Oil | Cloud | RainbowCloud | DarkCloud | Cloud2
        | DarkCloud2 | RainbowCloud2 | TigerGhost | Scanning | SlotLock => Impact::Other,
        Emp => Impact::ClearUfo,
        ForceZone => Impact::Push,
        Devil | NewDevil => Impact::Reverse(item == NewDevil),
        Ufo | AreaUfo | TigerRocket | DeliveryRocket | DinoClawRocket | PantherRocket
        | HoneyBee => Impact::Drag,
        Snowman => Impact::Shrink,
        Siren | SirenShield | LionMaskRocket | Banana | BigBanana => Impact::Spin,
        Rocket | WaterFly | WaterBomb | CandyRocket | CokeBomb | CokeRocket
        | CokeRocketWorldCup | DinoEggRocket | FoxTailRocket | GoldRocket | InfectedBomb
        | InfectedWaterFly | LockdownRocket | BlockRocket | PrisonBomb | PumpkinBomb | SnowBomb
        | SnowWaterFly | Talisman | Thunderbolt | WaterbombFly | GuideRocket | Mine | WaterMine
        | DuckMine | GoldEggMine | EggMine | SpringMine | CogWheelMine | Barricade
        | AbyssBarricade | TimeBomb | TimeCokeBomb | TimeInfectedBomb | TimeSnowBomb
        | RandomRocket => Impact::Stun,
    }
}

pub fn phase_impact(item: Item, phase: &str) -> Impact {
    match phase {
        "sub" if item.lockdown() => Impact::LockdownDrag,
        "empSpecial" if item.lockdown() => Impact::ClearLockdown,
        _ => impact(item),
    }
}

pub fn stuns(item: Item) -> bool {
    matches!(impact(item), Impact::Stun | Impact::Spin)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Outcome {
    Pickup(u32),
    Cast,
    Hit,
    Blocked,
    Miss,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct ItemEvent {
    /// Item instance consumed by this use, independent of event and cast IDs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_uid: Option<std::num::NonZeroU32>,
    pub id: u64,
    pub owner: u8,
    pub target: u8,
    pub item: Item,
    pub outcome: Outcome,
    pub cast: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct Inventory {
    pub aim: Aim,
    #[serde(skip_serializing_if = "Aim::idle")]
    secondary_aim: Aim,
    // Held separately so pickups and the next slot survive release.
    #[serde(skip_serializing_if = "Option::is_none")]
    held_item: Option<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    held_uid: Option<std::num::NonZeroU32>,
    #[serde(skip_serializing_if = "Inventory::no_item_uids")]
    item_uids: [Option<std::num::NonZeroU32>; 3],
    pub slot: Option<Item>,
    reserve: [Option<Item>; 2],
    // Absolute race times in queue order, independent of a held shot.
    #[serde(skip_serializing_if = "Inventory::no_pending_pickups")]
    usable_at: [u32; 3],
    pub shield_until: u64,
    // A siren shield can overlap an ordinary one. Only the ordinary
    // shield protects against an incoming siren.
    #[serde(skip_serializing_if = "Option::is_none")]
    siren_shield_until: Option<u64>,
    /// Active GoItemSpecialShield (state 1) supplied by the independent skill.
    /// Ordinary Shield, Angel and equipment responses never grant this state.
    pub special_shield_until: u64,
    pub hit_until: u64,
    #[serde(skip_serializing_if = "SlotLocks::empty")]
    slot_locks: SlotLocks,
    // Presentation only. Keep the latest face even if a shorter cast ends first.
    #[serde(skip)]
    lock_face: Option<(LockArt, u32)>,
    // Ex contact immunity expires on the item clock, before the next hit roll.
    #[serde(skip_serializing_if = "Option::is_none")]
    contact_until: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    talisman: Option<Talisman>,
    pub scan_until_ms: u32,
    invisible_until: u64,
    pub balloon_ready: u64,
    pub pop_until: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct Protection {
    item: Item,
    owner: usize,
    cast: u64,
    until: u64,
    end_ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ItemState {
    /// Modern school and scenario rockets acquire in registration order.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ordered_rocket_targets: bool,
    // Keep registration order across the cast queue drain and checkpoint restore.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shields: Vec<Protection>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    vehicle_ids: Vec<u64>,
    pub cars: Vec<Inventory>,
    pub ready: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    story_prizes: Vec<Item>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    exact_mission_prizes: bool,
    // A story player can claim at most one cube per update.
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_story_cube: Option<usize>,
    pub rng: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub story_ai: Option<StoryAi>,
    pub events: Vec<ItemEvent>,
    pub last_resolved: Option<u64>,
    pub casts: Vec<Cast>,
    // Retained for late frames and cloned on rewind. Neither the phase history
    // nor its delivery cursor contributes to the gameplay checksum.
    #[serde(skip)]
    pub history: PhaseHistory,
    pub now: u32,
    pub step: u64,
    offset: usize,
    pub allies: SeatRows<u16>,
    pub capacity: SeatRows<u8>,
    pub awards: u32,
    pub doubles: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    opening_given: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhaseEvent {
    /// Receiver-specific Cloud2 lifetime. Absent on full-length cues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_ms: Option<u32>,
    /// World position at Set survives expiry of the moving cast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Point>,
    pub serial: u64,
    pub cast: Option<u64>,
    pub time: u32,
    pub owner: usize,
    pub target: usize,
    /// A box consumed at capacity has no prize.
    pub item: Option<Item>,
    pub phase: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Aim {
    #[default]
    Idle,
    Seeking,
    /// Candidate and its score (IEEE bits) outside the firing cone.
    Tracking(usize, u32),
    Locked(usize),
}

pub struct Racer {
    pub slot: u8,
    pub team: Option<u8>,
    pub pos: Point,
    pub anchor: [f64; 16],
    pub distance: f64,
    /// A finisher still has a place, even though it cannot take new hits.
    pub finish_ms: Option<f64>,
    pub active: bool,
    pub pressed: bool,
    /// Effective throttle and boost state sampled from the driver.
    pub booster_ready: bool,
    pub held: bool,
    pub cancel: bool,
    pub parameters: ItemParameters,
    pub balloon: Option<(u32, u32)>,
}
impl Racer {
    fn leader(field: &[Self]) -> Option<(usize, &Self)> {
        field
            .iter()
            .enumerate()
            .filter(|(_, p)| p.active)
            .max_by(|(_, a), (_, b)| a.distance.total_cmp(&b.distance).then(b.slot.cmp(&a.slot)))
    }

    fn opponent(&self, other: &Self) -> bool {
        self.slot != other.slot && other.active && (self.team.is_none() || self.team != other.team)
    }
}
#[derive(Debug)]
pub enum Action {
    Boost(usize, u32),
    AnimalBoost(usize, u32),
    /// The driver gates this boost independently of the shield itself.
    SuperShieldBoost(usize, u32),
    SirenBoost(usize, u32),
    /// World-space force for one frame, integrated by the receiving kart.
    Pull(usize, Point),
    Impact(usize),
    Balloon(usize, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum MineLaunch {
    Center(Point),
    Side([Point; 3]),
}

#[derive(Clone, Copy)]
pub struct TrapSite {
    pub point: Point,
    pub normal: Point,
    pub launch: Option<MineLaunch>,
    pub fixed: Option<[f64; 16]>,
}

/// Queries run against the same course snapshot as the current driver poses.
/// Route destinations and trap sites use native item coordinates.
/// None keeps the scenario fallback. An empty list means all road rays missed.
pub trait ItemCourse {
    /// Comparison keys in racer order. Distance-only courses can use
    /// GridStanding::distance_progress to tie the unavailable integer keys.
    fn progress_keys(&self) -> Option<[ProgressKeys; 8]> {
        None
    }

    /// Per receiver, the roster indices that caused a body response this step.
    /// Scenarios and rooms without pair physics keep their proximity test.
    fn contact_sources(&self) -> Option<[u8; 8]> {
        None
    }

    fn ahead(&mut self, owner: usize, distance: f64) -> Result<Point, &'static str>;
    fn cloud_frame(&mut self, _owner: usize) -> Result<[f64; 9], &'static str> {
        Err("Missing cloud course frame")
    }
    fn barriers(
        &mut self,
        _leader: usize,
        _ahead: f64,
        _spread: f64,
    ) -> Result<Option<Vec<[f64; 16]>>, &'static str> {
        Ok(None)
    }
    fn traps(
        &mut self,
        owner: usize,
        car: &Racer,
        item: Item,
    ) -> Result<Option<Vec<TrapSite>>, &'static str>;
}

// Scenario callers supply route lookahead only and retain their single trap.
struct Routes<F>(F);
impl<F: FnMut(usize, f64) -> Result<[f64; 9], &'static str>> ItemCourse for Routes<F> {
    fn ahead(&mut self, owner: usize, distance: f64) -> Result<Point, &'static str> {
        let [x, y, z, ..] = (self.0)(owner, distance)?;
        Ok([x, -z, y])
    }
    fn cloud_frame(&mut self, owner: usize) -> Result<[f64; 9], &'static str> {
        (self.0)(owner, 0.)
    }
    fn barriers(
        &mut self,
        leader: usize,
        ahead: f64,
        spread: f64,
    ) -> Result<Option<Vec<[f64; 16]>>, &'static str> {
        let frame = (self.0)(leader, ahead)?;
        geometry::barrier_poses(frame, spread, |p| Ok(Some(p))).map(Some)
    }
    fn traps(
        &mut self,
        _: usize,
        _: &Racer,
        _: Item,
    ) -> Result<Option<Vec<TrapSite>>, &'static str> {
        Ok(None)
    }
}

fn rear(car: &Racer) -> Point {
    std::array::from_fn(|a| car.anchor[12 + a] + car.anchor[4 + a] * 2.)
}

pub fn steps(ms: u32) -> u64 {
    u64::from(ms.div_ceil(TICK_MS))
}

fn aim_at(
    item: Item,
    car: &Racer,
    field: &[Racer],
    previous: Aim,
    other: Aim,
    ordered: bool,
) -> Aim {
    let reserved = other.candidate();
    let mut body = [0.; 15];
    body[0..3].copy_from_slice(&car.pos);
    let m = place_world_matrix(car.anchor);
    body[9..12].copy_from_slice(&m[0..3]);
    for a in 0..3 {
        body[12 + a] = -m[4 + a];
    }
    let aim = crate::magnet::MagnetBody::from_words(&body);
    let targets = field
        .iter()
        .enumerate()
        .filter(|(j, p)| {
            reserved != Some(*j)
                && p.active
                && p.slot != car.slot
                && (item.magnet()
                    || matches!(item, Item::CokeRocket | Item::CokeRocketWorldCup)
                    || car.opponent(p))
        })
        .map(|(j, p)| (j, p.pos));
    previous.acquire(aim, car.pos, targets, ordered)
}

impl Aim {
    /// Use the same sight cone and tracking states for vehicles and course
    /// targets. Ordered rockets take the first eligible target on press.
    pub fn acquire(
        self,
        sight: crate::magnet::MagnetBody,
        origin: Point,
        targets: impl Iterator<Item = (usize, Point)>,
        ordered: bool,
    ) -> Self {
        let current = self.candidate();
        let mut candidates = targets
            .map(|(j, pos)| (j, sight.aim(pos), diff(pos, origin)))
            .filter(|(_, score, _)| *score < 1.);
        let selected = if ordered && self == Aim::Idle {
            candidates.next()
        } else {
            candidates.min_by(|a, b| {
                a.1.total_cmp(&b.1)
                    .then_with(|| (current == Some(b.0)).cmp(&(current == Some(a.0))))
                    .then_with(|| {
                        if ordered {
                            std::cmp::Ordering::Equal
                        } else {
                            a.2.total_cmp(&b.2)
                        }
                    })
            })
        };
        selected.map_or(Aim::Seeking, |(j, score, _)| {
            if score < 0.5 {
                Aim::Locked(j)
            } else {
                Aim::Tracking(j, score.to_bits())
            }
        })
    }
}

// At most one input per seat per grid step, including both window endpoints.
const MAX_DRIVER_ACTIONS: usize = GRID_SEATS * (250 / TICK_MS as usize + 1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DriverRequest {
    Throw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriverAction {
    pub serial: u64,
    pub time: u32,
    pub slot: usize,
    pub item: Item,
    pub request: DriverRequest,
}

impl DriverAction {
    pub fn covers(item: Item) -> bool {
        matches!(item, Item::WaterFly | Item::TimeBomb)
    }

    pub fn recent(&self, now: u32) -> bool {
        now.checked_sub(self.time).is_some_and(|age| age <= 250)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhaseHistory {
    driver_actions: Vec<DriverAction>,
    action_serial: u64,
    pub events: Vec<PhaseEvent>,
    serial: u64,
    deadline_overflow: bool,
    invalid_area_size: bool,
}

#[test]
fn mine_columns_only_roll_until_the_first_success() {
    let mut bonus = Bonus::default();
    let gear = Accessories::default();
    let mut rng = 42;
    assert_eq!(bonus.eat_mine(Item::Mine, gear, &mut rng), None);
    assert_eq!(rng, 42);
    bonus.chance.insert("mine".into(), 70);
    for threshold in [69, 70] {
        let mut seed = (0..10_000)
            .find(|&seed| roll(&mut { seed }, 100) == threshold)
            .unwrap();
        let mut expected = seed;
        roll(&mut expected, 100);
        assert_eq!(
            bonus.eat_mine(Item::Mine, gear, &mut seed),
            (threshold < 70).then_some("eat")
        );
        assert_eq!(seed, expected);
    }
    bonus.chance.insert("mineWithKindOfEgg".into(), 100);
    bonus.chance.insert("mineWithEggMine".into(), 0);
    let mut expected = rng;
    roll(&mut expected, 100);
    assert_eq!(bonus.eat_mine(Item::EggMine, gear, &mut rng), Some("eat"));
    assert_eq!(rng, expected);
}
