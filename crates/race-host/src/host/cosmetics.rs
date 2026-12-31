use super::bootstrap::{load_kart_parameter_tree, parse_pack_table_root, table_attr};
use crate::{assets::Client, discovery, AssetEntry, Region};
use openkart_resources::equipment::{
    catalog::{EquipmentCatalog, EquipmentRow, EquipmentSlot},
    EquipmentItem, RaceEquipmentSelection,
};
use openkart_resources::{vehicle, AssetGraph};
use serde_json::Value;
use std::{path::Path, sync::Arc};

/// IDs for categories shared by two generations are qualified with the ItemTable tag.
pub fn list_equipment(
    directory: &Path,
    region: Region,
    slot: EquipmentSlot,
) -> Result<Vec<AssetEntry>, String> {
    let mut client = Client::open_with_region(directory, region)?;
    let catalog = equipment_catalog(&mut client)?;
    let mut items = catalog.items(slot)?;
    discovery::DisplayOrder::items(&mut client).equipment(slot, &mut items);
    Ok(items
        .into_iter()
        .map(|item| {
            let mut aliases = Vec::new();
            let id = item.key(slot);
            let mut name = item.title;
            if slot == EquipmentSlot::RpLucciBonus && name.is_none() {
                if let Some(card) = item
                    .internal
                    .as_deref()
                    .and_then(crate::AwardBonus::for_card)
                {
                    aliases.extend(item.internal.iter().cloned());
                    name = Some(card.label());
                }
            }
            AssetEntry {
                aliases,
                id,
                name: name.or(item.internal),
            }
        })
        .collect())
}

pub(crate) fn equipment_catalog(client: &mut Client<'_>) -> Result<Arc<EquipmentCatalog>, String> {
    catalog_for_selection(client, true)
}

fn catalog_for_selection(
    client: &mut Client<'_>,
    titles: bool,
) -> Result<Arc<EquipmentCatalog>, String> {
    if let Some(catalog) = &client.equipment_catalog {
        return Ok(Arc::clone(catalog));
    }
    let locales = discovery::region_order(client.region(), client.region_override().is_some());
    let catalog = Arc::new(EquipmentCatalog::from_shared_titles(
        client
            .race_equipment_table(false)?
            .ok_or("pack has no ItemTable for equipment")?,
        client.race_equipment_table(true)?.unwrap_or_default(),
        if titles {
            discovery::load_item_names(client, &locales)
        } else {
            Arc::default()
        },
    ));
    if titles {
        client.equipment_catalog = Some(Arc::clone(&catalog));
    }
    Ok(catalog)
}

#[derive(Debug, Default)]
pub(crate) struct RaceCosmetics {
    pub skid_mark: Option<String>,
    pub exhaust: Option<String>,
    pub tail_light: Option<String>,
    pub wrap: Option<u8>,
    pub color: Option<u16>,
    pub plate_path: Option<String>,
    pub decal_path: Option<String>,
}

pub(super) fn read_coating_texture(
    client: &mut Client<'_>,
    index: u8,
) -> Result<(u32, u32, Vec<u8>), String> {
    let path = format!("effect/envMap/env{index}.png");
    let file = client
        .find_exact(&path)?
        .ok_or_else(|| format!("missing coating texture {path}"))?;
    openkart_resources::image_codecs::decode_png(&file.bytes)
        .map_err(|error| format!("{path}: {error}"))
}

fn classic_coating(client: &mut Client<'_>, grade: f64, level: u8, slot: u8) -> Result<u8, String> {
    if !matches!(grade, 3. | 4. | 5. | 6.) {
        return Err("classic coating requires engine grade 3–6".into());
    }
    let path = format!("zeta_/{}/enchant/kartLevelClient.xml", client.pack_region());
    let data = client
        .find(&path)?
        .ok_or("missing classic progression table")?;
    let table = parse_pack_table_root(&path, &data)?;
    fn child<'a>(parent: &'a Value, name: &str) -> Option<&'a Value> {
        parent["children"]
            .as_array()?
            .iter()
            .find(|row| row["name"] == name)
    }
    let slots = child(&table, "KartLevelEffect")
        .and_then(|effect| child(effect, "SpecialSlotSet"))
        .and_then(|set| set["children"].as_array())
        .ok_or("missing classic coating slots")?;
    let number = |row: &Value, key| table_attr(row, key).and_then(|value| value.parse::<u8>().ok());
    let mut rows = slots
        .iter()
        .filter(|row| row["name"] == "SpecialSlot" && number(row, "slotId") == Some(slot));
    let row = rows
        .next()
        .ok_or_else(|| format!("unknown classic coating slot {slot}"))?;
    if rows.next().is_some() {
        return Err(format!("duplicate classic coating slot {slot}"));
    }
    let required = number(row, "kartLevel").ok_or("invalid classic coating unlock level")?;
    if level < required {
        return Err(format!(
            "classic coating slot {slot} requires level {required}"
        ));
    }
    number(row, "envMapIdx").ok_or_else(|| "invalid classic coating resource index".into())
}

