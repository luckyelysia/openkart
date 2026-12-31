use super::*;

#[test]
fn ordinary_wheel_support_includes_the_cutoff_but_high_body_response_is_strict() {
    // Preserve the distinct queries in the original driving kernel. Both
    // see the same unit normal and the body is moving into the surface.
    let cutoff = 0.65_f32.to_bits();
    for (bits, supported, response) in [
        (cutoff - 1, false, 2),
        (cutoff, true, 2),
        (cutoff + 1, true, 1),
    ] {
        let y = f64::from(f32::from_bits(bits));
        let z = f((1. - y * y).sqrt());
        let mut world = crate::World::new(1, 4);
        std::sync::Arc::get_mut(&mut world.geometry)
            .unwrap()
            .triangles = vec![0., 0., 0., 0., z, y, 1., 0., 0., 0., y, -z];
        assert_eq!(world.build_index(), 0);
        let ray = |world: &mut crate::World, walls| {
            world
                .simulation_ray([0.25, 0.75, 0.125], [0., -1., 0.], walls)
                .unwrap()
        };
        assert_eq!(ray(&mut world, false).is_some(), supported);
        let (_, _, normal) = ray(&mut world, true).unwrap();
        let mut kart = fresh_kart();
        put(&mut kart.values, NORMAL, normal);
        put(&mut kart.values, VELOCITY, [0., -2., 0.]);
        assert_eq!(kart.collision(), response);
    }
}

#[cfg(test)]
mod animal_booster {
    use super::*;

    fn armed(item: f64, item_race: bool) -> Kart {
        let mut kart = super::fresh_kart();
        kart.values[super::C + 52] = 2.0;
        kart.values[kart_word::SPEED_SLOTS] = item;
        kart.values[241] = 31.0;
        kart.values[kart_word::THROTTLE] = 1.0;
        kart.values[super::C + 78] = 4000.0;
        kart.values[super::C + 53] = 2500.0;
        kart.mode[mode_word::FORCED_ANGULAR_MODE] = if item_race { 1.0 } else { 0.0 };
        kart
    }

    #[test]
    fn item_race_uses_animal_duration_and_counts_the_rest() {
        let mut kart = armed(31.0, true);
        kart.values[super::C + 78] = f64::from(4123.9_f32);
        assert_eq!(kart.normal_booster_with_charger(false), 1);
        assert_eq!(kart.n(RuntimeField::PhysicsState), 5.0);
        assert_eq!(kart.n(RuntimeField::StateRemainingMs), 4123.0);
        assert_eq!(kart.values[kart_word::SPEED_SLOTS], 31.0);
        assert_eq!(kart.values[kart_word::NITRO_COUNT], 1.0);
        kart.state_timer(4122.0);
        assert_eq!(kart.n(RuntimeField::PhysicsState), 5.0);
        assert_eq!(kart.n(RuntimeField::StateRemainingMs), 1.0);
        kart.state_timer(1.0);
        assert_eq!(kart.n(RuntimeField::PhysicsState), 0.0);
        assert_eq!(kart.n(RuntimeField::StateRemainingMs), 0.0);
    }

    #[test]
    fn animal_booster_starts_the_hud_without_counting_for_the_charger() {
        let mut kart = armed(31.0, true);
        kart.flags[Flag::ChargerEnabled as usize] = 1;
        kart.set(RuntimeField::CurrentUpdateMs, 120.);
        assert_eq!(kart.apply_booster(false, true, Some(1920.)), 1);
        assert_eq!(kart.n(RuntimeField::PhysicsState), 5.);
        assert_eq!(kart.n(RuntimeField::StateRemainingMs), 1920.);
        assert_eq!(kart.n(RuntimeField::ResultBoosterCount), 0.);
        assert_eq!(kart.n(RuntimeField::ChargerBoosterUses), 0.);
        assert_eq!(kart.n(RuntimeField::ChargerPendingUses), 0.);
        let event = kart.booster_hud_event.unwrap();
        assert_eq!((event.at_ms, event.duration_ms), (120, Some(1920)));
    }

