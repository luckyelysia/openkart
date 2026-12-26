//! Route sampling and road projection for room, story and scripted items.
//! Convert course coordinates to native item coordinates at the same step
//! as the original projection to preserve rounding and placement order.
use super::{Item, MineLaunch, Point as V, Racer, TrapSite};
use openkart_simulation::app_runtime::{Kernel, Result};

fn f(v: f64) -> f64 {
    v as f32 as f64
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| f(a[i] + b[i]))
}
fn scale(a: V, s: f64) -> V {
    a.map(|v| f(v * s))
}
fn native(p: V) -> V {
    [p[0], -p[2], p[1]]
}

// Round the distance in item coordinates before comparing with the authored radius.
pub(super) fn in_item_radius(point: V, center: V, radius: f64) -> bool {
    let [x, y, z] = std::array::from_fn(|i| point[i] as f32 - center[i] as f32);
    (x * x + z * z + y * y).sqrt() <= radius as f32
}

// Project the kart and each lateral mine onto the road independently.
pub(crate) fn ground_item_point(
    p: V,
    mut road_ray: impl FnMut(V, V) -> Result<Option<V>>,
) -> Result<Option<V>> {
    road_ray([p[0], p[1] + 1., p[2]], [0., -100., 0.])
}
pub(crate) fn mine_placements(
    p: V,
    right: V,
    up: V,
    mut road_ray: impl FnMut(V, V) -> Result<Option<V>>,
) -> Result<[Option<V>; 3]> {
    let mut points = [None; 3];
    let Some(base) = ground_item_point(p, &mut road_ray)? else {
        return Ok(points);
    };
    for (point, offset) in points.iter_mut().zip([6., 0., -6.]) {
        let origin = std::array::from_fn(|i| base[i] + right[i] * offset + up[i] * 5.);
        *point = road_ray(origin, [0., -50., 0.])?.map(native);
    }
    Ok(points)
}
#[cfg(test)]
fn school_mine_placements(
    p: V,
    right: V,
    up: V,
    mut road_ray: impl FnMut(V, V) -> Result<Option<V>>,
) -> Result<[Option<V>; 3]> {
    let Some(base) = ground_item_point(p, &mut road_ray)? else {
        return Ok([None; 3]);
    };
    let left = road_ray(side_origin(base, right, up, 6., 5.), [0., -50., 0.])?.map(native);
    let right = road_ray(side_origin(base, right, up, -6., 5.), [0., -50., 0.])?.map(native);
    Ok([left, Some(native(base)), right])
}

fn side_origin(base: V, right: V, up: V, offset: f64, height: f64) -> V {
    std::array::from_fn(|i| f(base[i] + f(f(right[i] * offset) + f(up[i] * height))))
}

/// Room traps land on the road under the release pose. Side rays can
/// miss independently. Only a dry spread needs a center and launch arc.
pub fn room_mine_placements(
    p: V,
    right: V,
    up: V,
    water: bool,
    mut road_ray: impl FnMut(V, V) -> Result<Option<(V, V)>>,
) -> Result<Vec<TrapSite>> {
    let mut sites = Vec::with_capacity(if water { 2 } else { 3 });
    let down = [0., -100., 0.];
    let above = |p| add(p, [0., 1., 0.]);
    if water {
        for offset in [3., -3.] {
            if let Some((point, normal)) = road_ray(above(add(p, scale(right, offset))), down)? {
                sites.push(TrapSite {
                    fixed: None,
                    point: native(point),
                    normal: native(normal),
                    launch: None,
                });
            }
        }
        return Ok(sites);
    }
    let Some((base, _)) = road_ray(above(p), down)? else {
        return Ok(sites);
    };
    sites.push(TrapSite {
        fixed: None,
        point: native(base),
        normal: native(up),
        launch: Some(MineLaunch::Center(native(up))),
    });
    for offset in [6., -6.] {
        let origin = side_origin(base, right, up, offset, 5.);
        if let Some((point, normal)) = road_ray(origin, [0., -50., 0.])? {
            let control =
                |factor| native(side_origin(base, right, up, f(offset * f(factor)), f(3.8)));
            sites.push(TrapSite {
                fixed: None,
                point: native(point),
                normal: native(normal),
                launch: Some(MineLaunch::Side([native(base), control(0.3), control(0.7)])),
            });
        }
    }
    Ok(sites)
}

/// Position, tangent and normal in course coordinates.
pub fn route_frame<K: Kernel>(k: &mut K, actor: u32, ahead: f64) -> Result<[f64; 9]> {
    let frame = k
        .route(|r| r.sample_ahead(actor, ahead, 0))?
        .ok_or("Item lacks a route sample")?;
    if !frame[..3].iter().all(|v| v.is_finite()) {
        return Err("Invalid item route endpoint");
    }
    Ok(frame)
}
pub fn route_ahead<K: Kernel>(k: &mut K, actor: u32, ahead: f64) -> Result<V> {
    let point = route_frame(k, actor, ahead)?;
    Ok(native([point[0], point[1], point[2]]))
}
#[cfg(test)]
pub fn stage_route<K: Kernel>(kernel: &mut K, start: V, distance: f64) -> Result<V> {
    let point = kernel.route(|route| route.sample_from_start(start, distance))?;
    Ok(native([point[0], point[1], point[2]]))
}
#[test]
fn room_mines_drop_only_the_sites_that_miss_the_road() -> Result<()> {
    let origin = [0., 2., 4.];
    let right = [1., 0., 0.];
    let up = [0., 1., 0.];
    let mut rays = vec![];
    let mut road = |o: V, d: V| {
        rays.push((o, d));
        Ok((o[0] <= 0.).then_some(([o[0], 1., o[2]], [0., 0.8, 0.6])))
    };
    let dry = room_mine_placements(origin, right, up, false, &mut road)?;
    assert_eq!(dry.len(), 2);
    assert_eq!(dry[0].point, [0., -4., 1.]);
    assert_eq!(dry[0].normal, [0., 0., 1.]);
    assert_eq!(dry[1].point, [-6., -4., 1.]);
    assert_eq!(dry[1].normal, [0., -0.6, 0.8]);
    let wet = room_mine_placements(origin, right, up, true, &mut road)?;
    assert_eq!(wet.len(), 1);
    assert_eq!(wet[0].point, [-3., -4., 1.]);
    let down = [0., -100., 0.];
    let short = [0., -50., 0.];
    assert_eq!(
        rays,
        [
            ([0., 3., 4.], down),
            ([6., 6., 4.], short),
            ([-6., 6., 4.], short),
            ([3., 3., 4.], down),
            ([-3., 3., 4.], down)
        ]
    );
    let mut misses = 0;
    let none = room_mine_placements(origin, right, up, false, |_, _| {
        misses += 1;
        Ok(None)
    })?;
    assert!(none.is_empty());
    assert_eq!(misses, 1);
    Ok(())
}

