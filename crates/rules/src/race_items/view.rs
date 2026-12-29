//! Snapshot projection for a local viewer or a skipped network frame.
use super::*;
use crate::item_presentation::Mat4;
use serde::Deserialize;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visible {
    pub cast: u64,
    pub item: Item,
    pub phase: String,
    pub owner: usize,
    pub target: usize,
    pub at: u32,
    pub until: u32,
    pub flight: Option<Mat4>,
    pub ground: Option<Mat4>,
    pub from: Point,
}
impl PhaseEvent {
    pub(super) fn recent(&self, now: u32) -> bool {
        // Keep longer-lived transitions across skipped snapshots. Transient
        // sound cues still have the original half-second horizon.
        let retained = match self.phase.as_str() {
            "cloudScreen" => {
                return now.saturating_sub(self.time) <= self.cloud_ms.unwrap_or(cloud::SCREEN_MS)
            }
            "set" => self.anchor.is_some(),
            "hit" | "small" => true,
            "use" => matches!(
                self.item,
                Some(Item::Ufo | Item::Magnet | Item::SuperMagnet)
            ),
            _ => false,
        };
        now.saturating_sub(self.time) <= if retained { 6000 } else { 500 }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LockArt {
    Freeze,
    Pumpkin,
    Talisman,
}

/// A sampled overlay, including its invisible blink frames. Never gates input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotLockView {
    pub art: LockArt,
    pub covered: [bool; 3],
    pub opacity: u8,
}

impl Inventory {
    fn lock_view(&self, seat: usize, casts: &[Cast], now: u32) -> Option<SlotLockView> {
        let (art, entered) = self.lock_face?;
        let locked = self.slot_locks.active();
        // F8B928 starts the blink only on the final display release. Read the
        // actual post phases so steering escapes and skipped frames agree.
        let mut release = None;
        for cast in casts
            .iter()
            .filter(|c| c.target == seat && c.hit && c.end > now)
        {
            let item = cast.item;
            let at = match (item, cast.phase) {
                (Item::Talisman, "escape") => cast.impact,
                _ if !locked || !item.locks_slots() => continue,
                (Item::Talisman, "post") => cast.impact,
                (_, "post") => cast.end.saturating_sub(2000).max(cast.impact),
                (_, "hit") => cast.end,
                _ => continue,
            };
            release = Some(release.unwrap_or(0).max(at));
        }
        let opacity = if let Some(elapsed) = now.checked_sub(release?) {
            let duration = if art == LockArt::Talisman { 500 } else { 2000 };
            if elapsed >= duration || elapsed % 500 < 250 {
                0
            } else {
                255
            }
        } else {
            (now.saturating_sub(entered).min(500) * 255 / 500) as u8
        };
        let covered = [self.slot, self.reserve[0], self.reserve[1]]
            .map(|item| item != Some(Item::Angel) || self.slot_locks.blocks(Item::Angel));
        Some(SlotLockView {
            art,
            covered,
            opacity,
        })
    }
}

/// Self-contained live stages and a short phase history survive skipped network
/// frames. The pack, geometry and physics controllers stay local.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemView {
    pub now: u32,
    pub active: Vec<Visible>,
    pub cues: Vec<PhaseEvent>,
    pub driver_actions: Vec<DriverAction>,
    pub taken: Vec<u32>,
    pub allies: SeatRows<u16>,
    pub aims: SeatRows<Aim>,
    #[serde(default, skip_serializing_if = "no_secondary_aims")]
    pub secondary_aims: SeatRows<Aim>,
    #[serde(default)]
    pub aiming_rockets: u16,
    #[serde(default, skip_serializing_if = "no_talismans")]
    pub talismans: SeatRows<Option<Talisman>>,
    pub capacity: SeatRows<u8>,
    pub scan_mask: u16,
    pub balloons: SeatRows<u8>,
    pub scanned: Vec<Vec<f64>>,
    /// Ordinary HUD icons and lock flags. Scans use the actual inventory.
    pub slots: Vec<([f64; 3], [bool; 3])>,
    #[serde(default, skip_serializing_if = "no_locks")]
    pub slot_locks: SeatRows<Option<SlotLockView>>,
    /// Last pending panel per driver, retained for single-panel readers.
    #[serde(default, skip_serializing_if = "no_pickups")]
    pub pickups: SeatRows<Option<u8>>,
    /// Earlier pending panels in inventory order, including dark positions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pickup_prefix: Option<SeatRows<Vec<Option<u8>>>>,
}
fn no_secondary_aims(aims: &SeatRows<Aim>) -> bool {
    aims.len() == GRID_SEATS && aims.iter().all(Aim::idle)
}
fn no_locks(locks: &SeatRows<Option<SlotLockView>>) -> bool {
    locks.len() == GRID_SEATS && locks.iter().all(Option::is_none)
}
fn no_pickups(pickups: &SeatRows<Option<u8>>) -> bool {
    pickups.len() == GRID_SEATS && pickups.iter().all(Option::is_none)
}
fn no_talismans(t: &SeatRows<Option<Talisman>>) -> bool {
    t.len() == GRID_SEATS && t.iter().all(Option::is_none)
}
impl ItemView {
    pub fn aim(&self, slot: usize) -> Option<Option<usize>> {
        match self.aims.get(slot)? {
            Aim::Idle => None,
            Aim::Seeking | Aim::Tracking(..) => Some(None),
            Aim::Locked(target) => Some(Some(*target)),
        }
    }
    pub fn hidden(&self, focus: usize, other: usize) -> bool {
        other != focus
            && other < self.allies.len()
            && focus < self.allies.len()
            && self.allies[focus] & (1 << other) == 0
            && self.invisible(other)
    }
    /// The status on the kart, independent of which player is looking at it.
    pub fn invisible(&self, slot: usize) -> bool {
        self.active.iter().any(|c| {
            c.item == Item::TigerGhost
                && c.target == slot
                && c.phase == "hit"
                && (c.at..c.until).contains(&self.now)
        })
    }
    pub fn scanned(&self, focus: usize) -> Option<Vec<Vec<f64>>> {
        (focus < self.allies.len() && self.scan_mask & (1 << focus) != 0).then(|| {
            self.scanned
                .iter()
                .enumerate()
                .map(|(i, slots)| {
                    if self.allies[focus] & (1 << i) == 0 {
                        slots.clone()
                    } else {
                        vec![]
                    }
                })
                .collect()
        })
    }
    /// Each grid seat can issue at most one request per committed step.
    /// The first step has simulation time zero.
    pub fn driver_action_limit(&self) -> u64 {
        (u64::from(self.now / TICK_MS) + 1) * self.slots.len().min(GRID_SEATS) as u64
    }

