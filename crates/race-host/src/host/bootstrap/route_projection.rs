//! Route distance and starting axes in the authored track frame.
use super::{f32_round, json_f64, vec3};
use serde_json::Value;

pub(super) fn cross_f32(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    [
        f(f(a[1] * b[2]) - f(a[2] * b[1])),
        f(f(a[2] * b[0]) - f(a[0] * b[2])),
        f(f(a[0] * b[1]) - f(a[1] * b[0])),
    ]
}

/// Computes the right axis matching `reset_and_coordinator::checkpoint_pose`.
pub(super) fn track_right_axis(forward: [f64; 3], up: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    let tf = [forward[0], f(-forward[2]), forward[1]];
    let tu = [up[0], f(-up[2]), up[1]];
    let c = cross_f32(tf, tu);
    [f(-c[0]), f(-c[2]), f(-f(-c[1]))]
}

fn route_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    [f(a[0] - b[0]), f(a[1] - b[1]), f(a[2] - b[2])]
}

fn route_len(v: [f64; 3]) -> f64 {
    let f = f32_round;
    let x = f(v[0] * v[0]);
    let z = f(v[2] * v[2]);
    let y = f(v[1] * v[1]);
    f(f(x + z) + y).sqrt()
}

fn route_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let f = f32_round;
    let x = f(a[0] * b[0]);
    let z = f(a[2] * b[2]);
    let y = f(a[1] * b[1]);
    f(f(x + z) + y)
}

fn route_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    f32_round(route_len(route_sub(b, a)))
}

fn route_normalize(v: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    let length = route_len(v);
    if length == 0.0 {
        [1.0, 1.0, -1.0]
    } else {
        [f(v[0] / length), f(v[1] / length), f(v[2] / length)]
    }
}

