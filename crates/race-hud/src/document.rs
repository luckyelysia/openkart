use crate::assets::{AuthoredSource, ImageAsset, Requirement};
use crate::pause_menu;
use crate::presentation::HudPresentationNodes;
use crate::{HudStyle, OverlayNodes, PackNodes, Rect, SlotDefinitions, SlotSpec, SlotStyle};
use openkart_native_ui::host_tree::{
    collect_asset_tokens, find_xml_mut, set_xml_attr, xml_attr, FlatTreeBuilder,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

mod bindings;
mod templates;

pub struct ScreenGroupMeta {
    pub node: u32,
    pub bounds_node: Option<(u32, Vec<u32>)>,
    pub name: String,
    pub requirement: Requirement,
    pub ancestors: Vec<u32>,
    pub anchor: Option<&'static str>,
}

const RANK_TEMPLATE: &str = "stage_/speedIndiGame/rankBoard.bml";

fn has_frame(table: &Value, name: &str) -> bool {
    table["children"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|frame| frame["name"] == name))
}

pub const FINISH_COUNT_ACTION: &str = "finish\u{ce74}\u{c6b4}\u{d2b8}";
pub const LAP_ACTIONS: [&str; 5] = ["finallap", "2lap", "3lap", "4lap", "5lap"];

pub struct HudUiDocument {
    pub stage_path: String,
    pub solo_boost_template: Option<&'static str>,
    pub images: Vec<ImageAsset>,
    pub required_sources: BTreeMap<String, AuthoredSource>,
    pub optional_sources: BTreeSet<String>,
    pub slots: SlotDefinitions,
    pub slot_style: SlotStyle,
    pub source: Value,
    pub roots: Vec<String>,
    pub logical_size: [f64; 2],
    pub combined_lap: bool,
    pub minimap_node: Option<u32>,
    pub minimap_ancestors: Vec<u32>,
    pub classic_row_gap: f64,
    pub has_rank_rows: bool,
    pub classic_rank_list: Option<(u32, Vec<u32>)>,
    pub classic_rank_digit_ancestors: Vec<u32>,
    pub asset_tokens: Vec<String>,
    pub pack_nodes: PackNodes,
    pub overlay_nodes: OverlayNodes,
    pub lap_action_nodes: BTreeMap<&'static str, u32>,
    pub screen_groups: Vec<ScreenGroupMeta>,
    pub presentation_nodes: HudPresentationNodes,
    pub pause_buttons: crate::presentation::PauseButtons,
    modern_layout: bool,
}

#[derive(Clone, Copy, Default)]
pub struct VehicleHudArt {
    item_mode: bool,
    race_roster: bool,
    story_actions: bool,
    hide_timer: bool,
    finish_action: Option<&'static str>,
    room_stage: Option<RoomHudStage>,
    slot_frame: Option<&'static str>,
    solo_boost_template: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub enum RoomHudStage {
    Observer,
    SpeedSolo,
    SpeedTeam,
    ItemSolo,
    ItemTeam,
}

impl RoomHudStage {
    fn path(self) -> &'static str {
        match self {
            Self::Observer => "stage_/observerGame/stage_window@zz.bml",
            Self::SpeedSolo => "stage_/speedIndiGame/mq_window@zz.bml",
            Self::SpeedTeam => "stage_/speedTeamGame/mq_window@zz.bml",
            Self::ItemSolo => "stage_/itemIndiGame/mq_window@zz.bml",
            Self::ItemTeam => "stage_/itemTeamGame/mq_window@zz.bml",
        }
    }
}

impl VehicleHudArt {
    pub fn with_item_mode(mut self, enabled: bool) -> Self {
        self.item_mode = enabled;
        self
    }

    pub fn with_story_actions(mut self, enabled: bool) -> Self {
        self.story_actions = enabled;
        self
    }

    /// Use an authored action in the normal finish window and on its clock.
    pub fn with_mission_actions(mut self, duel: bool) -> Self {
        self.story_actions = true;
        self.finish_action = Some(if duel { "winner@zz" } else { "clear@zz" });
        self
    }

    pub fn with_hidden_timer(mut self, hidden: bool) -> Self {
        self.hide_timer = hidden;
        self
    }

    pub fn with_race_roster(mut self, enabled: bool) -> Self {
        self.race_roster = enabled;
        self
    }

    pub fn with_room_stage(mut self, stage: Option<RoomHudStage>) -> Self {
        self.room_stage = stage;
        self
    }

    pub fn p2626(tachometer: Option<&str>) -> Self {
        use crate::retained_boost::{BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE};
        let template = tachometer.unwrap_or_default().to_ascii_lowercase();
        let folder = template
            .strip_prefix("gui_/tachometer/")
            .and_then(|path| path.strip_suffix("/tacho.bml"));
        Self {
            item_mode: false,
            race_roster: false,
            story_actions: false,
            hide_timer: false,
            finish_action: None,
            room_stage: None,
            slot_frame: None,
            solo_boost_template: Some(if matches!(folder, Some("nine" | "nine_lodi")) {
                NINE_SOLO_TEMPLATE
            } else {
                BASE_SOLO_TEMPLATE
            }),
        }
    }