pub(crate) fn resolve(
    client: &mut Client<'_>,
    kart_dir: &str,
    kart_graph: &AssetGraph,
    selection: &RaceEquipmentSelection,
    grade: f64,
) -> Result<RaceCosmetics, String> {
    if !selection.has_cosmetics() {
        return Ok(RaceCosmetics::default());
    }
    let catalog = equipment_catalog(client)?;
    let tree = load_kart_parameter_tree(client, kart_dir)?;
    let visual = vehicle::presentation(&tree)?;
    let attachments = openkart_resources::skid_metadata::actor_attachments(kart_graph)?;
    let has_mount = |index: usize| {
        visual["attachments"][index].as_str().is_some_and(|name| {
            !name.is_empty() && attachments.nodes_by_name().any(|(node, _)| node == name)
        })
    };
    let locked = |key| matches!(table_attr(&tree["body"], key), Some("true" | "1"));
    let choose = |slot, selector: &Option<EquipmentItem>| {
        selector
            .as_ref()
            .map(|value| catalog.select(slot, value, grade, kart_dir))
            .transpose()
    };
    let incompatible = |slot: EquipmentSlot, reason| {
        format!("{} is incompatible with {kart_dir}: {reason}", slot.label())
    };
    let choose_modern = |slot, common: &Option<EquipmentItem>, xun: &Option<EquipmentItem>| {
        if let Some(xun) = xun {
            if common.is_some() {
                return Err(format!("both ItemTable categories supplied for {slot:?}"));
            }
            if grade != 9. {
                return Err(incompatible(slot, "Xun item requires engine grade 9"));
            }
            catalog.select_grade(slot, xun, 9, kart_dir).map(Some)
        } else {
            choose(slot, common)
        }
    };
    let resource = |item: EquipmentRow<'_>| {
        item.internal
            .filter(|name| decoration_name(name))
            .ok_or_else(|| format!("{}:{} has no valid resource identity", item.tag, item.id))
    };
    let mut skid_mark = choose(EquipmentSlot::SkidMark, &selection.skid_mark_id)?
        .map(resource)
        .transpose()?;
    if let Some(name) = skid_mark.as_ref() {
        if attachments.skid_geometry().is_none() {
            return Err(incompatible(
                EquipmentSlot::SkidMark,
                "no authored rear-wheel geometry",
            ));
        }
        let mut sources = 0;
        for path in openkart_race_engine::race_vehicle::skid_mark_texture(Some(name))?.paths {
            sources += usize::from(client.find_exact(&path)?.is_some());
        }
        if sources == 0 {
            eprintln!(
                "openkart: warning: skid mark {name} has no texture; using the stock skid mark"
            );
            skid_mark = None;
        } else if sources > 1 {
            return Err(format!("skid mark {name} has multiple texture sources"));
        }
    }
    let mut exhaust = choose(EquipmentSlot::Exhaust, &selection.parts_booster_effect12_id)?
        .map(|item| {
            if locked("PartsBoosterEffectLock")
                || visual["defaultExceedType"].as_f64().unwrap_or(0.) <= 0.
            {
                return Err(incompatible(
                    EquipmentSlot::Exhaust,
                    "booster-effect slot is locked",
                ));
            }
            if !(0..8).any(|i| {
                has_mount(i)
                    && visual["boosterTypes"][i]
                        .as_str()
                        .is_some_and(|kind| kind.starts_with("12main2"))
            }) {
                return Err(incompatible(
                    EquipmentSlot::Exhaust,
                    "no authored Xun main2 nozzle",
                ));
            }
            resource(item)
        })
        .transpose()?;
    if let Some(name) = exhaust.as_ref() {
        let path = format!("effect/booster/{name}/booster.1s");
        if client.find_exact(&path)?.is_none() {
            eprintln!(
                "openkart: warning: missing exhaust scene {path}; using stock booster effects"
            );
            exhaust = None;
        }
    }
    let tail_light = choose_modern(
        EquipmentSlot::TailLight,
        &selection.parts_tail_lamp_id,
        &selection.parts_tail_lamp12_id,
    )?
    .map(|item| {
        let short_trail = visual["shortTrailTailLampSize"].as_f64().unwrap_or(0.) > 0.
            && visual["shortTrailAttachmentSlots"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .any(|index| has_mount(index as usize));
        let main_lamps =
            visual["tailLampSize"].as_f64().unwrap_or(0.) > 0. && (has_mount(14) || has_mount(15));
        if locked("PartsTailLampLock") || !(main_lamps || short_trail) {
            return Err(incompatible(
                EquipmentSlot::TailLight,
                "no unlocked tail-lamp attachment",
            ));
        }
        let color = item.row.attr("color").unwrap_or_default();
        let bytes: Vec<_> = color
            .split_whitespace()
            .map(str::parse::<u8>)
            .collect::<Result<_, _>>()
            .map_err(|_| format!("{}:{} has invalid ARGB color", item.tag, item.id))?;
        if bytes.len() != 4 {
            return Err(format!("{}:{} has invalid ARGB color", item.tag, item.id));
        }
        Ok(color.split_whitespace().collect::<Vec<_>>().join(" "))
    })
    .transpose()?;
    let mut wrap = if let Some(slot) = selection.classic_coating_slot {
        if selection.parts_coating_id.is_some() || selection.parts_coating12_id.is_some() {
            return Err("classic progression and manual coating share one slot".into());
        }
        let progression = selection
            .classic_progression
            .as_ref()
            .ok_or("classic coating requires classic progression")?;
        Some(classic_coating(client, grade, progression.level, slot)?)
    } else {
        choose_modern(
            EquipmentSlot::Wrap,
            &selection.parts_coating_id,
            &selection.parts_coating12_id,
        )?
        .map(|item| {
            item.row
                .attr("resIdx")
                .unwrap_or("0")
                .parse::<u8>()
                .map_err(|_| format!("{}:{} has invalid resIdx", item.tag, item.id))
        })
        .transpose()?
    };
    if let Some(index) = wrap {
        if locked("PartsCoatingLock")
            || !matches!(
                visual["envMapSource"].as_str(),
                Some("false" | "true" | "1")
            )
        {
            return Err(incompatible(
                EquipmentSlot::Wrap,
                "coating slot is locked or uses a special EnvMap",
            ));
        }
        if matches!(index, 0 | 255) {
            return Err(format!("unsupported coating resource index {index}"));
        }
        let path = format!("effect/envMap/env{index}.png");
        if client.find_exact(&path)?.is_none() {
            eprintln!("openkart: warning: missing coating texture {path}; using the stock finish");
            wrap = None;
        }
    }
    let color = choose(EquipmentSlot::Color, &selection.color_id)?.map(|item| item.id);
    let plate_path = choose(EquipmentSlot::Plate, &selection.plate_id)?
        .map(|item| {
            let kart = kart_dir.rsplit('/').next().unwrap_or(kart_dir);
            if let Some(fixed) = catalog
                .items(EquipmentSlot::Kart)?
                .into_iter()
                .find(|row| {
                    row.internal
                        .as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case(kart))
                })
                .and_then(|row| row.row.attr("fixedPlateId")?.parse::<u16>().ok())
                .filter(|&id| id != 0 && id != item.id)
            {
                return Err(format!("{kart_dir} requires fixed plate {fixed}"));
            }
            let name = item
                .internal
                .filter(|name| plate_name(name))
                .ok_or_else(|| format!("plate:{} has no valid resource identity", item.id))?;
            let candidates =
                ["stuff2_", "stuff"].map(|dir| format!("{dir}/plate/texture/{name}.png"));
            let path = client.find_first(&candidates)?.map(|(path, _)| path);
            if path.is_none() {
                eprintln!("openkart: warning: missing plate texture {name}; using the stock plate");
            }
            Ok::<_, String>(path)
        })
        .transpose()?
        .flatten();
    let decal_path = choose(EquipmentSlot::Decal, &selection.decal_id)?
        .map(|item| {
            let name = resource(item)?;
            let path = format!("{kart_dir}/{name}.png");
            if client.find_exact(&path)?.is_none() {
                return Err(format!(
                    "decal {name} is incompatible with {kart_dir}: no authored texture {path}"
                ));
            }
            Ok(path)
        })
        .transpose()?;
    Ok(RaceCosmetics {
        skid_mark,
        exhaust,
        tail_light,
        wrap,
        color,
        plate_path,
        decal_path,
    })
}

