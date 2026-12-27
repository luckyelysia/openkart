#[cfg(test)]
pub(crate) mod actor_component_tests {
    use super::*;
    use bevy::prelude::*;
    pub(crate) fn actor() -> Actor {
        Actor {
            balloons: vec![],
            attachment_overrides: vec![],
            nodes: vec![Node {
                parent: -1,
                enabled: true,
                client: false,
                local: identity(),
                bind: identity(),
            }],
            characters: vec![],
            race_pets: vec![],
            flying_follower: None,
            edges: vec![],
            presentation: crate::presentation_state::PresentationTree::new(vec![-1]),
            matrices: vec![identity()],
            visible: vec![true],
            draws: vec![],
            input: [0.; 64],
            wheels: None,
            morphs: vec![],
            kart_animations: vec![],
            kart_animations_prepared: None,
            linked: None,
            collection_pre: vec![],
            collection_overrides: vec![],
        }
    }
    #[test]
    fn flying_pet_waits_for_motion_revives_and_retries() {
        let mut actor = actor_with_animation(&[-1, 0, 0, 0, 0], None);
        actor.flying_follower = Some(FlyingFollower {
            node: 1,
            second: Some(3),
            ..Default::default()
        });
        actor.bind_flying_pet_launch(2, 4, 800);
        let mut sample = |generation, countdown_step, time, x| {
            actor.nodes[0].local[12] = x;
            actor.update_flying_pet(
                openkart_resources::parameters::RacePetClock {
                    generation,
                    phase: 1,
                    countdown_step,
                    countdown_start_ms: Some(100),
                },
                time,
                &[],
            );
            actor.prepare_flying_follower(time).unwrap();
            assert_eq!(actor.nodes[1].local[12..15], FLYING_PET_START);
            if actor.nodes[3].enabled {
                assert_eq!(actor.nodes[3].local[13], 0.75);
                // The damped spring can overshoot after a long frame.
                if time == 3317 {
                    assert!(actor.nodes[3].local[12] < FLYING_PET_START[0]);
                }
            }
            (
                actor.nodes[1].enabled,
                actor.flying_pet_effect(2).unwrap(),
                actor.flying_pet_effect(4).unwrap(),
                actor.nodes[3].enabled,
            )
        };
        let opening = (true, None, None, false);
        let fired = (false, Some(1090), None, false);
        assert_eq!(sample(1, 2, 1090, 0.), opening);
        assert_eq!(sample(1, 3, 1100, 0.), fired);
        assert_eq!(sample(1, 3, 1490, 0.), fired);
        assert_eq!(sample(1, 4, 3100, 0.), fired);
        let alive = (false, None, Some(3116), false);
        assert_eq!(sample(1, 4, 3116, 1.), alive);
        assert_eq!(sample(1, 4, 3316, 2.), alive);
        assert_eq!(sample(1, 4, 3317, 3.), (false, None, Some(3116), true));
        assert_eq!(sample(1, 4, 3917, 4.), (false, None, None, true));
        assert_eq!(sample(2, 0, 0, 0.), opening);
        assert_eq!(sample(2, 3, 1100, 0.), (false, Some(0), None, false));
        assert_eq!(sample(2, 4, 1700, 1.), (false, None, Some(1700), false));
        assert_eq!(sample(3, 0, 0, 0.), opening);
    }

    #[test]
    fn flying_pet_effects_use_fixed_rider_offsets_while_the_model_lags() {
        let mut actor = actor_with_animation(&[-1, 0, 0, 0, 0], None);
        actor.flying_follower = Some(FlyingFollower {
            node: 1,
            second: Some(3),
            ..Default::default()
        });
        actor.bind_flying_pet_launch(2, 4, 766);
        let clock = openkart_resources::parameters::RacePetClock {
            generation: 1,
            phase: 2,
            countdown_step: 4,
            countdown_start_ms: None,
        };
        let rear = openkart_resources::parameters::FLYING_PET_OFFSET.map(f64::from);
        for (time, x) in [(100, 0.), (500, 0.), (1100, 1.), (1300, 2.)] {
            actor.nodes[0].local[12] = x;
            actor.update_flying_pet(clock, time, &[]);
            actor.prepare_flying_follower(time).unwrap();
            assert_eq!(actor.nodes[2].local[12..15], FLYING_PET_START);
            if time >= 1100 {
                assert_eq!(actor.flying_pet_effect(4), Some(Some(1100)));
                assert!((actor.nodes[3].local[12] - rear[0]).abs() > 0.01);
                assert_eq!(actor.nodes[4].local[12..15], rear);
            }
        }
        assert!(actor.nodes[3].enabled);
        actor.observe_flying_hits(1, 1310, &[7]);
        assert_eq!(actor.flying_pet_effect(2), Some(Some(1310)));
        assert_eq!(actor.nodes[2].local[12..15], rear);
        actor.observe_flying_hits(2, 0, &[]);
        assert_eq!(actor.nodes[2].local[12..15], FLYING_PET_START);
    }

