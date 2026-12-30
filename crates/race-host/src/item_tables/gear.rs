//! Kart and rider bonuses from base and regional ItemTable rows.
//! Keep the effective chances in the race, independent of model and scene handles.
use super::{attr, number, override_value, probability, BTreeMap, Bonus, Value};

use openkart_resources::equipment::catalog::EquipmentRow;
use openkart_rules::race_items::{Accessories, Goggles, ItemRules};

fn fraction(value: &str) -> Option<f32> {
    value
        .trim()
        .parse()
        .ok()
        .filter(|x| (0.0..=1.0).contains(x))
}

fn lens<'a>(id: u16, previous: Goggles, field: impl Fn(&str) -> Option<&'a str>) -> Goggles {
    let get = |key| override_value(field(key), format_args!("goggle {id} {key}"), fraction);
    Goggles {
        trans: get("trans").unwrap_or(previous.trans),
        cloud_time: get("cloudTime").unwrap_or(previous.cloud_time),
    }
}

// The columns are shared. A selected character must validate every supplied
// value, while a story actor inherits missing or malformed overrides.
fn character_fields(gear: &mut Accessories) -> [(&'static str, &mut u32); 3] {
    [
        ("lucciUfo", &mut gear.lucci_ufo),
        ("lucciMine", &mut gear.lucci_mine),
        ("lucciForceZone", &mut gear.lucci_force_zone),
    ]
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rider {
    pub character: Option<u16>,
    pub has_ordinary_pet: bool,
    pub gear: Accessories,
    pub balloon: Option<(u32, u32)>,
}

impl Rider {
    pub(crate) fn character(
        id: Option<u16>,
        row: Option<&EquipmentRow<'_>>,
    ) -> Result<Self, String> {
        let mut gear = Accessories {
            zero_character_id: id == Some(0),
            ..Default::default()
        };
        for (key, chance) in character_fields(&mut gear) {
            if let Some(raw) = row.and_then(|r| r.row.attr(key)) {
                *chance = probability(raw).ok_or_else(|| format!("invalid character {key}"))?;
            }
        }
        Ok(Self {
            character: id,
            has_ordinary_pet: false,
            gear,
            balloon: None,
        })
    }

    pub(crate) fn equip(&mut self, item: &EquipmentRow<'_>) -> Result<(), String> {
        match item.tag {
            "pet" => {
                let defense = |key| {
                    item.row
                        .attr(key)
                        .map(|raw| {
                            probability(raw)
                                .ok_or_else(|| format!("invalid pet {key} for {}", item.id))
                        })
                        .transpose()
                };
                self.has_ordinary_pet = item.id != 0;
                self.gear.pet_devil = Some(defense("devil")?.unwrap_or(0));
                self.gear.pet_rocket = defense("rocket")?;
                self.gear.pet_water_bomb = defense("waterBomb")?;
                self.gear.pet_snow_bomb = defense("snowBomb")?;
                self.gear.pet_water_fly = defense("waterfly")?;
            }
            "goggle" if item.id != 0 => {
                self.gear.goggles =
                    Some(lens(item.id, Default::default(), |key| item.row.attr(key)));
            }
            "headBand" => {
                // A decoration can have no authored UFO defense chance.
                self.gear.headband = match item.row.attr("probability") {
                    Some(raw) => probability(raw)
                        .ok_or_else(|| format!("invalid headband probability for {}", item.id))?,
                    None => 0,
                };
            }
            "balloon" => {
                let get = |key| {
                    item.row
                        .attr(key)
                        .and_then(|v| v.parse::<u32>().ok())
                        .ok_or_else(|| format!("missing or invalid balloon {key} for {}", item.id))
                };
                // P3563's ordinary balloons (including #1) omit the chance
                // override. Preserve the original 80% rule for those rows.
                let p = if item.row.attr("prob").is_none() {
                    80
                } else {
                    get("prob")?
                };
                if p > 100 {
                    return Err("invalid balloon probability".into());
                }
                self.balloon = Some((p, get("effect")?));
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct RiderTable {
    characters: BTreeMap<u16, Accessories>,
    bands: BTreeMap<u16, u32>,
    goggles: BTreeMap<u16, Goggles>,
}

fn merge_kart(id: u16, row: &Value, bonus: &mut Bonus) {
    if let Some(alpha) = override_value(
        attr(row, "trans"),
        format_args!("kart {id} trans"),
        fraction,
    ) {
        bonus.cloud_alpha = Some(alpha);
    }
    for key in [
        "siren",
        "mineWithEggMine",
        "mineWithKindOfEgg",
        "rocket",
        "banana",
        "iceBanana",
        "waterMine",
        "mine",
        "devil",
        "useTwoRocket",
        "useTwoGoldRocket",
        "waterAngel",
        "eatMine",
        "eatForceZone",
        "forceZone",
        "waterflyToWaterBomb",
        "waterfly",
        "onlyWaterBomb",
        "allflyToAllBomb",
    ] {
        if let Some(raw) = attr(row, key) {
            // A disabled primary rate can coexist with a valid alternate.
            // Clear the inherited rate without reporting a malformed pair.
            if raw.split_once(',').is_some_and(|(first, other)| {
                first.trim() == "-1" && other.trim().parse::<u32>().is_ok_and(|p| p <= 100)
            }) {
                bonus.chance.remove(key);
                continue;
            }
            // Missing inherits, an invalid override clears, and zero is authored.
            if let Some(p) = override_value(Some(raw), format_args!("kart {id} {key}"), probability)
            {
                bonus.chance.insert(key.into(), p);
            } else {
                bonus.chance.remove(key);
            }
        }
    }
}

/// Apply one ItemTable in document order. Each category has its own ID space.
pub(super) fn merge_equipment(
    table: &Value,
    bonuses: &mut BTreeMap<u16, Bonus>,
    riders: &mut RiderTable,
) {
    for row in table["children"].as_array().into_iter().flatten() {
        let Some(kind @ ("kart" | "character" | "goggle" | "headBand")) = row["name"].as_str()
        else {
            continue;
        };
        let Some(id) = number(row, "id").and_then(|n| u16::try_from(n).ok()) else {
            continue;
        };
        match kind {
            "kart" => merge_kart(id, row, bonuses.entry(id).or_default()),
            "character" => {
                let mut gear = riders.character(Some(id));
                for (key, chance) in character_fields(&mut gear) {
                    if let Some(p) = override_value(
                        attr(row, key),
                        format_args!("character {id} {key}"),
                        probability,
                    ) {
                        *chance = p;
                    }
                }
                if gear == Accessories::default() {
                    riders.characters.remove(&id);
                } else {
                    riders.characters.insert(id, gear);
                }
            }
            "goggle" if id != 0 => {
                let entry = riders.goggles.entry(id).or_default();
                *entry = lens(id, *entry, |key| attr(row, key));
            }
            "headBand" => {
                if let Some(p) = override_value(
                    attr(row, "probability"),
                    format_args!("headBand {id} probability"),
                    probability,
                ) {
                    riders.bands.insert(id, p);
                }
            }
            _ => {}
        }
    }
}

impl RiderTable {
    pub(crate) fn opponent(&self, actor: &Value) -> Accessories {
        let id = |key| number(actor, key).and_then(|n| u16::try_from(n).ok());
        Accessories {
            goggles: id("goggleId").and_then(|id| self.goggles.get(&id)).copied(),
            ..self.resolve(id("characterId"), id("headBandId"))
        }
    }

    pub(crate) fn resolve(&self, character: Option<u16>, headband: Option<u16>) -> Accessories {
        Accessories {
            zero_character_id: character == Some(0),
            headband: headband
                .and_then(|i| self.bands.get(&i))
                .copied()
                .unwrap_or_default(),
            ..self.character(character)
        }
    }

    fn character(&self, id: Option<u16>) -> Accessories {
        id.and_then(|id| self.characters.get(&id))
            .copied()
            .unwrap_or_default()
    }
}

impl Rider {
    pub(crate) fn apply_to_slot(self, rules: &mut ItemRules, slot: usize) -> Result<(), String> {
        self.character.ok_or("missing character item identity")?;
        if self.balloon.is_some() && rules.balloon_lives.contains(&0) {
            return Err("missing balloon recovery timing".into());
        }
        rules.gear[slot] = self.gear;
        Ok(())
    }

    /// Fill only the shared seats. Opponents and independent seats keep their own gear.
    pub(crate) fn apply_to_grid(self, rules: &mut ItemRules, count: usize) -> Result<(), String> {
        self.apply_to_slot(rules, 0)?;
        rules.gear[..count].fill(self.gear);
        rules.balloon = self.balloon;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{host::cosmetics::resolve_rows, EquipmentItem, RaceEquipmentSelection};
    use openkart_resources::equipment::catalog::EquipmentCatalog;
    use serde_json::json;

    fn row(tag: &str, fields: &[(&str, &str)]) -> Value {
        json!({"name": tag, "attributes": fields.iter().map(|(name,value)|
            json!({"name": name, "value": value})).collect::<Vec<_>>()})
    }

    #[test]
    fn zero_character_id_is_distinct_from_a_character_without_a_bonus() {
        let table = RiderTable::default();
        for id in [0, 1, 777] {
            let selected = Rider::character(Some(id), None).unwrap();
            let opponent = table.opponent(&row("actor", &[("characterId", &id.to_string())]));
            assert_eq!(opponent, selected.gear);
            assert_eq!(opponent.zero_character_id, id == 0);
            assert_eq!(opponent.lucci_force_zone, 0);
            let digest = serde_json::to_value(opponent).unwrap();
            assert_eq!(digest.get("zero_character_id").is_some(), id == 0);
        }
        assert_eq!(table.opponent(&row("actor", &[])), Accessories::default());
    }

    #[test]
    fn kart_overrides_distinguish_absent_zero_and_invalid_before_track_selection() {
        let base = json!({"children": [
            row("kart", &[("id","8"), ("rocket","30"), ("siren","55"), ("useTwoRocket","100"),
                          ("banana","70"), ("iceBanana","100"), ("trans","0.4")]),
            row("kart", &[("id","65536"), ("rocket","100")])
        ]});
        let local = json!({"children": [
            row("kart", &[("id","8"), ("useTwoRocket","0,80"), ("rocket","-1"),
                          ("iceBanana","80"), ("trans","1.5")])
        ]});
        for (track, threshold) in [("ICE_R01", 80), ("village_R01", 70)] {
            let mut bonuses = BTreeMap::new();
            let mut riders = RiderTable::default();
            for table in [&base, &local] {
                merge_equipment(table, &mut bonuses, &mut riders);
            }
            super::super::apply_track(track, &mut bonuses);
            assert_eq!(bonuses.len(), 1);
            let kart = &bonuses[&8];
            assert_eq!(kart.cloud_alpha, Some(0.4));
            assert_eq!(
                kart.chance,
                BTreeMap::from([
                    ("banana".into(), threshold),
                    ("siren".into(), 55),
                    ("useTwoRocket".into(), 0)
                ])
            );
        }
    }

    #[test]
    fn disabled_first_water_fly_rate_is_not_malformed() {
        let table = json!({"children":[
            row("kart", &[("id","2"), ("waterfly","35")]),
            row("kart", &[("id","2"), ("waterfly","-1, 80")]),
            row("kart", &[("id","3"), ("waterfly","-1,broken")]),
            row("kart", &[("id","4"), ("waterfly","0,80")]),
            row("kart", &[("id","5"), ("waterfly","20,80")])
        ]});
        let mut bonuses = BTreeMap::new();
        let traces = super::super::source_traces(|| {
            merge_equipment(&table, &mut bonuses, &mut RiderTable::default());
        });
        assert_eq!(traces, ["invalid item override: kart 3 waterfly"]);
        assert!(!bonuses[&2].chance.contains_key("waterfly"));
        assert_eq!(bonuses[&4].chance["waterfly"], 0);
        assert_eq!(bonuses[&5].chance["waterfly"], 20);
    }

    #[test]
    fn equipment_diagnostics_only_name_parsed_rows_and_malformed_fields() {
        let base = json!({"children":[
            row("kart", &[("id","3"), ("rocket","50"), ("siren","45"), ("mine","60")]),
            row("goggle", &[("id","3"), ("trans","0.8"), ("cloudTime","0.5")]),
            row("character", &[("id","3"), ("lucciMine","75")]),
            row("headBand", &[("id","3"), ("probability","30")])
        ]});
        let bad = "/packs/local.bml";
        let local = json!({"children":[
            row("kart", &[("id","65536"), ("rocket",bad)]),
            row("goggle", &[("id","0"), ("trans",bad)]),
            row("pet", &[("id","3"), ("rocket",bad)]),
            row("kart", &[("id","3"), ("rocket",bad), ("siren","0,80")]),
            row("goggle", &[("id","3"), ("trans",bad), ("cloudTime","0")]),
            row("character", &[("id","3"), ("lucciMine",bad)]),
            row("headBand", &[("id","3"), ("probability",bad)])
        ]});
        let mut bonuses = BTreeMap::new();
        let mut riders = RiderTable::default();
        let traces = super::super::source_traces(|| {
            for table in [&base, &local] {
                merge_equipment(table, &mut bonuses, &mut riders);
            }
        });
        assert_eq!(
            traces,
            [
                "invalid item override: kart 3 rocket",
                "invalid item override: goggle 3 trans",
                "invalid item override: character 3 lucciMine",
                "invalid item override: headBand 3 probability",
            ]
        );
        assert_eq!(
            bonuses[&3].chance,
            BTreeMap::from([("siren".into(), 0), ("mine".into(), 60)])
        );
        let gear = riders.opponent(&row(
            "actor",
            &[("characterId", "3"), ("headBandId", "3"), ("goggleId", "3")],
        ));
        assert_eq!(gear.lucci_mine, 75);
        assert_eq!(gear.headband, 30);
        assert_eq!(
            gear.goggles,
            Some(Goggles {
                trans: 0.8,
                cloud_time: 0.0
            })
        );
    }

    #[test]
    fn selected_goggle_does_not_report_another_lens() {
        let catalog = EquipmentCatalog::new(
            json!({"children":[
                row("goggle", &[("id","2"), ("name","clear"), ("trans","0")]),
                row("goggle", &[("id","3"), ("name","dark"), ("trans","../local.bml")])
            ]}),
            Value::Null,
            Default::default(),
        );
        let select = |id| {
            let selection = RaceEquipmentSelection {
                goggle_id: Some(EquipmentItem::Id(id)),
                ..Default::default()
            };
            resolve_rows(&catalog, "pilot", &selection, None, |path| {
                Ok(path.starts_with("stuff2_/"))
            })
            .unwrap()
            .0
            .gear
            .goggles
            .unwrap()
        };
        assert!(super::super::source_traces(|| assert_eq!(select(2).trans, 0.0)).is_empty());
        assert_eq!(
            super::super::source_traces(|| assert_eq!(select(3), Goggles::default())),
            ["invalid item override: goggle 3 trans"]
        );
    }

    #[test]
    fn selected_and_story_gear_share_columns_but_handle_invalid_overrides_differently() {
        let base = json!({"children":[
            row("character",&[("id","4"), ("name","pilot"), ("lucciMine","25"), ("lucciUfo","50")]),
            row("headBand",&[("id","4"), ("name","band"), ("probability","70")]),
            row("goggle",&[("id","4"), ("name","lens"), ("trans","0.6")])
        ]});
        let actor = row(
            "actor",
            &[("characterId", "4"), ("headBandId", "4"), ("goggleId", "4")],
        );
        let selection = RaceEquipmentSelection {
            head_band_id: Some(EquipmentItem::Id(4)),
            goggle_id: Some(EquipmentItem::Id(4)),
            ..Default::default()
        };
        for (raw, ufo) in [("0,80", 0), ("101", 50)] {
            let local = json!({"children":[
                row("character",&[("id","4"), ("lucciUfo",raw), ("lucciForceZone","40,90")]),
                row("goggle",&[("id","4"), ("cloudTime","0.35")])
            ]});
            let mut riders = RiderTable::default();
            let mut bonuses = BTreeMap::new();
            for table in [&base, &local] {
                merge_equipment(table, &mut bonuses, &mut riders);
            }
            let gear = riders.opponent(&actor);
            assert_eq!(
                gear,
                Accessories {
                    lucci_mine: 25,
                    lucci_ufo: ufo,
                    lucci_force_zone: 40,
                    headband: 70,
                    goggles: Some(Goggles {
                        trans: 0.6,
                        cloud_time: 0.35
                    }),
                    ..Default::default()
                }
            );
            let catalog = EquipmentCatalog::new(base.clone(), local, Default::default());
            let selected = resolve_rows(&catalog, "pilot", &selection, Some(4), |_| Ok(false));
            if raw == "101" {
                assert_eq!(
                    selected.err().as_deref(),
                    Some("invalid character lucciUfo")
                );
            } else {
                assert_eq!(selected.unwrap().0.gear, gear);
            }
        }
    }

    #[test]
    fn headband_effect_uses_authored_chance_and_rejects_invalid_values() {
        for (raw, expected) in [
            ("0", Ok(0)),
            ("70,90", Ok(70)),
            ("101", Err("invalid headband probability for 4")),
        ] {
            let catalog = EquipmentCatalog::new(
                json!({"children":[row("headBand", &[("id", "4"), ("name", "band"), ("probability", raw)])]}),
                Value::Null,
                Default::default(),
            );
            let item = &catalog.items(crate::EquipmentSlot::HeadBand).unwrap()[0];
            let mut rider = Rider::default();
            let selected = rider.equip(item).map(|()| rider.gear.headband);
            assert_eq!(selected.as_ref().copied().map_err(String::as_str), expected);
        }
    }
}
