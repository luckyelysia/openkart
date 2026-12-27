use super::*;

#[cfg(test)]
mod cold_scene_exclusion_tests {
    use super::*;
    use std::sync::Arc;

    fn node(name: &str, children: &[u16]) -> Value {
        json!({"kind":"node","className":"Relement","name":name,"serializedBoundsOverride":0,
            "children":children.iter().map(|id|json!({"$object":id})).collect::<Vec<_>>(),
            "slots":vec![Value::Null;11],"position":[0.,0.,0.],"scale":[1.,1.,1.],
            "transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]})
    }
    fn graph() -> Arc<AssetGraph> {
        let mut root = node("root", &[2, 4]);
        root["slots"][7] = json!({"kind":"texture","name":"parent-texture"});
        let mut excluded = node("duplicate", &[3]);
        excluded["slots"][7] = json!({"kind":"texture","name":"excluded-texture"});
        Arc::new(AssetGraph {
            root: json!({"root":{"$object":1}}),
            base: None,
            road_records: Default::default(),
            fields: Default::default(),
            objects: BTreeMap::from([
                (1, root),
                (2, excluded),
                (3, node("mesh", &[])),
                (4, node("duplicate", &[5])),
                (5, node("mesh", &[])),
                (10, json!({"kind":"texture"})),
            ])
            .into(),
        })
    }
    fn options() -> Value {
        json!({"roots":[1],"serialized":[],"poses":[],"invisible":[],"matrixOnly":[],
            "alpha":[],"z":[],"textureIdentity":[],"trackObjectPoses":[],"excludedSubtrees":[2]})
    }

    #[test]
    fn authored_course_black_plane_matches_compatibility_buffers_bitwise() {
        fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes()); // Empty name.
        }
        let mut bytes = Vec::new();
        object(&mut bytes, 0x28f90598, 1); // TrackContainer.
        object(&mut bytes, 0x0e07033c, 2); // Relement.
        bytes.extend(0_u32.to_le_bytes()); // No children.
        for value in [
            1_f32, 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1., 1.,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 6 * 4 + 1 + 4 + 6 * 4 + 4]); // Bounds and scalar.
        bytes.push(1); // Enabled.
        bytes.extend([0; 12]); // Slots and XML.
        bytes.extend(1_u32.to_le_bytes());
        object(&mut bytes, 0x1cf80490, 3); // ToBlackPlane.
        bytes.push(0); // No placement XML.
        for value in [
            -0_f32, 0., 0., 2., 0., 0., 2., 0., 2., 0., 0., 2., 0., 1., 0.,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([1, 0, 1, 1]);

        let graph = openkart_resources::parse_track(&bytes).unwrap();
        let mut compatibility = graph.clone();
        compatibility.object_mut(1).unwrap();
        let native = compile(&graph, &[]).unwrap();
        let projected = compile(&compatibility, &[]).unwrap();
        assert_eq!(native.counts, projected.counts);
        assert_eq!(native.counts[4], 1);
        let buffer = |scene: &Compiled<'_>| {
            scene
                .buffers
                .iter()
                .find(|(id, _)| *id == 15)
                .unwrap()
                .1
                .iter()
                .map(|value| value.to_bits())
                .collect::<Vec<_>>()
        };
        let words = buffer(&native);
        assert_eq!(words, buffer(&projected));
        assert_eq!(words[0], (-0_f64).to_bits());
    }
    #[test]
    fn cold_exclusion_prunes_the_selected_identity_and_descendants_preserving_parent_inheritance() {
        let source = graph();
        let derived = variant(&source, &options()).unwrap();
        let mut nodes = vec![];
        visit(
            &derived,
            derived.object(1).unwrap(),
            -1,
            &Properties::default(),
            &mut nodes,
            &mut BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            nodes
                .iter()
                .map(|node| node.source.name())
                .collect::<Vec<_>>(),
            ["root", "duplicate", "mesh"]
        );
        assert_eq!(nodes[0].children, [1]);
        assert_eq!(nodes[1].children, [2]);
        assert_eq!(
            nodes[2]
                .state
                .texture_binding(&derived, 2, false)
                .unwrap()
                .name,
            "parent-texture"
        );
        assert!(derived.object(2).unwrap()["nativeExcludedSubtree"] == true);
        assert!(derived.object(3).unwrap()["nativeExcludedSubtree"] == true);
        assert!(
            derived.object(4).unwrap()["nativeExcludedSubtree"].is_null(),
            "Same names do not share admission"
        );
        assert!(
            source.object(2).unwrap()["nativeExcludedSubtree"].is_null(),
            "Canonical source stays immutable"
        );
    }
    #[test]
    fn collection_mask_keeps_descendants_and_dynamic_visibility_keeps_admitted_topology() {
        let source = graph();
        let mut config = options();
        config["excludedSubtrees"] = json!([]);
        config["invisible"] = json!([2]);
        let mut derived = variant(&source, &config).unwrap();
        derived.object_mut(2).unwrap()["nodeEnabled"] = json!(0);
        let mut nodes = vec![];
        visit(
            &derived,
            derived.object(1).unwrap(),
            -1,
            &Properties::default(),
            &mut nodes,
            &mut BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(nodes.len(), 5);
        assert_eq!(
            nodes[2]
                .state
                .texture_binding(&derived, 2, false)
                .unwrap()
                .name,
            "excluded-texture"
        );
        assert!(derived.object(2).unwrap()["nativeSkipCollection"] == true);
        assert!(
            derived.object(3).unwrap()["nativeSkipCollection"].is_null(),
            "Collection mask is node-local"
        );
    }
    #[test]
    fn excluded_roots_and_descendant_roots_cannot_be_readmitted_and_invalid_identities_fail() {
        let source = graph();
        let derived = variant(&source, &options()).unwrap();
        for id in [2, 3] {
            assert!(visit(
                &derived,
                derived.object(id).unwrap(),
                -1,
                &Properties::default(),
                &mut vec![],
                &mut BTreeSet::new()
            )
            .is_err());
        }
        for excluded in [json!([999]), json!([10]), json!("bad")] {
            let mut config = options();
            config["excludedSubtrees"] = excluded;
            assert!(variant(&source, &config).is_err());
        }
    }
}

