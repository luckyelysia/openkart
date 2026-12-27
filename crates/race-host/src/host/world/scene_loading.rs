//! Warm item scene pools and install track event templates on the pending view.
use super::{msg, parent, ItemScenes, ResourceAsset, TextureUploader, TRACK_EVENT_TEXTURE_ROOT};
use crate::item_media::ItemMedia;
use openkart_race_engine::race_track_events::{
    RaceTrackEventBank, RaceTrackEventPlan, TrackEventTemplate,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

struct ItemPoolPlan<'a> {
    path: &'a str,
    alpha: Option<f32>,
    lucci: Option<u16>,
    red: bool,
    keys: Vec<String>,
    count: usize,
}

fn item_scene_plan(
    items: &ItemMedia,
    variant: impl Fn(&str) -> (Option<f32>, Option<u16>, bool),
) -> impl Iterator<Item = ItemPoolPlan<'_>> {
    let mut paths = BTreeMap::new();
    for (key, path) in &items.models {
        // A shared model can have different cloud opacity or coin artwork.
        let (alpha, lucci, red) = variant(key);
        paths
            .entry((path.as_str(), alpha.map(f32::to_bits), lucci, red))
            .or_insert_with(Vec::new)
            .push(key.clone());
    }
    paths
        .into_iter()
        .map(move |((path, alpha, lucci, red), keys)| {
            // Course markers can all be present at once. Animations grow on demand.
            let count = keys
                .iter()
                .filter(|key| matches!(key.as_str(), "cube" | "target"))
                .map(|key| items.instances(key))
                .sum::<usize>()
                .max(1);
            ItemPoolPlan {
                path,
                alpha: alpha.map(f32::from_bits),
                lucci,
                red,
                keys,
                count,
            }
        })
}

pub(super) fn warm_item_scenes(
    uploader: &mut TextureUploader<'_, '_>,
    items: &ItemMedia,
    missing: &mut BTreeSet<String>,
) -> Result<Vec<ItemScenes>, String> {
    item_scene_plan(items, |key| {
        (
            items.texture_alpha(key),
            items.lucci_amount(key),
            items.red_water(key),
        )
    })
    .map(|plan| {
        let path = plan.path;
        load_item_pool(uploader, plan, missing, &items.water_textures)
            .map_err(|e| format!("item visual {path}: {e}"))
    })
    .collect()
}

fn load_item_pool(
    uploader: &mut TextureUploader<'_, '_>,
    plan: ItemPoolPlan<'_>,
    missing: &mut BTreeSet<String>,
    water_textures: &BTreeSet<String>,
) -> Result<ItemScenes, String> {
    let path = plan.path;
    let file = uploader
        .client
        .find_exact(path)?
        .ok_or("story visual missing")?;
    let asset = ResourceAsset::new("track", &file.bytes).map_err(msg)?;
    let mut roots = vec![parent(path)?.to_owned(), "item/common".to_owned()];
    if path.contains("Rocket/") {
        roots.push("item/rocket".to_owned());
    }
    if path.starts_with("item/bossPrison/") {
        roots.push("item/waterFly".to_owned());
    }
    let bindings = uploader.item_bindings(
        &asset,
        &roots,
        missing,
        plan.lucci,
        plan.red.then_some(water_textures),
    )?;
    let mut pool = ItemScenes {
        alpha: plan.alpha,
        asset,
        bindings,
        keys: plan.keys,
        scenes: Vec::with_capacity(plan.count),
    };
    for _ in 0..plan.count {
        pool.add(uploader.renderer, uploader.view)?;
    }
    Ok(pool)
}

pub(super) fn install_event_templates(
    uploader: &mut TextureUploader<'_, '_>,
    admitted_events: &[Value],
) -> Result<(RaceTrackEventBank, Vec<bool>), String> {
    let mut track_event_plan = RaceTrackEventPlan::from_admission(admitted_events).map_err(msg)?;
    let mut event_templates = Vec::new();
    let mut missing_models = BTreeSet::new();
    let mut missing_textures = BTreeSet::new();
    for path in track_event_plan.paths() {
        let Some(file) = uploader.client.find_exact(path)? else {
            missing_models.insert(path.clone());
            continue;
        };
        let asset =
            ResourceAsset::new("track", &file.bytes).map_err(|error| format!("{path}: {error}"))?;
        let bindings = uploader.scene_bindings(
            &asset,
            &[TRACK_EVENT_TEXTURE_ROOT.into()],
            &mut missing_textures,
        )?;
        event_templates.push((asset, bindings));
    }
    if !missing_textures.is_empty() {
        return Err(format!(
            "Missing track event template textures {missing_textures:?}"
        ));
    }
    track_event_plan.omit_missing_templates(&missing_models);
    let event_effects = (0..admitted_events.len())
        .map(|index| track_event_plan.has_effect(index))
        .collect();
    let track_event_bank = uploader
        .renderer
        .map_race_event_templates(
            uploader.view,
            track_event_plan,
            &event_templates
                .iter()
                .map(|(asset, textures)| TrackEventTemplate { asset, textures })
                .collect::<Vec<_>>(),
        )
        .map_err(msg)?;
    Ok((track_event_bank, event_effects))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_media::Cube;

    #[test]
    fn shared_path_groups_by_alpha_bits_lucci_and_red_water_in_order() {
        let mut items = ItemMedia::default();
        for key in ["red", "coin", "plain", "alias", "cloud", "dark"] {
            items.models.insert(key.into(), "shared".into());
        }
        items.models.insert("z".into(), "first".into());
        let plans = item_scene_plan(&items, |key| match key {
            "cloud" => (Some(0.0), None, false),
            "dark" => (Some(-0.0), None, false),
            "coin" => (None, Some(10), false),
            "red" => (None, None, true),
            _ => (None, None, false),
        })
        .collect::<Vec<_>>();
        assert_eq!(plans.len(), 6);
        assert_eq!(plans[0].path, "first");
        assert_eq!(plans[1].keys, ["alias", "plain"]);
        assert_eq!(plans[2].keys, ["red"]);
        assert!(plans[2].red);
        assert_eq!(plans[3].keys, ["coin"]);
        assert_eq!(plans[3].lucci, Some(10));
        assert_eq!(plans[4].alpha.map(f32::to_bits), Some(0));
        assert_eq!(plans[5].alpha.map(f32::to_bits), Some((-0.0f32).to_bits()));
        assert!(plans.iter().all(|plan| plan.count == 1));
    }

    #[test]
    fn shared_markers_sum_cubes_and_targets_only() {
        let mut items = ItemMedia::default();
        for key in ["cube", "target", "eaten"] {
            items.models.insert(key.into(), "marker".into());
        }
        items.cubes.push(Cube {
            pos: [0.; 3],
            ready: 0,
        });
        items.targets = vec![true, false, true];
        let plans = item_scene_plan(&items, |_| (None, None, false)).collect::<Vec<_>>();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].keys, ["cube", "eaten", "target"]);
        assert_eq!(plans[0].count, 4);
    }

    #[test]
    fn empty_media_skips_pools_but_empty_markers_warm_once() {
        let mut items = ItemMedia::default();
        assert_eq!(item_scene_plan(&items, |_| unreachable!()).count(), 0);
        items.models.insert("cube".into(), "marker".into());
        items.models.insert("target".into(), "marker".into());
        let plan = item_scene_plan(&items, |_| (None, None, false))
            .next()
            .unwrap();
        assert_eq!(plan.count, 1);
    }
}
