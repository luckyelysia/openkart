//! Rider equipment independent of kart physics and the ordinary item belt.
use crate::{
    assets::Client, host::cosmetics::equipment_catalog, EquipmentItem, EquipmentSlot,
    RaceEquipmentSelection,
};

pub(crate) type NameColors = [String; 2];

#[derive(Default)]
pub(crate) struct Extras {
    pub colors: Option<NameColors>,
    pub bonus: AwardBonus,
}

/// Only modifies explicitly supplied base awards. Never creates account balances.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwardBonus {
    rp: u8,
    lucci: u8,
}

impl AwardBonus {
    pub(crate) fn for_card(name: &str) -> Option<Self> {
        // Use catalog identities, not translated titles or coincidental row numbers.
        let (rp, lucci) = match name {
            "rp_bc" => (100, 0),
            "lucci_bc" => (0, 100),
            "rplucci_bc" => (70, 70),
            "rplucci20_bc" => (20, 20),
            "rp_bc50" => (50, 0),
            "lucci_bc50" => (0, 50),
            _ => return None,
        };
        Some(Self { rp, lucci })
    }

    pub(crate) fn label(self) -> String {
        match (self.rp, self.lucci) {
            (0, n) => format!("Lucci +{n}%"),
            (n, 0) => format!("RP +{n}%"),
            (rp, lucci) => format!("RP +{rp}% / Lucci +{lucci}%"),
        }
    }

    pub fn apply(self, rp: Option<u32>, lucci: Option<u32>) -> (Option<u32>, Option<u32>) {
        let scale = |base: u32, extra: u8| {
            let total = u64::from(base) * (100 + u64::from(extra)) / 100;
            total.min(u64::from(u32::MAX)) as u32
        };
        (
            rp.map(|n| scale(n, self.rp)),
            lucci.map(|n| scale(n, self.lucci)),
        )
    }
}

pub(crate) fn resolve(
    client: &mut Client<'_>,
    gear: &mut RaceEquipmentSelection,
) -> Result<Extras, String> {
    let mut extras = Extras::default();
    for (slot, field) in [
        (EquipmentSlot::RidColor, &mut gear.rid_color_id),
        (EquipmentSlot::SpecialKit, &mut gear.special_kit_id),
        (EquipmentSlot::RpLucciBonus, &mut gear.rp_lucci_bonus_id),
    ] {
        let Some(selector) = field.as_ref() else {
            continue;
        };
        let catalog = equipment_catalog(client)?;
        let item = catalog.select(slot, selector, 0., "rider")?;
        match slot {
            EquipmentSlot::RidColor => {
                let color = |key: &str| {
                    let value = item.row.attr(key).unwrap_or_default();
                    let channels = value.split_whitespace().collect::<Vec<_>>();
                    if channels.len() != 4 || channels.iter().any(|c| c.parse::<u8>().is_err()) {
                        return Err(format!("ridColor {} has invalid {key}", item.id));
                    }
                    Ok(channels.join(" "))
                };
                extras.colors = Some([color("color1")?, color("color2")?]);
            }
            EquipmentSlot::RpLucciBonus => {
                if let Some(bonus) = item.internal.as_deref().and_then(AwardBonus::for_card) {
                    extras.bonus = bonus;
                } else {
                    eprintln!(
                        "rpLucciBonus {}: no verified local award rate; base awards unchanged",
                        item.id
                    );
                }
            }
            // AI team and boss stages require both stock and remaining uses.
            // An equipped selector grants neither in normal races.
            EquipmentSlot::SpecialKit => {}
            _ => unreachable!(),
        }
        *field = Some(EquipmentItem::Id(item.id));
    }
    Ok(extras)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn personal_equipment_validates_all_three_catalogs() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data")?;
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        for (slot, count) in [
            (EquipmentSlot::RidColor, 6),
            (EquipmentSlot::SpecialKit, 8),
            (EquipmentSlot::RpLucciBonus, 6),
        ] {
            let catalog = equipment_catalog(&mut client)?;
            let items = catalog.items(slot)?;
            assert_eq!(items.len(), count);
            for id in items.into_iter().map(|item| item.id).chain([u16::MAX]) {
                let mut gear = RaceEquipmentSelection::default();
                let field = match slot {
                    EquipmentSlot::RidColor => &mut gear.rid_color_id,
                    EquipmentSlot::SpecialKit => &mut gear.special_kit_id,
                    EquipmentSlot::RpLucciBonus => &mut gear.rp_lucci_bonus_id,
                    _ => unreachable!(),
                };
                *field = Some(EquipmentItem::Id(id));
                let result = resolve(&mut client, &mut gear);
                if id == u16::MAX {
                    assert!(result.is_err());
                    continue;
                }
                let extra = result?;
                assert_eq!(extra.colors.is_some(), slot == EquipmentSlot::RidColor);
                assert_eq!(
                    extra.bonus != AwardBonus::default(),
                    slot == EquipmentSlot::RpLucciBonus
                );
            }
        }
        Ok(())
    }

    #[test]
    fn awards_are_optional_and_bounded() {
        for (name, rp, lucci) in [
            ("rp_bc", 10, 7),
            ("lucci_bc", 5, 14),
            ("rplucci_bc", 8, 11),
            ("rplucci20_bc", 6, 8),
            ("rp_bc50", 7, 7),
            ("lucci_bc50", 5, 10),
        ] {
            let card = AwardBonus::for_card(name).unwrap();
            assert_eq!(card.apply(Some(5), Some(7)), (Some(rp), Some(lucci)));
            assert_eq!(card.apply(None, Some(u32::MAX)), (None, Some(u32::MAX)));
        }
        assert_eq!(AwardBonus::for_card("unverified"), None);
    }
}