    pub fn modern(tachometer: Option<&str>, item_slot: &str, _boost_gauge: &str) -> Self {
        use crate::retained_boost::{
            BASE_SOLO_TEMPLATE, NINE_SOLO_TEMPLATE, TRANSFORMER_SOLO_TEMPLATE,
        };
        let template = tachometer.unwrap_or_default().to_ascii_lowercase();
        let folder = template
            .strip_prefix("gui_/tachometer/")
            .and_then(|path| path.strip_suffix("/tacho.bml"));
        let themed_mq = matches!(
            template.as_str(),
            "stage_/speedindigame/tachometer\u{b514}\u{c149}\u{d2f0}\u{cf58}.bml"
                | "stage_/speedindigame/tachometer\u{c624}\u{d1a0}\u{bd07}.bml"
        );
        let slot_frame = match folder {
            Some("nine") => "nine",
            Some("nine_lodi") => "nine_lodi",
            Some("dual") => "dual",
            Some("v1" | "v1_exceed") => "v1",
            Some("xun") => "v2",
            _ if themed_mq || item_slot == "transformer" => "transformer",
            _ => "normal",
        };
        let solo_boost_template = match folder {
            Some("dual" | "v1" | "v1_exceed" | "xun") => None, // Integrated into the tachometer.
            Some("nine" | "nine_lodi") => Some(NINE_SOLO_TEMPLATE),
            _ if themed_mq => Some(TRANSFORMER_SOLO_TEMPLATE),
            _ => Some(BASE_SOLO_TEMPLATE),
        };
        Self {
            item_mode: false,
            race_roster: false,
            story_actions: false,
            hide_timer: false,
            finish_action: None,
            room_stage: None,
            slot_frame: Some(slot_frame),
            solo_boost_template,
        }
    }
}

impl HudUiDocument {
    /// Resolve authored HUD labels before compiling the retained NativeUI tree.
    pub fn bind_pause_text(
        &mut self,
        region: &str,
        pack_region: &str,
        mut load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        let rows = self.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD rows")?;
        let bindings = rows
            .iter()
            .enumerate()
            .filter_map(|(row_index, row)| {
                let name = row_attr(row, "name")?;
                let visual = authored_text_field(name, self.modern_layout);
                if visual.is_none() && name != pause_menu::CLOSE_NAME {
                    return None;
                }
                let attrs = row["attrs"].as_array()?;
                let fields = attrs
                    .iter()
                    .enumerate()
                    .filter_map(|(index, attr)| {
                        let field = attr[0].as_str()?;
                        let is_visual = Some(field) == visual;
                        if !is_visual && field != "ariaLabel" {
                            return None;
                        }
                        let reference = attr[1].as_str()?;
                        reference.starts_with("#sb(").then_some((
                            index,
                            is_visual,
                            reference.to_owned(),
                        ))
                    })
                    .collect::<Vec<_>>();
                Some((row_index, name.to_owned(), fields))
            })
            .collect::<Vec<_>>();
        let locale = pause_menu::locale(region, pack_region);
        let base = if self.modern_layout { "etc_" } else { "etc" };
        let stage = self.stage_path.rsplit_once('/').map(|(stage, _)| stage);
        let stage_paths = stage.map(|stage| vec![format!("{stage}/stage_stringBag@zz.bml")]);
        let base_paths = [
            format!("{base}/baseStringBag@zz.xml"),
            format!("{base}/baseStringBag@zz.bml"),
        ];
        let mut translations = BTreeMap::new();
        let mut sources = BTreeMap::new();
        let count: usize = bindings.iter().map(|(_, _, fields)| fields.len()).sum();
        for paths in stage_paths
            .as_deref()
            .into_iter()
            .chain([base_paths.as_slice()])
        {
            if translations.len() == count {
                break;
            }
            if let Some((path, bag)) = load(paths)? {
                for (row, name, fields) in &bindings {
                    for (attr, _, reference) in fields {
                        if let Some(text) = pause_menu::string_bag_text(&bag, reference, locale) {
                            translations
                                .entry((*row, *attr))
                                .or_insert_with(|| text.to_owned());
                            sources.entry(name.clone()).or_insert_with(|| path.clone());
                        }
                    }
                }
            }
        }
        for (row, _, fields) in bindings {
            for (attr, is_visual, _) in fields {
                let text = translations.remove(&(row, attr));
                if is_visual {
                    let text = text.unwrap_or_default();
                    rows[row]["attrs"][attr][1] = text.clone().into();
                    rows[row]["meta"]["displayText"] = text.into();
                } else if let Some(text) = text {
                    rows[row]["attrs"][attr][1] = text.into();
                }
            }
        }
        Ok(sources)
    }

    /// Compatibility entry point for hosts that only supply bitmaps.
    pub fn bind_pause_text_bitmap_fonts(
        &mut self,
        fonts: &openkart_native_ui::raster::FontBank,
    ) -> Result<(), String> {
        self.bind_pause_text_fonts(fonts)
    }

