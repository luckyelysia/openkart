#[cfg(test)]
mod authored_attribute_tests {
    use super::*;
    use crate::world_scene::{SceneAssets, SceneInstance, ViewPacket};
    #[test]
    fn driver_toon_level_preserves_overrides_and_samples_row_centers() {
        let sample = |level, kind, appearance, coating| {
            let mut m = world_scene::Material {
                values: [0.; 32],
                coating,
            };
            m.values[29] = 0.6796875;
            apply_driver_toon_level(&mut m, level, Some(kind), &appearance);
            m.values[29]
        };
        for kind in ["kart", "character"] {
            for (level, v) in [(0, 1.), (1, 3.), (3, 7.), (63, 127.), (64, 129.)] {
                assert_eq!(sample(Some(level), kind, Value::Null, None), v / 128.);
            }
            assert_eq!(sample(None, kind, Value::Null, None), 0.6796875);
            for appearance in [
                json!({"ghost":true}),
                json!({"normalUvOffset":[1,0.6796875]}),
            ] {
                assert_eq!(sample(Some(3), kind, appearance, None), 0.6796875);
            }
        }
        assert_eq!(sample(Some(3), "pet", Value::Null, None), 0.6796875);
        assert_eq!(
            sample(Some(3), "kart", Value::Null, Some([0.; 16])),
            7. / 128.
        );
        let mut reflective = [0.; 16];
        reflective[1] = 1.;
        assert_eq!(
            sample(Some(3), "kart", Value::Null, Some(reflective)),
            0.6796875
        );
    }

