//! The grid adapter translates fixed-step controls and physical reactions.
//! The item rules and the rendered stages are also used by scenario drivers.
use super::authority::{AdmissionError, AdmissionKind};
use super::*;
pub(crate) use crate::item_digest::layout_digest;
use crate::{
    item_digest,
    item_media::{kart_pose, RaceItems},
    item_motion::MotionBank,
};
use openkart_rules::race_items::{Action, ItemParameters, Racer};
pub use openkart_rules::race_items::{Inventory, Item, ItemEvent, ItemState, ItemView, Outcome};
use openkart_simulation::race_driver::ItemReaction;

pub(super) struct Source {
    pub rider: crate::item_tables::Rider,
    pub path: std::path::PathBuf,
    pub region: crate::Region,
    pub track: String,
    pub kart: Option<u16>,
    pub start: openkart_simulation::race_driver::StartBoost,
    pub parameters: Result<ItemParameters, &'static str>,
}
pub(super) struct Field {
    #[cfg(test)]
    pub progress_fixture: Option<Vec<f64>>,
    pub seed: u32,
    pub bank: openkart_rules::race_items::ItemRules,
    pub parameters: Vec<ItemParameters>,
    pub(super) balloons: Vec<Option<(u32, u32)>>,
    pub motion: MotionBank,
}

pub(super) fn validate(state: &ItemState, saved: &RaceCheckpoint) -> bool {
    let n = saved.header.roster.entries().len();
    let step = u64::from(saved.grid.steps());
    state.cars.len() == n
        && state
            .casts
            .iter()
            .all(|c| c.target < n && c.owner < n && c.start <= c.impact)
        && state.events.iter().enumerate().all(|(i, e)| {
            step > 0 && e.id == ((step - 1) << 32) | (saved.grid.event_count() + i) as u64
        })
        && state
            .checksum(saved.grid.steps())
            .is_ok_and(|hash| Some(hash) == saved.item_checksum)
}