    #[test]
    fn flying_pet_retry_or_rewind_discards_pending_recovery_and_cast_identity() {
        for (generation, time) in [(2, 1500), (1, 100)] {
            let mut actor = actor_with_animation(&[-1, 0, 0, 0, 0], None);
            actor.flying_follower = Some(FlyingFollower {
                node: 1,
                second: Some(3),
                ..Default::default()
            });
            actor.bind_flying_pet_launch(2, 4, 800);
            actor.observe_flying_hits(1, 200, &[7]);
            actor.observe_flying_hits(1, 300, &[]);
            actor.observe_flying_hits(1, 812, &[]);
            assert_eq!(
                actor.flying_follower.as_ref().unwrap().race.ready,
                Some(812)
            );

            actor.observe_flying_hits(generation, time, &[]);
            let race = &actor.flying_follower.as_ref().unwrap().race;
            assert!(!race.recovering && race.ready.is_none() && race.enabled.is_none());
            assert_eq!(actor.flying_pet_effect(2), Some(None));
            assert_eq!(actor.flying_pet_effect(4), Some(None));
            actor.observe_flying_hits(generation, time + 10, &[7]);
            actor.observe_flying_hits(generation, time + 20, &[7]);
            assert_eq!(actor.flying_pet_effect(2), Some(Some(time + 10)));
        }
    }

    #[test]
    fn flying_pet_skipped_draws_preserve_release_but_stationary_frames_hold_it() {
        for stationary in [false, true] {
            let mut race = FlyingRace::default();
            race.follow(100, [1.; 3]);
            assert!(race.switch_hits(200, &[42]));
            assert!(!race.switch_hits(300, &[42]));
            assert!(!race.switch_hits(400, &[]));
            race.switch_hits(900, &[]);
            assert_eq!(race.ready, None);
            race.switch_hits(912, &[]);
            if stationary {
                race.follow(912, [1.; 3]);
                assert_eq!(race.alive, None);
            }
            race.switch_hits(928, &[]);
            race.switch_hits(1200, &[]);
            race.follow(1200, [2.; 3]);
            assert_eq!(race.alive, Some(if stationary { 1200 } else { 912 }));
            assert_eq!(race.fired, Some(200));
        }
    }

    #[test]
    fn flying_pet_overlapping_hits_restart_only_for_new_casts() {
        let mut race = FlyingRace {
            enabled: Some(1),
            alive: Some(800),
            ..Default::default()
        };
        assert!(race.switch_hits(1000, &[1]));
        assert_eq!(race.alive, None);
        assert!(!race.switch_hits(1010, &[1]));
        assert!(race.switch_hits(1100, &[1, 2]));
        assert!(!race.switch_hits(1200, &[2]));
        assert_eq!(race.fired, Some(1100));
        race.follow(2000, [1.; 3]);
        race.follow(2100, [2.; 3]);
        assert_eq!(race.alive, None);
        assert!(race.switch_hits(2200, &[3]));
        assert!(!race.switch_hits(2300, &[]));
        assert!(!race.switch_hits(2400, &[]));
        race.follow(2800, [3.; 3]);
        race.follow(2801, [3.; 3]);
        assert_eq!(race.alive, None);
        race.follow(2802, [4.; 3]);
        assert_eq!(race.alive, Some(2802));
    }

    #[test]
    fn flying_pet_moving_window_uses_previous_frame_and_strict_delay() {
        let mut race = FlyingRace::default();
        let clock = openkart_resources::parameters::RacePetClock {
            generation: 1,
            phase: 1,
            countdown_step: 3,
            countdown_start_ms: None,
        };
        for time in [100, 490, 500, 990, 991] {
            race.update(clock, time);
            if race.enabled.is_some() {
                race.follow(time, [time as f32, 0., 0.]);
            }
            assert_eq!(race.alive, (time > 990).then_some(991));
        }
    }