pub(super) fn project_section_distance(position: [f64; 3], section: &Value) -> f64 {
    let f = f32_round;
    let frames = section["frames"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if frames.is_empty() {
        return 0.0;
    }
    let frame_position = |frame: &Value| vec3(&frame["position"]);
    let frame_forward = |frame: &Value| vec3(&frame["forward"]);
    let mut end = 0usize;
    while end < frames.len()
        && route_dot(
            route_sub(position, frame_position(&frames[end])),
            frame_forward(&frames[end]),
        )
        .partial_cmp(&0.0)
            != Some(std::cmp::Ordering::Less)
    {
        end += 1;
    }
    if end == 0 {
        return 0.0;
    }
    let mut distance = 0.0;
    let mut index = 0usize;
    while index + 1 < end {
        distance = f(distance
            + f(route_distance(
                frame_position(&frames[index]),
                frame_position(&frames[index + 1]),
            )));
        index += 1;
    }
    let local = if end == frames.len() {
        route_dot(
            route_sub(position, frame_position(&frames[index])),
            frame_forward(&frames[index]),
        )
    } else {
        let edge = route_sub(frame_position(&frames[end]), frame_position(&frames[index]));
        if route_len(edge) > 0.10000000149011612 {
            let local = route_dot(
                route_sub(position, frame_position(&frames[index])),
                route_normalize(edge),
            );
            if local < 0.0 {
                0.0
            } else {
                local
            }
        } else {
            route_dot(
                route_sub(position, frame_position(&frames[index])),
                frame_forward(&frames[index]),
            )
        }
    };
    let distance = f(distance + f(local));
    let length = json_f64(&section["length"], 0.0);
    if distance > length {
        length
    } else {
        distance
    }
}

#[cfg(feature = "desktop")]
pub(super) fn start_basis(
    origin: [f64; 3],
    direction: [f64; 3],
    reverse: bool,
) -> openkart_resources::affine_math::M {
    let forward = if reverse {
        direction
    } else {
        direction.map(|x| -x)
    };
    let right = route_normalize(cross_f32(forward, [0., 1., 0.]));
    let up = route_normalize(cross_f32(right, forward));
    std::array::from_fn(|i| [right, forward, up, origin][i % 4][i / 4])
}

/// The fixed spectator view looks back at the grounded track start.
/// A reversed podium changes the result scene only.
#[cfg(feature = "desktop")]
pub(super) fn observer_spot(start: openkart_resources::affine_math::M) -> [[f64; 3]; 2] {
    let target = [start[3], start[7], start[11]];
    let eye = std::array::from_fn(|i| {
        let ahead = f32_round(target[i] - f32_round(25. * start[4 * i + 1]));
        f32_round(ahead + f32_round(10. * start[4 * i + 2]))
    });
    [eye, target]
}

#[cfg(test)]
mod tests {
    use super::{project_section_distance, route_dot, route_normalize};
    use serde_json::json;

    #[test]
    fn empty_section_and_position_before_first_frame_return_positive_zero() {
        let empty = json!({"frames": [], "length": 10});
        let section = json!({"frames": [
            {"position": [2, 0, 0], "forward": [1, 0, 0]}
        ], "length": 10});
        for data in [empty, section] {
            assert_eq!(project_section_distance([1., 0., 0.], &data).to_bits(), 0);
        }
    }

    #[test]
    fn signed_zero_and_nan_dot_products_advance_past_the_frame() {
        let section = json!({"frames": [
            {"position": [0, 0, 0], "forward": [1, 0, 0]},
            {"position": [0, 1, 0], "forward": [1, 0, 0]}
        ], "length": 10});
        for zero in [0., -0.] {
            assert_eq!(project_section_distance([zero; 3], &section), 1.);
        }
        assert!(project_section_distance([f64::NAN, 0., 0.], &section).is_nan());
    }

    #[test]
    fn adjacent_short_edges_switch_from_frame_forward_to_edge_direction() {
        // The rounded square makes the length of 0.1_f32 just exceed the cutoff.
        let below = f32::from_bits(0.1_f32.to_bits() - 1);
        for (edge, expected) in [(below, 0.04_f32), (0.1_f32, 0.03_f32)] {
            let section = json!({"frames": [
                {"position": [0, 0, 0], "forward": [0, 1, 0]},
                {"position": [edge, 0, 0], "forward": [1, 0, 0]}
            ], "length": 1});
            let distance = project_section_distance([0.03, 0.04, 0.], &section);
            assert_eq!(distance.to_bits(), f64::from(expected).to_bits());
        }
    }

    #[test]
    fn accumulated_edges_and_local_distance_round_at_each_step() {
        let section = json!({"frames": [
            {"position": [0, 0, 0], "forward": [1, 0, 0]},
            {"position": [1, 1, 0], "forward": [1, 0, 0]},
            {"position": [2, 1, 2], "forward": [1, 0, 0]}
        ], "length": 10});
        // Rounding sqrt(2) + sqrt(5) + 0.05 only once gives the next float.
        let distance = project_section_distance([2.05, 1., 2.], &section);
        let expected = f64::from(f32::from_bits(0x406c_d169));
        assert_eq!(distance.to_bits(), expected.to_bits());
    }

    #[test]
    fn last_frame_projection_is_capped_at_the_unrounded_section_length() {
        let length = 2.125000001_f64;
        let section = json!({"frames": [
            {"position": [0, 0, 0], "forward": [1, 0, 0]},
            {"position": [2, 0, 0], "forward": [1, 0, 0]}
        ], "length": length});
        let distance = project_section_distance([2.25, 0., 0.], &section);
        assert_eq!(distance.to_bits(), length.to_bits());
    }

    #[test]
    fn route_vectors_preserve_xzy_rounding_and_zero_fallback() {
        let dot = route_dot([16_777_216., -16_777_216., 1.], [1.; 3]);
        assert_eq!(dot.to_bits(), 0);
        assert_eq!(
            route_normalize([0.; 3]).map(f64::to_bits),
            [1., 1., -1.].map(f64::to_bits)
        );
    }
}