#[derive(Debug)]
pub(crate) struct RiderDecoration {
    pub balloon_motion: Option<[f64; 6]>,
    pub slot: openkart_race_engine::DriverDecorationSlot,
    pub paths: Vec<String>,
}

fn plate_name(name: &str) -> bool {
    let stem = match name.split_once('@') {
        Some((stem, "cn" | "tw" | "th" | "zz")) => stem,
        Some(_) => return false,
        None => name,
    };
    match stem.split_once('.') {
        Some((left, right)) => {
            decoration_name(left)
                && decoration_name(right)
                && left.as_bytes().last().is_some_and(u8::is_ascii_digit)
                && right.as_bytes().first().is_some_and(u8::is_ascii_digit)
        }
        None => decoration_name(stem),
    }
}

pub(crate) fn decoration_name(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars()
            .all(|v| v.is_alphanumeric() || matches!(v, '_' | '-' | ' ' | '+'))
}
pub(crate) fn balloon_parameters<'a>(
    attr: impl Fn(&str) -> Option<&'a str>,
) -> Result<[f64; 6], String> {
    let mut values = [0., 0.7, 1., 1.3, 80., 3.];
    let parse = |s: &str| {
        s.trim()
            .parse::<f32>()
            .ok()
            .filter(|x| x.is_finite())
            .map(f64::from)
            .ok_or_else(|| format!("invalid balloon value {s}"))
    };
    if let Some(pos) = attr("pos") {
        let xyz = pos
            .split_whitespace()
            .map(parse)
            .collect::<Result<Vec<_>, _>>()?;
        if xyz.len() != 3 {
            return Err("expected three balloon coordinates".into());
        }
        values[..3].copy_from_slice(&xyz);
    }
    for (dst, key) in
        values[3..]
            .iter_mut()
            .zip(["wireLengthLimit", "floatingForce", "viscousDrag"])
    {
        if let Some(value) = attr(key) {
            *dst = parse(value)?;
        }
    }
    if values[2] <= 0. || values[3] <= 0. || values[5] < 0. {
        return Err("invalid balloon length or drag".into());
    }
    Ok(values)
}

