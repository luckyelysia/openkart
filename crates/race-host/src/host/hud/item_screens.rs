//! Receiver-only item HUD. Cloud2 uses a Play1SPanel with an external
//! camera. Talisman panels are sprites selected by the accepted key sequence.
use super::*;
mod opening;
mod pickup;
mod talisman;
use crate::assets::{read_pack_document, table_attr};
use crate::item_media::ItemMedia;
use openkart_native_ui::quads::encode;
use openkart_rules::race_items::{Item, Talisman};

#[derive(Default)]
pub(crate) struct ItemScreens {
    opening: opening::Opening,
    reset_sample: Option<(u32, u32, u32)>,
    pickup: Option<u8>,
    pickup_prefix: Vec<Option<u8>>,
    pub(crate) slot_lock: Option<openkart_race_hud::slots::SlotLockOverlay>,
    panels: [Option<u32>; 3],
    single_cloud: bool,
    separate_clouds: bool,
    cloud_visible: [bool; 3],
    cloud_crop: Option<(usize, [f32; 4])>,
    arrows: [[Option<u32>; 4]; 4],
    active: [Option<(u32, u32)>; 3],
    playing: [Option<u32>; 3],
    talisman: Option<Talisman>,
    now: u32,
}
impl ItemScreens {
    pub(crate) fn load(
        &mut self,
        r: &mut BevyRenderer,
        c: &mut Client<'_>,
        session: u32,
        items: &ItemMedia,
    ) {
        self.separate_clouds = items.ordinary_p3563_room_display;
        if items.opening_slot && !items.spectator {
            if let Err(e) = self.opening.load(r, c, session) {
                eprintln!("opening slot panel: {e}");
            }
        }
        for name in items.models.keys() {
            if let Some(i) = Item::parse(name).and_then(Item::cloud_profile) {
                match cloud(r, c, session, i) {
                    Ok(view) => {
                        self.panels[i] = Some(view);
                        self.single_cloud |= c.is_p2626() && i == 0;
                    }
                    Err(e) => eprintln!("cloud2 panel {i}: {e}"),
                }
            }
        }
        self.dispose_arrows(r);
        if items.models.contains_key("talisman") {
            for warning in self.load_arrows(|path| {
                let file = c.find_exact(path).map_err(|_| "lookup")?.ok_or("absent")?;
                let ([w, h], pixels) = decode_image(path, &file.bytes).map_err(|_| "decode")?;
                r.port_image(w, h, &[1001, 1001, 1006, 1006], &pixels, false)
                    .map_err(|_| "upload")
            }) {
                eprintln!("talisman: {warning}");
            }
        }
    }
    pub(crate) fn observe(&mut self, items: &ItemMedia, obs: &FrameObservation) {
        self.cloud_crop = None;
        let view = &items.view;
        // A held draw can resample the same item view after the reset pulse
        // has been consumed. Keep its old overlays out of the retry.
        let sample = (obs.revision.generation, obs.revision.simulation, view.now);
        if self.reset_sample == Some(sample) {
            return;
        }
        self.reset_sample = None;
        if items.spectator || obs.finished || obs.reset_kart_action {
            self.reset();
            self.reset_sample = obs.reset_kart_action.then_some(sample);
            return;
        }
        if view.now < self.now {
            self.reset();
        }
        self.now = view.now;
        self.opening.elapsed = items.opening_elapsed(obs);
        self.pickup = view.pickups.get(items.focus).copied().flatten();
        self.pickup_prefix.clear();
        if items.ordinary_p3563_room_display {
            if let Some(row) = view
                .pickup_prefix
                .as_ref()
                .and_then(|rows| rows.get(items.focus))
            {
                self.pickup_prefix.extend_from_slice(row);
            }
        }
        self.slot_lock = view
            .slot_locks
            .get(items.focus)
            .copied()
            .flatten()
            .map(|lock| {
                use openkart_race_hud::slots::{LockArt, SlotLockOverlay};
                use openkart_rules::race_items::LockArt as Source;
                SlotLockOverlay {
                    art: match lock.art {
                        Source::Freeze => LockArt::Freeze,
                        Source::Pumpkin => LockArt::Pumpkin,
                        Source::Talisman => LockArt::Talisman,
                    },
                    covered: lock.covered,
                    opacity: lock.opacity,
                }
            });
        self.active = [None; 3];
        let mut clouds = view.cloud_screens(items.focus);
        if self.separate_clouds {
            for (i, at, remaining) in clouds {
                self.active[i] = Some((at, remaining));
            }
        } else if let Some((i, at, remaining)) = clouds.next_back() {
            self.active[i] = Some((at, remaining));
        }
        if self.single_cloud && self.active[0].is_none() {
            self.playing[0] = None;
        }
        self.talisman = view.talismans.get(items.focus).copied().flatten();
    }
    pub(crate) fn reset(&mut self) {
        self.reset_sample = None;
        self.opening.elapsed = None;
        self.pickup = None;
        self.pickup_prefix.clear();
        self.slot_lock = None;
        self.cloud_crop = None;
        self.active = [None; 3];
        self.playing = [None; 3];
        self.talisman = None;
    }
    pub(crate) fn dispose(&mut self, r: &mut BevyRenderer) {
        self.reset();
        self.single_cloud = false;
        self.separate_clouds = false;
        self.cloud_visible = [false; 3];
        self.opening.dispose(r);
        for view in self.panels.iter_mut().filter_map(Option::take) {
            let _ = r.panel_remove(view);
            let _ = r.remove_view(view);
        }
        self.dispose_arrows(r);
    }
    fn dispose_arrows(&mut self, r: &mut BevyRenderer) {
        for id in self.take_arrows() {
            let _ = r.port_remove(2, id);
        }
    }
    pub(crate) fn emit(
        &mut self,
        r: &mut BevyRenderer,
        target: u32,
        [w, h]: [u32; 2],
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) -> Result<(), RuntimeError> {
        self.cloud_crop = None;
        let [width, height] = [w, h].map(f64::from);
        for (i, active) in self.active.into_iter().enumerate() {
            let Some(view) = self.panels[i] else { continue };
            let single = self.single_cloud && i == 0;
            if self.cloud_visible[i] && (active.is_none() || self.playing[i].is_none()) {
                r.panel_command(view, 2, self.now.into(), 0., 0.)?;
                self.cloud_visible[i] = false;
            }
            if let Some((at, remaining)) = active {
                // Each room curtain starts with the time left on its receiver's
                // clock. Keep the original single-panel viewport for older packs.
                if single || self.separate_clouds {
                    if !self.cloud_visible[i] || (!single && self.playing[i] != Some(at)) {
                        r.panel_command(view, 1, self.now.into(), remaining.into(), 0.)?;
                        self.cloud_visible[i] = true;
                    }
                } else if self.playing[i] != Some(at) {
                    r.panel_command(view, 1, at.into(), 0., 0.)?;
                }
                r.panel_command(view, 0, self.now.into(), 0., 0.)?;
                let (pw, ph) = if single {
                    let (pw, ph) = if w == 1024 { (1024, 768) } else { (800, 600) };
                    r.panel_prepare(view, pw.into(), ph.into())?;
                    (pw, ph)
                } else {
                    let scale = (width.max(height) / 1024.).max(1.);
                    r.panel_prepare(view, width / scale, height / scale)?;
                    (w, h)
                };
                let mut clear = [0; 40];
                clear[..8].copy_from_slice(&[0, target, 2, 0, 0, 0, w, h]);
                let mut draw = [0; 40];
                // Center in top-down coordinates before clipping. Truncate the
                // origin toward zero, including a negative half-pixel.
                let left = (w as i32 - pw as i32) / 2;
                let top = (h as i32 - ph as i32) / 2;
                let bottom = h as i32 - top - ph as i32;
                draw[..7].copy_from_slice(&[
                    11,
                    target,
                    view,
                    left.max(0) as u32,
                    bottom.max(0) as u32,
                    pw.min(w),
                    ph.min(h),
                ]);
                commands.extend(clear);
                if pw > w || ph > h {
                    self.cloud_crop = Some((
                        commands.len(),
                        [left as f32, bottom as f32, pw as f32, ph as f32],
                    ));
                }
                commands.extend(draw);
                commands.extend(clear);
            }
        }
        self.playing = self.active.map(|active| active.map(|(at, _)| at));
        self.emit_talisman(target, [width, height], commands, bytes);
        Ok(())
    }