    #[test]
    fn animal_slot_stays_without_an_item_race() {
        let mut kart = armed(31.0, false);
        assert_eq!(kart.normal_booster_with_charger(false), 0);
        assert_eq!(kart.values[kart_word::SPEED_SLOTS], 31.0);
        assert_eq!(kart.n(RuntimeField::PhysicsState), 0.0);
    }
}

#[cfg(test)]
mod force_zone_tests {
    use super::*;
    #[test]
    fn accepted_interval_uses_captured_velocity_with_original_cap() {
        let mut kart = fresh_kart();
        kart.force_zone(100., 500., [12., 0., -4.]);
        kart.values[kart_word::VELOCITY..kart_word::ANGULAR].copy_from_slice(&[0., 99., 0.]);
        for (time, expected) in [
            (99., [0., 0., 0.]),
            (100., [-9600., 0., 3200.]),
            (599., [-9600., 0., 3200.]),
            (600., [0., 0., 0.]),
        ] {
            put(&mut kart.values, FORCE, [0.; 3]);
            kart.values[RuntimeField::CurrentUpdateMs.word()] = time;
            kart.native_mode_forces(0.01);
            assert_eq!(v(&kart.values, FORCE), expected);
        }
        kart.force_zone(0., 500., [100., 0., 0.]);
        assert_eq!(
            kart.mode[mode_word::FORCE_ZONE_VECTOR..mode_word::FORCE_ZONE_VECTOR_END],
            [-35000., 0., 0.]
        );
    }
}

#[cfg(test)]
mod steering_tests {
    use super::*;

    #[test]
    fn side_slip_small_boost_uses_the_same_threshold_on_dirt_and_slip() {
        for (surface, forward, lateral, boost) in [
            (0., 35., 40., false),
            (1., 40., 30., false),
            (1., 35., 40., true),
            (2., 40., 30., false),
            (2., 35., 40., true),
        ] {
            let mut kart = fresh_kart();
            kart.values[kart_word::STEER_CONSTRAINT] = 25.;
            kart.values[kart_word::SLIP_MODE_DRAG] = surface;
            kart.set(RuntimeField::LocalForwardSpeed, forward);
            kart.set(RuntimeField::LocalRightSpeed, lateral);
            kart.flags[Flag::ForwardOneShot as usize] = 1;
            let event = kart.steering(f(0.002));
            assert_eq!(event, u32::from(boost));
            assert_eq!(
                kart.n(RuntimeField::DriftLifecycleB44),
                if boost { 0.5 } else { 0. }
            );
            assert_eq!(
                kart.n(RuntimeField::PhysicsState),
                if boost { 2. } else { 0. }
            );
        }
    }
}

#[test]
#[cfg(feature = "app-world")]
fn pending_gauge_can_fill_the_display_but_only_committed_charge_spends_a_bar() {
    for second in [-1., 6.] {
        let mut kart = fresh_kart();
        kart.values[kart_word::DRIFT_MAX_GAUGE] = 1000.;
        kart.values[kart_word::SPEED_SLOT_COUNT] = 2.;
        let first = kart_word::SPEED_SLOTS;
        kart.values[first] = 6.;
        kart.values[first + 1] = second;
        kart.set(RuntimeField::PendingGauge, 600.);
        kart.commit_gauge();
        kart.set(RuntimeField::PendingGauge, 400.);
        assert_eq!(kart.gauge_ratio(), 1.);
        assert!(!kart.mode_inventory());
        assert_eq!(kart.values[first + 1], second);
        kart.commit_gauge();
        assert!(kart.mode_inventory());
        assert_eq!(&kart.values[first..first + 2], &[6., 6.]);
        assert_eq!(kart.gauge_ratio(), 0.);
        // Making room later must not restore a bar lost to a full inventory.
        kart.remove_first_slot();
        assert!(!kart.mode_inventory());
        assert_eq!(&kart.values[first..first + 2], &[6., -1.]);
    }
}

#[cfg(test)]
mod team_gauge {
    use super::*;

