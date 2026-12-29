use super::keyboard::{
    audio_hotkey, disconnect_key, failure_key, field_result_key, leave_key, FailureAction,
};
use super::*;
mod contact_motion;
mod launch_motion;

#[test]
fn only_cleanly_ended_engines_are_reused_on_next_launch() {
    use openkart_race_engine::HeadlessRaceHost;

    let mut engine = HeadlessRaceHost::new();
    let first = engine.simulation_begin().unwrap();
    let session = NativeSession::new(engine, first, 1, 1, [0.; 3], 0, 0, false, vec![]);
    let mut reused = end_candidate(session).expect("clean shutdown keeps the engine");
    let second = reused.simulation_begin().unwrap();
    assert_ne!(second, first);

    // A stale handle fails simulation_end and leaves the second session active.
    let stale = NativeSession::new(reused, first, 1, 1, [0.; 3], 0, 0, false, vec![]);
    let slot = end_candidate(stale);
    assert!(slot.is_none());
    let mut fresh = slot.unwrap_or_else(HeadlessRaceHost::new);
    assert_eq!(fresh.simulation_begin().unwrap(), first);
}

#[test]
#[ignore = "requires desktop GPU, P3563 data and isolated ghost storage"]
fn repeated_split_screen_draws_preserve_dynamic_track_state() -> Result<(), String> {
    use crate::{ControlBindings, RaceOptions, RacePack, Records, Region};
    // Disposing the Bevy app prevents other GPU tests from reusing this process.
    const CHILD: &str = "OPENKART_TEST_TRACK_VIEW";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", thread::current().name().unwrap()])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
        return Ok(());
    }
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let (track, kart, character) = ("desert_I01", "dragonSaberX", "bazzi");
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
    let draw = |app: &mut Desktop, millis| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        app.draw_candidate(|| now + Duration::from_millis(millis))?;
        Ok(())
    };
    let snapshot = |app: &mut Desktop| {
        let s = app.session.as_mut().unwrap();
        let nodes = s.track_scene_nodes as u32;
        [(16, 1), (12, nodes * 10), (6, nodes * 16)]
            .into_iter()
            .flat_map(|(kind, count)| {
                s.engine
                    .simulation_read(s.session, 4, kind, s.track_scene, 0, count)
                    .unwrap()
                    .into_iter()
                    .map(f64::to_bits)
            })
            .collect::<Vec<_>>()
    };
    draw(&mut app, 0)?;
    let prime = snapshot(&mut app);
    draw(&mut app, 1)?;
    assert_eq!(app.clock.sim_ms(), 0.);
    assert!(snapshot(&mut app) == prime);
    draw(&mut app, 22)?;
    let running = snapshot(&mut app);
    assert_eq!(f64::from_bits(running[0]), 22.);
    assert_eq!(app.clock.render_remainder_ms(), 1.);
    draw(&mut app, 0)?;
    assert!(snapshot(&mut app) == running);
    for _ in 0..8 {
        app.session
            .as_mut()
            .unwrap()
            .advance(app.clock.step_fixed(400.), &[])?;
    }
    draw(&mut app, 0)?;
    assert_eq!(app.session.as_ref().unwrap().last.phase, 2);
    app.pause_input(PauseIntent::Toggle)?;
    assert!(app.pause_menu_open());
    let paused = snapshot(&mut app);
    let before = app.clock.sim_ms();
    draw(&mut app, 37)?;
    assert_eq!(app.clock.sim_ms(), before);
    assert!(snapshot(&mut app) == paused);
    app.pause_input(PauseIntent::Resume)?;
    draw(&mut app, 5)?;
    assert_eq!(app.clock.sim_ms(), before + 6.);
    let budget = app.clock.max_frame_advance_ms();
    app.clock.accumulate(1.);
    app.restart_race()?;
    let restarted = snapshot(&mut app);
    assert_eq!(f64::from_bits(restarted[0]), 0.);
    app.send_display(RaceDisplayEvent::RaceRestarted);
    draw(&mut app, 0)?;
    let primed = snapshot(&mut app);
    assert_eq!(f64::from_bits(primed[0]), 0.);
    assert!(primed == prime);
    assert_eq!(app.clock.accumulator_ms(), 0.);
    assert_eq!(app.clock.max_frame_advance_ms(), budget);
    app.send_display(RaceDisplayEvent::SurfaceRetry);
    draw(&mut app, 19)?;
    assert!(snapshot(&mut app) == primed);
    draw(&mut app, 23)?;
    assert!(snapshot(&mut app) == running);
    app.release_candidate();
    Ok(())
}