#[cfg(test)]
mod pose_writer_tests {
    use crate::scene::authored_local;
    use serde_json::json;

    #[test]
    fn parsed_variant_borrows_pose_and_preserves_untouched_records() {
        use std::sync::Arc;
        fn object(bytes: &mut Vec<u8>, stamp: u32, id: u16) {
            bytes.extend(0x47aa_u16.to_le_bytes());
            bytes.extend(stamp.to_le_bytes());
            bytes.extend(id.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes()); // Name length.
        }
        fn node(bytes: &mut Vec<u8>, stamp: u32, id: u16, children: u32) {
            object(bytes, stamp, id);
            bytes.extend(children.to_le_bytes());
        }
        fn core(bytes: &mut Vec<u8>) {
            bytes.extend([0; 15 * 4 + 6 * 4 + 1 + 4 + 6 * 4 + 4 + 1 + 12]);
        }
        let mut bytes = Vec::new();
        object(&mut bytes, 0x28f90598, 1);
        node(&mut bytes, 0x0e07033c, 2, 2);
        node(&mut bytes, 0x189f0442, 3, 1);
        node(&mut bytes, 0x10d40382, 4, 0);
        core(&mut bytes);
        bytes.extend(7_f32.to_le_bytes()); // Triangle sort depth.
        bytes.extend(0x27aa_u16.to_le_bytes());
        bytes.extend(40_u16.to_le_bytes());
        bytes.extend([0; 10]); // Empty vertex data.
        core(&mut bytes);
        bytes.extend(0_u32.to_le_bytes()); // Billboard orientation.
        node(&mut bytes, 0x0e07033c, 5, 0);
        core(&mut bytes);
        core(&mut bytes);
        bytes.extend(1_u32.to_le_bytes());
        object(&mut bytes, 0x2e6105e0, 6);
        bytes.push(0);
        for word in [
            1_f32.to_bits(),
            0,
            0,
            0,
            1_f32.to_bits(),
            0,
            0,
            0,
            1_f32.to_bits(),
            0x8000_0000,
            0x7fc0_1234,
            0,
            1_f32.to_bits(),
            1_f32.to_bits(),
            1_f32.to_bits(),
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(0x47bb_u16.to_le_bytes());
        bytes.extend(4_u16.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());

        let native = Arc::new(openkart_resources::parse_track(&bytes).unwrap());
        let mut projected = openkart_resources::parse_track(&bytes).unwrap();
        for id in projected.object_ids() {
            projected.object_mut(id).unwrap();
        }
        let mut options = track_options();
        options["roots"] = json!([2]);
        options["auraDepth"] = json!(true);
        options["matrixOnly"] = json!([3]);
        options["trackObjectPoses"] = json!([[4, 6]]);
        let patched = super::variant(&native, &options).unwrap();
        let equivalent = super::variant(&Arc::new(projected), &options).unwrap();
        for id in [3, 4] {
            assert_eq!(patched.edited_object(id), equivalent.edited_object(id));
        }
        let node = patched.edited_object(4).unwrap();
        assert_eq!(node["sortDepthBias"], -1000);
        assert_eq!(
            node["nativePose"]["position"][0]
                .as_f64()
                .unwrap()
                .to_bits(),
            (-0_f64).to_bits()
        );
        assert_eq!(
            node["nativePose"]["position"][1]["$float32"],
            0x7fc0_1234_u32
        );
        assert_eq!(
            native
                .cached_object_projections()
                .keys()
                .copied()
                .collect::<Vec<_>>(),
            [3, 4]
        );
    }
    #[test]
    fn authored_ieee_scale_is_preserved_while_override_vectors_remain_finite() {
        let n = json!({"position":[1.,2.,3.],"scale":[1.,1.,{"$float32":4290772992u32}],"transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]});
        let local = authored_local(&n).unwrap();
        assert!(local[10].is_nan());
        assert_eq!(&local[12..15], &[1., 2., 3.]);
        assert!(crate::scene::vec3(&n["scale"]).is_err());
        assert!(crate::scene::resource_vec3(&json!([1., 2., null])).is_err());
    }
    fn track_graph() -> std::sync::Arc<openkart_resources::asset_graph::AssetGraph> {
        std::sync::Arc::new(openkart_resources::asset_graph::AssetGraph {
            root: json!({"root":{"$object":1}}),
            base: None,
            road_records: Default::default(),
            fields: Default::default(),
            objects: std::collections::BTreeMap::from([
                (
                    1,
                    json!({"kind":"node","position":[0.,0.,0.],"scale":[1.,1.,1.],"transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]}),
                ),
                (
                    2,
                    json!({"kind":"ToMovableObject","object":{"$object":1},"transform":{"position":[{"$float32":2143289344u32},2.,3.],"scale":[1.,1.,1.],"basis":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]}}),
                ),
                (3, json!({"kind":"node"})),
            ]).into(),
        })
    }
    fn track_options() -> serde_json::Value {
        json!({"roots":[1],"poses":[],"alpha":[],"z":[],"serialized":[],"textureIdentity":[],"invisible":[],"matrixOnly":[],"trackObjectPoses":[[1,2]]})
    }
    #[test]
    fn linked_track_pose_preserves_authored_ieee_without_editing_the_source() {
        let graph = track_graph();
        let result = crate::scene::variant(&graph, &track_options()).unwrap();
        let node = result.object(1).unwrap();
        assert!(crate::scene::resource_vec3(&node["nativePose"]["position"]).unwrap()[0].is_nan());
        assert_eq!(
            node["nativePose"]["position"][0],
            json!({"$float32":2143289344u32})
        );
        assert!(graph.object(1).unwrap()["nativePose"].is_null());
        assert_eq!(graph.object(1).unwrap()["position"], json!([0., 0., 0.]));
        assert!(
            crate::scene::vec3(&node["nativePose"]["position"]).is_err(),
            "Explicit finite-pose admission remains strict"
        );
    }
    #[test]
    fn track_pose_identity_and_conflict_guards_reject_foreign_or_ambiguous_inputs() {
        let graph = track_graph();
        for pairs in [
            json!([[3, 2]]),
            json!([[1, 3]]),
            json!([[1, 99]]),
            json!([[1, 2], [1, 2]]),
            json!([[1]]),
            json!([[1, -1]]),
        ] {
            let mut options = track_options();
            options["trackObjectPoses"] = pairs;
            assert!(crate::scene::variant(&graph, &options).is_err());
        }
        let mut options = track_options();
        options["poses"] = json!([[1,{"position":[0.,0.,0.],"scale":[1.,1.,1.],"basis":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]}]]);
        assert!(crate::scene::variant(&graph, &options).is_err());
        let mut options = track_options();
        options["serialized"] = json!([[1,{"position":[0.,0.,0.],"scale":[1.,1.,1.]}]]);
        assert!(crate::scene::variant(&graph, &options).is_err());
    }
    #[test]
    fn finite_track_source_pose_matches_the_explicit_pose_matrix() {
        let mut graph = (*track_graph()).clone();
        graph.object_mut(2).unwrap()["transform"]["position"] = json!([7., 8., 9.]);
        let graph = std::sync::Arc::new(graph);
        let source = crate::scene::variant(&graph, &track_options()).unwrap();
        let mut explicit = track_options();
        explicit["trackObjectPoses"] = json!([]);
        explicit["poses"] = json!([[1, graph.object(2).unwrap()["transform"]]]);
        let explicit = crate::scene::variant(&graph, &explicit).unwrap();
        assert_eq!(
            authored_local(source.object(1).unwrap())
                .unwrap()
                .map(f64::to_bits),
            authored_local(explicit.object(1).unwrap())
                .unwrap()
                .map(f64::to_bits)
        );
        for malformed in [json!(null), json!("bad"), json!({})] {
            let mut options = track_options();
            options["trackObjectPoses"] = malformed;
            assert!(crate::scene::variant(&graph, &options).is_err());
        }
    }
    #[test]
    fn malformed_source_pose_tags_cannot_be_coerced_into_resource_numbers() {
        let mut graph = (*track_graph()).clone();
        graph.object_mut(2).unwrap()["transform"]["position"][0] = serde_json::Value::Null;
        assert!(crate::scene::variant(&std::sync::Arc::new(graph), &track_options()).is_err());
    }
    #[test]
    fn serialized_pose_keeps_authored_basis() {
        let n = json!({"position":[1.,2.,3.],"scale":[1.,1.,1.],"transform":[[0.,1.,0.],[-1.,0.,0.],[0.,0.,1.]],
            "nativeSerializedScale":[2.,3.,4.],"nativeSerializedPosition":[5.,6.,7.]});
        let local = authored_local(&n).unwrap();
        assert_eq!(&local[12..15], &[5., 6., 7.]);
        assert_eq!(local[1], -2.);
        assert_eq!(local[4], 3.);
        assert_eq!(local[10], 4.);
        let plain = authored_local(&json!({"position":[1.,2.,3.],"scale":[1.,1.,1.],"transform":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]})).unwrap();
        assert_eq!(&plain[12..15], &[1., 2., 3.]);
    }
}