    fn team_kart(lock_ms: f64) -> Kart {
        let mut kart = fresh_kart();
        kart.values[kart_word::LEGACY_TEAM_SLOT_LOCK_MS] = lock_ms;
        kart.values[kart_word::TEAM_BOOSTER] = 1.;
        kart.values[kart_word::EXTERNAL_TEAM_GAUGE] = 1.;
        kart.values[kart_word::SPEED_SLOT_COUNT] = 2.;
        kart.values[kart_word::SPEED_SLOTS] = 6.;
        kart.values[kart_word::SPEED_SLOTS + 1] = 7.;
        kart.set(RuntimeField::TeamGaugeTickMs, -1.);
        kart
    }

    #[test]
    fn direct_conversion_still_advances_received_team_targets() {
        let mut kart = team_kart(0.);
        kart.values[kart_word::TEAM_BOOSTER_DIRECT] = 1.;
        kart.values[kart_word::DRIFT_MAX_GAUGE] = 1.;
        kart.values[kart_word::TEAM_QUEUE_COUNT] = 1.;
        kart.values[kart_word::TEAM_QUEUE_FRONT] = 0.5;
        kart.set(RuntimeField::PendingGauge, 3.);
        kart.commit_gauge();
        assert_eq!(kart.n(RuntimeField::CommittedGauge), 1.);
        assert_eq!(kart.n(RuntimeField::TeamGaugeCharge), 0.);
        assert_eq!(kart.finish_frame(1000.), 0);
        assert_eq!(kart.values[kart_word::SPEED_SLOTS], 6.);
        kart.settle_direct_team_slots();
        assert_eq!(kart.values[kart_word::SLOT_DISABLED], 1.);
        assert_eq!(
            &kart.values[kart_word::SPEED_SLOTS..kart_word::SPEED_SLOTS + 2],
            &[14., 7.]
        );
        assert_eq!(kart.finish_frame(1100.), 0);
        assert_eq!(kart.values[kart_word::SLOT_DISABLED], 1.);
        kart.settle_direct_team_slots();
        assert_eq!(kart.values[kart_word::SLOT_DISABLED], 0.);
        assert!(kart.n(RuntimeField::TeamGaugeValue) > 0.);
    }

    #[test]
    fn a_direct_grant_does_not_shorten_an_active_team_window() {
        let mut kart = team_kart(0.);
        kart.values[kart_word::TEAM_BOOSTER_DIRECT] = 1.;
        kart.values[kart_word::DRIFT_MAX_GAUGE] = 1.;
        kart.values[kart_word::SPEED_SLOTS + 1] = -1.;
        kart.convert_team_slots(1000.);
        kart.values[kart_word::SPEED_SLOTS + 1] = 6.;
        kart.settle_direct_team_slots();
        assert_eq!(
            &kart.values[kart_word::SPEED_SLOTS..kart_word::SPEED_SLOTS + 2],
            &[14., 14.]
        );
        kart.finish_frame(1999.);
        kart.settle_direct_team_slots();
        assert_eq!(
            &kart.values[kart_word::SLOT_DISABLED..kart_word::SLOT_DISABLED + 2],
            &[1., 1.]
        );
        kart.finish_frame(2000.);
        assert_eq!(
            &kart.values[kart_word::SLOT_DISABLED..kart_word::SLOT_DISABLED + 2],
            &[0., 0.]
        );
    }

