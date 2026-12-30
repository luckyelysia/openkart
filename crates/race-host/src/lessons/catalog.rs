use super::{devil, swap, targets};
use crate::{
    assets::{document, rows, table_attr as attr, Client},
    host::ghost::outrun::{self, OutRun},
    SpeedGrade,
};
use openkart_rules::lesson::items::Exercise;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    /// Numeric value of the hexadecimal challenge key.
    Exam(u8),
    /// Decimal school course number (step for catalogs with shared runners).
    School(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Driving,
    Timed,
    SpeedBoosterUse,
    ChangeItem,
    Items(Exercise),
    OutRun,
    Swap,
    Devil,
    Targets,
    Ranked,
    Unsupported,
}

#[derive(Debug)]
pub struct Course {
    pub(super) p2626: bool,
    pub(super) legacy_pack: Option<&'static str>,
    pub(super) speed: Option<crate::SpeedGrade>,
    pub key: Id,
    pub title: String,
    pub track: String,
    pub limit_ms: Option<u32>,
    pub laps: u32,
    pub kind: Kind,
    pub grade: Option<u8>,
    pub(crate) wrong_way_off: bool,
    pub school_kart: Option<String>,
    pub(super) school_kart_id: Option<u16>,
    pub(crate) school_item_slots: Option<u32>,
    pub(crate) hide_minimap: bool,
    pub(crate) hide_timer: bool,
    pub start_hint: Option<String>,
    pub pass_message: Option<String>,
}

fn number(node: &Value, key: &str) -> Result<u32, String> {
    attr(node, key)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Invalid course field {key}"))
}

// The same exercises have different school numbers and deadlines across
// catalogs. Check both the runner and its authored loadout before admission.
fn item_kind(row: &Value, runner: u8, legacy: bool) -> Kind {
    let route = |track, time| {
        attr(row, "track") == Some(track)
            && attr(row, "time") == Some(time)
            && attr(row, "lap").unwrap_or("1") == "1"
            && attr(row, "wrongWayOff") == Some(if legacy { "true" } else { "TRUE" })
            && attr(row, "itemslot1").is_none()
            && attr(row, "nonLimitItem").is_none()
            && attr(row, "speed").is_none()
    };
    match (
        runner,
        attr(row, "itemSlotCnt"),
        attr(row, "itemslot0"),
        attr(row, "cubeItem"),
    ) {
        (1, Some("1"), None, Some("booster")) if route("village_L01_02", "10000") => {
            Kind::Items(Exercise::Pickup)
        }
        (6, None, None, None)
            if route("village_L03_04", if legacy { "15000" } else { "13900" }) =>
        {
            Kind::Items(Exercise::Escape)
        }
        (7, Some("1"), Some("shield"), None)
            if route("village_L02_03", if legacy { "10000" } else { "8000" }) =>
        {
            Kind::Items(Exercise::Shield)
        }
        _ => Kind::Unsupported,
    }
}

fn legacy_kind(id: u8, row: &Value) -> Kind {
    match (id, attr(row, "type")) {
        (0, Some("2")) => Kind::Driving,
        (2 | 12, Some("1")) | (4 | 13..=18, Some("2")) => Kind::Timed,
        (1 | 6 | 7, Some("1")) => item_kind(row, id, true),
        (3 | 5 | 8, Some("1")) if targets::classic(id, row).is_some() => Kind::Targets,
        (10, Some("1")) if devil::classic(row) => Kind::Devil,
        // The original timing for Angel and local protection of a teammate is UNKNOWN.
        (11, _) => Kind::Unsupported,
        (9, Some("1"))
            if attr(row, "track") == Some("village_C107")
                && attr(row, "itemslot0") == Some("timeBomb")
                && attr(row, "itemslot1") == Some("magnet")
                && attr(row, "oneTime") == Some("true") =>
        {
            Kind::ChangeItem
        }
        _ => Kind::Unsupported,
    }
}

