//! Destination meshes use track Z-up coordinates. The treasure course has
//! eight visually identical rings and no target index in its LevelContent.
use rand::{rngs::SmallRng, Rng, SeedableRng};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Ring {
    center: [f64; 3],
}
impl Ring {
    fn contains(self, p: [f64; 3]) -> bool {
        let [x, y, z] = self.center;
        (p[0] - x).hypot(p[1] - y).hypot(p[2] - z) <= 13.
    }
}
#[derive(Default)]
pub(super) struct Zone {
    pub(super) p3563: bool,
    portal: Option<[f64; 3]>,
    projected: bool,
    rings: Vec<Ring>,
    target: usize,
    rng: Option<SmallRng>,
    anchor: u32,
    counting: bool,
}
#[derive(Default, Clone, Debug, serde::Serialize)]
pub struct Status {
    pub candidates: usize,
    pub wrong_ring: bool,
    pub held_ms: u32,
    #[serde(skip)]
    pub(super) counting: bool,
    #[serde(skip)]
    pub(super) cleared: bool,
}
impl Status {
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn action_elapsed(&self) -> Option<u32> {
        self.held_ms.checked_sub(1500).filter(|_| self.counting)
    }
}
// Numbering may have holes and is independent of placement order. Each
// successful lookup supersedes the preceding destination.
fn portal_target(
    graph: &openkart_resources::AssetGraph,
    rings: &[Ring],
) -> Result<(usize, [f64; 3]), String> {
    let course = graph.root_course().ok_or("missing destination course")?;
    let mut portals = BTreeMap::new();
    let mut count = 0;
    for id in course.placement_ids() {
        count += 1;
        let row = graph.object(id).ok_or("missing destination placement")?;
        if let Some(name) = row["name"]
            .as_str()
            .filter(|name| name.starts_with("portal"))
        {
            portals.entry(name).or_insert(row);
        }
    }
    let portal = (0..count)
        .rev()
        .find_map(|index| {
            portals
                .get(format!("portal{index}").as_str())
                .filter(|row| row["kind"] == "ToDummy")
        })
        .ok_or("missing destination portal")?;
    let [x, y, z]: [f64; 3] = serde_json::from_value(portal["transform"]["position"].clone())
        .map_err(|_| "invalid destination portal")?;
    let mut matches = rings
        .iter()
        .enumerate()
        .filter(|(_, ring)| ring.contains([x, z, -y]));
    match (matches.next(), matches.next()) {
        (Some((target, _)), None) => Ok((target, [x, z, -y])),
        _ => Err("destination portal does not identify one ring".into()),
    }
}