#[test]
fn balloon_localized_motion() {
    assert_eq!(
        balloon_parameters(|_| None).unwrap(),
        [0., 0.7, 1., 1.3, 80., 3.]
    );
    assert_eq!(
        balloon_parameters(|k| match k {
            "pos" => Some("0 0.7 1.5"),
            "floatingForce" => Some("120.0"),
            "wireLengthLimit" => Some("1.5"),
            _ => None,
        })
        .unwrap(),
        [0., 0.7f32 as f64, 1.5, 1.5, 120., 3.]
    );
    assert!(balloon_parameters(|_| Some("NaN")).is_err());
}

use crate::item_tables::Rider;

/// A story balloon is a scene decoration only. Never equip the item on a rider.
#[cfg(feature = "desktop")]
pub(super) fn story_balloon(
    client: &mut Client<'_>,
    id: std::num::NonZeroU16,
) -> Result<RiderDecoration, String> {
    let catalog = equipment_catalog(client)?;
    let item = catalog.select(EquipmentSlot::Balloon, &EquipmentItem::Id(id.get()), 0., "")?;
    let name = item
        .internal
        .as_deref()
        .filter(|s| decoration_name(s))
        .ok_or("missing story balloon name")?;
    let mut path = None;
    for root in ["stuff2_", "stuff"] {
        let candidate = format!("{root}/balloon/{name}/balloon.1s");
        if client.find_exact(&candidate)?.is_some() && path.replace(candidate).is_some() {
            return Err(format!("ambiguous story balloon {id}"));
        }
    }
    Ok(RiderDecoration {
        slot: openkart_race_engine::DriverDecorationSlot::Balloon,
        paths: vec![path.ok_or_else(|| format!("missing story balloon {id}"))?],
        balloon_motion: Some(balloon_parameters(|k| item.row.attr(k))?),
    })
}

#[cfg(feature = "desktop")]
pub(crate) fn resolve_decorations(
    client: &mut Client<'_>,
    character: &str,
    selection: &RaceEquipmentSelection,
) -> Result<Vec<RiderDecoration>, String> {
    Ok(resolve_rider(client, character, selection)?.1)
}

pub(crate) fn resolve_rider(
    client: &mut Client<'_>,
    character: &str,
    selection: &RaceEquipmentSelection,
) -> Result<(Rider, Vec<RiderDecoration>), String> {
    let character_id = if selection.character_id.is_none() {
        super::bootstrap::character_item_identity(client, character)?
    } else {
        None
    };
    if character_id.is_none()
        && selection.character_id.is_none()
        && selection.pet_id.is_none()
        && !selection.has_cosmetics()
    {
        return Ok((Rider::default(), vec![]));
    }
    // An implicit character is already an exact numeric selector. Keep the
    // same localized rows, ambiguity and accessory checks, but avoid parsing
    // the entire display-name dictionary for every stock seat on a cold grid.
    // Never cache a titleless catalog for later name-based selectors.
    let catalog = catalog_for_selection(client, selection != &RaceEquipmentSelection::default())?;
    resolve_rows(&catalog, character, selection, character_id, |path| {
        Ok(client.find_exact(path)?.is_some())
    })
}

fn rider_model_name(slot: EquipmentSlot, name: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
    };
    // These separators occur inside authored model names. Keep each side
    // nonempty and preserve the exact spelling for the owner lookup.
    match slot {
        EquipmentSlot::Goggle | EquipmentSlot::HeadBand => return name.split(' ').all(token),
        EquipmentSlot::Balloon => return name.split([' ', '+']).all(token),
        EquipmentSlot::HandGearL => {}
        _ => return token(name),
    }
    // Keep the catalog spelling (including regional overrides) for exact lookup.
    if let Some((stem, region)) = name.split_once('@') {
        return token(stem) && matches!(region, "cn" | "zz");
    }
    if let Some((stem, qualifier)) = name.split_once('(') {
        return token(stem) && qualifier.strip_suffix(')').is_some_and(token);
    }
    name.split(' ').all(token)
}

