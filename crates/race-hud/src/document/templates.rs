//! Load authored templates and finish all XML rewrites before assigning node IDs.
use super::*;
use openkart_native_ui::host_tree::{
    expand_dialect_includes, hide_named, rename_dashboard_panels, reparent_minimap_into_screen,
};

pub(super) struct HudTemplates {
    pub root: Value,
    pub stage_path: String,
    pub layout: &'static str,
    pub roots: Vec<String>,
    pub frames_xml: Option<Value>,
    pub themed_legacy: bool,
    pub unified_legacy: bool,
    pub logical_size: [f64; 2],
    pub slot_frame: String,
    pub slots: SlotDefinitions,
    pub slot_style: SlotStyle,
    pub gauge_template: String,
    pub timing_template: Option<String>,
    pub solo_boost_template: Option<&'static str>,
    pub has_rank_rows: bool,
}

type LoadResult = Result<Option<(String, Value)>, String>;

pub(super) fn assemble(
    options: HudBuild<'_>,
    load: &mut impl FnMut(&[String]) -> LoadResult,
    bitmap_baked_labels: bool,
    tachometer: Option<&str>,
) -> Result<HudTemplates, Box<dyn std::error::Error>> {
    let HudBuild {
        modern_layout,
        early_monocoque,
        room_stage,
        art,
        ghost_count,
        slot_item_ids,
        ..
    } = options;
    let observer = options.observer();
    let mut load = |paths: &[String]| {
        load(paths).map(|asset| {
            asset.map(|(path, mut tree)| {
                label_template(&mut tree, &path);
                (path, tree)
            })
        })
    };
    let (mut slot_frame, slots) = load_slots(options, &mut load)?;
    let candidates = stage_candidates(modern_layout, room_stage);
    let (stage_path, mut root) = load(&candidates)?
        .ok_or_else(|| format!("required stage UI missing: {}", candidates.join(" | ")))?;
    let stage_folder = stage_path
        .rsplit_once('/')
        .map(|(d, _)| d.to_owned())
        .unwrap_or_default();
    let localized_legacy = !modern_layout
        && stage_path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with("stage_window@"));

    let mut roots = vec![stage_folder];
    let frame_candidates = frame_candidates(modern_layout, localized_legacy);
    let frames = load(&frame_candidates)?;
    let themed_legacy = localized_legacy
        && frames
            .as_ref()
            .is_some_and(|(path, _)| path.starts_with("gui_/revolution/"));
    let unified_legacy = localized_legacy
        && !themed_legacy
        && frames
            .as_ref()
            .is_some_and(|(_, xml)| has_frame(xml, "CaptionWindow"));
    let layout = if modern_layout {
        "Monocoque"
    } else if themed_legacy || unified_legacy {
        "Revolution2012"
    } else {
        "Classic2009"
    };
    let frames_xml = frames.map(|(path, xml)| {
        if let Some((dir, _)) = path.rsplit_once('/') {
            roots.push(dir.to_owned());
        }
        xml
    });
    let mut gauge_template = stage_path.clone();
    let mut solo_boost_template = None;
    let mut timing_template = None;
    if modern_layout {
        roots.push("stage_/speedIndiGame".into());
        roots.push("stage_/common".into());
        roots.push("gui_/tachometer".into());
        roots.push("gui_/monocoque".into());
        roots.push("gui_/frame".into());
        let screen = find_xml_mut(&mut root, "ScreenUI")
            .ok_or_else(|| format!("{stage_path}: required ScreenUI missing"))?;
        let children = screen["children"]
            .as_array_mut()
            .ok_or_else(|| format!("{stage_path}: invalid ScreenUI children"))?;
        if !observer {
            let mut tacho_paths = vec![
                "stage_/speedIndiGame/tachometer.bml".into(),
                "stage_/speedIndiGame/tachometer@zz.bml".into(),
            ];
            if let Some(path) = tachometer {
                tacho_paths = vec![path.to_owned()];
            }
            let (tacho_path, mut tacho) = load(&tacho_paths)?.ok_or_else(|| {
                format!(
                    "required tachometer UI missing: {}",
                    tacho_paths.join(" | ")
                )
            })?;
            if let Some(dir) = tacho_path.strip_suffix("/tacho.bml") {
                roots.insert(0, dir.to_owned());
            }
            if early_monocoque {
                if let Some(index) = p2626_slot_frame_index(&tacho_path) {
                    let path = "item/slot/slot_frameResource.bml";
                    let (_, frames) = load(&[path.into()])?
                        .ok_or_else(|| format!("required slot frames {path} missing"))?;
                    let texture = frames["children"]
                        .get(index)
                        .and_then(|frame| xml_attr(frame, "texture"))
                        .ok_or_else(|| format!("{path}: frame {index} has no texture"))?;
                    slot_frame = format!("item/slot/{texture}.png");
                }
            }
            gauge_template = tacho_path;
            rename_dashboard_panels(&mut tacho);
            let retained_nine = early_monocoque && find_xml_mut(&mut tacho, "sideEffect").is_some();
            children.push(tacho);
            solo_boost_template = if art.item_mode {
                None
            } else if retained_nine {
                Some(crate::retained_boost::NINE_SOLO_TEMPLATE)
            } else {
                art.solo_boost_template
            };
            if let Some(template) = solo_boost_template {
                let (_, boost) = load(&[template.into()])?
                    .ok_or_else(|| format!("Missing authored solo boost template {template}"))?;
                children.push(boost);
            }
            let board = modern_rank_board(ghost_count, || load(&[RANK_TEMPLATE.into()]))?;
            children.extend(board);
            let timing_paths = [
                "stage_/speedIndiGame/timeInfo@zz.bml".into(),
                "stage_/speedIndiGame/timeInfo.bml".into(),
            ];
            let (path, mut timing) = load(&timing_paths)?.ok_or_else(|| {
                format!("required timing UI missing: {}", timing_paths.join(" | "))
            })?;
            if art.hide_timer {
                set_xml_attr(&mut timing, "visible", "false");
            }
            timing_template = Some(path);
            children.push(timing);
        } else {
            // The observation stage supplies its own timer, hidden dashboard and rank list.
            // Resolve its external minimap through the shared race templates.
            children.retain(|node| xml_attr(node, "name") != Some("dashboard"));
            let map = root["children"]
                .as_array_mut()
                .and_then(|nodes| {
                    nodes
                        .iter_mut()
                        .find(|n| xml_attr(n, "file") == Some("minimap_observer"))
                })
                .ok_or("Missing observer minimap mount")?;
            *map = load(&["stage_/speedIndiGame/minimap_observer.bml".into()])?
                .ok_or("Missing observer minimap")?
                .1;
            set_xml_attr(map, "name", "minimap");
        }

        let actions = load_actions(options, &mut load)?;
        root["children"]
            .as_array_mut()
            .ok_or_else(|| format!("{stage_path}: invalid stage children"))?
            .push(actions);
    } else {
        roots.push("stage_/common".into());
        roots.push("stage/common".into());
        if let Some(path) = tachometer {
            let (path, mut tacho) = load(&[path.into()])?
                .ok_or_else(|| format!("required tachometer UI missing: {path}"))?;
            let dashboard = find_xml_mut(&mut root, "dashboard")
                .ok_or_else(|| format!("{stage_path}: dashboard slot missing"))?;
            rename_dashboard_panels(&mut tacho);
            *dashboard = tacho;
            if let Some((directory, _)) = path.rsplit_once('/') {
                roots.insert(0, directory.to_owned());
            }
            gauge_template = path;
        }
    }

    let mut root = expand_stage(layout, root, &roots, &mut load)?;
    // The first frame can be drawn before the dashboard receives a sample.
    // Walk expanded includes too, including repeated widget names.
    if art.item_mode {
        fn hide_charge(node: &mut Value) {
            if xml_attr(node, "name").is_some_and(crate::dashboard::is_charge_widget) {
                set_xml_attr(node, "visible", "false");
            }
            for child in node["children"].as_array_mut().into_iter().flatten() {
                hide_charge(child);
            }
        }
        hide_charge(&mut root);
    }

    let has_rank_rows = populate_rank_list(options, layout, &mut root, &mut roots, &mut load)?;
    set_initial_visibility(&mut root, modern_layout, early_monocoque);

    prepare_pause(
        options,
        bitmap_baked_labels,
        &stage_path,
        &mut root,
        &mut roots,
        &mut load,
    )?;

    let logical_size = if modern_layout || unified_legacy {
        [1024.0, 768.0]
    } else {
        [800.0, 600.0]
    };
    let slot_style = if early_monocoque {
        SlotStyle::Classic
    } else {
        HudStyle::from_modern_layout(modern_layout).slot_style()
    };
    if !observer {
        append_overlay_hud_nodes(&mut root, slot_style, slot_item_ids, ghost_count + 1);
    }
    if !modern_layout {
        bind_classic_count(&mut root, ghost_count);
        classic_finish_overlays(&mut root, logical_size[0])
            .map_err(|err| format!("{stage_path}: classic result: {err}"))?;
    }
    if let Some(children) = root["children"].as_array_mut() {
        if let Some(position) = children
            .iter()
            .position(|node| xml_attr(node, "name") == Some("pause"))
        {
            let pause = children.remove(position);
            children.push(pause);
        }
    }
    Ok(HudTemplates {
        root,
        stage_path,
        layout,
        roots,
        frames_xml,
        themed_legacy,
        unified_legacy,
        logical_size,
        slot_frame,
        slots,
        slot_style,
        gauge_template,
        timing_template,
        solo_boost_template,
        has_rank_rows,
    })
}

