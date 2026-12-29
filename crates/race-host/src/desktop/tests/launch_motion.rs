use super::*;
use crate::{ControlBindings, RaceOptions, RacePack, Records, Region};

#[test]
#[ignore = "requires desktop GPU, P3563 data and isolated ghost storage"]
fn mounted_launch_motion() -> Result<(), String> {
    const CHILD: &str = "OPENKART_TEST_LAUNCH_MOTION";
    if std::env::var_os(CHILD).is_none() {
        for kart in ["cotton_9th", "dragonSaberX"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--nocapture",
                    "--exact",
                    thread::current().name().unwrap(),
                ])
                .env(CHILD, kart)
                .status()
                .unwrap();
            assert!(status.success());
        }
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let kart_id = std::env::var(CHILD).unwrap();
    let [track, kart, character] = ["desert_I01", kart_id.as_str(), "bazzi"];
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
        RaceOptions {
            speed: crate::SpeedGrade::S4,
            mode: crate::RaceMode::TimeAttack,
            ..RaceOptions::new(1)
        },
        None,
        None,
        &mut |_| {},
    )?;
    race.add_local_driver(ControlBindings::numeric_keypad())?;
    assert_eq!(race.era, crate::Era::Modern);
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

    let draw = |app: &mut Desktop| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        app.draw_candidate(|| now)?;
        Ok(())
    };
    draw(&mut app)?;
    let info: serde_json::Value = serde_json::from_str(
        &app.session
            .as_ref()
            .unwrap()
            .engine
            .scene_resource_stats()
            .unwrap(),
    )
    .unwrap();
    let view = info["preparedViews"][0]["view"].as_u64().unwrap() as u32;
    // The two local seats receive their own press at the countdown boundary.
    // Sample the mounted actor and its physics feedback independently.
    // The X kart leaves the automatic transform range on this straight.
    // Only the ninth-generation kart sustains it for a full transition here.
    let last_tick = if kart == "cotton_9th" { 280 } else { 245 };
    for tick in 1..=last_tick {
        let s = app.session.as_mut().unwrap();
        let now = app.clock.step_fixed(20.);
        let press = (tick == 150).then_some(crate::InputEdge {
            action: action::FORWARD,
            down: true,
        });
        if press.is_some() {
            assert!(s.local_drivers[0].logical("forward", true, now));
        }
        s.advance(now, press.as_slice())?;
        if !matches!(tick, 150 | 160 | 245 | 279 | 280) {
            continue;
        }
        draw(&mut app)?;
        let s = app.session.as_mut().unwrap();
        let frames = s.driver_frames()?;
        assert_eq!(frames.len(), 2);
        let slot = s.engine.simulation_read(s.session, 1, 0, 0, 82, 1).unwrap()[0];
        let actor = s.engine.map_actor_state(view, 0, 10).unwrap();
        assert_eq!(slot, actor[0], "{kart} tick {tick}");
        if tick <= 160 {
            assert!(frames.iter().all(|f| f.booster_state == 1));
            assert_eq!(slot, 0., "{kart}: launch does not start a transform");
        } else {
            // The authored transition starts on the first high-speed draw,
            // remains active at 680 ms and completes at exactly 700 ms.
            assert_eq!(
                slot,
                if tick == 280 { 2. } else { 1. },
                "{kart} tick {tick}"
            );
            if tick == 245 {
                assert_eq!(actor[2], 700.);
            }
        }
    }
    app.release_candidate();
    Ok(())
}