pub(crate) fn resolve_rows(
    catalog: &EquipmentCatalog,
    character: &str,
    selection: &RaceEquipmentSelection,
    character_id: Option<u16>,
    mut exists: impl FnMut(&str) -> Result<bool, String>,
) -> Result<(Rider, Vec<RiderDecoration>), String> {
    use openkart_race_engine::DriverDecorationSlot as Mount;
    let options = [
        (EquipmentSlot::Goggle, Mount::Goggle, &selection.goggle_id),
        (
            EquipmentSlot::HeadBand,
            Mount::HeadBand,
            &selection.head_band_id,
        ),
        (
            EquipmentSlot::HeadPhone,
            Mount::HeadPhone,
            &selection.head_phone_id,
        ),
        (
            EquipmentSlot::HandGearL,
            Mount::HandGearL,
            &selection.hand_gear_l_id,
        ),
        (
            EquipmentSlot::Balloon,
            Mount::Balloon,
            &selection.balloon_id,
        ),
        (EquipmentSlot::Aura, Mount::Aura, &selection.aura_id),
    ];
    let implicit = character_id.filter(|&id| id != 0).map(EquipmentItem::Id);
    let character_row = selection
        .character_id
        .as_ref()
        .or(implicit.as_ref())
        .map(|selector| catalog.select(EquipmentSlot::Character, selector, 0., character))
        .transpose()?;
    if let Some(row) = &character_row {
        if selection.character_id.is_some()
            && !row
                .internal
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(character))
        {
            return Err(format!(
                "character item {} does not resolve to model {character}",
                row.id
            ));
        }
    }
    let character_id = character_row.as_ref().map(|r| r.id).or(character_id);
    let mut rider = Rider::character(character_id, character_row.as_ref())?;
    if let Some(pet) = &selection.pet_id {
        rider.equip(&catalog.select(EquipmentSlot::Pet, pet, 0., character)?)?;
    }
    let goggle_type = character_row
        .as_ref()
        .and_then(|r| r.row.attr("goggleType"))
        .filter(|name| super::race_equipment::model_token(name));
    let mut result = Vec::new();
    for (category, slot, selected) in options {
        let Some(selected) = selected else { continue };
        let item = catalog.select(category, selected, 0., character)?;
        rider.equip(&item)?;
        let Some(name) = item
            .internal
            .as_deref()
            .filter(|name| rider_model_name(category, name))
        else {
            eprintln!(
                "openkart: warning: {} item {} has no usable decoration model",
                item.tag, item.id
            );
            continue;
        };
        let mut lookup = |file: &str| {
            let mut found = None;
            for root in ["stuff2_", "stuff"] {
                let path = format!("{root}/{file}");
                if exists(&path)? {
                    if found.is_some() {
                        return Err(format!("decoration {file} has multiple exact owners"));
                    }
                    found = Some(path);
                }
            }
            Ok(found)
        };
        let regular = format!("{}/{name}.1s", item.tag);
        let requested = match slot {
            Mount::HeadBand => (0..4)
                .map(|slot| format!("headBand/{name}_{slot}.1s"))
                .collect(),
            Mount::Aura => (1..=3)
                .map(|slot| format!("aura/{name}_{slot}.1s"))
                .collect(),
            Mount::Balloon => vec![format!("balloon/{name}/balloon.1s")],
            Mount::Goggle => {
                if let Some(path) = goggle_type
                    .map(|kind| lookup(&format!("goggle/{name}_{kind}.1s")))
                    .transpose()?
                    .flatten()
                {
                    result.push(RiderDecoration {
                        slot,
                        balloon_motion: None,
                        paths: vec![path],
                    });
                    continue;
                }
                vec![regular]
            }
            _ => vec![regular],
        };
        let mut paths = Vec::new();
        for (index, file) in requested.iter().enumerate() {
            match lookup(file)? {
                Some(path) => paths.push(path),
                None if slot == Mount::Aura && index == 2 => {}
                None => {
                    eprintln!(
                        "openkart: warning: decoration model {file} is missing; skipping {name}"
                    );
                    paths.clear();
                    break;
                }
            }
        }
        if !paths.is_empty() {
            let balloon_motion = (slot == Mount::Balloon)
                .then(|| balloon_parameters(|key| item.row.attr(key)))
                .transpose()?;
            result.push(RiderDecoration {
                slot,
                paths,
                balloon_motion,
            });
        }
    }
    Ok((rider, result))
}

#[derive(Debug)]
pub(crate) struct RiderCostume {
    pub model: String,
    pub body: String,
    pub mask: String,
    pub face_root: String,
    pub motion_root: String,
    pub fixed_face: bool,
}

#[cfg(any(feature = "desktop", test))]
impl RiderCostume {
    pub(super) fn uses_stock_body(&self, root: &str) -> bool {
        self.body.strip_prefix(root) == Some("/1.png")
    }

    #[cfg(test)]
    pub(super) fn face_only(root: &str) -> Self {
        Self {
            model: format!("{root}/model.1s"),
            body: format!("{root}/1.png"),
            mask: format!("{root}/0.png"),
            face_root: format!("{root}/costume/face/smile"),
            motion_root: root.into(),
            fixed_face: true,
        }
    }
}

