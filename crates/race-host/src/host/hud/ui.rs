pub(super) mod podium_names;
pub(super) mod results;
pub(super) mod room_notice;
pub(super) mod speed_ui;
pub(super) mod team_boost;
pub(super) mod team_exceed;
use super::*;
use openkart_race_hud::assets::{resolve, Requirement};
use openkart_race_hud::document::{
    build_solo_hud_document_with_ghost_count, RoomHudStage, VehicleHudArt, FINISH_COUNT_ACTION,
};
#[derive(Clone, Copy)]
pub(super) struct DashboardClock {
    generation: u32,
    simulation: u32,
    tick: u32,
    draft_on: bool,
    display_speed: f64,
}

impl DashboardClock {
    fn read(obs: &FrameObservation) -> Self {
        Self {
            generation: obs.revision.generation,
            simulation: obs.revision.simulation,
            tick: obs.dashboard.frame_tick_ms,
            draft_on: obs.dashboard.draft_on,
            display_speed: obs.dashboard.display_speed,
        }
    }

    fn sampling(self, previous: Option<Self>, paused: bool) -> (bool, bool, bool) {
        let reset = previous
            .is_some_and(|last| self.generation != last.generation || self.tick < last.tick);
        let emit_edges =
            !paused && previous.is_none_or(|last| reset || self.simulation != last.simulation);
        // A network correction can replace speed or draft at the same
        // committed step. Repaint it without replaying a booster animation.
        let corrected = !paused
            && previous.is_some_and(|last| {
                self.draft_on != last.draft_on || self.display_speed != last.display_speed
            });
        (
            reset,
            previous.is_none() || reset || emit_edges || corrected,
            emit_edges,
        )
    }
}

fn load_bml_xml(
    client: &mut Client<'_>,
    candidates: &[String],
) -> Result<Option<(String, Value)>, String> {
    let Some((path, bytes)) = client
        .find_ui(candidates)
        .map_err(|err| format!("{}: {err}", candidates.join(" | ")))?
    else {
        return Ok(None);
    };
    let root = if path.to_ascii_lowercase().ends_with(".xml")
        || bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(b"<")
    {
        text_xml_root(&bytes, false).map_err(|e| format!("{path}: {e}"))?
    } else {
        let mut reader = Reader::new(&bytes, 1_000_000);
        let root = binary_xml(&mut reader).map_err(|e| format!("{path}: {e}"))?;
        reader.finish().map_err(|e| format!("{path}: {e}"))?;
        root
    };
    Ok(Some((path, root)))
}

fn slot_item_id(path: &str) -> Option<u32> {
    let file = path.rsplit('/').next()?;
    let (stem, extension) = file.rsplit_once('.')?;
    if !matches!(
        extension.to_ascii_lowercase().as_str(),
        "png" | "dds" | "tga"
    ) {
        return None;
    }
    let digits = stem
        .strip_prefix("itemd")
        .or_else(|| stem.strip_prefix("item"))?;
    let id = digits.parse::<u32>().ok()?;
    (id <= i32::MAX as u32).then_some(id)
}

fn available_slot_items(client: &mut Client<'_>) -> Result<Vec<u32>, String> {
    let mut ids = BTreeSet::new();
    for root in ["item/slot", "item_/slot"] {
        for path in client.entries_with_prefix(root)? {
            if let Some(id) = slot_item_id(&path) {
                ids.insert(id);
            }
        }
    }
    Ok(ids.into_iter().collect())
}

fn upload_dashboard_aliases(
    renderer: &mut BevyRenderer,
    source: &mut Value,
    path: &str,
    assets: &mut serde_json::Map<String, Value>,
    images: &mut HashMap<String, (u32, [u32; 2])>,
    diagnostics: bool,
) -> Result<(), String> {
    let aliases = openkart_race_hud::document::dashboard_paint_metadata(source, path)?;
    if diagnostics {
        eprintln!("capture dashboard sampler template={path} aliases={aliases:?}");
    }
    for alias in aliases {
        if images.contains_key(&alias.id) {
            continue;
        }
        let &(image, [w, h]) = images
            .get(&alias.source_key)
            .ok_or_else(|| format!("{path}: missing dashboard texture {}", alias.token))?;
        let sampler = renderer
            .port_image_alias_with_address(image, alias.filter, alias.address_mode)
            .map_err(msg)?;
        assets.insert(
            alias.id.clone(),
            json!({"id": alias.id, "width": w, "height": h}),
        );
        images.insert(alias.id, (sampler, [w, h]));
    }
    Ok(())
}

fn load_hud_fonts(
    client: &mut Client<'_>,
    modern_layout: bool,
    roster: bool,
) -> Result<FontBank, String> {
    let mut font_candidates: Vec<String> = if modern_layout {
        vec![
            "font_/font@cn.bml".into(),
            "font_/font@zz.bml".into(),
            "font_/font.bml".into(),
            "gui_/font@cn.bml".into(),
            "gui_/font.bml".into(),
            "font/font@cn.bml".into(),
            "font/font.bml".into(),
        ]
    } else {
        vec![
            "font_/font@cn.bml".into(),
            "font/font@cn.bml".into(),
            "font_/font.bml".into(),
            "font/font.bml".into(),
            "gui_/font@cn.bml".into(),
            "gui/font@cn.bml".into(),
            "gui/font.bml".into(),
        ]
    };
    font_candidates.insert(0, "gui_/font/font@zz.bml".into());
    // These HUD families can use authored image atlases instead of a font bank.
    // An actual text request still requires its named bitmap font.
    let Some((font_path, xml)) = load_bml_xml(client, &font_candidates)? else {
        return Ok(FontBank::new());
    };
    let font_dir = font_path
        .rsplit_once('/')
        .map(|(dir, _)| dir.to_owned())
        .unwrap_or_default();
    let search_dirs = [
        font_dir,
        "font_".into(),
        "font".into(),
        "gui_".into(),
        "gui".into(),
    ];
    let mut fonts = FontBank::load_from_xml(&xml, |file| {
        let normalized = file.trim().replace('\\', "/");
        let trimmed = normalized.trim_start_matches('/');
        let mut candidates = Vec::new();
        if trimmed.contains('/') {
            candidates.push(trimmed.to_owned());
        }
        for dir in &search_dirs {
            if !dir.is_empty() {
                candidates.push(format!("{dir}/{trimmed}"));
            }
        }
        Ok(client.find_ui(&candidates)?.map(|(_, bytes)| bytes))
    })
    .map_err(|err| format!("{font_path}: {err}"))?;
    vector::bind(&mut fonts, &xml, client.directory(), &font_path);
    if roster {
        if let Err(error) = vector::bind_rank(&mut fonts, &xml, client, &font_path) {
            eprintln!("{font_path}: rank font unavailable: {error}");
        }
    }
    Ok(fonts)
}

fn pickup_icon(token: &str, path: &str) -> Option<u8> {
    let icon = token.strip_prefix("openkart_itemd")?.parse().ok()?;
    // The ordinary slot can fall back to itemd31. Its notice requires kart art.
    (icon != 31 || path.rsplit('/').next()?.starts_with("animald")).then_some(icon)
}

fn resolve_explicit_image_into(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    build: &mut UiBuild,
    token: &str,
    candidates: &[String],
) -> Result<Option<(u32, [u32; 2])>, String> {
    let key = token.to_ascii_lowercase();
    if let Some(&hit) = build.images.get(&key) {
        return Ok(Some(hit));
    }
    let Some((path, bytes)) = client.find_ui(candidates)? else {
        return Ok(None);
    };
    let (size, rgba) = decode_image(&path, &bytes).map_err(|err| format!("{path}: {err}"))?;
    let id = renderer
        .port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &rgba, false)
        .map_err(msg)?;
    if let Some(icon) = pickup_icon(&key, &path) {
        build.pickup_images.insert(icon, id);
    }
    build.images.insert(key, (id, size));
    Ok(Some((id, size)))
}

fn query_hud_bounds(
    geometry: &[f64],
    node: u32,
    ancestors: &[u32],
    logical_size: [f64; 2],
    mut rectangle: impl FnMut(u32, &[f64; 4]) -> Result<Vec<f64>, RuntimeError>,
) -> Result<Option<[f64; 4]>, String> {
    // The native resolver accepts only Option and may keep walking ancestors
    // after a miss. A failed query must take precedence over any partial bounds.
    let mut error = None;
    let bounds = resolve_node_bounds(geometry, node, ancestors, logical_size, |id, parent| {
        if error.is_some() {
            return None;
        }
        match rectangle(id, parent) {
            Ok(rect) => Some(rect),
            Err(err) => {
                error = Some(msg(err));
                None
            }
        }
    });
    error.map_or(Ok(bounds), Err)
}

fn resolve_hud_groups(
    renderer: &mut BevyRenderer,
    tree_id: u32,
    metas: &[ScreenGroupMeta],
    logical_size: [f64; 2],
    pack: &str,
    path: &str,
) -> Result<Vec<HudGroup>, String> {
    let geometry = renderer
        .ui_tree_geometry(tree_id)
        .map_err(msg)
        .map_err(|err| format!("{pack} HUD groups [{path}]: {err}"))?;
    let mut groups = Vec::new();
    for meta in metas {
        let (node, ancestors) = match &meta.bounds_node {
            Some((node, ancestors)) => (*node, ancestors),
            None => (meta.node, &meta.ancestors),
        };
        let bounds = query_hud_bounds(&geometry, node, ancestors, logical_size, |id, parent| {
            renderer.ui_tree_rectangle(tree_id, id, parent, "")
        })
        .map(|bounds| {
            bounds.filter(|rect| rect.iter().all(|v| v.is_finite()) && rect[2] > 0. && rect[3] > 0.)
        });
        if let Some(bounds) = resolve(meta.requirement, pack, &meta.name, path, bounds)
            .map_err(|err| err.to_string())?
        {
            groups.push(HudGroup {
                node: meta.node,
                authored_rect: Rect::new(bounds[0], bounds[1], bounds[2], bounds[3]),
                anchor: meta.anchor,
            });
        }
    }
    Ok(groups)
}

