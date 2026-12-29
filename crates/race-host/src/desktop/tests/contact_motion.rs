use super::*;
use crate::{ControlBindings, RaceOptions, RacePack, Records, Region};

#[test]
#[ignore = "requires desktop GPU, P3563 data and isolated ghost storage"]
fn mounted_pair_contact_keeps_the_rider_out_of_wall_motion() -> Result<(), String> {
    const CHILD: &str = "OPENKART_TEST_CONTACT_MOTION";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", thread::current().name().unwrap()])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let [track, kart, character] = ["village_R01", "dragonSaberX", "bazzi"];
    let (pack, _) = RacePack::discover_for_race(
        &data,
        Region::Cn,
        Some([track, kart, character]),
        &mut |_| {},
    )?;
    let mut race = Race::load_from_pack(
        pack.with_records(Records::Disabled),
        track,
        kart,
        character,
        RaceOptions::new(1),
        None,
        None,
        &mut |_| {},
    )?;
    race.add_local_driver(ControlBindings::numeric_keypad())?;
    let client = race.scene_client()?;
    let size = [480, 270];
    let gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    let mut app = Desktop::new(
        Some(race),
        DesktopOptions::new(size[0], size[1]),
        None,
        None,
    )?;
    app.send_display(RaceDisplayEvent::BeginEntry {
        previous_owns_simulation: false,
    });
    app.mount_candidate(gpu, client)?;
    app.audio = None;
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    app.world.as_mut().unwrap().legacy()?.offscreen = true;
    let draw = |app: &mut Desktop| -> Result<[u32; 2], String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        app.draw_candidate(|| now)?;
        let scene = app.world.as_mut().unwrap().legacy()?;
        let renderer = &mut app.session.as_mut().unwrap().engine;
        Ok([
            scene.item_driver_motion(renderer, 0)?,
            scene.item_driver_motion(renderer, 1)?,
        ])
    };
    draw(&mut app)?;
    for _ in 0..209 {
        app.session
            .as_mut()
            .unwrap()
            .advance(app.clock.step_fixed(16.), &[])?;
    }
    let before = draw(&mut app)?;
    assert!(before.iter().all(|m| !matches!(m, 10 | 11)));
    // Close on the second kart twice. Its first impulse carries into the next step.
    for (closing, low, high) in [(70., 30., f64::INFINITY), (32., 15., 30.)] {
        let s = app.session.as_mut().unwrap();
        let peer = s.driver_frames()?[1];
        assert_eq!(peer.phase, 2);
        let position: [f64; 3] = std::array::from_fn(|k| peer.position[k] - peer.forward[k] * 2.1);
        let velocity: [f64; 3] =
            std::array::from_fn(|k| peer.velocity[k] + peer.forward[k] * closing);
        s.engine
            .simulation_write(s.session, 1, 0, 0, 0, &[position, velocity].concat())
            .map_err(|e| e.to_string())?;
        s.advance(app.clock.step_fixed(16.), &[])?;
        let next = s.driver_frames()?[1];
        let speed_gain: f64 = (0..3)
            .map(|k| (next.velocity[k] - peer.velocity[k]) * peer.forward[k])
            .sum();
        let impact = s.audio_frame(1, false, false).collision;
        assert!(speed_gain > 0., "peer gain={speed_gain}");
        assert!(impact > low && impact <= high, "impact={impact}");
        let motion = draw(&mut app)?;
        assert!(
            motion.iter().all(|m| !matches!(m, 10 | 11)),
            "before={before:?}, motion={motion:?}, impact={impact}"
        );
    }
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires P3563 data and isolated ghost storage"]
fn native_wall_and_pair_contact_keep_distinct_peaks() -> Result<(), String> {
    use crate::host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId};
    use crate::{session::Action, PreparedRace};
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut prepared = PreparedRace::load(
        &data,
        "abyss_R02",
        "dragon_redV1",
        "bazzi_bumblebee",
        RaceOptions::new(10),
        Region::Cn,
    )?;
    let id = RaceId(42);
    let roster = Roster::new(
        id,
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(slot as u64 + 1),
                vehicle: VehicleId(20 - slot as u64),
            })
            .collect(),
    )?;
    let mut race = prepared.native_race(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
    )?;
    let (session, handle) = (race.session, race.race);
    race.engine
        .race_enable_car_contact(session, handle)
        .map_err(|e| e.to_string())?;
    let mut control: Option<(u64, [f64; 3], f64)> = None;
    for mixed in [false, true] {
        if mixed {
            race.restart(0.)?;
        }
        for tick in 0..505 {
            // Use the same hairpin approach as the wall-support regression.
            if tick == 450 || tick == 470 {
                let (p, v, r, f) = if tick == 450 {
                    (
                        [197.1, 92.139_221, -588.225],
                        [0.; 3],
                        [-0.935, 0., 0.354],
                        [-0.354, 0., -0.935],
                    )
                } else {
                    (
                        [197.1, 92.139_221, -589.],
                        [0., 0., 22.],
                        [1., 0., 0.],
                        [0., 0., 1.],
                    )
                };
                race.engine
                    .simulation_write(
                        session,
                        1,
                        0,
                        0,
                        0,
                        &[p, v, [0.; 3], r, f, [0., 1., 0.]].concat(),
                    )
                    .map_err(|e| e.to_string())?;
            }
            if let Some((at, [x, y, z], _)) = control {
                if tick == at {
                    race.engine
                        .race_contact_fixture(session, handle, 1, [x, y, z - 2.3], [0., 0., 80.])
                        .map_err(|e| e.to_string())?;
                }
            }
            let inputs = [1, 2].map(|n| {
                StepInput::from_edges(id, ParticipantId(n), tick, tick, Action::default(), &[])
                    .unwrap()
            });
            race.advance_batch(&inputs)?;
            let audio = race.audio_frame(1, false, false).collision;
            if tick < 470 || audio == 0. {
                continue;
            }
            let motion = race
                .engine
                .simulation_read(session, 1, 0, 0, 32 + 59, 1)
                .unwrap()[0];
            let count = race
                .engine
                .simulation_read(session, 1, 0, 0, 32 + 17, 1)
                .unwrap()[0];
            let car = race.driver_frames()?[0];
            assert_eq!(
                race.engine
                    .simulation_read(session, 1, 1, 0, 25, 1)
                    .unwrap(),
                [1.]
            );
            assert!(motion > 15. && motion <= 30.);
            assert_eq!(count, 1.);
            if let Some((at, position, wall)) = control {
                assert_eq!(car.position, position);
                assert!(car.velocity[2] > 0.);
                assert_eq!(tick, at);
                assert_eq!(motion, wall);
                assert!(audio > 30.);
                return Ok(());
            }
            assert!(car.velocity[2] < 0.);
            assert_eq!(motion, audio);
            control = Some((tick, car.position, motion));
            break;
        }
        assert!(control.is_some(), "missing wall contact");
    }
    Err("missing combined impact".into())
}
