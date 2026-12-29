use openkart_race_host::{
    action,
    authority::{Authority, Limits},
    host::{
        inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
        TimedInputEdge,
    },
    session::Action,
    EquipmentItem, InputEdge, PreparedRace, RaceEquipmentSelection, RaceMode, RaceOptions, Region,
    SpeedGrade,
};

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn scheduled_launch_distinguishes_press_and_release_across_retries() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        let mut prepared = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            Region::Cn,
        )?;
        let mut session = prepared.session()?;
        session.begin()?;
        for down in [true, false] {
            for (at, inside) in [
                (2899, false),
                (2900, true),
                (3000, true),
                (3100, true),
                (3101, false),
            ] {
                session.restart(0.)?;
                // Establish the zero sample, then hold through the countdown
                // when testing release. Never pre-arm a launch.
                for t in (0..at - 10).step_by(20) {
                    let early = (!down && t == 100).then_some(InputEdge {
                        action: action::FORWARD,
                        down: true,
                    });
                    session.advance(f64::from(t), early.as_slice())?;
                }
                assert_eq!(session.last.booster_state, 0);
                // Cross both ends of the window within a frame. The event
                // timestamp, not the later observation, decides eligibility.
                let frame = session.advance_timed(
                    f64::from(at + 10),
                    &[TimedInputEdge {
                        action: action::FORWARD,
                        down,
                        event_at_ms: f64::from(at),
                    }],
                )?;
                let expected = inside && down;
                assert_eq!(
                    frame.booster_state,
                    u32::from(expected),
                    "{mode:?} down={down} at={at}"
                );
            }
        }
        session.restart(0.)?;
        for t in (0..=3000).step_by(20) {
            let press = (t == 3000).then_some(InputEdge {
                action: action::FORWARD,
                down: true,
            });
            session.advance(f64::from(t), press.as_slice())?;
        }
        assert_eq!(session.last.booster_state, 1);
        for (time, down, state) in [(3020., false, 0), (3040., true, 1)] {
            let frame = session.advance(
                time,
                &[InputEdge {
                    action: action::FORWARD,
                    down,
                }],
            )?;
            assert_eq!(frame.booster_state, state, "{mode:?} at {time}");
        }
        session.try_end()?;
    }
    Ok(())
}

