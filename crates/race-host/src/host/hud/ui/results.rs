//! Direct races mount the pack's mqGameFinal pages in the existing HUD tree.
//! Optional receipts supply reward labels after the authority settles.
mod score;
#[cfg(test)]
mod tests;

use self::score::ScoreBoards;
use super::*;
use crate::{desktop::room::Results, RaceMode};
use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr as set, xml_attr};
use openkart_race_hud::{
    document::{row_attr, HudUiDocument},
    format_classic_time,
    pause_menu::{locale, string_bag_text},
};

const ROOT: &str = "stage_/mqGameFinal";
const TEAMS: [&str; 4] = ["red", "blue", "green", "yellow"];
const TWO_TEAMS: [&str; 2] = ["red", "blue"];
const FOUR_TEAMS: [&str; 4] = ["red", "yellow", "green", "blue"];
const PERSONAL_RANK_TINT: &str = "255 152 241 25";

/// The two final pages share a fullscreen desktop with the podium labels.
/// Pick the pack's resolution before fitting the entire canvas to the window.
/// During the race and the race-over action the driving HUD still owns the fit.
pub(super) fn display_layout(
    metrics: ViewportMetrics,
    driving_size: [f64; 2],
    room: &Results,
) -> DisplayLayout {
    let [w, h] = metrics.physical;
    let size = if !room.native_pages || room.page().is_none() {
        driving_size
    } else if u64::from(w) * 3 <= u64::from(h) * 4 {
        [1400., 1050.]
    } else if w >= 1920 && h >= 1080 {
        [1920., 1080.]
    } else {
        [1600., 900.]
    };
    DisplayLayout::from_metrics(metrics.physical, metrics.scale_factor, size, true)
}

fn four_teams(room: &Results) -> bool {
    room.scores.len() == 4
        && (1..=4).all(|team| room.scores.iter().any(|score| score.team_id == team))
}

fn team_color(team: u8, four: bool) -> Option<&'static str> {
    let names = if four { &FOUR_TEAMS } else { &TEAMS };
    names.get(usize::from(team.checked_sub(1)?)).copied()
}

fn load(client: &mut Client<'_>, name: &str) -> Result<Value, String> {
    let path = format!("{ROOT}/{name}@zz.bml");
    load_bml_xml(client, &[path.clone()])?
        .map(|(_, xml)| xml)
        .ok_or_else(|| format!("Missing {path}"))
}

fn node<'a>(parent: &'a mut Value, key: &str) -> Result<&'a mut Value, String> {
    find_xml_mut(parent, key).ok_or_else(|| format!("Missing mqGameFinal control {key}"))
}

fn children(n: &mut Value) -> Result<&mut Vec<Value>, String> {
    n["children"]
        .as_array_mut()
        .ok_or("Invalid mqGameFinal children".into())
}

fn image_size(client: &mut Client<'_>, token: &str) -> Result<[u32; 2], String> {
    let candidate = format!("{ROOT}/{token}.png");
    let (path, bytes) = client
        .find_ui(std::slice::from_ref(&candidate))?
        .ok_or_else(|| format!("Missing {candidate}"))?;
    decode_image(&path, &bytes).map(|(size, _)| size)
}

fn resize_width_or_height(node: &mut Value, index: usize, size: u32) -> Result<(), String> {
    let mut rect: [u32; 4] = xml_attr(node, "leftTopWH")
        .into_iter()
        .flat_map(str::split_whitespace)
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .and_then(|parts| parts.try_into().ok())
        .ok_or("Invalid result panel rectangle")?;
    rect[index] = size;
    let [x, y, w, h] = rect;
    set(node, "leftTopWH", &format!("{x} {y} {w} {h}"));
    Ok(())
}

pub(super) fn is_window(n: &Value) -> bool {
    xml_attr(n, "name") == Some("final.window")
}