#[test]
fn room_exit_skips_confirmation_only_for_waiting_spectators() {
    assert!(!confirm_room_exit(None, true));
    assert!(confirm_room_exit(None, false));
    assert!(confirm_room_exit(Some(0), true));
    assert!(confirm_room_exit(Some(0), false));
}

#[test]
fn room_exit_requires_explicit_confirmation_and_escape_cancels() {
    let mut confirm = true;
    for (state, repeat, key) in [
        (ElementState::Pressed, true, KeyCode::Escape),
        (ElementState::Pressed, true, KeyCode::Enter),
        (ElementState::Released, false, KeyCode::Enter),
        (ElementState::Pressed, false, KeyCode::Space),
    ] {
        assert!(leave_key(&mut confirm, state, repeat, key).is_none());
        assert!(confirm);
    }
    assert!(matches!(
        leave_key(&mut confirm, ElementState::Pressed, false, KeyCode::Enter),
        Some(Outcome::Quit)
    ));
    assert!(leave_key(&mut confirm, ElementState::Pressed, false, KeyCode::Escape).is_none());
    assert!(!confirm);
}

#[test]
fn receipt_and_disconnect_use_distinct_keys() {
    for key in [
        KeyCode::ArrowUp,
        KeyCode::ArrowLeft,
        KeyCode::KeyR,
        KeyCode::Space,
        KeyCode::Backspace,
    ] {
        assert!(field_result_key(ElementState::Pressed, key).is_none());
        assert!(!disconnect_key(ElementState::Pressed, key));
    }
    for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Escape] {
        assert!(disconnect_key(ElementState::Pressed, key));
        assert!(!disconnect_key(ElementState::Released, key));
        assert_eq!(
            matches!(
                field_result_key(ElementState::Pressed, key),
                Some(Outcome::Finished)
            ),
            key == KeyCode::Escape
        );
        assert!(field_result_key(ElementState::Released, key).is_none());
    }
}

#[test]
fn race_audio_hotkeys_toggle_adjust_and_restore_all_defaults() {
    let mut config = AudioConfig::default();
    for key in [
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F1,
        KeyCode::F3,
    ] {
        assert!(audio_hotkey(&mut config, key));
    }
    assert!(config.road_sound);
    assert!(!config.fx_enabled && !config.bgm_enabled);
    assert_eq!((config.fx_volume, config.bgm_volume), (0.9, 0.9));
    audio_hotkey(&mut config, KeyCode::F2);
    audio_hotkey(&mut config, KeyCode::F9);
    audio_hotkey(&mut config, KeyCode::F9);
    assert_eq!((config.fx_volume, config.bgm_volume), (1., 1.));
    assert!(!audio_hotkey(&mut config, KeyCode::F10));
    audio_hotkey(&mut config, KeyCode::F11);
    assert_eq!(config, AudioConfig::default());
}

#[test]
fn manual_reset_preserves_held_directions_drift_and_queued_edges() {
    for (turn, pedal) in [
        (KeyCode::ArrowLeft, KeyCode::ArrowUp),
        (KeyCode::ArrowRight, KeyCode::ArrowDown),
    ] {
        let mut input = DesktopInput::new(super::super::ControlBindings::default());
        assert!(!input.press(turn, false, 1.));
        assert!(!input.press(pedal, false, 2.));
        assert_eq!(input.take_edges_through(2.).len(), 2);
        assert!(!input.press(KeyCode::ShiftLeft, false, 3.));
        let held = input.action_state;
        assert!(input.press(KeyCode::KeyR, false, 4.));
        assert!(!input.press(KeyCode::KeyR, true, 5.));
        input.release(KeyCode::KeyR, 6.);
        assert_eq!(input.action_state, held);
        let queued = input.take_edges_through(6.);
        assert_eq!(queued.len(), 1);
        assert!(queued[0].down);
        assert_eq!(queued[0].event_at_ms, 3.);
        for key in [turn, pedal, KeyCode::ShiftLeft] {
            input.release(key, 7.);
        }
        let releases = input.take_edges_through(7.);
        assert_eq!(releases.len(), 3);
        assert!(releases.iter().all(|edge| !edge.down));
    }
}

