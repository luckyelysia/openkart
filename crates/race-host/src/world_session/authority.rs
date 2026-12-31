//! In-process authority for one race. The host owns scheduling and
//! storage. Nothing here polls a clock, waits for I/O or opens a connection.
use super::*;
use crate::match_rules::MatchRules;
use crate::{host::inputs::RaceId, GateEvent};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub loading_steps: u32,
    pub grace_steps: u32,
    /// Inclusive committed step count including countdown. Once a car finishes,
    /// the normal finish window replaces this deadline.
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub first_finish_steps: Option<u32>,
    pub finish_steps: u32,
}

impl Limits {
    /// Total consecutive missing inputs allowed on an authenticated reload.
    pub fn reconnect_steps(&self) -> u32 {
        self.grace_steps.saturating_mul(3)
    }
}

/// Required gameplay agreement. Textures, UI, music and build labels are
/// deliberately absent. Item rules carry their own random seed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub roster: Roster,
    pub rules: MatchRules,
    pub track: String,
    pub dynamic: bool,
    pub collision: [u8; 32],
    pub checkpoints: [u8; 32],
    pub vehicle: [u8; 32],
    pub limits: Limits,
}

impl Manifest {
    pub fn requires_baselines(&self) -> bool {
        self.dynamic
            || ((self.rules.kart_draft || self.rules.mode.is_grid_speed())
                && self.roster.entries().len() > 1)
            || !self.rules.peers.is_empty()
            || self.rules.contact.is_some()
            || self.rules.items.is_some()
            || self.rules.teams.is_some()
    }
    /// A renderer independently loads the track, vehicle and pickup positions.
    /// The feed owns the input policy and interaction simulation.
    pub(crate) fn validate_presentation(
        &self,
        track: &str,
        selection: &MatchRules,
        layout: Option<[u8; 32]>,
    ) -> Result<(), String> {
        if self.track != track {
            return Err("Presentation track differs from admitted track".into());
        }
        if self.rules.items.as_ref().map(|items| items.layout) != layout {
            return Err("Presentation item layout differs from admitted layout".into());
        }
        let mut expected = selection.clone().with_grid(&self.roster, self.rules.policy);
        expected.contact = self.rules.contact;
        expected.items.clone_from(&self.rules.items);
        self.rules.validate(&expected)
    }