// Challenge IDs are hexadecimal. Validate the base loadout independently
// of school rows, including defaults for omitted slots and the CN time delta.
fn exam_kind(id: u8, row: &Value, locale: &Value) -> Kind {
    let get = |key| attr(row, key);
    if get("track").is_none()
        || attr(locale, "track").is_some()
        || attr(locale, "time") != (id == 0x41).then_some("2000")
        || [
            "speed",
            "step",
            "itemslot2",
            "nonLimitItem",
            "startTutoScene",
        ]
        .iter()
        .any(|key| get(key).is_some() || attr(locale, key).is_some())
        || [
            "itemSlotCnt",
            "itemslot0",
            "itemslot1",
            "cubeItem",
            "targetName",
            "lap",
            "type",
        ]
        .iter()
        .any(|key| attr(locale, key).is_some())
    {
        return Kind::Unsupported;
    }
    if targets::exam(id, row).is_some() {
        return Kind::Targets;
    }
    let (kind, track, time, opening) = match id {
        0x01 => (
            Kind::Items(Exercise::Pickup),
            "village_L01_02",
            "10000",
            None,
        ),
        0x02 => (
            Kind::Items(Exercise::Booster),
            "village_C001",
            "10000",
            Some("booster"),
        ),
        0x12 => (
            Kind::Items(Exercise::Shield),
            "village_L02_03",
            "15000",
            Some("shield"),
        ),
        0x16 => (Kind::Swap, "village_C107", "8000", Some("timeBomb")),
        0x21 => (Kind::Devil, "village_L03_02", "18000", None),
        0x23 if get("id") == Some("0x23") && get("require") == Some("0x22") => (
            Kind::Items(Exercise::Escape),
            "village_L03_04",
            "15000",
            None,
        ),
        0x41 => (Kind::Devil, "village_C114", "42000", None),
        _ => return Kind::Unsupported,
    };
    let swap = id == 0x16;
    if get("type") == Some(if id == 0x41 { "4" } else { "1" })
        && get("track") == Some(track)
        && get("time") == Some(time)
        && get("secondPerLevel") == (id == 0x41).then_some("1000")
        && get("wrongWayOff") == (!swap).then_some("true")
        && get("itemSlotCnt") == matches!(id, 0x01 | 0x02 | 0x12).then_some("1")
        && get("itemslot0") == opening
        && get("itemslot1") == swap.then_some("magnet")
        && get("oneTime") == swap.then_some("true")
        && get("lap") == swap.then_some("1")
        && get("targetName") == swap.then_some("iron")
        && get("goalArrow") == swap.then_some("true")
        && get("targetArrow").is_none()
        && get("cubeItem") == (id == 1).then_some("booster")
    {
        kind
    } else {
        Kind::Unsupported
    }
}