    pub fn validate(&self, count: usize, step: u32, boxes: usize) -> bool {
        let width = count.max(GRID_SEATS);
        count <= STORY_SEATS
            && [
                self.allies.len(),
                self.aims.len(),
                self.secondary_aims.len(),
                self.talismans.len(),
                self.capacity.len(),
                self.balloons.len(),
                self.slot_locks.len(),
                self.pickups.len(),
            ]
            .into_iter()
            .all(|len| len == width)
            && (self.scan_mask | self.aiming_rockets) >> width == 0
            && self.allies.iter().all(|mask| mask >> width == 0)
            && self
                .talismans
                .iter()
                .flatten()
                .all(|t| t.settled <= t.matched && t.matched <= 5 && t.keys.iter().all(|k| *k < 4))
            && self
                .aims
                .iter()
                .zip(self.secondary_aims.iter().copied())
                .enumerate()
                .all(|(i, (&first, second))| {
                    let valid = |aim| match aim {
                        Aim::Tracking(j, bits) => {
                            i < count
                                && j < count
                                && i != j
                                && (0.5..1.).contains(&f32::from_bits(bits))
                        }
                        Aim::Locked(j) => i < count && j < count && i != j,
                        Aim::Seeking => i < count,
                        Aim::Idle => true,
                    };
                    valid(first)
                        && valid(second)
                        && (!first.idle() || (second.idle() && self.aiming_rockets & (1 << i) == 0))
                        && (first.candidate().is_none() || first.candidate() != second.candidate())
                })
            && self.balloons.iter().all(|b| *b <= 2)
            && self.capacity.iter().all(|n| *n <= 3)
            && self.now == step.saturating_sub(1).saturating_mul(TICK_MS)
            && self.slots.len() == count
            && self.slot_locks[count..].iter().all(Option::is_none)
            && self.pickups[count..].iter().all(Option::is_none)
            && self.pickup_prefix.as_ref().is_none_or(|rows| {
                rows.len() == width
                    && rows.iter().enumerate().all(|(i, row)| {
                        row.is_empty() || i < count && row.len() < usize::from(self.capacity[i])
                    })
            })
            && self.slots.iter().all(|s| {
                s.0.iter()
                    .all(|x| x.is_finite() && x.fract() == 0. && (-1.0..=255.0).contains(x))
            })
            && (self.scanned.is_empty()
                || self.scanned.len() == count
                    && self
                        .scanned
                        .iter()
                        .all(|s| s.len() <= 3 && s.iter().all(|n| n.is_finite())))
            && self.taken.len() == boxes
            && boxes <= 4096
            && self.driver_actions.len() <= MAX_DRIVER_ACTIONS
            && self.driver_actions.iter().all(|a| {
                a.slot < count
                    && step != 0
                    && (1..=self.driver_action_limit()).contains(&a.serial)
                    && DriverAction::covers(a.item)
                    && a.recent(self.now)
            })
            && self
                .driver_actions
                .windows(2)
                .all(|pair| pair[0].serial < pair[1].serial && pair[0].time <= pair[1].time)
            && self.cues.len() <= 1024
            && self.active.len() <= 1024
            && self.cues.iter().all(|c| {
                c.owner < count
                    && c.target < count
                    && c.time <= self.now
                    && (c.item.is_some()
                        || (c.phase == "eaten"
                            && c.owner == c.target
                            && c.cast.is_none()
                            && c.anchor.is_none()))
                    && c.cloud_ms.is_none_or(|ms| {
                        c.phase == "cloudScreen"
                            && c.item == Some(Item::Cloud2)
                            && ms <= cloud::SCREEN_MS
                    })
                    && c.phase.len() <= 32
                    && c.anchor.is_none_or(|p| p.into_iter().all(f64::is_finite))
            })
            && self.active.iter().all(|c| {
                c.owner < count
                    && c.target < count
                    && c.at <= c.until
                    && c.phase.len() <= 32
                    && c.from
                        .iter()
                        .chain(c.flight.iter().flatten())
                        .chain(c.ground.iter().flatten())
                        .all(|v| v.is_finite())
            })
    }
}
impl ItemState {
    pub fn presentation(&self) -> ItemView {
        let scan_mask = self.cars.iter().enumerate().fold(0, |m, (i, c)| {
            m | (u16::from(c.scan_until_ms > self.now) << i)
        });
        let balloons = SeatRows::from_fn(self.cars.len(), |i| match self.cars.get(i) {
            Some(c) if c.pop_until > self.step => 1,
            Some(c) if c.balloon_ready > self.step => 2,
            _ => 0,
        });
        let mut pickups = SeatRows::from_fn(self.cars.len(), |_| None);
        let mut pickup_prefix = None;
        let slots = self
            .cars
            .iter()
            .enumerate()
            .map(|(i, car)| {
                let mut earlier = Vec::new();
                let (icons, disabled, notice) = car.hud(self.step, self.now, &mut earlier);
                if !earlier.is_empty() {
                    let rows = pickup_prefix
                        .get_or_insert_with(|| SeatRows::from_fn(self.cars.len(), |_| Vec::new()));
                    rows[i] = earlier;
                }
                pickups[i] = notice;
                (icons, disabled)
            })
            .collect();
        ItemView {
            now: self.now,
            slot_locks: SeatRows::from_fn(self.cars.len(), |i| {
                self.cars.get(i)?.lock_view(i, &self.casts, self.now)
            }),
            balloons,
            capacity: self.capacity,
            allies: self.allies,
            talismans: SeatRows::from_fn(self.cars.len(), |i| {
                self.cars.get(i).and_then(|c| c.talisman)
            }),
            aims: SeatRows::from_fn(self.cars.len(), |i| {
                self.cars.get(i).map_or(Aim::Idle, |c| c.aim)
            }),
            secondary_aims: SeatRows::from_fn(self.cars.len(), |i| {
                self.cars.get(i).map_or(Aim::Idle, |c| c.secondary_aim)
            }),
            aiming_rockets: self.cars.iter().enumerate().fold(0, |mask, (i, c)| {
                mask | (u16::from(c.held_item == Some(Item::Rocket)) << i)
            }),
            scan_mask,
            scanned: if scan_mask == 0 {
                vec![]
            } else {
                self.cars
                    .iter()
                    .map(|c| c.items().map(|item| f64::from(item.slot_id())).collect())
                    .collect()
            },
            active: self
                .casts
                .iter()
                .filter_map(|c| {
                    if c.end <= self.now || c.start > self.now {
                        return None;
                    }
                    Some(Visible {
                        cast: c.id,
                        item: c.item,
                        phase: if c.hit { c.phase } else { "use" }.into(),
                        owner: c.owner,
                        target: c.target,
                        at: if c.hit { c.impact } else { c.start },
                        until: if c.hit { c.end } else { c.impact },
                        flight: c.flight.as_ref().map(|f| f.matrix),
                        ground: c
                            .cloud
                            .as_ref()
                            .map(|v| v.pose(c.from))
                            .or_else(|| c.mine_pose(self.now))
                            .or_else(|| {
                                if !c.hit
                                    || c.phase == "set"
                                    || (c.item.barrier()
                                        && matches!(c.phase, "active" | "disappear"))
                                {
                                    c.banana_pose.as_deref().copied()
                                } else {
                                    None
                                }
                            })
                            .or(c.impact_anchor),
                        from: c.from,
                    })
                })
                .collect(),
            cues: self.history.events.clone(),
            driver_actions: self.history.driver_actions.clone(),
            taken: self
                .ready
                .iter()
                .map(|&t| {
                    if t > self.step {
                        self.now
                            .saturating_add(((t - self.step) as u32).saturating_mul(TICK_MS))
                    } else {
                        0
                    }
                })
                .collect(),
            slots,
            pickups,
            pickup_prefix,
        }
    }
}