    pub fn validate(&self, other: &Self) -> Result<(), String> {
        if self == other {
            return Ok(());
        }
        macro_rules! compare {
            ($($field:ident),+) => {$(
                if self.$field!=other.$field {
                    return Err(format!("Missing or incompatible {}",stringify!($field)));
                }
            )+}
        }
        compare!(track, dynamic);
        // A lap override also affects route data. Report the actionable
        // setting before the derived checkpoint or vehicle digest.
        self.rules.validate(&other.rules)?;
        compare!(collision, checkpoints, vehicle, roster, limits);
        Err("Incompatible race manifest".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Loading { deadline: u64 },
    Countdown { go: u64 },
    Racing,
    Settling,
    Settled,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Results {
    pub manifest: Manifest,
    pub steps: u32,
    pub finishers: Vec<GateEvent>,
    pub dnf: Vec<ParticipantId>,
    /// Standings in mode order. Empty for individual races.
    pub teams: Vec<TeamScore>,
}

/// Only crossings on the simulated segment can produce a finish.
pub fn valid_finish_segment(fraction: f64, t0: f64, t1: f64) -> bool {
    (0.0..=1.0).contains(&fraction) && t0 >= 0. && t0 <= t1 && t1.is_finite()
}

/// The grid publishes steps in order and interpolates within each step.
/// Keep the published ranks for exact ties, including on sparse grids.
pub fn valid_finish_order(steps: u32, finishes: impl IntoIterator<Item = (u32, f64)>) -> bool {
    let mut previous = None;
    for (step, time) in finishes {
        if step >= steps
            || !time.is_finite()
            || time < 0.
            || previous.is_some_and(|prior| (step, time) < prior)
        {
            return false;
        }
        previous = Some((step, time));
    }
    true
}

impl Results {
    pub fn winning_team(&self) -> Option<u8> {
        TeamScore::winner(&self.teams)
    }

    fn valid_outcomes(&self) -> bool {
        let entries = self.manifest.roster.entries();
        if self.finishers.len() + self.dnf.len() != entries.len() {
            return false;
        }
        if !valid_finish_order(
            self.steps,
            self.finishers.iter().map(|e| (e.step, e.pass.time_ms())),
        ) {
            return false;
        }
        // Ranks are published in finish order, independent of grid order.
        for (i, event) in self.finishers.iter().enumerate() {
            let pass = event.pass;
            if !pass.finish
                || event.rank.map(usize::from) != Some(i + 1)
                || !valid_finish_segment(pass.fraction, pass.t0, pass.t1)
            {
                return false;
            }
        }
        // Equal counts and exclusive coverage leave no room for duplicates
        // or unknown slots and participants.
        entries.iter().all(|entry| {
            self.dnf.contains(&entry.participant)
                != self.finishers.iter().any(|event| event.slot == entry.slot)
        })
    }
}

/// Only the store issues a receipt. The same RaceId must resolve to the
/// original immutable result, including in the lost-acknowledgement case.
#[derive(Clone, Debug, PartialEq)]
pub struct Receipt(Arc<Results>);
impl Receipt {
    pub fn results(&self) -> &Results {
        &self.0
    }
}

#[derive(Default)]
pub struct MemoryResults(HashMap<RaceId, Receipt>);
impl MemoryResults {
    pub fn commit(&mut self, results: Arc<Results>) -> Result<Receipt, String> {
        let roster = &results.manifest.roster;
        if results.teams
            != teams::standings(
                roster,
                &results.finishers,
                results.manifest.rules.items.is_some(),
            )?
            || !results.valid_outcomes()
        {
            if roster.teams().is_none() && results.teams.is_empty() {
                return Err("Invalid individual settlement".into());
            }
            return Err("Invalid team settlement".into());
        }
        let key = results.manifest.roster.race();
        let receipt = self
            .0
            .entry(key)
            .or_insert_with(|| Receipt(results.clone()));
        if receipt.0 != results {
            return Err("Conflicting result for RaceId".into());
        }
        Ok(receipt.clone())
    }
}

pub struct Authority {
    award_bonuses: Vec<crate::AwardBonus>,
    world: WorldSession,
    manifest: Manifest,
    loaded: [bool; 8],
    cursor: Cursor,
    frozen: Option<Arc<Results>>,
    receipt: Option<Receipt>,
    fault: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionKind {
    Other,
    PeerLoad,
    MissingKartIdentity,
}

/// Local diagnostics only. Shared course and start failures have no selection.
#[derive(Debug)]
pub struct AdmissionError {
    /// Zero-based row in the full selection order, including the focus car.
    /// This need not be the authored spawn slot.
    pub selection: Option<usize>,
    pub kind: AdmissionKind,
    pub message: String,
}

impl AdmissionError {
    pub fn new(selection: Option<usize>, message: String) -> Self {
        Self {
            selection,
            kind: AdmissionKind::Other,
            message,
        }
    }
}

impl From<String> for AdmissionError {
    fn from(message: String) -> Self {
        Self::new(None, message)
    }
}

impl From<&str> for AdmissionError {
    fn from(message: &str) -> Self {
        Self::new(None, message.into())
    }
}

impl std::fmt::Display for AdmissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AdmissionError {}

/// The roster already orders its slots. Before admission the display knows
/// only their ranks and omits the mounted car from its peer stream.
pub(crate) struct GridAssembly {
    slots: Vec<u8>,
    focus: usize,
}

impl GridAssembly {
    pub(super) fn world(roster: &Roster) -> Self {
        Self {
            slots: roster.entries().iter().map(|e| e.slot).collect(),
            focus: 0,
        }
    }

    pub(crate) fn slots(&self) -> &[u8] {
        &self.slots
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn display(count: usize, slot: Option<usize>) -> Self {
        Self {
            slots: (0..count as u8).collect(),
            focus: slot.unwrap_or(0),
        }
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn resolve_peers(
        &self,
        track: &str,
        peers: impl Iterator<Item = Result<PreparedRace, String>>,
        errors: (&str, &str),
        resolve: impl FnMut(u8, &mut crate::Race) -> Result<(), String>,
    ) -> Result<Vec<openkart_content::VehicleData>, String> {
        self.resolve_peers_detailed(track, peers, errors, resolve)
            .map_err(|e| e.message)
    }

    /// Resolve one vehicle at a time. A shared selection has no peer rows.
    /// Independent choices need all rows, including identical karts.
    pub(super) fn resolve_peers_detailed(
        &self,
        track: &str,
        peers: impl Iterator<Item = Result<PreparedRace, String>>,
        (invalid, incomplete): (&str, &str),
        mut resolve: impl FnMut(u8, &mut crate::Race) -> Result<(), String>,
    ) -> Result<Vec<openkart_content::VehicleData>, AdmissionError> {
        let mut footprints = Vec::new();
        let mut selections = (0..self.slots.len()).filter(|&i| i != self.focus);
        let mut shared = true;
        for peer in peers {
            // A peek during primary setup does not consume a selection.
            let selection = selections.next();
            let peer = peer.map_err(|message| AdmissionError {
                selection,
                kind: AdmissionKind::PeerLoad,
                message,
            })?;
            let mut race = peer.0;
            let i = selection.filter(|_| race.ids[0] == track).ok_or(invalid)?;
            resolve(self.slots[i], &mut race)?;
            if let crate::RaceSource::Content(row) = race.source {
                footprints.push(row.inputs.vehicle);
            }
            shared = false;
        }
        if !shared && selections.next().is_some() {
            return Err(incomplete.into());
        }
        Ok(footprints)
    }

    pub(crate) fn positions(
        &self,
        course: &crate::content::StaticRace,
        peers: &[openkart_content::VehicleData],
    ) -> Result<Vec<[f64; 3]>, String> {
        course.grid_positions(&self.slots, self.focus, peers)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn bind_display(
        &self,
        focus: GridBinding,
        mut peers: Vec<GridBinding>,
    ) -> Result<GridBinding, String> {
        if peers.is_empty() {
            return Ok(focus);
        }
        peers.insert(self.focus, focus);
        let mut rows = peers.into_iter();
        let mut grid = rows.next().unwrap();
        for row in rows {
            grid.push(row)?;
        }
        Ok(grid)
    }
}

/// Immutable starting order resolved locally. Shared-vehicle rooms carry a
/// single row. Neither the renderer nor the worker supplies missing rows
/// from the remote manifest.
#[derive(Clone)]
pub struct GridBinding {
    track: String,
    region: Option<crate::Region>,
    pub(super) rules: MatchRules,
    digests: ([[u8; 32]; 3], bool),
}

impl GridBinding {
    /// Append one independently resolved seat before attaching the room.
    pub fn push(&mut self, peer: Self) -> Result<(), String> {
        let ([collision, route, vehicle], dynamic) = peer.digests;
        let ([primary_collision, primary_route, _], primary_dynamic) = self.digests;
        if (collision, route, dynamic) != (primary_collision, primary_route, primary_dynamic)
            || self.region != peer.region
            || self.track != peer.track
        {
            return Err("Mismatched peer course".into());
        }
        if self.rules.speed != peer.rules.speed
            || self.rules.laps != peer.rules.laps
            || self.rules.mode != peer.rules.mode
            || !peer.rules.peers.is_empty()
        {
            return Err("Incompatible grid vehicle".into());
        }
        self.rules.peers.push(crate::match_rules::PeerRules {
            kart: peer.rules.kart,
            source: peer.rules.source,
            era: peer.rules.era,
            vehicle,
        });
        Ok(())
    }

    /// Validate before using an invitation, and again at the display boundary.
    pub fn validate(&self, manifest: &Manifest) -> Result<(), String> {
        self.validate_display(manifest, manifest.rules.items.as_ref().map(|i| i.layout))
    }

    pub(crate) fn validate_display(
        &self,
        manifest: &Manifest,
        layout: Option<[u8; 32]>,
    ) -> Result<(), String> {
        let expected = (
            [manifest.collision, manifest.checkpoints, manifest.vehicle],
            manifest.dynamic,
        );
        if self.digests != expected
            || self.rules.peers.len() != manifest.rules.peers.len()
            || self
                .rules
                .peers
                .iter()
                .zip(&manifest.rules.peers)
                .any(|(a, b)| a.vehicle != b.vehicle)
        {
            return Err("Driver or course changed since desktop preparation".into());
        }
        manifest.validate_presentation(&self.track, &self.rules, layout)
    }
}

impl crate::Race {
    pub fn frozen_grid(&self) -> Result<GridBinding, String> {
        self.bind_grid_rules(MatchRules::solo(self))
    }

    pub(super) fn bind_grid_rules(&self, rules: MatchRules) -> Result<GridBinding, String> {
        let ([track, _, _], _) = self.selection();
        Ok(GridBinding {
            track: track.clone(),
            region: self.legacy().ok().map(|l| l.pack.region),
            rules,
            digests: self.digests()?,
        })
    }

    pub(super) fn request_digests(&mut self) {
        if let Ok(l) = self.legacy_mut() {
            l.preparation
                .get_or_insert_default()
                .authority
                .get_or_insert_default();
        }
    }

    /// Resolve the same numeric inputs used for room admission before the
    /// renderer consumes any models. The digests exclude the starting pose.
    pub fn gameplay_digests(&mut self) -> Result<([[u8; 32]; 3], bool), String> {
        self.grid_digests(&Default::default())
    }

    pub(crate) fn grid_digests(
        &mut self,
        road: &openkart_race_engine::SharedRoad,
    ) -> Result<([[u8; 32]; 3], bool), String> {
        if self.digests().is_err() {
            self.request_digests();
            self.headless_grid(0, &mut [], true, crate::HeadlessRaceHost::for_grid(road))?;
        }
        self.digests()
    }

    pub(super) fn digests(&self) -> Result<([[u8; 32]; 3], bool), String> {
        Ok(if let Some(c) = self.content() {
            let id = c.identity;
            ([id.collision, id.checkpoints, id.vehicle], false)
        } else {
            self.legacy()?
                .preparation
                .as_ref()
                .and_then(|p| p.authority.as_ref()?.get())
                .copied()
                .ok_or("Missing course digests")?
        })
    }
}
impl PreparedRace {
    pub fn authority(
        &mut self,
        roster: Roster,
        policy: Policy,
        limits: Limits,
    ) -> Result<Authority, String> {
        self.authority_with_peers(roster, policy, limits, std::iter::empty())
    }

    /// Resolve secondary vehicles one at a time so the shared world retains
    /// one course instead of keeping an entire client per seat.
    pub fn authority_with_peers(
        &mut self,
        roster: Roster,
        policy: Policy,
        limits: Limits,
        peers: impl Iterator<Item = Result<PreparedRace, String>>,
    ) -> Result<Authority, String> {
        self.authority_with_peers_detailed(roster, policy, limits, peers)
            .map_err(|e| e.message)
    }

    pub fn authority_with_peers_detailed(
        &mut self,
        roster: Roster,
        policy: Policy,
        limits: Limits,
        peers: impl Iterator<Item = Result<PreparedRace, String>>,
    ) -> Result<Authority, AdmissionError> {
        if limits.loading_steps == 0 {
            return Err("Invalid loading_steps".into());
        }
        if limits.first_finish_steps == Some(0) {
            return Err("Invalid first_finish_steps".into());
        }
        self.0.request_digests();
        // Grid admission consumes peers in starting order. Preserve their resolved
        // cards independently of finish order and of the local camera selection.
        let card = |driver: &PreparedRace| driver.0.legacy().map(|r| r.bonus).unwrap_or_default();
        let mut award_bonuses = vec![card(self)];
        let peers = peers.inspect(|peer| {
            if let Ok(driver) = peer {
                award_bonuses.push(card(driver));
            }
        });
        let world = self.world_with_peers_detailed(roster, policy, None, peers)?;
        // A shared grid loads a single driver template for every seat.
        if award_bonuses.len() == 1 {
            award_bonuses.resize(world.header.roster.entries().len(), award_bonuses[0]);
        }
        let ([collision, checkpoints, vehicle], dynamic) = self.0.digests()?;
        let ([track, _, _], _) = self.0.selection();
        let manifest = Manifest {
            roster: world.header.roster.clone(),
            rules: world.header.rules.clone(),
            dynamic,
            track: track.clone(),
            collision,
            checkpoints,
            vehicle,
            limits,
        };
        Ok(Authority {
            award_bonuses,
            world,
            manifest,
            loaded: [false; 8],
            cursor: Cursor {
                phase: Phase::Preparing,
                dnf: [false; 8],
                next: 0,
                deadline: None,
            },
            frozen: None,
            receipt: None,
            fault: None,
        })
    }
}

// Loading is complete for every active branch. Never rewind a published result.
#[derive(Clone, Copy)]
pub(super) struct Cursor {
    phase: Phase,
    dnf: [bool; 8],
    next: u64,
    deadline: Option<u32>,
}

impl Authority {
    pub fn award_bonuses(&self) -> &[crate::AwardBonus] {
        &self.award_bonuses
    }

    /// Bound local speculative work independently of the server admission
    /// window. The last confirmed step can lag behind real time after loss.
    pub const MAX_FORECAST_STEPS: u32 = 64;

    fn require_active(&self) -> Result<(), String> {
        match self.phase() {
            Phase::Countdown { .. } | Phase::Racing => Ok(()),
            _ => Err("Checkpoint requires an active race".into()),
        }
    }

    pub fn checkpoint(&self) -> Result<RaceCheckpoint, String> {
        self.require_active()?;
        let mut saved = self.world.checkpoint()?;
        saved.authority = Some(self.cursor);
        Ok(saved)
    }

    pub fn restore(&mut self, saved: &RaceCheckpoint) -> Result<(), String> {
        self.require_active()?;
        let cursor = saved.authority.ok_or("Missing authority state")?;
        self.world.restore(saved)?;
        self.cursor = cursor;
        Ok(())
    }

    /// Freeze the agreement before clients begin loading.
    pub fn enable_car_contact(&mut self) -> Result<(), String> {
        if self.cursor.phase != Phase::Preparing {
            return Err("Contact policy already published".into());
        }
        self.world.enable_car_contact()?;
        self.manifest.rules.clone_from(&self.world.header.rules);
        Ok(())
    }
    pub fn enable_items(&mut self, seed: u32, boxes: Vec<[f64; 3]>) -> Result<(), String> {
        self.enable_items_detailed(seed, boxes)
            .map_err(|e| e.message)
    }
    pub fn enable_items_detailed(
        &mut self,
        seed: u32,
        boxes: Vec<[f64; 3]>,
    ) -> Result<(), AdmissionError> {
        if self.phase() != Phase::Preparing {
            return Err("Item policy already published".into());
        }
        self.world.enable_items_detailed(seed, boxes)?;
        self.manifest.rules.clone_from(&self.world.header.rules);
        Ok(())
    }
    pub fn observe(&mut self, id: ParticipantId) -> Result<crate::session::Observation, String> {
        self.world.observe(id)
    }
    pub fn finishers(&self) -> &[GateEvent] {
        self.world.finishers()
    }
    pub fn team_scores(&self) -> Result<Vec<TeamScore>, String> {
        self.world.team_scores()
    }
    pub fn items(&self) -> Option<&items::ItemState> {
        self.world.items()
    }
    pub fn contact_events(&self) -> &[crate::ContactEvent] {
        self.world.contact_events()
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn phase(&self) -> Phase {
        self.cursor.phase
    }
    pub fn steps(&self) -> u32 {
        self.world.steps()
    }
    pub fn diagnostic(&self) -> Option<&str> {
        self.fault.as_deref()
    }
    pub fn events(&self) -> &[GateEvent] {
        self.world.gate_events()
    }
    /// Local-only speculative branch. Preserve the committed grid, queues,
    /// inventory, contact state and clock. No events escape to the host.
    pub fn forecast(
        &mut self,
        commands: &[Vec<StepInput>],
        id: ParticipantId,
    ) -> Result<(Vec<RolloutFrame>, Option<f32>), String> {
        self.require_active()?;
        let index = self
            .manifest
            .roster
            .index(self.manifest.roster.race(), id)?;
        if commands.len() > Self::MAX_FORECAST_STEPS as usize {
            return Err("Forecast exceeds local prediction limit".into());
        }
        let base = self.world.checkpoint()?;
        let active = self.cursor.dnf.map(|d| !d);
        let result = commands
            .iter()
            .map(|inputs| {
                self.world
                    .advance_selected(inputs, false, false, |_| active)?;
                Ok(self.world.grid.frames()[index])
            })
            .collect::<Result<Vec<_>, String>>()
            .and_then(|frames| {
                let route = self.world.observe(id)?.ahead;
                let target = route[1].or(route[0]).or(route[2]).map(|p| p[0]);
                Ok((frames, target))
            });
        self.world.restore(&base)?;
        result
    }
    pub fn physics_time(&self) -> std::time::Duration {
        self.world.physics_time()
    }
    pub fn frames(&self) -> &[RolloutFrame] {
        self.world.grid.frames()
    }

    pub fn team_nitro_pools(&self) -> Option<&[f32; 8]> {
        self.world.team_nitro_pools()
    }
    pub fn is_dnf(&self, id: ParticipantId) -> Result<bool, String> {
        Ok(self.cursor.dnf[self.world.roster().index(self.world.roster().race(), id)?])
    }

    pub fn begin_loading(&mut self, now: u64) -> Result<(), String> {
        if self.cursor.phase != Phase::Preparing || now < self.cursor.next {
            return Err("Cannot start loading".into());
        }
        let deadline = now
            .checked_add(self.manifest.limits.loading_steps.into())
            .ok_or("Loading deadline overflow")?;
        self.loaded.fill(false);
        self.cursor.next = now;
        self.cursor.phase = Phase::Loading { deadline };
        Ok(())
    }

    pub fn loading_timeout(&mut self, now: u64) -> Result<bool, String> {
        let Phase::Loading { deadline } = self.cursor.phase else {
            return Err("Not loading".into());
        };
        if now < self.cursor.next {
            return Err("Stale loading time".into());
        }
        self.cursor.next = now;
        if now >= deadline {
            self.cursor.phase = Phase::Preparing;
            self.loaded.fill(false);
            return Ok(true);
        }
        Ok(false)
    }

    /// The last ready call announces the common absolute GO step. Driving
    /// packets retain M0's local zero-based steps starting on the next tick.
    pub fn loaded(
        &mut self,
        now: u64,
        race: RaceId,
        id: ParticipantId,
        manifest: &Manifest,
    ) -> Result<Option<u64>, String> {
        let index = self.world.roster().index(race, id)?;
        if self.loading_timeout(now)? {
            return Err("Loading timed out".into());
        }
        self.loaded[index] = false;
        self.manifest.validate(manifest)?;
        self.loaded[index] = true;
        if !self.loaded[..self.world.roster().entries().len()]
            .iter()
            .all(|b| *b)
        {
            return Ok(None);
        }
        let first = now.checked_add(1).ok_or("Start step overflow")?;
        let delay = self
            .manifest
            .rules
            .countdown_ms
            .div_ceil(self.manifest.rules.tick_ms);
        let go = first.checked_add(delay.into()).ok_or("GO step overflow")?;
        self.cursor.next = first;
        self.cursor.phase = Phase::Countdown { go };
        Ok(Some(go))
    }

    pub fn advance(&mut self, race: RaceId, now: u64, inputs: &[StepInput]) -> Result<(), String> {
        self.advance_batch(race, now, inputs).map(drop)
    }

    /// Return the effective inputs in grid order after a successful commit.
    /// A missing packet has a decision even when its held mask is zero.
    pub fn advance_batch(
        &mut self,
        race: RaceId,
        now: u64,
        inputs: &[StepInput],
    ) -> Result<Vec<StepInput>, String> {
        self.advance_reconnecting(race, now, inputs, 0)
    }

    /// The host may defer missing-input retirement for reloading drivers.
    /// Grid bits apply only to this step, never to the finish deadline. Even
    /// repeated grants cannot exceed three grace periods without real input.
    pub fn advance_reconnecting(
        &mut self,
        race: RaceId,
        now: u64,
        inputs: &[StepInput],
        reloading: u8,
    ) -> Result<Vec<StepInput>, String> {
        if race != self.world.roster().race() {
            return Err("Wrong race".into());
        }
        if u16::from(reloading) >> self.manifest.roster.entries().len() != 0 {
            return Err("Invalid reconnect grid".into());
        }
        let racing = match self.cursor.phase {
            Phase::Countdown { go } => now >= go,
            Phase::Racing => true,
            _ => return Err("Race is not running".into()),
        };
        if now != self.cursor.next {
            return Err("Wrong authority step".into());
        }
        let next = now.checked_add(1).ok_or("Authority step exhausted")?;
        for input in inputs {
            if self.is_dnf(input.participant)? {
                return Err("Retired participant".into());
            }
        }
        let count = self.manifest.roster.entries().len();
        let mut dnf = self.cursor.dnf;
        let grace = u64::from(self.manifest.limits.grace_steps);
        let reload_limit = u64::from(self.manifest.limits.reconnect_steps());
        let race_ticks = self.steps().saturating_add(1).saturating_sub(
            self.manifest
                .rules
                .countdown_ms
                .div_ceil(self.manifest.rules.tick_ms),
        );
        let finished: [bool; 8] =
            std::array::from_fn(|i| self.frames().get(i).is_some_and(|f| f.finish_ms.is_some()));
        let deadline = self
            .cursor
            .deadline
            .is_some_and(|end| self.steps().saturating_add(1) >= end);
        let result = self.world.advance_selected(
            inputs,
            deadline,
            self.manifest.limits.finish_steps == 0,
            |queue| {
                if racing && u64::from(race_ticks) > grace {
                    for i in 0..count {
                        let limit = if reloading & (1 << i) != 0 {
                            reload_limit
                        } else {
                            grace
                        };
                        if !finished[i] && queue.missing_steps(i) > limit {
                            dnf[i] = true;
                        }
                    }
                }
                dnf.map(|out| !out)
            },
        );
        let batch = result.map_err(|reason| {
            if self.world.failed {
                self.cursor.phase = Phase::Failed;
                self.fault = Some(format!("Race {} step {}: {reason}", race.0, self.steps()));
            }
            reason
        })?;
        self.cursor.next = next;
        self.cursor.dnf = dnf;
        if racing {
            self.cursor.phase = Phase::Racing;
        }
        let steps = self.steps();
        if !self.world.finishers().is_empty() {
            self.cursor
                .deadline
                .get_or_insert(steps.saturating_add(self.manifest.limits.finish_steps));
        }
        // Check after accepting this step's gates. A winner on the last
        // permitted step still opens the full finish window.
        let expired = self
            .cursor
            .deadline
            .or(self.manifest.limits.first_finish_steps)
            .is_some_and(|end| steps >= end);
        if super::classify(self.world.grid.frames(), &mut self.cursor.dnf, expired) {
            let dnf = self
                .manifest
                .roster
                .entries()
                .iter()
                .zip(self.cursor.dnf)
                .filter_map(|(e, out)| out.then_some(e.participant))
                .collect();
            self.frozen = Some(Arc::new(Results {
                manifest: self.manifest.clone(),
                steps,
                finishers: self.world.finishers().to_vec(),
                teams: self.world.team_scores()?,
                dnf,
            }));
            self.cursor.phase = Phase::Settling;
        }
        Ok(batch)
    }

    /// Hand the owning value to storage outside the simulation loop. Failure
    /// leaves the exact same pending value available for retry. No durable WAL.
    pub fn pending(&self) -> Option<Arc<Results>> {
        self.frozen
            .as_ref()
            .filter(|_| self.cursor.phase == Phase::Settling)
            .cloned()
    }
    pub fn acknowledge(&mut self, receipt: Receipt) -> Result<&Receipt, String> {
        if self.frozen.as_ref() != Some(&receipt.0) {
            return Err("Foreign settlement receipt".into());
        }
        self.cursor.phase = Phase::Settled;
        Ok(self.receipt.get_or_insert(receipt))
    }
    pub fn receipt(&self) -> Option<&Receipt> {
        self.receipt.as_ref()
    }

    /// The host assigns a monotonically increasing ID across its rooms.
    /// This single-race input can only rebuild a shared vehicle. For independent
    /// seats, supply the full lineup to [`PreparedRace::authority_with_peers`].
    pub fn rematch(&mut self, prepared: &mut PreparedRace, new_id: RaceId) -> Result<(), String> {
        // Keep the settled world and receipt intact until every rule is installed.
        *self = self.prepare_rematch(prepared, new_id)?;
        Ok(())
    }

    fn prepare_rematch(&self, prepared: &mut PreparedRace, new_id: RaceId) -> Result<Self, String> {
        if self.cursor.phase != Phase::Settled || new_id.0 <= self.manifest.roster.race().0 {
            return Err("Expected settled race and fresh RaceId".into());
        }
        if !self.manifest.rules.peers.is_empty() {
            return Err("Independent vehicles require authority_with_peers for a rematch".into());
        }
        let mut roster = Roster::new(new_id, self.manifest.roster.entries().to_vec())?;
        if let Some(ids) = self.manifest.roster.teams() {
            roster = roster.with_teams(ids.to_vec())?;
        }
        let mut next =
            prepared.authority(roster, self.manifest.rules.policy, self.manifest.limits)?;
        if self.manifest.rules.contact.is_some() {
            next.enable_car_contact()?;
        }
        if let Some(items) = &self.world.item_field {
            next.enable_items(items.seed, items.bank.cubes.clone())?;
        }
        Ok(next)
    }
}

#[cfg(test)]
mod m2_authority;
#[cfg(test)]
mod m4c_tests;

#[cfg(all(test, unix))]
#[test]
fn failed_start_does_not_claim_an_identical_peeked_error() {
    let (_dir, path) = content::fixture();
    let mut race = PreparedRace::load_content(&path, "ring", "box", "pilot", None).unwrap();
    if let crate::RaceSource::Content(row) = &mut race.0.source {
        row.inputs.course.slots[0] = [-4., 0., -48.25];
    }
    let reason = race.session().err().unwrap();
    assert!(reason.contains("Unsupported grid corner"));
    let mut peers = std::iter::once(Err(reason.clone()));
    let error = race
        .world_with_peers_detailed(m1_world::roster(2), m1_world::POLICY, None, &mut peers)
        .err()
        .unwrap();
    assert!(peers.next().is_none());
    assert_eq!(error.message, reason);
    assert_eq!(error.selection, None);
    assert_eq!(error.kind, AdmissionKind::Other);
}

#[cfg(all(test, unix))]
#[test]
fn consumed_peer_uses_selection_order_across_the_omitted_focus() {
    let (_dir, path) = content::fixture();
    let first = PreparedRace::load_content(&path, "ring", "box", "pilot", None).unwrap();
    let track = first.0.ids[0].clone();
    let grid = GridAssembly {
        slots: vec![1, 4, 7],
        focus: 1,
    };
    let peers = [Ok(first), Err("bad peer".into())].into_iter();
    let error = grid
        .resolve_peers_detailed(&track, peers, ("invalid", "incomplete"), |slot, _| {
            assert_eq!(slot, 1);
            Ok(())
        })
        .err()
        .unwrap();
    assert_eq!(error.selection, Some(2));
    assert_eq!(error.kind, AdmissionKind::PeerLoad);
    assert_eq!(error.message, "bad peer");
}
