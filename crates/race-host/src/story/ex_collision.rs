//! Ex opponents use the model bounds directly, without player footprint overrides.
use super::{document, required, rows, ActorSource, Client};
use crate::{discovery::PaintTable, AssetKind};
use openkart_resources::{parameters, parse_model};
use serde_json::{json, Value};
use std::collections::{hash_map::Entry, HashMap};

fn body(
    dynamics: &Value,
    param: Option<&Value>,
    [min, max]: [[f64; 3]; 2],
) -> Result<[f64; 3], String> {
    let empty = json!({"attributes":[]});
    let body = param.filter(|p| p["name"] == "BodyParam").unwrap_or(&empty);
    let result = parameters::apply(
        "remote",
        &json!({"dynamics":dynamics, "body":body, "bounds":{"min":min, "max":max}}),
    )?;
    let field = |key: &str| {
        result[key]
            .as_f64()
            .ok_or_else(|| format!("missing opponent {key}"))
    };
    Ok([field("mass")?, field("halfWidth")?, field("halfLength")?])
}

pub(super) fn bind(
    c: &mut Client<'_>,
    level: &Value,
    drivers: &mut [ActorSource],
) -> Result<(), String> {
    let dynamics = document(c, "kart_/level/level0.xml")?;
    let items = PaintTable::load(c);
    let mut shapes = HashMap::new();
    for (driver, row) in drivers.iter_mut().zip(rows(level, "AiKart")) {
        let id = required(row, "kartId")?
            .parse::<u32>()
            .map_err(|_| "invalid opponent kartId")?;
        let shape = match shapes.entry(id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let kart = items
                    .actor_name(AssetKind::Kart, id)
                    .ok_or_else(|| format!("missing opponent kart {id}"))?;
                let (path, bytes) = c.read_kart(kart)?;
                let root = path.rsplit_once('/').ok_or("invalid kart path")?.0;
                let params = c.kart_parameter_document(root)?;
                let graph = parse_model(&bytes, "model")?;
                let bounds = graph
                    .root_id()
                    .and_then(|id| graph.model_node_view(id))
                    .ok_or_else(|| format!("missing opponent model bounds for {kart}"))?
                    .bounds();
                entry.insert(body(&dynamics, params.as_ref().map(|(_, p)| p), bounds)?)
            }
        };
        [driver.mass, driver.half_width, driver.half_length] = *shape;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ex_body_uses_additive_mass_and_uncapped_bounds() -> Result<(), String> {
        let bounds = [[-1., -2., 0.], [1.5, 1., 1.]];
        let default = json!({"name":"Dynamics","attributes":[]});
        assert_eq!(body(&default, None, bounds)?, [100., 1.25, 1.5]);
        let base = json!({"name":"Dynamics","attributes":[{"name":"Mass","value":"82.5"}]});
        let extra = json!({"name":"BodyParam","attributes":[{"name":"Mass","value":"12"}]});
        assert_eq!(body(&base, Some(&extra), bounds)?, [94.5, 1.25, 1.5]);
        Ok(())
    }

    #[test]
    #[ignore = "requires the P3563 CN client pack"]
    fn story_p3563_ex_collision_follows_each_kart() -> Result<(), String> {
        use crate::{RacePack, Region};
        use std::path::Path;

        let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
        let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let mut checks = Default::default();
        for id in [
            "chapter_abyss:17:0",
            "chapter_NewChina2:8:0",
            "chapter2:3:0",
        ] {
            let mission = pack.load_story(id, &mut checks)?;
            let drivers = &mission.fleet.as_ref().unwrap().drivers;
            assert_eq!(drivers.len(), mission.actors.len());
            assert!(!drivers.is_empty());
            let c = pack.prepared.as_mut().unwrap();
            let items = PaintTable::load(c);
            for (driver, actor) in drivers.iter().zip(&mission.actors) {
                let actual = [driver.mass, driver.half_width, driver.half_length];
                if id == "chapter2:3:0" {
                    assert_eq!(actual, [100., 0.8, 1.]);
                    continue;
                }
                let kart = actor["equipment"]["kart"].as_u64().unwrap() as u32;
                let name = items.actor_name(AssetKind::Kart, kart).unwrap();
                let (_, bytes) = c.read_kart(name)?;
                let graph = parse_model(&bytes, "model")?;
                let [min, max] = graph
                    .model_node_view(graph.root_id().unwrap())
                    .unwrap()
                    .bounds();
                let half = |axis: usize| f64::from((max[axis] - min[axis]) as f32 * 0.5);
                assert_eq!(actual, [100., half(0), half(1)], "{id} {name}");
            }
        }
        Ok(())
    }
}
