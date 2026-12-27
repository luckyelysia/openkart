//! Authored shared-track item bindings. The race driver owns phase and contact.
use super::engine::RaceEngine;
use crate::assets::{read_pack_document, table_attr, Client};
use crate::item_media::{label, resource, ResourceIssue};
use openkart_race_engine::resources::ResourceAsset;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) struct MapItemModel {
    pub asset: ResourceAsset,
    pub path: String,
    pub scene: u32,
}

#[derive(Default)]
pub(crate) struct MapItemPresentation {
    pub models: Vec<(u32, MapItemModel)>,
    pub affect: Option<(MapItemModel, u32)>,
    pub phase_sounds: HashMap<u32, String>,
    pub fired_sound: Option<String>,
    pub radius: Option<f64>,
    pub water_radius: Option<f64>,
    pub life: [f64; 32],
}

fn stem(value: &str) -> bool {
    !value.is_empty() && !value.contains(['/', '\\', '.', '\0'])
}

fn positive(value: &str) -> Option<f64> {
    value
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
        .map(f64::from)
}

fn state_rows(bytes: &[u8], kind: &str) -> Result<Vec<Value>, ResourceIssue> {
    let document = read_pack_document(bytes).map_err(|_| ResourceIssue::Corrupt)?;
    let hidden_mine = kind == "mineHidden";
    let resource_kind = if hidden_mine { "mine" } else { kind };
    if document["name"] != "item" || table_attr(&document, "name") != Some(resource_kind) {
        return Err(ResourceIssue::Incompatible("item-type"));
    }
    let rows: Vec<Value> = document["children"]
        .as_array()
        .ok_or(ResourceIssue::Incompatible("states"))?
        .iter()
        .filter(|row| row["name"] == "state")
        // The hidden mine uses profile 6 of the stock mine bank.
        .skip(if hidden_mine { 6 * 8 } else { 0 })
        .take(if hidden_mine { 8 } else { 32 })
        .cloned()
        .collect();
    let required = if kind == "waterMine" {
        &[(1, "Set"), (2, "Explode"), (3, "Affect"), (5, "Disappear")][..]
    } else {
        &[(1, "Set"), (2, "Affect")][..]
    };
    for &(index, name) in required {
        let row = rows
            .get(index)
            .filter(|row| table_attr(row, "name") == Some(name))
            .ok_or(ResourceIssue::Incompatible("state-type"))?;
        if !table_attr(row, "life")
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|v| v > 0)
        {
            return Err(ResourceIssue::Incompatible("invalid-life"));
        }
    }
    Ok(rows)
}

