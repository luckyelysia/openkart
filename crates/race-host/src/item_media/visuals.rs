//! Bind all three authored model columns. An emitter, a projectile and its
//! recipient can be visible concurrently and have different transforms.
use super::*;
#[cfg(any(feature = "desktop", test))]
use openkart_rules::item_presentation::Mat4;
use openkart_rules::race_items::{DriverAction, DriverRequest};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attach {
    Owner,
    Target,
    Ground,
    Projectile,
    Screen,
    Beam,
    Lucci,
}
#[derive(Clone)]
pub(super) struct Visual {
    pub(super) name: String,
    pub(super) phase: &'static str,
    attach: Attach,
    #[cfg(any(feature = "desktop", test))]
    repaint: Option<bool>,
}

fn overlay_candidate(bytes: &[u8]) -> Result<(), ResourceIssue> {
    let graph = openkart_resources::parse_track(bytes).map_err(|_| ResourceIssue::Corrupt)?;
    if graph.object_ids().into_iter().any(|id| {
        graph
            .track_node_view(id)
            .is_some_and(|n| n.class() == "ReCamera")
    }) {
        Ok(())
    } else {
        Err(ResourceIssue::Incompatible("no-camera"))
    }
}

fn select_overlay(
    root: &str,
    paths: Result<Vec<String>, String>,
    mut probe: impl FnMut(&str) -> Result<(), ResourceIssue>,
) -> Option<String> {
    let source = label(root);
    let Ok(mut paths) = paths else {
        ResourceIssue::ReadError.warn(source, "overlay-list", "no-overlay");
        return None;
    };
    paths.retain(|p| p.ends_with(".1s"));
    paths.sort_by_key(|p| !p.ends_with("_1600.1s"));
    if paths.is_empty() {
        ResourceIssue::Missing.warn(source, "overlay-list", "no-overlay");
    }
    fn filename(path: &str) -> &str {
        label(path.rsplit_once('/').map_or(path, |(_, name)| name))
    }
    let mut failures = Vec::new();
    let selected = paths.into_iter().find_map(|path| match probe(&path) {
        Ok(()) => Some(path),
        Err(issue) => {
            failures.push((path, issue));
            None
        }
    });
    let fallback = selected.as_deref().map_or("no-overlay", filename);
    for (path, issue) in failures {
        issue.warn(source, &format!("overlay.{}", filename(&path)), fallback);
    }
    selected
}

fn overlay_path(c: &mut Client<'_>, root: &str) -> Option<String> {
    select_overlay(
        root,
        c.entries_with_prefix(&format!("item/{root}")),
        |path| overlay_candidate(&resource(c.find_exact(path))?.bytes),
    )
}