pub(super) fn advance(
    state: &mut ItemState,
    field: &Field,
    roster: &Roster,
    batch: &[StepInput],
    frames: &[RolloutFrame],
    eligible: [bool; 8],
    offset: usize,
    stunned: [bool; 8],
    sample: &mut dyn openkart_rules::race_items::ItemCourse,
) -> Result<Vec<(usize, ItemReaction)>, &'static str> {
    let step = batch[0].step;
    // Step one prepares the countdown. The transition to two displays 3.
    if frames
        .first()
        .is_some_and(|f| f.phase == 1 && f.countdown_step == 2)
    {
        state.grant_grid_openings(&field.bank, &field.parameters);
    }
    let now = (step * crate::TICK_MS as u64) as u32;
    for c in &mut state.casts {
        // Water Angel can leave a visual and landing window after release.
        let life = c.end.saturating_sub(c.impact);
        if c.is_anchored_hit() && !stunned[c.target] && c.item.hit_motion_ms(c.phase, life) == life
        {
            c.end = c.end.min(now);
        }
    }
    for (i, input) in batch.iter().enumerate() {
        if !input.frame().cancel {
            for edge in &input.frame().edges {
                if edge.down != 0. {
                    state.talisman_press(i, edge.action as u32, now);
                }
            }
        }
    }
    // Supply exact progress at the physics boundary for room tests. Keep
    // eligibility, contacts and the frame-to-racer mapping on the normal path.
    #[cfg(test)]
    let adjusted = field.progress_fixture.as_ref().map(|progress| {
        assert_eq!(frames.len(), progress.len());
        let mut adjusted = frames.to_vec();
        for (frame, &distance) in adjusted.iter_mut().zip(progress) {
            frame.continuous_distance = distance;
        }
        adjusted
    });
    #[cfg(test)]
    let frames = adjusted.as_deref().unwrap_or(frames);
    let separate_swap = field.bank.ordinary_p3563;
    let cars = frames
        .iter()
        .enumerate()
        .map(|(i, f)| Racer {
            slot: roster.entries()[i].slot,
            team: roster.teams().map(|teams| teams[i]),
            pos: f.position,
            anchor: kart_pose(f.position, f.right, f.forward, f.up),
            distance: f.continuous_distance,
            finish_ms: f.finish_ms,
            active: eligible[i],
            pressed: pressed(&batch[i], separate_swap),
            booster_ready: f.item_booster_ready,
            held: {
                let held = crate::session::Action::from_mask(batch[i].held);
                held.boost || (!separate_swap && held.swap)
            },
            cancel: batch[i].frame().cancel
                || matches!(
                    batch[i].decision,
                    crate::host::session::inputs::Decision::Release
                ),
            parameters: field.parameters[i],
            balloon: field.balloons[i],
        })
        .collect::<Vec<_>>();
    let actions = state.tick_on_course(&field.bank, &cars, now, step, offset, sample)?;
    // The use edge can arm a manual dual burst before the slot check.
    // Vehicle eligibility and the activation window belong to physics.
    let bursts = cars.iter().enumerate().filter_map(|(i, car)| {
        (field.bank.ordinary_p3563
            && car.active
            && car.pressed
            && !car.cancel
            && (3..=11).contains(&frames[i].booster_state))
        .then_some((i, ItemReaction::ArmDualBoost))
    });
    Ok(bursts
        .chain(actions.into_iter().filter_map(|action| {
            Some(match action {
                Action::Boost(i, life_ms) => (i, ItemReaction::Boost { life_ms }),
                Action::AnimalBoost(i, life_ms) => (i, ItemReaction::AnimalBoost { life_ms }),
                Action::SirenBoost(i, life_ms) => (i, ItemReaction::SirenBoost { life_ms }),
                Action::SuperShieldBoost(i, life_ms) => {
                    (i, ItemReaction::SuperShieldBoost { life_ms })
                }
                Action::Pull(i, force) => (i, ItemReaction::Pull { force }),
                Action::Impact(index) => {
                    let c = &state.casts[index];
                    (
                        c.target,
                        field.motion.command(
                            c.item,
                            c.phase,
                            frames[c.target].time_ms as u32,
                            c.end.saturating_sub(now),
                        ),
                    )
                }
                Action::Balloon(..) => return None,
            })
        }))
        .collect())
}
fn pressed(input: &StepInput, separate_swap: bool) -> bool {
    input
        .frame()
        .edges
        .iter()
        .any(|e| crate::action::activates_item(e.action as u32, separate_swap) && e.down != 0.)
}

fn kart_ids(karts: impl Iterator<Item = Option<u16>>) -> Result<Vec<u16>, AdmissionError> {
    karts
        .enumerate()
        .map(|(i, kart)| {
            kart.ok_or_else(|| AdmissionError {
                selection: Some(i),
                kind: AdmissionKind::MissingKartIdentity,
                message: "missing kart item identity".into(),
            })
        })
        .collect()
}

#[test]
fn first_missing_identity_wins_in_grid_order() {
    for first in [0, 3, 7] {
        let mut ids = [Some(42); 8];
        ids[first..].fill(None);
        let error = kart_ids(ids.into_iter()).unwrap_err();
        assert_eq!(error.selection, Some(first));
        assert_eq!(error.kind, AdmissionKind::MissingKartIdentity);
        assert_eq!(error.to_string(), "missing kart item identity");
    }
}

impl WorldSession {
    /// Empty placement lists use the course's own item cubes.
    /// Enabling items on a time-attack grid retains each driver's acceleration
    /// and hit recovery. Build an item grid for the full item driving policy.
    pub fn enable_items(&mut self, seed: u32, boxes: Vec<[f64; 3]>) -> Result<(), String> {
        self.enable_items_detailed(seed, boxes)
            .map_err(|e| e.message)
    }
    pub fn enable_items_detailed(
        &mut self,
        seed: u32,
        boxes: Vec<[f64; 3]>,
    ) -> Result<(), AdmissionError> {
        self.ready()?;
        if self.header.rules.mode.is_grid_speed()
            || self.steps() != 0
            || self.items.is_some()
            || boxes.len() > 4096
            || boxes.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("Invalid or already published item configuration".into());
        }
        let source = self
            .item_source
            .as_ref()
            .ok_or("Missing item tables, kart item identities and motion rules")?;

