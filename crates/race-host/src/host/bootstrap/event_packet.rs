//! Build the admitted event state and the driver packet without writing to the simulation.
use super::{
    f32_round,
    geometry::{dynamic_centroid, dynamic_point, event_triangle_normal, parse_local_vertex},
    json_f64, object_id_field, require_scene_node, vec3,
};
use serde_json::{json, Value};
use std::collections::HashMap;

pub(super) fn capacities(admitted_events: &[Value]) -> Vec<f64> {
    admitted_events
        .iter()
        .map(|event| {
            event["admission"]["triangleBindings"]
                .as_array()
                .map_or(0.0, |bindings| bindings.len() as f64)
        })
        .collect()
}

pub(super) struct EventPacket {
    pub(super) row: [f64; 5],
    pub(super) state: [f64; 262],
    pub(super) geometry: Vec<f64>,
    pub(super) binding_count: usize,
    pub(super) capability: Value,
}

// Request matrices in binding order so that validation and scene reads stay interleaved.
pub(super) fn build(
    index: usize,
    event: &Value,
    track_scene: u32,
    object_to_node: &HashMap<u16, u32>,
    mut matrix_for: impl FnMut(u32) -> Result<[f64; 16], String>,
) -> Result<EventPacket, String> {
    let admission = &event["admission"];
    if admission["status"] != "parsed" {
        return Err(format!(
            "track event {} was not admitted: {}",
            event["name"],
            admission["reason"].as_str().unwrap_or("blocked")
        ));
    }
    let render_root_obj = object_id_field(event, "renderRootObjectId", "track event")?;
    let root_node = require_scene_node(object_to_node, render_root_obj, "event root")?;
    let scale = admission["scalePercent"].as_f64();
    let gravity = admission["gravity"].as_f64();
    let row = [
        index as f64,
        f64::from(scale.is_some()),
        scale.unwrap_or(0.0),
        f64::from(gravity.is_some()),
        gravity.unwrap_or(0.0),
    ];
    let tri_bindings = admission["triangleBindings"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let binding_objects = event["bindingObjectIds"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if tri_bindings.len() != binding_objects.len() {
        return Err(format!(
            "track event {} binding object id count mismatch ({} vs {})",
            event["name"],
            binding_objects.len(),
            tri_bindings.len()
        ));
    }
    let mut bindings_json: Vec<Value> = Vec::with_capacity(tri_bindings.len());
    let mut event_geometry: Vec<f64> = Vec::with_capacity(tri_bindings.len() * 9);
    let mut center_sum = [0.0; 3];
    for (binding, obj_value) in tri_bindings.iter().zip(binding_objects.iter()) {
        let binding_obj = obj_value
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or("event binding missing authored object id")?;
        let node_id = require_scene_node(object_to_node, binding_obj, "event binding")?;
        let bits = binding["localVertexBits"]
            .as_array()
            .filter(|rows| rows.len() == 3)
            .ok_or("event binding missing local vertex bits")?;
        let local_a = parse_local_vertex(&bits[0])?;
        let local_b = parse_local_vertex(&bits[1])?;
        let local_c = parse_local_vertex(&bits[2])?;
        let matrix = matrix_for(node_id)?;
        let a = dynamic_point(local_a, &matrix);
        let b = dynamic_point(local_b, &matrix);
        let c = dynamic_point(local_c, &matrix);
        event_geometry.extend_from_slice(&a);
        event_geometry.extend_from_slice(&b);
        event_geometry.extend_from_slice(&c);
        let normal = event_triangle_normal(a, b, c).unwrap_or([0.0; 3]);
        let tri_center = dynamic_centroid(a, b, c);
        for axis in 0..3 {
            center_sum[axis] = f32_round(center_sum[axis] + tri_center[axis]);
        }
        bindings_json.push(json!({
            "node": node_id,
            "localA": [local_a[0], local_a[1], local_a[2]],
            "localB": [local_b[0], local_b[1], local_b[2]],
            "localC": [local_c[0], local_c[1], local_c[2]],
            "normal": [normal[0], normal[1], normal[2]],
            "motion": [0.0, 0.0, 0.0],
            "previousCenter": [tri_center[0], tri_center[1], tri_center[2]],
        }));
    }
    let event_center = if !bindings_json.is_empty() {
        let denom = f32_round(bindings_json.len() as f64);
        [
            f32_round(center_sum[0] / denom),
            f32_round(center_sum[1] / denom),
            f32_round(center_sum[2] / denom),
        ]
    } else {
        [0.0; 3]
    };
    let mut model_points: Vec<Value> = Vec::new();
    let mut bounds: Option<([f64; 3], [f64; 3])> = None;
    for mp in event["modelPoints"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        let mp_obj = object_id_field(mp, "nodeObjectId", "event model point")?;
        let mp_node = require_scene_node(object_to_node, mp_obj, "event model point")?;
        let pos = vec3(&mp["position"]);
        let matrix = matrix_for(mp_node)?;
        let world = dynamic_point(pos, &matrix);
        if let Some((low, high)) = &mut bounds {
            for axis in 0..3 {
                low[axis] = low[axis].min(world[axis]);
                high[axis] = high[axis].max(world[axis]);
            }
        } else {
            bounds = Some((world, world));
        }
        model_points.push(json!({
            "node": mp_node,
            "position": [pos[0], pos[1], pos[2]],
        }));
    }
    let event_radius = bounds.map_or(0.0, |(low, high)| {
        let diff = [
            f32_round(high[0] - low[0]),
            f32_round(high[1] - low[1]),
            f32_round(high[2] - low[2]),
        ];
        let len = f32_round(
            f32_round(diff[0] * diff[0])
                + f32_round(f32_round(diff[1] * diff[1]) + f32_round(diff[2] * diff[2])),
        );
        f32_round(f32_round(len.sqrt()) * f32_round(0.5))
    });

    let armed_initial = admission["armedInitial"].as_u64().unwrap_or(1) != 0;
    let rearm_anchor_initial = admission["rearmAnchorInitial"].as_u64();
    let mut event_state = [0.0; 262];
    event_state[0] = f64::from(armed_initial);
    event_state[1] = f64::from(rearm_anchor_initial.is_some());
    event_state[2] = rearm_anchor_initial.map_or(0.0, |v| v as f64);
    event_state[3] = 0.0; // unresolvedResidueSince present
    event_state[4] = 0.0; // unresolvedResidueSince
    event_state[5] = 0.0; // effectTimesMs.len()
    let effect = &admission["effect"];
    let has_effect = effect.is_object();
    let binding_count = bindings_json.len();
    let capability = json!({
        "event": index,
        "name": event["name"],
        "scene": track_scene,
        "root": root_node,
        "rearmAnchorInitial": rearm_anchor_initial.map(Value::from).unwrap_or(Value::Null),
        "lastUpdateMs": 0,
        "center": [event_center[0], event_center[1], event_center[2]],
        "radius": event_radius,
        "cachedPosition": Value::Null,
        "ready": !bindings_json.is_empty(),
        "active": false,
        "hasEffect": has_effect,
        "effectTickMs": if has_effect {
            json_f64(&effect["tickMs"], 0.0)
        } else {
            0.0
        },
        "scalePercent": scale,
        "gravity": gravity,
        "bindings": bindings_json,
        "modelPoints": model_points,
    });

    Ok(EventPacket {
        row,
        state: event_state,
        geometry: event_geometry,
        binding_count,
        capability,
    })
}

pub(super) struct DriverHeader {
    pub(super) obstacle_snapshot: Option<u32>,
    pub(super) raw_height: f64,
    pub(super) wheel_position: f64,
    pub(super) spring: f64,
    pub(super) pos_damp: f64,
    pub(super) neg_damp: f64,
    pub(super) dual_auto_arm: bool,
    pub(super) dual_auto: bool,
}

pub(super) fn driver_packet(
    header: DriverHeader,
    rail_rows: &[[f64; 5]],
    event_rows: &[[f64; 5]],
    map_item_rows: &[Vec<f64>],
) -> Vec<f64> {
    let event_row_count = event_rows.len();
    let mut packet = Vec::with_capacity(43 + (rail_rows.len() + event_row_count) * 5);
    let obstacle_packet_handle = header.obstacle_snapshot.map_or(-1.0, f64::from);
    // [0..4]: actor=0, obstacle=snapshot|-1, poseRevision=0, checkFramerate=0
    packet.extend_from_slice(&[0.0, obstacle_packet_handle, 0.0, 0.0]);
    // Outer driver packet (38 header words + rail_rows * 5)
    packet.extend_from_slice(&[
        0.0, // now
        0.0, // forward
        0.0, // reverse
        0.0, // steer
        0.0, // rawSteer
        0.0, // steeringInverted
        1.0, // scaleX
        1.0, // scaleY
        header.raw_height,
        header.wheel_position,
        header.spring,
        header.pos_damp,
        header.neg_damp,
        0.0, // boosterHeld
        f64::from(header.dual_auto_arm),
        f64::from(header.dual_auto),
        0.0, // teamGaugeQueueLen
        0.0, // teamGaugeQueueHead
        1.0,
        1.0,
        1.0, // visualScaleA
        0.0,
        0.0, // visualScaleTransitionAnchor
        1.0,
        1.0,
        1.0, // eventScalePrimary
        1.0,
        1.0,
        1.0, // eventScaleSecondary
        1.0,
        1.0,
        1.0, // eventScaleTarget
        1.0,
        1.0,
        1.0, // eventScaleStart
        0.0, // scaleResetPending
        rail_rows.len() as f64,
        event_row_count as f64,
    ]);
    for row in rail_rows.iter().chain(event_rows) {
        packet.extend_from_slice(row);
    }
    // Trailing map-item section: admitted view count followed by authored rows.
    packet.push(map_item_rows.len() as f64);
    for row in map_item_rows {
        packet.push(row.len() as f64);
        packet.extend_from_slice(row);
    }
    packet
}

#[test]
fn event_uses_binding_then_model_matrices_in_authored_order() {
    let event = json!({
        "renderRootObjectId": 1,
        "bindingObjectIds": [2],
        "admission": {
            "status": "parsed",
            "triangleBindings": [{"localVertexBits": [
                ["0","0","0"], ["3f800000","0","0"], ["0","3f800000","0"]
            ]}]
        },
        "modelPoints": [
            {"nodeObjectId": 3, "position": [0, 0, 0]},
            {"nodeObjectId": 4, "position": [0, 3, 4]}
        ]
    });
    let nodes = HashMap::from([(1, 11), (2, 12), (3, 13), (4, 14)]);
    let mut reads = Vec::new();
    let packet = build(0, &event, 7, &nodes, |node| {
        reads.push(node);
        Ok(std::array::from_fn(|i| f64::from(i % 5 == 0)))
    })
    .unwrap();
    assert_eq!(reads, [12, 13, 14]);
    assert_eq!(packet.binding_count, 1);
    let expected = [0., 0., -0., 1., 0., -0., 0., 0., -1.];
    assert_eq!(
        packet
            .geometry
            .into_iter()
            .map(f64::to_bits)
            .collect::<Vec<_>>(),
        expected.map(f64::to_bits)
    );
    assert_eq!(packet.capability["radius"], 2.5);
    let third = f64::from(0.3333300054_f32);
    assert_eq!(packet.capability["center"], json!([third, 0., -third]));
}

#[test]
fn driver_packet_keeps_header_bits_and_rail_event_map_order() {
    let event = json!({
        "renderRootObjectId": 3,
        "admission": {"status": "parsed", "gravity": -0.0, "rearmAnchorInitial": 17}
    });
    let built = build(4, &event, 1, &HashMap::from([(3, 2)]), |_| unreachable!()).unwrap();
    assert_eq!(&built.state[..3], &[1., 1., 17.]);
    assert_eq!(built.binding_count, 0);
    assert_eq!(built.capability["ready"], false);
    let packet = driver_packet(
        DriverHeader {
            obstacle_snapshot: Some(5),
            raw_height: 6.,
            wheel_position: 7.,
            spring: 8.,
            pos_damp: 9.,
            neg_damp: 10.,
            dual_auto_arm: false,
            dual_auto: true,
        },
        &[[11., 12., 13., 14., 15.]],
        &[built.row],
        &[vec![16., 17.], vec![18.]],
    );
    let expected = [
        0., 5., 0., 0., // actor and obstacle
        0., 0., 0., 0., 0., 0., 1., 1., 6., 7., 8., 9., 10., // control and suspension
        0., 0., 1., 0., 0., 1., 1., 1., 0., 0., // boost and visual scale
        1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 0., 1., 1., // scale and counts
        11., 12., 13., 14., 15., // rail
        4., 0., 0., 1., -0., // event
        2., 2., 16., 17., 1., 18., // map items
    ];
    assert_eq!(
        packet.into_iter().map(f64::to_bits).collect::<Vec<_>>(),
        expected.map(f64::to_bits)
    );
}