    #[test]
    #[cfg(feature = "app-world")]
    fn a_full_team_target_locks_a_personal_grant_from_the_same_frame() {
        use crate::app_runtime as core;

        let finish = |kart: &mut Kart, time| {
            kart.set(RuntimeField::CurrentUpdateMs, time);
            kart.finish_frame(time)
        };
        let mut world = bevy_ecs::world::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            substep::native::with_phase(|phase| {
                // Both targets settle on the same tick. Only the full one
                // starts the team animation, even on a direct-upgrade kart.
                for (direct, target, item, first_lock, next_lock) in [
                    (true, 0.96, 14., 1., 0.),
                    (false, 0.96, 6., 0., 0.),
                    (true, 1., 14., 1., 1.),
                    (false, 1., 14., 1., 1.),
                ] {
                    let kart = phase.kart_mut();
                    *kart = team_kart(0.);
                    kart.values[kart_word::SPEED_SLOTS..kart_word::SPEED_SLOTS + 2].fill(-1.);
                    kart.values[kart_word::TEAM_BOOSTER_DIRECT] = if direct { 1. } else { 0. };
                    let capacity = if direct { 1. } else { 1000. };
                    kart.values[kart_word::DRIFT_MAX_GAUGE] = capacity;
                    kart.values[kart_word::TEAM_QUEUE_COUNT] = 1.;
                    kart.values[kart_word::TEAM_QUEUE_FRONT] = f(target);
                    kart.values[kart_word::THROTTLE] = 1.;
                    for time in (1000..1560).step_by(16) {
                        assert_eq!(finish(phase.kart_mut(), f64::from(time)), 0);
                        assert!(!phase.refresh_inventory()?);
                    }
                    phase.kart_mut().set(RuntimeField::PendingGauge, capacity);
                    phase.commit_gauge();
                    assert_eq!(finish(phase.kart_mut(), 1560.), 1);
                    assert!(phase.refresh_inventory()?);
                    let kart = phase.kart_mut();
                    assert_eq!(kart.values[kart_word::SPEED_SLOTS], item);
                    assert_eq!(kart.values[kart_word::SLOT_DISABLED], first_lock);
                    assert_eq!(kart.flag(Flag::TeamGaugeFullPending), target == 1.);
                    assert_eq!(
                        kart.n(RuntimeField::TeamSlotWindowEndMs) > 1560.,
                        target == 1.
                    );
                    kart.values[kart_word::TEAM_QUEUE_COUNT] = 0.;
                    assert_eq!(finish(kart, 1576.), 0);
                    assert!(!phase.refresh_inventory()?);
                    assert_eq!(phase.kart_mut().values[kart_word::SLOT_DISABLED], next_lock);
                    assert_eq!(phase.normal_booster(false)?, u32::from(next_lock == 0.));
                }
                Ok(())
            })
            .unwrap();
        });
    }

    #[test]
    fn external_team_gauge_counts_raw_drift_even_with_a_full_personal_gauge() {
        let mut kart = team_kart(0.);
        kart.values[kart_word::DRIFT_MAX_GAUGE] = 1000.;
        kart.set(RuntimeField::CommittedGauge, 1000.);
        for pending in [600., 700.] {
            kart.set(RuntimeField::PendingGauge, pending);
            kart.retire_gauge(true);
        }
        assert_eq!(kart.n(RuntimeField::CommittedGauge), 1000.);
        assert_eq!(kart.n(RuntimeField::TeamGaugeCharge), 1300.);
    }

    #[test]
    fn full_target_waits_at_equality_then_converts_and_unlocks_by_edition() {
        for (legacy, cue_duration, release_delay) in
            [(1333., 1333., 1.), (1000., 1000., 1.), (0., 1000., 0.)]
        {
            let mut kart = team_kart(legacy);
            kart.values[kart_word::TEAM_QUEUE_COUNT] = 1.;
            kart.values[kart_word::TEAM_QUEUE_FRONT] = 1.;
            kart.set(RuntimeField::TeamGaugeValue, f(0.9));
            assert_eq!(kart.team_gauge(1000.), 0);
            assert_eq!(kart.team_gauge(2000.), 0);
            assert_eq!(kart.n(RuntimeField::TeamGaugeValue), 1.);
            assert_eq!(kart.values[kart_word::SPEED_SLOTS], 6.);

            assert_eq!(kart.team_gauge(2001.), 1);
            assert_eq!(kart.n(RuntimeField::TeamGaugeValue), 0.);
            assert_eq!(kart.n(RuntimeField::TeamGaugeTickMs), -1.);
            assert_eq!(kart.n(RuntimeField::TeamGaugeSettledAtMs), 2001.);
            assert!(kart.flag(Flag::TeamGaugeFullPending));
            assert_eq!(
                kart.values[kart_word::SPEED_SLOTS..kart_word::SPEED_SLOTS + 2],
                [14., 7.]
            );
            assert_eq!(
                kart.values[kart_word::SLOT_DISABLED..kart_word::SLOT_DISABLED + 2],
                [1., 0.]
            );

            let end = 2001. + cue_duration;
            assert_eq!(kart.n(RuntimeField::TeamSlotWindowEndMs), end);
            kart.team_slot_window(end + release_delay - 1.);
            assert_eq!(kart.values[kart_word::SLOT_DISABLED], 1.);
            kart.team_slot_window(end + release_delay);
            assert_eq!(kart.values[kart_word::SLOT_DISABLED], 0.);
            assert_eq!(kart.n(RuntimeField::TeamSlotWindowEndMs), 0.);
        }
    }

    #[test]
    fn consecutive_full_targets_restart_the_lock_on_existing_blue_boosters() {
        let mut kart = team_kart(0.);
        kart.values[kart_word::THROTTLE] = 1.;
        kart.values[kart_word::TEAM_BOOSTER_TIME] = 4000.;
        kart.values[kart_word::TEAM_QUEUE_COUNT] = 2.;
        kart.values[kart_word::TEAM_QUEUE_FRONT] = 1.;
        let mut settled = Vec::new();
        for time in (1000..3000).step_by(16) {
            if kart.finish_frame(time as f64) & 1 != 0 {
                kart.values[kart_word::TEAM_QUEUE_COUNT] -= 1.;
                settled.push(time);
                if settled.len() == 2 {
                    break;
                }
            }
        }
        assert_eq!(settled.len(), 2);
        assert!(settled[1] - settled[0] < 1000);
        kart.finish_frame(f64::from(settled[0] + 1000));
        assert_eq!(kart.normal_booster(false), 0);
        kart.finish_frame(f64::from(settled[1] + 1000));
        assert_eq!(kart.normal_booster(false), 1);
        assert_eq!(kart.n(RuntimeField::PhysicsState), 4.);
    }

    #[test]
    fn classic_slot_clock_wraps_and_runs_with_nonempty_slot_rows() {
        let mut kart = team_kart(1333.);
        let at = f64::from(u32::MAX) - 333.;
        kart.convert_team_slots(at);
        kart.team_slot_window(999.);
        assert_eq!(kart.values[kart_word::SLOT_DISABLED], 1.);
        kart.team_slot_window(1000.);
        assert_eq!(kart.values[kart_word::SLOT_DISABLED], 0.);

        kart.convert_team_slots(3000.);
        assert_eq!(kart.n(RuntimeField::TeamSlotWindowEndMs), 4333.);
        kart.team_slot_window(4334.);
        kart.values[kart_word::SPEED_SLOT_COUNT] = 0.;
        kart.convert_team_slots(5000.);
        assert_eq!(kart.n(RuntimeField::TeamSlotWindowEndMs), 0.);
    }
}