impl Zone {
    pub(super) fn new(p3563: bool) -> Self {
        Self {
            p3563,
            ..Default::default()
        }
    }
    pub fn bind(&mut self, graph: &openkart_resources::AssetGraph) -> Result<(), String> {
        let mut rings = BTreeMap::new();
        for n in graph
            .object_ids()
            .into_iter()
            .filter_map(|id| graph.track_node_view(id))
        {
            let name = n.name().split('@').next().unwrap_or_default();
            let Some(suffix) = name.strip_prefix("redzone") else {
                continue;
            };
            let key = match suffix {
                "" => 0,
                "001" | "002" | "003" | "004" | "005" | "006" | "007" | "008" => {
                    suffix.as_bytes()[2] - b'0'
                }
                _ => continue,
            };
            let t = n.transform();
            let [x, y, z] = t.translation;
            let center = [x, z, -y];
            if !center.iter().all(|x| x.is_finite()) || rings.insert(key, Ring { center }).is_some()
            {
                return Err("invalid destination ring".into());
            }
        }
        if !(rings.keys().copied().eq([0]) || rings.keys().copied().eq(1..=8)) {
            return Err("missing or incomplete destination rings".into());
        }
        self.rings = rings.into_values().collect();
        if self.p3563 {
            let (target, point) = portal_target(graph, &self.rings)?;
            self.target = target;
            self.portal = Some(point);
        }
        self.reset();
        Ok(())
    }
    pub(super) fn set_seed(&mut self, seed: u64) {
        self.rng = Some(SmallRng::seed_from_u64(seed));
    }
    pub fn reset(&mut self) {
        self.projected = false;
        self.anchor = 0;
        self.counting = false;
        if self.p3563 {
            return;
        }
        // Packs without authored target selection retain the seeded fallback.
        self.target = if self.rings.len() > 1 {
            let range = 0..self.rings.len();
            match &mut self.rng {
                Some(rng) => rng.random_range(range),
                None => rand::random_range(range),
            }
        } else {
            0
        };
    }
    // A course marker identifies the destination. The mesh only identifies
    // which ring it belongs to. Use the loaded road once per attempt.
    pub(super) fn project<E: super::RaceEngine>(
        &mut self,
        session: &mut super::NativeSession<E>,
    ) -> Result<(), String> {
        let Some([x, y, z]) = self.portal else {
            return Ok(());
        };
        if self.projected {
            return Ok(());
        }
        let top = f64::from(y as f32 + 2.);
        let ray = [x, top, z, 0., -4., 0., 1.];
        let track = session
            .story_track
            .as_ref()
            .ok_or("Missing destination track")?;
        // Moving road geometry is queried before the static road.
        for &handle in &track.moving_roads {
            session
                .engine
                .simulation_write(session.session, 5, 2, handle, 0, &ray[..6])
                .map_err(|e| e.to_string())?;
            let op = crate::host::engine::sim_op("dynamic_ray")?;
            let result = session
                .engine
                .simulation_batch(session.session, &[op], &[f64::from(handle), 1., 1.])
                .map_err(|e| e.to_string())?;
            match result.as_slice() {
                [-1.] => continue,
                [triangle] if *triangle >= 0. => {}
                _ => return Err("Invalid moving destination road query".into()),
            }
            let hit = session
                .engine
                .simulation_read(session.session, 5, 2, handle, 6, 1)
                .map_err(|e| e.to_string())?;
            let [fraction] = hit[..] else {
                return Err("Missing moving road contact".into());
            };
            self.rings[self.target].center = [x, f64::from(top as f32 - 4. * fraction as f32), z];
            self.projected = true;
            return Ok(());
        }
        session
            .engine
            .simulation_write(session.session, 0, 2, 0, 0, &ray)
            .map_err(|e| e.to_string())?;
        crate::host::engine::call_sim(&mut session.engine, session.session, "rays", &[1.])?;
        let hit = session
            .engine
            .simulation_read(session.session, 0, 3, 0, 0, 2)
            .map_err(|e| e.to_string())?;
        let [triangle, fraction] = hit[..] else {
            return Err("Invalid destination road query".into());
        };
        let height = if triangle < 0. {
            y
        } else {
            f64::from(top as f32 - 4. * fraction as f32)
        };
        self.rings[self.target].center = [x, height, z];
        self.projected = true;
        Ok(())
    }
    pub fn update(&mut self, p: [f64; 3], ms: f64) -> Status {
        let target = self.rings[self.target];
        let inside = if self.p3563 {
            // Accumulate in track order (runtime X, -Z, Y). Rounding at the
            // radius can otherwise reset a continuous hold for one frame.
            let [x, y, z] = std::array::from_fn(|i| p[i] as f32 - target.center[i] as f32);
            ((x * x + z * z) + y * y).sqrt() <= 13.
        } else {
            target.contains(p)
        };
        let mut s = Status {
            candidates: self.rings.len(),
            ..Default::default()
        };
        if inside {
            s.held_ms = (ms as u32).saturating_sub(self.anchor);
            if self.counting {
                s.cleared = s.held_ms > 4500;
            } else if s.held_ms > 1000 {
                self.counting = true;
            }
            s.counting = self.counting;
        } else {
            // P3563 measures from the last outside sample, not first entry.
            self.anchor = ms as u32;
            self.counting = false;
            s.wrong_ring = self
                .rings
                .iter()
                .enumerate()
                .any(|(i, r)| i != self.target && r.contains(p));
        }
        s
    }
}
#[test]
fn only_one_ring_counts_and_time_must_be_continuous() {
    for target in 0..8 {
        let mut z = Zone {
            rings: (0..8)
                .map(|i| Ring {
                    center: [30. * i as f64, 0., 0.],
                })
                .collect(),
            target,
            ..Default::default()
        };
        let p = z.rings[target].center;
        for i in 0..8 {
            let q = z.rings[i].center;
            assert_eq!(z.update(q, 0.).wrong_ring, i != target);
        }
        let edge = [p[0], 5., 12.];
        let outside = [p[0], 5.01, 12.];
        z.update(outside, 100.);
        assert!(!z.update(edge, 1100.).counting);
        assert!(z.update(edge, 1101.).counting);
        assert_eq!(z.update(edge, 1599.).action_elapsed(), None);
        assert_eq!(z.update(edge, 1600.).action_elapsed(), Some(0));
        assert!(!z.update(edge, 4600.).cleared);
        assert!(z.update(edge, 4601.).cleared);
        assert_eq!(z.update(outside, 4700.).action_elapsed(), None);
        z.update(outside, 4900.);
        assert_eq!(z.update(p, 5000.).held_ms, 100);
        assert!(!z.update(p, 5900.).counting);
        assert!(z.update(p, 5901.).counting);
        z.reset();
        assert!(!z.counting);
    }
}

#[cfg(test)]
impl Zone {
    pub(super) fn test_centers(&self) -> ([f64; 3], Option<[f64; 3]>) {
        (
            self.rings[self.target].center,
            self.rings
                .iter()
                .enumerate()
                .find(|(i, _)| *i != self.target)
                .map(|(_, r)| r.center),
        )
    }
}

#[test]
fn seeded_resets_replay_valid_targets() {
    for count in [1, 8] {
        let mut zone = Zone {
            rings: vec![Ring { center: [0.; 3] }; count],
            ..Default::default()
        };
        let mut sequence = |seed| {
            zone.set_seed(seed);
            std::array::from_fn::<_, 128, _>(|_| {
                zone.reset();
                assert!(zone.target < count);
                zone.target
            })
        };
        let first = sequence(42);
        assert_eq!(first, sequence(42));
        if count == 8 {
            assert_ne!(first, sequence(43));
            assert!((0..8).all(|i| first.contains(&i)));
        } else {
            assert_eq!(first, [0; 128]);
        }
    }
}