mod opening;
mod scanner;
pub(super) use opening::OpeningWindows;
pub(super) use scanner::ScanRow;

// Nested fullscreen windows inherit the original 4:3 parent. Match the
// adaptive HUD canvas just as the pause menu does.
fn canvas_rect(layout: &DisplayLayout) -> String {
    format!("0 0 {} {}", layout.canvas_width, layout.canvas_height)
}

fn room_hud_stage(mode: crate::RaceMode) -> Option<RoomHudStage> {
    match mode {
        crate::RaceMode::SpeedSolo => Some(RoomHudStage::SpeedSolo),
        crate::RaceMode::SpeedTeam => Some(RoomHudStage::SpeedTeam),
        crate::RaceMode::ItemSolo => Some(RoomHudStage::ItemSolo),
        crate::RaceMode::ItemTeam => Some(RoomHudStage::ItemTeam),
        crate::RaceMode::TimeAttack | crate::RaceMode::InfiniteBoost => None,
    }
}

fn vehicle_document(
    windows: &[Value],
    client: &mut Client<'_>,
    pack: &str,
    modern_layout: bool,
    tachometer: Option<&str>,
    ghost_count: usize,
    nine_faces: Option<[&str; 2]>,
    art: VehicleHudArt,
    slot_item_ids: &[u32],
) -> Result<openkart_race_hud::document::HudUiDocument, String> {
    let mut doc = build_solo_hud_document_with_ghost_count(
        pack,
        |paths| {
            let mut loaded = load_bml_xml(client, paths)?;
            if !windows.is_empty() {
                if let Some((_, root)) = &mut loaded {
                    if let Some(screen) =
                        openkart_native_ui::host_tree::find_xml_mut(root, "ScreenUI")
                    {
                        // Scenario vision boards sit behind the whole HUD.
                        let (boards, controls) = windows.iter().partition::<Vec<_>, _>(|n| {
                            n["name"] == "ImageBoard"
                                && openkart_native_ui::host_tree::xml_attr(n, "name")
                                    .is_some_and(|v| v.starts_with("screenImg_"))
                        });
                        // Room pages stay visible when the racing instruments are hidden.
                        let (pages, controls) = controls.into_iter().partition::<Vec<_>, _>(|n| {
                            podium_names::is_window(n)
                                || results::is_window(n)
                                || room_notice::is_window(n)
                        });
                        for control in controls {
                            use openkart_native_ui::host_tree::{
                                find_xml_mut, set_xml_attr, xml_attr,
                            };
                            let parent = if xml_attr(control, "name") == Some("openkartChanger") {
                                let item =
                                    find_xml_mut(screen, "item").ok_or("Missing item container")?;
                                set_xml_attr(item, "align", "left;top");
                                item
                            } else {
                                &mut *screen
                            };
                            parent["children"]
                                .as_array_mut()
                                .ok_or("Invalid ScreenUI")?
                                .push(control.clone());
                        }
                        let children = root["children"].as_array_mut().ok_or("Invalid HUD root")?;
                        children.splice(0..0, boards.into_iter().cloned());
                        children.extend(pages.into_iter().cloned());
                    }
                }
            }
            if let (Some((path, root)), Some([background, face])) = (&mut loaded, nine_faces) {
                if Some(path.as_str()) == tachometer {
                    use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr};
                    let background_node = find_xml_mut(root, "transformerFaceBg")
                        .ok_or("Missing Nine face backing")?;
                    set_xml_attr(background_node, "texture", background);
                    set_xml_attr(background_node, "hudThemedNineFace", "true");
                    let face_node =
                        find_xml_mut(root, "transformerFace").ok_or("Missing Nine face")?;
                    set_xml_attr(face_node, "texture", face);
                }
            }
            Ok(loaded)
        },
        modern_layout,
        false, // Resolve each button after template and image selection.
        ghost_count,
        tachometer,
        art,
        slot_item_ids,
    )
    .map_err(|err| format!("{pack} HUD template: {err}"))?;
    if modern_layout && client.region() == "cn" {
        for row in doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD rows")?
        {
            bind_button_art(row, |token| {
                let candidates = pack_image_candidates(&doc.roots, token);
                Ok(client.find_ui(&candidates)?.map(|(_, bytes)| bytes))
            })?;
        }
    }
    Ok(doc)
}

// Match the selected button's four state images, not the directory index.
// Hash the ordered, fixed-width SHA-256 digests. Unknown or incomplete sets
// retain their authored text. Never suppress the accessible string binding.
fn bind_button_art(
    row: &mut Value,
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, String>,
) -> Result<(), String> {
    use openkart_race_hud::document::row_attr;
    use sha2::{Digest, Sha256};
    let expected = match (row_attr(row, "name"), row_attr(row, "text")) {
        (Some("pauseRetry"), Some("#sb(retry)")) => {
            "24ac474eac85815c3cf96a0e1938e1607b2b7dc04a1a3da4c4c4b8560976396a"
        }
        (Some("pauseLeave"), Some("#sb(goToMenu)")) => {
            "42435f797233befeec8b4162bc1aa706a4a70e0676d354e678d76ffc6464c2a5"
        }
        _ => return Ok(()),
    };
    let mut hash = Sha256::new();
    for token in openkart_native_ui::tree_source::state_icon_tokens(row) {
        let Some(token) = token else { return Ok(()) };
        let Some(bytes) = read(&token)? else {
            return Ok(());
        };
        hash.update(Sha256::digest(bytes));
    }
    if format!("{:x}", hash.finalize()) == expected {
        for attr in row["attrs"]
            .as_array_mut()
            .ok_or("Missing button attributes")?
        {
            if attr[0] == "text" {
                attr[1] = "".into();
            }
        }
        row["meta"]["displayText"] = "".into();
    }
    Ok(())
}

#[derive(Default)]
struct UiBuild {
    pickup_images: BTreeMap<u8, u32>,
    images: HashMap<String, (u32, [u32; 2])>,
    tree: Option<u32>,
    white: Option<u32>,
}

// Bindings mutate the shared document. Retry from a clean tree after
// excluding the failed component, never with a half-bound window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RoomPart {
    Stage,
    Names,
    Results,
    Notices,
    TeamBoost,
}

// Only probe after a failed compilation. A successful prefix followed by
// a failing prefix identifies the window group that introduced the error.
// A broken base document must never evict unrelated room components.
fn room_document_failure(
    base: usize,
    groups: &[(RoomPart, usize)],
    has_stage: bool,
    mut compiles: impl FnMut(usize, bool) -> bool,
) -> Option<RoomPart> {
    if !compiles(base, has_stage) {
        return (has_stage && compiles(base, false)).then_some(RoomPart::Stage);
    }
    groups
        .iter()
        .find_map(|&(part, end)| (!compiles(end, has_stage)).then_some(part))
}

fn with_room_fallback<T>(
    native: bool,
    mut build: impl FnMut(&BTreeSet<RoomPart>, &mut Option<RoomPart>) -> Result<T, String>,
) -> Result<T, String> {
    let mut disabled = BTreeSet::new();
    loop {
        let mut failed = None;
        let error = match build(&disabled, &mut failed) {
            Ok(value) => return Ok(value),
            Err(error) if !native => return Err(error),
            Err(error) => error,
        };
        // Only failures attributed to room resources are recoverable.
        // Errors from the renderer and the base HUD still reach the host.
        let Some(part) = failed else {
            return Err(error);
        };
        if !disabled.insert(part) {
            return Err(error);
        }
        eprintln!("Room HUD fallback (disabled {disabled:?}): {error}");
    }
}

pub(super) fn load_ui_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    modern_layout: bool,
    vehicle: VehicleDashboard<'_>,
    participant_names: &[String],
    diagnostics: bool,
) -> Result<UiHud, String> {
    let native = client.is_p3563() && vehicle.room_mode.is_some();
    with_room_fallback(native, |disabled, failed| {
        let mut build = UiBuild::default();
        let result = build_ui_hud(
            renderer,
            client,
            session,
            modern_layout,
            &vehicle,
            participant_names,
            diagnostics,
            &mut build,
            disabled,
            failed,
        );
        if result.is_err() {
            if let Some(image) = build.white {
                let _ = renderer.port_remove(2, image);
            }
            if let Some(tree) = build.tree {
                let _ = renderer.ui_tree_remove(tree);
            }
            // Image and sampler IDs are issued monotonically by this Port.
            let mut ids: Vec<_> = build.images.into_values().map(|(id, _)| id).collect();
            ids.sort_unstable();
            for id in ids.into_iter().rev() {
                let _ = renderer.port_remove(2, id);
            }
        }
        result
    })
}

pub(super) struct ChangerCards {
    parent: u32,
    count: u8,
    reorder_start_ms: Option<u32>,
    digits: u32,
    icons: [u32; 2],
}