fn parse(
    key: Id,
    row: &Value,
    locale: &Value,
    legacy_pack: Option<&'static str>,
) -> Result<Course, String> {
    let mut limit_ms = attr(row, "time").map(|_| number(row, "time")).transpose()?;
    let mut track = attr(row, "track").ok_or("Missing course track")?;
    let mut grade = None;
    let kind = match key {
        Id::Exam(id) => {
            // Time deltas also occur on rows without the track replacement flag.
            if attr(locale, "time").is_some() {
                limit_ms = Some(
                    limit_ms
                        .ok_or("Missing base time")?
                        .checked_add(number(locale, "time")?)
                        .ok_or("Invalid course time")?,
                );
            }
            if attr(locale, "needToUpdateChData") == Some("true") {
                track = attr(locale, "track").unwrap_or(track);
            }
            if attr(row, "isGetLicense") == Some("true") {
                grade = Some(id >> 4);
            }
            match id {
                0 => Kind::Driving,
                0x03 | 0x05 | 0x10 | 0x13 | 0x15 | 0x20 | 0x22 | 0x24 | 0x25 | 0x30 | 0x32
                | 0x35 | 0x43 | 0x44 | 0x45 => Kind::Timed,
                _ => exam_kind(id, row, locale),
            }
        }
        Id::School(id) if legacy_pack.is_some() => legacy_kind(id, row),
        Id::School(step) => match (step, number(row, "id")?) {
            (15 | 22 | 26, _) if super::ranked::matches(step, row) => Kind::Ranked,
            (15 | 22 | 26, _) => Kind::Unsupported,
            (_, 21) if outrun::STEPS.contains(&step) => Kind::OutRun,
            _ if swap::matches(step, row) => Kind::Swap,
            _ if devil::matches(step, row) => Kind::Devil,
            _ if targets::select(step, row).is_some() => Kind::Targets,
            (1, 0) => Kind::Driving,
            (2, 1) => item_kind(row, 1, false),
            (9, 7) => item_kind(row, 7, false),
            (13, 6) => item_kind(row, 6, false),
            // Only the ordinary short route is verified. Special finishes remain UNKNOWN.
            (6, 22) if track == "village_L03_03_short" && limit_ms == Some(25000) => {
                Kind::SpeedBoosterUse
            }
            // A mismatched script must never fall back to a timed finish.
            (3 | 7 | 10 | 12 | 16..=18 | 24 | 27 | 28 | 30 | 31 | 33 | 35 | 37 | 39 | 41, 20) => {
                Kind::Timed
            }
            (19, 9)
                if attr(row, "targetName") == Some("iron")
                    && attr(row, "itemSlotCnt") == Some("1")
                    && attr(row, "itemslot0") == Some("timeBomb")
                    && attr(row, "itemslot1") == Some("magnet")
                    && attr(row, "oneTime") == Some("TRUE") =>
            {
                Kind::ChangeItem
            }
            _ => Kind::Unsupported,
        },
    };
    let laps = attr(row, "lap").map_or(Ok(1), |_| number(row, "lap"))?;
    if !(1..=8).contains(&laps)
        || track.is_empty()
        || !track
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || (limit_ms.unwrap_or(0) == 0 && matches!(kind, Kind::Timed | Kind::ChangeItem))
    {
        return Err("Invalid course parameters".into());
    }
    let speed = if legacy_pack.is_some() && attr(row, "speed").is_some() {
        let selector = u8::try_from(number(row, "speed")?).map_err(|_| "Invalid school speed")?;
        Some(
            crate::SpeedGrade::ALL
                .into_iter()
                .find(|grade| grade.historical_s_selector() == Some(selector))
                .ok_or("Unknown school speed")?,
        )
    } else {
        None
    };
    Ok(Course {
        p2626: false,
        legacy_pack,
        speed,
        key,
        track: track.into(),
        limit_ms,
        laps,
        kind,
        grade,
        title: match (legacy_pack, key, attr(locale, "name")) {
            (Some(_), Id::School(4), None) => "Driving practice",
            (_, _, title) => title.ok_or("Missing lesson title")?,
        }
        .into(),
        school_kart: None,
        school_kart_id: None,
        school_item_slots: None,
        wrong_way_off: attr(row, "wrongWayOff").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        hide_minimap: attr(row, "hideMiniMap").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        hide_timer: attr(row, "showTimeUI").is_some_and(|v| v.eq_ignore_ascii_case("false")),
        start_hint: attr(row, "startTutoScene").map(str::to_owned),
        pass_message: attr(locale, "passMsg").map(str::to_owned),
    })
}

// The two CN documents are digest-bound to this pack. Never dispatch a
// matching step through another generation's scripts or replay loader.
fn p2626_course(key: Id, row: &Value, locale: &Value) -> Result<Course, String> {
    let runner = number(row, "id")?;
    let timed = runner == 20
        && matches!(
            key,
            Id::School(3 | 7 | 10 | 12 | 16..=18 | 24 | 27 | 28 | 30 | 31 | 33 | 35)
        );
    let booster = key == Id::School(6) && runner == 22;
    let (track, limit_ms, laps, kind, speed) = if runner == 21 {
        let Id::School(step) = key else {
            return Err("Invalid school key".into());
        };
        let spec = outrun::p2626::challenge(step)?;
        (
            spec.track,
            Some(spec.limit_ms),
            spec.laps,
            Kind::OutRun,
            Some(outrun::p2626::SPEED),
        )
    } else {
        let track = attr(row, "track").ok_or("Missing course track")?;
        let time = number(row, "time")?;
        let laps = attr(row, "lap").map_or(Ok(1), |_| number(row, "lap"))?;
        let kind = if timed {
            Kind::Timed
        } else if booster && (track, time, laps) == ("village_L03_03_short", 24000, 1) {
            Kind::SpeedBoosterUse
        } else if targets::p2626(key, row).is_some() {
            Kind::Targets
        } else {
            super::school_items::select(key, row)
        };
        let speed = if kind != Kind::Unsupported {
            Some(match attr(row, "speed") {
                None | Some("1") => SpeedGrade::S2,
                Some("0") if timed => SpeedGrade::S1,
                _ => return Err("Unknown P2626 school speed".into()),
            })
        } else {
            None
        };
        (track, Some(time), laps, kind, speed)
    };
    Ok(Course {
        p2626: true,
        legacy_pack: None,
        speed,
        key,
        track: track.into(),
        limit_ms,
        laps,
        kind,
        grade: None,
        title: attr(locale, "name").ok_or("Missing lesson title")?.into(),
        school_kart: None,
        school_kart_id: None,
        school_item_slots: None,
        wrong_way_off: attr(row, "wrongWayOff").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        hide_minimap: attr(row, "hideMiniMap").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        hide_timer: attr(row, "showTimeUI").is_some_and(|v| v.eq_ignore_ascii_case("false")),
        start_hint: attr(row, "startTutoScene").map(str::to_owned),
        pass_message: attr(locale, "passMsg").map(str::to_owned),
    })
}

