//! Exercise queue delivery through a committed field, without injecting gauge state.
use openkart_race_host::{
    authority::{Authority, Limits},
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::Action,
    GridPack, InputEdge, PreparedRace, RaceEquipmentSelection, RaceMode, RaceOptions, Region,
    SpeedGrade, TICK_MS,
};

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn a_drift_publishes_to_teammates_before_their_gauges_advance() -> Result<(), String> {
    exercise_gauge(SpeedGrade::Standard, false)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn s4_upgrades_locally_without_contributing_to_the_team_pool() -> Result<(), String> {
    exercise_gauge(SpeedGrade::S4, true)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn infinite_speed_upgrades_locally_without_contributing_to_the_team_pool() -> Result<(), String> {
    exercise_gauge(SpeedGrade::Infinite, true)
}

fn loaded_field(speed: SpeedGrade, mode: RaceMode) -> Result<(RaceId, Authority), String> {
    field_with_kart(speed, mode, "dragonSaberX")
}

fn field_with_kart(
    speed: SpeedGrade,
    mode: RaceMode,
    kart: &str,
) -> Result<(RaceId, Authority), String> {
    configured_field(speed, mode, kart, None)
}

fn configured_field(
    speed: SpeedGrade,
    mode: RaceMode,
    kart: &str,
    equipment: Option<openkart_race_host::RaceEquipmentSelection>,
) -> Result<(RaceId, Authority), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut pack = PreparedRace::load_with_equipment(
        data.as_ref(),
        "desert_I01",
        kart,
        "bazzi",
        RaceOptions {
            speed,
            mode,
            ..RaceOptions::new(3)
        },
        Region::Cn,
        equipment,
    )?;
    let id = RaceId(42);
    let entries = (0..3)
        .map(|slot| Entry {
            slot,
            participant: ParticipantId(u64::from(slot) + 1),
            vehicle: VehicleId(20 - u64::from(slot)),
        })
        .collect();
    let mut roster = Roster::new(id, entries)?;
    if mode == RaceMode::SpeedTeam {
        roster = roster.with_teams(vec![2, 1, 2])?;
    }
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

    Ok((id, race))
}

fn drive(
    race: &mut Authority,
    id: RaceId,
    step: u64,
    previous: &mut Action,
    action: Action,
    tap: bool,
) -> Result<(), String> {
    let mut buffer = [InputEdge::default(); 8];
    let mut edges = action.edges(*previous, &mut buffer).to_vec();
    if tap {
        edges.extend([true, false].map(|down| InputEdge {
            action: openkart_race_host::action::BOOST,
            down,
        }));
    }
    let mut batch = vec![StepInput::from_edges(
        id,
        ParticipantId(1),
        step,
        step,
        action,
        &edges,
    )?];
    for participant in [2, 3] {
        batch.push(StepInput::from_edges(
            id,
            ParticipantId(participant),
            step,
            step,
            Action::default(),
            &[],
        )?);
    }
    *previous = action;
    race.advance(id, step + 1, &batch)
}

fn exercise_gauge(speed: SpeedGrade, direct: bool) -> Result<(), String> {
    let (id, mut race) = loaded_field(speed, RaceMode::SpeedTeam)?;
    // Publication happens after physics. The next frame sets the queue clock,
    // then increments accumulate from that same origin at +16, +32 and +48 ms.
    assert_eq!(TICK_MS, 16);
    let expected = [0., 0., 0.0016000001_f32, 0.0048000002, 0.0096000005];
    let mut published = None;
    let mut conversion = Vec::new();
    let mut previous = Action::default();
    for step in 0..400 {
        let action = Action {
            forward: step > 0,
            left: (250..290).contains(&step),
            drift: (250..275).contains(&step),
            right: (290..314).contains(&step),
            ..Action::default()
        };
        // Tap immediately after the first grant, then tap again the next
        // frame. Only the second press can consume the upgraded slot.
        let tap = matches!(conversion.len(), 1 | 2);
        drive(&mut race, id, step, &mut previous, action, tap)?;
        let pools = race.team_nitro_pools().unwrap();
        let frames = race.frames();
        assert_eq!(pools[0], 0.);
        assert_eq!(frames[1].team_nitro, Some(Default::default()));
        assert_eq!(frames[0].team_nitro, frames[2].team_nitro);
        let ratio = frames[2].team_nitro.unwrap().ratio;
        if direct {
            assert_eq!(pools[1], 0., "{speed:?} on step {step}");
            assert_eq!(ratio, 0.);
            let car = frames[0];
            if conversion.len() < 3 && (!conversion.is_empty() || car.slots[0] != -1.) {
                conversion.push((car.slots[0], car.slot_disabled[0], car.booster_state));
            }
            assert!(!frames[2].slots.contains(&14.));
            continue;
        }
        if pools[1] == 0. && published.is_none() {
            assert_eq!(ratio, 0.);
            continue;
        }
        let elapsed = (step - *published.get_or_insert(step)) as usize;
        assert_eq!(ratio, f64::from(expected[elapsed]), "frame {elapsed}");
        if elapsed + 1 == expected.len() {
            return Ok(());
        }
    }
    if direct {
        assert_eq!(
            conversion,
            [(14., true, 0), (14., false, 0), (-1., false, 4)],
            "{speed:?} grant, locked tap, unlocked tap"
        );
        return Ok(());
    }
    Err(format!(
        "No team gauge sequence after the drift for {speed:?}"
    ))
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn ordinary_and_team_boosts_block_reuse_through_the_expiring_tick() -> Result<(), String> {
    // The selected CN kart adds 65 ms to ordinary boosts and subtracts
    // 100 ms from team boosts. Only the latter ends on a tick boundary.
    check_durations("dragonSaberX", 3065, 4400)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn explicit_zero_duration_adjustments_keep_distinct_team_and_solo_times() -> Result<(), String> {
    for kart in ["monster12", "monster13", "monster15"] {
        check_durations(kart, 3000, 4500)?;
    }
    Ok(())
}

fn check_durations(kart: &str, normal: u64, team: u64) -> Result<(), String> {
    for (mode, item, state, duration_ms) in [
        (RaceMode::SpeedSolo, 6., 3, normal),
        (RaceMode::SpeedTeam, 14., 4, team),
    ] {
        let (id, mut race) = field_with_kart(SpeedGrade::S4, mode, kart)?;
        let ticks = duration_ms.div_ceil(TICK_MS as u64);
        let mut previous = Action::default();
        let mut ready = None;
        let mut reused = false;
        for step in 0..750_u64 {
            let age = ready.map_or(0, |origin| step - origin);
            let tap = age == 1 || age == 2 || age == ticks || age == ticks + 1;
            // Two short drifts fill both slots through the race gauge.
            let steer = (250..410).contains(&step) && ready.is_none();
            let phase = step.saturating_sub(250) % 80;
            let action = Action {
                forward: step > 0,
                left: steer && phase < 15,
                drift: steer && phase < 11,
                right: steer && (15..35).contains(&phase),
                ..Action::default()
            };
            drive(&mut race, id, step, &mut previous, action, tap)?;
            let car = race.frames()[0];
            if ready.is_none() {
                if car.slots[..2] == [item, item]
                    && car.slot_disabled[..2] == [false, false]
                    && car.booster_state == 0
                {
                    ready = Some(step);
                }
                continue;
            }
            if age <= ticks {
                assert_eq!(car.result_booster_count, 1, "{kart} {mode:?} tick {age}");
                assert_eq!(car.slots[..2], [item, -1.], "{kart} {mode:?} tick {age}");
                if age == ticks {
                    assert_eq!(car.booster_state, 0, "{mode:?} expiry");
                } else if age == 1 {
                    assert_eq!(car.booster_state, state);
                } else {
                    // A secondary burst can temporarily replace the base state.
                    assert_ne!(car.booster_state, 0, "{kart} {mode:?} tick {age}");
                }
            } else {
                assert_eq!(car.slots[..2], [-1., -1.]);
                assert_eq!(car.result_booster_count, 2);
                assert_eq!(car.booster_state, state);
                reused = true;
                break;
            }
        }
        assert!(reused, "{kart} {mode:?} did not consume both earned boosts");
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn factory_durations_apply_only_to_the_consumed_booster_kind() -> Result<(), String> {
    // On this kart the stock durations are 2930 and 4300 ms. Group 4 adds
    // 250 ms to team nitro, group 5 adds 190 ms to ordinary nitro.
    for speed in [SpeedGrade::S4, SpeedGrade::Infinite] {
        for (mode, item, state, enchants, duration_ms) in [
            (RaceMode::SpeedSolo, 6., 3, &[][..], 2930_u64),
            (RaceMode::SpeedTeam, 14., 4, &[][..], 4300),
            (RaceMode::SpeedSolo, 6., 3, &[503][..], 3120),
            (RaceMode::SpeedTeam, 14., 4, &[403][..], 4550),
            (RaceMode::SpeedSolo, 6., 3, &[403][..], 2930_u64),
            (RaceMode::SpeedTeam, 14., 4, &[503][..], 4300),
            (RaceMode::SpeedSolo, 6., 3, &[403, 503][..], 3120),
            (RaceMode::SpeedTeam, 14., 4, &[403, 503][..], 4550),
        ] {
            let (id, mut race) = configured_field(
                speed,
                mode,
                "cotton15",
                Some(openkart_race_host::RaceEquipmentSelection {
                    kart_item_id: Some(473),
                    factory_abilities: Some(enchants.to_vec()),
                    ..Default::default()
                }),
            )?;
            let infinite = speed == SpeedGrade::Infinite;
            let ticks = duration_ms.div_ceil(TICK_MS as u64) + if infinite { 5 } else { 0 };
            let mut previous = Action::default();
            let mut ready = None;
            let mut reached = false;
            for step in 0..700_u64 {
                let age = ready.map_or(0, |origin| step - origin);
                let action = Action {
                    forward: step > 0,
                    left: (250..290).contains(&step),
                    drift: (250..275).contains(&step),
                    right: (290..314).contains(&step),
                    ..Action::default()
                };
                drive(&mut race, id, step, &mut previous, action, age == 1)?;
                let car = race.frames()[0];
                if ready.is_none() {
                    if car.slots[0] == item && !car.slot_disabled[0] && car.booster_state == 0 {
                        ready = Some(step);
                    }
                    continue;
                }
                assert_eq!(car.result_booster_count, 1);
                if age == ticks {
                    assert_eq!(
                        car.booster_state,
                        if infinite { state } else { 0 },
                        "{speed:?} {mode:?} {enchants:?} boundary"
                    );
                    reached = true;
                    break;
                }
                assert_eq!(
                    car.booster_state, state,
                    "{speed:?} {mode:?} {enchants:?} tick {age}"
                );
            }
            assert!(
                reached,
                "{speed:?} {mode:?} {enchants:?} did not earn and consume nitro"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn cached_grid_keeps_factory_times_local_to_each_driver() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    // Exercise the host resolver directly. Direct-room JSON only accepts stock
    // tuning, so the explicit builds below apply to the host API alone.
    let times = |prepared: PreparedRace| -> Result<_, String> {
        let mut driver = prepared.into_headless_session()?;
        driver.begin()?;
        driver.advance(0., &[])?;
        let words = driver
            .engine
            .simulation_read(driver.session, 1, 0, 0, 0, 311)
            .map_err(|err| err.to_string())?;
        let pair = (words[309], words[310]);
        driver.try_end()?;
        Ok(pair)
    };
    for mode in [RaceMode::SpeedSolo, RaceMode::SpeedTeam] {
        let options = RaceOptions {
            mode,
            speed: SpeedGrade::S4,
            ..RaceOptions::new(3)
        };
        let mut grid = GridPack::new(data.as_ref(), Region::Cn, "desert_I01", options.clone());
        for (codes, expected) in [
            (&[][..], (2930., 4300.)),
            (&[403][..], (2930., 4550.)),
            (&[503][..], (3120., 4300.)),
            (&[503, 403][..], (3120., 4550.)),
            (&[][..], (2930., 4300.)),
        ] {
            let gear = (!codes.is_empty()).then(|| RaceEquipmentSelection {
                kart_item_id: Some(473),
                factory_abilities: Some(codes.to_vec()),
                ..Default::default()
            });
            let local = PreparedRace::load_with_equipment(
                data.as_ref(),
                "desert_I01",
                "cotton15",
                "bazzi",
                options.clone(),
                Region::Cn,
                gear.clone(),
            )?;
            let seat = grid.driver("cotton15", "bazzi", gear)?;
            assert_eq!(times(local)?, expected, "local {mode:?} {codes:?}");
            assert_eq!(times(seat)?, expected, "grid {mode:?} {codes:?}");
        }
    }
    Ok(())
}