#[test]
fn school_mines_reuse_the_center_projection_and_keep_partial_hits() -> Result<()> {
    let mut rays = Vec::new();
    let sites = school_mine_placements(
        [1., 2., 3.],
        [1., 0., 0.],
        [0., 1., 0.],
        |origin, direction| {
            rays.push((origin, direction));
            Ok((origin[0] >= 0.).then_some([origin[0], 0., origin[2]]))
        },
    )?;
    assert_eq!(
        rays,
        [
            ([1., 3., 3.], [0., -100., 0.]),
            ([7., 5., 3.], [0., -50., 0.]),
            ([-5., 5., 3.], [0., -50., 0.])
        ]
    );
    assert_eq!(sites, [Some([7., -3., 0.]), Some([1., -3., 0.]), None]);
    Ok(())
}

/// Room and story drops use the same ray. A miss consumes the item
/// without spawning a fallback trap behind the kart.
pub fn projected_traps<K: Kernel>(
    k: &mut K,
    actor: u32,
    car: &Racer,
    item: Item,
) -> Result<Vec<TrapSite>> {
    let [x, y, z] = car.pos;
    let Some(hit) = k.presentation_ray([x, y + 1., z], [0., -100., 0.])? else {
        return Ok(Vec::new());
    };
    let route = if item == Item::BigBanana {
        // The route query fills a zero-initialized forward vector.
        let frame = k
            .route(|r| r.sample_ahead(actor, 0., 0))?
            .unwrap_or([0.; 9]);
        Some(native([frame[3], frame[4], frame[5]]))
    } else {
        None
    };
    Ok(vec![TrapSite::banana(
        native(hit.point),
        native(hit.normal),
        &car.anchor,
        route,
    )])
}

/// One center post and two further along the tangent. Each post is
/// projected separately, so a missing shoulder need not remove the center.
pub(super) fn barrier_poses(
    frame: [f64; 9],
    spread: f64,
    mut project: impl FnMut(V) -> Result<Option<V>>,
) -> Result<Vec<[f64; 16]>> {
    use super::mine::{pose, unit_cross};
    let [x, y, z, a, b, c, ..] = frame;
    let center = native([x, y, z]);
    let tangent = native([a, b, c]);
    let up = [0., 0., 1.];
    let lateral = unit_cross(tangent, up);
    let right = lateral.map(|v| -v);
    let axes = [right, unit_cross(up, right), up];
    let len = tangent
        .iter()
        .map(|&v| (v as f32).powi(2))
        .sum::<f32>()
        .sqrt();
    let forward = if len > 0. {
        tangent.map(|v| f64::from(v as f32 / len))
    } else {
        [1.; 3]
    };
    let mut sites = Vec::with_capacity(3);
    for offset in [0., spread, -spread] {
        let point = if offset == 0. {
            center
        } else {
            add(center, add(scale(lateral, offset), scale(forward, spread)))
        };
        let [x, y, z] = point;
        if let Some(hit) = project([x, z, -y])? {
            sites.push(pose(axes, native(hit)));
        }
    }
    Ok(sites)
}

pub fn barrier_sites<K: Kernel>(
    k: &mut K,
    actor: u32,
    ahead: f64,
    spread: f64,
) -> Result<Vec<[f64; 16]>> {
    let frame = route_frame(k, actor, ahead)?;
    barrier_poses(frame, spread, |p| {
        ground_item_point(p, |o, d| Ok(k.presentation_ray(o, d)?.map(|h| h.point)))
    })
}

#[test]
fn barricades_project_each_post_and_follow_a_turn() -> Result<()> {
    let mut rays = vec![];
    let sites = barrier_poses([1., 3., 4., 2., 0., 0., 0., 1., 0.], 7., |p| {
        ground_item_point(p, |origin, direction| {
            assert_eq!(direction, [0., -100., 0.]);
            rays.push(origin);
            Ok((origin[2] > 0.).then_some([origin[0], 2., origin[2]]))
        })
    })?;
    assert_eq!(rays, [[1., 4., 4.], [8., 4., 11.], [8., 4., -3.]]);
    assert_eq!(sites.len(), 2);
    assert_eq!(sites[0][12..15], [1., -4., 2.]);
    assert_eq!(sites[1][12..15], [8., -11., 2.]);
    assert_eq!(sites[1][4..7], [-1., 0., 0.]);
    Ok(())
}
