use super::{kart_word, DriverKernel, RuntimeField};
use crate::app_runtime::Kernel;
use crate::{
    app_runtime as core,
    race_driver::{Driver, HitRecoveryProfile, ItemReaction, RecoveryGrades, WaterEscape},
};
use crate::{kart::layout::Flag, race_driver::frame_word};
#[cfg(any(test, feature = "test-fixtures"))]
fn driver_test(run: impl FnOnce(&mut DriverKernel<'_, core::KernelParams<'_, '_>>)) {
    let mut world = bevy_ecs::world::World::new();
    core::in_world(&mut world, || {
        core::prepare();
        assert_eq!(crate::track::track_configure(1, 2, 0, 0, 0, 0), 0);
        core::buffer(1, 0, 0, 73, 1, Some(&[3.])).unwrap();
    });
    core::with_kernel(&mut world, |kernel| {
        let mut packet = [0.; 38];
        packet[18..21].fill(1.);
        packet[23..35].fill(1.);
        let mut driver = Driver::new_with(kernel, &packet, 0, None)?;
        run(&mut driver.with_kernel(kernel));
        Ok::<(), &'static str>(())
    })
    .unwrap();
}
fn check_hit_recovery(
    grade: f64,
    generation: HitRecoveryProfile,
    grades: RecoveryGrades,
    expected: bool,
) {
    driver_test(|d| {
        d.put(
            crate::race_driver::HIT_RECOVERY_PROFILE,
            &[generation as u8 as f64],
        )
        .unwrap();
        d.put(crate::race_driver::EXTENDED_RECOVERY, &[grade])
            .unwrap();
        let hit = ItemReaction::Hit {
            at: 1000,
            life_ms: 2000,
            motion: None,
            escape: None,
            spin: false,
            recovery: Some((0, grades)),
        };
        assert!(d.item_reaction(hit).unwrap().is_some());
        d.map_handlers(3000., false).unwrap();
        d.map_press(2, 3001.);
        d.put(kart_word::THROTTLE, &[1.]).unwrap();
        d.put(kart_word::GROUNDED, &[1.]).unwrap();
        d.map_handlers(3002., false).unwrap();
        assert_eq!(d.flag(Flag::ItemRecoveryBoost).unwrap(), expected);
        if expected {
            let remaining = RuntimeField::StateRemainingMs.word();
            assert_eq!(d.values(remaining, 1).unwrap()[0], 1000.);
            d.set_flag(Flag::ItemRecoveryBoost, false).unwrap();
            d.map_handlers(3003., false).unwrap();
            assert!(!d.flag(Flag::ItemRecoveryBoost).unwrap());
        }
    });
}
#[test]
fn rocket_recovery_base() {
    check_hit_recovery(
        0.,
        HitRecoveryProfile::Late,
        RecoveryGrades::uniform(0),
        true,
    );
}
#[test]
fn water_recovery_base() {
    check_hit_recovery(
        0.,
        HitRecoveryProfile::Late,
        RecoveryGrades::uniform(1),
        false,
    );
}
#[test]
fn water_recovery_extended() {
    check_hit_recovery(
        1.,
        HitRecoveryProfile::Late,
        RecoveryGrades::uniform(1),
        true,
    );
}
#[test]
fn water_recovery_more() {
    check_hit_recovery(
        2.,
        HitRecoveryProfile::Late,
        RecoveryGrades::uniform(1),
        true,
    );
}
const SPECIAL: RecoveryGrades = RecoveryGrades {
    early: Some(1),
    mid: None,
    late: Some(2),
};
#[test]
fn bomb_recovery_early_extended() {
    check_hit_recovery(1., HitRecoveryProfile::EarlyExtended, SPECIAL, true);
}
#[test]
fn bomb_recovery_early_base() {
    check_hit_recovery(0., HitRecoveryProfile::Early, SPECIAL, false);
}
#[test]
fn bomb_recovery_mid_without_window() {
    check_hit_recovery(1., HitRecoveryProfile::MidExtended, SPECIAL, false);
}
#[test]
fn bomb_recovery_base() {
    check_hit_recovery(0., HitRecoveryProfile::Late, SPECIAL, false);
}
#[test]
fn bomb_recovery_extended() {
    check_hit_recovery(1., HitRecoveryProfile::Late, SPECIAL, false);
}
#[test]
fn bomb_recovery_more() {
    check_hit_recovery(2., HitRecoveryProfile::Late, SPECIAL, true);
}

#[test]
fn manual_and_natural_water_release_keep_the_same_single_boost_gate() {
    driver_test(|d| {
        let mut at = 5000;
        for (id, duration, presses, delay, required) in [
            (4, 1000, 7, 500, 1),
            (9, 2000, 11, 1000, 1),
            (47, 2000, 11, 1000, 1),
            (118, 1500, 7, 750, 2),
            (119, 1000, 7, 500, 2),
            (121, 1000, 11, 750, 2),
        ] {
            for grade in 0..=2 {
                d.put(crate::race_driver::EXTENDED_RECOVERY, &[f64::from(grade)])
                    .unwrap();
                for count in [presses - 1, presses] {
                    let hit = ItemReaction::Hit {
                        at,
                        life_ms: duration,
                        motion: None,
                        spin: false,
                        escape: WaterEscape::for_item(id),
                        recovery: Some((
                            if id == 119 { 2000 } else { 0 },
                            RecoveryGrades {
                                early: None,
                                mid: None,
                                late: Some(required),
                            },
                        )),
                    };
                    assert!(d.item_reaction(hit).unwrap().is_some());
                    for i in 0..count {
                        d.map_press(i % 2, f64::from(at + i));
                    }
                    let release = f64::from(at + if count == presses { delay } else { duration });
                    d.map_press(2, release - 1.);
                    d.put(kart_word::THROTTLE, &[1.]).unwrap();
                    d.map_handlers(release - 1., false).unwrap();
                    assert!(d.item_stunned(), "{id} after {count} presses");
                    d.map_handlers(release, false).unwrap();
                    assert!(!d.item_stunned(), "{id} after {count} presses");
                    assert_eq!(d.driver.reactions.recovery.active(), grade >= required);
                    d.put(kart_word::GROUNDED, &[1.]).unwrap();
                    d.map_handlers(release + 10., false).unwrap();
                    assert_eq!(
                        d.flag(Flag::ItemRecoveryBoost).unwrap(),
                        grade >= required,
                        "{id} grade {grade} after {count} presses"
                    );
                    // Clear only the output. Held throttle must not request a second boost.
                    d.set_flag(Flag::ItemRecoveryBoost, false).unwrap();
                    d.map_handlers(release + 11., false).unwrap();
                    assert!(!d.flag(Flag::ItemRecoveryBoost).unwrap());
                    assert!(!d.driver.reactions.recovery.active());
                    at += 5000;
                }
            }
        }
    });
}

#[test]
fn water_escape_needs_both_the_press_count_and_the_delay() {
    driver_test(|d| {
        for (escape, presses, duration, delay) in [
            (WaterEscape::for_item(120).unwrap(), 7, 1000, 500),
            (WaterEscape::Bomb, 11, 2000, 1000),
            (WaterEscape::Coke, 11, 2000, 1250),
            (WaterEscape::for_item(121).unwrap(), 11, 1000, 750),
        ] {
            let command = ItemReaction::Hit {
                at: 1000,
                life_ms: duration,
                motion: None,
                escape: Some(escape),
                spin: false,
                recovery: Some((0, RecoveryGrades::uniform(0))),
            };
            assert!(d.item_reaction(command).unwrap().is_some());
            assert!(d.item_reaction(command).unwrap().is_none());
            assert!(d.flag(Flag::FullPhysicsBypass).unwrap());
            assert_eq!(d.story_interaction(), (true, false));
            d.map_press(0, 999.);
            for i in 1..presses {
                d.map_press(i % 2, 1000. + f64::from(i));
            }
            let earliest = 1000. + f64::from(delay);
            d.map_handlers(earliest, false).unwrap();
            assert!(d.item_stunned());
            d.map_press(0, earliest);
            d.map_handlers(earliest + 1., false).unwrap();
            assert!(!d.item_stunned());
            assert!(!d.flag(Flag::FullPhysicsBypass).unwrap());
            assert_eq!(d.story_interaction(), (true, true));
            d.map_press(2, earliest + 2.);
            d.put(kart_word::THROTTLE, &[1.]).unwrap();
            d.put(kart_word::GROUNDED, &[1.]).unwrap();
            d.map_handlers(earliest + 3., false).unwrap();
            assert!(d.flag(Flag::ItemRecoveryBoost).unwrap());

            assert!(d
                .item_reaction(ItemReaction::Hit {
                    at: 4000,
                    life_ms: duration,
                    motion: None,
                    spin: false,
                    escape: Some(escape),
                    recovery: None,
                })
                .unwrap()
                .is_some());
            for i in 0..presses {
                d.map_press(i % 2, 4000. + f64::from(i));
            }
            d.map_handlers(3999. + f64::from(delay), false).unwrap();
            assert!(d.item_stunned());
            d.map_handlers(4000. + f64::from(delay), false).unwrap();
            assert!(!d.item_stunned());
        }
    });
}
// The fixture owns one App World per test thread.
fn check_water_angel(release: f64, press: f64, landing: f64, expected: bool) {
    driver_test(|d| {
        d.put(crate::race_driver::EXTENDED_RECOVERY, &[1.]).unwrap();
        let hit = ItemReaction::Hit {
            at: 1000,
            life_ms: 600,
            motion: None,
            spin: false,
            escape: None,
            recovery: Some((
                1400,
                RecoveryGrades {
                    early: None,
                    mid: None,
                    late: Some(1),
                },
            )),
        };
        assert!(d.item_reaction(hit).unwrap().is_some());
        d.put(kart_word::GROUNDED, &[0.]).unwrap();
        d.map_handlers(1599., false).unwrap();
        assert!(d.item_stunned());
        d.map_handlers(release, false).unwrap();
        assert!(!d.item_stunned());
        assert!(!d.flag(Flag::FullPhysicsBypass).unwrap());
        d.map_press(2, press);
        d.put(kart_word::THROTTLE, &[1.]).unwrap();
        if press < landing {
            d.map_handlers(press, false).unwrap();
            assert!(!d.flag(Flag::ItemRecoveryBoost).unwrap());
            assert!(d.driver.reactions.recovery.active());
        }
        d.put(kart_word::GROUNDED, &[1.]).unwrap();
        d.map_handlers(landing, false).unwrap();
        assert_eq!(
            d.flag(Flag::ItemRecoveryBoost).unwrap(),
            expected,
            "release={release}, landing={landing}"
        );
        assert!(!d.driver.reactions.recovery.active());
        d.set_flag(Flag::ItemRecoveryBoost, false).unwrap();
        d.map_handlers(landing + 1., false).unwrap();
        assert!(!d.flag(Flag::ItemRecoveryBoost).unwrap());
    });
}

#[test]
fn water_angel_held_throttle_boosts_once_before_expiry() {
    check_water_angel(1600., 2998., 2999., true);
}

#[test]
fn water_angel_held_throttle_boosts_once_at_expiry() {
    check_water_angel(1600., 2998., 3000., true);
}

#[test]
fn water_angel_held_throttle_cannot_backdate_late_ground_contact() {
    check_water_angel(1600., 2998., 3001., false);
}

#[test]
fn water_angel_releases_control_without_extending_the_landing_window() {
    check_water_angel(1608., 3000., 3000., true);
}

#[test]
fn water_angel_rejects_landing_one_millisecond_after_expiry() {
    check_water_angel(1608., 3001., 3001., false);
}

#[test]
fn water_angel_cannot_restart_recovery_after_skipping_the_whole_window() {
    check_water_angel(3100., 3101., 3101., false);
}

#[test]
fn water_recovery_checks_the_final_tick_then_retires() {
    driver_test(|d| {
        d.put(crate::race_driver::EXTENDED_RECOVERY, &[2.]).unwrap();
        for (press, tick, grounded, expected) in [
            (7999., 7999., true, true),
            (8000., 8000., true, true),
            (8001., 8001., true, false),
            (8000., 8000., false, false),
            (7999., 8001., true, true),
            (7999., 8001., false, false),
        ] {
            d.set_flag(Flag::ItemRecoveryBoost, false).unwrap();
            let hit = ItemReaction::Hit {
                at: 5000,
                life_ms: 1000,
                motion: None,
                escape: Some(WaterEscape::Fly),
                spin: false,
                recovery: Some((
                    2000,
                    RecoveryGrades {
                        early: None,
                        mid: None,
                        late: Some(2),
                    },
                )),
            };
            assert!(d.item_reaction(hit).unwrap().is_some());
            d.map_handlers(6000., false).unwrap();
            if grounded {
                d.put(kart_word::GROUNDED, &[1.]).unwrap();
            }
            d.map_handlers(6500., false).unwrap();
            d.map_press(2, press);
            d.put(kart_word::THROTTLE, &[1.]).unwrap();
            if tick > 8000. {
                d.put(kart_word::GROUNDED, &[1.]).unwrap();
            }
            d.map_handlers(tick, false).unwrap();
            assert_eq!(
                d.flag(Flag::ItemRecoveryBoost).unwrap(),
                expected,
                "press={press}, tick={tick}, grounded={grounded}"
            );
            assert!(!d.driver.reactions.recovery.active());
        }
    });
}

#[test]
fn repeated_reversals_preserve_deadlines_in_the_driver_snapshot() {
    driver_test(|d| {
        for (until, longitudinal) in [(3000, false), (2000, false), (5000, true)] {
            d.item_reaction(ItemReaction::Reverse {
                until,
                longitudinal,
            })
            .unwrap();
        }
        let saved = d.driver.clone();
        assert_eq!(saved.item_reversal(2999.), [true, true]);
        assert_eq!(saved.item_reversal(3000.), [false, true]);
        assert_eq!(saved.item_reversal(5000.), [false, false]);
    });
}

#[test]
fn magnet_adds_force_across_substeps_and_clears_after_the_frame() {
    driver_test(|d| {
        d.put(kart_word::MASS, &[100.]).unwrap();
        d.put(kart_word::SPEED_SLOT_COUNT, &[2.]).unwrap();
        for initial in [[40., 0., 90.], [0.; 3]] {
            d.put(kart_word::VELOCITY, &initial).unwrap();
            let force = core::magnet_force([0.; 3], [0., 0., 5.]);
            d.item_reaction(ItemReaction::Pull { force }).unwrap();
            d.kernel
                .physics(|p| {
                    assert_eq!(p.velocity(), initial);
                    for _ in 0..8 {
                        p.values_mut()[kart_word::FORCE..kart_word::FORCE + 3].fill(0.);
                        p.kart_mut().velocity(0.002);
                    }
                    let v = p.velocity();
                    assert_eq!(v[0], initial[0]);
                    assert!((v[2] - initial[2] - 0.64).abs() < 0.0001);
                    p.kart_mut().finish_frame(16.);
                    assert_eq!(
                        &p.values()[kart_word::EXTRA..kart_word::EXTRA + 3],
                        &[0.; 3]
                    );
                    p.values_mut()[kart_word::FORCE..kart_word::FORCE + 3].fill(0.);
                    p.kart_mut().velocity(0.002);
                    assert_eq!(p.velocity(), v);
                    Ok(())
                })
                .unwrap();
        }
    });
}

#[test]
fn snowman_quadruples_coasting_drag_and_releases_before_ufo() {
    driver_test(|d| {
        let coast = |d: &mut DriverKernel<'_, core::KernelParams<'_, '_>>| {
            d.kernel
                .physics(|p| {
                    let a = p.values_mut();
                    a[kart_word::MASS] = 100.;
                    a[kart_word::SURFACE_DRAG] = 1.;
                    a[RuntimeField::DragScale.word()] = 1.;
                    a[RuntimeField::CatchupDragScale.word()] = 1.;
                    a[kart_word::FORCE..kart_word::FORCE + 3].fill(0.);
                    p.set_velocity([0., 0., 20.]);
                    let kart = p.kart_mut();
                    kart.drag(true);
                    kart.velocity(0.002);
                    Ok(p.velocity()[2])
                })
                .unwrap()
        };
        let normal = coast(d);
        d.item_reaction(ItemReaction::Shrink { until: 2000 })
            .unwrap();
        let snow = coast(d);
        assert!((20. - snow - 4. * (20. - normal)).abs() < 0.00001);
        d.item_reaction(ItemReaction::Drag {
            until: 3000,
            ufo: true,
        })
        .unwrap();
        let drag = RuntimeField::LiveDragFactor.word();
        assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
        d.map_handlers(2000., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
        d.item_reaction(ItemReaction::ClearUfo).unwrap();
        assert_eq!(coast(d), normal);
        d.item_reaction(ItemReaction::Shrink { until: 5000 })
            .unwrap();
        d.restart().unwrap();
        assert_eq!(coast(d), normal);
        assert_eq!(d.collision_scale(), [1.; 3]);
    });
}

#[test]
fn area_ufo_refreshes_only_the_contact_factor() {
    driver_test(|d| {
        let drag = RuntimeField::LiveDragFactor.word();
        let brake = RuntimeField::ItemBrakeUntilSpeed.word();
        d.item_reaction(ItemReaction::Drag {
            until: 4000,
            ufo: true,
        })
        .unwrap();
        for until in [1000, 1500] {
            d.item_reaction(ItemReaction::AreaUfo { until }).unwrap();
            assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
            assert!((d.values(brake, 1).unwrap()[0] - 60. / 3.6).abs() < 1e-5);
        }
        d.map_handlers(1100., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
        d.map_handlers(1500., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
        d.item_reaction(ItemReaction::AreaUfo { until: 2500 })
            .unwrap();
        d.item_reaction(ItemReaction::ClearUfo).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
        d.map_handlers(2500., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 3.);
    });
}

fn check_staggered_ufo_drag(clear: bool) {
    driver_test(|d| {
        let drag = RuntimeField::LiveDragFactor.word();
        for (until, ufo) in [(4000, false), (1701, true), (2101, true)] {
            d.item_reaction(ItemReaction::Drag { until, ufo }).unwrap();
        }
        d.map_handlers(1700., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 192.);
        if clear {
            d.item_reaction(ItemReaction::ClearUfo).unwrap();
        }
        d.map_handlers(1701., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], if clear { 12. } else { 48. });
        d.map_handlers(2101., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
        d.map_handlers(4000., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 3.);
    });
}

#[test]
fn staggered_ufo_drag_expires_independently() {
    check_staggered_ufo_drag(false);
}

#[test]
fn emp_clears_both_ufos_but_preserves_other_drag() {
    check_staggered_ufo_drag(true);
}

#[test]
fn drag_and_shrink_have_independent_deadlines() {
    driver_test(|d| {
        let drag = RuntimeField::LiveDragFactor.word();
        d.item_reaction(ItemReaction::Drag {
            until: 2000,
            ufo: true,
        })
        .unwrap();
        d.item_reaction(ItemReaction::Drag {
            until: 3000,
            ufo: false,
        })
        .unwrap();
        d.item_reaction(ItemReaction::Shrink { until: 2500 })
            .unwrap();
        d.item_reaction(ItemReaction::LockdownDrag(Some(4000)))
            .unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 768.);
        d.item_reaction(ItemReaction::LockdownDrag(None)).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 192.);
        assert_eq!(d.collision_scale(), [0.5; 3]);
        assert!(!d.item_stunned());
        d.item_reaction(ItemReaction::ClearUfo).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
        d.map_handlers(2000., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 48.);
        assert_eq!(d.collision_scale(), [0.5; 3]);
        d.map_handlers(2500., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 12.);
        assert_eq!(
            &d.packet.as_wire()[frame_word::TARGET_SCALE..frame_word::START_SCALE],
            &[1.; 3]
        );
        d.map_handlers(3000., false).unwrap();
        assert_eq!(d.values(drag, 1).unwrap()[0], 3.);
    });
}

#[test]
fn sirens_replace_boost_with_state_eight_without_using_a_charger() {
    driver_test(|d| {
        let state = RuntimeField::PhysicsState.word();
        d.put(kart_word::THROTTLE, &[0.]).unwrap();
        d.put(state, &[3., 777.]).unwrap();
        d.item_reaction(ItemReaction::SirenBoost { life_ms: 2000 })
            .unwrap();
        assert_eq!(d.values(state, 2).unwrap(), [3., 777.]);
        for (life_ms, throttle) in [(3000, 1.), (2000, -1.)] {
            d.put(kart_word::THROTTLE, &[throttle]).unwrap();
            d.item_reaction(ItemReaction::SirenBoost { life_ms })
                .unwrap();
            assert_eq!(d.values(state, 2).unwrap(), [8., f64::from(life_ms)]);
            for counter in [
                RuntimeField::ResultBoosterCount,
                RuntimeField::ChargerBoosterUses,
            ] {
                assert_eq!(d.values(counter.word(), 1).unwrap(), [0.]);
            }
        }
    });
}

#[test]
fn super_shield_boost_requires_throttle_and_an_available_state() {
    driver_test(|d| {
        let state = RuntimeField::PhysicsState.word();
        for (previous, throttle, allowed) in [
            (0., 0., false),
            (0., -1., false),
            (1., 1., false),
            (2., 1., false),
            (3., 1., false),
            (8., 1., false),
            (11., 1., false),
            (12., 1., true),
            (13., 1., false),
            (16., 1., false),
            (17., 1., true),
            (0., 0.25, true),
        ] {
            d.put(kart_word::THROTTLE, &[throttle]).unwrap();
            d.put(state, &[previous, 777.]).unwrap();
            d.item_reaction(ItemReaction::SuperShieldBoost { life_ms: 3000 })
                .unwrap();
            let expected = if allowed {
                [8., 3000.]
            } else {
                [previous, 777.]
            };
            assert_eq!(
                d.values(state, 2).unwrap(),
                expected,
                "{previous} {throttle}"
            );
            for counter in [
                RuntimeField::ResultBoosterCount,
                RuntimeField::ChargerBoosterUses,
            ] {
                assert_eq!(d.values(counter.word(), 1).unwrap(), [0.]);
            }
        }
    });
}