#[cfg(test)]
mod transform_slot_boost_blur {
    use super::*;
    use crate::boost_blur::BoostBlurTransition;

    fn boost_kart(animation_slot: f64) -> Kart {
        let mut kart = fresh_kart();
        kart.values[kart_word::MASS] = 100.0;
        kart.values[kart_word::THROTTLE] = 1.0;
        kart.values[kart_word::TRANSFORM_FORCE_FOLLOWS_ANIMATION] = 1.0;
        kart.values[kart_word::USE_TRANSFORM_BOOSTER] = 1.0;
        kart.values[kart_word::BOOST_ACCEL_FACTOR] = 1.0;
        kart.values[kart_word::TRANS_ACCEL_FACTOR] = 2.0;
        put(&mut kart.values, RIGHT, [1.0, 0.0, 0.0]);
        put(&mut kart.values, AVERAGE, [0.0, 1.0, 0.0]);
        put(&mut kart.values, VELOCITY, [0.0, 0.0, f(41.61)]);
        kart.set(RuntimeField::LiveForwardAccel, 2000.0);
        kart.set(RuntimeField::DriveScale, 1.0);
        kart.set(RuntimeField::DraftAccelerationScale, 1.0);
        kart.set(RuntimeField::PhysicsState, 3.0);
        kart.set(RuntimeField::AnimationSlot, animation_slot);
        kart
    }

