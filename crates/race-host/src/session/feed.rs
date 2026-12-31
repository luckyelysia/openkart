//! A producer supplies committed race frames to the normal desktop presentation.
//! The renderer never advances the field a second time or invents a result.
use super::{Action, FieldStatus};
use crate::{FrameObservation, Race, RolloutFrame};
use openkart_race_hud::orchestrator::RaceResults;
use std::time::{Duration, Instant};

/// Frames stay in starting order. A receipt lists the final rank at each
/// slot, with None for a driver who did not finish.
#[cfg_attr(test, derive(Clone))]
pub struct FieldUpdate {
    pub step: u32,
    pub frames: Vec<RolloutFrame>,
    pub receipt: Option<Vec<Option<u8>>>,
    pub status: FieldStatus,
}

/// Select a listener in grid order. None keeps the mounted listener,
/// while usize::MAX represents a camera following no car.
pub(crate) trait FocusSelection {
    fn sample(self, update: &FieldUpdate) -> Option<usize>;
}

/// Attach identities while frames are still in the admitted starting order.
pub(crate) fn bind_vehicle_ids(frames: &mut [RolloutFrame], roster: &crate::host::inputs::Roster) {
    debug_assert_eq!(frames.len(), roster.entries().len());
    for (frame, entry) in frames.iter_mut().zip(roster.entries()) {
        frame.grid_vehicle_id = Some(entry.vehicle.0);
    }
}

pub trait RaceFeed: Send + Sync {
    /// Required even for clients without item play. Resolve media before
    /// start, then expose the admitted manifest before the first frame.
    fn bind_grid(&mut self, _grid: &crate::authority::GridBinding) -> Result<(), String> {
        Ok(())
    }
    /// Names in starting order, available before graphics loading.
    fn nicknames(&self) -> &[String] {
        &[]
    }
    /// Count only ready drivers, never spectators.
    fn lobby_ready(&self) -> Option<(u8, u8)> {
        None
    }
    /// Host loading budget, if the room has published its deadline.
    fn lobby_remaining(&self) -> Option<Duration> {
        None
    }
    fn item_teams(&self) -> bool;
    fn item_boxes(&self) -> Option<&[[f64; 3]]>;
    fn manifest(&self) -> Option<&crate::authority::Manifest>;
    /// Start preparing a returning driver during graphics loading.
    /// The first poll signals that the display can handle live input.
    fn reconnecting(&self) -> bool {
        false
    }
    /// Optional local file for this server and viewing seat, stable across
    /// ticket rotation. Never derive it from a remote frame.
    fn driver_action_file(&self) -> Option<&std::path::Path> {
        None
    }
    fn start(&mut self) -> Result<(), String>;
    fn drive(&mut self, action: Action) -> Result<(), String>;
    fn reset(&mut self) -> Result<(), String>;
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String>;
}

// One subscription follows one admitted race. Reconnecting the transport
// or replacing the display bank must not re-arm its opening sound.
#[derive(Default)]
pub(crate) struct OpeningCue {
    consumed: bool,
}

impl OpeningCue {
    pub(crate) fn observe(
        &mut self,
        items: &mut crate::item_media::ItemMedia,
        obs: &FrameObservation,
    ) {
        if !self.consumed && items.opening_elapsed(obs).is_some() {
            self.consumed = true;
            if obs.countdown_step == 2 {
                items.cues.push("opening-slot".into());
            }
        }
    }
}

pub(crate) struct PeerVisual {
    pub assets: crate::VisualAssets,
    pub display: crate::host::bootstrap::PeerKart,
    pub pet: Option<crate::host::race_equipment::RacePetModel>,
    pub flying: Option<crate::host::race_equipment::RacePetModel>,
    pub kart: Option<u16>,
}