pub(super) fn window(
    client: &mut Client<'_>,
    mode: RaceMode,
    count: usize,
) -> Result<Value, String> {
    let speed_team = mode == RaceMode::SpeedTeam;
    let mut stage = load(client, "stage_window")?;
    children(&mut stage)?.retain(|n| xml_attr(n, "name") == Some("resultCon"));
    set(&mut stage, "name", "final.window");
    set(&mut stage, "visible", "false");
    let page = if speed_team {
        "speedTeam_page1"
    } else {
        "default_page1"
    };
    let mut left = load(client, page)?;
    let list = node(&mut left, "resultList")?;
    let mut line = load(client, &format!("{page}_line"))?;
    // The speed-team template puts the rider's points inside timeCon1.
    children(&mut line)?.retain(|n| match xml_attr(n, "name") {
        Some("titleCont") => false,
        Some("timeCon2") => !speed_team,
        _ => true,
    });
    set(node(&mut line, "timeCon1")?, "visible", "true");
    if !speed_team {
        let kart = node(node(&mut line, "timeCon2")?, "kartOn")?;
        set(kart, "text", "");
    }
    for i in 0..count {
        let mut row = line.clone();
        bind_highlight_names(&mut row, &i.to_string())?;
        let bg = node(&mut row, "bg")?;
        set(bg, "visible", "true");
        set(bg, "image", &background(i, 1));
        // The default row's team Panel is narrower than the score row.
        // Reuse its full-size image board for team item races.
        let background = if speed_team { "team" } else { "bg" };
        set(
            node(&mut row, background)?,
            "name",
            &format!("final.{i}.team"),
        );
        for field in ["rank", "id", "timeCon1", "time", "meLine", "tp"] {
            if field == "tp" && !speed_team {
                continue;
            }
            set(
                node(&mut row, field)?,
                "name",
                &format!("final.{i}.{field}"),
            );
        }
        if !speed_team {
            let kart_time = node(&mut row, "timeCon2")?;
            set(kart_time, "name", &format!("final.{i}.timeCon2"));
            for (name, key) in [("time", "kartTime"), ("kartOn", "kartName")] {
                set(node(kart_time, name)?, "name", &format!("final.{i}.{key}"));
            }
        }
        children(list)?.push(row);
    }
    set(list, "name", "final.list");
    children(&mut stage)?.push(left);
    if speed_team {
        let right = load(client, "speedTeam_RightPage1")?;
        for four in [false, true] {
            children(&mut stage)?.push(score_window(client, right.clone(), four)?);
        }
    }
    details(
        client,
        &mut stage,
        speed_team || mode == RaceMode::ItemTeam,
        count,
    )?;
    Ok(stage)
}

fn score_window(client: &mut Client<'_>, mut page: Value, four: bool) -> Result<Value, String> {
    let prefix = if four {
        "final.scores4"
    } else {
        "final.scores"
    };
    set(&mut page, "name", prefix);
    set(&mut page, "align", "right");
    let template = node(&mut page, "tpBoardTemplate")?.clone();
    let mut widths = [None; 4];
    if four {
        let backgrounds = node(&mut page, "background")?;
        let panel = node(backgrounds, "bgTemplate")?.clone();
        children(backgrounds)?.clear();
        for (i, color) in FOUR_TEAMS.into_iter().enumerate() {
            let mut panel = panel.clone();
            let token = format!("scoreBox_{color}@zz");
            let [width, height] = image_size(client, &token)?;
            set(&mut panel, "texture", &token);
            set(&mut panel, "leftTopWH", &format!("0 0 {width} {height}"));
            widths[i] = Some(width);
            children(backgrounds)?.push(panel);
        }
        resize_width_or_height(backgrounds, 2, widths.iter().flatten().sum())?;
    }
    let list = node(&mut page, "scoreBox")?;
    if four {
        resize_width_or_height(list, 2, widths.iter().flatten().sum())?;
    }
    let boards = children(list)?;
    boards.clear();
    for (i, width) in widths
        .into_iter()
        .take(if four { 4 } else { 2 })
        .enumerate()
    {
        let mut score = template.clone();
        if let Some(width) = width {
            resize_width_or_height(&mut score, 2, width)?;
        }
        let board = node(&mut score, "board")?;
        set(board, "centerAlign", "true");
        set(board, "name", &format!("{prefix}.{i}"));
        boards.push(score);
    }
    Ok(page)
}

fn background(index: usize, page: u8) -> String {
    let part = match index {
        0 => "Top",
        8 => "Bottom",
        _ => "Mid",
    };
    format!("bg{part}_{page}")
}

fn bind_highlight_names(row: &mut Value, key: &str) -> Result<(), String> {
    let tint = node(row, "colorBg")?;
    set(tint, "name", &format!("final.{key}.colorBg"));
    for (i, panel) in children(tint)?.iter_mut().enumerate() {
        set(panel, "name", &format!("final.{key}.tint{i}"));
    }
    Ok(())
}