    pub(crate) fn actor_with_animation(
        parents: &[i32],
        animation: Option<kart_animation::Animation>,
    ) -> Actor {
        let count = parents.len();
        Actor {
            balloons: vec![],
            attachment_overrides: vec![],
            nodes: parents
                .iter()
                .map(|&parent| Node {
                    parent,
                    enabled: true,
                    client: false,
                    local: identity(),
                    bind: identity(),
                })
                .collect(),
            characters: vec![],
            race_pets: vec![],
            flying_follower: None,
            edges: vec![],
            presentation: crate::presentation_state::PresentationTree::new(parents.to_vec()),
            matrices: vec![identity(); count],
            visible: vec![true; count],
            draws: vec![],
            input: [0.; 64],
            wheels: None,
            morphs: vec![],
            kart_animations: animation.into_iter().collect(),
            kart_animations_prepared: None,
            linked: None,
            collection_pre: vec![],
            collection_overrides: vec![],
        }
    }
    #[test]
    fn actor_query_mutates_the_actual_owner_without_moving_dense_columns() {
        let mut world = World::new();
        let first = world.spawn(actor()).id();
        let second = world.spawn(actor()).id();
        let matrices = world.get::<Actor>(first).unwrap().matrices.as_ptr();
        let mut geometries = vec![];
        let mut materials = vec![];
        let mut draws = vec![];
        let mut collector = PoseCollector::default();
        use bevy::ecs::system::SystemState;
        let id = world.id();
        let mut access = SystemState::<(
            Query<&mut Actor>,
            Query<&mut crate::actor_animation_owner::TransitionState>,
            Query<&mut crate::actor_animation_owner::PetState>,
        )>::new(&mut world);
        {
            let (mut actors, mut transitions, mut pets) = access.get_mut(&mut world);
            let mut animations =
                crate::actor_animation_owner::QueryAnimations::new(id, &mut transitions, &mut pets);
            let mut outputs = ActorUpdateContext {
                geometries: &mut geometries,
                materials: &mut materials,
                draws: &mut draws,
                pose_collector: &mut collector,
                animations: &mut animations,
                gpu_skin: false,
                race_outline_aa: false,
                outline_settings: crate::presentation_state::OutlineSettings::default(),
                viewport: [256., 192.],
            };
            let mut owner = actors.get_mut(first).unwrap();
            owner.input[39] = 1.;
            owner.input[12..28].copy_from_slice(&identity());
            owner.input[24] = 7.;
            owner
                .update(17, &mut outputs, identity(), identity())
                .unwrap();
        }
        access.apply(&mut world);
        let mut query = world.query::<&Actor>();
        assert_eq!(world.get::<Actor>(first).unwrap().matrices[0][12], 7.);
        assert_eq!(
            world.get::<Actor>(first).unwrap().matrices.as_ptr(),
            matrices
        );
        assert_eq!(world.get::<Actor>(second).unwrap().matrices[0][12], 0.);
        assert_eq!(query.iter(&world).count(), 2);
    }
    #[test]
    fn world_pose_resource_is_one_actual_sparse_history_across_actor_phases() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        world.init_resource::<PoseCollector>();
        let first = world.spawn(actor()).id();
        let second = world.spawn(actor()).id();
        world.resource_mut::<PoseCollector>().rows[255][0] = -7.;
        let rows = world.resource::<PoseCollector>().rows.as_ptr();
        let id = world.id();
        let mut access = SystemState::<(
            Query<&mut Actor>,
            ResMut<PoseCollector>,
            Query<&mut crate::actor_animation_owner::TransitionState>,
            Query<&mut crate::actor_animation_owner::PetState>,
        )>::new(&mut world);
        for (index, entity) in [first, second].into_iter().enumerate() {
            let (mut actors, mut collector, mut transitions, mut pets) = access.get_mut(&mut world);
            let mut animations =
                crate::actor_animation_owner::QueryAnimations::new(id, &mut transitions, &mut pets);
            assert_eq!(collector.rows[255][0], -7.);
            collector.rows[5][0] = index as f64 + 1.;
            let mut owner = actors.get_mut(entity).unwrap();
            owner.input[39] = 1.;
            owner.input[12..28].copy_from_slice(&identity());
            let (mut geometries, mut materials, mut draws) = (vec![], vec![], vec![]);
            let mut outputs = ActorUpdateContext {
                geometries: &mut geometries,
                materials: &mut materials,
                draws: &mut draws,
                pose_collector: &mut collector,
                animations: &mut animations,
                gpu_skin: false,
                race_outline_aa: false,
                outline_settings: crate::presentation_state::OutlineSettings::default(),
                viewport: [256., 192.],
            };
            owner
                .update(17, &mut outputs, identity(), identity())
                .unwrap();
            owner
                .publish_again(17, &mut outputs, identity(), identity())
                .unwrap();
        }
        access.apply(&mut world);
        assert_eq!(world.resource::<PoseCollector>().rows.as_ptr(), rows);
        assert_eq!(world.resource::<PoseCollector>().rows[5][0], 2.);
        assert_eq!(world.resource::<PoseCollector>().rows[255][0], -7.);
        assert_eq!(
            world.entities().len(),
            2,
            "no invented per-actor collector entities"
        );
    }
}

#[cfg(test)]
mod balloon_reborn_tests {
    use super::balloon_reborn_scale;
    #[test]
    fn reborn_keys_match_the_p872_float_interpolator() {
        assert_eq!(balloon_reborn_scale(0.), 0.);
        assert_eq!(balloon_reborn_scale(-5.), 0.);
        assert_eq!(balloon_reborn_scale(400.), 0.30000001192092896);
        assert_eq!(balloon_reborn_scale(1000.), 1.);
        assert_eq!(balloon_reborn_scale(5000.), 1.);
        let mid = balloon_reborn_scale(500.);
        assert!((mid - 1.05).abs() < 1e-6, "{mid}");
    }
}