impl HudRenderer {
    pub(crate) fn set_school_cards(&mut self, lesson: &crate::lessons::Session) {
        if let Some(cards) = self.ui.as_mut().and_then(|ui| ui.changer_cards.first_mut()) {
            if let Some(count) = lesson.changer_count() {
                cards.count = count;
                cards.reorder_start_ms = lesson.reorder_start_ms();
            }
        }
    }
}

fn build_ui_hud(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    session: u32,
    modern_layout: bool,
    vehicle: &VehicleDashboard<'_>,
    participant_names: &[String],
    diagnostics: bool,
    build: &mut UiBuild,
    disabled: &BTreeSet<RoomPart>,
    failed: &mut Option<RoomPart>,
) -> Result<UiHud, String> {
    let pack = client.resource_version()?.to_owned();
    let enabled = |part| !disabled.contains(&part);
    let observer = vehicle.observer && client.is_p3563() && enabled(RoomPart::Stage);
    let tachometer = vehicle.path.filter(|_| !observer);
    let school_limit_ms = vehicle
        .school
        .filter(|c| c.p3563_school() || !c.hide_timer)
        .and_then(|c| c.limit_ms)
        .filter(|&ms| ms > 0);
    let duel = vehicle
        .school
        .is_some_and(|c| c.kind == crate::lessons::Kind::OutRun);
    // Recorded knockout rivals have their own rows alongside the local driver.
    let knockout = client.is_p3563() && vehicle.story.is_some_and(|m| m.report.kind == "KnockOut");
    let roster = knockout
        || vehicle.has_live_peers
        || duel
        || vehicle
            .school
            .is_some_and(|c| c.kind == crate::lessons::Kind::Ranked)
        || vehicle.story.is_some_and(|m| !m.actors.is_empty());
    let final_mode = vehicle.room_mode.filter(|_| client.is_p3563());
    let speed_ui = !vehicle.observer
        && vehicle.school.is_none()
        && vehicle.story.is_none()
        && final_mode.is_some_and(crate::RaceMode::is_grid_speed)
        && crate::host::bootstrap::pack_content_switch(client, "IngameUIOnOff")?.unwrap_or(false);
    let art = if pack == "p2626" {
        VehicleHudArt::p2626(tachometer)
    } else if modern_layout {
        VehicleHudArt::modern(tachometer, vehicle.item_slot, vehicle.boost_gauge)
    } else {
        VehicleHudArt::default()
    };
    let stage = if observer {
        Some(RoomHudStage::Observer)
    } else {
        final_mode
            .filter(|_| enabled(RoomPart::Stage))
            .and_then(room_hud_stage)
    };
    let art = art
        .with_race_roster(roster)
        .with_story_actions(vehicle.story.is_some())
        .with_room_stage(stage)
        .with_item_mode(vehicle.item_mode);
    // A mission deadline and the ordinary lap digits are independent.
    let modern_school = vehicle.school.is_some_and(|c| c.p3563_school());
    let modern_story = vehicle.story.is_some() && client.is_p3563();
    let art = if let Some(course) = vehicle.school {
        art.with_mission_actions(duel && !modern_school)
            .with_hidden_timer(modern_school && course.hide_timer)
    } else if modern_story {
        art.with_mission_actions(false)
    } else {
        art
    };
    let mut slot_item_ids = available_slot_items(client)?;
    if vehicle.animal_icon.is_some() && !slot_item_ids.contains(&31) {
        slot_item_ids.push(31);
    }
    let (mut windows, mut opening) = OpeningWindows::load(client, vehicle.opening_tunes)?;
    const SWAP_TEMPLATE: &str = "stage_/speedIndiGame/slotChanger.bml";
    const CHANGE_TEMPLATE: &str = "stage_/speedIndiGame/itemChanger.bml";
    let item_cards = !observer && final_mode.is_some_and(crate::RaceMode::is_item);
    let team_swap = !observer && final_mode == Some(crate::RaceMode::SpeedTeam);
    let story_swap = modern_story
        && vehicle
            .story
            .and_then(|m| m.items.as_ref())
            .is_some_and(|items| !items.attack);
    let mut templates = Vec::new();
    if item_cards || team_swap || story_swap {
        // Local rooms have no account card balance. Mount the enabled
        // category indicators anyway, just as for AI item missions.
        for (path, switch) in [
            (SWAP_TEMPLATE, "itemCatSlotChanger"),
            (CHANGE_TEMPLATE, "itemCatItemChanger"),
        ] {
            if (item_cards || path == SWAP_TEMPLATE)
                && crate::host::bootstrap::pack_content_switch(client, switch)?.unwrap_or(false)
            {
                templates.push(path);
            }
        }
    } else if let Some(course) = vehicle.school.filter(|c| c.p3563_school()) {
        use crate::lessons::Kind;
        match course.kind {
            Kind::Swap => templates.push(SWAP_TEMPLATE),
            Kind::ChangeItem => templates.push(CHANGE_TEMPLATE),
            _ => {}
        }
    }
    let mut card_nodes = Vec::new();
    for path in templates {
        use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr};
        let (_, mut window) = load_bml_xml(client, &[path.into()])?
            .ok_or_else(|| format!("Missing changer display {path}"))?;
        set_xml_attr(&mut window, "name", "openkartChanger");
        // Both templates use identical child names under the item container.
        let mut names = ["changerNum", "keyDisp", "exist"];
        if path == CHANGE_TEMPLATE {
            for (name, unique) in names
                .iter_mut()
                .zip(["changeCount", "changeKey", "changeIcon"])
            {
                let child = find_xml_mut(&mut window, name)
                    .ok_or_else(|| format!("Missing {name} in {path}"))?;
                set_xml_attr(child, "name", unique);
                *name = unique;
            }
        }
        card_nodes.push(names);
        windows.push(window);
    }
    let story_start = windows.len();
    if let Some(mission) = vehicle.story {
        windows.extend(crate::story::hud::windows(client, mission)?);
    }
    if school_limit_ms.is_some() {
        windows.push(crate::story::hud::mission_timer(client)?);
    }
    let base = windows.len();
    let mut groups = Vec::new();
    if let Some(mode) = final_mode {
        if enabled(RoomPart::Names) {
            windows.push(
                podium_names::window(client, participant_names.len() + 1)
                    .inspect_err(|_| *failed = Some(RoomPart::Names))?,
            );
            groups.push((RoomPart::Names, windows.len()));
        }
        if enabled(RoomPart::Results) {
            windows.push(
                results::window(client, mode, participant_names.len() + 1)
                    .inspect_err(|_| *failed = Some(RoomPart::Results))?,
            );
            groups.push((RoomPart::Results, windows.len()));
        }
        if enabled(RoomPart::Notices) {
            windows.extend(
                room_notice::room_windows(client, speed_ui)
                    .inspect_err(|_| *failed = Some(RoomPart::Notices))?,
            );
            groups.push((RoomPart::Notices, windows.len()));
        }
    }
    let mut standalone_team_boost = false;
    if enabled(RoomPart::TeamBoost)
        && !vehicle.item_mode
        && !observer
        && final_mode == Some(crate::RaceMode::SpeedTeam)
    {
        if let Some(window) = team_boost::window(client, tachometer)
            .inspect_err(|_| *failed = Some(RoomPart::TeamBoost))?
        {
            standalone_team_boost = true;
            windows.push(window);
            groups.push((RoomPart::TeamBoost, windows.len()));
        }
    }
    let mut compile = |end: usize, use_stage: bool| {
        vehicle_document(
            &windows[..end],
            client,
            &pack,
            modern_layout,
            tachometer,
            participant_names.len(),
            vehicle.nine_faces,
            if use_stage {
                art
            } else {
                art.with_room_stage(None)
            },
            &slot_item_ids,
        )
    };
    let mut doc = compile(windows.len(), stage.is_some()).inspect_err(|_| {
        if final_mode.is_some() {
            *failed = room_document_failure(base, &groups, stage.is_some(), |end, use_stage| {
                compile(end, use_stage).is_ok()
            });
        }
    })?;
    if standalone_team_boost {
        doc.roots.push(team_boost::ROOT.into());
    }
    if let Some(icon) = vehicle.animal_icon {
        openkart_race_hud::assets::prefer_animal_booster(&mut doc.images, icon);
    }
    if let Some(mission) = vehicle.story {
        if client.is_p872() {
            doc.roots.push("stage_/challengeItem".into());
        }
        if mission.report.collision_limit.is_some() {
            doc.roots.push("stage_/common/icon".into());
        }
        if mission.report.kind.starts_with("ItemAttack") {
            doc.roots.push("stage_/snItemAttackGame".into());
        }
    }
    if diagnostics {
        eprintln!(
            "capture {pack} HUD tachometer={} slot={} boost={}",
            tachometer.unwrap_or("stage_/speedIndiGame/tachometer.bml"),
            doc.images
                .iter()
                .find(|image| image.token == "openkart_slot_frame")
                .and_then(|image| image.candidates.first())
                .map(String::as_str)
                .unwrap_or_default(),
            doc.solo_boost_template.unwrap_or(if vehicle.item_mode {
                "off"
            } else if vehicle.boost_gauge == "ht" {
                "ht"
            } else {
                "integrated"
            }),
        );
    }
    let region = client.region().to_owned();
    let pack_region = client.pack_region().to_owned();
    let pause_text_sources =
        doc.bind_pause_text(&region, &pack_region, |paths| load_bml_xml(client, paths))?;
    if diagnostics {
        eprintln!("capture pause text region={region} sources={pause_text_sources:?}");
    }
    let show_rows = doc.has_rank_rows;
    let mut knockout_names = if knockout && show_rows {
        knockout_rank_names(client, participant_names).unwrap_or_else(|error| {
            eprintln!("{pack}: {error}. Keeping the original rank labels.");
            Vec::new()
        })
    } else {
        Vec::new()
    };
    let fonts = load_hud_fonts(client, modern_layout, show_rows)
        .map_err(|err| format!("HUD fonts in {}: {err}", client.directory().display()))?;
    if let Err(error) = doc.bind_pause_text_fonts(&fonts) {
        eprintln!(
            "{}: {error}. Use arrow keys and Enter to choose a pause action.",
            client.directory().display()
        );
    }

    if !windows.is_empty() {
        opening.bind(&mut doc.source, &fonts)?;
        doc.roots.push("gui_/windowTemplate".into());
    }
    let room_tokens = doc.asset_tokens.len();
    let results = final_mode
        .filter(|_| enabled(RoomPart::Results))
        .map(|mode| results::Bindings::bind(client, &mut doc, mode, vehicle.kart_items_by_seat))
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::Results))?;
    let podium_names = final_mode
        .filter(|_| enabled(RoomPart::Names))
        .map(|_| {
            podium_names::Bindings::bind(
                &mut doc,
                &fonts,
                vehicle.primary_slot,
                vehicle.driver_name,
                participant_names,
            )
        })
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::Names))?;
    let room_notices = final_mode
        .filter(|_| enabled(RoomPart::Notices))
        .map(|_| room_notice::Bindings::bind(&mut doc, &fonts))
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::Notices))?;
    // Binding adds team badges and dialog button states after the document
    // classified its sources. Missing decorative art must stay optional at draw time.
    doc.optional_sources.extend(
        doc.asset_tokens[room_tokens..]
            .iter()
            .map(|token| token.to_ascii_lowercase())
            .filter(|token| !doc.required_sources.contains_key(token)),
    );
    let mut observer_nodes = Vec::new();
    let mut rank_team_nodes = Vec::new();
    if show_rows {
        let mut labels = format!(
            "{}{}0123456789:-{}",
            vehicle.driver_name,
            participant_names.join(""),
            results.as_ref().map_or("", |v| v.retire.as_str())
        );
        if let Some(bindings) = &results {
            labels.push_str(&bindings.reward_glyphs);
            for name in bindings.kart_names.iter().flatten() {
                labels.push_str(name);
            }
        }
        for row in doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD nodes")?
        {
            if let Some(slot) = openkart_race_hud::document::row_attr(row, "observerSeat") {
                observer_nodes.push((
                    slot.parse::<usize>().map_err(|_| "Bad observer seat")?,
                    row["id"].as_u64().ok_or("Missing observer marker")? as u32,
                ));
            }
            if let Some(slot) = openkart_race_hud::document::row_attr(row, "rankTintSlot") {
                let index = slot
                    .parse::<usize>()
                    .map_err(|_| "Invalid rank tint slot")?;
                let node = row["id"].as_u64().ok_or("Missing tint node")? as u32;
                rank_team_nodes.push((index, node));
                if let Some(Some(color)) = vehicle.rank_colors.get(index) {
                    let [a, r, g, b] = color.to_be_bytes();
                    row["attrs"]
                        .as_array_mut()
                        .ok_or("Missing rank attributes")?
                        .push(json!(["hudTint", format!("{a} {r} {g} {b}")]));
                }
                if openkart_race_hud::document::row_attr(row, "name") == Some("spot") {
                    if let Some(label) =
                        index.checked_sub(1).and_then(|i| knockout_names.get_mut(i))
                    {
                        let tint = openkart_race_hud::document::row_attr(row, "hudTint")
                            .unwrap_or("255 255 255 255");
                        label.spot = Some((node, tint.to_owned()));
                    }
                }
                continue;
            }
            let Some(key) = openkart_race_hud::document::row_attr(row, "name") else {
                continue;
            };
            let text = if let Some(slot) = key.strip_prefix("openkartRiderName") {
                let slot: usize = slot.parse().map_err(|_| "Invalid rider slot")?;
                // Include every glyph needed when the same label changes in place.
                if let Some(label) = slot.checked_sub(1).and_then(|i| knockout_names.get(i)) {
                    &label.omitted
                } else {
                    std::iter::once(vehicle.driver_name)
                        .chain(participant_names.iter().map(String::as_str))
                        .nth(slot)
                        .unwrap_or_default()
                }
            } else if key.starts_with("final.") && row["kind"] == "Label" {
                &labels
            } else if key.starts_with("openkartRiderRank") {
                "12345678"
            } else {
                continue;
            };
            if row["kind"] == "CharPanel" {
                continue;
            }
            let result_label = key.starts_with("final.");
            if let Err(error) = bind_rank_label(row, &fonts, text, diagnostics) {
                if !result_label {
                    return Err(error);
                }
                eprintln!("{pack}: {error}");
            }
        }
    }
    let story = crate::story::hud::Panels::bind(&mut doc.source, &fonts, client)?;
    let scan_rows = scanner::bind(&doc.source)?;
    let mut assets_map = serde_json::Map::new();
    for image in &doc.images {
        let result =
            resolve_explicit_image_into(renderer, client, build, &image.token, &image.candidates);
        if let Some((_, [w, h])) = resolve(
            image.requirement,
            &pack,
            image.token.as_str(),
            &image.candidates.join(" | "),
            result,
        )
        .map_err(|err| err.to_string())?
        {
            assets_map.insert(
                image.token.to_owned(),
                json!({"id": image.token.as_str(), "width": w, "height": h}),
            );
        }
    }
    let uploaded_images = &mut build.images;
    for token in &doc.asset_tokens {
        if doc
            .images
            .iter()
            .any(|image| image.token.as_str() == token.as_str())
            || assets_map.contains_key(token)
        {
            continue;
        }
        let result = resolve_pack_image_into(renderer, client, &doc.roots, uploaded_images, token);
        let resolved = match doc.required_sources.get(&token.to_ascii_lowercase()) {
            Some(source) => Some(
                source
                    .resolve(&pack, result)
                    .map_err(|err| err.to_string())?,
            ),
            None => resolve(
                Requirement::Optional,
                &pack,
                "authored UI source",
                token,
                result,
            )
            .map_err(|err| err.to_string())?,
        };
        if let Some((_, [w, h])) = resolved {
            assets_map.insert(token.clone(), json!({"id": token, "width": w, "height": h}));
        }
    }
    if let Some(path) =
        tachometer.filter(|path| modern_layout && path.starts_with("gui_/tachometer/"))
    {
        upload_dashboard_aliases(
            renderer,
            &mut doc.source,
            path,
            &mut assets_map,
            uploaded_images,
            diagnostics,
        )?;
    }
    if let Some(mission) = vehicle.story {
        story.verify(mission, &windows[story_start..base], &assets_map)?;
    }
    doc.source["resources"]["assets"] = Value::Object(assets_map);
    let finish = doc.pack_nodes.finish_nodes();
    for action in [doc.overlay_nodes.countdown, finish.banner, finish.record]
        .into_iter()
        .flatten()
        .chain(doc.lap_action_nodes.values().copied())
    {
        let nodes = doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD rows")?;
        let panel_ids = nodes
            .iter()
            .find(|row| row["id"] == action)
            .and_then(|row| row["children"].as_array())
            .ok_or("Missing action panels")?
            .clone();
        for row in nodes {
            if panel_ids.contains(&row["id"]) {
                let Some(pack) = openkart_race_hud::document::row_attr(row, "panelAnimPack") else {
                    if matches!(row["kind"].as_str(), Some("TonPanel" | "TonCharPanel")) {
                        return Err("Missing action panel animation".into());
                    }
                    continue;
                };
                let path = format!("gui_/winmation/{pack}.bml");
                let (_, animation) = load_bml_xml(client, std::slice::from_ref(&path))?
                    .ok_or_else(|| format!("Missing action animation {path}"))?;
                row["meta"]["panelAnimation"] = animation;
            }
        }
    }
    let tree_id = renderer
        .ui_tree_create_desktop(&doc.source.to_string())
        .map_err(msg)?;
    build.tree = Some(tree_id);
    if diagnostics {
        eprintln!(
            "capture HUD display nodes {:?} pauseButtons={:?} finish={finish:?}",
            doc.presentation_nodes, doc.pause_buttons
        );
    }

    let white_image = renderer
        .port_image(
            1,
            1,
            &[1001, 1001, 1006, 1006],
            &[255, 255, 255, 255],
            false,
        )
        .map_err(msg)?;

    build.white = Some(white_image);
    let minimap_bounds = resolve_hud_node_bounds(
        renderer,
        tree_id,
        doc.minimap_node,
        &doc.minimap_ancestors,
        doc.logical_size,
    )
    .map_err(|err| format!("{pack} HUD minimap [{}]: {err}", doc.stage_path))?;
    let classic_rank_list = match &doc.classic_rank_list {
        Some((node, ancestors)) if pack == "p872" => {
            resolve_hud_node_bounds(renderer, tree_id, Some(*node), ancestors, doc.logical_size)?
        }
        _ => None,
    };
    let classic_rank_digit = if classic_rank_list.is_some() {
        resolve_hud_node_bounds(
            renderer,
            tree_id,
            doc.pack_nodes.classic_rank,
            &doc.classic_rank_digit_ancestors,
            doc.logical_size,
        )?
    } else {
        None
    };
    let classic_rank_group = doc
        .classic_rank_list
        .as_ref()
        .and_then(|(node, ancestors)| {
            doc.screen_groups
                .iter()
                .find(|meta| meta.node == *node || ancestors.contains(&meta.node))
                .map(|meta| meta.node)
        });
    let groups = resolve_hud_groups(
        renderer,
        tree_id,
        &doc.screen_groups,
        doc.logical_size,
        &pack,
        &doc.stage_path,
    )?;
    let dashboard = if tachometer.is_some() {
        openkart_race_hud::dashboard::Dashboard::bind(
            &doc.source,
            tachometer,
            &renderer.ui_tree_geometry(tree_id).map_err(msg)?,
        )?
    } else {
        None
    };
    let rank_exceed = if vehicle.rank_exceed.contains(&true) {
        team_exceed::bind(&doc.source, vehicle.rank_exceed)
    } else {
        Vec::new()
    };
    let mut rank_sizes = BTreeMap::new();
    let rank_board = if show_rows {
        Some(bind_rank_board(
            &doc,
            vehicle.driver_name,
            participant_names,
            modern_layout,
            classic_rank_list,
            &mut rank_sizes,
            |row| {
                renderer
                    .ui_tree_rectangle(
                        tree_id,
                        row,
                        &[0., 0., doc.logical_size[0], doc.logical_size[1]],
                        "",
                    )
                    .map_err(msg)
            },
        )?)
    } else {
        None
    };
    let style = HudStyle::from_modern_layout(modern_layout);
    let mut hud = RaceHud::new(style, doc.pack_nodes, doc.overlay_nodes, groups);
    hud.set_combined_lap(doc.combined_lap);
    hud.set_time_trial_panel(!modern_school && !modern_story);
    if vehicle.story.is_some_and(|m| m.nine_seat_hud) {
        hud.set_rank_number_limit(8);
    }
    if let Some(mut dashboard) = dashboard {
        dashboard.set_item_mode(vehicle.item_mode);
        hud.bind_dashboard(dashboard);
    }
    if let Some(template) = doc.solo_boost_template {
        let boost = openkart_race_hud::retained_boost::RetainedNineBoost::bind_template(
            &doc.source,
            template,
            &renderer.ui_tree_geometry(tree_id).map_err(msg)?,
        )?
        .ok_or_else(|| format!("{template}: authored solo boost nodes are missing"))?;
        if diagnostics {
            eprintln!("capture retained boost template={template}");
        }
        hud.bind_retained_boost(boost);
    }
    let team_boost = standalone_team_boost
        .then(|| {
            team_boost::Bindings::bind(
                &doc.source,
                &renderer.ui_tree_geometry(tree_id).map_err(msg)?,
            )
        })
        .transpose()
        .inspect_err(|_| *failed = Some(RoomPart::TeamBoost))?;
    hud.slot_definitions = doc.slots;
    hud.slot_style = doc.slot_style;
    let layout = DisplayLayout::from_metrics([1, 1], 1.0, doc.logical_size, true);

    let panels = panels::Panels::load(
        renderer,
        client,
        session,
        &doc.source,
        tachometer,
        tree_id,
        doc.logical_size,
    )?;
    let dashboard_source = tachometer.map(|path| {
        let nodes: Vec<_> = doc.source["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| {
                openkart_race_hud::document::row_attr(row, "hudSourceTemplate") == Some(path)
            })
            .collect();
        json!({"nodes": nodes}).to_string()
    });
    Ok(UiHud {
        #[cfg(test)]
        test_finish: finish,
        #[cfg(test)]
        test_nodes: doc.source["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| {
                use openkart_race_hud::document::row_attr;
                let name = row_attr(row, "name")?;
                if name != "digit"
                    && !name.starts_with("story")
                    && !name.starts_with("openkartSlot")
                {
                    return None;
                }
                Some((
                    name.to_string(),
                    (
                        row["id"].as_u64()? as u32,
                        row_attr(row, "visible") != Some("false"),
                    ),
                ))
            })
            .collect(),
        story,
        school_limit_ms,
        changer_cards: card_nodes
            .into_iter()
            .map(|[digits, key, icon]| {
                Ok(ChangerCards {
                    parent: hud_node(&doc.source, "item")?,
                    count: 0,
                    reorder_start_ms: None,
                    digits: hud_node(&doc.source, digits)?,
                    icons: [hud_node(&doc.source, key)?, hud_node(&doc.source, icon)?],
                })
            })
            .collect::<Result<_, String>>()?,
        panels,
        dashboard_source,
        dashboard_clock: None,
        opening,
        node_values: Default::default(),
        manual_dual_boost: vehicle.manual_dual_boost,
        tree_id,
        lap_action_nodes: doc.lap_action_nodes,
        active_lap_action: None,
        minimap_bounds,
        minimap_physical: None,
        classic_rank_list,
        classic_rank_digit,
        classic_rank_group,
        classic_rank_offset: 0.,
        classic_rider_y: 0.,
        rank_sizes,
        rank_board,
        knockout_names,
        results,
        podium_names,
        team_boost,
        room_notices,
        speed_ui: speed_ui.then(|| speed_ui::Bindings::bind(&doc.source)),
        observer_nodes,
        rank_team_nodes,
        rank_exceed,
        scan_rows,
        rank_layout: openkart_race_hud::rank::BoardLayout::live(),
        logical_size: doc.logical_size,
        pack,
        stage_path: doc.stage_path,
        optional_sources: doc.optional_sources,
        required_sources: doc.required_sources,
        roots: doc.roots,
        fonts,
        white_image,
        uploaded_images: std::mem::take(uploaded_images),
        pickup_images: std::mem::take(&mut build.pickup_images),
        text_images: TextImages::default(),
        version: 0,
        barriers: 0,
        pause_interaction: [0; 3],
        room_notice_interaction: [0; 3],
        hud,
        presentation_nodes: doc.presentation_nodes,
        pause_buttons: doc.pause_buttons,
        layout,
    })
}