fn detail_row(line: &Value, key: &str, rank: Option<usize>) -> Result<Value, String> {
    let mut row = line.clone();
    children(&mut row)?.retain_mut(|child| {
        if xml_attr(child, "name").is_some() {
            return true;
        }
        find_xml_mut(child, "id").is_some() || find_xml_mut(child, "normalUserRp").is_some()
    });
    if let Some(parent) = children(&mut row)?.iter_mut().find(|c| {
        c["children"]
            .as_array()
            .is_some_and(|nodes| nodes.iter().any(|n| xml_attr(n, "name") == Some("id")))
    }) {
        children(parent)?.retain(|n| matches!(xml_attr(n, "name"), Some("id" | "gid")));
    }
    set(&mut row, "name", key);
    for name in ["id", "meLine", "gid"] {
        set(
            node(&mut row, name)?,
            "name",
            &format!("final.{key}.{name}"),
        );
    }
    bind_highlight_names(&mut row, key)?;
    let rewards = children(&mut row)?
        .iter_mut()
        .find(|parent| {
            parent["children"].as_array().is_some_and(|nodes| {
                nodes
                    .iter()
                    .any(|n| xml_attr(n, "name") == Some("normalUserRp"))
            })
        })
        .ok_or("Missing result reward columns")?;
    children(rewards)?.retain(|panel| xml_attr(panel, "name") != Some("rankUserRp"));
    for (value, panel) in [("rp", "normalUserRp"), ("lucci", "lucci")] {
        let group = children(rewards)?
            .iter_mut()
            .find(|child| {
                child["children"]
                    .as_array()
                    .is_some_and(|nodes| nodes.iter().any(|n| xml_attr(n, "name") == Some(value)))
            })
            .ok_or("Missing result reward field")?;
        set(group, "visible", "false");
        set(group, "name", &format!("final.{key}.{panel}"));
        let amount = node(group, value)?;
        set(amount, "name", &format!("final.{key}.{value}Value"));
        set(amount, "text", "");
        let label = children(group)?
            .iter_mut()
            .find(|node| xml_attr(node, "name").is_none())
            .ok_or("Missing result reward label")?;
        set(label, "name", &format!("final.{key}.{value}Label"));
    }
    if let Some(i) = rank {
        set(node(&mut row, "bg")?, "image", &background(i, 2));
        set(node(&mut row, "rank")?, "name", &format!("{key}.rank"));
    }
    Ok(row)
}

fn details(
    client: &mut Client<'_>,
    stage: &mut Value,
    team: bool,
    count: usize,
) -> Result<(), String> {
    // The admitted teams arrive after the HUD is mounted. Keep the individual
    // list for grids which do not fit the pack's two four-seat team boxes.
    let mut solo = load(client, "default_page2")?;
    let line = load(client, "default_page2_line")?;
    set(&mut solo, "name", "final.personal");
    for i in 0..count {
        children(&mut solo)?.push(detail_row(&line, &format!("detail.{i}"), Some(i))?);
    }
    children(stage)?.push(solo);
    if team {
        let line = load(client, "team_page2_line")?;
        let page = load(client, "team_page2")?;
        for (key, teams, suffix, slots) in [
            ("teams", TWO_TEAMS.as_slice(), "", 4),
            ("teams4", FOUR_TEAMS.as_slice(), "_duo", 2),
        ] {
            let mut page = page.clone();
            let group = node(&mut page, "template")?.clone();
            children(&mut page)?.clear();
            set(&mut page, "name", &format!("final.{key}"));
            for (i, color) in teams.iter().enumerate() {
                let mut group = group.clone();
                let image = format!("{color}Box{suffix}@zz");
                let [width, height] = image_size(client, &image)?;
                let panel = node(&mut group, "backPanel")?;
                set(panel, "image", &image);
                set(panel, "windowRect", &format!("0 0 {width} {height}"));
                resize_width_or_height(&mut group, 3, height)?;
                let list = node(&mut group, "list")?;
                for slot in 0..slots {
                    children(list)?.push(detail_row(&line, &format!("{key}.{i}.{slot}"), None)?);
                }
                children(&mut page)?.push(group);
            }
            children(stage)?.push(page);
        }
        let mut right = load(client, "team_RightPage2")?;
        set(&mut right, "name", "final.winner");
        set(node(&mut right, "resultPerfect")?, "visible", "false");
        children(stage)?.push(right);
    }
    Ok(())
}

