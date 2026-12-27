use super::table_attr;
use openkart_resources::parse_decimal_number;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KartLinkedCharacter {
    pub name: String,
    pub animation_type: u8,
    pub always: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct KartPresentationMetadata {
    pub animation_type: u8,
    pub grade: Option<f64>,
    pub hide_character: bool,
    pub fixed_plate_id: Option<u16>,
    pub linked_character: Option<KartLinkedCharacter>,
}

pub(crate) fn kart_presentation_from_tables<T: std::borrow::Borrow<serde_json::Value>>(
    kart: &str,
    tables: impl IntoIterator<Item = Result<Option<T>, String>>,
) -> Result<KartPresentationMetadata, String> {
    let mut animation = None;
    let mut grade = None;
    let mut hide_character = false;
    let mut fixed_plate_id = None;
    let mut linked_character = None;
    for table in tables {
        let Some(root) = table? else { continue };
        let root = root.borrow();
        grade = grade.or_else(|| kart_grade_in_table(root, kart));
        let kart_row = kart_in_table(root, kart);
        if let Some(value) = kart_row
            .and_then(|node| table_attr(node, "characterAniType"))
            .filter(|_| animation.is_none())
        {
            animation.get_or_insert(
                value
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid characterAniType {value}"))?,
            );
        }
        if let Some(kart_row) = kart_row {
            fixed_plate_id = fixed_plate_id.or_else(|| {
                table_attr(kart_row, "fixedPlateId")
                    .and_then(|value| value.trim().parse::<u16>().ok())
            });
            hide_character |= matches!(table_attr(kart_row, "hideChar"), Some("true" | "1"));
            if linked_character.is_none() {
                linked_character = linked_character_in_table(root, kart_row)?;
            }
        }
    }
    Ok(KartPresentationMetadata {
        animation_type: animation.unwrap_or(0),
        grade,
        hide_character,
        fixed_plate_id,
        linked_character,
    })
}

/// A catalog namespace selects the model file. Item tables use the bare name.
pub(crate) fn kart_model_id(kart: &str) -> &str {
    kart.strip_prefix("kart/")
        .or_else(|| kart.strip_prefix("kart_/"))
        .unwrap_or(kart)
}

/// Keep the numeric identity and generation from one registration. An
/// overlay can bind the same name to another id or reuse a base id.
pub(crate) fn registered_kart<'a>(
    tables: impl IntoIterator<Item = &'a serde_json::Value>,
    kart: &str,
) -> Option<(u16, &'a str, u16)> {
    tables.into_iter().find_map(|table| {
        let row = kart_in_table(table, kart)?;
        let number = |key| {
            let value = table_attr(row, key)?;
            value
                .trim()
                .parse::<u16>()
                .inspect_err(|_| {
                    eprintln!("kart {kart}: ignoring registration with invalid {key} {value:?}");
                })
                .ok()
        };
        let grade = number("engineGrade")?;
        let id = number("id")?;
        Some((id, table_attr(row, "name")?.trim(), grade))
    })
}

pub(crate) fn kart_in_table<'a>(
    root: &'a serde_json::Value,
    kart: &str,
) -> Option<&'a serde_json::Value> {
    root["children"]
        .as_array()?
        .iter()
        .filter(|node| node["name"].as_str() == Some("kart"))
        .find(|node| {
            table_attr(node, "name").is_some_and(|name| name.trim().eq_ignore_ascii_case(kart))
        })
}

pub(super) fn kart_grade_in_table(root: &serde_json::Value, kart: &str) -> Option<f64> {
    let raw = table_attr(kart_in_table(root, kart)?, "engineGrade")?;
    let grade = parse_decimal_number(raw)
        .filter(|grade| grade.is_finite() && grade.fract() == 0. && (0. ..=9.).contains(grade));
    if grade.is_none() {
        eprintln!("kart {kart}: ignoring invalid presentation engineGrade {raw:?}");
    }
    grade
}

pub(super) fn linked_character_in_table(
    root: &serde_json::Value,
    kart_row: &serde_json::Value,
) -> Result<Option<KartLinkedCharacter>, String> {
    let Some(value) = table_attr(kart_row, "linkCharacterId")
        .filter(|value| !value.trim().is_empty() && *value != "0")
    else {
        return Ok(None);
    };
    let id = value
        .parse::<u16>()
        .map_err(|_| "Invalid linkCharacterId in item table")?;
    let character = root["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| {
            row["name"] == "character"
                && table_attr(row, "id").and_then(|value| value.parse::<u16>().ok()) == Some(id)
        })
        .ok_or("linked character item is missing from item table")?;
    let name = table_attr(character, "name")
        .map(str::trim)
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
        .ok_or("linked character item has no model name")?
        .to_owned();
    let animation_type = table_attr(character, "characterAniType")
        .map(str::parse::<u8>)
        .transpose()
        .map_err(|_| "Invalid linked character animation type")?
        .unwrap_or(0);
    Ok(Some(KartLinkedCharacter {
        name,
        animation_type,
        always: matches!(
            table_attr(kart_row, "alwaysLinkCharacter"),
            Some("true" | "1")
        ),
    }))
}

#[test]
fn presentation_stops_at_the_first_read_error_even_after_a_valid_grade() {
    let base = serde_json::json!({"children": [
        {"name": "kart", "attributes": [
            {"name": "name", "value": "Sample"},
            {"name": "engineGrade", "value": "7"}
        ]}
    ]});
    let table = Some(&base);
    let mut tables = [Ok(table), Err("overlay read failed".into()), Ok(table)].into_iter();
    let error = kart_presentation_from_tables("sample", &mut tables).unwrap_err();
    assert_eq!(error, "overlay read failed");
    assert_eq!(tables.len(), 1);
}
