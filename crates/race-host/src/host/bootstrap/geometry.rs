use super::{cross_f32, f32_round};
use serde_json::Value;

fn parse_f32_bits(text: &str) -> Result<f64, String> {
    let bits = u32::from_str_radix(text.trim(), 16)
        .map_err(|_| format!("invalid float bit word \"{text}\""))?;
    Ok(f64::from(f32::from_bits(bits)))
}

pub(super) fn parse_local_vertex(row: &Value) -> Result<[f64; 3], String> {
    let words = row
        .as_array()
        .filter(|words| words.len() == 3)
        .ok_or("event local vertex must contain three float bit words")?;
    Ok([
        parse_f32_bits(words[0].as_str().ok_or("event vertex bit word")?)?,
        parse_f32_bits(words[1].as_str().ok_or("event vertex bit word")?)?,
        parse_f32_bits(words[2].as_str().ok_or("event vertex bit word")?)?,
    ])
}

pub(super) fn dynamic_point(point: [f64; 3], m: &[f64]) -> [f64; 3] {
    let f = f32_round;
    let component = |i: usize| {
        f(f(f(f(m[i] * point[0]) + f(m[i + 4] * point[1])) + f(m[i + 8] * point[2])) + m[i + 12])
    };
    [component(0), component(2), f(-component(1))]
}

pub(super) fn dynamic_centroid(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    let f = f32_round;
    let third = f(0.3333300054);
    [
        f(f(f(a[0] + b[0]) + c[0]) * third),
        f(f(f(a[1] + b[1]) + c[1]) * third),
        f(f(f(a[2] + b[2]) + c[2]) * third),
    ]
}

pub(super) fn obstacle_triangle_normal(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Option<[f64; 3]> {
    let f = f32_round;
    let u = [f(b[0] - a[0]), f(b[1] - a[1]), f(b[2] - a[2])];
    let v = [f(c[0] - a[0]), f(c[1] - a[1]), f(c[2] - a[2])];
    let n = cross_f32(u, v);
    let len = f(f(f(f(n[0] * n[0]) + f(n[2] * n[2])) + f(n[1] * n[1])).sqrt());
    (len > 0.0).then(|| [f(n[0] / len), f(n[1] / len), f(n[2] / len)])
}

pub(super) fn event_triangle_normal(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Option<[f64; 3]> {
    let f = f32_round;
    let u = [f(b[0] - a[0]), f(b[1] - a[1]), f(b[2] - a[2])];
    let v = [f(c[0] - a[0]), f(c[1] - a[1]), f(c[2] - a[2])];
    let n = cross_f32(u, v);
    let norm = f(f(f(n[0] * n[0]) + f(n[1] * n[1])) + f(n[2] * n[2]));
    if norm.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let len = f(norm.sqrt());
    Some([f(n[0] / len), f(n[1] / len), f(n[2] / len)])
}

pub(super) fn obstacle_radius_from_bounds(bounds: &[f64]) -> f64 {
    let f = f32_round;
    if bounds.len() < 7 {
        return 0.0;
    }
    match bounds[0] as u32 {
        1 => {
            let min = [bounds[1], f(-bounds[6]), bounds[2]];
            let max = [bounds[4], f(-bounds[3]), bounds[5]];
            let mut half = [0.0; 3];
            for axis in 0..3 {
                half[axis] = f(max[axis] - f(f(min[axis] + max[axis]) * 0.5));
            }
            f(f(f(f(half[0] * half[0]) + f(half[1] * half[1])) + f(half[2] * half[2])).sqrt())
        }
        2 => 0.0,
        3 => f64::INFINITY,
        _ => 0.0,
    }
}

#[test]
fn event_normal_rejects_collinear_and_nan_vertices() {
    let a = [0.; 3];
    let b = [1., 0., 0.];
    assert_eq!(event_triangle_normal(a, b, [2., 0., 0.]), None);
    assert_eq!(event_triangle_normal(a, b, [0., f64::NAN, 0.]), None);
    assert_eq!(
        event_triangle_normal(a, b, [0., 1., 0.]),
        Some([0., 0., 1.])
    );
}
