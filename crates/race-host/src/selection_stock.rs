//! Resolve the registered kart before consulting its stock tables.
use super::{assets, discovery, host, Era, RaceOptions, SpeedGrade};
use openkart_resources::parameters::legacy_stock::{self, P872Stock};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};

const MAX_STOCK_BYTES: u64 = 4 * 1024 * 1024;

type Identity = (u16, String);
type Fields = serde_json::Map<String, serde_json::Value>;

pub(super) struct Registration<'a> {
    kart: &'a str,
    series: bool,
    pub(super) historical: Option<(assets::LegacyTimeAttack, u8)>,
}

impl<'a> Registration<'a> {
    pub(super) fn new(client: &assets::Client<'_>, kart: &'a str, speed: SpeedGrade) -> Self {
        let series = client.legacy_time_attack();
        Self {
            kart,
            series: series.is_some(),
            historical: series.zip(speed.historical_s_selector()),
        }
    }

    pub(super) fn stock_identity(
        &self,
        client: &mut assets::Client<'_>,
    ) -> Result<Option<Identity>, String> {
        let kart_id = assets::kart_model_id(self.kart);
        if self.historical.is_some() {
            discovery::unique_legacy_kart(client, kart_id).map(Some)
        } else {
            host::bootstrap::kart_item_identity(client, kart_id)
        }
    }

    pub(super) fn resolve(
        self,
        client: &mut assets::Client<'_>,
        p2626_room: bool,
        selected_id: Option<u16>,
        equipment: Option<&host::race_equipment::ResolvedRaceEquipment>,
        options: &RaceOptions,
        p872_stock_path: Option<&Path>,
    ) -> Result<Stock, String> {
        let kart = self.kart;
        let kart_id = assets::kart_model_id(kart);
        let layout = client.resource_version()?.to_owned();
        let selector = p872_selector(&layout, options.era, options.speed);
        if p872_stock_path.is_some() && selector.is_none() {
            return Err(
                "--legacy-stock requires peak or origin, a compatible legacy pack and beginner, l3, l2 or l1 speed".into(),
            );
        }
        // Keep a validated ungraded ID even when cosmetics do not require a
        // garage build. Re-selecting by name could choose a different row.
        let item_identity = if p2626_room {
            let tables = discovery::item_table_roots(client);
            let (id, model, _) = assets::registered_kart(tables.iter().map(AsRef::as_ref), kart_id)
                .ok_or_else(|| format!("P2626 room vehicle {kart} has no stock registration"))?;
            if selected_id.is_some_and(|selected| selected != id) {
                return Err(format!(
                    "P2626 room vehicle {kart} requires stock item {id}"
                ));
            }
            host::race_equipment::validate_kart_id(client, model, id)?;
            Some((id, model.to_owned()))
        } else if let Some(row) = equipment {
            Some((row.item_id, row.internal_id.clone()))
        } else if let Some(id) =
            selected_id.filter(|_| client.is_p3563() && client.region() == "cn")
        {
            Some(host::race_equipment::selected_kart_identity(
                client, kart_id, id,
            )?)
        } else if let Some(id) = selected_id.filter(|_| self.series) {
            Some((id, kart_id.to_owned()))
        } else {
            self.stock_identity(client)?
        };
        Stock::load(
            layout,
            item_identity,
            selector,
            p872_stock_path,
            client.region(),
        )
    }
}

fn p872_selector(layout: &str, era: Era, speed: SpeedGrade) -> Option<u8> {
    match (layout, era, speed) {
        (
            "p872",
            Era::Peak | Era::Origin,
            SpeedGrade::Beginner | SpeedGrade::L3 | SpeedGrade::L2 | SpeedGrade::L1,
        ) => Some(speed.speed_type()),
        _ => None,
    }
}

pub(super) struct Stock {
    pub(super) layout: String,
    pub(super) item_identity: Option<Identity>,
    pub(super) p872_stock_speed: bool,
    pub(super) legacy_stock: Option<Fields>,
    pub(super) stock_notice: Option<&'static str>,
}

