//! Kart sequence decisions shared by the renderer and projected solo drivers.
//! The latter never mount an actor in their authoritative physics world.
use serde_json::Value;

pub fn paths(root: &str) -> [[String; 2]; 7] {
    std::array::from_fn(|i| {
        let name = format!("f0{i}.1s");
        [format!("{root}/{name}"), format!("kart_/common/{name}")]
    })
}

/// Read only the end times used by the kart sequence clock. Single visibility
/// keys are constant and do not extend the timeline.
pub fn duration(graph: &openkart_resources::AssetGraph) -> Option<u32> {
    use openkart_resources::{asset_graph::ModelAnimationRef as Track, AssetField};
    let Track::Kart(sequence) = graph.model_animation(graph.root_id()?)? else {
        return None;
    };
    let mut end = 0;
    for (prs, visibility) in sequence.channels() {
        let Track::Prs(track) = graph.model_animation(prs)? else {
            return None;
        };
        for (id, times) in [track.position, track.rotation, track.scale]
            .into_iter()
            .zip(track.first_last.chunks_exact(2))
        {
            if id.is_some() {
                end = end.max(times[1]);
            }
        }
        let Track::Visibility(track) = graph.model_animation(visibility)? else {
            return None;
        };
        let AssetField::Keys(keys) = graph.typed_field(track.keys)? else {
            return None;
        };
        let rows = keys.fixed_records()?;
        if rows.len() > 1 {
            end = end.max(u32::from_le_bytes(rows.last()?.get(..4)?.try_into().ok()?));
        }
    }
    Some(end)
}

#[derive(Clone, Copy)]
pub(crate) struct Policy {
    pub p872: bool,
    pub custom: bool,
    pub auto: bool,
    pub threshold: f64,
    pub transform_time: u32,
}

impl Policy {
    pub(crate) fn request(
        self,
        slot: usize,
        dual: u32,
        boost: u32,
        speed: f64,
    ) -> Option<(usize, u32)> {
        let active = if self.custom {
            dual == 1 || (dual == 3 && boost == 10)
        } else if self.p872 {
            boost == 3 || boost == 4
        } else {
            self.auto && speed > self.threshold || boost > 2 && boost < 12
        };
        if !self.custom && !self.p872 {
            if dual == 1 || dual == 2 {
                if active && slot == 2 {
                    return Some((4, self.transform_time));
                }
            } else if boost != 10 && (slot == 4 || slot == 5) {
                return Some((6, 0));
            }
        }
        match (active, slot) {
            (true, 0 | 3) => Some((1, self.transform_time)),
            (false, 1 | 2) => Some((3, 0)),
            _ => None,
        }
    }
}

pub(crate) fn successor(slot: usize) -> Option<usize> {
    match slot {
        1 | 6 => Some(2),
        3 => Some(0),
        4 => Some(5),
        _ => None,
    }
}

#[derive(Clone)]
pub struct TransformClock {
    policy: Policy,
    clips: [Option<u32>; 7],
    slot: usize,
    entered: u32,
    duration: u32,
}

impl TransformClock {
    pub fn modern(visual: &Value, clips: [Option<u32>; 7]) -> Option<Self> {
        let number = |key: &str| openkart_resources::resource_number(&visual[key]).unwrap_or(0.);
        clips[1]?;
        clips[2]?;
        Some(Self {
            policy: Policy {
                p872: false,
                custom: visual["customTransformOnDual"] == true,
                auto: visual["isTransformAutoCharge"] == true,
                threshold: number("autoChargeLowSpeed"),
                transform_time: number("transformTime") as u32,
            },
            clips,
            slot: 0,
            entered: 0,
            duration: 0,
        })
    }

    pub(crate) fn step(&mut self, now: u32, dual: u32, boost: u32, speed: f64) -> usize {
        if let Some((slot, duration)) = self
            .policy
            .request(self.slot, dual, boost, speed)
            .filter(|(s, _)| self.clips[*s].is_some())
        {
            self.slot = slot;
            self.entered = now;
            self.duration = if duration == 0 {
                self.clips[slot].unwrap()
            } else {
                duration
            };
        }
        if now.saturating_sub(self.entered) >= self.duration {
            if let Some(next) = successor(self.slot).filter(|&s| self.clips[s].is_some()) {
                self.slot = next;
            }
        }
        self.slot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn projected_transforms_follow_speed_nitro_and_available_clips() {
        let body =
            json!({"autoChargeLowSpeed":160,"isTransformAutoCharge":true,"transformTime":700});
        let mut clips = [Some(150); 7];
        let mut clock = TransformClock::modern(&body, clips).unwrap();
        assert_eq!(clock.step(16, 0, 0, 160.), 0);
        assert_eq!(clock.step(32, 0, 0, 161.), 1);
        assert_eq!(clock.step(720, 0, 0, 161.), 1);
        assert_eq!(clock.step(736, 0, 0, 161.), 2);
        let mut retry = clock.clone();
        assert_eq!(clock.step(752, 1, 3, 140.), 4);
        assert_eq!(clock.step(1452, 1, 10, 140.), 5);
        assert_eq!(clock.step(1468, 0, 0, 165.), 6);
        assert_eq!(clock.step(1618, 0, 0, 165.), 2);
        assert_eq!(retry.step(752, 0, 2, 140.), 3);
        assert_eq!(retry.step(902, 0, 2, 140.), 0);
        assert_eq!(retry.step(918, 0, 3, 140.), 1);
        clips[2] = None;
        assert!(TransformClock::modern(&body, clips).is_none());
    }
}
