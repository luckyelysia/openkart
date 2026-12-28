//! Optional client UI tables, read only for browsing. Race defaults and
//! equipment resolution use the original discovery indices.
use super::*;
use crate::RacePack;
use openkart_resources::equipment::catalog::{EquipmentRow, EquipmentSlot};

#[derive(Default)]
pub struct DisplayOrder {
    themes: HashMap<String, usize>,
    tracks: HashMap<String, usize>,
    items: HashMap<String, HashMap<u32, usize>>,
}

impl RacePack {
    pub fn display_order(&mut self) -> Result<DisplayOrder, String> {
        let client = self.prepared.as_mut().ok_or("race pack already consumed")?;
        let mut order = DisplayOrder::items(client);
        let locales = region_order(client.region(), client.region_override().is_some());
        let paths = locales
            .iter()
            .map(|locale| format!("dialog2_/selectTrackEx/config@{locale}.bml"))
            .collect::<Vec<_>>();
        if let Some(config) = read_first_document(client, &paths, read_pack_document) {
            for tab in
                child_nodes(&config, "themeTabOrder").flat_map(|tabs| child_nodes(tabs, "theme"))
            {
                if let Some(theme) = attr(tab, "id") {
                    let rank = order.themes.len();
                    order
                        .themes
                        .entry(theme.to_ascii_lowercase())
                        .or_insert(rank);
                }
            }
        }
        for paths in [track_locale_candidates(&locales), track_table_candidates()] {
            if let Some(doc) = read_first_document(client, &paths, read_pack_document) {
                for track in child_nodes(&doc, "track") {
                    let rank = order.tracks.len();
                    for id in ["id", "folder"]
                        .into_iter()
                        .filter_map(|key| attr(track, key))
                    {
                        order.tracks.entry(id.to_ascii_lowercase()).or_insert(rank);
                    }
                }
            }
        }
        Ok(order)
    }
}

impl DisplayOrder {
    pub(crate) fn items(client: &mut Client<'_>) -> Self {
        let mut order = Self::default();
        let locales = region_order(client.region(), client.region_override().is_some());
        let paths = locales
            .iter()
            .map(|locale| format!("zeta_/{locale}/content/itemDictionary.xml"))
            .collect::<Vec<_>>();
        if let Some(doc) = read_first_document(client, &paths, read_pack_document) {
            for item in child_nodes(&doc, "item") {
                if let (Some(tag), Some(values)) = (attr(item, "name"), attr(item, "values")) {
                    order.add(tag, values.split(',').filter_map(parse_u32));
                }
            }
        }
        // Keep registrations outside the dictionary, including old clients
        // without a dictionary. Local overrides keep the first position.
        for table in item_table_roots(client) {
            for row in table["children"].as_array().into_iter().flatten() {
                if let (Some(tag), Some(id)) =
                    (row["name"].as_str(), attr(row, "id").and_then(parse_u32))
                {
                    order.add(tag, [id]);
                }
            }
        }
        order
    }

    fn add(&mut self, tag: &str, ids: impl IntoIterator<Item = u32>) {
        let ranks = self.items.entry(tag.to_owned()).or_default();
        for id in ids {
            let rank = ranks.len();
            ranks.entry(id).or_insert(rank);
        }
    }

    pub fn equipment(&self, slot: EquipmentSlot, rows: &mut [EquipmentRow<'_>]) {
        rows.sort_by_key(|row| {
            let group = slot
                .categories()
                .iter()
                .position(|&(tag, _, _)| row.tag == tag);
            let rank = self
                .items
                .get(row.tag)
                .and_then(|ids| ids.get(&u32::from(row.id)));
            (group, rank.copied().unwrap_or(usize::MAX))
        });
    }

    pub fn entries(&self, catalog: &Catalog, kind: AssetKind) -> Vec<AssetEntry> {
        let mut rows = catalog.entries(kind).to_vec();
        let mut models = HashMap::new();
        if let Some(ids) = self.items.get(kind.label()) {
            for (&id, &rank) in ids {
                if let Some(model) = catalog.paints.actor_name(kind, id) {
                    let best = models.entry(model.to_ascii_lowercase()).or_insert(rank);
                    *best = (*best).min(rank);
                }
            }
        }
        rows.sort_by_cached_key(|row| {
            let id = row
                .id
                .rsplit('/')
                .next()
                .unwrap_or(&row.id)
                .to_ascii_lowercase();
            let (theme, position) = if kind == AssetKind::Track {
                let theme = id
                    .split_once('_')
                    .and_then(|(prefix, _)| self.themes.get(prefix));
                (theme.copied().unwrap_or(usize::MAX), self.tracks.get(&id))
            } else {
                (0, models.get(&id))
            };
            (
                theme,
                position.copied().unwrap_or(usize::MAX),
                row.id.clone(),
            )
        });
        rows
    }
}