mod text_images;
pub(super) use text_images::TextImages;

struct PackUiAssetHost<'a, 'b> {
    renderer: &'a mut BevyRenderer,
    client: &'a mut Client<'b>,
    roots: &'a [String],
    pack: &'a str,
    optional_sources: &'a BTreeSet<String>,
    required_sources: &'a BTreeMap<String, openkart_race_hud::assets::AuthoredSource>,
    uploaded_images: &'a mut HashMap<String, (u32, [u32; 2])>,
}

impl PackUiAssetHost<'_, '_> {
    fn resolve_image(&mut self, token: &str) -> Result<Option<(u32, [u32; 2])>, String> {
        let requirement = if self.optional_sources.contains(&token.to_ascii_lowercase()) {
            Requirement::Optional
        } else {
            Requirement::Required
        };
        let result = resolve_pack_image_into(
            self.renderer,
            self.client,
            self.roots,
            self.uploaded_images,
            token,
        );
        if let Some(source) = self.required_sources.get(&token.to_ascii_lowercase()) {
            return source
                .resolve(self.pack, result)
                .map(Some)
                .map_err(|err| err.to_string());
        }
        resolve(
            requirement,
            self.pack,
            "NativeUI image source",
            token,
            result,
        )
        .map_err(|err| err.to_string())
    }
}