    // The two HUD passes share command rows. Only the native UI pass
    // receives the float buffer. Attach the original viewport there without
    // moving the cloud or either depth clear above the other HUD layers.
    fn bind_cloud_viewport(
        &mut self,
        commands: &mut [u32],
        floats: &mut Vec<f32>,
    ) -> Result<(), RuntimeError> {
        if let Some((offset, viewport)) = self.cloud_crop.take() {
            let row = commands
                .get_mut(offset..offset + 40)
                .filter(|row| row[0] == 11 && Some(row[2]) == self.panels[0])
                .ok_or("Missing cloud draw")?;
            row[7] = floats.len() as u32;
            row[8] = 2;
            floats.extend(viewport);
            floats.extend([0., 1.]);
        }
        Ok(())
    }
}

fn sprite(
    target: u32,
    image: u32,
    rect: [f64; 4],
    transform: [f64; 6],
    [w, h]: [f64; 2],
    commands: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
) {
    let clip = [0., 0., w, h];
    if let Some(quad) = encode(rect, transform, [0., 0., 1., 1.], [1.; 4], clip) {
        let mut row = [0; 40];
        row[..5].copy_from_slice(&[12, target, image, 1, bytes.len() as u32]);
        commands.extend(row);
        bytes.extend(quad);
    }
}

