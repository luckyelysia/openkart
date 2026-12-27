//! Bind emitted node IDs and ancestry without loading or rewriting templates.
use super::templates::HudTemplates;
use super::*;
use crate::SlotIconNodes;

pub(super) struct HudBindings {
    pub minimap_node: Option<u32>,
    pub minimap_ancestors: Vec<u32>,
    pub classic_rank_list: Option<(u32, Vec<u32>)>,
    pub classic_rank_digit_ancestors: Vec<u32>,
    pub combined_lap: bool,
    pub pack_nodes: PackNodes,
    pub overlay_nodes: OverlayNodes,
    pub lap_action_nodes: BTreeMap<&'static str, u32>,
    pub screen_groups: Vec<ScreenGroupMeta>,
    pub presentation_nodes: HudPresentationNodes,
    pub pause_buttons: crate::presentation::PauseButtons,
    pub required_panels: [Option<u32>; 3],
}

pub(super) fn bind(
    options: HudBuild<'_>,
    templates: &HudTemplates,
    builder: &mut FlatTreeBuilder,
) -> Result<HudBindings, Box<dyn std::error::Error>> {
    let HudBuild {
        pack,
        modern_layout,
        room_stage,
        art,
        ..
    } = options;
    let stage_path = &templates.stage_path;
    let layout = templates.layout;
    let gauge_template = &templates.gauge_template;
    let observer = options.observer();
    let minimap_node = builder.first_named("minimap");
    let minimap_ancestors = minimap_node
        .map(|id| builder.ancestors(id))
        .unwrap_or_default();
    let classic_rank_list = (!modern_layout)
        .then(|| builder.first_named("ranklist"))
        .flatten()
        .map(|node| (node, builder.ancestors(node)));

    let speed_text = builder
        .first_named("kmh")
        .or_else(|| builder.first_named("speed"))
        .or_else(|| builder.first_named("speedText"));
    let speed_hand = builder
        .first_named("hand")
        .or_else(|| builder.first_named("speedHand"))
        .or_else(|| builder.first_named("needle"));
    let mq_gauge = builder.first_named("speedGauge");
    let classic_rank = (!modern_layout)
        .then(|| builder.first_named("myrank"))
        .flatten();
    let classic_rank_digit_ancestors = classic_rank
        .map(|node| builder.ancestors(node))
        .unwrap_or_default();
    let (gauge, gauge_name) = if modern_layout && gauge_template.ends_with("/tacho.bml") {
        (speed_text, "kmh")
    } else if modern_layout {
        (mq_gauge, "speedGauge")
    } else {
        (speed_hand, "speed hand")
    };
    if !observer {
        AuthoredSource {
            layout,
            widget: gauge_name.into(),
            template: gauge_template.clone(),
            token: if gauge_name == "kmh" {
                "kmh"
            } else if modern_layout {
                "speedGauge"
            } else {
                "hand | speedHand | needle"
            }
            .into(),
        }
        .resolve(pack, Ok(gauge))?;
    }

    let lap_node = builder
        .first_named("myLap")
        .or_else(|| builder.first_named("LapNum"))
        .or_else(|| builder.first_named("MyPos"));
    let total_lap_node = builder
        .first_named("totalLap")
        .or_else(|| builder.first_named("TotalNum"));
    let combined_lap = layout == "Revolution2012"
        && total_lap_node.is_none()
        && lap_node.is_some_and(|id| {
            builder
                .nodes
                .iter()
                .find(|row| row["id"] == id)
                .and_then(|row| row_attr(row, "text"))
                .is_some_and(|text| text.contains('/'))
        });
    let screen = builder
        .first_named("ScreenUI")
        .ok_or_else(|| format!("{stage_path}: required ScreenUI missing"))?;
    let timing_owner = templates
        .timing_template
        .as_deref()
        .and_then(|path| {
            builder
                .nodes
                .iter()
                .rev()
                .find(|row| row_attr(row, "hudSourceTemplate") == Some(path))
                .and_then(|row| row["id"].as_u64())
                .map(|id| id as u32)
        })
        .unwrap_or(screen);
    let hud_time = |name, alternate| {
        builder
            .find_under(timing_owner, name)
            .or_else(|| builder.find_under(timing_owner, alternate))
    };
    let timer = hud_time("timeinfo", "Time");
    let best_timer = hud_time("bestinfo", "BestTime");
    let time_nodes = time_digits(builder, timer, "Time");
    let best_nodes = time_digits(builder, best_timer, "Best");

    let (finish_panel, result_panel, result_time, result_best) = if modern_layout {
        let result = builder.first_named("resultPanel");
        let (result_panel, result_times) = match result {
            Some(panel) => (
                Some(panel),
                builder
                    .find_under(panel, "trainingResultPanel")
                    .and_then(|training| builder.find_under(training, "newrecord_time"))
                    .or_else(|| builder.find_under(panel, "newrecord_time"))
                    .or(Some(panel)),
            ),
            None => {
                let early = builder.first_named("newrecord_time");
                (early, early)
            }
        };
        let time = result_times.and_then(|root| builder.find_under(root, "timeinfo"));
        let best = result_times.and_then(|root| builder.find_under(root, "bestinfo"));
        (
            builder.first_named("openkartFinishWindow"),
            result_panel,
            time_digits(builder, time, "Time"),
            time_digits(builder, best, "Best"),
        )
    } else {
        (
            None,
            builder.first_named("openkartClassicResult"),
            time_digits(builder, builder.first_named("openkartResultTime"), "Time"),
            time_digits(builder, builder.first_named("openkartResultBest"), "Best"),
        )
    };
    let result_times = result_panel.and_then(|panel| {
        builder
            .find_under(panel, "trainingResultPanel")
            .and_then(|training| builder.find_under(training, "newrecord_time"))
            .or_else(|| builder.find_under(panel, "newrecord_time"))
    });
    let new_record = builder.first_named("openkartRecordWindow").or_else(|| {
        modern_layout
            .then(|| builder.first_named("newRecord"))
            .flatten()
    });

    let mut screen_groups = screen_groups(builder, screen, options);
    if room_stage.is_none() && result_panel.is_none() {
        return Err(format!("{stage_path}: required result panel missing").into());
    }
    for (node, name, requirement) in [
        (result_panel, "time-attack results", Requirement::Required),
        (finish_panel, "finish action", Requirement::Optional),
        (new_record, "record action", Requirement::Optional),
    ] {
        if let Some(node) = node.filter(|node| !screen_groups.iter().any(|meta| meta.node == *node))
        {
            screen_groups.push(ScreenGroupMeta {
                node,
                bounds_node: None,
                name: name.into(),
                ancestors: builder.ancestors(node),
                anchor: Some("center"),
                requirement,
            });
        }
    }
    let lap_action_nodes: BTreeMap<_, _> = LAP_ACTIONS
        .into_iter()
        .chain(art.story_actions.then_some("retire"))
        .chain((art.race_roster && !art.story_actions).then_some("raceover"))
        .chain(room_stage.is_some().then_some("winner"))
        .chain(room_stage.is_some().then_some(FINISH_COUNT_ACTION))
        .filter_map(|name| builder.first_named(name).map(|node| (name, node)))
        .filter(|_| modern_layout)
        .collect();
    for (&name, &node) in &lap_action_nodes {
        screen_groups.push(ScreenGroupMeta {
            node,
            bounds_node: None,
            name: name.into(),
            ancestors: builder.ancestors(node),
            anchor: Some("center"),
            requirement: Requirement::Optional,
        });
    }
    let countdown = builder.first_named("start@zz");
    let pause = builder.first_named("pause");
    let presentation_nodes = HudPresentationNodes {
        screen: Some(screen),
        pause,
        cancel: pause.and_then(|parent| builder.find_under(parent, "cancelButton")),
        countdown,
    };
    let pause_buttons = crate::presentation::PauseButtons {
        retry: pause.and_then(|parent| builder.find_under(parent, "pauseRetry")),
        leave: pause.and_then(|parent| builder.find_under(parent, "pauseLeave")),
        resume: presentation_nodes.cancel,
    };
    for row in &mut builder.nodes {
        if row["id"]
            .as_u64()
            .is_some_and(|id| pause_buttons.contains(id as u32))
        {
            row["meta"]["action"] = true.into();
        }
    }
    if let Some(node) = countdown {
        screen_groups.push(ScreenGroupMeta {
            node,
            bounds_node: None,
            name: "countdown".into(),
            ancestors: builder.ancestors(node),
            anchor: Some("center"),
            requirement: Requirement::Required,
        });
    }

    let overlay_nodes = overlay_nodes(builder, countdown, options);
    let pack_nodes = PackNodes {
        lap: lap_node,
        total_lap: total_lap_node,
        time: time_nodes,
        best: best_nodes,
        speed_text,
        speed_hand,
        mq_gauge,
        classic_rank,
        finish_panel,
        result_panel,
        result_times,
        new_record,
        result_time,
        result_best,
    };

    Ok(HudBindings {
        minimap_node,
        minimap_ancestors,
        classic_rank_list,
        classic_rank_digit_ancestors,
        combined_lap,
        pack_nodes,
        overlay_nodes,
        lap_action_nodes,
        screen_groups,
        presentation_nodes,
        pause_buttons,
        required_panels: [gauge, timer, best_timer],
    })
}