struct Detail {
    root: u32,
    name: u32,
    highlight: Highlight,
    guild: u32,
    rp: [u32; 2],
    lucci: [u32; 2],
    rank: Option<u32>,
}

type Attributes = HashMap<(u32, &'static str), String>;
fn text(attrs: &mut Attributes, id: u32, value: String) {
    attrs.insert((id, "displayText"), value.clone());
    attrs.insert((id, "text"), value);
}

struct Highlight {
    frame: u32,
    tint: u32,
    panels: [u32; 2],
}

impl Highlight {
    fn bind(field: impl Fn(&str) -> Result<u32, String>) -> Result<Self, String> {
        Ok(Self {
            frame: field("meLine")?,
            tint: field("colorBg")?,
            panels: [field("tint0")?, field("tint1")?],
        })
    }

    fn patch(&self, attrs: &mut Attributes, local: bool, value: Option<&str>) {
        attrs.insert((self.frame, "visible"), local.to_string());
        let value = value.filter(|_| local);
        attrs.insert((self.tint, "visible"), value.is_some().to_string());
        if let Some(color) = value {
            for id in self.panels {
                attrs.insert((id, "hudTint"), color.into());
            }
        }
    }
}

impl Detail {
    fn patch(
        &self,
        attrs: &mut Attributes,
        row: Option<&crate::desktop::room::Row>,
        room: &Results,
        tint: Option<&str>,
    ) {
        attrs.insert((self.root, "visible"), row.is_some().to_string());
        if let Some(row) = row {
            text(attrs, self.name, row.name.clone());
            self.highlight
                .patch(attrs, room.slot == Some(row.slot), tint);
            if let Some(id) = self.rank {
                text(
                    attrs,
                    id,
                    row.rank.map_or_else(|| "x".into(), |r| r.to_string()),
                );
            }
            let data = room.details_by_seat.get(row.slot);
            let guild = data.and_then(|data| data.guild.as_ref());
            attrs.insert((self.guild, "visible"), guild.is_some().to_string());
            if let Some(guild) = guild {
                attrs.insert((self.guild, "guildText"), guild.clone());
            }
            for ([panel, value], amount) in [
                (self.rp, data.and_then(|data| data.rp)),
                (self.lucci, data.and_then(|data| data.lucci)),
            ] {
                attrs.insert((panel, "visible"), amount.is_some().to_string());
                if let Some(amount) = amount {
                    text(attrs, value, format!("+ {amount}"));
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Column {
    id: u32,
    width: f64,
}

impl Column {
    fn bind(node: &Value, id: u32) -> Result<Self, String> {
        let width = row_attr(node, "leftTopWH")
            .and_then(|rect| rect.split_whitespace().nth(2))
            .or_else(|| row_attr(node, "windowSize")?.split_whitespace().next())
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|w| *w > 0)
            .ok_or_else(|| format!("Missing result panel width for {id}"))?;
        Ok(Self {
            id,
            width: f64::from(width),
        })
    }
}

struct TeamGroups {
    list: Column,
    groups: Vec<Vec<Detail>>,
}

struct TeamDetails {
    two: TeamGroups,
    four: TeamGroups,
    right: Column,
    winner: u32,
    perfect: u32,
    tints: [Option<String>; 4],
}

impl TeamDetails {
    fn tint(&self, team: u8, four: bool) -> Option<&str> {
        let color = team_color(team, four)?;
        let index = TEAMS.iter().position(|&alias| alias == color)?;
        self.tints[index].as_deref()
    }
}

struct Line {
    rank: u32,
    name: u32,
    time_panel: u32,
    time: u32,
    kart: Option<KartTime>,
    highlight: Highlight,
    team: u32,
    points: Option<u32>,
}

struct KartTime {
    panel: u32,
    time: u32,
    name: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(super) struct ScoreGlyph {
    previous: u8,
    current: u8,
    offset: f32,
}

pub(super) type ScoreRoll = [Option<(u32, [ScoreGlyph; 3])>; 4];

pub(in crate::host::hud) struct Bindings {
    pub(super) retire: String,
    pub(super) kart_names: Vec<Option<String>>,
    pub(super) reward_glyphs: String,
    pub(super) root: u32,
    list: Column,
    rank: u32,
    rank_group: u32,
    hide: Vec<u32>,
    lines: Vec<Line>,
    scores: Option<[ScoreBoards; 2]>,
    personal: Column,
    details: Vec<Detail>,
    teams: Option<TeamDetails>,
}

impl Bindings {
    pub(super) fn bind(
        client: &mut Client<'_>,
        doc: &mut HudUiDocument,
        mode: RaceMode,
        kart_items_by_seat: &[Option<u16>],
    ) -> Result<Self, String> {
        let (_, bag) = load_bml_xml(client, &["etc_/baseStringBag.xml".into()])?
            .ok_or("Missing base string bag")?;
        let display_text = |key| {
            string_bag_text(&bag, key, locale(client.region(), client.pack_region()))
                .or_else(|| string_bag_text(&bag, key, client.pack_region()))
        };
        let retire = display_text("#sb(retire)").unwrap_or("DNF").to_owned();
        let rp = display_text("#sb(rp)").unwrap_or("RP");
        let lucci = display_text("#sb(lucci)").unwrap_or("LUCCI");
        let reward_glyphs = format!("+ {rp}{lucci}");
        doc.roots.push(ROOT.into());
        let speed_team = mode == RaceMode::SpeedTeam;
        let kart_names = if speed_team || kart_items_by_seat.iter().all(Option::is_none) {
            Vec::new()
        } else {
            let locales =
                crate::discovery::region_order(client.region(), client.region_override().is_some());
            let names = crate::discovery::load_item_names(client, &locales);
            kart_items_by_seat
                .iter()
                .map(|&item| names.get(&("3".into(), item?.to_string())).cloned())
                .collect()
        };
        let teams = speed_team || mode == RaceMode::ItemTeam;
        let winners = TEAMS.map(|t| format!("{t}Win@zz"));
        let images = TEAMS.map(|t| format!("{t}Bg"));
        for n in doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing result nodes")?
        {
            if let Some(label) = row_attr(n, "name").and_then(|key| {
                key.starts_with("final.").then_some(())?;
                if key.ends_with(".rpLabel") {
                    Some(rp)
                } else if key.ends_with(".lucciLabel") {
                    Some(lucci)
                } else {
                    None
                }
            }) {
                let attr = n["attrs"]
                    .as_array_mut()
                    .and_then(|attrs| attrs.iter_mut().find(|pair| pair[0] == "text"))
                    .ok_or("Missing result reward text")?;
                attr[1] = label.into();
                n["meta"]["displayText"] = label.into();
            }
            if teams {
                if row_attr(n, "name") == Some("resultWinteam") {
                    for token in &winners {
                        n["meta"]["imageAliases"][token] = json!(token);
                    }
                }
                if row_attr(n, "name")
                    .is_some_and(|k| k.starts_with("final.") && k.ends_with(".team"))
                {
                    for token in &images {
                        n["meta"]["imageAliases"][token] = json!(token);
                    }
                }
            }
        }
        if teams {
            doc.asset_tokens.extend(images);
            doc.asset_tokens.extend(winners);
        }
        let nodes = doc.source["nodes"]
            .as_array()
            .ok_or("Missing result nodes")?;
        let find = |key: &str| {
            nodes
                .iter()
                .find(|n| row_attr(n, "name") == Some(key))
                .ok_or_else(|| format!("Missing result node {key}"))
        };
        let id = |key: &str| {
            find(key)?["id"]
                .as_u64()
                .map(|id| id as u32)
                .ok_or_else(|| format!("Missing result node {key}"))
        };
        let column = |key: &str| Column::bind(find(key)?, id(key)?);
        let list = column("final.list")?;
        let count = nodes
            .iter()
            .filter_map(|n| row_attr(n, "name"))
            .filter(|k| k.starts_with("final.") && k.ends_with(".time"))
            .count();
        let mut lines = Vec::new();
        for i in 0..count {
            let field = |name: &str| id(&format!("final.{i}.{name}"));
            lines.push(Line {
                rank: field("rank")?,
                name: field("id")?,
                time_panel: field("timeCon1")?,
                time: field("time")?,
                kart: if speed_team {
                    None
                } else {
                    Some(KartTime {
                        panel: field("timeCon2")?,
                        time: field("kartTime")?,
                        name: field("kartName")?,
                    })
                },
                highlight: Highlight::bind(field)?,
                team: field("team")?,
                points: speed_team.then(|| field("tp")).transpose()?,
            });
        }
        let detail = |key: &str, ranked: bool| -> Result<Detail, String> {
            let field = |name: &str| id(&format!("final.{key}.{name}"));
            Ok(Detail {
                root: id(key)?,
                name: field("id")?,
                highlight: Highlight::bind(field)?,
                guild: field("gid")?,
                rp: [field("normalUserRp")?, field("rpValue")?],
                lucci: [field("lucci")?, field("lucciValue")?],
                rank: ranked.then(|| id(&format!("{key}.rank"))).transpose()?,
            })
        };
        let groups = |key: &str, count, seats| -> Result<TeamGroups, String> {
            let groups = (0..count)
                .map(|index| {
                    (0..seats)
                        .map(|i| detail(&format!("{key}.{index}.{i}"), false))
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(TeamGroups {
                list: column(&format!("final.{key}"))?,
                groups,
            })
        };
        let scores = |key: &str, count| -> Result<ScoreBoards, String> {
            let mut ids = [None; 4];
            for (i, node) in ids.iter_mut().take(count).enumerate() {
                *node = Some(id(&format!("{key}.{i}"))?);
            }
            ScoreBoards::bind(column(key)?, ids, find(&format!("{key}.0"))?)
        };
        Ok(Self {
            personal: column("final.personal")?,
            details: (0..count)
                .map(|i| detail(&format!("detail.{i}"), true))
                .collect::<Result<_, _>>()?,
            teams: if teams {
                let paints = crate::discovery::PaintTable::load(client);
                Some(TeamDetails {
                    two: groups("teams", 2, 4)?,
                    four: groups("teams4", 4, 2)?,
                    right: column("final.winner")?,
                    winner: id("resultWinteam")?,
                    perfect: id("resultPerfect")?,
                    // P3563's red, blue, green and yellow decoration dye IDs.
                    tints: [1, 6, 4, 2].map(|id| {
                        let [a, r, g, b] = paints.by_color_id(id)?.rank.to_be_bytes();
                        Some(format!("{a} {r} {g} {b}"))
                    }),
                })
            } else {
                None
            },
            retire,
            kart_names,
            reward_glyphs,
            root: id("final.window")?,
            list,
            rank: id("riderRank")?,
            rank_group: id("riderRankCon")?,
            hide: [
                doc.pack_nodes.result_panel,
                doc.pack_nodes.finish_panel,
                doc.pack_nodes.new_record,
                doc.presentation_nodes.screen,
            ]
            .into_iter()
            .flatten()
            .collect(),
            lines,
            scores: if speed_team {
                Some([scores("final.scores", 2)?, scores("final.scores4", 4)?])
            } else {
                None
            },
        })
    }

    pub(super) fn patch(
        &mut self,
        room: &Results,
        attrs: &mut HashMap<(u32, &'static str), String>,
        offsets: &mut BTreeMap<u32, f64>,
    ) -> Option<ScoreRoll> {
        let page = room.page();
        let visible = page.is_some();
        attrs.insert((self.root, "visible"), visible.to_string());
        if !room.rows.is_empty() {
            for &id in &self.hide {
                attrs.insert((id, "visible"), "false".into());
            }
        }
        let Some((second, slide)) = page else {
            for boards in self.scores.iter_mut().flatten() {
                boards.reset();
            }
            return None;
        };
        let local = room
            .rows
            .iter()
            .find(|r| self.teams.is_none() && Some(r.slot) == room.slot && r.finish.is_some())
            .and_then(|r| r.rank);
        attrs.insert((self.rank_group, "visible"), local.is_some().to_string());
        if let Some(rank) = local {
            text(attrs, self.rank, rank.to_string());
        }
        attrs.insert((self.list.id, "visible"), (!second).to_string());
        let four = four_teams(room);
        let team_count = if four { 4 } else { 2 };
        let seats = 8 / usize::from(team_count);
        let grouped = self.teams.is_some()
            && room
                .rows
                .iter()
                .all(|r| r.team.is_some_and(|id| (1..=team_count).contains(&id)))
            && (1..=team_count).all(|team| {
                (1..=seats).contains(&room.rows.iter().filter(|r| r.team == Some(team)).count())
            });
        attrs.insert(
            (self.personal.id, "visible"),
            (second && !grouped).to_string(),
        );
        if let Some(teams) = &self.teams {
            attrs.insert(
                (teams.two.list.id, "visible"),
                (second && grouped && !four).to_string(),
            );
            attrs.insert(
                (teams.four.list.id, "visible"),
                (second && grouped && four).to_string(),
            );
            let color = crate::TeamScore::winner(&room.scores).and_then(|id| team_color(id, four));
            attrs.insert(
                (teams.right.id, "visible"),
                (second && color.is_some()).to_string(),
            );
            attrs.insert(
                (teams.perfect, "visible"),
                (second && color.is_some() && room.perfect == Some(true)).to_string(),
            );
            if second {
                if let Some(color) = color {
                    attrs.insert((teams.winner, "texture"), format!("{color}Win@zz"));
                    offsets.insert(teams.right.id, teams.right.width * slide);
                }
                if grouped {
                    let list = if four { &teams.four } else { &teams.two };
                    offsets.insert(list.list.id, -list.list.width * slide);
                    for (group, team) in list.groups.iter().zip(1..=team_count) {
                        let mut rows = room.rows.iter().filter(|r| r.team == Some(team));
                        let tint = teams.tint(team, four);
                        for d in group {
                            d.patch(attrs, rows.next(), room, tint);
                        }
                    }
                }
            }
        }
        if second {
            for boards in self.scores.iter_mut().flatten() {
                attrs.insert((boards.column.id, "visible"), "false".into());
                boards.reset();
            }
            if !grouped {
                offsets.insert(self.personal.id, -self.personal.width * slide);
                for (d, r) in self.details.iter().zip(&room.rows) {
                    let tint = if let Some(team) = r.team {
                        self.teams.as_ref().and_then(|teams| teams.tint(team, four))
                    } else {
                        Some(PERSONAL_RANK_TINT)
                    };
                    d.patch(attrs, Some(r), room, tint);
                }
            }
            return None;
        }
        offsets.insert(self.list.id, -self.list.width * slide);
        for (line, row) in self.lines.iter().zip(&room.rows) {
            text(
                attrs,
                line.rank,
                row.rank.map_or_else(|| "x".into(), |rank| rank.to_string()),
            );
            text(attrs, line.name, row.name.clone());
            let elapsed = row.finish.filter(|_| row.rank.is_some()).map_or_else(
                || self.retire.clone(),
                |ms| format_classic_time(ms).join(":"),
            );
            let kart_name = self.kart_names.get(row.slot).and_then(Option::as_ref);
            let time = if let Some(kart) = &line.kart {
                attrs.insert((kart.panel, "visible"), kart_name.is_some().to_string());
                attrs.insert(
                    (line.time_panel, "visible"),
                    kart_name.is_none().to_string(),
                );
                if let Some(name) = kart_name {
                    text(attrs, kart.name, name.clone());
                    kart.time
                } else {
                    line.time
                }
            } else {
                line.time
            };
            text(attrs, time, elapsed);
            let tint = if let Some(team) = row.team {
                self.teams
                    .as_ref()
                    .and_then(|team_details| team_details.tint(team, four))
            } else {
                Some(PERSONAL_RANK_TINT)
            };
            line.highlight
                .patch(attrs, room.slot == Some(row.slot), tint);
            if let Some(color) = row.team.and_then(|id| team_color(id, four)) {
                attrs.insert((line.team, "visible"), "true".into());
                attrs.insert((line.team, "image"), format!("{color}Bg"));
            }
            if let Some(id) = line.points {
                text(
                    attrs,
                    id,
                    row.rank.map_or_else(
                        || "-".into(),
                        |r| crate::match_rules::TEAM_POINTS[usize::from(r) - 1].to_string(),
                    ),
                );
            }
        }
        if let Some(boards) = &mut self.scores {
            let pair = room.scores.len() == 2
                && [1, 2]
                    .into_iter()
                    .all(|team| room.scores.iter().any(|s| s.team_id == team));
            let mut roll = None;
            let [two, quad] = boards;
            for (board, visible, order) in
                [(two, pair, &[2, 1][..]), (quad, four, &[1, 2, 3, 4][..])]
            {
                let right = board.column;
                attrs.insert((right.id, "visible"), visible.to_string());
                if visible {
                    offsets.insert(right.id, right.width * slide);
                    let mut points = [0; 4];
                    for (i, team) in order.iter().enumerate() {
                        let score = room
                            .scores
                            .iter()
                            .find(|s| &s.team_id == team)
                            .unwrap()
                            .points;
                        points[i] = score;
                        text(attrs, board.nodes[i].unwrap(), score.to_string());
                    }
                    roll = Some(board.sample(room.score_roll_age(), points));
                } else {
                    board.reset();
                }
            }
            return roll;
        }
        None
    }
}