#[cfg(any(feature = "desktop", test))]
pub(super) fn rider_body_details(
    root: &str,
    costume: Option<&RiderCostume>,
    inherited: bool,
) -> Vec<String> {
    if let Some(custom) = costume.filter(|c| !c.uses_stock_body(root)) {
        return vec![custom.body.clone()];
    }
    let mut details = vec![format!("{root}/1.png")];
    if !inherited {
        details.extend([format!("{root}/body.dds"), format!("{root}/body.tga")]);
    }
    details
}

#[derive(Debug)]
pub(super) enum UniformError {
    Unavailable(String),
    Resource(String),
}

impl UniformError {
    #[cfg(feature = "desktop")]
    pub(super) fn layer(custom: bool, error: String) -> Self {
        if custom {
            Self::Unavailable(error)
        } else {
            Self::Resource(error)
        }
    }
}

impl From<String> for UniformError {
    fn from(error: String) -> Self {
        Self::Resource(error)
    }
}

impl From<UniformError> for String {
    fn from(error: UniformError) -> Self {
        match error {
            UniformError::Unavailable(message) | UniformError::Resource(message) => message,
        }
    }
}

fn uniform_descriptor<'a>(
    tables: &'a [(Value, bool)],
    character: &str,
    uniform: &str,
) -> Result<(&'a Value, bool), UniformError> {
    let mut matches = Vec::new();
    for (tree, is_set) in tables {
        for node in tree["children"].as_array().into_iter().flatten() {
            let Some(name) = node["name"]
                .as_str()
                .filter(|name| name.eq_ignore_ascii_case(character))
            else {
                continue;
            };
            matches.extend(
                node["children"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|row| row["name"].as_str() == Some(uniform))
                    .map(|row| (name == character, row, *is_set)),
            );
        }
    }
    if matches.iter().any(|(exact, ..)| *exact) {
        matches.retain(|(exact, ..)| *exact);
    }
    match matches.as_slice() {
        [(_, row, is_set)] => Ok((row, *is_set)),
        [] => Err(UniformError::Unavailable(format!(
            "uniform {uniform} is incompatible with character {character}"
        ))),
        _ => Err(format!("ambiguous costume descriptor for {character}/{uniform}").into()),
    }
}

pub(crate) fn resolve_uniform(
    client: &mut Client<'_>,
    character: &str,
    base_model: &str,
    selector: &EquipmentItem,
) -> Result<Option<RiderCostume>, String> {
    let catalog = equipment_catalog(client)?;
    let item = catalog.select(EquipmentSlot::Uniform, selector, 0., character)?;
    let uniform = item.internal.ok_or("uniform item has no authored name")?;
    let costume = uniform_layers(client, character, base_model, &uniform)?;
    for path in [&costume.model, &costume.body] {
        if client.find_exact(path)?.is_none() {
            eprintln!("openkart: warning: missing uniform resource {path}; using the stock rider");
            return Ok(None);
        }
    }
    Ok(Some(costume))
}

#[cfg(feature = "desktop")]
pub(super) fn npc_uniform(
    client: &mut Client<'_>,
    character: &str,
    base_model: &str,
    id: u16,
) -> Result<RiderCostume, UniformError> {
    // Unlike an absent optional ID, a broken or ambiguous catalog is fatal.
    let catalog = equipment_catalog(client)?;
    let item = catalog
        .items(EquipmentSlot::Uniform)?
        .into_iter()
        .find(|item| item.id == id)
        .ok_or_else(|| UniformError::Unavailable(format!("unknown uniform {id} in this pack")))?;
    let uniform = item
        .internal
        .ok_or_else(|| "uniform item has no authored name".to_owned())?;
    let costume = uniform_layers(client, character, base_model, &uniform)?;
    // Stock body sources use the character's inheritance list or legacy textures.
    let root = base_model.rsplit_once('/').map_or("", |(root, _)| root);
    if !costume.uses_stock_body(root) && client.find_exact(&costume.body)?.is_none() {
        return Err(UniformError::Unavailable(format!(
            "missing uniform resource {}",
            costume.body
        )));
    }
    Ok(costume)
}