    pub fn bind_pause_text_fonts(
        &mut self,
        fonts: &openkart_native_ui::raster::FontBank,
    ) -> Result<(), String> {
        let rows = self.source["nodes"]
            .as_array_mut()
            .ok_or("Missing HUD rows")?;
        let mut missing = BTreeSet::new();
        for row in rows.iter_mut().filter(|row| {
            row_attr(row, "name")
                .and_then(|name| authored_text_field(name, self.modern_layout))
                .is_some()
        }) {
            let text = row["meta"]["displayText"].as_str().unwrap_or("");
            if !text.is_empty() {
                let font = row_attr(row, "textRender").unwrap_or("default");
                if let Some(metrics) = fonts.text_metrics(font, text) {
                    row["meta"]["font"] = metrics;
                } else {
                    missing.insert(font.to_owned());
                    row["meta"]["displayText"] = "".into();
                }
            }
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(format!("Missing pause fonts or glyphs {missing:?}"))
        }
    }
}

fn authored_text_field(name: &str, modern: bool) -> Option<&'static str> {
    if name == "minimapTab" {
        Some("text")
    } else {
        pause_menu::text_field(name, modern)
    }
}

fn bind_minimap_tab(node: &mut Value) {
    if node["name"] == "Label" && xml_attr(node, "text") == Some("#sb(tab)") {
        set_xml_attr(node, "name", "minimapTab");
    }
    for child in node["children"].as_array_mut().into_iter().flatten() {
        bind_minimap_tab(child);
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HudImageAlias {
    pub token: String,
    pub source_key: String,
    pub id: String,
    pub filter: u32,
    pub address_mode: u32,
}

/// Mark the selected dashboard's native panels and the six authored X gauge
/// masks. The host uploads aliases with the requested sampler and dimensions.
pub fn dashboard_paint_metadata(
    source: &mut Value,
    template: &str,
) -> Result<Vec<HudImageAlias>, String> {
    const X_MASKS: [&str; 6] = [
        "indiBoostMask1",
        "indiBoostMask2",
        "indiBoostMask3",
        "teamBoostMask1",
        "teamBoostMask2",
        "teamBoostMask3",
    ];
    let rows = source["nodes"]
        .as_array_mut()
        .ok_or("Missing dashboard rows")?;
    let mut aliases = BTreeMap::new();
    let mut found = false;
    for row in rows
        .iter_mut()
        .filter(|row| row_attr(row, "hudSourceTemplate") == Some(template))
    {
        found = true;
        let paint = matches!(
            row["kind"].as_str(),
            Some(
                "Panel"
                    | "CharPanel"
                    | "DashboardPanel"
                    | "Graduation"
                    | "BlinkButton"
                    | "Play1SPanel"
            )
        );
        row["meta"]["skipPaint"] = (!paint).into();
        row["meta"]["owner"] = (row["kind"] == "Play1SPanel").into();
        if row_attr(row, "hudRetainedPaint").is_none() {
            row["attrs"]
                .as_array_mut()
                .ok_or("Invalid dashboard attributes")?
                .push(json!(["hudRetainedPaint", "true"]));
        }
        let mask = row["kind"] == "Graduation"
            && row_attr(row, "name").is_some_and(|name| X_MASKS.contains(&name));
        if mask && row_attr(row, "hudDepthMask").is_none() {
            row["attrs"]
                .as_array_mut()
                .ok_or("Invalid dashboard attributes")?
                .push(json!(["hudDepthMask", "true"]));
        }
        let token = row_attr(row, "texture");
        if mask && token.is_none() {
            return Err("Dashboard mask has no texture".into());
        }
        if let Some(token) = token.filter(|_| paint && row["kind"] != "Play1SPanel") {
            let token = token.to_owned();
            let source_key = token.trim().replace('\\', "/").to_ascii_lowercase();
            // Generation overlays used nearest/repeat. X's six mask draws
            // sampled a clamp alias of those textures.
            let (prefix, address_mode) = if mask {
                ("hud-nearest", 1001)
            } else {
                ("hud-repeat", 1000)
            };
            let id = format!("{prefix}:{source_key}");
            row["meta"]["imageAliases"][&token] = id.clone().into();
            aliases.entry(id.clone()).or_insert(HudImageAlias {
                token,
                source_key,
                id,
                filter: 1003,
                address_mode,
            });
        }
    }
    if !found {
        return Err("No retained nodes for the selected dashboard template".into());
    }
    Ok(aliases.into_values().collect())
}

fn hud_xml_node(kind: &str, attrs: &[(&str, &str)], children: Vec<Value>) -> Value {
    let attributes: Vec<Value> = attrs
        .iter()
        .map(|(name, value)| json!({"name": name, "value": value}))
        .collect();
    json!({
        "name": kind,
        "attributes": attributes,
        "children": children,
        "text": "",
    })
}

fn hud_rect_string(rect: Rect) -> String {
    format!(
        "{} {} {} {}",
        rect.x,
        rect.y,
        rect.x + rect.width,
        rect.y + rect.height
    )
}

fn append_overlay_hud_nodes(
    root: &mut Value,
    slot_style: SlotStyle,
    slot_item_ids: &[u32],
    participants: usize,
) {
    let Some(screen) = find_xml_mut(root, "ScreenUI") else {
        return;
    };
    let Some(children) = screen["children"].as_array_mut() else {
        return;
    };
    let layouts = crate::slot_layouts(slot_style, 3, None);
    let mut slot_nodes = Vec::new();
    for (index, layout) in layouts.iter().enumerate() {
        let mut slot_children = vec![hud_xml_node(
            "Panel",
            &[
                ("name", &format!("openkartSlot{index}Frame")),
                ("windowRect", &hud_rect_string(layout.frame)),
                ("uvRect", &hud_rect_string(layout.uv_pixels)),
                ("texture", "openkart_slot_frame"),
                ("alphaBlend", "true"),
            ],
            Vec::new(),
        )];
        for (suffix, texture) in [
            ("Item6", "openkart_item6"),
            ("Item14", "openkart_item14"),
            ("Itemd6", "openkart_itemd6"),
            ("Itemd14", "openkart_itemd14"),
        ] {
            slot_children.push(hud_xml_node(
                "Panel",
                &[
                    ("name", &format!("openkartSlot{index}{suffix}")),
                    ("windowRect", &hud_rect_string(layout.icon)),
                    ("hudSlotIcon", "true"),
                    ("texture", texture),
                    ("visible", "false"),
                    ("alphaBlend", "true"),
                ],
                Vec::new(),
            ));
        }
        let mut item_ids = BTreeSet::from([6, 14]);
        item_ids.extend(slot_item_ids.iter().copied());
        for id in item_ids.into_iter().filter(|id| !matches!(id, 6 | 14)) {
            for (disabled, prefix) in [(false, "Item"), (true, "Itemd")] {
                let texture = format!("openkart_item{}{id}", if disabled { "d" } else { "" });
                slot_children.push(hud_xml_node(
                    "Panel",
                    &[
                        ("name", &format!("openkartSlot{index}{prefix}{id}")),
                        ("windowRect", &hud_rect_string(layout.icon)),
                        ("hudSlotIcon", "true"),
                        ("texture", &texture),
                        ("visible", "false"),
                        ("alphaBlend", "true"),
                    ],
                    Vec::new(),
                ));
            }
        }
        // P3563 F8A956/F8AA02 uses the full slot, independent of the item
        // inset, reordering motion and custom frame texture.
        let lock_uv = crate::SlotDefinitions::modern();
        let uv = if index == 0 {
            lock_uv.current
        } else {
            lock_uv.reserve
        }
        .uv_pixels;
        for art in crate::slots::LockArt::ALL {
            slot_children.push(hud_xml_node(
                "Panel",
                &[
                    ("name", &format!("openkartSlot{index}_{}", art.asset())),
                    ("windowRect", &hud_rect_string(layout.frame)),
                    ("uvRect", &hud_rect_string(uv)),
                    ("texture", &format!("openkart_{}", art.asset())),
                    ("visible", "false"),
                    ("alphaBlend", "true"),
                ],
                Vec::new(),
            ));
        }
        slot_nodes.extend(slot_children);
    }
    children.push(hud_xml_node(
        "Container",
        &[
            ("name", "openkartSlotsGroup"),
            ("windowRect", "0 0 300 170"),
        ],
        slot_nodes,
    ));
    // The scanner shows current places. Reuse the actual slot textures
    // rather than building a separate copy per racer and possible prize.
    if participants > 1 && slot_item_ids.contains(&109) {
        let rows = (1..=participants.min(8))
            .map(|place| {
                let mut cells = vec![hud_xml_node(
                    "Label",
                    &[
                        ("windowRect", "0 4 22 28"),
                        ("text", &place.to_string()),
                        ("textColor", "white"),
                        ("textRender", "outline"),
                    ],
                    vec![],
                )];
                for index in 0..3 {
                    let x = 24 + index * 32;
                    cells.push(hud_xml_node(
                        "Panel",
                        &[
                            ("name", &format!("openkartScan{place}Item{index}")),
                            ("windowRect", &format!("{x} 0 {} 30", x + 30)),
                            ("texture", "openkart_item109"),
                            ("visible", "false"),
                            ("hudSlotIcon", "true"),
                            ("alphaBlend", "true"),
                        ],
                        vec![],
                    ));
                }
                let y = (place - 1) * 34;
                hud_xml_node(
                    "Container",
                    &[
                        ("name", &format!("openkartScan{place}")),
                        ("windowRect", &format!("0 {y} 124 {}", y + 32)),
                        ("visible", "false"),
                    ],
                    cells,
                )
            })
            .collect();
        children.push(hud_xml_node(
            "Container",
            &[
                ("name", "openkartScanGroup"),
                ("windowRect", "22 204 146 476"),
            ],
            rows,
        ));
    }
}

// Classic boards that include a denominator draw the slash in the same panel.
fn bind_classic_count(root: &mut Value, ghost_count: usize) {
    if let Some(count) =
        find_xml_mut(root, "rankboard").and_then(|board| find_xml_mut(board, "riderCount"))
    {
        set_xml_attr(count, "text", &format!("/{}", ghost_count + 1));
    }
}

// The classic rank list draws the local portrait separately and has no row templates.
fn classic_rider_row(slot: usize) -> Value {
    let mut children = Vec::new();
    if slot != 0 {
        children.push(hud_xml_node(
            "Panel",
            &[
                ("rankTintSlot", &slot.to_string()),
                ("texture", "aw_01@cn"),
                ("windowRect", "4 1 19 16"),
                ("uvRect", "0 200 15 215"),
                ("alphaBlend", "true"),
            ],
            Vec::new(),
        ));
        children.push(hud_xml_node(
            "Label",
            &[
                ("name", &format!("openkartRiderName{slot}")),
                ("windowRect", "31 1 204 18"),
                ("text", " "),
                ("textRender", "outline"),
                ("textColor", "white"),
            ],
            Vec::new(),
        ));
    }
    hud_xml_node(
        "Container",
        &[
            ("name", &format!("openkartRiderRow{slot}")),
            (
                "windowRect",
                if slot == 0 {
                    "0 0 204 67"
                } else {
                    "0 0 204 18"
                },
            ),
        ],
        children,
    )
}

// Keep the pack's own rank art, glyphs and label renderers. Network
// indicators and equipment overlays are separate from a local race roster.
fn pack_rider_row(
    slot: usize,
    numbered: bool,
    template: &Value,
    team_speed: bool,
) -> Option<Value> {
    let mut row = template.clone();
    for key in ["observerSelect", "observerSelect_line", "observerSelect2"] {
        if let Some(marker) = find_xml_mut(&mut row, key) {
            set_xml_attr(marker, "observerSeat", &slot.to_string());
            set_xml_attr(marker, "visible", if slot == 0 { "true" } else { "false" });
        }
    }
    row["children"].as_array_mut()?.retain(|child| {
        let name = xml_attr(child, "name");
        if name == Some("exceedCon") {
            return team_speed && slot != 0;
        }
        !matches!(name, Some("ping" | "logout"))
            && (xml_attr(child, "visible") != Some("false")
                || numbered && matches!(name, Some("riderBG_1" | "riderBG_line1"))
                || xml_attr(child, "observerSeat").is_some())
            && (numbered || slot != 0 || xml_attr(child, "name") != Some("spot"))
            && child["name"] != "RiderPanel"
    });
    if let Some(gauge) = find_xml_mut(&mut row, "exceedCon") {
        set_xml_attr(gauge, "rankExceedSlot", &slot.to_string());
    }
    for name in ["spot", "riderBG_0", "riderBG_1"] {
        if let Some(panel) = find_xml_mut(&mut row, name) {
            // The rank slot's color is a texture modulation, not a solid
            // rectangle behind the alpha mask.
            panel["attributes"]
                .as_array_mut()?
                .retain(|a| a["name"] != "color");
            set_xml_attr(panel, "rankTintSlot", &slot.to_string());
        }
    }
    if numbered || slot != 0 {
        let label = find_xml_mut(&mut row, "rid")?;
        set_xml_attr(label, "name", &format!("openkartRiderName{slot}"));
        set_xml_attr(label, "text", " ");
    }
    if numbered {
        let rank = find_xml_mut(&mut row, "rankStr")?;
        set_xml_attr(rank, "name", &format!("openkartRiderRank{slot}"));
        set_xml_attr(rank, "text", "1");
        row["name"] = "Container".into();
        set_xml_attr(&mut row, "name", &format!("openkartRiderRow{slot}"));
        Some(row)
    } else {
        // The portrait itself is drawn by the 3D rider pass.
        let height = if slot == 0 { 62 } else { 18 };
        Some(hud_xml_node(
            "Container",
            &[
                ("name", &format!("openkartRiderRow{slot}")),
                ("windowRect", &format!("0 0 204 {height}")),
            ],
            vec![hud_xml_node(
                "Container",
                &[("windowRect", &format!("4 0 204 {height}"))],
                vec![row],
            )],
        ))
    }
}

fn modern_rank_board(
    ghost_count: usize,
    load: impl FnOnce() -> Result<Option<(String, Value)>, String>,
) -> Result<Option<Value>, String> {
    // Time attack attaches the separate rank widget only for a race roster.
    if ghost_count == 0 {
        return Ok(None);
    }
    let (_, mut board) = load()?.ok_or("Missing rankBoard template")?;
    let count = find_xml_mut(&mut board, "riderCount").ok_or("Missing rider count")?;
    set_xml_attr(count, "text", &(ghost_count + 1).to_string());
    Ok(Some(board))
}

fn slot_spec(template: &Value, kind: &str) -> Result<SlotSpec, String> {
    let node = template["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["name"] == "Slot" && xml_attr(c, "type") == Some(kind))
        .ok_or_else(|| format!("Missing slot template {kind}"))?;
    let rect = |key| -> Result<[f64; 4], String> {
        let text = xml_attr(node, key).ok_or_else(|| format!("Missing slot {key}"))?;
        let numbers: Vec<f64> = text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(|n| n.parse::<f64>())
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        numbers
            .try_into()
            .map_err(|_| format!("Invalid slot {key}"))
    };
    let [x, y, w, h] = rect("rc")?;
    let [l, t, r, b] = rect("uvRc")?;
    let adjust = xml_attr(node, "adjustValue")
        .and_then(|v| v.parse().ok())
        .ok_or("Invalid slot adjustment")?;
    Ok(SlotSpec {
        rect: Rect::new(x, y, w, h),
        uv_pixels: Rect::from_edges(l, t, r, b),
        adjust,
    })
}
fn classic_finish_overlays(root: &mut Value, width: f64) -> Result<(), String> {
    let mut timing_rows = Vec::new();
    for (index, (name, result_name)) in [
        ("bestinfo", "openkartResultBest"),
        ("timeinfo", "openkartResultTime"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut row = find_xml_mut(root, name)
            .ok_or_else(|| format!("required timing row {name} missing"))?
            .clone();
        let authored_rect = xml_attr(&row, "windowRect").unwrap_or("");
        let edges: Vec<f64> = authored_rect
            .split_whitespace()
            .filter_map(|v| v.parse().ok())
            .collect();
        let [left, top, right, bottom] = edges.as_slice() else {
            return Err(format!("invalid {name} windowRect {authored_rect:?}"));
        };
        let row_width = right - left;
        let height = bottom - top;
        let x = (width - row_width) * 0.5;
        let y = 170. + index as f64 * (height + 6.);
        set_xml_attr(&mut row, "name", result_name);
        set_xml_attr(
            &mut row,
            "windowRect",
            &hud_rect_string(Rect::new(x, y, row_width, height)),
        );
        set_xml_attr(&mut row, "visible", "true");
        timing_rows.push(row);
    }
    let record = find_xml_mut(root, "newRecord").map(|node| {
        let mut record = node.clone();
        set_xml_attr(&mut record, "name", "openkartRecordWindow");
        record
    });
    let children = root["children"]
        .as_array_mut()
        .ok_or("invalid HUD root children")?;
    children.extend(record);
    children.push(hud_xml_node(
        "Container",
        &[
            ("name", "openkartClassicResult"),
            ("windowRect", &format!("0 0 {width} 300")),
            ("visible", "false"),
        ],
        timing_rows,
    ));
    Ok(())
}

fn time_digits(
    builder: &FlatTreeBuilder,
    root: Option<u32>,
    classic_prefix: &str,
) -> [Option<u32>; 3] {
    let Some(root) = root else { return [None; 3] };
    ["Min", "Sec", "Mil"].map(|part| {
        builder
            .find_under(root, &part.to_ascii_lowercase())
            .or_else(|| builder.find_under(root, &format!("{classic_prefix}{part}")))
    })
}

fn label_template(node: &mut Value, path: &str) {
    if node["name"] != "XmlFile" {
        set_xml_attr(node, "hudSourceTemplate", path);
    }
    for child in node["children"].as_array_mut().into_iter().flatten() {
        label_template(child, path);
    }
}

pub fn row_attr<'a>(row: &'a Value, name: &str) -> Option<&'a str> {
    row["attrs"]
        .as_array()?
        .iter()
        .find(|pair| pair[0] == name)
        .and_then(|pair| pair[1].as_str())
}

fn pause_popup_mut(root: &mut Value) -> Option<&mut Value> {
    root["children"].as_array_mut()?.iter_mut().find(|node| {
        node["children"].as_array().is_some_and(|children| {
            children.iter().any(|child| {
                child["name"] == "CaptionWindow" && xml_attr(child, "caption") == Some("#sb(menu)")
            })
        })
    })
}

#[cfg(test)]
fn pause_button_mut<'a>(node: &'a mut Value, field: &str, key: &str) -> Option<&'a mut Value> {
    if node["name"] == "StateButton" && xml_attr(node, field) == Some(key) {
        return Some(node);
    }
    node["children"]
        .as_array_mut()?
        .iter_mut()
        .find_map(|child| pause_button_mut(child, field, key))
}

