//! Starting grid and desktop views in the authored track frame.
use super::{f32_round, raycast_down_road, track_right_axis, vec3};
#[cfg(feature = "desktop")]
use super::{observer_spot, start_basis};
use serde_json::Value;
use std::cell::OnceCell;

pub(super) struct Grid<'a> {
    pub(super) forward: [f64; 3],
    pub(super) up: [f64; 3],
    pub(super) right: [f64; 3],
    #[cfg(feature = "desktop")]
    first_forward: [f64; 3],
    grid_origin: [f64; 3],
    classic_physics: bool,
    road_verts: &'a [f64],
    base: [f64; 3],
    base_ground: OnceCell<Option<[f64; 3]>>,
}

// The host applies the fallback and reports the first miss for each kind of ray.
pub(super) struct Projection {
    pub(super) hit: Option<[f64; 3]>,
    pub(super) fallback: [f64; 3],
    pub(super) grid_slot: Option<u8>,
}

impl<'a> Grid<'a> {
    pub(super) fn new(
        route: &Value,
        sections_json: &[Value],
        first_section: usize,
        classic_physics: bool,
        road_verts: &'a [f64],
    ) -> Result<Self, String> {
        let first = sections_json
            .get(first_section)
            .and_then(|section| section["frames"].as_array())
            .and_then(|frames| frames.first())
            .ok_or("route first section lacks an authored start frame")?;
        let route_start = if route["start"].is_object() {
            &route["start"]
        } else {
            first
        };
        // The result scene always uses frame zero. Only the classic grid uses
        // the earlier, authored start position instead of this 5 cm offset.
        let first_position = vec3(&first["position"]);
        let first_forward = vec3(&first["forward"]);
        let base = std::array::from_fn(|i| {
            f32_round(first_position[i] - f32_round(0.05 * first_forward[i]))
        });
        let grid_origin = if classic_physics {
            vec3(&route_start["position"])
        } else {
            base
        };
        let forward = vec3(&route_start["forward"]);
        let up = vec3(&route_start["up"]);
        let right = track_right_axis(forward, up);

        Ok(Self {
            forward,
            up,
            right,
            #[cfg(feature = "desktop")]
            first_forward,
            grid_origin,
            classic_physics,
            road_verts,
            base,
            base_ground: OnceCell::new(),
        })
    }

    fn ground(&self, [x, y, z]: [f64; 3]) -> Option<[f64; 3]> {
        raycast_down_road(self.road_verts, x, y + 10., z).map(|hit| [x, f32_round(hit), z])
    }

    // A normal grid and the podium use the same ray at slot zero.
    pub(super) fn snap_base(&self) -> Option<[f64; 3]> {
        *self.base_ground.get_or_init(|| self.ground(self.base))
    }

    pub(super) fn project(&self, start_slot: u8) -> Projection {
        let mut spawn_position = self.grid_origin;
        // Grid slots alternate to either side of slot zero at two-metre intervals.
        if start_slot != 0 {
            let column = f64::from(start_slot / 2);
            let offset = if start_slot.is_multiple_of(2) {
                column
            } else {
                -column - 1.
            } * 2.;
            for (axis, right) in spawn_position.iter_mut().zip(self.right) {
                *axis = f32_round(*axis + f32_round(right * offset));
            }
        }
        let (hit, grid_slot) = if start_slot == 0 && !self.classic_physics {
            (self.snap_base(), None)
        } else {
            (self.ground(spawn_position), Some(start_slot))
        };
        Projection {
            hit,
            fallback: spawn_position,
            grid_slot,
        }
    }

    #[cfg(feature = "desktop")]
    pub(super) fn podium_and_observer(
        &self,
        origin: [f64; 3],
        reverse: bool,
    ) -> (openkart_resources::affine_math::M, [[f64; 3]; 2]) {
        let start = start_basis(origin, self.first_forward, false);
        let podium = if reverse {
            start_basis(origin, self.first_forward, true)
        } else {
            start
        };
        (podium, observer_spot(start))
    }
}

#[cfg(feature = "desktop")]
pub(super) fn grid_lines(sections_json: &[Value], extra_count: usize) -> Vec<Vec<[f64; 3]>> {
    if extra_count == 1 {
        sections_json
            .iter()
            .map(|s| {
                s["frames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| vec3(&f["position"]))
                    .collect()
            })
            .collect()
    } else {
        Vec::new()
    }
}

#[test]
fn grid_preserves_slot_offsets_and_distinguishes_classic_from_base_rays() {
    use serde_json::json;
    let route = json!({"start": {"position": [3, 4, 2], "forward": [0, 0, 1], "up": [0, 1, 0]}});
    let sections = [json!({"frames": [{"position": [1.25, 2.5, 0], "forward": [0, 0, 1]}]})];
    let road = [-20., 1., -20., 0., 1., 20., 20., 1., -20., 0., 1., 0.];
    let grid = Grid::new(&route, &sections, 0, false, &road).unwrap();
    assert_eq!(grid.project(0).grid_slot, None);
    for (slot, x) in [(0, 1.25), (1, -0.75), (2, 3.25), (7, -6.75)] {
        let expected = [x, 1., f64::from(-0.05_f32)];
        assert_eq!(
            grid.project(slot).hit.unwrap().map(f64::to_bits),
            expected.map(f64::to_bits)
        );
    }
    let classic = Grid::new(&route, &sections, 0, true, &road).unwrap();
    assert_eq!(classic.project(0).grid_slot, Some(0));
    assert_eq!(classic.project(0).hit, Some([3., 1., 2.]));
    assert_eq!(classic.snap_base(), grid.snap_base());
}