fn stage_candidates(modern_layout: bool, room_stage: Option<RoomHudStage>) -> Vec<String> {
    if let Some(stage) = room_stage {
        vec![stage.path().into()]
    } else if modern_layout {
        vec![
            "stage_/timeAttack/mq_window@zz.bml".into(),
            "stage_/timeAttack/stage_window.bml".into(),
        ]
    } else {
        vec![
            "stage_/timeAttack/stage_window.bml".into(),
            "stage/timeAttack/stage_window.bml".into(),
            "stage_/timeAttack/stage_window@zz.bml".into(),
            "stage/timeAttack/stage_window@zz.bml".into(),
        ]
    }
}

fn frame_candidates(modern_layout: bool, localized_legacy: bool) -> Vec<String> {
    if modern_layout {
        vec![
            "gui_/monocoque/frame.bml".into(),
            "gui_/frame/frame.bml".into(),
            "gui_/revolution/frame.bml".into(),
            "gui/frame/frame.bml".into(),
        ]
    } else {
        let mut paths = vec![
            "gui_/frame/frame.bml".into(),
            "gui/frame/frame.bml".into(),
            "gui_/frame.bml".into(),
            "gui/frame.bml".into(),
        ];
        if localized_legacy {
            paths.insert(0, "gui_/revolution/frame.bml".into());
        }
        paths
    }
}