fn p2626_slot_frame_index(tachometer: &str) -> Option<usize> {
    let path = tachometer.to_ascii_lowercase();
    // These legacy resource directory names are stored in Korean.
    if path.contains("tachometer\u{b514}\u{c149}\u{d2f0}\u{cf58}")
        || path.contains("tachometer\u{c624}\u{d1a0}\u{bd07}")
    {
        return Some(7);
    }
    match path.as_str() {
        "gui_/tachometer/nine/tacho.bml" => Some(8),
        "gui_/tachometer/nine_lodi/tacho.bml" => Some(9),
        "gui_/tachometer/dual/tacho.bml" => Some(10),
        _ => None,
    }
}

pub fn build_hud_ui_document(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_hud_ui_document_with_pause_labels(pack, load, modern_layout, false)
}

pub fn build_hud_ui_document_with_pause_labels(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document(pack, load, modern_layout, bitmap_baked_labels, false)
}

pub fn build_solo_hud_document(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_tachometer(
        pack,
        load,
        modern_layout,
        bitmap_baked_labels,
        ghost_roster,
        None,
    )
}

pub fn build_solo_hud_document_with_tachometer(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
    tachometer: Option<&str>,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_vehicle_art(
        pack,
        load,
        modern_layout,
        bitmap_baked_labels,
        ghost_roster,
        tachometer,
        VehicleHudArt::default(),
    )
}