        let n = self.roster().entries().len();
        if !self.peer_sources.is_empty() && self.peer_sources.len() + 1 != n {
            return Err("Missing peer item parameters".into());
        }
        let mut client = crate::assets::Client::open_with_region(&source.path, source.region)?;
        let rows: Vec<_> = (0..n)
            .map(|i| {
                if i == 0 || self.peer_sources.is_empty() {
                    source
                } else {
                    &self.peer_sources[i - 1]
                }
            })
            .collect();
        let parameters = rows
            .iter()
            .map(|row| row.parameters)
            .collect::<Result<Vec<_>, _>>()?;
        let starts = rows.iter().map(|row| row.start).collect::<Vec<_>>();
        let balloons = rows.iter().map(|row| row.rider.balloon).collect::<Vec<_>>();
        let openings: Vec<_> = parameters.iter().map(|p| p.opening.map(|v| v.0)).collect();
        let mut bank = RaceItems::field_with_openings(
            &mut client,
            &source.track,
            kart_ids(rows.iter().map(|r| r.kart))?,
            &boxes,
            self.roster().teams().is_some(),
            crate::item_media::Purpose::Grid,
            &openings,
        )?;
        if bank.rules.cubes.is_empty() || bank.rules.cubes.len() > 4096 {
            return Err("Expected 1..4096 item boxes".into());
        }
        bank.equip(source.rider, 1)?;
        for (i, row) in rows.iter().enumerate().skip(1) {
            row.rider.apply_to_slot(&mut bank.rules, i)?;
        }
        let ordinary_p3563 = self.header.rules.mode.is_item() && bank.rules.ordinary_p3563;
        if ordinary_p3563 {
            // Equipped pets take these defense draws even without a matching entry.
            // Resolve each seat before hashing the effective room rules.
            for (gear, row) in bank.rules.gear.iter_mut().zip(&rows) {
                if row.rider.has_ordinary_pet {
                    gear.pet_water_fly.get_or_insert(0);
                    gear.pet_water_bomb.get_or_insert(0);
                    // Only riders able to trigger the extra guard need a new digest.
                    gear.snow_pet_after_shield = *gear.pet_snow_bomb.get_or_insert(0) > 0;
                    gear.pet_rocket.get_or_insert(0);
                }
            }
        }
        let mut digest =
            item_digest::digest(&bank.rules, &bank.motion, parameters[0], source.start)?;
        if !self.peer_sources.is_empty() {
            digest = item_digest::grid_digest(digest, &starts, &parameters, &balloons)?;
        }
        let mut motion = bank.motion;
        motion.install(&mut self.grid)?;
        // Item rooms already selected their vehicle policy before admission.
        // Apply only the launch pair covered by the item digest here.
        self.grid
            .configure_item_room_starts(&starts, ordinary_p3563)?;
        // The simulation and the retained field use the published seed.
        let rules = crate::match_rules::ItemRules {
            revision: crate::match_rules::ITEM_REVISION,
            seed,
            layout: layout_digest(bank.rules.cubes.iter().copied()),
            digest,
        };
        self.items = Some(ItemState::for_grid(
            self.roster().entries().iter().map(|entry| entry.vehicle.0),
            bank.rules.cubes.len(),
            rules.seed,
        ));
        self.item_field = Some(Box::new(Field {
            #[cfg(test)]
            progress_fixture: None,
            seed: rules.seed,
            bank: bank.rules,
            parameters,
            balloons,
            motion,
        }));
        self.header.rules.items = Some(rules);
        Ok(())
    }
    pub fn items(&self) -> Option<&ItemState> {
        self.items.as_ref()
    }
}