fn prepare_pause(
    options: HudBuild<'_>,
    bitmap_baked_labels: bool,
    stage_path: &str,
    root: &mut Value,
    roots: &mut Vec<String>,
    load: &mut impl FnMut(&[String]) -> LoadResult,
) -> Result<(), Box<dyn std::error::Error>> {
    let HudBuild {
        modern_layout,
        room_stage,
        ..
    } = options;
    let pause_path = "stage_/speedIndiGame/retryPopup_2btn.bml";
    if modern_layout && room_stage.is_none() && pause_popup_mut(root).is_none() {
        if let Some((_, popup)) = load(&[pause_path.into()])? {
            root["children"]
                .as_array_mut()
                .ok_or("Missing HUD root children")?
                .push(popup);
        }
    }
    if let Some(pause) = pause_popup_mut(root) {
        let template = xml_attr(pause, "hudSourceTemplate")
            .unwrap_or(stage_path)
            .to_owned();
        let close_candidates =
            pause_menu::normalize(pause, modern_layout, bitmap_baked_labels, &template);
        if !close_candidates.is_empty() {
            if let Some((_, close)) = load(&close_candidates)? {
                pause_menu::attach_close(pause, close)?;
            }
        }
        roots.push("stage_/common".into());
        roots.push("stage_/common/icon".into());
    }
    Ok(())
}