pub(crate) struct Subscription {
    pub peers: Vec<PeerVisual>,
    pub opening_cue: OpeningCue,
    source: Box<dyn RaceFeed>,
    grid: crate::authority::GridBinding,
    admitted: Option<crate::authority::Manifest>,
    pub item_teams: bool,
    pub boxes: Option<Vec<[f64; 3]>>,
    pub items: Option<crate::item_media::ItemMedia>,
    pub count: usize,
    pub slot: Option<usize>,
    held: Action,
    started: Option<Instant>,
    last: Option<u32>,
    pub drifting: bool,
    pub status: FieldStatus,
}

impl Race {
    /// A spectator keeps the first car as the primary sample and never submits input.
    pub fn follow_field(
        &mut self,
        count: usize,
        slot: Option<usize>,
        source: impl RaceFeed + 'static,
    ) -> Result<(), String> {
        self.follow_field_with_peers(count, slot, source, std::iter::empty())
    }

    /// Peer models follow the same order as projected frames (focus omitted).
    pub fn follow_field_with_peers(
        &mut self,
        count: usize,
        slot: Option<usize>,
        mut source: impl RaceFeed + 'static,
        peers: impl Iterator<Item = Result<crate::PreparedRace, String>>,
    ) -> Result<(), String> {
        let item_race = source.item_boxes().is_some();
        if item_race && self.loadout.kart_item_id.is_none() {
            return Err("Missing kart item identity and item media".into());
        }
        if !(1..=8).contains(&count)
            || slot.is_some_and(|i| i >= count)
            || self.feed.is_some()
            || self.story.is_some()
            || self.ghost_playback.is_some()
            || !self.local_drivers.is_empty()
            || self.recording_allowed
            || self.export_path.is_some()
        {
            return Err(
                "Expected a fresh field with valid seats and local records disabled".into(),
            );
        }
        let assembly = crate::authority::GridAssembly::display(count, slot);
        let mut visuals = Vec::new();
        let mut selections = Vec::new();
        let mut rigid = Vec::new();
        let road = openkart_race_engine::SharedRoad::default();
        let footprints = assembly.resolve_peers(
            &self.ids[0],
            peers,
            ("Invalid display peer", "Incomplete display grid"),
            |_, race| {
                race.grid_digests(&road)?;
                selections.push(race.frozen_grid()?);
                if let crate::RaceSource::Content(c) = &mut race.source {
                    let data = c.scene.take().ok_or("Missing peer scene")?;
                    data.check_generation(&c.inputs)
                        .map_err(|e| e.to_string())?;
                    rigid.push(data);
                    return Ok(());
                }
                let mut assets = race
                    .legacy_mut()?
                    .visuals
                    .take()
                    .ok_or("Missing peer models")?;
                // Keep only one copy of the course graph for device recreation.
                if let Some(focus) = self.legacy()?.visuals.as_ref() {
                    assets.track.graph = focus.track.graph.clone();
                }
                let display = crate::host::bootstrap::peer_kart(race)?;
                let (pet, flying) =
                    crate::host::bootstrap::race_pet_models(race.equipment.as_ref());
                visuals.push(PeerVisual {
                    display,
                    assets,
                    pet,
                    flying,
                    kart: race.loadout.kart_item_id,
                });
                Ok(())
            },
        )?;
        let models = if self.content().is_some() {
            rigid.len()
        } else {
            visuals.len()
        };
        if models != selections.len() {
            return Err("Incomplete display grid".into());
        }
        self.grid_digests(&road)?;
        let grid = assembly.bind_display(self.frozen_grid()?, selections)?;
        if item_race && visuals.iter().any(|peer| peer.kart.is_none()) {
            return Err("missing peer kart identity".into());
        }
        // Shared vehicles have no peer rows, but still occupy every grid slot.
        // Independent vehicles must be checked in starting order, not focus order.
        let positions = if let Some(c) = self.content() {
            if footprints.is_empty() {
                c.inputs
                    .course
                    .grid(&c.inputs.vehicle, assembly.slots())
                    .map_err(|e| e.to_string())?;
                None
            } else {
                Some(assembly.positions(c, &footprints)?)
            }
        } else {
            None
        };
        source.bind_grid(&grid)?;
        if let crate::RaceSource::Content(c) = &mut self.source {
            c.projected_grid = positions;
            c.peers = rigid;
        }
        self.refresh_best = false;
        self.origin.input_source = if slot.is_some() {
            "network"
        } else {
            "spectator"
        };
        self.feed = Some(Subscription {
            peers: visuals,
            opening_cue: OpeningCue::default(),
            grid,
            admitted: None,
            item_teams: source.item_teams(),
            boxes: source.item_boxes().map(<[_]>::to_vec),
            items: None,
            source: Box::new(source),
            count,
            slot,
            held: Action::default(),
            started: None,
            last: None,
            drifting: false,
            status: FieldStatus::default(),
        });
        Ok(())
    }