fn uniform_layers(
    client: &mut Client<'_>,
    character: &str,
    base_model: &str,
    uniform: &str,
) -> Result<RiderCostume, UniformError> {
    let root = base_model.rsplit_once('/').map_or("", |(root, _)| root);
    let model_name = root
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(character);
    let mut tables = Vec::new();
    for (table, is_set) in [("costume", false), ("costumeSet", true)] {
        let candidates = ["character_", "character"].map(|folder| format!("{folder}/{table}.bml"));
        let Some((path, bytes)) = client.find_first(&candidates)? else {
            continue;
        };
        let tree = super::bootstrap::parse_pack_table_root(&path, &bytes)?;
        tables.push((tree, is_set));
    }
    let (row, is_set) = uniform_descriptor(&tables, model_name, uniform)?;
    let token = |key| {
        let token = table_attr(row, key);
        if token.is_some_and(|s| {
            s.is_empty()
                || !s
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
        }) {
            return Err(format!("invalid costume {key} for {character}/{uniform}"));
        }
        Ok(token)
    };
    let costume = if is_set {
        let set =
            token("set")?.ok_or_else(|| "costumeSet entry has no set directory".to_owned())?;
        let folder = format!("{root}/costume/set/{set}");
        RiderCostume {
            model: format!("{folder}/model.1s"),
            body: format!("{folder}/1.png"),
            mask: format!("{folder}/0.png"),
            face_root: folder.clone(),
            motion_root: folder,
            fixed_face: false,
        }
    } else {
        let model = token("model")?;
        let body = token("tex")?;
        let face = token("face")?;
        let face_root = face.map_or_else(
            || root.to_owned(),
            |name| format!("{root}/costume/face/{name}"),
        );
        let fixed_face = face.is_some()
            && client
                .find_first(&[
                    format!("{face_root}/f01.png"),
                    format!("{face_root}/f01_0.png"),
                ])?
                .is_none();
        RiderCostume {
            model: model.map_or_else(
                || base_model.to_owned(),
                |name| format!("{root}/costume/model/{name}.1s"),
            ),
            body: body.map_or_else(
                || format!("{root}/1.png"),
                |name| format!("{root}/costume/texture/{name}.png"),
            ),
            mask: model.map_or_else(
                || format!("{root}/0.png"),
                |name| format!("{root}/costume/model/{name}_high.png"),
            ),
            face_root,
            motion_root: root.to_owned(),
            fixed_face,
        }
    };
    Ok(costume)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stock_tga_fallback_only_for_non_inherited_original_body() {
        let root = "character_/rider";
        let mut costume = RiderCostume::face_only(root);
        let expected = ["1.png", "body.dds", "body.tga"].map(|file| format!("{root}/{file}"));
        for choice in [None, Some(&costume)] {
            assert_eq!(rider_body_details(root, choice, false), expected);
            assert_eq!(rider_body_details(root, choice, true), &expected[..1]);
        }
        costume.body = format!("{root}/costume/texture/suit.png");
        assert_eq!(
            rider_body_details(root, Some(&costume), false),
            [costume.body]
        );
    }

    #[test]
    fn rider_model_names_stay_in_one_path_component() {
        use EquipmentSlot::*;
        for name in ["flag(country)", "pole_1@zz", "기념@cn"] {
            assert!(rider_model_name(HandGearL, name));
            for slot in [HeadPhone, Goggle, HeadBand, Balloon, Aura] {
                assert!(!rider_model_name(slot, name), "{slot:?} {name}");
            }
        }
        for slot in [HandGearL, Goggle, HeadBand, Balloon] {
            assert!(rider_model_name(slot, "snow pole"));
        }
        for slot in [HeadPhone, Aura] {
            assert!(!rider_model_name(slot, "snow pole"));
        }
        for slot in [HeadPhone, Goggle, HeadBand, HandGearL, Balloon, Aura] {
            assert_eq!(rider_model_name(slot, "Z7+풍선"), slot == Balloon);
            for name in ["+x", "x+", "x++y", "x +y", "x+ y", "x+/y", "x+..", "a b/c"] {
                assert!(!rider_model_name(slot, name), "{slot:?} {name:?}");
            }
        }
        for name in [
            "", " x", "x ", "x  y", "x\ty", "x\0", "..", "../x", "a/b", r"a\b", "x:", "x.y", "x()",
            "(x)", "x(y", "x)y", "x((y))", "x(y)/z", "@cn", "x@", "x@xx", "x@cn@zz", "x@cn/..",
        ] {
            for slot in [HandGearL, Goggle, HeadBand, Balloon] {
                assert!(!rider_model_name(slot, name), "{slot:?} {name:?}");
            }
        }
    }

    #[test]
    fn rider_decorations_with_separators_keep_exact_owners_and_equipped_effects() {
        let table = json!({"children":[
            {"name":"balloon","attributes":[{"name":"id","value":"1"},{"name":"name","value":"lift+up"},{"name":"effect","value":"2"}]},
            {"name":"headBand","attributes":[{"name":"id","value":"1"},{"name":"name","value":"blue band"},{"name":"probability","value":"50"}]},
            {"name":"goggle","attributes":[{"name":"id","value":"1"},{"name":"name","value":"sky visor"},{"name":"trans","value":"0.5"}]}
        ]});
        let catalog = EquipmentCatalog::new(table, Value::Null, Default::default());
        let selection = RaceEquipmentSelection {
            balloon_id: Some(EquipmentItem::Id(1)),
            head_band_id: Some(EquipmentItem::Id(1)),
            goggle_id: Some(EquipmentItem::Id(1)),
            ..Default::default()
        };
        let expected = [
            "stuff/balloon/lift+up/balloon.1s",
            "stuff/goggle/sky visor.1s",
            "stuff/headBand/blue band_0.1s",
            "stuff/headBand/blue band_1.1s",
            "stuff/headBand/blue band_2.1s",
            "stuff/headBand/blue band_3.1s",
        ];
        let (bare, missing) =
            resolve_rows(&catalog, "bazzi", &selection, None, |_| Ok(false)).unwrap();
        assert!(missing.is_empty());
        let (rider, mounts) = resolve_rows(&catalog, "bazzi", &selection, None, |path| {
            Ok(expected.contains(&path))
        })
        .unwrap();
        assert_eq!(rider, bare);
        assert_eq!(rider.balloon, Some((80, 2)));
        assert_eq!(rider.gear.headband, 50);
        assert!(rider.gear.goggles.is_some());
        assert_eq!(mounts.len(), 3);
        let mut paths: Vec<_> = mounts.into_iter().flat_map(|m| m.paths).collect();
        paths.sort();
        assert_eq!(paths, expected);
        assert!(
            resolve_rows(&catalog, "bazzi", &selection, None, |_| Ok(true))
                .unwrap_err()
                .contains("multiple exact owners")
        );
    }

    #[test]
    fn left_hand_model_uses_only_the_exact_localized_owner() {
        let table = |name| {
            json!({"children":[{"name":"handGearL","attributes":[
                {"name":"id","value":"1"}, {"name":"name","value":name}
            ]}]})
        };
        let catalog = EquipmentCatalog::new(table("pole"), table("pole@cn"), Default::default());
        let selection = RaceEquipmentSelection {
            hand_gear_l_id: Some(EquipmentItem::Id(1)),
            ..Default::default()
        };
        let local = "stuff2_/handGearL/pole@cn.1s";
        let base = "stuff/handGearL/pole.1s";
        let resolve = |files: &[&str]| {
            resolve_rows(&catalog, "bazzi", &selection, None, |path| {
                Ok(files.contains(&path))
            })
        };
        let (rider, mounts) = resolve(&[base, local]).unwrap();
        assert_eq!(rider, Rider::default());
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].paths, [local]);
        assert!(resolve(&[base]).unwrap().1.is_empty());
        assert!(resolve(&[local, "stuff/handGearL/pole@cn.1s"])
            .unwrap_err()
            .contains("multiple exact owners"));
    }

    #[test]
    fn plate_stems_accept_regional_suffixes_and_decimal_points() {
        for name in [
            "curvy_plate@zz",
            "사자번호판@cn",
            "pointcat@tw",
            "굿게임번호판@th",
            "5.1번호판",
        ] {
            assert!(plate_name(name));
            assert!(!decoration_name(name));
        }
        for name in [
            "", "@zz", "p@zz@cn", "p@xx", "p@", "p.png", "1.2.3", ".1", "1.", "../p", "a/b",
            r"a\b", "p:1",
        ] {
            assert!(!plate_name(name), "{name}");
        }
    }

    #[test]
    fn uniform_character_case_requires_a_unique_fallback() {
        let table = |name| json!({"children":[{"name":name,"children":[{"name":"coat"}]}]});
        let tables = [(table("Rider"), false), (table("RIDER"), true)];
        assert!(uniform_descriptor(&tables, "RIDER", "coat").unwrap().1);
        assert!(matches!(
            uniform_descriptor(&tables, "rider", "coat"),
            Err(UniformError::Resource(_))
        ));
        assert!(uniform_descriptor(&tables[..1], "rider", "coat").is_ok());
        assert!(matches!(
            uniform_descriptor(&tables[..1], "Rider", "Coat"),
            Err(UniformError::Unavailable(_))
        ));
    }

    #[test]
    fn decoration_path_component() {
        for s in ["뮤즈 풍선", "윈드엣지HT+풍선"] {
            assert!(decoration_name(s))
        }
        for s in ["..", "a/b", "a\\b", " ", "x:", "x."] {
            assert!(!decoration_name(s))
        }
    }

    #[test]
    fn pack_selectors_distinguish_compatible_category_and_missing_item() {
        let row = |tag, id, color| {
            json!({"name":tag,"attributes":[
                {"name":"id","value":id},{"name":"color","value":color}
            ]})
        };
        let catalog = EquipmentCatalog::new(
            json!({"children":[row("partsTailLamp", "2", "255 255 255 255"),
                row("partsTailLamp12", "2", "255 240 240 240")]}),
            Value::Null,
            [(("77".into(), "2".into()), "迅 白色车灯部件".into())].into(),
        );
        let select = |name: &str, grade| {
            catalog.select(
                EquipmentSlot::TailLight,
                &EquipmentItem::Name(name.into()),
                grade,
                "whiteKnightXUN",
            )
        };
        assert_eq!(
            select("迅 白色车灯部件", 9.).unwrap().row.attr("color"),
            Some("255 240 240 240")
        );
        assert_eq!(select("2", 8.).unwrap().tag, "partsTailLamp");
        assert!(select("partsTailLamp:2", 9.)
            .err()
            .unwrap()
            .contains("incompatible"));
        assert!(select("9", 9.)
            .err()
            .unwrap()
            .contains("unknown tail light"));
    }
}