pub fn build_solo_hud_document_with_vehicle_art(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
    tachometer: Option<&str>,
    art: VehicleHudArt,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_vehicle_art_and_items(
        pack,
        load,
        modern_layout,
        bitmap_baked_labels,
        ghost_roster,
        tachometer,
        art,
        &[],
    )
}

pub fn build_solo_hud_document_with_vehicle_art_and_items(
    pack: &str,
    load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_roster: bool,
    tachometer: Option<&str>,
    art: VehicleHudArt,
    slot_item_ids: &[u32],
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    build_solo_hud_document_with_ghost_count(
        pack,
        load,
        modern_layout,
        bitmap_baked_labels,
        usize::from(ghost_roster),
        tachometer,
        art,
        slot_item_ids,
    )
}

#[derive(Clone, Copy)]
struct HudBuild<'a> {
    pack: &'a str,
    modern_layout: bool,
    early_monocoque: bool,
    room_stage: Option<RoomHudStage>,
    art: VehicleHudArt,
    ghost_count: usize,
    slot_item_ids: &'a [u32],
}

impl HudBuild<'_> {
    fn observer(self) -> bool {
        matches!(self.room_stage, Some(RoomHudStage::Observer))
    }
}

pub fn build_solo_hud_document_with_ghost_count(
    pack: &str,
    mut load: impl FnMut(&[String]) -> Result<Option<(String, Value)>, String>,
    modern_layout: bool,
    bitmap_baked_labels: bool,
    ghost_count: usize,
    tachometer: Option<&str>,
    art: VehicleHudArt,
    slot_item_ids: &[u32],
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
    // The caller has already identified the archive. P3563 reports the
    // shared p3553 layout family, not the archive revision.
    let options = HudBuild {
        pack,
        modern_layout,
        early_monocoque: modern_layout && pack == "p2626",
        room_stage: art.room_stage.filter(|_| modern_layout),
        art,
        ghost_count,
        slot_item_ids,
    };
    let templates = templates::assemble(options, &mut load, bitmap_baked_labels, tachometer)?;
    let mut builder = FlatTreeBuilder::new();
    let root_id = builder.emit(&templates.root, None);
    let nodes = bindings::bind(options, &templates, &mut builder)?;
    finish_document(options, templates, builder, root_id, nodes)
}