fn load_slots(
    options: HudBuild<'_>,
    load: &mut impl FnMut(&[String]) -> LoadResult,
) -> Result<(String, SlotDefinitions), Box<dyn std::error::Error>> {
    let HudBuild {
        modern_layout,
        early_monocoque,
        art,
        ..
    } = options;
    if !modern_layout || early_monocoque {
        return Ok(("item/slot/slot.png".into(), SlotDefinitions::classic()));
    }
    let (_, template) = load(&["item/slot/slot_template.bml".into()])?
        .ok_or("required slot template item/slot/slot_template.bml missing")?;
    let (_, mut frames) = load(&["item/slot/slot_frameResource.bml".into()])?
        .ok_or("required slot template item/slot/slot_frameResource.bml missing")?;
    let frame_name = art.slot_frame.unwrap_or("normal");
    let texture = find_xml_mut(&mut frames, frame_name)
        .and_then(|n| xml_attr(n, "texture"))
        .ok_or_else(|| {
            format!("item/slot/slot_frameResource.bml: missing item slot frame {frame_name}")
        })?;
    Ok((
        format!("item/slot/{texture}.png"),
        SlotDefinitions {
            current: slot_spec(&template, "2")?,
            reserve: slot_spec(&template, "1")?,
        },
    ))
}

fn load_actions(
    options: HudBuild<'_>,
    load: &mut impl FnMut(&[String]) -> LoadResult,
) -> Result<Value, String> {
    let HudBuild {
        room_stage, art, ..
    } = options;
    let finish_action = art.finish_action.unwrap_or("finish@zz");
    let action_path = "stage_/speedIndiGame/action2d@zz.bml";
    let (path, mut actions) = load(&[action_path.into()])?
        .ok_or_else(|| format!("required countdown template {action_path} missing"))?;
    let windows = actions["children"]
        .as_array_mut()
        .ok_or_else(|| format!("{path}: missing action windows"))?;
    windows.retain(|node| {
        node["name"] == "ControlWindow"
            && xml_attr(node, "name").is_some_and(|name| {
                name == finish_action
                    || matches!(name, "start@zz" | "newRecord@zz")
                    || (room_stage.is_some() && matches!(name, "winner@zz" | FINISH_COUNT_ACTION))
                    || (art.story_actions
                        && (name == "retire@zz"
                            || (art.finish_action.is_none() && name == "winner@zz")))
                    || (art.race_roster && !art.story_actions && name == "raceover@zz")
                    || LAP_ACTIONS.contains(&name.trim_end_matches("@zz"))
            })
    });
    if windows
        .iter()
        .filter(|node| xml_attr(node, "name") == Some("start@zz"))
        .count()
        != 1
    {
        return Err(format!("{path}: expected one start action window"));
    }
    for window in windows {
        let name = match xml_attr(window, "name") {
            Some(name) if name == finish_action => "openkartFinishWindow",
            Some("newRecord@zz") => "openkartRecordWindow",
            Some(name)
                if matches!(name, "retire@zz" | "raceover@zz" | "winner@zz")
                    || LAP_ACTIONS.contains(&name.trim_end_matches("@zz")) =>
            {
                let name = name.trim_end_matches("@zz").to_owned();
                set_xml_attr(window, "visible", "false");
                set_xml_attr(window, "name", &name);
                continue;
            }
            _ => continue,
        };
        set_xml_attr(window, "name", name);
    }
    Ok(actions)
}