    #[test]
    fn reverse_requires_more_than_two_tenths_of_a_second() {
        let mut kart = boost_kart(0.);
        kart.values[kart_word::THROTTLE] = 0.;
        kart.values[kart_word::REVERSE] = 1.;
        kart.values[kart_word::BACKWARD_ACCEL] = 1000.;
        put(&mut kart.values, VELOCITY, [0.; 3]);
        kart.set(RuntimeField::PhysicsState, 0.);
        // Mixed integer-millisecond steps land exactly on the f32 threshold.
        for (count, dt) in [(16, 0.002), (32, 0.001), (68, 0.002)] {
            for _ in 0..count {
                kart.longitudinal(f(dt));
            }
        }
        assert_eq!(kart.n(RuntimeField::ReverseAccumulator), f(0.2));
        assert_eq!(v(&kart.values, FORCE), [0.; 3]);
        kart.longitudinal(f(0.002));
        assert_eq!(v(&kart.values, FORCE), [0., 0., -1000.]);
    }

    #[test]
    fn modern_speed_force_requires_an_active_boost_and_excludes_drift_boost_from_transform() {
        for (state, slot, expected) in [
            (0., 2., 2000.),
            (1., 1., 3750.),
            (1., 2., 5000.),
            (2., 2., 4500.),
            (3., 1., 3000.),
            (3., 2., 4000.),
            (4., 4., 4000.),
            (10., 5., 5000.),
            (11., 6., 4000.),
            (12., 2., 2000.),
        ] {
            let mut kart = boost_kart(slot);
            kart.values[kart_word::TRANSFORM_FORCE_FOLLOWS_ANIMATION] = 0.;
            kart.values[kart_word::START_FORWARD_ACCEL_SPEED] = 2500.;
            kart.values[kart_word::BOOST_ACCEL_FACTOR] = 1.5;
            kart.values[kart_word::DRIFT_BOOST_MUL_ACCEL_FACTOR] = 1.5;
            kart.values[kart_word::DUAL_MUL_ACCEL_FACTOR] = 1.25;
            kart.set(RuntimeField::PhysicsState, state);
            kart.longitudinal(f(0.002));
            assert_eq!(
                v(&kart.values, FORCE),
                [0., 0., expected],
                "state={state} slot={slot}"
            );
        }
    }

    #[test]
    fn transform_slot_two_crosses_150_kmh_and_activates_boost_blur_same_frame() {
        // The longitudinal force, velocity integration and display-speed update
        // feed the boost-blur transition within the same frame.
        let dt = f(0.002);
        let run_slot = |animation_slot: f64| {
            let mut kart = boost_kart(animation_slot);
            let mut blur = BoostBlurTransition::default();

            // Prime frame t=1000 below 150 km/h so previous state is active boost (3).
            kart.finish_frame(1000.0);
            let pre_state = kart.values[kart_word::FINAL_PHYSICS_STATE] as u32;
            let pre_speed = kart.values[kart_word::FINAL_DISPLAY_SPEED];
            assert_eq!(pre_state, 3);
            assert!(pre_speed < 150.0);
            blur.advance(1000, pre_state, pre_speed, true);
            assert!(!blur.enabled);
            assert_eq!(blur.opacity(1000), None);

            // Next frame t=1016: longitudinal drive force -> velocity -> finish_frame -> blur.
            put(&mut kart.values, FORCE, [0.0; 3]);
            kart.longitudinal(dt);
            kart.velocity(dt);
            kart.finish_frame(1016.0);
            let state = kart.values[kart_word::FINAL_PHYSICS_STATE] as u32;
            let speed = kart.values[kart_word::FINAL_DISPLAY_SPEED];
            blur.advance(1016, state, speed, true);
            (speed, blur)
        };

        let (slot1_speed, mut slot1_blur) = run_slot(1.0);
        assert!(
            slot1_speed < 150.0,
            "slot 1 uses BOOST_ACCEL_FACTOR and stays below 150 km/h, got {slot1_speed}"
        );
        assert!(!slot1_blur.enabled);
        assert_eq!(slot1_blur.opacity(1016), None);

        let (slot2_speed, mut slot2_blur) = run_slot(2.0);
        assert!(
            slot2_speed > 150.0,
            "slot 2 uses TRANS_ACCEL_FACTOR and crosses 150 km/h on the same frame, got {slot2_speed}"
        );
        assert!(slot2_blur.enabled);
        assert_eq!(slot2_blur.opacity(1016), Some(0.0));
        assert_eq!(slot2_blur.opacity(1266), Some(0.5));

        // Active blur stays enabled at exact 150.0 km/h and exits strictly below 150.0.
        slot2_blur.advance(1266, 3, 150.0, true);
        assert!(slot2_blur.enabled);
        slot2_blur.advance(1266, 3, f32::from_bits(150_f32.to_bits() - 1) as f64, true);
        assert!(!slot2_blur.enabled);
        assert_eq!(slot2_blur.opacity(1516), None);
    }
}

