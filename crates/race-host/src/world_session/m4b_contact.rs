use super::{m1_world::*, m2_checkpoint::pilot, *};
use crate::session::Action;

fn start(track: &str, n: u8, enabled: bool) -> Result<WorldSession, String> {
    let mut w = load(track)?.world_session(roster(n), POLICY, None)?;
    if enabled {
        w.enable_car_contact()?;
    }
    for t in 0..210 {
        w.advance(&script(t, n))?;
    }
    assert_eq!(w.grid.frames()[0].phase, 2);
    Ok(w)
}

fn arrange(w: &mut WorldSession, axis: [f64; 3], speeds: &[f64]) -> Result<(), String> {
    let origin = w.grid.frames()[0].position;
    for (i, speed) in speeds.iter().enumerate() {
        w.grid.contact_fixture(
            i,
            std::array::from_fn(|k| origin[k] + axis[k] * i as f64 * 0.1),
            axis.map(|x| x * speed),
        )?;
    }
    Ok(())
}

fn bits(w: &WorldSession) -> Vec<u64> {
    w.grid
        .frames()
        .iter()
        .flat_map(|f| f.position.into_iter().chain(f.velocity).map(f64::to_bits))
        .collect()
}

#[test]
#[ignore = "P3563"]
fn m4b_dragon_saber_x_contact_parameters_reach_the_grid() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let (mut session, _) = prepared.start_roster(&roster(2))?;
    let mut read = |offset, count| {
        session
            .engine
            .simulation_read(session.session, 1, 0, 0, offset, count)
            .unwrap()
    };
    assert_eq!(read(256, 3), [100., 0.7826187610626221, 1.2764452695846558]);
    let config = openkart_simulation::peer_driving::Parameters::decode(&read(
        openkart_simulation::peer_driving::CONFIG_OFFSET as u32,
        openkart_simulation::peer_driving::CONFIG_LEN as u32,
    ))
    .unwrap();
    assert_eq!(config.ordinary_balance, f64::from(0.9_f32));
    assert_eq!(config.charger_balance, 1.);
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_passing_centers_do_not_trigger_a_swept_hit() -> Result<(), String> {
    let mut solid = start("village_R01", 2, true)?;
    let mut ghost = start("village_R01", 2, false)?;
    let axis = solid.grid.frames()[0].right;
    for w in [&mut solid, &mut ghost] {
        // The cars start 0.1 m apart and pass each other within one step.
        arrange(w, axis, &[5., -5.])?;
        w.advance(&script(210, 2))?;
        let frames = w.grid.frames();
        let offset: f64 = (0..3)
            .map(|i| (frames[1].position[i] - frames[0].position[i]) * axis[i])
            .sum();
        assert!(offset < 0. && offset > -1.);
        assert!(w.contact_events().is_empty());
    }
    assert_eq!(bits(&solid), bits(&ghost));
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_head_on_rear_and_side() -> Result<(), String> {
    let mut ghost = start("village_R01", 2, false)?;
    let mut solid = start("village_R01", 2, true)?;
    let a = ghost.checkpoint()?;
    let b = solid.checkpoint()?;
    for (side, speeds) in [(false, [10., -10.]), (false, [15., 3.]), (true, [7., -2.])] {
        ghost.restore(&a)?;
        solid.restore(&b)?;
        let f = ghost.grid.frames()[0];
        let axis = if side { f.right } else { f.forward };
        for w in [&mut ghost, &mut solid] {
            let separation = if side { 1. } else { 2.1 };
            for (i, speed) in speeds.iter().enumerate() {
                w.grid.contact_fixture(
                    i,
                    std::array::from_fn(|k| f.position[k] + axis[k] * i as f64 * separation),
                    std::array::from_fn(|k| {
                        let along = if side { [18., 12.][i] } else { 0. };
                        axis[k] * speed + f.forward[k] * along
                    }),
                )?;
            }
            w.advance(&script(210, 2))?;
        }
        assert!(ghost.contact_events().is_empty());
        assert_eq!(solid.contact_events().len(), 1);
        for i in 0..2 {
            assert_eq!(
                ghost.grid.frames()[i].position,
                solid.grid.frames()[i].position
            );
            assert_ne!(
                ghost.grid.frames()[i].velocity,
                solid.grid.frames()[i].velocity
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_simultaneous_checkpoint() -> Result<(), String> {
    for (track, n) in [("village_R01", 3), ("village_R01", 8), ("desert_I01", 8)] {
        let mut w = start(track, n, true)?;
        let axis = w.grid.frames()[0].right;
        arrange(
            &mut w,
            axis,
            &(0..n).map(|i| 4. - i as f64).collect::<Vec<_>>(),
        )?;
        let before = w.checkpoint()?;
        let mut history = vec![];
        let mut after = None;
        for t in 210..222 {
            w.advance(&script(t, n))?;
            if t == 210 {
                let pairs: Vec<_> = (0..n)
                    .flat_map(|i| (i + 1..n).map(move |j| [i, j]))
                    .collect();
                assert_eq!(
                    w.contact_events()
                        .iter()
                        .map(|e| e.slots)
                        .collect::<Vec<_>>(),
                    pairs
                );
                for (seq, e) in w.contact_events().iter().enumerate() {
                    assert_eq!(e.id, (210u64 << 32) + (w.gate_events().len() + seq) as u64);
                }
                after = Some(w.checkpoint()?);
            }
            history.push((
                bits(&w),
                w.contact_events().to_vec(),
                w.gate_events().to_vec(),
                w.finishers().to_vec(),
            ));
        }
        let after = after.unwrap();
        let mut bad = after.clone();
        bad.grid.invalidate_contact();
        assert!(w.restore(&bad).is_err());
        assert_eq!(bits(&w), history.last().unwrap().0);
        for (offset, saved) in [(0, &before), (1, &after)] {
            w.restore(saved)?;
            if offset == 1 {
                assert_eq!(w.contact_events(), history[0].1);
            }
            for (i, (state, hits, gates, ranks)) in history.iter().enumerate().skip(offset) {
                let mut batch = script(210 + i as u64, n);
                batch.reverse();
                w.advance(&batch)?;
                assert_eq!(bits(&w), *state);
                assert_eq!(w.contact_events(), hits);
                assert_eq!(w.gate_events(), gates);
                assert_eq!(w.finishers(), ranks);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_reset_preempts_contact() -> Result<(), String> {
    let mut w = start("village_R01", 2, true)?;
    closing_pair(&mut w)?;
    let saved = w.checkpoint()?;
    w.advance(&script(210, 2))?;
    assert_eq!(w.contact_events().len(), 1);
    w.restore(&saved)?;
    let mut ghost = start("village_R01", 2, false)?;
    closing_pair(&mut ghost)?;
    for world in [&mut w, &mut ghost] {
        assert!(world.request_reset(ParticipantId(2))?);
    }
    for tick in 210..310 {
        w.advance(&script(tick, 2))?;
        ghost.advance(&script(tick, 2))?;
        assert!(w.contact_events().is_empty());
        assert_eq!(bits(&w), bits(&ghost));
    }
    Ok(())
}

#[test]
#[ignore = "P3563"]
fn m4b_contact_on_accepted_finish() -> Result<(), String> {
    let mut prepared = load("village_R01")?;
    let mut reference = prepared.world_session(roster(2), POLICY, None)?;
    let mut w = prepared.world_session(roster(2), POLICY, None)?;
    w.enable_car_contact()?;
    let mut prior = [Action::default()];
    for t in 0..12000 {
        let batch = pilot(&mut reference, &mut prior, t)?;
        reference.advance(&batch)?;
        if reference.finishers().is_empty() {
            w.advance(&batch)?;
            continue;
        }
        closing_pair(&mut w)?;
        let before = w.checkpoint()?;
        w.advance(&batch)?;
        assert_eq!(w.finishers(), reference.finishers());
        assert_eq!(w.finishers().len(), 1);
        assert_eq!(w.contact_events().len(), 1);
        assert_ne!(w.contact_events()[0].id, w.finishers()[0].id);
        let expected = (
            bits(&w),
            w.contact_events().to_vec(),
            w.gate_events().to_vec(),
        );
        w.restore(&before)?;
        w.advance(&batch)?;
        assert_eq!(
            expected,
            (
                bits(&w),
                w.contact_events().to_vec(),
                w.gate_events().to_vec()
            )
        );
        assert_eq!(w.finishers(), reference.finishers());
        return Ok(());
    }
    Err("Expected an accepted finish".into())
}

#[test]
#[ignore = "P3563"]
fn m4b_contact_response_survives_the_next_step_and_restore() -> Result<(), String> {
    let mut ghost = start("village_R01", 2, false)?;
    let mut solid = start("village_R01", 2, true)?;
    let lead = solid.grid.frames()[0];
    let separation = |w: &WorldSession| {
        let cars = w.grid.frames();
        (0..3)
            .map(|i| (cars[1].position[i] - cars[0].position[i]) * lead.forward[i])
            .sum::<f64>()
    };
    for w in [&mut ghost, &mut solid] {
        for (seat, speed) in [10., -10.].into_iter().enumerate() {
            w.grid.contact_fixture(
                seat,
                std::array::from_fn(|i| lead.position[i] + lead.forward[i] * seat as f64 * 2.1),
                lead.forward.map(|v| v * speed),
            )?;
        }
        w.advance(&script(210, 2))?;
    }
    assert_eq!(solid.contact_events().len(), 1);
    assert!(ghost.contact_events().is_empty());
    let hit_gap = separation(&solid);
    assert_eq!(separation(&ghost), hit_gap);
    let checkpoint = solid.checkpoint()?;
    let after_hit = bits(&solid);
    // No second fixture. Both cars are still inside each other's boxes,
    // but their integrated velocities now carry them apart.
    for w in [&mut ghost, &mut solid] {
        w.advance(&script(211, 2))?;
        assert!(w.contact_events().is_empty());
    }
    assert!(separation(&solid) > hit_gap);
    assert!(separation(&ghost) < hit_gap);
    let replay = bits(&solid);
    solid.restore(&checkpoint)?;
    assert_eq!(bits(&solid), after_hit);
    solid.advance(&script(211, 2))?;
    assert!(solid.contact_events().is_empty());
    assert_eq!(bits(&solid), replay);
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn m4b_native_contact_audio_consumes_the_impact_once() -> Result<(), String> {
    for enabled in [false, true] {
        let mut race = load("village_R01")?.native_race(roster(2), POLICY)?;
        if enabled {
            race.engine
                .race_enable_car_contact(race.session, race.race)
                .map_err(|e| e.to_string())?;
        }
        for tick in 0..210 {
            race.advance_batch(&script(tick, 2))?;
        }
        let first = race.driver_frames()?[0];
        assert_eq!(first.phase, 2);
        race.audio_frame(1, false, false);
        for (i, speed) in [10., -10.].into_iter().enumerate() {
            let position =
                std::array::from_fn(|k| first.position[k] + first.forward[k] * 2.1 * i as f64);
            race.engine
                .race_contact_fixture(
                    race.session,
                    race.race,
                    i,
                    position,
                    first.forward.map(|v| v * speed),
                )
                .map_err(|e| e.to_string())?;
        }
        race.advance_batch(&script(210, 2))?;
        let impact = race.audio_frame(1, false, false).collision;
        assert_eq!(impact > 0., enabled, "impact={impact}");
        assert_eq!(race.audio_frame(1, false, false).collision, 0.);
        race.advance_batch(&script(211, 2))?;
        assert_eq!(race.audio_frame(1, false, false).collision, 0.);
    }
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn m4b_native_contact_audio_peak_does_not_trigger_wall_motion() -> Result<(), String> {
    let mut race = load("village_R01")?.native_race(roster(2), POLICY)?;
    race.engine
        .race_enable_car_contact(race.session, race.race)
        .map_err(|e| e.to_string())?;
    for tick in 0..210 {
        race.advance_batch(&script(tick, 2))?;
    }
    let first = race.driver_frames()?[0];
    let crashes = race
        .engine
        .simulation_read(race.session, 1, 0, 0, 32 + 17, 1)
        .unwrap();
    race.audio_frame(1, false, false);
    for (i, speed) in [35., -35.].into_iter().enumerate() {
        race.engine
            .race_contact_fixture(
                race.session,
                race.race,
                i,
                std::array::from_fn(|k| first.position[k] + first.forward[k] * 2.1 * i as f64),
                first.forward.map(|v| v * speed),
            )
            .map_err(|e| e.to_string())?;
    }
    race.advance_batch(&script(210, 2))?;
    let impact = race.audio_frame(1, false, false).collision;
    assert!(impact > 30., "impact={impact}");
    assert_eq!(
        race.engine
            .simulation_read(race.session, 1, 0, 0, 32 + 17, 1)
            .unwrap(),
        crashes
    );
    let hit = race
        .engine
        .simulation_read(race.session, 1, 1, 0, 25, 1)
        .unwrap();
    let strength = race
        .engine
        .simulation_read(race.session, 1, 0, 0, 32 + 59, 1)
        .unwrap();
    assert_eq!([hit[0], strength[0]], [0., 0.]);
    Ok(())
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn m4b_repeated_contacts_keep_step_and_opponent_identity() -> Result<(), String> {
    let mut world = start("village_R01", 3, true)?;
    let base = world.checkpoint()?;
    let first = world.grid.frames()[0];
    // A new closing impulse is a new raw event, even for the same pair.
    // Separate the third car and move it into the pair for one step only.
    let mut original = None;
    for _ in 0..2 {
        world.restore(&base)?;
        assert!(world.contact_events().is_empty());
        let mut contacts = Vec::new();
        for offset in 0..=33 {
            let other = match offset {
                0 | 1 | 31 | 32 => Some(1),
                2 => Some(2),
                _ => None,
            };
            for i in 0..3 {
                let closing = other == Some(i);
                let gap = if closing { 1. } else { 3. * i as f64 };
                world.grid.contact_fixture(
                    i,
                    std::array::from_fn(|k| first.position[k] + first.right[k] * gap),
                    first.right.map(|v| if closing { -10. * v } else { 0. }),
                )?;
            }
            let tick = 210 + offset;
            world.advance(&script(tick, 3))?;
            let frame = world.grid.frames()[0];
            assert_eq!(frame.crashes, first.crashes);
            let hits = world.contact_events();
            if let Some(slot) = other {
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].slots, [0, slot as u8]);
                assert_eq!(u64::from(hits[0].step), tick);
                assert_eq!(hits[0].id >> 32, tick);
                contacts.push((hits[0], frame.time_ms));
            } else {
                assert!(hits.is_empty());
            }
        }
        assert_eq!(contacts[3].1 - contacts[0].1, 496.);
        assert_eq!(contacts[4].1 - contacts[0].1, 512.);
        if let Some(saved) = original.replace(contacts.clone()) {
            assert_eq!(contacts, saved);
        }
    }
    Ok(())
}