/// Only the matching native catalog is eligible, even if legacy files coexist.
pub fn list(data: &Path) -> Result<Vec<Course>, String> {
    Ok(load(data, None)?.0)
}

/// The introductory sequence is the first category, in file order. Its
/// references also appear in the ordinary catalog, with full course names.
pub struct Tutorial(Vec<Id>);

impl Tutorial {
    pub fn load(data: &Path) -> Result<Self, String> {
        let mut client = Client::open_with_region(data, crate::Region::Auto)?;
        if !client.is_p3563() {
            return Ok(Self(Vec::new()));
        }
        let locale = document(&mut client, "etc_/riderSchool/riderSchoolLocale@cn.xml")?;
        let category = rows(&locale, "category")
            .next()
            .filter(|row| attr(row, "catLevel") == Some("0"))
            .ok_or("Missing introductory school category")?;
        let steps: Vec<_> = rows(category, "item")
            .filter_map(|row| attr(row, "step")?.parse::<u8>().ok())
            .filter(|step| (1..=42).contains(step))
            .map(Id::School)
            .collect();
        Ok(Self(steps))
    }

    pub fn steps(&self) -> &[Id] {
        &self.0
    }

    /// Advance only on a completed clear from the current window. An earlier
    /// pass in the rider profile cannot turn an exit into a clear.
    pub fn run(&self, mut play: impl FnMut(Id) -> Result<bool, String>) -> Result<bool, String> {
        for &step in self.steps() {
            if !play(step)? {
                return Ok(false);
            }
        }
        Ok(!self.steps().is_empty())
    }
}

// Resolve recordings once, and only for the requested lesson on entry.
pub(super) fn load(
    data: &Path,
    selected: Option<Id>,
) -> Result<(Vec<Course>, Option<OutRun>), String> {
    load_client(
        Client::open_with_region(data, crate::Region::Auto)?,
        selected,
    )
}

fn school_vehicle(
    client: &mut Client<'_>,
    rule: &Value,
    practice: &str,
) -> Result<(u16, String), String> {
    // The runner selects the exercise. The player's kart comes from the course.
    let id = attr(rule, "kartId")
        .unwrap_or("0")
        .parse::<u16>()
        .map_err(|_| "Invalid school kartId")?;
    if id == 0 {
        return Ok((0, practice.to_owned()));
    }
    let paints = crate::discovery::PaintTable::load(client);
    let name = paints
        .actor_name(crate::AssetKind::Kart, u32::from(id))
        .ok_or_else(|| format!("Unknown school kartId {id}"))?;
    Ok((id, crate::assets::token(name)?.to_owned()))
}