fn model<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    client: &mut Client<'_>,
    kind: &str,
    name: &str,
    fired: bool,
) -> Result<(MapItemModel, u32), ResourceIssue> {
    if !stem(name) {
        return Err(ResourceIssue::Incompatible("invalid-stem"));
    }
    for root in [kind, "common"] {
        let path = format!("item/{root}/{name}.1s");
        let Some(file) = client
            .find_exact(&path)
            .map_err(|_| ResourceIssue::ReadError)?
        else {
            continue;
        };
        let asset = ResourceAsset::new("track", &file.bytes).map_err(|_| ResourceIssue::Corrupt)?;
        // Validate before installing so an incomplete fired asset leaves no live binding.
        let requirements: Value = serde_json::from_str(
            &asset
                .scene_requirements()
                .map_err(|_| ResourceIssue::Corrupt)?,
        )
        .map_err(|_| ResourceIssue::Corrupt)?;
        let fired_node = if fired {
            requirements["nodes"]
                .as_array()
                .and_then(|nodes| nodes.iter().find(|node| node["name"] == "firedkart"))
                .and_then(|node| node["node"].as_u64())
                .and_then(|node| u32::try_from(node).ok())
                .ok_or(ResourceIssue::Incompatible("missing-firedkart"))?
        } else {
            0
        };
        let manifest: Value = serde_json::from_str(
            &engine
                .simulation_raw_scene(session, &asset, &[])
                .map_err(|_| ResourceIssue::SceneError)?,
        )
        .map_err(|_| ResourceIssue::SceneError)?;
        let scene = manifest["scene"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .ok_or(ResourceIssue::SceneError)?;
        return Ok((MapItemModel { asset, path, scene }, fired_node));
    }
    Err(ResourceIssue::Missing)
}

pub(crate) fn lookup_sound<T>(
    kind: &str,
    name: &str,
    mut find: impl FnMut(&str) -> Result<Option<T>, String>,
) -> Result<String, ResourceIssue> {
    if !stem(name) {
        return Err(ResourceIssue::Incompatible("invalid-stem"));
    }
    for root in [format!("sound_/fx/item/{kind}"), "sound_/fx/item".into()] {
        for ext in ["ogg", "flac"] {
            let path = format!("{root}/{name}.{ext}");
            if find(&path).map_err(|_| ResourceIssue::ReadError)?.is_some() {
                return Ok(path);
            }
        }
    }
    Err(ResourceIssue::Missing)
}

// The desktop audio director owns reporting for the optional siren.
#[cfg(feature = "desktop")]
pub(crate) fn sound(client: &mut Client<'_>, kind: &str, name: &str) -> Result<String, String> {
    lookup_sound(kind, name, |path| client.find_exact(path))
        .map_err(|issue| issue.message(label(kind), "sound", "silence"))
}

// Preserve shared-track collisions when a pack lacks the item resource bank.
fn fallback_life(kind: &str) -> [f64; 32] {
    let mut life = [0.; 32];
    life[2] = if kind == "forceZone" { 500. } else { 3000. };
    for phase in [3, 4, 5, 7] {
        life[phase] = 3000.;
    }
    life
}

pub(super) fn load<E: RaceEngine>(
    engine: &mut E,
    session: u32,
    client: &mut Client<'_>,
    descriptor: &Value,
) -> MapItemPresentation {
    let kind = descriptor["kind"].as_str().expect("admitted map item kind");
    let resource_kind = if kind == "mineHidden" { "mine" } else { kind };
    let source = label(kind);
    let mut item = MapItemPresentation {
        life: fallback_life(kind),
        ..Default::default()
    };
    let placed = descriptor["model"].as_str().filter(|name| !name.is_empty());
    item.radius = placed.and_then(|_| descriptor["size"].as_str().and_then(positive));
    let path = format!("item/{resource_kind}/item.bml");
    let rows = resource(client.find_exact(&path))
        .and_then(|file| state_rows(&file.bytes, kind))
        .unwrap_or_else(|issue| {
            issue.warn(
                source,
                "item.bml",
                &format!(
                    "life-ms[2={},3-5={},7={},other=0]",
                    item.life[2], item.life[3], item.life[7]
                ),
            );
            Vec::new()
        });
    for (phase, row) in rows.iter().enumerate() {
        if let Some(raw) = table_attr(row, "life") {
            match raw.parse::<u32>() {
                Ok(life) => item.life[phase] = f64::from(life),
                Err(_) => ResourceIssue::Incompatible("invalid-life").warn(
                    source,
                    &format!("state-{phase}.life"),
                    &format!("{}ms", item.life[phase]),
                ),
            }
        }
        if let Some(cue) = table_attr(row, "itemFx").filter(|v| !v.is_empty()) {
            match lookup_sound(resource_kind, cue, |path| client.find_exact(path)) {
                Ok(path) => {
                    item.phase_sounds.insert(phase as u32, path);
                }
                Err(issue) => issue.warn(
                    source,
                    &format!("state-{phase}.itemFx.{}", label(cue)),
                    "silence",
                ),
            }
        }
    }
    let attr = |phase, key| {
        rows.get(phase)
            .and_then(|row| table_attr(row, key))
            .filter(|v| !v.is_empty())
    };
    item.radius = item.radius.or_else(|| attr(1, "size").and_then(positive));
    item.water_radius = attr(2, "size").and_then(positive);
    for &phase in if kind == "forceZone" {
        &[1][..]
    } else {
        &[1, 2, 5, 7][..]
    } {
        let override_model = if phase == 1 { placed } else { None };
        if let Some(stem) = override_model.or_else(|| attr(phase, "item")) {
            match model(engine, session, client, resource_kind, stem, false) {
                Ok((model, _)) => item.models.push((phase as u32, model)),
                Err(issue) => issue.warn(
                    source,
                    &format!("state-{phase}.model.{}", label(stem)),
                    if phase == 1 {
                        "track-placement"
                    } else {
                        "no-model"
                    },
                ),
            }
        }
    }

    if !rows.is_empty() && placed.is_none() && attr(1, "item").is_none() {
        ResourceIssue::Missing.warn(source, "state-1.model", "track-placement");
    }

    let effect_phase = if kind == "waterMine" { 3 } else { 2 };
    let effect_field = if kind == "forceZone" { "item" } else { "fired" };
    if let Some(stem) = attr(effect_phase, effect_field) {
        match model(
            engine,
            session,
            client,
            resource_kind,
            stem,
            kind != "forceZone",
        ) {
            Ok(binding) => item.affect = Some(binding),
            Err(issue) => issue.warn(
                source,
                &format!("affect.{}", label(stem)),
                "no-affect-model",
            ),
        }
    } else if !rows.is_empty() {
        ResourceIssue::Missing.warn(source, "affect", "no-affect-model");
    }
    if let Some(cue) = attr(effect_phase, "firedFx") {
        match lookup_sound(resource_kind, cue, |path| client.find_exact(path)) {
            Ok(path) => item.fired_sound = Some(path),
            Err(issue) => issue.warn(source, &format!("firedFx.{}", label(cue)), "silence"),
        }
    }
    item
}

pub(super) fn placement_matrix(descriptor: &Value) -> Option<[f64; 16]> {
    let transform = &descriptor["transform"];
    let mut matrix = [0.; 16];
    for column in 0..4 {
        let vector = if column < 3 {
            &transform["basis"][column]
        } else {
            &transform["position"]
        };
        for axis in 0..3 {
            matrix[4 * column + axis] = vector[axis].as_f64()?;
        }
    }
    matrix[15] = 1.;
    Some(matrix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_corrupt_wrong_type_and_invalid_life_are_distinct() {
        assert_eq!(resource::<()>(Ok(None)), Err(ResourceIssue::Missing));
        assert_eq!(state_rows(b"broken", "mine"), Err(ResourceIssue::Corrupt));
        let data = br#"<?xml version="1.0" encoding="UTF-16"?><item name="mine"><state/><state name="Set" life="0"/><state name="Affect" life="1"/></item>"#;
        assert_eq!(
            state_rows(data, "waterMine"),
            Err(ResourceIssue::Incompatible("item-type"))
        );
        assert_eq!(
            state_rows(data, "mine"),
            Err(ResourceIssue::Incompatible("invalid-life"))
        );
        assert_eq!(
            state_rows(data, "mineHidden"),
            Err(ResourceIssue::Incompatible("state-type"))
        );
        for (kind, duration) in [("forceZone", 500.), ("mine", 3000.), ("waterMine", 3000.)] {
            let mut expected = [0.; 32];
            expected[..8].copy_from_slice(&[0., 0., duration, 3000., 3000., 3000., 0., 3000.]);
            assert_eq!(fallback_life(kind), expected);
        }
    }

    #[test]
    fn hidden_mine_uses_only_profile_six() {
        let profile = r#"<state/><state name="Set" life="123"/><state name="Affect" life="456"/>"#;
        let data = format!(
            r#"<?xml version="1.0" encoding="UTF-16"?><item name="mine">{}{profile}{}</item>"#,
            "<state/>".repeat(48),
            "<state/>".repeat(9)
        );
        let rows = state_rows(data.as_bytes(), "mineHidden").unwrap();
        assert_eq!(rows.len(), 8);
        assert_eq!(table_attr(&rows[1], "life"), Some("123"));
        assert_eq!(table_attr(&rows[2], "life"), Some("456"));
    }

    #[test]
    fn water_mine_reads_separate_placed_explosion_and_fired_states() {
        let rows = state_rows(
            br#"<?xml version='1.0' encoding='UTF-16'?><item name="waterMine">
            <state life="0"/>
            <state name="Set" life="1000" size="2.5" item="placed"/>
            <state name="Explode" life="300" size="4" item="splash" itemFx="explode"/>
            <state name="Affect" life="700" fired="hit" firedFx="bubble"/>
            <state life="0"/>
            <state name="Disappear" life="5000"/>
        </item>"#,
            "waterMine",
        )
        .unwrap();
        assert_eq!(table_attr(&rows[2], "itemFx"), Some("explode"));
        assert_eq!(table_attr(&rows[3], "fired"), Some("hit"));
        assert_eq!(table_attr(&rows[3], "firedFx"), Some("bubble"));
        assert_eq!(positive(table_attr(&rows[1], "size").unwrap()), Some(2.5));
        assert_eq!(positive(table_attr(&rows[2], "size").unwrap()), Some(4.));
    }

    #[test]
    fn node_less_placement_keeps_track_transform() {
        let descriptor = serde_json::json!({
            "transform": { "basis": [[0.,1.,0.],[-1.,0.,0.],[0.,0.,1.]], "position": [3.,4.,5.] },
            "renderRootObjectId": null
        });
        assert_eq!(
            placement_matrix(&descriptor).unwrap(),
            [0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1., 0., 3., 4., 5., 1.,]
        );
    }
}