enum RequestRound {
    Converged { version: u32, barriers: u32 },
    Fulfilled { pending: usize },
}

/// Runs the bounded UI frame / asset request convergence loop, returning an
/// explicit error if pending requests fail to converge within `max_rounds`.
fn run_request_convergence<F>(max_rounds: usize, mut run_round: F) -> Result<(u32, u32), String>
where
    F: FnMut(bool) -> Result<RequestRound, String>,
{
    let mut last_pending = 0usize;
    for round in 0..=max_rounds {
        match run_round(round < max_rounds)? {
            RequestRound::Converged { version, barriers } => return Ok((version, barriers)),
            RequestRound::Fulfilled { pending } => last_pending = pending,
        }
    }
    Err(format!(
        "UI asset requests did not converge after {max_rounds} iterations ({last_pending} pending)"
    ))
}

pub(super) struct KnockoutName {
    omitted: String,
    spot: Option<(u32, String)>,
    pub(super) retired: bool,
}

fn knockout_rank_names(
    client: &mut Client<'_>,
    names: &[String],
) -> Result<Vec<KnockoutName>, String> {
    use openkart_race_hud::pause_menu::{locale, string_bag_text};
    let (_, bag) = load_bml_xml(client, &["etc_/baseStringBag.xml".into()])?
        .ok_or("Missing base string bag")?;
    let pattern = string_bag_text(
        &bag,
        "#sb(omissionFmt)",
        locale(client.region(), client.pack_region()),
    )
    .or_else(|| string_bag_text(&bag, "#sb(omissionFmt)", client.pack_region()))
    .filter(|pattern| pattern.contains("%s"))
    .ok_or("Missing knockout name format")?;
    Ok(names
        .iter()
        .map(|name| KnockoutName {
            omitted: pattern.replacen("%s", name, 1),
            spot: None,
            retired: false,
        })
        .collect())
}

#[cfg(test)]
impl HudRenderer {
    pub(crate) fn rank_spot_tint(&self, slot: usize) -> Option<&str> {
        let ui = self.ui.as_ref()?;
        let (node, _) = ui.knockout_names.get(slot.checked_sub(1)?)?.spot.as_ref()?;
        ui.node_values
            .attrs
            .get(&(*node, "hudTint"))
            .map(String::as_str)
    }