fn cloud_panel(doc: &Value, single: bool, i: usize) -> Option<&Value> {
    let children = doc["children"].as_array()?;
    if single {
        return (i == 0
            && doc["name"] == "Play1SPanel"
            && children.is_empty()
            && table_attr(doc, "name") == Some("cloud2Effect")
            && table_attr(doc, "defaultCameraPos") == Some("0.0 -70.0 0.0")
            && table_attr(doc, "scene").is_some_and(|s| !s.is_empty()))
        .then_some(doc);
    }
    if doc["name"] == "Play1SPanel" {
        return None;
    }
    let name = format!("cloud2Effect_{i}");
    children
        .iter()
        .find(|row| row["name"] == "Play1SPanel" && table_attr(row, "name") == Some(name.as_str()))
}

fn cloud(r: &mut BevyRenderer, c: &mut Client<'_>, session: u32, i: usize) -> Result<u32, String> {
    let file = c
        .find_exact("item/cloud2/cloud2Effect.bml")?
        .ok_or("Missing cloud2Effect")?;
    if c.is_p2626() {
        // The single panel has no named child to select. Pin its authored
        // scene, camera, size, alignment and playback flags together.
        use sha2::{Digest, Sha256};
        if c.region() != "cn"
            || format!("{:x}", Sha256::digest(&file.bytes))
                != "49925e6f4c9b041337e832f4f1bfa42c6338a9d774c54e22c9afe2f14c66893c"
        {
            return Err("Unexpected single cloud panel".into());
        }
    }
    let doc = read_pack_document(&file.bytes)?;
    let panel = cloud_panel(&doc, c.is_p2626(), i).ok_or("Missing cloud panel")?;
    let position = table_attr(panel, "defaultCameraPos")
        .ok_or("Missing cloud camera")?
        .split_whitespace()
        .map(str::parse::<f32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let config = json!({"position":position,"stop":true,"loop":false,"playTickMs":0,"delayedPlayMs":0,"near":1.,"far":1000.,"fieldOfViewDegrees":75});
    let scene = table_attr(panel, "scene").ok_or("Missing cloud scene")?;
    let path = cloud_scene(c, scene)?;
    let view = scene::panel_view(r, c, session, &path, "item/cloud2")?;
    if let Err(e) = r.panel_create(view, &config.to_string(), 0.) {
        let _ = r.remove_view(view);
        return Err(msg(e));
    }
    Ok(view)
}

fn cloud_scene(c: &mut Client<'_>, scene: &str) -> Result<String, String> {
    let path = format!("item/cloud2/{scene}.1s");
    if c.is_p2626()
        && !matches!(c.find_ui(std::slice::from_ref(&path))?, Some((actual, _)) if actual==path)
    {
        return Err("Missing cloud scene".into());
    }
    Ok(path)
}

#[test]
fn desktop_reset_clears_item_screens_once_across_a_surface_retry() -> Result<(), String> {
    use crate::desktop::dispatch_item_displays;
    use openkart_rules::race_items::{LockArt, SlotLockView};

    let mut media = ItemMedia::default();
    media.view.pickups[0] = Some(7);
    media.view.slot_locks[0] = Some(SlotLockView {
        art: LockArt::Freeze,
        covered: [true; 3],
        opacity: 255,
    });
    let mut screens = ItemScreens::default();
    let mut last = FrameObservation::default();
    screens.observe(&media, &last);
    assert_eq!(screens.pickup, Some(7));
    assert!(screens.slot_lock.is_some());

    let frame = crate::RolloutFrame {
        phase: 2,
        reset_kart_action: true,
        ..Default::default()
    };
    let original = frame;
    last.project(&frame, 10, false);
    let mut audio_pending = false;
    // The first draw fails after dispatch. Refresh the held observation
    // without advancing the feed or draining the pending audio.
    for first in [true, false] {
        dispatch_item_displays(&mut last, &mut audio_pending, |obs| {
            assert_eq!(obs.reset_kart_action, first);
            screens.observe(&media, obs);
            Ok(())
        })?;
        assert!(!last.reset_kart_action);
        assert!(audio_pending);
        assert_eq!(screens.pickup, None);
        assert!(screens.slot_lock.is_none());
    }
    assert!(std::mem::take(&mut audio_pending));
    assert_eq!(frame, original);

    last.project(
        &crate::RolloutFrame {
            reset_kart_action: false,
            ..frame
        },
        11,
        false,
    );
    dispatch_item_displays(&mut last, &mut audio_pending, |obs| {
        screens.observe(&media, obs);
        Ok(())
    })?;
    assert_eq!(screens.pickup, Some(7));
    assert!(screens.slot_lock.is_some());
    assert!(!audio_pending);
    Ok(())
}

#[test]
fn slot_lock_samples_only_the_focused_driver_and_clears_on_reset() {
    use openkart_rules::race_items::{LockArt, SlotLockView};
    let mut media = ItemMedia::default();
    let mut screens = ItemScreens::default();
    let obs = FrameObservation::default();
    media.view.slot_locks[1] = Some(SlotLockView {
        art: LockArt::Pumpkin,
        covered: [true; 3],
        opacity: 127,
    });
    screens.observe(&media, &obs);
    assert!(screens.slot_lock.is_none());
    media.focus = 1;
    screens.observe(&media, &obs);
    let lock = screens.slot_lock.unwrap();
    assert_eq!(lock.art, openkart_race_hud::slots::LockArt::Pumpkin);
    assert_eq!(lock.opacity, 127);
    media.spectator = true;
    screens.observe(&media, &obs);
    assert!(screens.slot_lock.is_none());
}

#[test]
fn pickup_and_padlock_follow_the_receiving_driver_from_the_race_clock() -> Result<(), String> {
    use openkart_rules::race_items::{
        test_fixtures::{field, test_rules, NoCourse},
        Draws, ItemState,
    };

    let mut cars = field();
    let mut rules = test_rules(Item::SlotLock);
    rules.defs.extend(test_rules(Item::Cloud).defs);
    rules.defs.extend(test_rules(Item::Angel).defs);
    rules.cubes.push(cars[1].pos);
    rules.cube_ms = 5000;
    rules.draws = Draws::list(&["cloud".into()]);
    let mut game = ItemState::new(3, 1, 42);
    game.cars[0].slot = Some(Item::SlotLock);
    game.cars[1].slot = Some(Item::Angel);
    let mut media = ItemMedia::default();
    let mut screens = ItemScreens::default();
    let obs = FrameObservation::default();

    // The cloud lands behind an angel. The padlock exempts only the angel.
    for now in (0..=528u32).step_by(16) {
        cars[0].pressed = now == 16;
        game.tick_on_course(&rules, &cars, now, u64::from(now / 16), 0, &mut NoCourse)?;
        let wire = serde_json::to_vec(&game.presentation()).unwrap();
        media.accept_view(serde_json::from_slice(&wire).unwrap(), now);
        media.focus = 1;
        screens.observe(&media, &obs);
        match now {
            112 | 352 => {
                assert_eq!(screens.pickup, Some(0));
                assert_eq!(media.view.slots[1].0[1], -1.);
                assert!(screens.slot_lock.is_some());
                media.focus = 0;
                screens.observe(&media, &obs);
                assert_eq!(screens.pickup, None);
                assert!(screens.slot_lock.is_none());
            }
            256 => assert_eq!(screens.pickup, None),
            528 => {
                assert_eq!(screens.pickup, None);
                assert_eq!(media.view.slots[1], ([11., 0., -1.], [false, true, false]));
                let lock = screens.slot_lock.unwrap();
                assert_eq!(lock.art, openkart_race_hud::slots::LockArt::Freeze);
                assert_eq!(lock.covered, [false, true, true]);
                assert_eq!(lock.opacity, 255);
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod cloud_tests;

#[cfg(test)]
mod pickup_lifecycle;