#[test]
fn deactivation_clears_held_keys_action_state_and_pending_edges() -> Result<(), String> {
    use ElementState::{Pressed, Released};

    let mut app = Desktop::new(None, DesktopOptions::new(800, 600), None, None)?;
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    app.send_display(RaceDisplayEvent::FramePresented);
    let up = PhysicalKey::Code(KeyCode::ArrowUp);
    app.keyboard_input(up, Pressed, false, 10.25)?;
    app.keyboard_input(PhysicalKey::Code(KeyCode::ShiftLeft), Pressed, false, 12.5)?;
    assert!(app.input.action_state[2]); // FORWARD
    assert!(app.input.action_state[4]); // DRIFT
    assert_eq!(app.input.pending_edges.len(), 2);
    assert_eq!(app.input.pending_edges[0].event_at_ms, 10.25);
    assert!(app.input.take_edges_through(10.24).is_empty());
    assert_eq!(app.input.take_edges_through(10.25).len(), 1);

    app.pause_keyboard.select(Some(PauseIntent::Retry));
    app.pause_menu_key(KeyCode::Enter, Pressed, false)?;
    assert_eq!(app.pause_key, Some(KeyCode::Enter));
    assert_eq!(app.pause_keyboard.pressed(), Some(PauseIntent::Retry));
    app.activity(RaceDisplayEvent::FocusChanged { focused: false })?;
    assert!(app.input.keys.is_empty());
    assert_eq!(app.input.action_state, [false; 8]);
    assert!(app.input.pending_edges.is_empty());
    assert_eq!(app.pause_keyboard.focused(), None);
    assert_eq!(app.pause_keyboard.pressed(), None);
    assert_eq!(app.pause_key, None);

    // OS key-repeat must not resurrect held throttle after deactivation.
    app.activity(RaceDisplayEvent::FocusChanged { focused: true })?;
    app.keyboard_input(up, Pressed, true, 20.)?;
    assert!(!app.input.action_state[2]);
    assert!(app.input.pending_edges.is_empty());

    app.keyboard_input(up, Pressed, false, 21.)?;
    assert!(app.input.action_state[2]);
    assert_eq!(app.input.pending_edges.len(), 1);
    app.keyboard_input(up, Released, false, 22.)?;
    let edges = app.input.take_edges_through(22.);
    assert_eq!(edges.len(), 2);
    assert!(edges[0].down && !edges[1].down);

    app.pointer = Some([10., 20.]);
    app.pause_pointer.press(Some(PauseIntent::Leave));
    app.activity(RaceDisplayEvent::FocusChanged { focused: false })?;
    assert_eq!(app.pointer, None);
    assert_eq!(app.pause_pointer.pressed(), None);
    Ok(())
}

#[test]
fn manual_reset_is_only_admitted_during_active_racing() {
    assert!(!manual_reset_allowed(0, false));
    assert!(!manual_reset_allowed(1, false));
    assert!(manual_reset_allowed(2, false));
    assert!(!manual_reset_allowed(2, true));
    assert!(!manual_reset_allowed(3, true));
    assert!(!manual_reset_allowed(4, true));
    assert!(!manual_reset_allowed(5, false));
}

#[test]
fn hidpi_physical_size_clamps_to_backbuffer_budget_and_sanitizes_dpr() {
    assert_eq!(clamp_physical_size(2560, 1440), [2560, 1440]);
    assert_eq!(clamp_physical_size(5120, 2880), [4096, 2880]);
    assert_eq!(sanitized_scale_factor(2.0), 2.0);
    assert_eq!(sanitized_scale_factor(0.0), 1.0);
    assert_eq!(sanitized_scale_factor(f64::NAN), 1.0);
}

#[test]
fn instant_boost_binding_emits_action_eight_edges() {
    let mut input = DesktopInput::new(super::super::ControlBindings::default());
    input.press(KeyCode::Space, false, 10.25);
    assert_eq!(
        input.take_edges_through(10.25),
        vec![TimedInputEdge {
            action: action::INSTANT_BOOST,
            down: true,
            event_at_ms: 10.25,
        }]
    );
    input.release(KeyCode::Space, 12.5);
    assert_eq!(
        input.take_edges_through(12.5),
        vec![TimedInputEdge {
            action: action::INSTANT_BOOST,
            down: false,
            event_at_ms: 12.5,
        }]
    );
}

#[test]
fn legacy_slot_reorder_binding_emits_action_six_edges() {
    let mut input = DesktopInput::new(super::super::ControlBindings::default());
    input.press(KeyCode::KeyS, false, 10.25);
    assert_eq!(
        input.take_edges_through(10.25),
        vec![TimedInputEdge {
            action: action::SWAP_SLOT,
            down: true,
            event_at_ms: 10.25,
        }]
    );
    input.release(KeyCode::KeyS, 12.5);
    assert_eq!(
        input.take_edges_through(12.5),
        vec![TimedInputEdge {
            action: action::SWAP_SLOT,
            down: false,
            event_at_ms: 12.5,
        }]
    );
}