#[test]
fn overlay_probe_distinguishes_unreadable_corrupt_and_camera_less_candidates() {
    fn scene(stamp: u32) -> Vec<u8> {
        let mut bytes = 0x47aa_u16.to_le_bytes().to_vec();
        bytes.extend(stamp.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        // Empty name and children, node pose, eleven slots and XML.
        bytes.extend([0; 8 + 118 + 12]);
        bytes
    }
    let mut camera = scene(0x0cf20300);
    camera.extend([0; 16]); // Projection, FOV, near and far.
    let model = scene(0x0e07033c);
    assert_eq!(overlay_candidate(&camera), Ok(()));
    assert_eq!(
        overlay_candidate(&model),
        Err(ResourceIssue::Incompatible("no-camera"))
    );
    assert_eq!(overlay_candidate(&[]), Err(ResourceIssue::Corrupt));

    let paths = [
        "first.1s",
        "missing_1600.1s",
        "unreadable_1600.1s",
        "bad_1600.1s",
        "model_1600.1s",
        "screen_1600.1s",
        "last_1600.1s",
    ];
    let mut visited = Vec::new();
    let selected = select_overlay("oil", Ok(paths.map(String::from).to_vec()), |path| {
        visited.push(path.to_owned());
        match path {
            "missing_1600.1s" => resource(Ok(None)),
            "unreadable_1600.1s" => resource(Err("read failure".into())),
            "bad_1600.1s" => overlay_candidate(&[]),
            "model_1600.1s" => overlay_candidate(&model),
            _ => overlay_candidate(&camera),
        }
    });
    assert_eq!(visited, paths[1..6]);
    assert_eq!(selected.as_deref(), Some("screen_1600.1s"));
    // The warning must include the selected filename even when the failed
    // candidate was visited before a usable camera was found.
    assert!(ResourceIssue::Corrupt
        .new_warning("oil", "overlay.bad_1600.1s", "screen_1600.1s")
        .is_none());
    assert_eq!(
        select_overlay("oil", Err("read failure".into()), |_| unreachable!()),
        None
    );
    assert_eq!(
        select_overlay("oil", Ok(Vec::new()), |_| unreachable!()),
        None
    );
}

#[cfg(feature = "desktop")]
impl RaceItems {
    /// The lesson grid already selected its exact item set and cube layout.
    /// Mount the same set without drawing prizes or creating a second game.
    pub(crate) fn lesson_media(
        &self,
        client: &mut Client<'_>,
        track: &str,
    ) -> Result<ItemMedia, String> {
        let mode = if self.media.teams {
            "ItemTeam"
        } else {
            "ItemIndi"
        };
        let tables = ItemTables::load(client, track, mode, None)?;
        let (mut display, _) = Self::from_tables(
            client,
            track,
            self.rules.karts.clone(),
            self.media.teams,
            Purpose::Display,
            tables,
            (self.pool.clone(), Draws::list(&[])),
        )?;
        display.load_items(client, self.rules.defs.keys().cloned().collect())?;
        display.place(self.rules.cubes.clone());
        Ok(display.media)
    }
}

impl ItemMedia {
    // The common coin scene also serves other items with different amounts.
    // P3563 accepts an amount at runtime. Use 10 for local presentation
    // only. The character's lucciUfo value is the chance, not the amount.
    #[cfg(feature = "desktop")]
    pub(crate) fn lucci_amount(&self, key: &str) -> Option<u16> {
        (self.visuals.get(key)?.attach == Attach::Lucci).then_some(10)
    }
    #[cfg(test)]
    pub(super) fn has_screen(&self, name: &str) -> bool {
        self.visuals
            .values()
            .any(|v| v.name == name && v.attach == Attach::Screen)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn texture_alpha(&self, key: &str) -> Option<f32> {
        let visual = self.visuals.get(key)?;
        if visual.name == "cloud" && matches!(visual.phase, "use" | "set" | "disappear") {
            if self.spectator {
                Some(0.5)
            } else {
                self.cloud_alpha
            }
        } else {
            None
        }
    }
    fn add_model(&mut self, name: &str, phase: &'static str, attach: Attach, path: String) {
        let base = if phase == "use" {
            name.to_owned()
        } else {
            format!("{name}-{phase}")
        };
        let mut key = base.clone();
        let mut n = 0;
        while let Some(other) = self.models.get(&key) {
            if other == &path {
                return;
            }
            n += 1;
            key = format!("{base}:{n}");
        }
        self.visuals.insert(
            key.clone(),
            Visual {
                name: name.into(),
                phase,
                attach,
                #[cfg(any(feature = "desktop", test))]
                repaint: None,
            },
        );
        self.models.insert(key, path);
    }
}
pub(super) fn guard_model(c: &mut Client<'_>) -> Option<String> {
    let doc = match resource(c.find_exact("item/shield/item.bml")).and_then(|file| {
        crate::assets::read_pack_document(&file.bytes).map_err(|_| ResourceIssue::Corrupt)
    }) {
        Ok(doc) => doc,
        Err(issue) => {
            issue.warn("shield", "item.bml", "no-shared-guard");
            return None;
        }
    };
    let Some(row) = rows(&doc, "state").find(|r| attr(r, "name") == Some("Shield")) else {
        ResourceIssue::Incompatible("shield-state").warn("shield", "item.bml", "no-shared-guard");
        return None;
    };
    let path = model_path(c, "shield", row, &["item", "firing", "fired"]);
    if path.is_none() {
        ResourceIssue::Missing.warn("shield", "guard-model", "no-shared-guard");
    }
    path
}
impl ItemMedia {
    pub(super) fn bind_models(
        &mut self,
        c: &mut Client<'_>,
        name: &str,
        profile: &Profile<'_>,
        purpose: Purpose,
    ) {
        #[cfg(not(feature = "desktop"))]
        let _ = purpose;
        #[cfg(feature = "desktop")]
        if purpose == Purpose::Display && self.teams && name == "waterBomb" {
            // Only declared team textures bound by the scene can be repainted.
            self.water_textures.extend(
                rows(profile.doc, "repaint")
                    .filter(|row| attr(row, "color").is_none())
                    .filter_map(|row| attr(row, "texture"))
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
            );
        }

        for (ph, row) in profile.stages(name) {
            if profile.root == "timeFlyBomb" && ph == "countdown" {
                continue;
            }
            for col in ["item", "firing", "fired"] {
                let Some(path) = model_path(c, profile.root, row, &[col]) else {
                    continue;
                };
                let a = match (col, ph) {
                    _ if profile.root == "shield" => Attach::Owner,
                    ("item", "bonus") if matches!(name, "ufo" | "areaUfo") => Attach::Lucci,
                    ("firing", "use" | "siren") => Attach::Owner,
                    ("fired", "use") => Attach::Target,
                    ("item", "use") if profile.root == "magnet" => Attach::Beam,
                    ("item", "use") if Item::parse(name).is_some_and(|i| i.ground()) => {
                        Attach::Ground
                    }
                    ("item", "use") => Attach::Projectile,
                    (_, "set" | "active" | "explode" | "disappear") => Attach::Ground,
                    _ => Attach::Target,
                };
                self.add_model(name, ph, a, path);
            }
        }
    }

    pub(super) fn finish_models(
        &mut self,
        c: &mut Client<'_>,
        name: &str,
        root: &str,
        has_small: bool,
        guard: Option<&str>,
    ) {
        // The fly's alert belongs to the rear-view HUD. Only its
        // Use model travels in the world.
        // Screen effects are separate scenes with a private camera.
        // Discover their localised filenames from the pack, and prefer
        // the higher-resolution scene when two versions are present.
        if matches!(
            name,
            "honeyBee"
                | "tigerRocket"
                | "lionMaskRocket"
                | "dinoClawRocket"
                | "deliveryRocket"
                | "pantherRocket"
                | "oil"
        ) {
            if let Some(path) = overlay_path(c, root) {
                self.add_model(name, "hit", Attach::Screen, path.clone());
                if has_small {
                    self.add_model(name, "small", Attach::Screen, path);
                }
            }
        }
        // Some attack rows specify a defense duration but no asset.
        // Use the pack's own shield contact effect on the protected car.
        if let Some(path) = guard {
            for stage in ["guard", "special"] {
                if !self
                    .visuals
                    .values()
                    .any(|v| v.name == name && v.phase == stage)
                {
                    self.add_model(name, stage, Attach::Target, path.to_owned());
                }
            }
        }
        #[cfg(feature = "desktop")]
        if name == "waterBomb" && !self.water_textures.is_empty() {
            self.add_water_variants();
        }
    }

    #[cfg(feature = "desktop")]
    fn add_water_variants(&mut self) {
        // The thrown balloon and the deployed dome follow the caster.
        // A trapped driver's attachment has separate ownership rules.
        for key in ["waterBomb", "waterBomb-set"] {
            let Some(visual) = self.visuals.get_mut(key) else {
                continue;
            };
            visual.repaint = Some(false);
            let mut red = visual.clone();
            red.repaint = Some(true);
            let variant = format!("{key}:red");
            self.models
                .insert(variant.clone(), self.models[key].clone());
            self.visuals.insert(variant, red);
        }
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn red_water(&self, key: &str) -> bool {
        self.visuals
            .get(key)
            .is_some_and(|v| v.repaint == Some(true))
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn set_water_teams(&mut self, teams: Option<&[u8]>) {
        self.repaint_owners = 0;
        if let Some(ids) = teams.filter(|ids| {
            ids.contains(&1) && ids.contains(&2) && ids.iter().all(|id| matches!(id, 1 | 2))
        }) {
            for (i, &id) in ids.iter().enumerate().take(STORY_SEATS) {
                if id == 1 {
                    self.repaint_owners |= 1 << i;
                }
            }
        }
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn take_released(&mut self, slot: usize) -> impl Iterator<Item = u32> + '_ {
        self.released[slot].drain(..)
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn take_balloon(&mut self, slot: usize) -> Option<u32> {
        self.balloon_state[slot].take()
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn instances(&self, key: &str) -> usize {
        match key {
            "target" => self.targets.len(),
            "school-iron" => 1,
            "cube" | "eaten" => self.cubes.len(),
            _ if self
                .visuals
                .get(key)
                .is_some_and(|v| v.attach == Attach::Screen) =>
            {
                1
            }
            _ => self.view.active.len(),
        }
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn placement(
        &self,
        key: &str,
        index: usize,
        now: u32,
    ) -> Option<(Mat4, Option<u32>)> {
        match key {
            "target" => {
                return self.targets[index]
                    .then(|| (place_world_matrix(self.poses[index + 1]), None))
            }
            // The series has a reusable magnetic post after the destructible targets.
            "school-iron" => return Some((place_world_matrix(*self.poses.last()?), None)),
            "cube" => {
                let cube = &self.cubes[index];
                // A one-shot pickup retains its timestamp for the break animation.
                let available =
                    cube.ready == 0 || (!self.story_single_use_cubes && now >= cube.ready);
                return available.then(|| (anchor(cube.pos, now), None));
            }
            "eaten" => {
                let cube = self.cubes.iter().filter(|c| c.ready > now).nth(index)?;
                return Some((
                    place_world_matrix(matrix(cube.pos)),
                    Some(cube.ready.saturating_sub(self.cube_ms)),
                ));
            }
            _ => (),
        }
        let v = self.visuals.get(key)?;
        let row = self
            .view
            .active
            .iter()
            .filter(|row| {
                row.item.name() == v.name
                    && row.phase == v.phase
                    && v.repaint.is_none_or(|red|red==(self.repaint_owners & (1<<row.owner)!=0))
                    && row.at <= now
                    && row.until > now
                    // The one-second coin animation belongs to this cast's
                    // original impact, even on repeated or late snapshots.
                    && (v.attach != Attach::Lucci
                        || (!self.spectator && row.target == self.focus && now - row.at < 1000))
                    && (v.attach != Attach::Screen
                        || (!self.spectator && row.target == self.focus))
            })
            .nth(index)?;
        let target = || row.ground.unwrap_or(self.poses[row.target]);
        let parent = match v.attach {
            Attach::Target | Attach::Screen | Attach::Lucci => target(),
            Attach::Owner => self.poses[row.owner],
            Attach::Projectile => row.flight.unwrap_or(self.poses[row.owner]),
            // An impact anchor belongs to the target, not to a settled trap.
            Attach::Ground
                if row.item.cloud()
                    || row.item.barrier()
                    || matches!(row.phase.as_str(), "use" | "set") =>
            {
                row.ground.unwrap_or_else(|| matrix(row.from))
            }
            Attach::Ground => matrix(row.from),
            Attach::Beam => magnet_pose(self.poses[row.owner], target()),
        };
        Some((place_world_matrix(parent), Some(row.at)))
    }
    pub(crate) fn accept_view(&mut self, view: ItemView, now: u32) {
        for (idx, cube) in self.cubes.iter_mut().enumerate() {
            cube.ready = view.taken.get(idx).copied().unwrap_or_default();
        }
        let listener = if self.spectator {
            audio::Listener::Observer(self.focus)
        } else {
            audio::Listener::Driver(self.focus)
        };
        // A skipped display sample may contain both a throw and a later
        // missile misfire. Preserve their order across the two histories.
        let mut motions = Vec::new();
        if self.explicit_fly_actions {
            for action in &view.driver_actions {
                let last = &mut self.last_action[action.slot];
                if action.serial <= *last {
                    continue;
                }
                *last = action.serial;
                if action.recent(now) {
                    let motion = match action.request {
                        DriverRequest::Throw => 15,
                    };
                    motions.push((action.time, action.slot, motion));
                }
            }
        }
        for (index, c) in view.cues.iter().enumerate() {
            if self.last_sound.is_some_and(|last| last >= c.serial) {
                continue;
            }
            self.last_sound = Some(c.serial);
            if now.saturating_sub(c.time) > SOUND_WINDOW_MS {
                continue;
            }
            // Covered items never fall back to audio, even for an empty
            // action history. Boosters animate through the driving controller.
            if c.phase == "use"
                && c.item.is_some_and(|item| {
                    !item.booster() && !(self.explicit_fly_actions && DriverAction::covers(item))
                })
            {
                // A paired lock produces consecutive launch sounds after a
                // single on-target cue. Keep both sounds below.
                let second = matches!(
                    c.item,
                    Some(Item::Rocket | Item::GoldRocket | Item::FoxTailRocket)
                ) && index > 0
                    && {
                        let prev = &view.cues[index - 1];
                        prev.phase == "use"
                            && prev.item == c.item
                            && prev.owner == c.owner
                            && prev.time == c.time
                    };
                if !second {
                    motions.push((c.time, c.owner, 15));
                }
            } else if c.phase == "misfire" && c.item == Some(Item::Rocket) {
                // A paired release emits misfire followed immediately by
                // ontarget when just one reticle locks. Its use cue wins.
                let partial = view.cues.get(index + 1).is_some_and(|next| {
                    next.phase == "ontarget"
                        && next.owner == c.owner
                        && next.item == c.item
                        && next.time == c.time
                });
                if !partial {
                    // Story drivers throw even without a lock.
                    motions.push((c.time, c.owner, if self.story { 15 } else { 17 }));
                }
            }
            if c.phase == "eaten" {
                if c.owner == self.focus {
                    self.cues.push("eaten".into());
                }
                continue;
            }
            let Some(item) = c.item else { continue };
            // The headband changes the victim's impact sound. Its later
            // visual transition does not play a second sound.
            if item == Item::Ufo && c.phase == "headband" {
                continue;
            }
            let mut phase = c.phase.as_str();
            if item == Item::Ufo && matches!(phase, "hit" | "bonus") {
                if phase == "bonus" {
                    // The reward is independent of the impact variant.
                    audio::emit(
                        &self.sounds,
                        &mut self.cues,
                        item.name(),
                        phase,
                        c.owner,
                        c.target,
                        listener,
                    );
                }
                phase = audio::ufo_impact(&view, c);
            }
            // These cues each represent a distinct event. In particular a bomb
            // emits one blast per payload, independent of how many karts it hits.
            // Only merge duplicate roles within that event.
            let independent = match c.phase.as_str() {
                "use" => c.cast.is_some(),
                "countdown" => item == Item::WaterbombFly || item.lockdown(),
                "set" => {
                    item.bomb() || item.timer() || item == Item::WaterbombFly || item.lockdown()
                }
                "sub" | "guard" | "empShield" | "empIgnore" => item.lockdown(),
                _ => false,
            };
            let mut event = Vec::new();
            audio::emit(
                &self.sounds,
                if independent {
                    &mut event
                } else {
                    &mut self.cues
                },
                item.name(),
                phase,
                c.owner,
                c.target,
                listener,
            );
            self.cues.extend(event);
        }
        motions.sort_by_key(|&(time, _, _)| time);
        for (_, slot, motion) in motions {
            self.released[slot].push(motion);
        }
        for (slot, &state) in view.balloons.iter().enumerate() {
            if self.view.balloons.get(slot).copied().unwrap_or_default() != state {
                self.balloon_state[slot] = Some(u32::from(state));
                if slot == self.focus && state > 0 {
                    self.cues.push(format!("balloon-{}", state - 1));
                }
            }
        }
        self.view = view;
    }
}

/// P3563 AE39DE normalizes owner minus target before AE3A36 writes column 1.
/// The mesh has its own authored length. Near vertical, retain the kart basis.
#[cfg(any(feature = "desktop", test))]
fn magnet_pose(mut owner: Mat4, target: Mat4) -> Mat4 {
    let delta: [f64; 3] = std::array::from_fn(|a| owner[12 + a] - target[12 + a]);
    let horizontal = delta[0].hypot(delta[1]);
    let distance = horizontal.hypot(delta[2]);
    if distance > 1e-6 && delta[2].abs() <= 0.9 * distance {
        owner[..3].copy_from_slice(&[delta[1] / horizontal, -delta[0] / horizontal, 0.]);
        owner[4..7].copy_from_slice(&delta.map(|v| v / distance));
        owner[8..11].copy_from_slice(&[0., 0., 1.]);
    }
    owner
}

#[test]
fn magnet_beam_keeps_authored_length_when_target_moves_away() {
    let mut owner = identity_mat4();
    owner[12..15].copy_from_slice(&[1., 2., 3.]);
    let mut target = owner;
    assert_eq!(magnet_pose(owner, owner), owner);
    target[14] += 20.;
    assert_eq!(magnet_pose(owner, target), owner);
    for distance in [1., 15.65, 200.] {
        target[12..15].copy_from_slice(&[1. + 3. * distance, 2., 3. + 4. * distance]);
        let beam = magnet_pose(owner, target);
        assert_eq!(&beam[12..], &owner[12..]);
        assert_eq!(&beam[8..11], &[0., 0., 1.]);
        assert_eq!(&beam[..3], &[0., 1., 0.]);
        assert!((beam[4] + 0.6).abs() < 1e-6 && (beam[6] + 0.8).abs() < 1e-6);
    }
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn water_repaint_follows_caster_across_overlapping_throws() -> Result<(), String> {
    let dir = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut c = Client::open_with_region(&dir, Region::Cn)?;
    for teams in [false, true] {
        let mut m = RaceItems::field_for_kart(
            &mut c,
            "desert_I01",
            1555,
            2,
            &[[0.; 3]],
            teams,
            Purpose::Display,
        )?
        .media;
        assert_eq!(m.models.contains_key("waterBomb:red"), teams);
        assert!(!m.models.contains_key("waterBomb-hit:red"));
        if !teams {
            continue;
        }
        assert_eq!(m.water_textures.len(), 10);
        assert!(m.water_textures.contains("w-boom"));
        // The normal trapped bubble and escape shield share no textures
        // with the repaint list. Verify against the actual scene bindings.
        for key in [
            "waterBomb",
            "waterBomb-set",
            "waterBomb-hit",
            "waterBomb-escape",
            "waterBomb-escape:1",
        ] {
            let file = c.find_exact(&m.models[key])?.ok_or("missing water model")?;
            let raw = openkart_race_engine::resources::ResourceAsset::new("track", &file.bytes)
                .and_then(|asset| asset.scene_requirements())
                .map_err(|e| e.to_string())?;
            let scene: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let names: Vec<_> = scene["textures"]
                .as_array()
                .ok_or("missing textures")?
                .iter()
                .filter_map(|t| t["name"].as_str())
                .collect();
            assert!(!names.is_empty(), "{key}");
            assert_eq!(
                names.iter().any(|n| m.water_textures.contains(*n)),
                matches!(key, "waterBomb" | "waterBomb-set"),
                "{key}"
            );
        }
        for (key, phase) in [("waterBomb", "use"), ("waterBomb-set", "set")] {
            m.view.active = (0..2)
                .map(|owner| game::Visible {
                    cast: 10 + owner as u64,
                    owner,
                    target: 1 - owner,
                    item: Item::WaterBomb,
                    phase: phase.into(),
                    at: 100 + owner as u32,
                    until: 1100,
                    flight: None,
                    ground: None,
                    from: [0.; 3],
                })
                .collect();
            let red = format!("{key}:red");
            for (ids, first) in [([1, 2], 100), ([2, 1], 101)] {
                m.set_water_teams(Some(&ids));
                for focus in [0, 1] {
                    m.focus = focus;
                    assert_eq!(m.placement(&red, 0, 200).unwrap().1, Some(first));
                    assert_eq!(m.placement(key, 0, 200).unwrap().1, Some(201 - first));
                    assert!(m.placement(&red, 1, 200).is_none());
                    assert!(m.placement(key, 1, 200).is_none());
                }
            }
            for ids in [None, Some(&[1, 2, 3][..]), Some(&[1, 3][..])] {
                m.set_water_teams(ids);
                assert!(m.placement(&red, 0, 200).is_none());
                assert!(m.placement(key, 1, 200).is_some());
            }
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn super_magnet_combines_the_beam_and_caster_shield() -> Result<(), String> {
    let dir = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut c = Client::open_with_region(dir.as_ref(), Region::Cn)?;
    let mut bank = RaceItems::field_for_grid(
        &mut c,
        "village_R01",
        vec![799, 1432],
        &[[0.; 3]],
        false,
        Purpose::Display,
    )?;
    bank.load_items(
        &mut c,
        vec!["magnet".into(), "shield".into(), "superShield".into()],
    )?;
    let mut m = bank.media;
    assert_eq!(m.models["superMagnet"], m.models["magnet"]);
    assert_eq!(m.models["superShield"], m.models["shield"]);
    assert_eq!(m.models["superShield-guard"], m.models["shield-guard"]);
    for suffix in ["", "-aiming", "-inrange", "-ontarget", "-misfire"] {
        assert_eq!(
            m.sounds[&format!("superMagnet{suffix}")],
            m.sounds[&format!("magnet{suffix}")]
        );
    }
    let doc = table(&mut c, "shield")?;
    let shield = Profile::new("shield", 1, &doc);
    for (phase, row) in shield.stages("superMagnet") {
        if let Some(path) = model_path(&mut c, "shield", row, &["firing", "item", "fired"]) {
            assert_eq!(m.models[&format!("superMagnet-{phase}")], path);
        }
    }
    for phase in ["set", "hit"] {
        assert!(!m.models.contains_key(&format!("superMagnet-{phase}")));
    }
    let owner = matrix([1., 0., 0.]);
    let target = matrix([11., 3., 7.]);
    m.poses = vec![owner, target];
    let beam = game::Visible {
        cast: 1,
        owner: 0,
        target: 1,
        item: Item::SuperMagnet,
        phase: "use".into(),
        at: 100,
        until: 3100,
        flight: None,
        ground: None,
        from: [0.; 3],
    };
    m.view.active = vec![
        beam.clone(),
        game::Visible {
            target: 0,
            phase: "shield".into(),
            ..beam
        },
    ];
    for (focus, spectator) in [(0, false), (1, false), (1, true)] {
        m.focus = focus;
        m.spectator = spectator;
        assert_eq!(
            m.placement("superMagnet", 0, 500),
            Some((place_world_matrix(magnet_pose(owner, target)), Some(100)))
        );
        assert_eq!(
            m.placement("superMagnet-shield", 0, 500),
            Some((place_world_matrix(owner), Some(100)))
        );
    }
    assert!(m.placement("superMagnet", 0, 3100).is_none());
    assert!(m.placement("superMagnet-shield", 0, 3100).is_none());
    Ok(())
}

#[test]
fn full_story_media_tracks_the_last_actor_across_reset() {
    let mut media = ItemMedia {
        positions: vec![[0.; 3]; STORY_SEATS],
        ..Default::default()
    };
    let mut game = ItemState::new(STORY_SEATS, 0, 1);
    for _ in 0..2 {
        media.reset();
        assert!(media.released[8].is_empty());
        game.cars[8].pop_until = 1;
        media.accept_view(game.presentation(), 0);
        assert_eq!(media.balloon_state[8], Some(1));
        assert_eq!(media.balloon_state[0], Some(0));
        media.release(8);
        assert!(media.released[0].is_empty());
        assert_eq!(media.released[8], [15]);
        #[cfg(feature = "desktop")]
        {
            media.set_water_teams(Some(&[2, 2, 2, 2, 2, 2, 2, 2, 1]));
            assert_eq!(media.repaint_owners, 0x100);
        }
    }
}
