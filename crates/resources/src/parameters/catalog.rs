//! Compact resident kart-spec CSV catalog in Rust.
//! Avoids materializing 15,000+ rows (~40 MB JSON) when callers only query
//! individual (kartId, speedType) records.
use super::{bounded, is_unicode_space, parse_decimal_number, rounded, split_row, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

const MAX_CATALOGS: usize = 16;

struct CompactRow {
    source_index: u16,
    /// Finite number for present columns; NaN sentinel for empty cells.
    values: Vec<f64>,
}

pub(super) struct KartCatalog {
    fields: Vec<String>,
    sources: Vec<String>,
    rows: BTreeMap<(u64, u8), CompactRow>,
    order: Vec<(u64, u8)>,
}

impl KartCatalog {
    pub(super) fn parse(input: &Value) -> Result<Self> {
        let source = input["csv"]
            .as_str()
            .ok_or("invalid CSV source")?
            .strip_prefix('\u{feff}')
            .unwrap_or(input["csv"].as_str().unwrap())
            .trim_end_matches(|c: char| is_unicode_space(c));
        let mut lines = source
            .split('\n')
            .map(|s| s.strip_suffix('\r').unwrap_or(s));
        let columns = input["columns"].as_array().ok_or("missing CSV schema")?;
        if columns.len() < 3 {
            return Err("CSV column/order mismatch".into());
        }
        let header = split_row(lines.next().unwrap_or(""))?;
        if header.len() != columns.len()
            || header
                .iter()
                .zip(columns)
                .any(|(a, b)| Some(a.as_str()) != b.as_str())
        {
            return Err("CSV column/order mismatch".into());
        }
        let types = input["types"].as_array().ok_or("missing numeric schema")?;
        let fields: Vec<_> = header.into_iter().skip(3).collect();
        // Only numeric columns share the JSON values object, even for sparse rows.
        let mut positions = BTreeMap::new();
        for (i, field) in fields.iter().enumerate() {
            let column = i + 4;
            if let Some(first) = positions.insert(field, column) {
                return Err(format!(
                    "duplicate CSV numeric field at columns {first} and {column}"
                ));
            }
        }
        let field_types = (0..fields.len())
            .map(|i| types.get(i).and_then(Value::as_str))
            .collect::<Vec<_>>();

        let mut sources: Vec<String> = Vec::new();
        let mut source_ids: BTreeMap<String, u16> = BTreeMap::new();
        let mut rows: BTreeMap<(u64, u8), CompactRow> = BTreeMap::new();
        let mut order: Vec<(u64, u8)> = Vec::new();

        for row in lines {
            let cells = split_row(row)?;
            if cells.len() != columns.len() {
                return Err("CSV row column mismatch".into());
            }
            let id = parse_decimal_number(&cells[0])
                .filter(|n| bounded(*n, 1., 9_007_199_254_740_991.))
                .ok_or("invalid kart id")?;
            let speed = parse_decimal_number(&cells[1])
                .filter(|n| *n == 4. || *n == 7.)
                .ok_or("invalid CSV speed")?;
            let key = (id as u64, speed as u8);
            if rows.contains_key(&key) {
                return Err("duplicate CSV identity".into());
            }
            if cells[2].trim_matches(is_unicode_space).is_empty() {
                return Err("CSV source missing".into());
            }
            let source_index = if let Some(&idx) = source_ids.get(&cells[2]) {
                idx
            } else {
                let idx = u16::try_from(sources.len()).map_err(|_| "CSV source table overflow")?;
                sources.push(cells[2].clone());
                source_ids.insert(cells[2].clone(), idx);
                idx
            };
            let mut values = vec![f64::NAN; fields.len()];
            for i in 0..fields.len() {
                let t = cells[i + 3].trim_matches(|c: char| is_unicode_space(c));
                if t.is_empty() {
                    continue;
                }
                let mut n = parse_decimal_number(t)
                    .filter(|n| n.is_finite())
                    .ok_or("CSV number not finite")?;
                match field_types[i] {
                    Some("f32") => {
                        n = rounded(n);
                        if !n.is_finite() {
                            return Err("CSV f32 overflow".into());
                        }
                    }
                    Some("u8") if bounded(n, 0., 255.) => (),
                    Some("u16") if bounded(n, 0., 65535.) => (),
                    Some("i32") if bounded(n, -2147483648., 2147483647.) => (),
                    _ => return Err("CSV integer outside schema".into()),
                }
                values[i] = n;
            }
            rows.insert(
                key,
                CompactRow {
                    source_index,
                    values,
                },
            );
            order.push(key);
        }
        Ok(Self {
            fields,
            sources,
            rows,
            order,
        })
    }

    fn row_to_json(&self, row: &CompactRow) -> Value {
        let mut values = serde_json::Map::with_capacity(self.fields.len());
        for (field, &n) in self.fields.iter().zip(&row.values) {
            if !n.is_nan() {
                values.insert(field.clone(), n.into());
            }
        }
        json!({
            "source": self.sources[row.source_index as usize],
            "values": values,
        })
    }

    pub(super) fn to_json_records(&self) -> Value {
        let mut records = Vec::with_capacity(self.order.len());
        for &key in &self.order {
            if let Some(row) = self.rows.get(&key) {
                records.push(json!([
                    format!("{}:{}", key.0, key.1),
                    self.row_to_json(row)
                ]));
            }
        }
        json!(records)
    }

    pub(super) fn lookup_json(&self, key_str: &str) -> Result<Value> {
        let Some((id_str, speed_str)) = key_str.split_once(':') else {
            return Ok(Value::Null);
        };
        let Some(id) = id_str.parse::<u64>().ok() else {
            return Ok(Value::Null);
        };
        let Some(speed) = speed_str.parse::<u8>().ok() else {
            return Ok(Value::Null);
        };
        Ok(match self.rows.get(&(id, speed)) {
            Some(row) => self.row_to_json(row),
            None => Value::Null,
        })
    }
}

static CATALOGS: OnceLock<Mutex<BTreeMap<String, KartCatalog>>> = OnceLock::new();

fn store() -> &'static Mutex<BTreeMap<String, KartCatalog>> {
    CATALOGS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub(super) fn register(input: &Value) -> Result<Value> {
    let name = input["name"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .ok_or("invalid catalog name")?;
    let catalog = KartCatalog::parse(input)?;
    let count = catalog.rows.len();
    let mut map = store().lock().map_err(|_| "catalog lock poisoned")?;
    if !map.contains_key(name) && map.len() >= MAX_CATALOGS {
        return Err("parameter catalog budget exceeded".into());
    }
    map.insert(name.to_owned(), catalog);
    Ok(json!({ "count": count }))
}

pub(super) fn lookup_first(names: &[&str], key: &str) -> Result<Value> {
    let map = store().lock().map_err(|_| "catalog lock poisoned")?;
    let mut registered = false;
    for name in names {
        if let Some(catalog) = map.get(*name) {
            registered = true;
            let row = catalog.lookup_json(key)?;
            if !row.is_null() {
                return Ok(row);
            }
        }
    }
    if registered {
        Ok(Value::Null)
    } else {
        Err("no clean-room kart catalog is registered; register a pack catalog before static resolution".into())
    }
}

pub(super) fn lookup(input: &Value) -> Result<Value> {
    let name = input["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid catalog name")?;
    let key = input["key"].as_str().ok_or("invalid catalog key")?;
    {
        let map = store().lock().map_err(|_| "catalog lock poisoned")?;
        if let Some(catalog) = map.get(name) {
            return catalog.lookup_json(key);
        }
    }
    Err("unregistered parameter catalog".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameters::csv;

    fn duplicate_mass(name: &str, cells: &str) -> Value {
        json!({
            "name": name,
            "csv": format!("id,speedType,source,mass,mass\n1,4,replacement,{cells}\n"),
            "columns": ["id", "speedType", "source", "mass", "mass"],
            "types": ["f32", "f32"]
        })
    }

    #[test]
    fn full_csv_rejects_duplicate_numeric_fields_even_with_empty_cells() {
        for cells in ["100,120", "100,", ",120"] {
            let input = duplicate_mass("test-duplicate-mass", cells);
            assert_eq!(
                csv(&input).unwrap_err(),
                "duplicate CSV numeric field at columns 4 and 5"
            );
        }
    }

    #[test]
    fn duplicate_fields_cannot_replace_a_registered_catalog() {
        let original = "test-duplicate-mass-original";
        let fallback = "test-duplicate-mass-fallback";
        for (name, source, mass) in [(original, "first", 90), (fallback, "second", 95)] {
            register(&json!({
                "name": name,
                "csv": format!("id,speedType,source,mass\n1,4,{source},{mass}\n"),
                "columns": ["id", "speedType", "source", "mass"],
                "types": ["f32"]
            }))
            .unwrap();
        }
        for cells in ["100,120", "100,", ",120"] {
            assert_eq!(
                register(&duplicate_mass(original, cells)).unwrap_err(),
                "duplicate CSV numeric field at columns 4 and 5"
            );
            assert_eq!(
                lookup_first(&[original, fallback], "1:4").unwrap(),
                json!({"source": "first", "values": {"mass": 90.0}})
            );
            assert_eq!(
                lookup_first(&[fallback, original], "1:4").unwrap(),
                json!({"source": "second", "values": {"mass": 95.0}})
            );
        }
        let mut catalogs = store().lock().unwrap();
        catalogs.remove(original);
        catalogs.remove(fallback);
    }

    #[test]
    fn distinct_case_sensitive_fields_preserve_sparse_values_and_row_order() {
        let input = json!({
            "csv": "\u{feff}id,speedType,source,mass,Mass\r\n2,7,a,0.1,2\r\n1,4,b,,3\r\n",
            "columns": ["id", "speedType", "source", "mass", "Mass"],
            "types": ["f32", "u8"]
        });
        assert_eq!(
            csv(&input).unwrap(),
            json!([
                ["2:7", {"source": "a", "values": {"mass": f64::from(0.1_f32), "Mass": 2.0}}],
                ["1:4", {"source": "b", "values": {"Mass": 3.0}}]
            ])
        );
    }

    #[test]
    fn compact_catalog_matches_full_csv_and_serves_single_row_lookups() {
        let input = json!({
            "name": "test-unit-catalog",
            "csv": "id,speedType,source,mass,dragFactor,speedSlotCapacity\n1,4,srcA,100,0.75,2\n1,7,srcA,100,0.75,\n2,7,srcB,110,0.72,3\n",
            "columns": ["id", "speedType", "source", "mass", "dragFactor", "speedSlotCapacity"],
            "types": ["f32", "f32", "u8"]
        });
        let parsed = KartCatalog::parse(&input).unwrap();
        let records = parsed.to_json_records();
        assert_eq!(records.as_array().unwrap().len(), 3);
        assert_eq!(records[0][0], "1:4");
        assert_eq!(records[1][1]["values"].get("speedSlotCapacity"), None);
        assert_eq!(parsed.sources.len(), 2);

        let reg = register(&input).unwrap();
        assert_eq!(reg["count"], 3);
        let row = lookup(&json!({"name": "test-unit-catalog", "key": "2:7"})).unwrap();
        assert_eq!(row["source"], "srcB");
        assert_eq!(row["values"]["mass"], 110.);
        assert_eq!(row["values"]["speedSlotCapacity"], 3.);
        assert_eq!(
            lookup(&json!({"name": "test-unit-catalog", "key": "999:7"})).unwrap(),
            Value::Null
        );
    }
}
