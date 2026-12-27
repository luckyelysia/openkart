use super::*;
use serde_json::json;

#[test]
fn model_topology_borrows_authored_words_without_materializing_a_node() {
    let mut bytes = Vec::new();
    bytes.extend(0x47aa_u16.to_le_bytes());
    bytes.extend(0x0e07033c_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes()); // Name and children.
    bytes.extend(0_u32.to_le_bytes());
    for value in [
        1_f32, 0., 0., 0., 1., 0., 0., 0., 1., -0., 1.25, 0., 1., 1., 1.,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 6 * 4 + 1 + 4 + 6 * 4 + 4]); // Bounds and scalar.
    bytes.push(1);
    bytes.extend([0; 12]); // Eleven slots and the XML reference.
    let graph = crate::parse_model(&bytes, "model").unwrap();
    let node = graph.model_node_view(1).unwrap();
    assert_eq!(node.class(), "Relement");
    assert!(node.enabled());
    assert_eq!(node.child_count(), 0);
    let transform = node.transform();
    assert_eq!(transform.translation[0].to_bits(), (-0_f64).to_bits());
    assert_eq!(transform.translation[1], 1.25);
    let StoredObject::Model(stored) = &graph.objects.entries[&1] else {
        panic!("parsed model")
    };
    assert!(stored.projection.get().is_none());
    let projected = &graph.object(1).unwrap()["transform"];
    assert_eq!(
        transform.translation.map(f64::to_bits),
        std::array::from_fn(|i| projected["translation"][i].as_f64().unwrap().to_bits())
    );
}