    #[test]
    fn native_character_partial_compile_rolls_back_before_actor_publication_and_allows_retry() {
        let mut graph = crate::actor_native_topology::tests::graph();
        let source = Arc::get_mut(&mut graph).unwrap();
        source.objects.get_mut(&20).unwrap()["geometry"] = json!({"triangles":[]});
        source.objects.get_mut(&31).unwrap()["geometry"] = json!({
            "positions":[[0,0,0]],"normals":[[0,0,1]],"texcoords":[{"u":0,"v":0,"normalIndex":0}],
            "faces":[{"positionIndices":[0,0,0],"texcoordIndices":[0,0,0]}],
        });
        source.objects.get_mut(&32).unwrap()["vertexData"] = json!({
            "positions":[[0,0,0]],"uvSetsPerVertex":1,"uvs":[[[0,0]]],"indices":[0,0,1],
        });
        let source_before = serde_json::to_string(graph.as_ref()).unwrap();
        let plan = crate::actor_native_topology::character(
            graph.clone(),
            &crate::actor_native_topology::tests::descriptor(),
        )
        .unwrap();
        let mut assets = SceneAssets::default();
        for _ in 0..4 {
            assets.textures.push(Arc::new(crate::world_scene::Texture {
                borrowed_target: None,
                layout: vec![],
                data: vec![],
            }));
        }
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        crate::world_scene::geometry(&mut model, &[0.; 27], &[0, 1, 2]).unwrap();
        model.instance.materials.push(crate::world_scene::Material {
            values: [0.75; 32],
            coating: None,
        });
        let geometry = model.instance.geometries[0].vertices.as_ptr();
        let texture = Arc::as_ptr(&model.assets.textures[0]);
        let mut world = World::new();
        let mut collector = crate::actor_model::PoseCollector::default();
        for _ in 0..3 {
            let error = compile_admitted(
                &mut model,
                std::slice::from_ref(&graph),
                &plan.skeleton,
                &plan.config,
                &mut collector,
                &mut WorldAnimations(&mut world),
                vec![],
            )
            .err()
            .expect("malformed later mesh");
            assert!(error.contains("Raw actor index invalid"), "{error}");
            assert_eq!(model.instance.geometries.len(), 1);
            assert_eq!(model.instance.materials.len(), 1);
            assert!(model.instance.draws.is_empty());
            assert!(model.instance.actors.is_empty());
            assert_eq!(model.instance.geometries[0].vertices.as_ptr(), geometry);
            assert_eq!(model.instance.materials[0].values, [0.75; 32]);
            assert_eq!(Arc::as_ptr(&model.assets.textures[0]), texture);
        }
        assert_eq!(
            serde_json::to_string(graph.as_ref()).unwrap(),
            source_before
        );
        assert_eq!(crate::actor_animation_owner::stats(&mut world), [0, 0]);
    }
    #[test]
    fn rigid_source_geometry_preserves_ieee_and_rejects_invalid_indices() {
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let graph = AssetGraph {
            root: Value::Null,
            objects: Default::default(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        let mut node = json!({"className":"ReToonRigid","geometry":{
            "positions":[[{"$float32":4290772992u32},0,0]],
            "normals":[[0,{"$float32":2139095040u32},0]],
            "texcoords":[{"u":{"$float32":4290772992u32},"v":0,"normalIndex":0}],
            "faces":[{"positionIndices":[0,0,0],"texcoordIndices":[0,0,0]}]}});
        let (id, skin) = geometry(&mut model, &graph, &node).unwrap().unwrap();
        assert!(!skin);
        let source = &model.instance.geometries[id];
        assert!(source.vertices[0].is_nan());
        assert!(source.vertices[3].is_nan());
        assert!(source.normals[1].is_infinite());
        node["geometry"]["faces"][0]["positionIndices"][0] = json!(1);
        assert!(geometry(&mut model, &graph, &node).is_err());
        assert_eq!(model.instance.geometries.len(), 1);
    }
    #[test]
    fn empty_authored_meshes_have_no_drawable_but_malformed_meshes_still_fail() {
        let mut assets = SceneAssets::default();
        let mut instance = SceneInstance::default();
        let mut packet = ViewPacket::default();
        let mut model = ModelParts {
            session: 1,
            assets: &mut assets,
            instance: &mut instance,
            view: &mut packet,
        };
        let graph = AssetGraph {
            root: Value::Null,
            objects: Default::default(),
            fields: BTreeMap::new(),
            base: None,
            road_records: Default::default(),
        };
        for (class, field_name, primitives) in [
            ("ReToonRigid", "geometry", "faces"),
            ("ReToonSkinned", "geometry", "triangles"),
            ("ReTriList", "vertexData", "indices"),
        ] {
            let mut node = json!({"className":class});
            node[field_name] = json!({});
            node[field_name][primitives] = json!([]);
            assert!(geometry(&mut model, &graph, &node).unwrap().is_none());
            node[field_name][primitives] = json!([0]);
            assert!(geometry(&mut model, &graph, &node).is_err());
            node[field_name] = json!({});
            assert!(geometry(&mut model, &graph, &node).is_err());
        }
        assert!(model.instance.geometries.is_empty());
        assert!(model.instance.materials.is_empty());
    }
}

#[cfg(test)]
mod native_transition_checkpoint_tests {
    use super::*;
    use crate::actor_animation_owner::{create_transition, TransitionState};

    fn transition() -> Transition {
        let mut wire = vec![1., 40.];
        for _ in 0..48 {
            wire.extend([0., 0., 0., 0.]);
        }
        wire.extend([
            0., 0., 0., 0., 1., 0., 0., 3., 1., 3., 0., 0., 0., -1., 0., 0.,
        ]);
        let mut input = Reader { data: &wire, at: 0 };
        let value = Transition::read(&mut input).unwrap();
        assert_eq!(input.at, wire.len());
        value
    }
    struct Registrations(Vec<u32>);
    impl Drop for Registrations {
        fn drop(&mut self) {
            CHARACTER_TRANSITIONS.with(|registry| {
                for handle in &self.0 {
                    registry.borrow_mut().remove(handle);
                }
            });
        }
    }
    fn register(world: &mut World, count: usize) -> (Registrations, Vec<SharedTransition>) {
        let mut handles = Vec::new();
        let mut owners = Vec::new();
        for _ in 0..count {
            let owner = create_transition(world, transition());
            let handle = NEXT_CHARACTER_TRANSITION.with(|next| {
                let handle = next.get();
                next.set(handle.checked_add(1).unwrap());
                handle
            });
            CHARACTER_TRANSITIONS.with(|registry| {
                assert!(registry
                    .borrow_mut()
                    .insert(handle, (owner.clone(), true))
                    .is_none());
            });
            handles.push(handle);
            owners.push(owner);
        }
        (Registrations(handles), owners)
    }
    fn observed(
        world: &World,
        owner: &SharedTransition,
    ) -> (
        u32,
        bool,
        Vec<crate::actor_math::M>,
        Option<bevy::prelude::Entity>,
    ) {
        let value = &world.get::<TransitionState>(owner.entity).unwrap().0;
        (
            value.resource_controller_state_value(),
            value.reverse,
            value.pose.clone(),
            value.award.as_ref().map(|award| award.entity),
        )
    }

    #[test]
    fn native_checkpoint_restores_state_control_reverse_award_descendants_and_dirty_on_error() {
        let mut world = World::new();
        let (handles, owners) = register(&mut world, 5);
        {
            let mut animations = WorldAnimations(&mut world);
            animations
                .bind_award(&owners[1], owners[2].clone(), false)
                .unwrap();
            animations
                .bind_award(&owners[0], owners[1].clone(), false)
                .unwrap();
            animations
                .bind_award(&owners[3], owners[4].clone(), false)
                .unwrap();
            for (index, owner) in owners.iter().enumerate() {
                let mut state = owner.lock(&mut animations).unwrap();
                state.control("action", false).unwrap();
                state.resource_controller_state(90 + index as u32);
                state.pose[0][3] = 100. + index as f64;
                if index % 2 == 0 {
                    mark_transition_dirty(handles.0[index]);
                } else {
                    mark_transition_clean(handles.0[index]);
                }
            }
        }
        let before: Vec<_> = owners.iter().map(|owner| observed(&world, owner)).collect();
        let dirty: Vec<_> = handles
            .0
            .iter()
            .map(|handle| transition_dirty(*handle))
            .collect();
        let descriptor =
            json!({"coldTransition":handles.0[0],"award":{"coldTransition":handles.0[3]}});
        assert_eq!(Arc::strong_count(&owners[0]), 2);
        let checkpoint =
            NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor).unwrap();
        assert_eq!(
            checkpoint.states.len(),
            5,
            "capture both descriptor roots and both old chains"
        );
        assert_eq!(
            Arc::strong_count(&owners[0]),
            2,
            "checkpoint must not retain a main lease"
        );
        let failure = Box::new(719_u32);
        let original = &*failure as *const u32;
        let result: Result<(), Box<u32>> = checkpoint.run(&mut world, |world| {
            world.init_resource::<crate::actor_model::PoseCollector>();
            let mut animations = WorldAnimations(world);
            let wire = [-1., handles.0[0] as f64];
            let mut reader = Reader { data: &wire, at: 0 };
            let actor_owner = read_shared_transition(&mut reader, &mut animations).unwrap();
            assert!(Arc::ptr_eq(&actor_owner, &owners[0]));
            assert_eq!(
                Arc::strong_count(&owners[0]),
                3,
                "the real admission gate still accepts its third Arc"
            );
            drop(actor_owner);
            animations
                .bind_award(&owners[0], owners[3].clone(), true)
                .unwrap();
            for (index, owner) in owners.iter().enumerate() {
                let mut state = owner.lock(&mut animations).unwrap();
                state.control("linked", true).unwrap();
                state.resource_controller_state(7 + index as u32);
                state.reverse = true;
                state.pose[0][3] = -100.;
                if dirty[index] {
                    mark_transition_clean(handles.0[index]);
                } else {
                    mark_transition_dirty(handles.0[index]);
                }
            }
            Err(failure)
        });
        let returned = result.unwrap_err();
        assert_eq!(
            &*returned as *const u32, original,
            "preserve the exact original error value"
        );
        assert!(
            !world.contains_resource::<crate::actor_model::PoseCollector>(),
            "failed admission cannot leave a new pose history owner"
        );
        for (index, owner) in owners.iter().enumerate() {
            assert_eq!(observed(&world, owner), before[index]);
            assert_eq!(transition_dirty(handles.0[index]), dirty[index]);
            // Action ignores an unknown motion; linked would return an error.
            // This checks restored controller family without a test-only getter.
            assert!(owner
                .lock(&mut WorldAnimations(&mut world))
                .unwrap()
                .command(1, 999)
                .is_ok());
        }
        assert_eq!(Arc::strong_count(&owners[0]), 2);
    }

    #[test]
    fn native_checkpoint_success_keeps_configuration_and_clean_flags() {
        let mut world = World::new();
        let (handles, owners) = register(&mut world, 2);
        owners[0]
            .lock(&mut WorldAnimations(&mut world))
            .unwrap()
            .control("action", false)
            .unwrap();
        let descriptor =
            json!({"coldTransition":handles.0[0],"award":{"coldTransition":handles.0[1]}});
        let checkpoint =
            NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor).unwrap();
        let result: Result<u32, &'static str> = checkpoint.run(&mut world, |world| {
            world.init_resource::<crate::actor_model::PoseCollector>();
            let mut animations = WorldAnimations(world);
            let wire = [-1., handles.0[0] as f64];
            let mut reader = Reader { data: &wire, at: 0 };
            let actor_owner = read_shared_transition(&mut reader, &mut animations)?;
            assert_eq!(Arc::strong_count(&owners[0]), 3);
            animations.bind_award(&actor_owner, owners[1].clone(), true)?;
            let mut state = actor_owner.lock(&mut animations)?;
            state.control("driving", false)?;
            state.resource_controller_state(88);
            state.reverse = true;
            for handle in &handles.0 {
                mark_transition_clean(*handle);
            }
            Ok(19)
        });
        assert_eq!(result, Ok(19));
        assert!(world.contains_resource::<crate::actor_model::PoseCollector>());
        let state = observed(&world, &owners[0]);
        assert_eq!(state.0, 88);
        assert!(state.1);
        assert_eq!(state.3, Some(owners[1].entity));
        for handle in &handles.0 {
            assert!(!transition_dirty(*handle));
        }
        assert_eq!(Arc::strong_count(&owners[0]), 2);
        assert!(owners[0]
            .lock(&mut WorldAnimations(&mut world))
            .unwrap()
            .command(1, 999)
            .is_err());
    }

    #[test]
    fn native_checkpoint_rejects_foreign_world_even_when_entity_bits_collide() {
        let mut world = World::new();
        let mut foreign = World::new();
        let (local_handles, local) = register(&mut world, 1);
        let (foreign_handles, other) = register(&mut foreign, 1);
        assert_eq!(
            local[0].entity, other[0].entity,
            "fixture must exercise equal Entity values"
        );
        let before = observed(&world, &local[0]);
        let descriptor = json!({"coldTransition":foreign_handles.0[0]});
        let error = NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor)
            .err()
            .unwrap();
        assert_eq!(error, "Foreign animation World");
        assert_eq!(observed(&world, &local[0]), before);
        assert!(transition_dirty(local_handles.0[0]));
        assert!(transition_dirty(foreign_handles.0[0]));
    }

    #[test]
    fn native_checkpoint_rejects_missing_award_before_main_configuration() {
        let mut world = World::new();
        let (handles, owners) = register(&mut world, 1);
        let before = observed(&world, &owners[0]);
        let descriptor = json!({"coldTransition":handles.0[0],"award":{"coldTransition":u32::MAX}});
        let error = NativeCharacterTransitionCheckpoint::capture(&mut world, &descriptor)
            .err()
            .unwrap();
        assert_eq!(error, "Unknown native character transition");
        assert_eq!(observed(&world, &owners[0]), before);
        assert!(transition_dirty(handles.0[0]));
        assert_eq!(Arc::strong_count(&owners[0]), 2);
    }
}
