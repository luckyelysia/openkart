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
    let draw = |app: &mut Desktop| -> Result<u32, String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        app.draw_candidate(|| now)?;
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .item_driver_motion(&mut app.session.as_mut().unwrap().engine, 0)
    };
    draw(&mut app)?;
    for _ in 0..209 {
        app.session
            .as_mut()
            .unwrap()
            .advance(app.clock.step_fixed(16.), &[])?;
    }
    let before = draw(&mut app)?;
    assert!(!matches!(before, 10 | 11));
    let s = app.session.as_mut().unwrap();
    let peer = s.driver_frames()?[1];
    assert_eq!(peer.phase, 2);
    // Close on a stationary kart without disturbing the mounted actor.
    let position: [f64; 3] = std::array::from_fn(|k| peer.position[k] - peer.forward[k] * 2.1);
    let velocity = peer.forward.map(|v| v * 70.);
    s.engine
        .simulation_write(s.session, 1, 0, 0, 0, &[position, velocity].concat())
        .map_err(|e| e.to_string())?;
    s.advance(app.clock.step_fixed(16.), &[])?;
    let impact = s.audio_frame(1, false, false).collision;
    assert!(impact > 30., "impact={impact}");
    let motion = draw(&mut app)?;
    assert!(
        !matches!(motion, 10 | 11),
        "before={before}, motion={motion}, impact={impact}"
    );
    app.release_candidate();
    Ok(())
}