fn animation_scene(kind: u32, tangent: f32) -> AssetGraph {
    fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
        bytes.extend(0x47aa_u16.to_le_bytes());
        bytes.extend(stamp.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    fn base(bytes: &mut Vec<u8>, frequency: f32, stop: u32) {
        bytes.extend([0; 16]);
        bytes.extend(frequency.to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend(stop.to_le_bytes());
    }
    const NODE_POSE_BYTES: usize = 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1;

    let mut bytes = Vec::new();
    object(&mut bytes, 0x0cf20300, 1); // ReCamera.
    bytes.extend(0_u32.to_le_bytes()); // Name.
    bytes.extend(1_u32.to_le_bytes()); // Children.
    object(&mut bytes, 0x0e07033c, 2); // Relement.
    bytes.extend([0; 8 + NODE_POSE_BYTES]); // Name, children and pose.
    bytes.push(1); // PRS controller at slot 1.
    object(&mut bytes, 0x224b052a, 3);
    base(&mut bytes, 2., 100);
    bytes.extend([0; 3 + 6 * 4]); // Empty keys and first/last cache.
    bytes.extend([0; 10 + 1]); // Other slots and XML.

    bytes.extend([0; NODE_POSE_BYTES + 6]);
    bytes.push(1); // Material at slot 7.
    object(&mut bytes, 0x1a560492, 4);
    bytes.extend([0; 6 * 4 + 1]); // Material words.
    bytes.push(1); // Material float controller.
    object(&mut bytes, 0x2fff062b, 5);
    base(&mut bytes, 2., 1200);
    bytes.extend(0x27aa_u16.to_le_bytes());
    bytes.extend(40_u16.to_le_bytes());
    bytes.extend(kind.to_le_bytes());
    bytes.extend(4_u32.to_le_bytes());
    for (time, value, outgoing) in [
        (100_u32, 1.0_f32, 0.),
        (200, 1., 0.),
        (800, -0.0, tangent),
        (900, 0., 0.),
    ] {
        bytes.extend(time.to_le_bytes());
        bytes.extend(value.to_le_bytes());
        if kind == 0 || kind == 2 {
            bytes.extend(0_u32.to_le_bytes());
            bytes.extend(outgoing.to_le_bytes());
        }
        if kind == 2 {
            bytes.extend(0_u32.to_le_bytes());
        }
    }
    bytes.extend([0; 3 + 4 + 1]); // Remaining material controllers, slots and XML.
    bytes.extend([0; 5]); // Projection mode and FOV.
    bytes.push(1); // FOV also references the float controller.
    bytes.extend(0x47bb_u16.to_le_bytes());
    bytes.extend(5_u16.to_le_bytes());
    bytes.extend([0; 10]); // Near/far values and absent controllers.

    crate::parse_track(&bytes).unwrap()
}

#[test]
fn garage_part_duration_reads_native_controllers_without_a_projection() {
    use crate::track_summary::run as summarize;
    for (kind, tangent, expected) in [
        (0, 0., 400.0_f64),
        (0, 1., 450.),
        (1, 0., 400.),
        (2, 0., 50.),
        (3, 0., 400.),
    ] {
        let graph = animation_scene(kind, tangent);
        for selected in [None, Some(1)] {
            let output = summarize(&graph, "garagePartDuration", selected, false, false).unwrap();
            assert_eq!(output, json!(expected));
        }
        assert!(graph.objects.entries.values().all(|entry| match entry {
            StoredObject::Track(node) => node.projection.get().is_none(),
            StoredObject::TrackRecord(record) => record.projection.get().is_none(),
            _ => false,
        }));
        let AssetField::Keys(keys) = &graph.fields[&40] else {
            panic!("expected parsed scalar keys");
        };
        assert!(keys.json.get().is_none());
        let projected = part_animation_duration(&graph, graph.object(1).unwrap()).unwrap();
        assert_eq!(projected.to_bits(), expected.to_bits());
    }

    let base = Arc::new(animation_scene(0, 0.));
    let mut overlay = AssetGraph::derived(&base);
    overlay.object_mut(5).unwrap()["base"]["frequency"] = json!(4.);
    assert_eq!(
        summarize(&overlay, "garagePartDuration", None, false, false).unwrap(),
        json!(200.)
    );
    assert_eq!(
        summarize(&base, "garagePartDuration", None, false, false).unwrap(),
        json!(400.)
    );
    let mut broken = animation_scene(0, 0.);
    broken.fields.remove(&40);
    assert_eq!(
        summarize(&broken, "garagePartDuration", None, false, false).unwrap_err(),
        "Asset graph field reference is dangling"
    );
}

#[test]
fn material_identity_keeps_nested_occurrences_and_never_projects_native_rows() {
    fn projected_key(g: &AssetGraph, value: &Value, key: &mut String) -> Result<(), &'static str> {
        if value.get("$objectValue").is_some() || value.get("$fieldValue").is_some() {
            return projected_key(g, g.resolve(value)?, key);
        }
        if value.get("$object").is_some() || value.get("$field").is_some() {
            key.push_str("{occ:");
            projected_key(g, &value["encoding"], key)?;
            projected_key(g, &value["id"], key)?;
            projected_key(g, g.resolve(value)?, key)?;
            key.push('}');
            return Ok(());
        }
        if let Some(bits) = value["$float32"].as_u64() {
            let number = f32::from_bits(bits as u32) as f64;
            if number.is_finite() {
                key.push_str(ryu_js::Buffer::new().format(number));
            } else {
                key.push_str("null");
            }
            return Ok(());
        }
        match value {
            Value::Number(number) => {
                key.push_str(ryu_js::Buffer::new().format(number.as_f64().unwrap()))
            }
            Value::Array(rows) => {
                key.push('[');
                for row in rows {
                    projected_key(g, row, key)?;
                    key.push(',');
                }
                key.push(']');
            }
            Value::Object(fields) => {
                key.push('{');
                for (name, field) in fields.iter().filter(|(_, field)| !field.is_null()) {
                    key.push_str(&serde_json::to_string(name).unwrap());
                    key.push(':');
                    projected_key(g, field, key)?;
                    key.push(',');
                }
                key.push('}');
            }
            _ => key.push_str(&serde_json::to_string(value).unwrap()),
        }
        Ok(())
    }

    for tangent in [-0., f32::INFINITY, 0.75] {
        let native = animation_scene(0, tangent);
        let compatibility = animation_scene(0, tangent);
        for id in native.object_ids() {
            let mut key = MaterialKey::new(&native, true);
            key.object(id).unwrap();
            let mut original = String::from("true|");
            projected_key(
                &compatibility,
                compatibility.object(id).unwrap(),
                &mut original,
            )
            .unwrap();
            original.push('|');
            assert_eq!(key.finish(), original, "Object47 {id}");
        }
        assert!(native.objects.entries.values().all(|entry| match entry {
            StoredObject::Track(node) => node.projection.get().is_none(),
            StoredObject::TrackRecord(record) => record.projection.get().is_none(),
            _ => false,
        }));
        for field in native.fields.values() {
            if let AssetField::Keys(keys) = field {
                assert!(keys.json.get().is_none());
            }
        }
    }

    let mut graph = animation_scene(0, 0.);
    graph.fields.remove(&40);
    let mut broken = MaterialKey::new(&graph, false);
    assert_eq!(
        broken.object(1),
        Err("Asset graph field reference is dangling")
    );
    assert!(!graph.objects.track_node_projection_cached(1));
    assert!(!graph.objects.track_record_projection_cached(5));
}

#[test]
fn equipment_material_slot_borrows_native_nodes_and_respects_overlays() {
    use crate::track_summary::run as summarize;
    let graph = Arc::new(animation_scene(0, 0.));
    for selected in [None, Some(1)] {
        assert_eq!(
            summarize(&graph, "materialSlot", selected, false, false).unwrap(),
            true
        );
    }
    assert_eq!(
        summarize(&graph, "materialSlot", Some(2), false, false).unwrap(),
        false
    );
    assert!(graph.objects.entries.values().all(|entry| match entry {
        StoredObject::Track(node) => node.projection.get().is_none(),
        StoredObject::TrackRecord(record) => record.projection.get().is_none(),
        _ => false,
    }));

    let mut projected = AssetGraph::derived(&graph);
    projected.object_mut(4).unwrap()["kind"] = json!("texture");
    assert_eq!(
        summarize(&projected, "materialSlot", None, false, false).unwrap(),
        false
    );
    assert_eq!(
        summarize(&graph, "materialSlot", None, false, false).unwrap(),
        true
    );
    projected.object_mut(1).unwrap()["slots"][6] = json!({"$objectValue":3});
    assert_eq!(
        summarize(&projected, "materialSlot", None, false, false).unwrap(),
        false
    );
    projected.object_mut(1).unwrap()["slots"][6] = json!({"$fieldValue":600});
    assert_eq!(
        summarize(&projected, "materialSlot", None, false, false).unwrap_err(),
        "Asset graph field reference is dangling"
    );

    let mut broken = animation_scene(0, 0.);
    broken.objects.entries.remove(&4);
    assert_eq!(
        summarize(&broken, "materialSlot", None, false, false).unwrap_err(),
        "Asset graph object reference is dangling"
    );
}

#[test]
fn equipment_material_edit_keeps_the_shared_typed_property() {
    let mut canonical = animation_scene(0, 0.);
    let second_node = canonical.objects.entries[&1].clone();
    canonical.objects.entries.insert(9, second_node);
    let canonical = Arc::new(canonical);
    let mut edited = AssetGraph::derived(&canonical);
    let other = AssetGraph::derived(&canonical);
    assert!(edited.try_set_track_material_emissive(1, 0xff123456));
    assert!(edited.try_set_track_material_emissive(9, 0xff654321));
    assert!(!edited.try_set_track_material_emissive(2, 0));

    for graph in [canonical.as_ref(), &other, &edited] {
        let StoredObject::TrackRecord(record) = graph
            .objects
            .entries
            .get(&4)
            .unwrap_or(&canonical.objects.entries[&4])
        else {
            panic!("expected a typed material");
        };
        assert!(record.projection.get().is_none());
    }
    assert_eq!(edited.objects.len(), 1);
    assert!(edited
        .track_material_slot(edited.track_node(9).unwrap())
        .unwrap());
    let mut expected = canonical.object(4).unwrap().clone();
    assert_eq!(
        expected,
        json!({
            "kind":"material", "mode":0, "ambient":0, "diffuse":0, "specular":0,
            "power":0., "reserved":0, "emissive":0,
            "controllers":[{"$objectValue":5},null,null,null],
            "controllerOccurrences":[{"$object":5,"id":5,"encoding":"new"},null,null,null]
        })
    );
    expected["emissive"] = json!(0xff654321_u32);
    for node in [1, 9] {
        let slot = &edited.object(node).unwrap()["slots"][6];
        assert_eq!(slot, &json!({"$objectValue":4}));
        assert_eq!(edited.resolve(slot).unwrap(), &expected);
    }
    assert_eq!(other.object(4).unwrap()["emissive"], 0);
    assert_eq!(canonical.object(4).unwrap()["emissive"], 0);
}

#[test]
fn scene_settings_keep_authored_numbers_and_omit_unavailable_fields() {
    let mut graph = AssetGraph {
        root: json!({"root":{"trackObjects":[
            {"name":"unrelated"},
            {"name":"track\u{0000}","property":{"children":[
                {"name":"camera","attributes":[{"name":"far","value":" 250 "}]},
                {"name":"fog","attributes":[
                    {"name":"mode","value":"2"},
                    {"name":"r","value":"0.125"},
                    {"name":"g","value":"0.25"},
                    {"name":"b","value":"0.5"},
                    {"name":"start","value":"-0"},
                    {"name":"density","value":"Infinity"},
                ]}
            ]}}
        ]}}),
        objects: Default::default(),
        fields: BTreeMap::new(),
        base: None,
        road_records: Default::default(),
    };
    let settings = scene_settings(&graph).unwrap();
    assert_eq!(settings.camera_far, Some(250.));
    assert_eq!(
        settings.fog.as_ref().unwrap().start.unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
    assert_eq!(
        serde_json::to_value(settings).unwrap(),
        json!({
            "cameraFar":250.,"fog":{"mode":2.,"r":0.125,"g":0.25,"b":0.5,"start":-0.0}
        })
    );
    graph.root["root"]["trackObjects"][1]["property"]["children"][1]["attributes"][3]["value"] =
        json!("NaN");
    assert_eq!(
        serde_json::to_value(scene_settings(&graph).unwrap()).unwrap(),
        json!({"cameraFar":250.})
    );
}

#[test]
fn track_shading_only_reads_the_matching_direct_child() {
    let mut property = json!({"children":[
        {"name":"toon","attributes":[{"name":"textureLevel","value":"3"}]},
        {"name":"DummyPlane","attributes":[{"name":"texture","value":"shade"}]}
    ]});
    let settings = projected_scene_settings(&property);
    assert_eq!(settings.toon_texture_level, Some(3));
    assert_eq!(settings.dummy_plane_texture.as_deref(), Some("shade"));
    for (value, expected) in [
        ("0", Some(0)),
        ("63", Some(63)),
        ("64", Some(64)),
        ("-1", None),
        ("3.5", None),
        ("bad", None),
    ] {
        property["children"][0]["attributes"][0]["value"] = json!(value);
        assert_eq!(
            projected_scene_settings(&property).toon_texture_level,
            expected
        );
    }
    let settings = projected_scene_settings(&json!({"children":[
        {"name":"material","children":[{"name":"toon","attributes":[{"name":"textureLevel","value":"3"}]}]},
        {"name":"LightningEffect"}
    ]}));
    assert_eq!(settings.toon_texture_level, None);
    assert_eq!(settings.dummy_plane_texture, None);
}

#[test]
fn sparse_derived_graph_resolves_overrides_without_mutating_base() {
    let base = Arc::new(AssetGraph {
        root: json!({"root":{"$objectValue":1}}),
        objects: BTreeMap::from([(1, json!({"name":"base"}))]).into(),
        fields: BTreeMap::from([(2, json!({"tag":"f"}).into())]),
        base: None,
        road_records: Default::default(),
    });
    let mut derived = AssetGraph::derived(&base);
    derived.object_mut(1).unwrap()["name"] = json!("override");
    assert_eq!(derived.object(1).unwrap()["name"], "override");
    assert_eq!(base.object(1).unwrap()["name"], "base");
    assert_eq!(derived.field(2).unwrap()["tag"], "f");
    let serialized = serde_json::to_value(&derived).unwrap();
    assert_eq!(serialized["objects"]["1"]["name"], "override");
    assert_eq!(serialized["fields"]["2"]["tag"], "f");
}