    pub(crate) fn rank_name(&self, slot: usize) -> Option<&str> {
        let ui = self.ui.as_ref()?;
        let node = ui.rank_board.as_ref()?.rows.get(slot)?.name?;
        ui.node_values
            .attrs
            .get(&(node, "displayText"))
            .map(String::as_str)
    }
}

fn bind_rank_label(
    row: &mut Value,
    fonts: &FontBank,
    text: &str,
    diagnostics: bool,
) -> Result<(), String> {
    let key = openkart_race_hud::document::row_attr(row, "name").ok_or("Missing label name")?;
    let font = openkart_race_hud::document::row_attr(row, "textRender")
        .ok_or_else(|| format!("HUD label {key} has no textRender"))?;
    let metrics = fonts.text_metrics(font, text).ok_or_else(|| {
        format!("HUD label {key}: font {font:?} unavailable, missing glyph or oversized text")
    })?;
    if diagnostics {
        eprintln!("capture roster {key} font={font}");
    }
    row["meta"]["font"] = metrics;
    let attrs = row["attrs"]
        .as_array_mut()
        .ok_or("Missing rider label attributes")?;
    attrs.retain(|a| a[0] != "literalText");
    attrs.push(json!(["literalText", "true"]));
    Ok(())
}

fn hud_node(source: &Value, name: &str) -> Result<u32, String> {
    source["nodes"]
        .as_array()
        .ok_or("Missing HUD nodes")?
        .iter()
        .find(|row| openkart_race_hud::document::row_attr(row, "name") == Some(name))
        .and_then(|row| row["id"].as_u64())
        .map(|id| id as u32)
        .ok_or_else(|| format!("Missing HUD node {name}"))
}