#[test]
fn story_result_hold() {
    for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space] {
        assert_eq!(
            failure_key(ElementState::Pressed, false, key),
            Some(FailureAction::Retry)
        );
        assert_eq!(failure_key(ElementState::Pressed, true, key), None);
        assert_eq!(failure_key(ElementState::Released, false, key), None);
    }
    assert_eq!(
        failure_key(ElementState::Pressed, false, KeyCode::Escape),
        Some(FailureAction::Exit)
    );
    assert_eq!(
        failure_key(ElementState::Pressed, false, KeyCode::ArrowUp),
        None
    );
    assert!(!story_result_over(Duration::from_millis(5000)));
    assert!(story_result_over(Duration::from_millis(5001)));
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn knockout_victory_before_crossing_keeps_the_result_clock_running() -> Result<(), String> {
    use crate::{RaceOptions, RacePack, Records, Region};
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission("chapter_tomb:1:0")?;
    assert_eq!(mission.resolve_track(&catalog)?, "village_R01");
    let mut equipment = crate::RaceEquipmentSelection::default();
    pack.prepare_story_loadout(&mut mission, "marathonXUN", &mut equipment)?;
    let options = RaceOptions {
        speed: mission.resolve_speed(&catalog, None)?,
        ..RaceOptions::new(mission.laps)
    };
    let mut race = mission.load_race(
        pack.with_records(Records::Disabled),
        "marathonXUN",
        "bazzi",
        options,
        equipment,
        None,
        &mut |_| {},
    )?;
    let client = race.scene_client()?;
    let size = [960, 540];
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
        assert!(app.draw_candidate(|| now)?.is_none());
        Ok(())
    };
    draw(&mut app)?;
    let mission = app.race.as_mut().unwrap().story.as_mut().unwrap();
    let session = app.session.as_mut().unwrap();
    // Replay the measured local progress at the overtake. The real KSV
    // samplers and mission judge decide whether that beats all three rivals.
    for _ in 0..1200 {
        let dt = (27506. - session.last.elapsed_ms).min(32.);
        session.advance(app.clock.step_fixed(dt), &[])?;
        if session.last.elapsed_ms >= 27506. {
            session.last.continuous_distance = 1676.853271484375;
        }
        if mission.update(session)? {
            break;
        }
    }
    assert_eq!(mission.report.finish_ms, Some(27506));
    assert_eq!(mission.report.reason, Some("survived"));
    assert_eq!(mission.report.retired.len(), 3);
    assert!(!session.last.finished);
    let elapsed = session.last.elapsed_ms;
    draw(&mut app)?;
    app.story_result_at = Some(Instant::now() - Duration::from_millis(960));
    draw(&mut app)?;
    let session = app.session.as_mut().unwrap();
    let world = app.world.as_mut().unwrap().legacy()?;
    assert!(world.hud.story_result_age_ms.is_some_and(|ms| ms >= 960));
    assert!(!session.last.finished);
    assert_eq!(session.last.elapsed_ms, elapsed);
    if let Some(out) = std::env::var_os("OPENKART_TEST_STORY_CAPTURE") {
        world
            .save_png(&mut session.engine, &PathBuf::from(out))
            .map_err(|e| e.to_string())?;
    }
    app.story_result_at = Some(Instant::now() - Duration::from_millis(3600));
    draw(&mut app)?;
    assert!(app.display.can_dismiss_results(true, true, true));
    if let Some(out) = std::env::var_os("OPENKART_TEST_STORY_CAPTURE") {
        let path = PathBuf::from(out).with_extension("result.png");
        let session = app.session.as_mut().unwrap();
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .save_png(&mut session.engine, &path)
            .map_err(|e| e.to_string())?;
    }
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires desktop GPU and P3563"]
fn time_attack_results_gate_retry_and_release_after_a_missed_record() -> Result<(), String> {
    use crate::{GhostMode, InputEdge, RaceMode, RaceOptions, RacePack, Records, Region};
    const CHILD: &str = "OPENKART_TEST_TIMED_RESULT";
    if std::env::var_os(CHILD).is_none() {
        let saves = tempfile::tempdir().unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", thread::current().name().unwrap()])
            .env(CHILD, "1")
            .env("OPENKART_GHOST_DIR", saves.path())
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let ids = ["village_R01", "dragonSaberX", "bazzi"];
    let (pack, _) = RacePack::discover_for_race(&data, Region::Cn, Some(ids), &mut |_| {})?;
    let mut race = Race::load_from_pack(
        pack.with_records(Records::ReadWrite(None)),
        ids[0],
        ids[1],
        ids[2],
        RaceOptions {
            mode: RaceMode::TimeAttack,
            ghost: GhostMode::Off,
            ..RaceOptions::new(1)
        },
        None,
        None,
        &mut |_| {},
    )?;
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

    let draw = |app: &mut Desktop, ms: u64| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app
            .draw_candidate(|| now + Duration::from_millis(ms))?
            .is_none());
        Ok(())
    };
    let press = |app: &mut Desktop, key, repeat| {
        app.keyboard_input(PhysicalKey::Code(key), ElementState::Pressed, repeat, 0.)
    };
    let mut first = None;
    for step in [20u64, 40] {
        draw(&mut app, 0)?;
        assert!(!app.results_ready());
        // A standalone desktop race includes the track introduction. Render
        // the grid countdown so the normal recorder can arm before the start.
        while app.session.as_ref().unwrap().last.phase == 0 && app.clock.sim_ms() < 20000. {
            app.session
                .as_mut()
                .unwrap()
                .advance(app.clock.step_fixed(20.), &[])?;
        }
        assert_eq!(app.session.as_ref().unwrap().last.phase, 1);
        draw(&mut app, 0)?;
        assert!(app.ghost_recorder.as_ref().unwrap().is_recording());
        let s = app.session.as_mut().unwrap();
        assert!(!s.last.finished && s.last.results.is_none());
        s.advance(
            app.clock.sim_ms(),
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )?;
        while s.last.route_lap == 0 && app.clock.sim_ms() < 30000. {
            s.advance(app.clock.step_fixed(20.), &[])?;
        }
        assert_eq!(s.last.route_lap, 1);
        // Move the chassis past each actual gate. The last one is consumed
        // by live::drive in the desktop draw, including record settlement.
        let start = s.last.section;
        let mut visited = std::collections::HashSet::new();
        loop {
            let old = s.last.section;
            assert!(visited.insert(old));
            let mut read = |kind, offset, count| {
                s.engine
                    .simulation_read(s.session, 3, kind, 0, offset, count)
                    .unwrap()
            };
            let section = read(0, old * 8, 8);
            let edge = read(3, section[3] as u32 * 2, 2);
            let gate = read(2, edge[1] as u32 * 22, 22);
            let mut pose = [0.; 9];
            for i in 0..3 {
                pose[i] = (gate[i] + gate[i + 3] + gate[i + 6]) / 3. + gate[i + 18] * 0.5;
            }
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, &pose)
                .unwrap();
            if edge[0] as u32 == start {
                break;
            }
            s.advance(app.clock.step_fixed(step as f64), &[])?;
            assert_eq!(s.last.section, edge[0] as u32);
        }
        draw(&mut app, step)?;
        let last = &app.session.as_ref().unwrap().last;
        assert!(last.finished && app.settlement_complete);
        let elapsed = last.elapsed_ms as u32;
        assert_eq!(
            last.finish_outcome.unwrap().rider_motion(),
            if first.is_none() { 12 } else { 13 }
        );
        assert!(press(&mut app, KeyCode::Escape, false)?.is_none());
        assert!(press(&mut app, KeyCode::Enter, false)?.is_none());
        for i in 1..=401 {
            let s = app.session.as_mut().unwrap();
            s.advance(app.clock.step_fixed(20.), &[])?;
            if i == 151 || i == 400 || i == 401 {
                draw(&mut app, 0)?;
                assert!(app.session.as_ref().unwrap().last.results.is_some());
                assert_eq!(app.results_ready(), i == 401);
            }
        }
        assert!(press(&mut app, KeyCode::Escape, true)?.is_none());
        if first.is_none() {
            assert_eq!(app.race.as_ref().unwrap().current_best_ms, Some(elapsed));
            first = Some(elapsed);
            assert!(press(&mut app, KeyCode::Enter, false)?.is_none());
            assert!(!app.results_ready() && !app.settlement_complete);
        } else {
            assert!(elapsed > first.unwrap());
            assert_eq!(
                press(&mut app, KeyCode::Escape, false)?,
                Some(Outcome::Finished)
            );
            app.send_display(RaceDisplayEvent::Exit);
            assert_eq!(app.display.plan().action, RaceDisplayAction::Exit);
            assert!(app.world.is_none() && app.session.is_none() && app.client.is_none());
            assert!(app.ghost_recorder.is_none() && app.entry_renderer.is_some());
            let summary = app.build_summary(Outcome::Finished);
            assert_eq!(summary.elapsed_ms, elapsed);
            assert_eq!(summary.best_ms, first);
            assert!(!summary.new_record);
        }
    }
    Ok(())
}