pub(super) fn load_client(
    mut client: Client<'_>,
    selected: Option<Id>,
) -> Result<(Vec<Course>, Option<OutRun>), String> {
    let p2626 = client.is_p2626();
    let legacy_pack = client.legacy_time_attack().map(|pack| pack.records);
    let (rules, locale, school) = if client.is_p872() {
        (
            "track_/common/challenge.bml",
            "track_/common/challengeLocale@cn.bml",
            false,
        )
    } else if client.is_p3563() || (p2626 && client.region() == "cn") {
        (
            "etc_/riderSchool/riderSchool@cn.xml",
            "etc_/riderSchool/riderSchoolLocale@cn.xml",
            true,
        )
    } else if legacy_pack.is_some() {
        (
            "etc/riderSchool/riderSchool@cn.bml",
            "etc/riderSchool/riderSchoolLocale@cn.bml",
            true,
        )
    } else {
        return Err("Unsupported lesson catalog".into());
    };
    let practice_kart = if client.is_p3563() {
        let config = document(&mut client, "zeta_/cn/content/config.xml")?;
        let name = rows(&config, "content")
            .find(|row| attr(row, "name") == Some("practiceKart"))
            .and_then(|row| attr(row, "kartName"))
            .ok_or("Missing P3563 practice kart")?;
        Some(crate::assets::token(name)?.to_owned())
    } else {
        None
    };
    let rules = document(&mut client, rules)?;
    let locale = document(&mut client, locale)?;
    let (tag, field) = if legacy_pack.is_some() {
        ("item", "id")
    } else if school {
        ("item", "step")
    } else {
        ("challenge", "id")
    };
    let mut index = BTreeMap::new();
    for row in rows(&rules, tag) {
        if index
            .insert(attr(row, field).ok_or("Missing course key")?, row)
            .is_some()
        {
            return Err("Duplicate course rule".into());
        }
    }
    if legacy_pack.is_some()
        && (index.len() != 19 || (0..19).any(|id| !index.contains_key(id.to_string().as_str())))
    {
        return Err("Incomplete classic school catalog".into());
    }
    if p2626
        && (index.len() != 36 || (1..=36).any(|id| !index.contains_key(id.to_string().as_str())))
    {
        return Err("Incomplete P2626 school catalog".into());
    }
    let localized: Vec<_> = if school {
        rows(&locale, "category")
            .filter(|cat| legacy_pack.is_some() || attr(cat, "catLevel") != Some("0"))
            .flat_map(|cat| rows(cat, tag))
            .collect()
    } else {
        rows(&locale, tag).collect()
    };
    let mut courses = Vec::new();
    let mut opponent = None;
    for item in localized {
        let value = attr(item, field).ok_or("Missing course reference")?;
        let rule = index
            .remove(value)
            .ok_or("Duplicate or unknown course reference")?;
        let key = if school {
            Id::School(value.parse().map_err(|_| "Invalid school step")?)
        } else {
            Id::Exam(
                u8::from_str_radix(value.strip_prefix("0x").ok_or("Invalid exam key")?, 16)
                    .map_err(|_| "Invalid exam key")?,
            )
        };
        if p2626 {
            let mut course = p2626_course(key, rule, item)?;
            if course.kind == Kind::OutRun && selected == Some(key) {
                let run = OutRun::from_rule(&mut client, rule, outrun::p2626::SPEED)?;
                course.limit_ms = Some(run.limit_ms);
                course.laps = run.laps;
                opponent = Some(run);
            }
            courses.push(course);
            continue;
        }
        let mut course = parse(key, rule, item, legacy_pack)?;
        if let Some(practice) = &practice_kart {
            course.school_item_slots = attr(rule, "itemSlotCnt")
                .map(|_| number(rule, "itemSlotCnt"))
                .transpose()?;
            let (id, model) = school_vehicle(&mut client, rule, practice)?;
            course.school_kart_id = Some(id);
            course.school_kart = Some(model);
        }
        if course.kind == Kind::OutRun {
            if selected.is_some_and(|id| id != key) {
                continue;
            }
            let run = OutRun::from_rule(&mut client, rule, SpeedGrade::Standard)?;
            course.laps = run.laps;
            course.limit_ms = Some(run.limit_ms);
            course.speed = Some(SpeedGrade::Standard);
            if selected.is_some() {
                opponent = Some(run);
            }
        }
        if let Id::Exam(id) = key {
            if course.pass_message.is_none() {
                let k = format!(
                    "{}_{}",
                    id >> 4,
                    if course.grade.is_some() { "get" } else { "yet" }
                );
                course.pass_message = rows(&locale, "passMsg")
                    .find(|msg| attr(msg, "k") == Some(k.as_str()))
                    .and_then(|msg| attr(msg, "v"))
                    .map(str::to_owned);
            }
        }
        courses.push(course);
    }
    // The driving practice has a rule but no entry in the CN category list.
    if legacy_pack.is_some() {
        if let Some(rule) = index.remove("4") {
            courses.push(parse(Id::School(4), rule, &Value::Null, legacy_pack)?);
        }
    }
    if courses.is_empty() || school && !index.is_empty() {
        return Err("Incomplete lesson catalog".into());
    }
    Ok((courses, opponent))
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_vehicle_resolves_the_player_independently_of_the_runner() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let mut resolve = |value: &str| {
        let rule = serde_json::json!({"attributes":[
            {"name":"id","value":"21"},
            {"name":"kartId","value":value}
        ]});
        school_vehicle(&mut client, &rule, "practice")
    };
    assert_eq!(resolve("0")?, (0, "practice".into()));
    assert_eq!(resolve("1555")?, (1555, "DolphintubeXUN".into()));
    assert!(resolve("65536").is_err());
    Ok(())
}