fn bind_rank_board(
    doc: &openkart_race_hud::document::HudUiDocument,
    driver_name: &str,
    participant_names: &[String],
    modern_layout: bool,
    classic_rank_list: Option<[f64; 4]>,
    rank_sizes: &mut BTreeMap<u32, [f64; 2]>,
    mut rectangle: impl FnMut(u32) -> Result<Vec<f64>, String>,
) -> Result<openkart_race_hud::rank::Board, String> {
    let node = |name: &str| hud_node(&doc.source, name);
    use openkart_race_hud::rank::{Binding, Board};
    let rows = std::iter::once(driver_name)
        .chain(participant_names.iter().map(String::as_str))
        .enumerate()
        .map(|(slot, name)| {
            let portrait = !modern_layout && slot == 0;
            let row = node(&format!("openkartRiderRow{slot}"))?;
            let rect = rectangle(row)?;
            let [_, _, width, height, ..] = rect[..] else {
                return Err("Invalid rider row".into());
            };
            rank_sizes.insert(row, [width, height]);
            Ok::<_, String>(Binding {
                id: slot.to_string(),
                height,
                row,
                rank: modern_layout
                    .then(|| node(&format!("openkartRiderRank{slot}")))
                    .transpose()?,
                name: (!portrait)
                    .then(|| node(&format!("openkartRiderName{slot}")))
                    .transpose()?,
                name_text: (!portrait).then(|| name.to_owned()),
                marker: None,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let gap = if let Some(list) = classic_rank_list {
        // Keep the normal spacing when possible. Reserve one portrait
        // height for warnings so even a long list stays above the mirror.
        let available =
            doc.logical_size[1] * MIRROR_TOP - list[1] - openkart_race_hud::rider_portrait::SIZE;
        let free = available - rows.iter().map(|row| row.height).sum::<f64>();
        (free / participant_names.len() as f64)
            .floor()
            .clamp(0., doc.classic_row_gap)
    } else if rows.len() >= 8 {
        // Keep the last name above the resting rear-view panel.
        0.
    } else {
        2.
    };
    let board = Board { rows, gap };
    board.validate()?;
    Ok(board)
}

fn patch_rank_board(
    board: openkart_race_hud::rank::BoardFrame,
    sizes: &BTreeMap<u32, [f64; 2]>,
    pending: &mut HashMap<(u32, &'static str), String>,
) {
    for patch in board.patches {
        if patch.attribute_name() == "text" {
            pending.insert((patch.node, "displayText"), patch.value.clone());
        }
        pending.insert((patch.node, patch.attribute_name()), patch.value);
    }
    for (node, [_, y]) in board.motions {
        let [width, height] = sizes[&node];
        pending.insert(
            (node, "windowRect"),
            format!("0 {y} {width} {}", y + height),
        );
    }
}

#[derive(Default)]
pub(super) struct HudNodeValues {
    attrs: HashMap<(u32, &'static str), String>,
    horizontal: HashMap<u32, f64>,
    score_roll: Option<results::ScoreRoll>,
    pending_attrs: HashMap<(u32, &'static str), String>,
}

impl HudNodeValues {
    fn submit(
        &mut self,
        mut horizontal: BTreeMap<u32, f64>,
        score_roll: Option<results::ScoreRoll>,
        fonts: &FontBank,
        commit: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        self.pending_attrs
            .retain(|key, value| self.attrs.get(key) != Some(value));
        horizontal.retain(|id, value| self.horizontal.get(id) != Some(value));
        let score_roll = score_roll.filter(|roll| Some(roll) != self.score_roll.as_ref());
        if self.pending_attrs.is_empty() && horizontal.is_empty() && score_roll.is_none() {
            return Ok(());
        }

        let mut rows = BTreeMap::<u32, Value>::new();
        for (&(id, key), value) in &self.pending_attrs {
            let row = rows.entry(id).or_insert_with(|| json!({"id": id}));
            match key {
                "displayText" | "layoutText" => row["metaPatch"][key] = json!(value),
                "guildText" => {
                    let font = ["outline16", "outline", "default"]
                        .into_iter()
                        .find_map(|font| fonts.text_metrics(font, value).map(|m| (font, m)));
                    if let Some((font, metrics)) = font {
                        row["attrsPatch"]["text"] = json!(value);
                        row["attrsPatch"]["textRender"] = json!(font);
                        row["metaPatch"]["displayText"] = json!(value);
                        row["metaPatch"]["font"] = metrics;
                    }
                }
                _ => row["attrsPatch"][key] = json!(value),
            }
        }
        for (&id, &offset) in &horizontal {
            let row = rows.entry(id).or_insert_with(|| json!({"id": id}));
            row["metaPatch"]["horizontal"] = json!(offset);
        }
        if let Some(roll) = &score_roll {
            for (id, glyphs) in roll.iter().flatten() {
                let row = rows.entry(*id).or_insert_with(|| json!({"id": id}));
                row["metaPatch"]["digitRoll"] = json!(glyphs);
            }
        }
        let rows: Vec<_> = rows.into_values().collect();
        commit(&json!({"nodes": rows}).to_string())?;
        self.attrs.extend(self.pending_attrs.drain());
        self.horizontal.extend(horizontal);
        self.score_roll = score_roll.or(self.score_roll);
        Ok(())
    }

    fn invalidate(&mut self) {
        self.attrs.clear();
        self.horizontal.clear();
        self.score_roll = None;
    }
}

// Independent of lap banners. Reconstruct the origin from the accepted
// frame so a late join or coalesced update samples the current digit.
fn patch_finish_count(
    id: u32,
    time: f64,
    elapsed: Option<u32>,
    pending: &mut HashMap<(u32, &'static str), String>,
) {
    pending.insert((id, "visible"), elapsed.is_some().to_string());
    if let Some(ms) = elapsed {
        let start = (time - f64::from(ms)).max(0.);
        pending.insert((id, "nativeControlStartMs"), start.to_string());
    }
}

impl UiHud {
    pub(super) fn update_lap_action(
        &mut self,
        renderer: &mut BevyRenderer,
        action: Option<(&str, f64)>,
    ) -> Result<(), String> {
        let next =
            action.and_then(|(name, start)| self.lap_action_nodes.get(name).map(|&id| (id, start)));
        if self.active_lap_action == next {
            return Ok(());
        }
        let mut rows = Vec::new();
        let previous = self
            .active_lap_action
            .filter(|old| next.is_none_or(|next| old.0 != next.0));
        if let Some((id, _)) = previous {
            rows.push(json!({"id": id, "attrsPatch": {"visible": "false"}}));
        }
        if let Some((id, start)) = next {
            rows.push(json!({"id": id, "attrsPatch": {"visible": "true", "nativeControlStartMs": start.to_string()}}));
        }
        renderer
            .ui_tree_patch(self.tree_id, &json!({"nodes": rows}).to_string())
            .map_err(msg)?;
        if let Some((id, _)) = previous {
            self.node_values.attrs.remove(&(id, "visible"));
        }
        if let Some((id, _)) = next {
            self.node_values.attrs.remove(&(id, "visible"));
            self.node_values.attrs.remove(&(id, "nativeControlStartMs"));
        }
        self.active_lap_action = next;
        Ok(())
    }

    pub(super) fn update(
        &mut self,
        renderer: &mut BevyRenderer,
        client: &mut Client<'_>,
        obs: &FrameObservation,
        presentation: HudPresentation,
        metrics: ViewportMetrics,
        total_laps: u32,
        gauge_full: bool,
        participant_progress: &ParticipantProgress,
        room: &crate::desktop::room::Results,
    ) -> Result<bool, String> {
        let dashboard_clock = DashboardClock::read(obs);
        let (reset, sample_dashboard, emit_edges) =
            dashboard_clock.sampling(self.dashboard_clock, presentation.timing.paused);
        if reset {
            self.node_values.invalidate();
            // Retry reuses the tree and panel views at the new race tick.
            if let Some(source) = &self.dashboard_source {
                renderer.ui_tree_patch(self.tree_id, source).map_err(msg)?;
            }
            self.panels.reset(renderer, dashboard_clock.tick)?;
            self.hud.reset();
            self.rank_layout = openkart_race_hud::rank::BoardLayout::live();
        }
        self.layout = results::display_layout(metrics, self.logical_size, room);
        let progress = participant_progress.standings(ProgressRow::primary(obs, presentation));
        let time = presentation.timing.time_ms;
        let board = self
            .rank_board
            .as_ref()
            .map(|board| {
                let rows: Vec<_> = progress
                    .iter()
                    .map(|(row, rank)| openkart_race_hud::rank::Row {
                        rank: f64::from(*rank),
                        finished: row.finish.is_some(),
                        out: row.out,
                    })
                    .collect();
                board.plan_ranked(&mut self.rank_layout, &rows, false, time, false)
            })
            .transpose()?;
        let input = HudInput {
            gauge_full,
            rank: progress[0].1,
            lap: participant_progress.observed_lap.unwrap_or(obs.lap),
            slot_lock: participant_progress.slot_lock,
            slot_reorder_start_ms: self.changer_cards.first().and_then(|c| c.reorder_start_ms),
            ..obs.hud_input(presentation, total_laps)
        };
        let dashboard = sample_dashboard.then(|| {
            let mut sample = obs.dashboard.clone();
            sample.manual = self.manual_dual_boost;
            sample
        });
        let plan = self.hud.plan_solo_sampled(
            input,
            dashboard.as_ref(),
            &self.layout,
            presentation,
            self.presentation_nodes,
            emit_edges,
        )?;
        self.minimap_physical = plan.minimap_rect;

        // Resolve overlapping HUD and rank updates before comparing values.
        // Later writes keep their original precedence within the frame.
        let pending = &mut self.node_values.pending_attrs;
        pending.clear();
        self.opening.update(obs, &self.layout, pending)?;
        if let Some(boost) = &self.team_boost {
            boost.patch(&obs.dashboard, presentation.screen_visible, pending)?;
        }
        scanner::patch(
            &self.scan_rows,
            participant_progress,
            &progress,
            presentation.screen_visible && !obs.finished,
            pending,
        );

        for patch in plan.patches {
            pending.insert((patch.node, patch.attribute_name()), patch.value);
        }
        if let Some(&id) = self.lap_action_nodes.get(FINISH_COUNT_ACTION) {
            patch_finish_count(id, time, room.finish_count_ms, pending);
        }
        for &(seat, id) in &self.observer_nodes {
            pending.insert(
                (id, "visible"),
                (room.observed_seat() == Some(seat)).to_string(),
            );
        }
        if let Some(board) = board {
            self.classic_rider_y = board.local_y;
            for gauge in &mut self.rank_exceed {
                gauge.patch(participant_progress, time as u32, reset, pending);
            }
            for &(row, node) in &self.rank_team_nodes {
                if let Some([r, g, b]) = participant_progress.rank_team_color(row) {
                    pending.insert((node, "hudTint"), format!("255 {r} {g} {b}"));
                }
            }
            patch_rank_board(board, &self.rank_sizes, pending);
            // Board rows keep their original names and move independently of slot order.
            if let Some(roster) = &self.rank_board {
                for (row, label) in roster.rows.iter().skip(1).zip(&self.knockout_names) {
                    if let Some((node, original)) = &label.spot {
                        let tint = if label.retired {
                            "255 128 128 128"
                        } else {
                            original.as_str()
                        };
                        let key = (*node, "hudTint");
                        if self.node_values.attrs.get(&key).map(String::as_str) != Some(tint) {
                            pending.insert(key, tint.to_owned());
                        }
                    }
                    if let (Some(node), Some(name)) = (row.name, &row.name_text) {
                        let text = if label.retired { &label.omitted } else { name };
                        if pending.contains_key(&(node, "text"))
                            || self.node_values.attrs.get(&(node, "text")) != Some(text)
                        {
                            pending.insert((node, "text"), text.clone());
                            pending.insert((node, "displayText"), text.clone());
                        }
                    }
                }
            }
        }
        if sample_dashboard {
            self.panels.advance(
                renderer,
                plan.dashboard_plays,
                f64::from(dashboard_clock.tick),
            )?;
        }
        let mut horizontal_by_node: BTreeMap<u32, f64> =
            plan.horizontal_offsets.into_iter().collect();
        for cards in &self.changer_cards {
            // The client positions the item container beside the active slot.
            // The two changer templates keep their own vertical offsets inside it.
            let slot = openkart_race_hud::gameplay_slot_rect(
                self.hud.slot_definitions,
                0,
                obs.slot_count as usize,
            );
            let x = slot.x + slot.width + 11.;
            let y = slot.y + 4.;
            pending.insert((cards.parent, "adjust"), format!("{x} {y}"));
            pending.insert((cards.digits, "text"), cards.count.to_string());
            for id in cards.icons {
                pending.insert((id, "enable"), (cards.count != 0).to_string());
            }
        }
        if let Some(limit) = self.school_limit_ms {
            self.story.update_clock(
                "RiderSchool",
                limit.saturating_sub(obs.elapsed_ms as u32),
                None,
            );
        }
        self.story
            .patch(&self.layout, pending, &mut horizontal_by_node);
        let score_roll = self.results.as_mut().and_then(|bindings| {
            if room.page().is_some() {
                pending.insert((bindings.root, "windowRect"), canvas_rect(&self.layout));
            }
            bindings.patch(room, pending, &mut horizontal_by_node)
        });
        if let Some(names) = &self.podium_names {
            names.patch(
                room,
                &participant_progress.rider_name_positions,
                &participant_progress.teams,
                &self.layout,
                pending,
            );
        }
        if let Some(bindings) = &self.room_notices {
            bindings.patch(room.notice, &self.layout, pending);
        }
        if let Some(ui) = &mut self.speed_ui {
            ui.patch(time as u32, reset || obs.finished, &self.layout, pending);
        }
        self.classic_rank_offset = self
            .classic_rank_group
            .and_then(|node| horizontal_by_node.get(&node).copied())
            .unwrap_or(0.);
        self.node_values
            .submit(horizontal_by_node, score_roll, &self.fonts, |patch| {
                renderer.ui_tree_patch(self.tree_id, patch).map_err(msg)?;
                Ok(())
            })?;
        if sample_dashboard {
            self.dashboard_clock = Some(dashboard_clock);
        }

        let frame = self.layout.frame();
        let tree_id = self.tree_id;
        let white_image = self.white_image;
        let roots = &self.roots;
        let fonts = &self.fonts;
        let uploaded_images = &mut self.uploaded_images;
        let text_images = &mut self.text_images;
        let mut fulfilled = BTreeSet::new();
        let interaction = if room.notice.is_some() {
            self.room_notice_interaction
        } else if presentation.pause_menu_visible {
            self.pause_interaction
        } else {
            [0; 3]
        };

        let (version, barriers) = run_request_convergence(MAX_REQUEST_ROUNDS, |can_resolve| {
            let status = renderer
                .ui_tree_frame(
                    tree_id,
                    presentation.timing.time_ms + room.age_ms,
                    &frame,
                    &interaction,
                    &[],
                )
                .map_err(msg)?;
            let version = status.get(1).copied().unwrap_or(0.0) as u32;
            let pending = status.get(2).copied().unwrap_or(0.0) as usize;
            let barriers = status.get(3).copied().unwrap_or(0.0) as u32;
            if pending == 0 {
                return Ok(RequestRound::Converged { version, barriers });
            }
            if !can_resolve {
                return Ok(RequestRound::Fulfilled { pending });
            }
            let req_text = renderer.ui_tree_requests(tree_id).map_err(msg)?;
            let reqs: Value =
                serde_json::from_str(&req_text).map_err(|e| format!("ui requests json: {e}"))?;
            let rows = reqs
                .as_array()
                .ok_or_else(|| "ui_tree_requests payload was not a JSON array".to_string())?;
            let mut responses = Vec::with_capacity(rows.len());
            let leased = renderer.ui_tree_leased_images(tree_id).map_err(msg)?;
            let free = renderer.port_free_image_slots().map_err(msg)?;
            text_images.trim(&leased, free, rows.len(), |id| {
                renderer.port_remove(2, id).map_err(msg)
            })?;
            let mut host = PackUiAssetHost {
                renderer,
                client,
                roots,
                pack: &self.pack,
                optional_sources: &self.optional_sources,
                required_sources: &self.required_sources,
                uploaded_images,
            };
            let checkpoint = text_images.checkpoint();
            let wave = (|| -> Result<(), String> {
                for row in rows {
                    let key = row["key"].as_str().ok_or("Missing UI request key")?;
                    if !fulfilled.insert(key.to_owned()) {
                        return Err(format!("Repeated HUD dependency {key:?}"));
                    }
                    let source = match row["kind"].as_str() {
                        Some("solid") => encode_solid_response(
                            key,
                            white_image,
                            row["style"].as_str().unwrap_or_default(),
                        )?,
                        Some("source") => {
                            // Absence belongs only to this tree's active descriptors.
                            // Read/decode/upload errors propagate and are retried.
                            match host
                                .resolve_image(row["source"].as_str().unwrap_or(key))
                                .map_err(|err| {
                                    format!("{} HUD draw [{}]: {err}", self.pack, self.stage_path)
                                })? {
                                Some((id, size)) => encode_source_response(key, id, size, [1.; 4]),
                                None => encode_source_response(key, white_image, [1, 1], [0.; 4]),
                            }
                        }
                        Some("textSource") => {
                            let image = text_images.resolve(
                                key,
                                &row["extra"],
                                fonts,
                                |[w, h], rgba| {
                                    host.renderer
                                        .port_image(w, h, &[1001, 1001, 1006, 1006], rgba, false)
                                        .map_err(msg)
                                },
                            )?;
                            if let Some((id, size)) = image {
                                encode_source_response(key, id, size, [1.; 4])
                            } else {
                                encode_source_response(key, white_image, [1, 1], [0.; 4])
                            }
                        }
                        other => return Err(format!("Unsupported desktop UI source {other:?}")),
                    };
                    responses.push(source);
                }
                host.renderer
                    .ui_tree_assets(tree_id, &Value::Array(responses).to_string(), &[], &[])
                    .map_err(msg)
            })();
            if let Err(error) = wave {
                text_images.rollback(checkpoint, |id| {
                    host.renderer.port_remove(2, id).map_err(msg)
                })?;
                return Err(error);
            }
            Ok(RequestRound::Fulfilled { pending })
        })?;

        let prepared = (|| {
            if text_images.over_budget() {
                let leased = renderer.ui_tree_leased_images(tree_id).map_err(msg)?;
                text_images.trim(&leased, 0, 0, |id| renderer.port_remove(2, id).map_err(msg))?;
            }
            self.panels.prepare(renderer, tree_id, version, &self.hud)
        })();
        if let Err(error) = prepared {
            let _ = renderer.ui_tree_discard(tree_id, version);
            return Err(error);
        }
        self.version = version;
        self.barriers = barriers;
        Ok(plan.request_gauge_full)
    }
}

fn pack_image_key(token: &str) -> String {
    token.trim().replace('\\', "/").to_ascii_lowercase()
}

fn pack_image_candidates(roots: &[String], token: &str) -> Vec<String> {
    let normalized = token.trim().replace('\\', "/");
    let mut candidates = Vec::new();
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.contains('/') {
        if std::path::Path::new(trimmed).extension().is_some() {
            candidates.push(trimmed.to_owned());
        } else {
            for ext in ["png", "dds", "tga"] {
                candidates.push(format!("{trimmed}.{ext}"));
            }
        }
    }
    for root in roots {
        if std::path::Path::new(trimmed).extension().is_some() {
            candidates.push(format!("{root}/{trimmed}"));
        } else {
            for ext in ["png", "dds", "tga"] {
                candidates.push(format!("{root}/{trimmed}.{ext}"));
            }
        }
    }
    candidates
}

fn resolve_pack_image_into(
    renderer: &mut BevyRenderer,
    client: &mut Client<'_>,
    roots: &[String],
    uploaded_images: &mut HashMap<String, (u32, [u32; 2])>,
    token: &str,
) -> Result<Option<(u32, [u32; 2])>, String> {
    let cache_key = pack_image_key(token);
    if cache_key.is_empty() {
        return Ok(None);
    }
    if let Some(&hit) = uploaded_images.get(&cache_key) {
        return Ok(Some(hit));
    }
    let candidates = pack_image_candidates(roots, token);
    let Some((path, bytes)) = client.find_ui(&candidates)? else {
        return Ok(None);
    };
    let (size, rgba) = decode_image(&path, &bytes).map_err(|err| format!("{path}: {err}"))?;
    let id = renderer
        .port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &rgba, false)
        .map_err(msg)?;
    uploaded_images.insert(cache_key, (id, size));
    Ok(Some((id, size)))
}

fn resolve_hud_node_bounds(
    renderer: &mut BevyRenderer,
    tree_id: u32,
    node: Option<u32>,
    ancestors: &[u32],
    logical_size: [f64; 2],
) -> Result<Option<[f64; 4]>, String> {
    let Some(target) = node else {
        return Ok(None);
    };
    let geometry = renderer.ui_tree_geometry(tree_id).map_err(msg)?;
    query_hud_bounds(&geometry, target, ancestors, logical_size, |id, parent| {
        renderer.ui_tree_rectangle(tree_id, id, parent, "")
    })
}

#[cfg(test)]
include!("ui/tests.rs");

// Observe the committed patches after the real tree has accepted them.
#[cfg(test)]
impl HudRenderer {
    pub(crate) fn school_swap_bounds(
        &self,
        renderer: &mut BevyRenderer,
    ) -> Result<[[f64; 4]; 6], String> {
        let ui = self.ui.as_ref().unwrap();
        let cards = ui.changer_cards.first().unwrap();
        let geometry = renderer.ui_tree_geometry(ui.tree_id).map_err(msg)?;
        let bounds = |node| {
            openkart_native_ui::host_tree::decode_geometry_bounds(&geometry, node)
                .unwrap_or_else(|| panic!("missing school HUD geometry for {node}"))
        };
        Ok([
            cards.icons[0],
            cards.icons[1],
            ui.test_nodes["openkartSlot0Frame"].0,
            ui.test_nodes["openkartSlot1Frame"].0,
            ui.test_nodes["openkartSlot0Item5"].0,
            ui.test_nodes["openkartSlot1Item13"].0,
        ]
        .map(bounds))
    }

    pub(crate) fn check_changer_hud(&self, obs: &FrameObservation, cards: &[u8]) {
        let ui = self.ui.as_ref().expect("missing HUD");
        let attr = |id, key| ui.node_values.attrs.get(&(id, key)).map(String::as_str);
        assert_eq!(ui.changer_cards.len(), cards.len());
        if !cards.is_empty() {
            for texture in ["changer", "time_num"] {
                assert!(
                    ui.uploaded_images.contains_key(&pack_image_key(texture)),
                    "{texture}"
                );
            }
            for (display, &count) in ui.changer_cards.iter().zip(cards) {
                let position = if obs.slot_count == 2 {
                    "209 28"
                } else {
                    "127 28"
                };
                assert_eq!(attr(display.parent, "adjust"), Some(position));
                assert_eq!(
                    attr(display.digits, "text"),
                    Some(count.to_string().as_str())
                );
                for id in display.icons {
                    assert_eq!(
                        attr(id, "enable"),
                        Some(if count > 0 { "true" } else { "false" })
                    );
                }
            }
        }
    }
    pub(crate) fn check_school_hud(
        &self,
        course: &crate::lessons::Course,
        obs: &FrameObservation,
        racers: usize,
        cards: Option<u8>,
    ) {
        let ui = self.ui.as_ref().expect("missing school HUD");
        let attr = |id, key| ui.node_values.attrs.get(&(id, key)).map(String::as_str);
        self.check_changer_hud(obs, cards.as_slice());
        let (digit, initial) = ui.test_nodes["digit"];
        assert_eq!(
            attr(digit, "visible").map_or(initial, |v| v == "true"),
            !course.hide_timer
        );
        let limit = course.limit_ms.filter(|ms| *ms > 0);
        assert_eq!(ui.test_nodes.contains_key("storyClock"), limit.is_some());
        if let Some(limit) = limit {
            let left = limit.saturating_sub(obs.elapsed_ms as u32);
            for (name, visible) in [
                ("storylefttime", left > 11000),
                ("storylefttimered", left <= 11000),
            ] {
                assert_eq!(
                    attr(ui.test_nodes[name].0, "visible"),
                    Some(if visible { "true" } else { "false" }),
                    "{name} {left}"
                );
                if visible {
                    for (unit, value) in [
                        ("min", left / 60000),
                        ("sec", left / 1000 % 60),
                        ("mil", left / 10 % 100),
                    ] {
                        let id = ui.test_nodes[&format!("{name}{unit}")].0;
                        assert_eq!(
                            attr(id, "text"),
                            Some(format!("{value:02}").as_str()),
                            "{name}{unit}"
                        );
                    }
                }
            }
        }
        if racers > 1 {
            let board = ui.rank_board.as_ref().expect("missing school standings");
            assert_eq!(board.rows.len(), racers);
            for row in &board.rows {
                let name = row.name_text.as_deref().unwrap();
                assert!(!name.is_empty());
                assert_eq!(attr(row.name.unwrap(), "text"), Some(name));
            }
        }
        if course.hide_minimap {
            assert!(self.minimap.is_none());
        }
        assert_eq!(
            ui.presentation_nodes
                .pause
                .and_then(|id| attr(id, "visible"))
                == Some("true"),
            obs.phase == 5 || self.school_retry_menu,
            "pause HUD"
        );
        use openkart_race_hud::finish::FinishOutcome::{BeatTarget, MissedTarget};
        self.check_mission_result(
            obs.phase == 3 && obs.finish_outcome == Some(BeatTarget),
            obs.finish_outcome == Some(MissedTarget),
        );
    }

    pub(crate) fn check_mission_result(&self, clear: bool, retire: bool) {
        let ui = self.ui.as_ref().expect("missing mission HUD");
        let finish = ui.test_finish;
        let shown = |id: Option<u32>| {
            id.and_then(|i| ui.node_values.attrs.get(&(i, "visible")))
                .map(String::as_str)
                == Some("true")
        };
        assert!(!shown(finish.panel) && !shown(finish.times) && !shown(finish.record));
        assert_eq!(shown(finish.banner), clear, "clear banner");
        let retiring = ui
            .active_lap_action
            .is_some_and(|(id, _)| Some(&id) == ui.lap_action_nodes.get("retire"));
        assert_eq!(retiring, retire, "retirement banner");
    }
}