fn finish_document(
    options: HudBuild<'_>,
    templates: templates::HudTemplates,
    builder: FlatTreeBuilder,
    root_id: u32,
    nodes: bindings::HudBindings,
) -> Result<HudUiDocument, Box<dyn std::error::Error>> {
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
    let templates::HudTemplates {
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
        solo_boost_template,
        has_rank_rows,
        ..
    } = templates;
    let bindings::HudBindings {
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
        required_panels,
    } = nodes;
    let PackNodes {
        finish_panel,
        result_panel,
        result_times,
        result_time,
        result_best,
        ..
    } = pack_nodes;
    let mut images =
        crate::assets::overlay_images_with_items(&slot_frame, modern_layout, slot_item_ids);
    if modern_layout && ghost_count == 0 {
        images.retain(|image| !matches!(image.token.as_str(), "big_num" | "st"));
    }
    let core_nodes = [
        pack_nodes.lap,
        pack_nodes.total_lap,
        pack_nodes.speed_text,
        pack_nodes.time[0],
        pack_nodes.time[1],
        pack_nodes.time[2],
    ];
    for (node, component) in core_nodes.into_iter().zip([
        "lap",
        "total lap",
        "speed",
        "minutes",
        "seconds",
        "milliseconds",
    ]) {
        if observer && component == "speed" {
            continue;
        }
        if node.is_none() && (component != "total lap" || !combined_lap) {
            return Err(format!("{stage_path}: required HUD {component} node missing").into());
        }
    }
    if room_stage.is_none() && result_time.iter().chain(&result_best).any(Option::is_none) {
        return Err(format!("{stage_path}: required result timing digits missing").into());
    }
    let required_nodes: Vec<_> = core_nodes
        .into_iter()
        .chain(pack_nodes.best)
        .chain(result_time)
        .chain(result_best)
        .chain([
            pack_nodes.speed_hand,
            pack_nodes.mq_gauge,
            pack_nodes.classic_rank,
        ])
        .flatten()
        .collect();
    let rows: BTreeMap<_, _> = builder
        .nodes
        .iter()
        .map(|row| (row["id"].as_u64().unwrap() as u32, row))
        .collect();
    let toggled = [
        minimap_node,
        finish_panel,
        result_panel,
        result_times,
        overlay_nodes.countdown,
    ];
    let required_groups: BTreeSet<_> = screen_groups
        .iter()
        .filter(|group| group.requirement == Requirement::Required)
        .map(|group| group.node)
        .chain(toggled.into_iter().flatten())
        .chain(required_panels.into_iter().flatten())
        .collect();
    let mut required_sources = BTreeMap::new();
    for (&id, &row) in &rows {
        let visible_subtree = builder
            .ancestors(id)
            .iter()
            .rev()
            .take_while(|&&ancestor| {
                row_attr(rows[&ancestor], "visible") != Some("false")
                    || toggled.contains(&Some(ancestor))
            })
            .any(|ancestor| required_groups.contains(ancestor));
        let template = row_attr(row, "hudSourceTemplate").unwrap_or(&stage_path);
        if !visible_subtree
            && !required_nodes.contains(&id)
            && art.solo_boost_template != Some(template)
        {
            continue;
        }
        let widget = row_attr(row, "name")
            .or_else(|| row["kind"].as_str())
            .unwrap_or("widget");
        let frame = row_attr(row, "frame").and_then(|name| {
            frames_xml.as_ref()?["children"]
                .as_array()?
                .iter()
                .find(|frame| frame["name"] == name)
        });
        let frame_document = frame.map(|frame| json!({"children": [frame]}));
        let own = collect_asset_tokens(std::slice::from_ref(row), None);
        let frame_parts = collect_asset_tokens(&[], frame_document.as_ref());
        let frame_template = frame
            .and_then(|frame| xml_attr(frame, "hudSourceTemplate"))
            .unwrap_or(template);
        for (token, template) in own
            .into_iter()
            .map(|token| (token, template))
            .chain(frame_parts.into_iter().map(|token| (token, frame_template)))
        {
            if images
                .iter()
                .any(|image| image.token.eq_ignore_ascii_case(&token))
            {
                continue;
            }
            required_sources
                .entry(token.to_ascii_lowercase())
                .or_insert_with(|| AuthoredSource {
                    layout,
                    widget: widget.into(),
                    template: template.into(),
                    token,
                });
        }
    }
    let mut asset_tokens = collect_asset_tokens(&builder.nodes, frames_xml.as_ref());
    for row in builder.nodes.iter().filter(|row| {
        row["id"]
            .as_u64()
            .is_some_and(|id| pause_buttons.contains(id as u32))
    }) {
        for token in openkart_native_ui::tree_source::state_icon_tokens(row)
            .into_iter()
            .flatten()
        {
            if !asset_tokens.contains(&token) {
                asset_tokens.push(token);
            }
        }
    }
    if early_monocoque {
        if let Some(close) = presentation_nodes.cancel.and_then(|id| rows.get(&id)) {
            if let Some(stem) = row_attr(close, "autoLoadImage").filter(|stem| !stem.is_empty()) {
                let template = row_attr(close, "hudSourceTemplate").unwrap_or(&stage_path);
                for state in 1..=4 {
                    let token = openkart_native_ui::tree_source::image_state(stem, state);
                    required_sources.insert(
                        token.to_ascii_lowercase(),
                        AuthoredSource {
                            layout,
                            widget: pause_menu::CLOSE_NAME.into(),
                            template: template.into(),
                            token: token.clone(),
                        },
                    );
                    if !asset_tokens.contains(&token) {
                        asset_tokens.push(token);
                    }
                }
            }
        }
    }
    let optional_sources = asset_tokens
        .iter()
        .map(|token| token.to_ascii_lowercase())
        .filter(|token| !required_sources.contains_key(token))
        .filter(|token| {
            !images.iter().any(|image| {
                image.token.as_str() == token.as_str() && image.requirement == Requirement::Required
            })
        })
        .collect();
    let skin = if unified_legacy {
        json!({
            "widgetFrames": {
                "CaptionWindow": "CaptionWindow", "TextButton": "TextButton",
                "Edit": "Edit", "PlaneCheckButton": "PlaneCheckButton", "ToolTipWindow": "Tooltip"
            },
            "frameAliases": {"BlueToolTip":"Tooltip", "GrayBorderToolTip":"Tooltip"},
            "missingFrameFallback": "NoFrameWarn",
            "fontStyleFallback": true,
            "comboRespectsShowFlag": true,
        })
    } else if themed_legacy
        && frames_xml
            .as_ref()
            .is_some_and(|xml| has_frame(xml, "NoFrameWarn"))
    {
        json!({"missingFrameFallback": "NoFrameWarn"})
    } else {
        Value::Null
    };
    let source = json!({
        "root": root_id,
        "sourceRows": true,
        "coordinateSpace": {"width": logical_size[0] as u32, "height": logical_size[1] as u32},
        "resources": {
            "frames": frames_xml.unwrap_or(Value::Null),
            "skin": skin,
            "assets": {},
        },
        "defaults": {},
        "nodes": builder.nodes,
    });
    Ok(HudUiDocument {
        slots,
        slot_style,
        stage_path,
        solo_boost_template,
        images,
        required_sources,
        optional_sources,
        source,
        roots,
        logical_size,
        combined_lap,
        minimap_node,
        minimap_ancestors,
        classic_row_gap: if unified_legacy { 6. } else { 10. },
        has_rank_rows,
        classic_rank_list,
        classic_rank_digit_ancestors,
        asset_tokens,
        pack_nodes,
        overlay_nodes,
        lap_action_nodes,
        screen_groups,
        presentation_nodes,
        pause_buttons,
        modern_layout,
    })
}

#[cfg(test)]
mod tests;