fn field(
    karts: [&str; 2],
    grades: [SpeedGrade; 2],
    flying: [bool; 2],
) -> Result<Authority, String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let load = |seat: usize| {
        PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            karts[seat],
            "brodi",
            RaceOptions {
                mode: RaceMode::SpeedSolo,
                speed: grades[seat],
                ..RaceOptions::new(1)
            },
            Region::Cn,
            Some(RaceEquipmentSelection {
                flying_pet_id: flying[seat].then_some(EquipmentItem::Id(1)),
                ..Default::default()
            }),
        )
    };
    let id = RaceId(80);
    let roster = Roster::new(
        id,
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(15 + u64::from(slot)),
            })
            .collect(),
    )?;
    let mut a = load(0)?.authority_with_peers(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 12,
        },
        std::iter::once(load(1)),
    )?;
    let m = a.manifest().clone();
    a.begin_loading(0)?;
    for seat in m.roster.entries() {
        a.loaded(0, id, seat.participant, &m)?;
    }
    Ok(a)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn flying_pet_launch_follows_the_selected_seat_through_restore() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let grid = |pets| field(["waveX"; 2], [SpeedGrade::Standard; 2], pets);
    compare_seats(
        grid([false; 2])?,
        grid([true; 2])?,
        grid([false, true])?,
        true,
    )
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn mixed_karts_keep_their_own_launch_through_restore() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for speed in [SpeedGrade::S1, SpeedGrade::Standard] {
        let grid = |karts| field(karts, [speed; 2], [false; 2]);
        compare_seats(
            grid(["dragonSaberX"; 2])?,
            grid(["waveX"; 2])?,
            grid(["dragonSaberX", "waveX"])?,
            false,
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn mixed_grades_are_rejected_even_for_the_same_kart() {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let invalid = field(
        ["waveX"; 2],
        [SpeedGrade::Standard, SpeedGrade::S4],
        [false; 2],
    );
    assert_eq!(invalid.err().as_deref(), Some("Incompatible grid vehicle"));
}

fn compare_seats(
    mut stock: Authority,
    mut selected: Authority,
    mut mixed: Authority,
    with_pet: bool,
) -> Result<(), String> {
    for grid in [&mut stock, &mut selected, &mut mixed] {
        grid.advance(RaceId(80), 1, &[])?;
    }
    let starts = [
        stock.checkpoint()?,
        selected.checkpoint()?,
        mixed.checkpoint()?,
    ];
    // Drive one seat at a time so that contact and draft cannot change
    // the trajectory we compare with the two uniform grids.
    for moving in 0..2 {
        if moving == 1 {
            for (grid, start) in [&mut stock, &mut selected, &mut mixed]
                .into_iter()
                .zip(&starts)
            {
                grid.restore(start)?;
            }
        }
        let mut prev = Action::default();
        for tick in 1..291 {
            let next = Action {
                forward: tick >= 187,
                ..Default::default()
            };
            let batch = [1, 2].map(|seat| {
                let (next, prev) = if seat != moving as u64 + 1 {
                    (Action::default(), Action::default())
                } else {
                    (next, prev)
                };
                let mut buf = [InputEdge::default(); 8];
                StepInput::from_edges(
                    RaceId(80),
                    ParticipantId(seat),
                    tick,
                    tick,
                    next,
                    next.edges(prev, &mut buf),
                )
                .unwrap()
            });
            prev = next;
            let saved = (tick == 196).then(|| mixed.checkpoint()).transpose()?;
            for race in [&mut stock, &mut selected, &mut mixed] {
                race.advance(RaceId(80), tick + 1, &batch)?;
            }
            if let Some(saved) = saved {
                let expected = mixed.frames().to_vec();
                mixed.restore(&saved)?;
                mixed.advance(RaceId(80), tick + 1, &batch)?;
                assert_eq!(mixed.frames(), expected);
            }
            for (slot, refgrid) in [(0, &stock), (1, &selected)] {
                let car = mixed.frames()[slot];
                let base = refgrid.frames()[slot];
                assert_eq!(
                    (car.booster_state, car.velocity),
                    (base.booster_state, base.velocity),
                    "seat={slot} tick={tick}"
                );
            }
            if tick == 200 {
                assert_eq!(mixed.frames()[moving].booster_state, 1);
                assert_ne!(
                    stock.frames()[moving].velocity,
                    selected.frames()[moving].velocity
                );
                if with_pet {
                    assert!(selected.frames()[moving].speed_kmh > stock.frames()[moving].speed_kmh);
                }
            }
            if tick == 290 {
                assert_eq!(mixed.frames()[moving].booster_state, 0);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn legacy_engine_and_support_launch_times_stack_once_across_retry() -> Result<(), String> {
    check_legacy_launch(RaceMode::SpeedSolo, 7, 105)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn legacy_time_attack_slot_override_preserves_launch_bonus_on_retry() -> Result<(), String> {
    check_legacy_launch(RaceMode::TimeAttack, 12, 0)
}

fn check_legacy_launch(mode: RaceMode, support_id: u16, support_ms: i32) -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    // The engine adds 15 ms. The support kit affects duration or capacity.
    // A five-millisecond sample step resolves both deltas exactly.
    let mut stock_end = None;
    for (engine, support, extra_ms) in [
        (false, false, 0),
        (true, false, 15),
        (false, true, support_ms),
        (true, true, 15 + support_ms),
    ] {
        let mut selection = RaceEquipmentSelection {
            kart_item_id: Some(232),
            ..Default::default()
        };
        if engine || support {
            let parts = selection.plant_parts.get_or_insert_with(Default::default);
            parts.engine = engine.then_some(EquipmentItem::Id(3));
            parts.booster = support.then_some(EquipmentItem::Id(support_id));
        }
        let mut prepared = PreparedRace::load_with_equipment(
            data.as_ref(),
            "village_R01",
            "practiceR4",
            "bazzi",
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            Region::Cn,
            Some(selection),
        )?;
        let mut session = prepared.session()?;
        session.begin()?;
        for retry in [false, true] {
            if retry {
                session.restart(0.)?;
            }
            for t in (0..2980).step_by(20) {
                session.advance(f64::from(t), &[])?;
            }
            for t in (2980..3000).step_by(5) {
                session.advance(f64::from(t), &[])?;
            }
            assert_eq!(session.last.booster_state, 0);
            let mut end = None;
            for t in (3000..=4150).step_by(5) {
                let press = (t == 3000).then_some(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
                let frame = session.advance(f64::from(t), press.as_slice())?;
                if frame.booster_state == 0 {
                    end = Some(t);
                    break;
                }
                assert_eq!(frame.booster_state, 1);
            }
            let end = end.ok_or("launch never expired")?;
            if mode == RaceMode::TimeAttack {
                let capacity = if support { 3 } else { 2 };
                assert_eq!(session.last.slot_count, capacity);
                assert!(session.last.slots[..capacity as usize]
                    .iter()
                    .all(|&v| v == -1.));
                // Supply full gauge events, leaving inventory and overflow to the race.
                let maximum = session
                    .engine
                    .simulation_read(session.session, 1, 0, 0, 292, 1)
                    .unwrap();
                assert!(maximum[0] > 0.);
                for grant in 1..=4 {
                    session
                        .engine
                        .simulation_write(session.session, 1, 0, 0, 35, &maximum)
                        .unwrap();
                    let frame = session.advance(f64::from(end + 20 * grant), &[])?;
                    assert_eq!(
                        frame.slots.iter().filter(|&&v| v == 6.).count(),
                        (grant as usize).min(capacity as usize)
                    );
                }
                let frame = session.advance(
                    f64::from(end + 100),
                    &[InputEdge {
                        action: action::BOOST,
                        down: true,
                    }],
                )?;
                assert_eq!(frame.booster_state, 3);
                assert_eq!(
                    frame.slots.iter().filter(|&&v| v == 6.).count(),
                    capacity as usize - 1
                );
            }
            let stock = *stock_end.get_or_insert(end);
            assert!((3995..=4000).contains(&stock), "stock expiry {stock}");
            assert_eq!(
                end - stock,
                extra_ms,
                "engine={engine} support={support} retry={retry}"
            );
        }
        session.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn stationary_reset_counts_continuous_drive_input_strictly_past_two_seconds() -> Result<(), String>
{
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        let mut race = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            Region::Cn,
        )?;
        let mut session = race.session()?;
        session.begin()?;
        for (enabled, visible, penalize) in [
            (true, true, true),
            (true, false, true),
            (true, true, false),
            (true, false, false),
            (false, false, false),
        ] {
            session
                .engine
                .configure_wrong_way(session.session, session.race, enabled, visible, penalize)
                .map_err(|e| e.to_string())?;
            for interrupt in [false, true] {
                session.restart(0.)?;
                for t in (0..3200).step_by(20) {
                    let frame = session.advance(f64::from(t), &[])?;
                    assert!(!frame.reset_kart_action);
                }
                let mut prior = Action::default();
                let origin = if interrupt { 1010 } else { 0 };
                for elapsed in (0..=origin + 2010).step_by(10) {
                    // Short forward pulses keep braking from entering reverse.
                    // One drive input remains active except at the interruption.
                    let mut action = Action::default();
                    if !interrupt || elapsed != 1000 {
                        action.forward = elapsed % 60 == 0;
                        action.brake = !action.forward;
                    }
                    let mut buffer = [InputEdge::default(); 8];
                    let frame = session
                        .advance(f64::from(3200 + elapsed), action.edges(prior, &mut buffer))?;
                    prior = action;
                    assert!(
                        frame.speed_kmh <= 3.6,
                        "{mode:?} {elapsed} {}",
                        frame.speed_kmh
                    );
                    assert_eq!(
                        frame.reset_kart_action,
                        elapsed == origin + 2010,
                        "{mode:?} interrupt={interrupt} t={elapsed}"
                    );
                }
            }
        }
        session.try_end()?;
    }
    Ok(())
}

fn load(k: &str, speed: SpeedGrade, mode: RaceMode) -> Result<PreparedRace, String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    PreparedRace::load(
        data.as_ref(),
        "village_R01",
        k,
        "bazzi",
        RaceOptions {
            speed,
            mode,
            ..RaceOptions::new(1)
        },
        Region::Cn,
    )
}
#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn grades_keep_authored_and_missing_bodies_distinct() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for g in [
        SpeedGrade::S1,
        SpeedGrade::S2,
        SpeedGrade::S3,
        SpeedGrade::S4,
        SpeedGrade::Standard,
    ] {
        let b = g.baseline_json();
        for (k, delta, drag) in [
            ("dragonSaberX", 150., -0.08f32),
            ("waveX", 152., -0.08),
            ("rudolf8", 154., -0.083),
        ] {
            let mut s = load(k, g, RaceMode::TimeAttack)?.session()?;
            s.advance(0., &[])?;
            let mut read = |word| {
                s.engine
                    .simulation_read(s.session, 1, 0, 0, word, 1)
                    .unwrap()[0]
            };
            // Live force and drag are runtime words 40/41 after the 32-word header.
            let forward = read(32 + 40);
            let resistance = read(32 + 41);
            let launch = read(267);
            let gauge_capacity = read(292);
            assert_eq!(
                forward,
                b["forwardAccel"].as_f64().unwrap() + delta,
                "{k} {g:?}"
            );
            assert_eq!(
                resistance,
                f64::from(b["dragFactor"].as_f64().unwrap() as f32 + drag),
                "{k} {g:?}"
            );
            assert_eq!(gauge_capacity == 1., matches!(g, SpeedGrade::S4));
            if k == "waveX" {
                assert_eq!(launch, forward);
            } else {
                assert!(launch > forward);
            }
            s.try_end()?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn projected_instant_audio_follows_the_active_seat_until_depletion() -> Result<(), String> {
    use openkart_race_host::{AudioFrame, FrameObservation};
    let mut grid = field(["whiteKnightXUN"; 2], [SpeedGrade::Standard; 2], [false; 2])?;
    grid.advance(RaceId(80), 1, &[])?;
    let mut prev = Action::default();
    let obs = FrameObservation::default();
    for tick in 1..=1100 {
        let next = Action {
            forward: (187..600).contains(&tick),
            instant_boost: tick == 600,
            ..Default::default()
        };
        let mut buf = [InputEdge::default(); 8];
        let input = StepInput::from_edges(
            RaceId(80),
            ParticipantId(2),
            tick,
            tick,
            next,
            next.edges(prev, &mut buf),
        )?;
        prev = next;
        grid.advance(RaceId(80), tick + 1, &[input])?;
        let audio = |driver| AudioFrame::from_room_driver(&obs, 1, Some(driver));
        assert!(!audio(&grid.frames()[0]).exceed);
        let driver = &grid.frames()[1];
        let active = audio(driver).exceed;
        if tick < 600 {
            assert!(!active);
        } else if tick <= 601 {
            assert!(active, "tick {tick}");
            let mut legacy = driver.clone();
            legacy.motion = None;
            assert!(!audio(&legacy).exceed);
        } else if !active {
            return Ok(());
        }
    }
    Err("projected instant acceleration did not expire".into())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn sparse_launch_preserves_authored_slots_through_countdown() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for mode in [RaceMode::SpeedSolo, RaceMode::SpeedTeam] {
        let mut pack = PreparedRace::load(
            data.as_ref(),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            Region::Cn,
        )?;
        let mut sample = |slots: &[u8]| -> Result<Vec<_>, String> {
            let id = RaceId(101);
            let roster = Roster::new(
                id,
                slots
                    .iter()
                    .map(|&slot| Entry {
                        slot,
                        participant: ParticipantId(100 - u64::from(slot)),
                        vehicle: VehicleId(10 + u64::from(slot)),
                    })
                    .collect(),
            )?;
            let roster = if mode == RaceMode::SpeedTeam {
                roster.with_teams(slots.iter().map(|s| 1 + s % 2).collect())?
            } else {
                roster
            };
            let mut race = pack.authority(
                roster,
                Policy {
                    ahead: 2,
                    hold_steps: 1,
                },
                Limits {
                    loading_steps: 10,
                    first_finish_steps: None,
                    grace_steps: 4,
                    finish_steps: 12,
                },
            )?;
            let manifest = race.manifest().clone();
            race.begin_loading(0)?;
            for seat in manifest.roster.entries() {
                race.loaded(0, id, seat.participant, &manifest)?;
            }
            let mut positions = Vec::new();
            for tick in 1..=192 {
                race.advance(id, tick, &[])?;
                if tick == 1 && slots.len() == 8 {
                    let first = race.frames()[0];
                    for (slot, expected) in [(2, 2.), (4, 4.), (7, -8.)] {
                        let pos = race.frames()[slot].position;
                        let offset = (0..3)
                            .map(|i| (pos[i] - first.position[i]) * first.right[i])
                            .sum::<f64>();
                        assert!(
                            (offset - expected).abs() < 1e-3,
                            "{mode:?} slot={slot} offset={offset}"
                        );
                    }
                }
                if matches!(tick, 1 | 192) {
                    positions.push(race.frames().iter().map(|f| f.position).collect::<Vec<_>>());
                }
            }
            Ok(positions)
        };
        let full = sample(&[0, 1, 2, 3, 4, 5, 6, 7])?;
        let sparse = sample(&[2, 4, 7])?;
        for (all, three) in full.iter().zip(sparse) {
            assert_eq!(all.len(), 8);
            assert_ne!(all[0], all[2]);
            assert_ne!(all[4], all[7]);
            assert_eq!(three, [all[2], all[4], all[7]], "{mode:?}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn manual_launch_keeps_held_input_and_idle_time_attack_distinct() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for mode in [
        RaceMode::TimeAttack,
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
    ] {
        let mut prepared = load("solarAuto", SpeedGrade::Standard, mode)?;
        let mut session = prepared.session()?;
        session.begin()?;
        for initial in [Some(3000), Some(100), None] {
            // Only time attack supplies the idle control for this model.
            if initial.is_none() && mode != RaceMode::TimeAttack {
                continue;
            }
            session.restart(0.)?;
            for t in (0..=3060).step_by(20) {
                let press = (initial == Some(t)).then_some(InputEdge {
                    action: action::FORWARD,
                    down: true,
                });
                let f = session.advance(f64::from(t), press.as_slice())?;
                assert_eq!(
                    f.booster_state,
                    u32::from(initial == Some(3000) && t >= 3000),
                    "{mode:?} initial={initial:?} t={t}"
                );
            }
            assert_eq!(session.last.phase, 2);
        }
        session.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn ordinary_start_uses_only_the_normal_multiplier_before_transformation() -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    for kart in ["cotton_9th", "dragonSaberX"] {
        let mut race = load(kart, SpeedGrade::S4, RaceMode::TimeAttack)?;
        let mut session = race.session()?;
        session.begin()?;
        let mut speeds = [0.; 4];
        // Vary one admitted coefficient at a time. Keep the start force,
        // animation, input edge and simulation clock under the normal driver.
        for (speed, parameter) in speeds.iter_mut().zip([None, Some(268), Some(269), None]) {
            session.restart(0.)?;
            for t in (0..3000).step_by(20) {
                session.advance(f64::from(t), &[])?;
            }
            let coefficients = session
                .engine
                .simulation_read(session.session, 1, 0, 0, 268, 2)
                .unwrap();
            assert!(coefficients.iter().all(|&v| v > 0.));
            if let Some(word) = parameter {
                let value = coefficients[(word - 268) as usize];
                session
                    .engine
                    .simulation_write(session.session, 1, 0, 0, word, &[value * 0.75])
                    .unwrap();
            }
            session.advance(
                3000.,
                &[InputEdge {
                    action: action::FORWARD,
                    down: true,
                }],
            )?;
            for t in (3020..=3200).step_by(20) {
                let frame = session.advance(f64::from(t), &[])?;
                assert_eq!(frame.booster_state, 1);
                *speed = frame.speed_kmh;
            }
        }
        let [stock, transform, normal, retry] = speeds;
        assert_eq!(stock, transform, "{kart} {speeds:?}");
        assert!(stock > normal && normal > 0., "{kart} {speeds:?}");
        assert_eq!(stock, retry, "{kart} {speeds:?}");
        session.try_end()?;
    }
    Ok(())
}