fn expand_stage(
    layout: &str,
    root: Value,
    roots: &[String],
    load: &mut impl FnMut(&[String]) -> LoadResult,
) -> Result<Value, String> {
    expand_dialect_includes(layout, root, |name| {
        let normalized = name.trim().replace('\\', "/");
        let trimmed = normalized.trim_start_matches('/');
        let mut include_candidates = Vec::new();
        if trimmed.contains('/') {
            include_candidates.push(trimmed.to_owned());
            if !trimmed.ends_with(".bml") && !trimmed.ends_with(".xml") {
                include_candidates.push(format!("{trimmed}.bml"));
                include_candidates.push(format!("{trimmed}.xml"));
            }
        }
        for dir in roots {
            include_candidates.push(format!("{dir}/{trimmed}"));
            if !trimmed.ends_with(".bml") && !trimmed.ends_with(".xml") {
                include_candidates.push(format!("{dir}/{trimmed}.bml"));
                include_candidates.push(format!("{dir}/{trimmed}.xml"));
            }
        }
        load(&include_candidates)
    })
}

fn populate_rank_list(
    options: HudBuild<'_>,
    layout: &str,
    root: &mut Value,
    roots: &mut Vec<String>,
    load: &mut impl FnMut(&[String]) -> LoadResult,
) -> Result<bool, Box<dyn std::error::Error>> {
    let HudBuild {
        ghost_count,
        early_monocoque,
        art,
        modern_layout,
        ..
    } = options;
    let observer = options.observer();
    if ghost_count == 0 || !(early_monocoque || art.race_roster) {
        return Ok(false);
    }
    // P1141 has localized stage windows but retains the classic eight-cell
    // rank panel. Only that panel uses rows without separate templates.
    let mut board = find_xml_mut(root, "rankboard");
    let classic_rows = !modern_layout
        && board
            .as_deref_mut()
            .and_then(|node| find_xml_mut(node, "myrank"))
            .is_some_and(|rank| {
                xml_attr(rank, "fontStr") == Some("01234567")
                    && xml_attr(rank, "fontSize") == Some("63 49")
            });
    let Some(list) = board.and_then(|node| find_xml_mut(node, "ranklist")) else {
        return if modern_layout {
            Err("Missing rank list".into())
        } else {
            Ok(false)
        };
    };
    if classic_rows {
        list["children"] = Value::Array((0..=ghost_count).map(classic_rider_row).collect());
    } else {
        let dir = if modern_layout {
            "stage_/speedIndiGame"
        } else {
            "gui_/windowTemplate"
        };
        if !modern_layout {
            roots.push(dir.into());
        }
        let mut template = |name: &str| -> Result<_, Box<dyn std::error::Error>> {
            let path = format!("{dir}/ranklist_{name}.bml");
            let (_, row) = load(std::slice::from_ref(&path))?
                .ok_or_else(|| format!("Missing rank row {path}"))?;
            let row =
                expand_dialect_includes(layout, row, |path| load(&[format!("{dir}/{path}")]))?;
            Ok((path, row))
        };
        let other = template(if observer { "spot_observer" } else { "spot" })?;
        let local = if observer {
            other.clone()
        } else {
            template("mySpot")?
        };
        list["children"] = Value::Array(
            (0..=ghost_count)
                .map(|slot| {
                    let (path, row) = if slot == 0 { &local } else { &other };
                    pack_rider_row(
                        slot,
                        modern_layout,
                        row,
                        matches!(options.room_stage, Some(RoomHudStage::SpeedTeam)),
                    )
                    .ok_or_else(|| format!("Invalid rank row {path} for seat {slot}"))
                })
                .collect::<Result<_, _>>()?,
        );
    }
    Ok(true)
}

fn set_initial_visibility(root: &mut Value, modern_layout: bool, early_monocoque: bool) {
    if modern_layout {
        reparent_minimap_into_screen(root);
        hide_named(
            root,
            &[
                "resultPanel",
                "newrecord_time",
                "lefttimeinfo",
                "mission",
                "rankingResultPanel",
                "competitiveResultPanel",
                "newRecord",
            ],
        );
        if early_monocoque {
            if let Some(minimap) = find_xml_mut(root, "minimap") {
                bind_minimap_tab(minimap);
            }
        } else {
            hide_named(root, &["minimap"]);
        }
    } else {
        hide_named(
            root,
            &[
                "resultPanel",
                "newrecord_time",
                "newRecord",
                "finishPanel",
                "minimap",
                "ready",
                "go",
            ],
        );
    }
}