impl Stock {
    fn load(
        mut layout: String,
        item_identity: Option<Identity>,
        selector: Option<u8>,
        path: Option<&Path>,
        region: &str,
    ) -> Result<Self, String> {
        let identity = item_identity.as_ref().zip(selector);
        let mut external = None;
        if let Some(path) = path {
            let (table, bytes) = read_external(path)?;
            external =
                identity.and_then(|((id, model), speed)| table.fields_for(*id, model, speed));
            if external.is_some() {
                layout = format!("p872-stock-{region}-{:x}", Sha256::digest(&bytes));
            }
        }
        // Validate the embedded table even on an external hit.
        let embedded = identity
            .map(|((id, model), speed)| legacy_stock::p872_fields(*id, model, speed))
            .transpose()?
            .flatten();
        let stock_notice = path.map(|_| match (identity, &external, &embedded) {
            (None, _, _) => "no registered identity, using shared baseline",
            (_, Some(_), _) => "external match",
            (_, None, Some(_)) => "external miss, using embedded match",
            (_, None, None) => "external and embedded miss, using shared baseline",
        });
        Ok(Self {
            layout,
            item_identity,
            p872_stock_speed: selector.is_some(),
            legacy_stock: external.or(embedded),
            stock_notice,
        })
    }
}

fn read_external(path: &Path) -> Result<(P872Stock, Vec<u8>), String> {
    let read = |error: String| format!("cannot read --legacy-stock {}: {error}", path.display());
    let file = File::open(path).map_err(|error| read(error.to_string()))?;
    let mut bytes = Vec::new();
    file.take(MAX_STOCK_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| read(error.to_string()))?;
    if bytes.len() as u64 > MAX_STOCK_BYTES {
        return Err(read("Legacy stock file exceeds 4 MiB".into()));
    }
    let table = P872Stock::parse(&bytes)
        .map_err(|error| format!("invalid --legacy-stock {}: {error}", path.display()))?;
    Ok((table, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(path: Option<&Path>, model: Option<&str>) -> Result<Stock, String> {
        let identity = model.map(|name| (232, name.to_owned()));
        let selector = p872_selector("p872", Era::Peak, SpeedGrade::L1);
        Stock::load("p872".into(), identity, selector, path, "cn")
    }

    #[test]
    fn p872_requires_compatible_layout_era_and_speed() {
        use SpeedGrade::*;
        assert_eq!(p872_selector("p872", Era::Origin, Beginner), Some(1));
        assert_eq!(p872_selector("p2626", Era::Peak, L1), None);
        assert_eq!(p872_selector("p872", Era::Modern, L1), None);
        // S4 shares L1's numeric selector but must not use P872 stock.
        assert_eq!(p872_selector("p872", Era::Peak, S4), None);
    }

    #[test]
    fn external_match_overrides_embedded_and_partitions_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stock.json");
        let embedded = load(None, Some("practiceR4")).unwrap();
        assert_eq!(embedded.stock_notice, None);
        let fields = embedded.legacy_stock.as_ref().unwrap();
        let values: Vec<_> = (1..=4).map(|speed| vec![speed; fields.len()]).collect();
        let write = |model: &str| {
            let json = serde_json::json!({
                "fields": fields.keys().collect::<Vec<_>>(),
                "vehicles": [[232, model, values]],
            });
            let bytes = serde_json::to_vec(&json).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            bytes
        };

        let bytes = write("practiceR4");
        let external = load(Some(&path), Some("practiceR4")).unwrap();
        assert_eq!(external.stock_notice, Some("external match"));
        assert_eq!(external.legacy_stock.unwrap()["mass"], 4.);
        assert_eq!(
            external.layout,
            format!("p872-stock-cn-{:x}", Sha256::digest(bytes))
        );

        write("other");
        let fallback = load(Some(&path), Some("practiceR4")).unwrap();
        assert_eq!(
            fallback.stock_notice,
            Some("external miss, using embedded match")
        );
        assert_eq!(fallback.legacy_stock, embedded.legacy_stock);
        assert_eq!(fallback.layout, embedded.layout);

        for (model, notice) in [
            (
                Some("missing"),
                "external and embedded miss, using shared baseline",
            ),
            (None, "no registered identity, using shared baseline"),
        ] {
            let baseline = load(Some(&path), model).unwrap();
            assert_eq!(baseline.stock_notice, Some(notice));
            assert!(baseline.p872_stock_speed && baseline.legacy_stock.is_none());
            assert_eq!(baseline.layout, "p872");
        }
    }

    #[test]
    fn external_errors_precede_fallback_even_without_registration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stock.json");
        let failure = |model| load(Some(&path), model).err().unwrap();
        assert!(failure(Some("practiceR4")).starts_with("cannot read --legacy-stock"));
        std::fs::write(&path, b"{}").unwrap();
        assert!(failure(None).starts_with("invalid --legacy-stock"));

        let file = File::create(&path).unwrap();
        file.set_len(MAX_STOCK_BYTES).unwrap();
        assert!(failure(Some("practiceR4")).starts_with("invalid --legacy-stock"));
        file.set_len(MAX_STOCK_BYTES + 1).unwrap();
        assert!(failure(None).ends_with("Legacy stock file exceeds 4 MiB"));
    }
}