    pub(crate) fn driver_names(&self) -> Result<Vec<String>, String> {
        let names = self.feed.as_ref().map_or(&[][..], |f| f.source.nicknames());
        let local = self
            .competition
            .record_metadata()
            .map(|m| m.player_name.as_str());
        (0..=self.other_drivers())
            .map(|slot| {
                if self.feed.is_none() && slot == 0 {
                    crate::rider_nickname(local.unwrap_or_default()).map(str::to_owned)
                } else {
                    crate::room_nickname(slot, names.get(slot).map_or("", String::as_str))
                }
            })
            .collect()
    }

    pub(crate) fn other_drivers(&self) -> usize {
        self.feed
            .as_ref()
            .map_or(self.local_drivers.len(), |s| s.count - 1)
    }
}

impl Subscription {
    /// Admitted team IDs in starting grid order, independent of camera focus.
    pub(crate) fn teams(&self) -> Option<&[u8]> {
        self.admitted.as_ref()?.roster.teams()
    }

    pub(crate) fn waiting(&self) -> bool {
        self.last.is_none()
    }

    pub(crate) fn lobby_ready(&self) -> Option<(u8, u8)> {
        self.source.lobby_ready()
    }

    pub(crate) fn waiting_seconds(&self) -> Option<u32> {
        if !self.waiting() {
            return None;
        }
        waiting_seconds(self.started?.elapsed(), self.source.lobby_remaining()?)
    }

    pub fn resume_during_mount(&mut self) -> Result<(), String> {
        if self.slot.is_some() && self.source.reconnecting() {
            self.start()?;
        }
        Ok(())
    }

    pub fn start(&mut self) -> Result<(), String> {
        if self.started.is_none() {
            self.source.start()?;
            self.started = Some(Instant::now());
        }
        Ok(())
    }

    pub fn release(&mut self) -> Result<(), String> {
        if self.held != Action::default() {
            self.held = Action::default();
            self.source.drive(self.held)?;
        }
        Ok(())
    }

    fn submit_controls(&mut self, input: &mut super::live::DrivingInput) -> Result<(), String> {
        for edge in input.take_edges_through(f64::INFINITY) {
            if self.slot.is_some() {
                self.held.apply_edge(edge.action, edge.down);
                self.source.drive(self.held)?;
            }
        }
        Ok(())
    }

    pub fn request_reset(&mut self, input: &mut super::live::DrivingInput) -> Result<bool, String> {
        if self.slot.is_none() || self.started.is_none() {
            return Ok(false);
        }
        // Keep earlier key transitions ahead of this request, even when
        // the next display frame has not been drawn yet.
        self.submit_controls(input)?;
        self.source.reset()?;
        Ok(true)
    }