#[test]
fn drag_separates_air_friction_from_ground_and_full_motion_resistance() {
    for (ground, full, friction, drag, surface, force) in [
        (false, false, 3., 0.75, 1., [-9., 0., -12.]),
        (true, false, 3., 0.75, 1., [-20.25, 0., -27.]),
        (false, true, 3., 0.75, 1., [-20.25, 0., -27.]),
        (true, false, 3., 0.75, 0., [-9., 0., -12.]),
        (true, false, 3., 0., 1., [-9., 0., -12.]),
        (true, false, 0., 0.75, 1., [-11.25, 0., -15.]),
    ] {
        let mut kart = fresh_kart();
        put(&mut kart.values, VELOCITY, [3., 0., 4.]);
        put(&mut kart.values, ANGULAR, [1., 0., -1.]);
        kart.values[GROUNDED] = if ground { 1. } else { 0. };
        kart.values[kart_word::AIR_FRICTION] = friction;
        kart.values[kart_word::SURFACE_DRAG] = surface;
        kart.set(RuntimeField::LiveDragFactor, drag);
        kart.set(RuntimeField::DragScale, 1.);
        kart.set(RuntimeField::CatchupDragScale, 1.);
        kart.drag(full);
        assert_eq!(v(&kart.values, FORCE), force);
        assert_eq!(v(&kart.values, TORQUE), [-friction, 0., friction]);
        kart.finish_frame(16.);
        assert_eq!(kart.values[kart_word::FINAL_DISPLAY_SPEED], 18.);
    }
}

#[test]
fn ordinary_boost_requires_throttle_and_an_unlocked_slot_and_consumes_once() {
    for (item, state, duration) in [(6., 3., 3100.), (14., 4., 4200.)] {
        let mut kart = fresh_kart();
        kart.values[kart_word::TEAM_BOOSTER] = 1.;
        kart.values[kart_word::NORMAL_BOOSTER_TIME] = 3100.;
        kart.values[kart_word::TEAM_BOOSTER_TIME] = 4200.;
        kart.values[kart_word::SPEED_SLOT_COUNT] = 2.;
        let first = kart_word::SPEED_SLOTS;
        kart.values[first..first + 2].fill(item);
        assert_eq!(kart.normal_booster(false), 0);
        kart.values[kart_word::THROTTLE] = 1.;
        kart.values[kart_word::SLOT_DISABLED] = 1.;
        assert_eq!(kart.normal_booster(false), 0);
        assert_eq!(&kart.values[first..first + 2], &[item, item]);
        kart.values[kart_word::SLOT_DISABLED] = 0.;
        assert_eq!(kart.normal_booster(false), 1);
        assert_eq!(kart.n(RuntimeField::PhysicsState), state);
        assert_eq!(kart.n(RuntimeField::StateRemainingMs), duration);
        assert_eq!(kart.normal_booster(false), 0);
        assert_eq!(&kart.values[first..first + 2], &[item, -1.]);
    }
}