fn screen_groups(
    builder: &FlatTreeBuilder,
    screen_id: u32,
    options: HudBuild<'_>,
) -> Vec<ScreenGroupMeta> {
    let HudBuild {
        modern_layout,
        early_monocoque,
        ..
    } = options;
    let children = builder
        .nodes
        .iter()
        .find(|node| node["id"] == screen_id)
        .and_then(|node| node["children"].as_array())
        .into_iter()
        .flatten();
    children
        .filter_map(|child| {
            let node = child.as_u64()? as u32;
            let name = builder
                .nodes
                .iter()
                .find(|row| row["id"] == node)
                .and_then(|row| row_attr(row, "name"))
                .unwrap_or_default()
                .to_owned();
            let anchor = match name.as_str() {
                "minimap" => Some("minimap"),
                "lefttimeinfo" | "mqBoost" => Some("center"),
                "openkartSlotsGroup" | "openkartScanGroup" => Some("left"),
                "rankboard" if modern_layout && !early_monocoque => Some("left"),
                _ => None,
            };
            let bounds_node = if name == "lefttimeinfo" {
                builder.nodes.iter().find_map(|row| {
                    let id = row["id"].as_u64()? as u32;
                    let texture = row_attr(row, "texture")?;
                    (matches!(texture, "timeback" | "scenarioBox")
                        && builder.ancestors(id).contains(&node))
                    .then(|| (id, builder.ancestors(id)))
                })
            } else {
                None
            };
            Some(ScreenGroupMeta {
                node,
                bounds_node,
                requirement: if anchor == Some("left")
                    || matches!(
                        name.as_str(),
                        "minimap"
                            | "timeinfo"
                            | "Time"
                            | "bestinfo"
                            | "BestTime"
                            | "tachometer"
                            | "mqBoost"
                            | "resultPanel"
                    ) {
                    Requirement::Required
                } else {
                    Requirement::Optional
                },
                name,
                ancestors: builder.ancestors(node),
                anchor,
            })
        })
        .collect::<Vec<_>>()
}

