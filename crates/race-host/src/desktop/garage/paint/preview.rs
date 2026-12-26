use super::*;
use crate::{
    discovery::PaintTable,
    host::{
        cosmetics,
        world::studio::{Display, Scene},
    },
    EquipmentSlot, RaceEquipmentSelection,
};
use openkart_resources::equipment::catalog::EquipmentCatalog;

impl Menu {
    pub fn set_preview(
        &mut self,
        rider: String,
        equipment: RaceEquipmentSelection,
        rider_color: Option<u32>,
    ) {
        self.pages[0].stage.rider = Some(stage::Rider {
            id: rider,
            equipment,
            color: rider_color,
        });
    }
}

#[derive(Default)]
pub(super) struct Preview {
    assets: Option<(Client<'static>, Vec<String>)>,
    last: Option<(String, stage::Rider, [u32; 2])>,
    #[cfg(test)]
    pub rendered: Parts,
    #[cfg(test)]
    pub rider_paint: Option<crate::ActorPaint>,
    pub image: Option<stage::Sprite>,
}

impl Preview {
    pub fn update(&mut self, gpu: &mut BevyRenderer, menu: &Menu) -> Result<(), String> {
        let stage = &menu.pages[0].stage;
        let kart = menu.selection().0;
        if self.assets.is_none() {
            // Menu already owns the validated kart and track choices. Only the
            // rider list and paint table are needed here, not localized names.
            let mut client = Client::open_race(stage.source.0.clone(), stage.source.1)?;
            let mut riders = client.available_ids(AssetKind::Character)?;
            riders.sort_by_cached_key(|id| id.to_ascii_lowercase());
            client.finish_discovery();
            self.assets = Some((client, riders));
        }
        let (client, riders) = self.assets.as_mut().unwrap();
        let default_rider;
        let rider = match &stage.rider {
            Some(rider) => rider,
            None => {
                default_rider = stage::Rider {
                    id: riders.first().ok_or("No riders")?.clone(),
                    equipment: Default::default(),
                    color: None,
                };
                &default_rider
            }
        };
        let size = gpu.surface_size();
        if self
            .last
            .as_ref()
            .is_some_and(|(k, r, s)| k == kart && r == rider && *s == size)
        {
            return Ok(());
        }
        self.last = None;
        self.image = None;
        if !riders.contains(&rider.id) {
            return Err("unknown asset".into());
        }
        let paints = PaintTable::load(client);
        let rider_paint = rider
            .color
            .map(|id| {
                paints
                    .by_color_id(id)
                    .ok_or_else(|| format!("rider color {id} is unavailable in this client pack"))
            })
            .transpose()?;
        let parts = parts(client, kart, &rider.id, &rider.equipment);
        let session = gpu.simulation_begin().map_err(|e| e.to_string())?;
        // Render once per selection. No view or simulation survives the handoff to racing.
        let result = with_fallback(parts, |[color, uniform_id, plate_id, decal_id]| {
            #[cfg(test)]
            {
                self.rider_paint = rider_paint;
                self.rendered = [color, uniform_id, plate_id, decal_id];
            }
            let paint = color
                .map(|id| paints.by_color_id(id.into()).ok_or("unknown color"))
                .transpose()?;
            Scene::garage_actor(
                gpu,
                session,
                client,
                Display {
                    kart: kart.into(),
                    character: rider.id.clone(),
                    color: color.map(u32::from),
                    uniform_id,
                    plate_id,
                    decal_id,
                },
                [
                    paint.or_else(|| paints.paint(AssetKind::Kart, kart)),
                    rider_paint
                        .or(paint)
                        .or_else(|| paints.paint(AssetKind::Character, &rider.id)),
                ],
            )
        })
        .and_then(|scene| {
            let image = scene
                .draw(gpu, 0., 0.55, 1., true, None, None)
                .and_then(|_| {
                    gpu.read_presented_rgba(scene.target)
                        .map_err(|e| e.to_string())
                });
            scene.dispose(gpu);
            image
        });
        // Drop per-model archive handles but keep the shared pack index and
        // item tables for the next selection. They live only with this preview.
        client.finish_discovery();
        gpu.simulation_end(session).map_err(|e| e.to_string())?;
        let ([w, h], pixels) = result?;
        self.last = Some((kart.to_owned(), rider.clone(), size));
        self.image = Some(stage::Sprite(w, h, pixels));
        Ok(())
    }
}

fn numeric_catalog(client: &mut Client<'_>) -> Result<Arc<EquipmentCatalog>, String> {
    Ok(Arc::new(EquipmentCatalog::from_shared(
        client
            .race_equipment_table(false)?
            .ok_or("pack has no ItemTable for equipment")?,
        client.race_equipment_table(true)?.unwrap_or_default(),
        Default::default(),
    )))
}

type Parts = [Option<u16>; 4];

fn parts(client: &mut Client<'_>, kart: &str, rider: &str, e: &RaceEquipmentSelection) -> Parts {
    use EquipmentSlot::*;
    let slots = [
        (Color, &e.color_id),
        (Uniform, &e.uniform_id),
        (Plate, &e.plate_id),
        (Decal, &e.decal_id),
    ];
    if slots.iter().all(|(_, s)| s.is_none()) {
        return [None; 4];
    }
    let grade = client
        .kart_animation_and_grade(kart)
        .ok()
        .and_then(|a| a.grade)
        .unwrap_or(0.);
    // Numeric selectors only need the authored rows. Keep title lookup
    // available for named equipment, including edits after a numeric load.
    let catalog = if slots
        .iter()
        .any(|(_, s)| matches!(s, Some(crate::EquipmentItem::Name(_))))
    {
        cosmetics::equipment_catalog(client).ok()
    } else {
        numeric_catalog(client).ok()
    };
    slots.map(|(slot, selector)| {
        let (grade, id) = if slot == Uniform {
            (0., rider)
        } else {
            (grade, kart)
        };
        Some(
            catalog
                .as_ref()?
                .select(slot, selector.as_ref()?, grade, id)
                .ok()?
                .id,
        )
    })
}

// A valid row may reference a missing texture or a costume for a different
// rider. Try the largest surviving subset first, never changing the profile.
fn with_fallback<T>(
    parts: Parts,
    mut load: impl FnMut(Parts) -> Result<T, String>,
) -> Result<T, String> {
    let mut masks: Vec<_> = (1u8..16)
        .filter(|mask| {
            parts
                .iter()
                .enumerate()
                .all(|(i, p)| mask & (1 << i) == 0 || p.is_some())
        })
        .collect();
    masks.sort_by_key(|m| std::cmp::Reverse(m.count_ones()));
    for mask in masks {
        if let Ok(scene) = load(std::array::from_fn(|i| {
            if mask & (1 << i) != 0 {
                parts[i]
            } else {
                None
            }
        })) {
            return Ok(scene);
        }
    }
    load([None; 4])
}

#[test]
fn missing_costume_and_plate_keep_color_and_decal() {
    let parts = [Some(1), Some(2), Some(3), Some(4)];
    let kept = with_fallback(parts, |p| {
        if p[1].is_some() || p[2].is_some() {
            Err("missing".into())
        } else {
            Ok(p)
        }
    })
    .unwrap();
    assert_eq!(kept, [Some(1), None, None, Some(4)]);
}