#[test]
fn phase_history_is_bounded_and_older_events_decode_without_anchor() {
    let mut state = ItemState::new(2, 0, 1);
    for _ in 0..1025 {
        state.signal(Item::Banana, "hit", 1, 0);
    }
    let mut v = state.presentation();
    assert_eq!(v.cues.len(), 1024);
    assert_eq!(v.cues[0].serial, 2);
    assert!(v.validate(2, 1, 0));
    let old = serde_json::to_value(&v.cues[0]).unwrap();
    assert!(old.get("anchor").is_none());
    let mut event: PhaseEvent = serde_json::from_value(old).unwrap();
    assert!(event.anchor.is_none() && event.recent(501) && !event.recent(6001));
    event.phase = "warn".into();
    assert!(!event.recent(501));
    v.cues[0].anchor = Some([f64::NAN; 3]);
    assert!(!v.validate(2, 1, 0));
}

#[test]
fn driver_action_history_checks_wire_bounds_and_rollback() -> Result<(), String> {
    use test_fixtures::{field, test_rules, NoCourse};
    let mut rules = test_rules(Item::WaterFly);
    rules.explicit_fly_actions = true;
    let mut state = ItemState::new(3, 0, 42);
    let mut cars = field();
    cars[2].pressed = true;
    for _ in 0..1024 {
        state.signal(Item::Shield, "use", 0, 0);
    }
    for _ in 0..=MAX_DRIVER_ACTIONS {
        state.cars[2].slot = Some(Item::WaterFly);
        state.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
    }
    let original = state.presentation();
    let mut view = original.clone();
    assert_eq!((view.cues.len(), view.cues[0].serial), (1024, 1));
    assert_eq!(view.driver_actions.len(), MAX_DRIVER_ACTIONS);
    assert_eq!(view.driver_actions[0].serial, 2);
    // The stress loop above overfills the queue at a single timestamp.
    // A real three-seat room needs at least 43 steps to reach serial 129.
    assert!(!view.validate(3, 1, 0));
    view.now = 42 * TICK_MS;
    for action in &mut view.driver_actions {
        action.time = view.now;
    }
    assert!(view.validate(3, 43, 0));
    let mut poisoned = view.clone();
    poisoned.driver_actions.last_mut().unwrap().serial = 130;
    assert!(!poisoned.validate(3, 43, 0));
    let mut wire = serde_json::to_value(&view).unwrap();
    for key in ["request", "item"] {
        let mut invalid = wire.clone();
        invalid["driver_actions"][0][key] = "Unknown".into();
        assert!(serde_json::from_value::<ItemView>(invalid).is_err());
    }
    wire.as_object_mut().unwrap().remove("driver_actions");
    assert!(serde_json::from_value::<ItemView>(wire).is_err());
    let mut bad = view.clone();
    bad.driver_actions
        .push(*view.driver_actions.last().unwrap());
    bad.driver_actions.last_mut().unwrap().serial += 1;
    bad.now += TICK_MS;
    assert!(!bad.validate(3, 44, 0));
    for change in 0..7 {
        let mut bad = view.clone();
        bad.now += 256;
        for action in &mut bad.driver_actions {
            action.time = bad.now - 250;
        }
        assert!(bad.validate(3, 59, 0));
        let first = &mut bad.driver_actions[0];
        match change {
            0 => first.time -= 1,
            1 => first.time += 1,
            2 => first.slot = 3,
            3 => first.serial = 0,
            4 => first.serial = 3,
            5 => first.item = Item::Rocket,
            _ => bad.driver_actions.last_mut().unwrap().time = bad.now + 1,
        }
        assert!(!bad.validate(3, 59, 0));
    }
    cars[2].pressed = false;
    state.tick_on_course(&rules, &cars, 250, 15, 0, &mut NoCourse)?;
    assert_eq!(state.presentation().driver_actions, original.driver_actions);
    state.tick_on_course(&rules, &cars, 251, 15, 0, &mut NoCourse)?;
    assert!(state.presentation().driver_actions.is_empty());
    // An error after the press rolls back both the request and its serial.
    state.cars[1].slot = Some(Item::TimeBomb);
    cars[1].pressed = true;
    let before = state.clone();
    assert!(state
        .tick_on_course(&rules, &cars, 256, 16, 0, &mut NoCourse)
        .is_err());
    assert_eq!(state, before);
    rules.defs.extend(test_rules(Item::TimeBomb).defs);
    state.tick_on_course(&rules, &cars, 256, 16, 0, &mut NoCourse)?;
    let mut legacy = before;
    rules.explicit_fly_actions = false;
    legacy.tick_on_course(&rules, &cars, 256, 16, 0, &mut NoCourse)?;
    assert_eq!(state.checksum(17)?, legacy.checksum(17)?);
    assert_eq!(state.history.events, legacy.history.events);
    assert_eq!(
        state.presentation().driver_actions[0].serial,
        MAX_DRIVER_ACTIONS as u64 + 2
    );
    Ok(())
}
