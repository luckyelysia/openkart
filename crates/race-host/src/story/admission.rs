//! Selection and audit use the same mission, asset and track checks as launch.
use super::*;
use crate::{AssetKind, Catalog, EquipmentItem};
use std::collections::BTreeMap;

// Public admission remains narrower than the internal story fleet until
// the caller can identify a verified pack, stage and difficulty.
const SEATS: usize = 8;

pub(super) fn fleet_size(count: usize) -> Result<(), String> {
    match count {
        0 => Err("story race needs at least one opponent".into()),
        1..SEATS => Ok(()),
        _ => Err(format!(
            "story race needs {} seats (1 player and {count} opponents), but OpenKart supports {SEATS} seats (at most {} opponents)",
            count + 1, SEATS - 1
        )),
    }
}

pub(super) fn multiplayer(chapter: &str, step: &str) -> String {
    format!("{chapter}:{step} requires multiplayer history and has no standalone race")
}

impl Mission {
    pub(super) fn check_assets(&self, catalog: &Catalog) -> Result<(), String> {
        let resolve = |kind: AssetKind, id, role| {
            catalog
                .resolve_item(kind, &EquipmentItem::Id(id))
                .map_err(|e| {
                    let detail = e
                        .split_once("; examples from")
                        .map_or(e.as_str(), |(s, _)| s);
                    format!(
                        "story {} {role} {} #{id}: {detail}",
                        self.report.mission,
                        kind.label()
                    )
                })
        };
        if let Some(id) = self.character {
            resolve(AssetKind::Character, id, "player")?;
        }
        if let Some(id) = self.kart {
            resolve(AssetKind::Kart, id, "player")?;
        }
        for ai in &self.actors {
            for (key, kind) in [
                ("kart", AssetKind::Kart),
                ("character", AssetKind::Character),
            ] {
                if let Some(id) = ai["equipment"][key].as_u64().filter(|&n| n != 0) {
                    resolve(
                        kind,
                        id.try_into().map_err(|_| "invalid opponent id")?,
                        "opponent",
                    )?;
                }
            }
        }
        if let Some((track, reason)) = &self.track_issue {
            if track == &self.track {
                return Err(reason.clone());
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Checks {
    #[cfg(test)]
    pub drive_fixture: Option<Value>,
    #[cfg(all(test, feature = "desktop"))]
    pub nine_seat_pilot: bool,
    pub tracks: BTreeMap<String, bool>,
    pub track_checks: BTreeMap<String, Value>,
    pub models: BTreeMap<String, Value>,
}

pub(super) fn check_track(c: &mut Client<'_>, track: &str) -> Result<Value, String> {
    let read = c.read_track(track)?;
    let root = read.path.rsplit_once('/').ok_or("missing track root")?.0;
    let g = openkart_resources::parse_track(&read.bytes)?;
    let f =
        openkart_resources::track_admission::runtime_features_for_track(&g, "time-attack", root)?;
    let mut blocks = f["admissionLedger"]["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["decision"] == "block" && !devil::handles(track, r))
        .map(|r| r["reason"].as_str().unwrap_or("blocked"))
        .collect::<std::collections::BTreeSet<_>>();
    // The variant's own geometry and item placements are readable. That
    // alone does not establish its race mechanics or AI route.
    if c.is_p2626()
        && track
            .strip_suffix(":track_crz")
            .is_some_and(crate::assets::p2626_crazy_course)
    {
        blocks.insert("crazy course race mechanics are unsupported");
    }
    let cubes = openkart_resources::track_admission::story_cubes(&g)?.len();
    let mut z = zone::Zone::default();
    Ok(
        json!({"targets":openkart_resources::track_admission::story_targets(&g)?.len(),"blocks":blocks,"cubes":cubes,"destination":z.bind(&g).is_ok()}),
    )
}

impl Checks {
    // Cache geometry by course only. Stage requirements vary by difficulty.
    pub(super) fn validate_track(&mut self, c: &mut Client<'_>, m: &Mission) -> Result<(), String> {
        let check = self
            .track_checks
            .entry(m.track.clone())
            .or_insert_with(|| check_track(c, &m.track).unwrap_or_else(|e| json!({"error":e})));
        if let Some(e) = check["error"].as_str() {
            return Err(e.into());
        }
        if let Some(block) = check["blocks"][0].as_str() {
            return Err(block.into());
        }
        if m.zone.is_some() && check["destination"] != true {
            return Err("missing or invalid destination rings".into());
        }
        if let Some(items) = &m.items {
            if !items.bank.media.models.contains_key("cube") {
                return Err("missing cube model".into());
            }
            if items.bank.media.models.contains_key("target") && check["targets"] == 0 {
                return Err("missing authored target markers".into());
            }
            if check["cubes"] == 0 && !items.attack {
                return Err("no item cubes".into());
            }
        }
        Ok(())
    }

    fn inspect(
        &mut self,
        pack: &mut RacePack,
        catalog: &Catalog,
        row: &mut Value,
    ) -> Result<(), String> {
        let id = row["mission"].as_str().ok_or("missing story selector")?;
        let mut m = pack.load_story(id, self)?;
        if m.p3563_knockout {
            row["laps"] = m.laps.to_string().into();
        }
        row["runtime_kind"] = m.report.kind.clone().into();
        row["opponents"] = m.report.opponents.into();
        m.resolve_track(catalog)?;
        if let Some(id) = m.kart {
            let name = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(id))?;
            pack.prepare_story_kart(&mut m, &name)?;
        }
        if let Some(i) = &m.items {
            for path in i.bank.media.models.values() {
                self.models.entry(path.clone()).or_insert_with(|| {
                    let check = (|| -> Result<(), String> {
                        let f = pack
                            .prepared
                            .as_mut()
                            .ok_or("missing pack")?
                            .find_exact(path)?
                            .ok_or("no model file")?;
                        openkart_resources::parse_track(&f.bytes)?;
                        Ok(())
                    })();
                    check.map_or_else(|e| json!({"error":e}), |_| json!("parsed"))
                });
            }
            row["models"] = json!(i.bank.media.models.keys().collect::<Vec<_>>());
            row["sounds"] = json!(i.bank.media.sounds.keys().collect::<Vec<_>>());

            let check = &self.track_checks[&m.track];
            row["cubes"] = check["cubes"].clone();
            row["targets"] = check["targets"].clone();
        }
        Ok(())
    }

    pub(super) fn chapter(
        &mut self,
        pack: &mut RacePack,
        catalog: &Catalog,
        ch: &str,
    ) -> Result<Vec<Value>, String> {
        let c = pack.prepared.as_mut().ok_or("missing pack")?;
        let base = format!("{}/{}", root(c), token(ch)?);
        let p2626 = c.is_p2626();
        let steps = document(c, &format!("{base}/scenarioSteps.bml"))?;
        let mut menu = Vec::new();
        for step in rows(&steps, "Step") {
            let id = token(required(step, "id")?)?;
            let mut row = json!({
                "id":id, "title":attr(step,"title"), "goal":attr(step,"howToClear"),
                "type":attr(step,"type"), "synopsis":attr(step,"synopsis"), "querySelector":format!("list:{ch}:{id}"),
                "levels":[]
            });
            let summary = json!({"mission":format!("{ch}:{id}"),"type":attr(step,"type"),"title":attr(step,"title")});
            let mut admissions = Vec::new();
            let mut status = "missing_definition";
            let result = (|| -> Result<(), String> {
                let Some(source) = definition_kind(step)? else {
                    status = "requires_multiplayer";
                    return Err(multiplayer(ch, id));
                };
                let stage = token(required(step, "readyStage")?)?;
                let c = pack.prepared.as_mut().ok_or("missing pack")?;
                let doc = document(c, &format!("{base}/{stage}/{source}.bml"))?;
                let mode = mission_mode(&doc)?;
                for level in rows(mode, "LevelContent") {
                    let mut v = match level_metadata(&summary, &doc, mode, level) {
                        Ok(v) => v,
                        Err(reason) => {
                            let mut bad = summary.clone();
                            bad["level"] = json!(attr(level, "level"));
                            bad["status"] = "unresolved".into();
                            bad["error"] = reason.into();
                            admissions.push(bad);
                            continue;
                        }
                    };
                    if let Some(track) = v["track"].as_str() {
                        let asset = track_asset(track, p2626);
                        self.tracks
                            .entry(asset.clone())
                            .or_insert_with(|| catalog.resolve(AssetKind::Track, &asset).is_ok());
                    }
                    match self.inspect(pack, catalog, &mut v) {
                        Ok(()) => v["status"] = "resolved".into(),
                        Err(e) => {
                            v["status"] = "unresolved".into();
                            v["error"] = e.into();
                        }
                    }
                    admissions.push(v);
                }
                if admissions.is_empty() {
                    status = "missing_level";
                    return Err("story level missing".into());
                }
                Ok(())
            })();
            if let Err(e) = result {
                let mut summary = summary;
                summary["status"] = status.into();
                summary["error"] = e.into();
                admissions.push(summary);
            }
            set_levels(&mut row, admissions);
            menu.push(row);
        }
        Ok(menu)
    }
}

fn level_metadata(
    summary: &Value,
    doc: &Value,
    mode: &Value,
    level: &Value,
) -> Result<Value, String> {
    let required_mission = summary["mission"]
        .as_str()
        .ok_or("missing story selector")?;
    let difficulty = token(required(level, "level")?)?;
    let mut v = summary.clone();
    v["mission"] = format!("{}:{difficulty}", required_mission).into();
    v["level"] = difficulty.into();
    v["kind"] = mode["name"].clone();
    if let Some(speed) = game_speed(doc) {
        v["gameSpeed"] = speed.into();
    }
    let get = |k: &str| attr(level, k).or_else(|| attr(mode, k));
    for k in [
        "track",
        "laps",
        "item",
        "timeLimit",
        "distance",
        "ksv",
        "fixedKartId",
        "fixedCharId",
        "targetBlockName",
        "timeValue",
        "speedValue",
        "RocketCount",
    ] {
        if let Some(s) = get(k) {
            v[k] = s.into()
        }
    }
    if mode["name"] == "AiKart" {
        v["opponents"] = rows(level, "AiKart").count().into();
    }
    Ok(v)
}

// Existing consumers treat every entry in levels as directly launchable.
fn set_levels(row: &mut Value, admissions: Vec<Value>) {
    let levels: Vec<_> = admissions
        .iter()
        .filter(|a| a["status"] == "resolved")
        .map(|a| json!({"level":a["level"],"launchSelector":a["mission"]}))
        .collect();
    if !levels.is_empty() {
        row["status"] = "defined".into();
    } else {
        row["status"] = match admissions[0]["status"].as_str() {
            Some("requires_multiplayer" | "missing_level") => admissions[0]["status"].clone(),
            _ => "definition_error".into(),
        };
        row["error"] = admissions[0]["error"].clone();
    }
    row["levels"] = levels.into();
    row["admissions"] = admissions.into();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fleet_reserves_the_player_seat() {
        assert!(fleet_size(0).unwrap_err().contains("at least one"));
        assert!(fleet_size(1).is_ok());
        assert!(fleet_size(7).is_ok());
        let reason = fleet_size(8).unwrap_err();
        assert!(reason.contains("9 seats"));
        assert!(reason.contains("8 opponents"));
        assert!(reason.contains("at most 7 opponents"));
        assert!(fleet_size(9).unwrap_err().contains("10 seats"));
    }

    #[test]
    fn story_menu_reads_actual_level_ids_without_renumbering() {
        let doc = json!({"children":[{"name":"BaseParam"},{"name":"Drive","children":[
            {"name":"LevelContent","attributes":[{"name":"level","value":"2"}]},
            {"name":"LevelContent","attributes":[{"name":"level","value":"5"}]}
        ]}]});
        let mode = mission_mode(&doc).unwrap();
        let summary = json!({"mission":"chapter_a:7"});
        let mut levels = rows(mode, "LevelContent")
            .map(|level| level_metadata(&summary, &doc, mode, level).unwrap());
        let mut rejected = levels.next().unwrap();
        let mut playable = levels.next().unwrap();
        rejected["status"] = "unresolved".into();
        rejected["error"] = fleet_size(8).unwrap_err().into();
        playable["status"] = "resolved".into();
        assert_eq!(rejected["mission"], "chapter_a:7:2");
        let mut menu = json!({});
        set_levels(&mut menu, vec![rejected.clone(), playable.clone()]);
        assert_eq!(menu["status"], "defined");
        assert_eq!(
            menu["levels"],
            json!([{"level":"5","launchSelector":"chapter_a:7:5"}])
        );
        assert_eq!(menu["admissions"], json!([rejected, playable]));
    }

    #[test]
    fn blocked_steps_keep_the_reason_without_launch_selectors() {
        for (status, expected, reason) in [
            ("unresolved", "definition_error", fleet_size(8).unwrap_err()),
            ("unresolved", "definition_error", "missing track".into()),
            (
                "requires_multiplayer",
                "requires_multiplayer",
                multiplayer("menu", "1"),
            ),
            (
                "missing_definition",
                "definition_error",
                "missing resource".into(),
            ),
            (
                "missing_level",
                "missing_level",
                "story level missing".into(),
            ),
        ] {
            let mut row = json!({});
            set_levels(&mut row, vec![json!({"status":status,"error":reason})]);
            assert_eq!(row["status"], expected);
            assert_eq!(row["levels"], json!([]));
            assert_eq!(row["error"], reason);
            assert_eq!(row["admissions"][0]["error"], reason);
        }
    }
}

#[cfg(test)]
#[path = "knockout_config_tests.rs"]
mod knockout_config_tests;