fn overlay_nodes(
    builder: &FlatTreeBuilder,
    countdown: Option<u32>,
    options: HudBuild<'_>,
) -> OverlayNodes {
    let HudBuild {
        modern_layout,
        slot_item_ids,
        ..
    } = options;
    let observer = options.observer();
    let slot_frames: Vec<u32> = (0..3)
        .filter_map(|i| builder.first_named(&format!("openkartSlot{i}Frame")))
        .collect();
    let slot_icons: Vec<SlotIconNodes> = (0..3)
        .map(|i| SlotIconNodes {
            locks: crate::slots::LockArt::ALL
                .map(|art| builder.first_named(&format!("openkartSlot{i}_{}", art.asset()))),
            item6: builder.first_named(&format!("openkartSlot{i}Item6")),
            item14: builder.first_named(&format!("openkartSlot{i}Item14")),
            item_disabled6: builder.first_named(&format!("openkartSlot{i}Itemd6")),
            item_disabled14: builder.first_named(&format!("openkartSlot{i}Itemd14")),
            extra_items: slot_item_ids
                .iter()
                .copied()
                .filter(|id| *id <= i32::MAX as u32 && !matches!(*id, 6 | 14))
                .flat_map(|id| {
                    [
                        (
                            id as i32,
                            builder.first_named(&format!("openkartSlot{i}Item{id}")),
                        ),
                        (
                            crate::slots::disabled_key(id as i32),
                            builder.first_named(&format!("openkartSlot{i}Itemd{id}")),
                        ),
                    ]
                })
                .filter_map(|(item, node)| node.map(|node| (item, node)))
                .collect(),
        })
        .collect();
    let rank_board = (modern_layout && !observer)
        .then(|| builder.first_named("rankboard"))
        .flatten();
    OverlayNodes {
        slot_frames,
        slot_icons,
        slot_background: None,
        countdown,
        rank_number: rank_board.and_then(|board| builder.find_under(board, "myrank")),
        rank_suffix: rank_board.and_then(|board| builder.find_under(board, "st")),
    }
}