    pub fn poll(
        &mut self,
        input: &mut super::live::DrivingInput,
        observer: impl FocusSelection,
    ) -> Result<Option<FieldUpdate>, String> {
        self.submit_controls(input)?;
        let Some(mut update) = self.source.poll()? else {
            return Ok(None);
        };
        let focus = self.slot.unwrap_or(0);
        if update.frames.len() != self.count || self.last.is_some_and(|last| update.step < last) {
            return Err("Invalid roster or stale race update".into());
        }
        let manifest = self
            .source
            .manifest()
            .ok_or("Missing admitted race manifest")?;
        if let Some(first) = &self.admitted {
            first.validate(manifest)?;
        } else {
            // Check the actual media after resolving course markers. Comparing
            // requested box counts would miss moves and reorderings.
            let layout = self
                .items
                .as_ref()
                .map(|media| crate::items::layout_digest(media.cubes.iter().map(|cube| cube.pos)));
            self.grid.validate_display(manifest, layout)?;
        }
        let team = manifest
            .roster
            .teams()
            .and_then(|ids| ids.get(focus))
            .copied();
        if manifest.roster.entries().len() != self.count
            || self.item_teams != manifest.rules.teams.is_some()
            || update.status.team != team
            || self.boxes.is_some() != manifest.rules.items.is_some()
            || update.status.item_view.is_some() != manifest.rules.items.is_some()
            || (update.status.item.is_some() && manifest.rules.items.is_none())
        {
            return Err("Presentation disagrees with admitted teams or items".into());
        }
        if let Some(ranks) = &update.receipt {
            validate_receipt(ranks, &update.frames)?;
        }
        // Keep status in grid order alongside the receipt as the camera moves
        // its driver to the front of the projected vehicle frames below.
        if update.status.dnf[self.count..]
            .iter()
            .any(|&retired| retired)
            || update
                .frames
                .iter()
                .zip(update.status.dnf)
                .any(|(frame, retired)| retired && frame.finish_ms.is_some())
        {
            return Err("Invalid field retirement status".into());
        }
        if let Some(view) = &update.status.item_view {
            let bank = self.items.as_ref().ok_or("Missing field item media")?;
            // A phase can emit several sounds per request. Allow a full
            // 32-bit count per committed step, independent of how many
            // events the history retains. Never latch a poisoned serial.
            let cue_limit = u64::from(update.step) * u64::from(u32::MAX);
            if !view.validate(self.count, update.step, bank.cubes.len())
                || view
                    .cues
                    .iter()
                    .any(|c| !(1..=cue_limit).contains(&c.serial))
                || view
                    .cues
                    .windows(2)
                    .any(|pair| pair[0].serial >= pair[1].serial)
            {
                return Err("Invalid field item presentation".into());
            }
            for (i, frame) in update.frames.iter_mut().enumerate() {
                frame.slot_count = u32::from(view.capacity[i].max(1));
                (frame.slots, frame.slot_disabled) = view.slots[i];
            }
        }
        if update.receipt.is_some() {
            update.frames[focus].phase = 4;
        }
        bind_vehicle_ids(&mut update.frames, &manifest.roster);
        // Validate the entire field after applying display overrides, before
        // admitting the manifest or advancing the camera and sound cursors.
        if !update.frames.iter().all(RolloutFrame::valid_projection) {
            return Err("Invalid projected driver frame".into());
        }

        self.admitted.get_or_insert_with(|| manifest.clone());
        if let (Some(seat), Some(bank)) = (observer.sample(&update), &mut self.items) {
            bank.focus = seat;
        }
        let first = self.last.is_none();
        self.last = Some(update.step);
        self.status = std::mem::take(&mut update.status);
        if let (Some(bank), Some(view)) = (&mut self.items, self.status.item_view.take()) {
            for (i, f) in update.frames.iter().enumerate() {
                bank.poses[i] = crate::item_media::kart_pose(f.position, f.right, f.forward, f.up);
                bank.positions[i] = f.position;
            }
            // A rebuilt media bank can outlive the first admitted baseline.
            bank.set_water_teams(manifest.roster.teams());
            bank.spectator = self.slot.is_none();
            bank.accept_room_view(
                view,
                manifest.roster.race(),
                first,
                self.source.driver_action_file(),
            );
            // The first mounted actor has no participant visibility binding.
            // Apply concealment to its display pose even when watching another car.
            if bank.spectator && bank.hides_vehicle(focus) {
                if let Some(rider) = &mut update.frames[focus].rider {
                    rider.visible = false;
                }
            }
        }
        // Keep the mounted primary actor first. Spectator camera selection
        // does not change this roster or the server's seat numbering.
        update.frames[..=focus].rotate_right(1);
        self.drifting = update.frames[0].drifting;
        Ok(Some(update))
    }
}

// The local delay gates the message, not the deadline. A late join must
// not grant the room another full loading window.
fn waiting_seconds(waited: Duration, remaining: Duration) -> Option<u32> {
    (waited.as_millis() > 9_000).then(|| remaining.as_millis().div_ceil(1000) as u32)
}

fn validate_receipt(ranks: &[Option<u8>], frames: &[RolloutFrame]) -> Result<(), String> {
    let mut ordered: Vec<_> = ranks.iter().flatten().copied().collect();
    ordered.sort_unstable();
    if ranks.len() != frames.len()
        || !ordered.iter().copied().eq(1..=ordered.len() as u8)
        || ranks
            .iter()
            .zip(frames)
            .any(|(rank, f)| rank.is_some() != f.finish_ms.is_some())
    {
        return Err("Invalid field receipt".into());
    }
    Ok(())
}

impl FrameObservation {
    pub(crate) fn project(&mut self, frame: &RolloutFrame, step: u32, settled: bool) {
        self.time_ms = frame.time_ms;
        self.elapsed_ms = frame.elapsed_ms;
        self.phase = frame.phase;
        self.countdown_step = frame.countdown_step;
        self.countdown_start_ms = frame.countdown_start_ms;
        self.countdown_seconds =
            crate::host::session::countdown_seconds(frame.phase, frame.countdown_step);
        self.position = frame.position;
        self.velocity = frame.velocity;
        self.forward = frame.forward;
        self.right = frame.right;
        self.up = frame.up;
        self.section = frame.section;
        self.local_distance = frame.local_distance;
        self.completed_distance = frame.completed_distance;
        self.best_lap_ms = frame.best_lap_ms;
        self.slot_count = frame.slot_count.clamp(1, 3);
        self.slot_disabled = frame.slot_disabled;
        self.slot_window_start_ms = frame.slot_window_start_ms;
        self.lap = frame.lap;
        self.continuous_distance = frame.continuous_distance;
        self.speed_kmh = frame.speed_kmh;
        self.gauge_ratio = frame.gauge_ratio;
        self.slots = frame.slots;
        self.booster_state = frame.booster_state;
        self.item_booster_ready = frame.item_booster_ready;
        self.small_boost_ready = Some(frame.small_boost_ready);
        self.wheel_contact = frame.wheel_contact;
        self.reset_kart_action = frame.reset_kart_action;
        self.dashboard.frame_tick_ms = frame.time_ms as u32;
        self.dashboard.wall_clock_ms = self.dashboard.frame_tick_ms;
        if let Some(motion) = &frame.motion {
            motion.project_gauges(&mut self.dashboard);
        }
        self.dashboard.display_speed = frame.speed_kmh;
        self.dashboard.state_code = frame.booster_state;
        self.dashboard.main_ratio = frame.gauge_ratio;
        self.dashboard.draft_on = frame.draft.hud_active;
        let team = frame.team_nitro.unwrap_or_default();
        self.dashboard.team_booster = frame.team_nitro.is_some();
        self.dashboard.team_ratio = team.ratio;
        self.dashboard.team_settled_at_ms = team.settled_at_ms;
        self.wrong_way_since = frame
            .wrong_way
            .then(|| self.wrong_way_since.unwrap_or(frame.time_ms));
        self.finished = frame.finish_ms.is_some();
        self.results_complete = settled;
        self.results = frame.finish_ms.map(|finish_ms| RaceResults {
            finish_ms,
            whole_race_best_ms: finish_ms,
        });
        // Projected cars have no personal-best target. The room supplies
        // the outcome only when it commits the entire field.
        self.finish_outcome = None;
        self.revision.simulation = step;
        self.revision.presentation = step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::{
        authority::Manifest,
        session::live::DrivingInput,
        world_session::content::{mixed_fixture, mixed_grid},
        PreparedRace,
    };

    #[cfg(unix)]
    fn replay(manifest: Manifest, samples: Vec<FieldUpdate>) -> impl RaceFeed {
        struct Samples(Manifest, std::vec::IntoIter<FieldUpdate>);
        impl RaceFeed for Samples {
            fn item_teams(&self) -> bool {
                true
            }
            fn item_boxes(&self) -> Option<&[[f64; 3]]> {
                self.0.rules.items.as_ref().map(|_| &[][..])
            }
            fn manifest(&self) -> Option<&Manifest> {
                Some(&self.0)
            }
            fn start(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn drive(&mut self, _: Action) -> Result<(), String> {
                unreachable!()
            }
            fn reset(&mut self) -> Result<(), String> {
                unreachable!()
            }
            fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
                Ok(self.1.next())
            }
        }
        Samples(manifest, samples.into_iter())
    }

    #[cfg(unix)]
    fn check_rejected_updates(slot: Option<usize>) -> Result<(), String> {
        use openkart_rules::race_items::{ItemState, PhaseEvent};

        #[derive(Default)]
        struct Camera(Vec<usize>);
        impl FocusSelection for &mut Camera {
            fn sample(self, update: &FieldUpdate) -> Option<usize> {
                let seat = update.status.item_view.as_ref().unwrap().cues[0].owner;
                self.0.push(seat);
                Some(seat)
            }
        }

        let focus = slot.unwrap_or(0);
        let (_dir, path) = mixed_fixture();
        let grid = mixed_grid(&path)?;
        let mut manifest = grid.manifest().clone();
        manifest.rules.items = Some(crate::match_rules::ItemRules {
            revision: crate::match_rules::ITEM_REVISION,
            seed: 42,
            layout: crate::items::layout_digest(std::iter::empty()),
            digest: [0; 32],
        });
        let sample = |step: u32, seat, serials: &[u64]| {
            let mut view = ItemState::new(2, 0, 42).presentation();
            view.now = (step - 1) * crate::TICK_MS;
            view.cues = serials
                .iter()
                .map(|&serial| PhaseEvent {
                    serial,
                    time: view.now,
                    owner: seat,
                    target: seat,
                    item: None,
                    phase: "eaten".into(),
                    cast: None,
                    cloud_ms: None,
                    anchor: None,
                })
                .collect();
            let mut frames = grid.frames().to_vec();
            frames[0].position[0] = step.into();
            frames[focus].drifting = step == 1;
            FieldUpdate {
                step,
                frames,
                receipt: None,
                status: FieldStatus {
                    team: Some(focus as u8 + 1),
                    item_view: Some(view),
                    perfect: Some(step == 1),
                    ..Default::default()
                },
            }
        };
        let mut illegal = sample(2, 0, &[2]);
        illegal.status.item_view.as_mut().unwrap().slots[0].0[0] = 256.;
        let mut opening = sample(1, 1, &[1]);
        opening.frames[1].right = [0.; 3];
        let mut phase = sample(3, 0, &[3]);
        phase.frames[1].phase = 6;
        let mut finish = sample(3, 0, &[3]);
        finish.frames[1].finish_ms = Some(-1.);
        // The receipt overrides only the primary phase. The room view
        // supplies the final item slots for every driver.
        let mut corrected = sample(3, 0, &[3]);
        corrected.receipt = Some(vec![None, None]);
        corrected.frames[focus].phase = 6;
        corrected.frames[1].slot_count = 4;
        corrected.frames[1].slots[0] = f64::NAN;
        let mut peer = corrected.clone();
        peer.frames[1 - focus].phase = 6;
        let samples = vec![
            opening,
            sample(1, 1, &[0]),
            sample(1, 1, &[1]),
            sample(2, 0, &[2, 2]),
            sample(2, 0, &[3, 2]),
            sample(2, 0, &[u64::MAX]),
            illegal,
            phase,
            finish,
            peer,
            sample(1, 1, &[1]),
            sample(2, 0, &[2]),
            sample(2, 0, &[2]),
            corrected.clone(),
            corrected,
        ];
        let karts = ["box", "sprint"];
        let driver = |kart| PreparedRace::load_static_driver(&path, "ring", kart, "pilot", true);
        let mut race = driver(karts[focus])?.0;
        race.loadout.kart_item_id = Some(1);
        race.follow_field_with_peers(
            2,
            slot,
            replay(manifest, samples),
            std::iter::once(driver(karts[1 - focus])),
        )?;
        let sub = race.feed.as_mut().unwrap();
        let mut bank = crate::item_media::ItemMedia::default();
        bank.positions.resize(2, [0.; 3]);
        bank.poses.resize(2, [0.; 16]);
        sub.items = Some(bank);
        sub.start()?;
        let mut input = DrivingInput::new(Default::default());
        let mut camera = Camera::default();
        let item = "Invalid field item presentation";
        let frame = "Invalid projected driver frame";
        for invalid in [frame, item] {
            assert_eq!(sub.poll(&mut input, &mut camera).err().unwrap(), invalid);
            assert!(sub.waiting() && sub.admitted.is_none() && camera.0.is_empty());
            assert_eq!(sub.status, FieldStatus::default());
            assert!(!sub.drifting);
            let bank = sub.items.as_ref().unwrap();
            assert_eq!(bank.focus, 0);
            assert!(bank.cues.is_empty() && bank.view.cues.is_empty());
        }

        assert_eq!(sub.poll(&mut input, &mut camera)?.unwrap().step, 1);
        let admitted = sub.admitted.clone().unwrap();
        let status = sub.status.clone();
        let bank = sub.items.as_mut().unwrap();
        assert_eq!(std::mem::take(&mut bank.cues), ["eaten"]);
        let view = bank.view.clone();
        for invalid in [item, item, item, item, frame, frame, frame] {
            assert_eq!(sub.poll(&mut input, &mut camera).err().unwrap(), invalid);
            assert_eq!(camera.0, [1]);
            assert_eq!(sub.admitted.as_ref(), Some(&admitted));
            assert_eq!(sub.last, Some(1));
            assert_eq!(sub.status, status);
            assert!(sub.drifting);
            let bank = sub.items.as_ref().unwrap();
            assert_eq!(bank.focus, 1);
            assert_eq!(bank.positions[0][0], 1.);
            assert_eq!(bank.view, view);
            assert!(bank.cues.is_empty());
        }
        // Neither rewind the sound cursor nor skip step 2 after rejecting 3.
        for (step, audible) in [(1, false), (2, true), (2, false), (3, true), (3, false)] {
            let update = sub.poll(&mut input, &mut camera)?.unwrap();
            assert_eq!(update.step, step);
            if step == 3 {
                assert_eq!(update.frames[0].phase, 4);
                assert!(update.frames.iter().all(RolloutFrame::valid_projection));
            }
            let bank = sub.items.as_mut().unwrap();
            assert_eq!(bank.focus, usize::from(step == 1));
            assert_eq!(bank.view.cues[0].serial, u64::from(step));
            let expected = if audible { vec!["eaten"] } else { vec![] };
            assert_eq!(std::mem::take(&mut bank.cues), expected);
        }
        assert_eq!(camera.0, [1, 1, 0, 0, 0, 0]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejected_items_preserve_focus_and_sound_for_same_step_correction() -> Result<(), String> {
        check_rejected_updates(None)
    }

    #[cfg(unix)]
    #[test]
    fn rejected_driver_frames_preserve_subscription_and_sound() -> Result<(), String> {
        check_rejected_updates(Some(1))
    }

    #[cfg(unix)]
    #[test]
    fn mixed_feed_preserves_vehicle_ids_and_rejects_older_steps() -> Result<(), String> {
        let (_dir, path) = mixed_fixture();
        let grid = mixed_grid(&path)?;
        let driver = |kart| PreparedRace::load_static_driver(&path, "ring", kart, "pilot", true);
        for (seat, kart, peer) in [(Some(1), "sprint", "box"), (None, "box", "sprint")] {
            let focus = seat.unwrap_or(0);
            let update = FieldUpdate {
                step: grid.steps(),
                frames: grid.frames().to_vec(),
                receipt: None,
                status: FieldStatus {
                    team: Some(focus as u8 + 1),
                    ..Default::default()
                },
            };
            let mut stale = update.clone();
            stale.step -= 1;
            let mut illegal = update.clone();
            illegal.status.item = Some(crate::items::Item::Banana);
            // Without an item view the original slot values reach projection.
            let mut bad_slots = update.clone();
            bad_slots.frames[1].slots[0] = f64::NAN;
            let samples = vec![illegal, bad_slots, update.clone(), stale, update];
            let mut race = driver(kart)?.0;
            race.follow_field_with_peers(
                2,
                seat,
                replay(grid.manifest().clone(), samples),
                std::iter::once(driver(peer)),
            )?;
            let sub = race.feed.as_mut().unwrap();
            let mut input = DrivingInput::new(Default::default());
            sub.start()?;
            for invalid in [
                "Presentation disagrees with admitted teams or items",
                "Invalid projected driver frame",
            ] {
                assert_eq!(sub.poll(&mut input, None).err().unwrap(), invalid);
                assert!(sub.waiting() && sub.admitted.is_none());
                assert_eq!(sub.status, FieldStatus::default());
            }
            for attempt in 0..3 {
                let result = sub.poll(&mut input, None);
                if attempt == 1 {
                    assert_eq!(result.err().unwrap(), "Invalid roster or stale race update");
                    continue;
                }
                let frames = result?.unwrap().frames;
                for (frame, index) in frames.iter().zip([focus, 1 - focus]) {
                    let entry = grid.manifest().roster.entries()[index];
                    assert_eq!(frame.grid_vehicle_id, Some(entry.vehicle.0));
                    assert_eq!(frame.position, grid.frames()[index].position);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn waiting_countdown_only_appears_after_nine_seconds_and_uses_the_host_budget() {
        let left = Duration::from_millis(2_001);
        for ms in [8_999, 9_000] {
            assert_eq!(waiting_seconds(Duration::from_millis(ms), left), None);
        }
        let waited = Duration::from_millis(9_001);
        for (ms, second) in [(2_001, 3), (2_000, 2), (1, 1), (0, 0)] {
            assert_eq!(
                waiting_seconds(waited, Duration::from_millis(ms)),
                Some(second)
            );
        }
    }

    #[test]
    fn content_projection_replaces_mini_boost_feedback_even_at_the_same_step() {
        let mut obs = FrameObservation::default();
        // A local forecast can change between two authoritative steps.
        for (ready, booster_state) in [(true, 0), (false, 2), (true, 0), (false, 0)] {
            let frame = RolloutFrame {
                small_boost_ready: ready,
                booster_state,
                ..Default::default()
            };
            obs.project(&frame, 310, false);
            assert_eq!(obs.small_boost_ready, Some(ready));
            assert_eq!(obs.booster_state, booster_state);
        }
    }

    #[test]
    fn draft_hud_reads_the_display_flag_and_clears_a_corrected_forecast() {
        let mut obs = FrameObservation::default();
        for (scale, charging, hud_active) in [
            (1.15, true, false),
            (1.15, false, true),
            (1., false, true),
            (1., false, false),
        ] {
            let frame = RolloutFrame {
                draft: crate::DraftOutput {
                    scale,
                    charging,
                    hud_active,
                },
                ..Default::default()
            };
            obs.project(&frame, 371, false);
            assert_eq!(obs.dashboard.draft_on, hud_active);
        }
    }

    #[test]
    fn a_receipt_covers_each_slot_once_and_preserves_dnf() {
        let winner = RolloutFrame {
            finish_ms: Some(120.),
            ..Default::default()
        };
        let frames = [RolloutFrame::default(), winner];
        assert!(validate_receipt(&[None, Some(1)], &frames).is_ok());
        assert!(validate_receipt(&[None, Some(2)], &frames).is_err());
        assert!(validate_receipt(&[Some(1), Some(1)], &[winner, winner]).is_err());
        assert!(validate_receipt(&[None, None], &frames).is_err());
        assert!(validate_receipt(&[None], &frames[..1]).is_ok());
    }
}
