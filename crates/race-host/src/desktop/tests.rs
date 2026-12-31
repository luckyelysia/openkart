use super::keyboard::{
    audio_hotkey, disconnect_key, failure_key, field_result_key, leave_key, FailureAction,
};
use super::*;
mod contact_motion;
mod launch_motion;
mod story_changer;
mod story_replay_start;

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

pub(super) fn ran_in_fresh_process() -> bool {
    // Disposing the Bevy app prevents other GPU tests from reusing this process.
    const CHILD: &str = "OPENKART_TEST_GPU_CHILD";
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
        return true;
    }
    false
}

#[test]
#[ignore = "requires desktop GPU, P3563 data and isolated ghost storage"]
fn repeated_split_screen_draws_preserve_dynamic_track_state() -> Result<(), String> {
    use crate::{ControlBindings, RaceOptions, RacePack, Records, Region};
    if ran_in_fresh_process() {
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
    // The first racing frame consumed the countdown's pending millisecond.
    assert_eq!(before, 3223.);
    assert_eq!(app.clock.render_remainder_ms(), 0.);
    draw(&mut app, 37)?;
    assert_eq!(app.clock.sim_ms(), before);
    assert!(snapshot(&mut app) == paused);
    app.pause_input(PauseIntent::Resume)?;
    draw(&mut app, 5)?;
    assert_eq!(app.clock.sim_ms(), before + 5.);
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

fn story_desktop(selector: &str, track: &str) -> Result<Desktop, String> {
    use crate::{RaceOptions, RacePack, Records, Region};
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let (mut pack, catalog) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission(selector)?;
    assert_eq!(mission.resolve_track(&catalog)?, track);
    let mut equipment = crate::RaceEquipmentSelection::default();
    pack.prepare_story_loadout(&mut mission, "marathonXUN", &mut equipment)?;
    let options = RaceOptions {
        speed: mission.resolve_speed(&catalog, None)?,
        ..RaceOptions::new(mission.laps)
    };
    let race = mission.load_race(
        pack.with_records(Records::Disabled),
        "marathonXUN",
        "bazzi",
        options,
        equipment,
        None,
        &mut |_| {},
    )?;
    mount_offscreen_race(race, [960, 540])
}

pub(super) fn mount_offscreen_race(mut race: Race, size: [u32; 2]) -> Result<Desktop, String> {
    let client = race.scene_client()?;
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
    Ok(app)
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn story_tracing_keyboard_retry_then_exit() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    let mut app = story_desktop("chapter_tomb:3:0", "tomb_R01")?;
    let press = |app: &mut Desktop, key, repeat| {
        app.keyboard_input(PhysicalKey::Code(key), ElementState::Pressed, repeat, 0.)
    };
    let mut finishes = Vec::new();
    for attempt in 0..2 {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app.draw_candidate(|| now)?.is_none());
        let mission = app.race.as_mut().unwrap().story.as_mut().unwrap();
        let session = app.session.as_mut().unwrap();
        assert!(mission.report.passed.is_none());
        assert!(mission.report.finish_ms.is_none());
        assert!(mission.report.reason.is_none());
        // Advance the real pursuit without rendering every intermediate tick.
        for _ in 0..3000 {
            session.advance(app.clock.step_fixed(16.), &[])?;
            if crate::story::post_step(Some(mission), session)?.0 {
                break;
            }
        }
        assert_eq!(mission.report.reason, Some("lostContact"));
        assert_eq!(mission.report.passed, Some(false));
        finishes.push(mission.report.finish_ms.unwrap());
        assert!(!session.last.finished);
        assert!(app.draw_candidate(Instant::now)?.is_none());
        assert!(app.story_result_at.is_some());
        assert!(press(&mut app, KeyCode::Enter, true)?.is_none());
        assert!(app.story_result_at.is_some());
        if attempt == 0 {
            assert!(press(&mut app, KeyCode::Enter, false)?.is_none());
            assert!(app.story_result_at.is_none());
            assert_eq!(app.session.as_ref().unwrap().last.elapsed_ms, 0.);
        } else {
            assert!(matches!(
                press(&mut app, KeyCode::Escape, false)?,
                Some(Outcome::Finished)
            ));
        }
    }
    assert_eq!(finishes[0], finishes[1]);
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn knockout_victory_before_crossing_keeps_the_result_clock_running() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    let mut app = story_desktop("chapter_tomb:1:0", "village_R01")?;
    let draw = |app: &mut Desktop| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app.draw_candidate(|| now)?.is_none());
        Ok(())
    };
    draw(&mut app)?;
    // Accelerate on the straight shortly before the recordings reach the
    // finish. Keep the throttle held across both verdicts.
    let accelerate = |elapsed: f64, dt: f64| {
        (elapsed < 26000. && elapsed + dt >= 26000.).then_some(crate::InputEdge {
            action: crate::action::FORWARD,
            down: true,
        })
    };
    let check_braking = |app: &mut Desktop| -> Result<(), String> {
        let start = app.session.as_ref().unwrap().last.clone();
        let verdict = app.build_summary(Outcome::Finished).story.unwrap();
        assert!(
            start.speed_kmh > 1.,
            "enter result in motion: {}",
            start.speed_kmh
        );
        let now = Instant::now();
        app.story_result_at = Some(now);
        app.pacing = FramePacing::new(now);
        assert!(app
            .draw_candidate(|| now + Duration::from_millis(300))?
            .is_none());
        let after = &app.session.as_ref().unwrap().last;
        assert_ne!(
            after.position, start.position,
            "the car should continue moving"
        );
        assert!(
            after.speed_kmh < start.speed_kmh,
            "held throttle: {} -> {}",
            start.speed_kmh,
            after.speed_kmh
        );
        assert_eq!(after.elapsed_ms, start.elapsed_ms);
        assert!(!after.finished && after.results.is_none());
        let passed = verdict.passed.unwrap();
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .hud
            .check_mission_result(passed, !passed);
        // Exercise the remaining locked simulation without waiting for
        // real-time presentation or advancing the mission's verdict clock.
        let session = app.session.as_mut().unwrap();
        for _ in 0..18 {
            session.advance(app.clock.step_fixed(250.), &[])?;
        }
        assert!(
            session.last.speed_kmh < 0.1,
            "passed={passed}, speed={}",
            session.last.speed_kmh
        );
        assert_eq!(session.last.elapsed_ms, start.elapsed_ms);
        assert!(!session.last.finished && session.last.results.is_none());
        let report = app.build_summary(Outcome::Finished).story.unwrap();
        assert_eq!(report.passed, verdict.passed);
        assert_eq!(report.finish_ms, verdict.finish_ms);
        assert_eq!(report.retired, verdict.retired);
        Ok(())
    };
    let mission = app.race.as_mut().unwrap().story.as_mut().unwrap();
    let session = app.session.as_mut().unwrap();
    for _ in 0..5000 {
        let edges = accelerate(session.last.elapsed_ms, 32.);
        session.advance(app.clock.step_fixed(32.), edges.as_slice())?;
        if crate::story::post_step(Some(mission), session)?.0 {
            break;
        }
    }
    assert_eq!(mission.report.reason, Some("eliminated"));
    assert_eq!(mission.report.passed, Some(false));
    assert!(!session.last.finished);
    draw(&mut app)?;
    assert!(app.story_result_at.is_some());
    check_braking(&mut app)?;
    assert!(app
        .keyboard_input(
            PhysicalKey::Code(KeyCode::Enter),
            ElementState::Pressed,
            false,
            0.,
        )?
        .is_none());
    assert!(app.story_result_at.is_none());
    assert_eq!(app.session.as_ref().unwrap().last.elapsed_ms, 0.);
    let report = &app.race.as_ref().unwrap().story.as_ref().unwrap().report;
    assert!(report.passed.is_none() && report.reason.is_none() && report.finish_ms.is_none());
    assert!(report.retired.is_empty());
    draw(&mut app)?;
    let names = |app: &mut Desktop| -> Result<Vec<String>, String> {
        let hud = &app.world.as_mut().unwrap().legacy()?.hud;
        (0..4)
            .map(|slot| {
                hud.rank_name(slot)
                    .filter(|n| !n.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| format!("Missing rank label {slot}"))
            })
            .collect()
    };
    let spots = |app: &mut Desktop| -> Result<Vec<String>, String> {
        let hud = &app.world.as_mut().unwrap().legacy()?.hud;
        assert_eq!(hud.rank_spot_tint(0), None);
        (1..=3)
            .map(|slot| {
                hud.rank_spot_tint(slot)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("Missing rank spot {slot}"))
            })
            .collect()
    };
    let start_spots = spots(&mut app)?;
    assert!(start_spots.iter().all(|tint| tint != "255 128 128 128"));
    let start_names = names(&mut app)?;
    let before = app.world.as_mut().unwrap().legacy()?.recording_distances();
    assert_eq!(
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .recording_visibility(&mut app.session.as_mut().unwrap().engine)?,
        vec![true; 3]
    );
    assert_eq!(
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .hud
            .ghost_marker_count(),
        3
    );
    let mission = app.race.as_mut().unwrap().story.as_mut().unwrap();
    let session = app.session.as_mut().unwrap();
    // The field publishes the overtake at the end of a tick. Give the
    // local driver a lead for only that tick, against the distance order.
    for _ in 0..1200 {
        let dt = (27506. - session.last.elapsed_ms).min(32.);
        let edges = accelerate(session.last.elapsed_ms, dt);
        session.advance(app.clock.step_fixed(dt), edges.as_slice())?;
        let overtake = session.last.elapsed_ms == 27506.;
        session.last.route_lap = if overtake { 2 } else { -1 };
        session.last.continuous_distance = -10000.;
        assert!(!mission.update(session)?);
        if overtake {
            break;
        }
    }
    // Let the desktop consume the published order, judge and start the result in one draw.
    let now = Instant::now();
    app.pacing = FramePacing::new(now - Duration::from_millis(16));
    assert!(app.draw_candidate(|| now)?.is_none());
    let mission = app.race.as_ref().unwrap().story.as_ref().unwrap();
    let session = app.session.as_ref().unwrap();
    assert_eq!(mission.report.finish_ms, Some(27522));
    assert_eq!(mission.report.reason, Some("survived"));
    assert_eq!(mission.report.retired.len(), 3);
    assert!(!session.last.finished);
    let elapsed = session.last.elapsed_ms;
    check_braking(&mut app)?;
    // A slow offscreen draw must not consume the result window under test.
    *app.story_result_at.as_mut().expect("result clock") = Instant::now();
    draw(&mut app)?;
    app.story_result_at = Some(Instant::now() - Duration::from_millis(960));
    draw(&mut app)?;
    assert_eq!(spots(&mut app)?, ["255 128 128 128"; 3]);
    let retired = names(&mut app)?;
    assert_eq!(retired[0], start_names[0]);
    for (label, original) in retired[1..].iter().zip(&start_names[1..]) {
        assert_ne!(label, original);
        assert!(label.contains(original));
    }
    let session = app.session.as_mut().unwrap();
    let world = app.world.as_mut().unwrap().legacy()?;
    assert_eq!(world.hud.ghost_marker_count(), 0);
    assert_eq!(
        world.recording_visibility(&mut session.engine)?,
        vec![false; 3]
    );
    assert_eq!(world.recording_distances(), before);
    assert_eq!(world.rider_motion(&mut session.engine)?.0, 12);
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
    app.world
        .as_mut()
        .unwrap()
        .legacy()?
        .hud
        .check_mission_result(false, false);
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
    app.story_result_at = Some(Instant::now() - Duration::from_millis(5001));
    assert!(matches!(
        app.draw_candidate(Instant::now)?,
        Some(Outcome::Finished)
    ));
    let world = app.world.as_mut().unwrap().legacy()?;
    world.reset_race_presentation(&mut app.session.as_mut().unwrap().engine)?;
    assert_eq!(world.hud.ghost_marker_count(), 3);
    app.restart_race()?;
    draw(&mut app)?;
    assert_eq!(
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .recording_visibility(&mut app.session.as_mut().unwrap().engine)?,
        vec![true; 3]
    );
    assert_eq!(names(&mut app)?, start_names);
    assert_eq!(spots(&mut app)?, start_spots);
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

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn checkpoint_dual_result_keeps_the_loss_through_both_presentations() -> Result<(), String> {
    use openkart_race_hud::finish::FinishOutcome::{BeatTarget, MissedTarget};
    if ran_in_fresh_process() {
        return Ok(());
    }
    let mut app = story_desktop("chapter_nemoBlock:11:0", "nemo_S03")?;
    let draw = |app: &mut Desktop| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app.draw_candidate(|| now)?.is_none());
        Ok(())
    };
    draw(&mut app)?;
    let m = app.race.as_mut().unwrap().story.as_mut().unwrap();
    let mix = AudioEngine::story_test_mixer(app.client.as_mut().unwrap(), m);
    app.audio = Some(Sound::Bank(Box::new(mix)));
    let s = app.session.as_mut().unwrap();
    let sections = s.story_track.as_ref().unwrap().sections.clone();
    let limit = f64::from(m.report.limit_ms.unwrap());
    for i in 1..=4 {
        while s.last.elapsed_ms <= 0. || (i == 4 && s.last.elapsed_ms < limit - 100.) {
            s.advance(app.clock.step_fixed(32.), &[])?;
            assert!(!crate::story::post_step(Some(m), s)?.0);
        }
        let delta = if i == 4 {
            limit + 2. - s.last.elapsed_ms
        } else {
            16.
        };
        s.advance(app.clock.step_fixed(delta), &[])?;
        s.last.section = sections
            .iter()
            .position(|v| v == &format!("checkPoint{i}"))
            .unwrap() as u32;
        s.last.speed_kmh = 300.;
        if i < 4 {
            assert!(!crate::story::post_step(Some(m), s)?.0);
        }
    }
    for (i, (motion, outcome)) in [(12, BeatTarget), (13, MissedTarget), (13, MissedTarget)]
        .into_iter()
        .enumerate()
    {
        draw(&mut app)?;
        let race = app.race.as_ref().unwrap();
        let report = &race.story.as_ref().unwrap().report;
        assert_eq!(
            app.build_summary(Outcome::Finished).story.unwrap().passed,
            Some(false)
        );
        assert_eq!(report.passed, Some(false));
        assert_eq!(report.reason, Some("timeout"));
        assert_eq!(report.checkpoints, 4);
        assert!(app.personal_settled && !race.new_record);
        let session = app.session.as_mut().unwrap();
        assert_eq!(session.last.elapsed_ms, limit + 2.);
        assert!(!session.last.finished);
        let world = app.world.as_mut().unwrap().legacy()?;
        let rider = world.rider_motion(&mut session.engine)?;
        let Some(Sound::Bank(audio)) = &app.audio else {
            unreachable!()
        };
        let music = audio.story_test_music();
        eprintln!(
            "checkpoint draw {i}: {rider:?} {music:?} age {:?} verdict {:?}",
            world.hud.story_result_age_ms, report.passed
        );
        assert_eq!(rider.0, motion);
        assert_eq!(music, (Some(outcome), true));
        // Both verdicts use the first orbit sample on the same frozen car.
        // Let the display clock move between them to avoid a cached frame.
        if i < 2 {
            let evidence: serde_json::Value =
                serde_json::from_str(&world.race_vehicle_evidence(&session.engine)?)
                    .map_err(|e| e.to_string())?;
            let (mode, eye): (u32, [f64; 3]) =
                serde_json::from_value(evidence["camera"].clone()).map_err(|e| e.to_string())?;
            assert_eq!(mode, 2);
            let [x, y, z] = session.last.position;
            let radius = (eye[0] - x).hypot(eye[1] - y - 1.).hypot(eye[2] - z);
            assert!((radius - 16.).abs() < 0.001, "orbit sample {i}: {radius}");
        }
        if i == 0 {
            session.last.time_ms += 3.;
            // A slow first draw must not exhaust the following failure hold.
            app.story_result_at = Some(Instant::now() - Duration::from_millis(5001));
        }
    }
    app.story_result_at = Some(Instant::now() - Duration::from_millis(5001));
    assert!(matches!(
        app.draw_candidate(Instant::now)?,
        Some(Outcome::Finished)
    ));
    assert!(app
        .keyboard_input(
            PhysicalKey::Code(KeyCode::Enter),
            ElementState::Pressed,
            false,
            0.
        )?
        .is_none());
    assert!(app.story_result_at.is_none());
    assert!(app
        .race
        .as_ref()
        .unwrap()
        .story
        .as_ref()
        .unwrap()
        .report
        .passed
        .is_none());
    draw(&mut app)?;
    // Retrying without touching a gate must go directly to the loss.
    let s = app.session.as_mut().unwrap();
    while s.last.elapsed_ms <= limit {
        s.advance(app.clock.step_fixed(32.), &[])?;
    }
    draw(&mut app)?;
    let report = &app.race.as_ref().unwrap().story.as_ref().unwrap().report;
    assert_eq!((report.reason, report.checkpoints), (Some("timeout"), 0));
    let s = app.session.as_mut().unwrap();
    assert_eq!(
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .rider_motion(&mut s.engine)?
            .0,
        13
    );
    let Some(Sound::Bank(audio)) = &app.audio else {
        unreachable!()
    };
    assert_eq!(audio.story_test_music(), (Some(MissedTarget), true));
    Ok(())
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn checkpoint_finish_clock_after_bonus() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    finish_clock(
        story_desktop("chapter1:12:0", "village_S01")?,
        15000,
        110000,
        6,
        16,
        |_| 6.,
    )
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn drive_two_lap_finish_clock() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    finish_clock(
        story_desktop("chapter1:10:0", "village_R01")?,
        136000,
        136000,
        0,
        16,
        |_| 6.,
    )
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn checkpoint_two_laps_and_slow_frame_after_crossing() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    finish_clock(
        story_desktop("chapter_tomb:7:0", "tomb_S04")?,
        20000,
        124000,
        8,
        96,
        |_| 6.,
    )
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn drive_slow_frame_after_crossing() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    finish_clock(
        story_desktop("chapter_NewChina:18:0", "china_R01")?,
        137000,
        137000,
        0,
        96,
        |_| 6.,
    )
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn attack_slow_frame_after_crossing() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    finish_clock(
        story_desktop("chapter_fengshen2:12:0", "fengshen_S06")?,
        115000,
        115000,
        0,
        96,
        |_| 18.,
    )
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn attack_targets_slow_frame_after_crossing() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    finish_clock(
        story_desktop("chapter_black2:9:0", "china_R02_sn11")?,
        120000,
        120000,
        0,
        96,
        // The short lookahead stalls near a target. Continue sampling the
        // same route farther ahead if the section has not changed.
        |steps| 6. * f64::from(1 + steps / 12),
    )
}

fn finish_clock(
    mut app: Desktop,
    initial: u32,
    limit: u32,
    gates: u32,
    read_ms: u32,
    lookahead: impl Fn(u32) -> f64,
) -> Result<(), String> {
    let draw = |app: &mut Desktop, ms| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app
            .draw_candidate(|| now + Duration::from_millis(ms))?
            .is_none());
        Ok(())
    };
    use openkart_race_hud::finish::FinishOutcome::{BeatTarget, MissedTarget};
    let music = |app: &Desktop| {
        let Some(Sound::Bank(audio)) = &app.audio else {
            unreachable!()
        };
        audio.story_test_music().0
    };
    let mut route: Vec<[f64; 3]> = vec![];
    for offset in [None, Some(0), Some(-(read_ms as i32)), Some(16)] {
        draw(&mut app, 0)?;
        let m = app.race.as_mut().unwrap().story.as_mut().unwrap();
        let mix = AudioEngine::story_test_mixer(app.client.as_mut().unwrap(), m);
        app.audio = Some(Sound::Bank(Box::new(mix)));
        let s = app.session.as_mut().unwrap();
        assert_eq!(m.report.limit_ms, Some(initial));
        while s.last.elapsed_ms <= 0. {
            s.advance(app.clock.step_fixed(16.), &[])?;
            crate::story::post_step(Some(m), s)?;
        }
        if let Some(offset) = offset {
            let (end, positions) = route.split_last().unwrap();
            for p in positions {
                s.engine.simulation_write(s.session, 1, 0, 0, 0, p).unwrap();
                s.advance(app.clock.step_fixed(16.), &[])?;
                crate::story::post_step(Some(m), s)?;
                assert!(m.report.passed.is_none());
            }
            assert_eq!(m.report.limit_ms, Some(limit));
            let target = f64::from(limit) + f64::from(offset);
            let mut hold = [0.; 6];
            hold[..3].copy_from_slice(&s.last.position);
            while target - s.last.elapsed_ms > 16. {
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &hold)
                    .unwrap();
                s.advance(
                    app.clock
                        .step_fixed((target - s.last.elapsed_ms - 16.).min(250.)),
                    &[],
                )?;
                crate::story::post_step(Some(m), s)?;
                assert!(m.report.passed.is_none());
            }
            s.engine
                .simulation_write(s.session, 1, 0, 0, 0, end)
                .unwrap();
            draw(&mut app, 16)?;
            let s = app.session.as_ref().unwrap();
            assert!(s.last.finished);
            assert_eq!(s.last.elapsed_ms, target);
            let clock = s.last.time_ms;
            if offset <= 0 {
                assert!(app.story_result_at.is_none());
                assert!(!app.personal_settled);
                assert_eq!(music(&app), None);
                assert_eq!(
                    app.build_summary(Outcome::Finished).story.unwrap().passed,
                    None
                );
            }
            draw(&mut app, u64::from(read_ms))?;
            let next = &app.session.as_ref().unwrap().last;
            assert_eq!(next.elapsed_ms, target);
            let summary = app.build_summary(Outcome::Finished).story.unwrap();
            if offset <= 0 {
                assert_eq!(next.time_ms - clock, f64::from(read_ms));
            }
            let (reason, passed, decision) = match offset {
                n if n < 0 => ("finishLine", true, limit),
                0 => ("timeout", false, limit + read_ms),
                16 => ("timeout", false, limit + 16),
                _ => unreachable!(),
            };
            assert_eq!(summary.passed, Some(passed));
            assert_eq!(summary.reason, Some(reason));
            assert_eq!(summary.finish_ms, Some(decision));
            assert!(app.personal_settled);
            if offset == 0 {
                assert_eq!(
                    music(&app),
                    Some(if gates > 0 { BeatTarget } else { MissedTarget })
                );
            }
            assert!(app.story_result_at.is_some());
            draw(&mut app, 16)?;
            assert_eq!(
                music(&app),
                Some(if passed { BeatTarget } else { MissedTarget })
            );
            let report = app.build_summary(Outcome::Finished).story.unwrap();
            assert_eq!(
                (report.passed, report.finish_ms),
                (summary.passed, summary.finish_ms)
            );
        } else {
            // Collect only route positions. Each retry derives the gate events,
            // bonuses and physical finish from those inputs again.
            let mut section = s.last.section;
            let mut count = 0;
            while !s.last.finished && route.len() < 3000 {
                if s.last.section != section {
                    section = s.last.section;
                    count = 0;
                }
                let distance = lookahead(count);
                let p = s.engine.sample_ahead(s.session, [distance]).unwrap()[0].unwrap();
                count += 1;
                route.push(p);
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &p)
                    .unwrap();
                s.advance(app.clock.step_fixed(16.), &[])?;
                crate::story::post_step(Some(m), s)?;
            }
            assert!(s.last.finished);
            assert_eq!(m.report.checkpoints, gates);
            draw(&mut app, 16)?;
            assert_eq!(
                app.build_summary(Outcome::Finished).story.unwrap().passed,
                Some(true)
            );
        }
        *app.story_result_at.as_mut().expect("story result") =
            Instant::now() - Duration::from_millis(5001);
        assert!(matches!(
            app.draw_candidate(Instant::now)?,
            Some(Outcome::Finished)
        ));
        app.restart_race()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn stay_timeout_replaces_the_visible_countdown() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    let mut app = story_desktop("chapter_camelot:15:0", "camelot_S02")?;
    let draw = |app: &mut Desktop| -> Result<bool, String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app.draw_candidate(|| now)?.is_none());
        Ok(app
            .world
            .as_mut()
            .unwrap()
            .legacy()?
            .hud
            .stay_countdown_visible())
    };
    for _ in 0..2 {
        assert!(!draw(&mut app)?);
        let m = app.race.as_mut().unwrap().story.as_mut().unwrap();
        let s = app.session.as_mut().unwrap();
        let limit = f64::from(m.report.limit_ms.unwrap());
        while s.last.elapsed_ms < limit - 1600. {
            let dt = (limit - 1600. - s.last.elapsed_ms).min(64.);
            s.advance(app.clock.step_fixed(dt), &[])?;
            s.last.position = m.stay_center();
            s.last.position[0] += 25.;
            assert!(!crate::story::post_step(Some(m), s)?.0);
        }
        for _ in 0..25 {
            s.advance(app.clock.step_fixed(64.), &[])?;
            s.last.position = m.stay_center();
            assert!(!crate::story::post_step(Some(m), s)?.0);
        }
        assert_eq!(s.last.elapsed_ms, limit);
        assert!(draw(&mut app)?);
        let s = app.session.as_mut().unwrap();
        s.advance(app.clock.step_fixed(16.), &[])?;
        s.last.position = app
            .race
            .as_ref()
            .unwrap()
            .story
            .as_ref()
            .unwrap()
            .stay_center();
        assert!(!draw(&mut app)?);
        let report = &app.race.as_ref().unwrap().story.as_ref().unwrap().report;
        assert_eq!(report.reason, Some("timeout"));
        assert_eq!(report.zone.as_ref().unwrap().held_ms, 1616);
        assert!(!app.session.as_ref().unwrap().last.finished);
        app.restart_race()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn static_time_attack_escape_keeps_only_live_backlog() -> Result<(), String> {
    use crate::{RaceMode, RaceOptions, RacePack, Records, Region};
    use ElementState::{Pressed, Released};
    use KeyCode::{ArrowUp, Escape};
    if ran_in_fresh_process() {
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let ids = ["tomb_R01", "dragonSaberX", "bazzi"];
    let (pack, _) = RacePack::discover_for_race(&data, Region::Cn, Some(ids), &mut |_| {})?;
    let race = Race::load_from_pack(
        pack.with_records(Records::Disabled),
        ids[0],
        ids[1],
        ids[2],
        RaceOptions {
            mode: RaceMode::TimeAttack,
            ..RaceOptions::new(1)
        },
        None,
        None,
        &mut |_| {},
    )?;
    let mut app = mount_offscreen_race(race, [480, 270])?;
    assert!(!app.session.as_ref().unwrap().step_track_scene);
    let key = |app: &mut Desktop, code, state| -> Result<(), String> {
        assert!(app
            .keyboard_input(PhysicalKey::Code(code), state, false, 0.)?
            .is_none());
        Ok(())
    };
    let draw = |app: &mut Desktop, dt| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app
            .draw_candidate(|| now + Duration::from_millis(dt))?
            .is_none());
        Ok(())
    };
    let mut reference = Vec::new();
    for paused in [false, true] {
        if paused {
            app.restart_race()?;
            app.send_display(RaceDisplayEvent::RaceRestarted);
        }
        draw(&mut app, 0)?;
        for _ in 0..48 {
            if app.session.as_ref().unwrap().last.phase == 2 {
                break;
            }
            draw(&mut app, 500)?;
        }
        assert_eq!(app.session.as_ref().unwrap().last.phase, 2);
        key(&mut app, ArrowUp, Pressed)?;
        draw(&mut app, 100)?;
        key(&mut app, ArrowUp, Released)?;
        draw(&mut app, 100)?;
        let mut trace = Vec::new();
        // The next driving frame must also consume the final 1 ms slice.
        for backlog in [0., 201.] {
            if backlog > 0. {
                draw(&mut app, 701)?;
            }
            assert_eq!(app.clock.accumulator_ms(), backlog);
            let start = app.clock.sim_ms();
            let elapsed = app.session.as_ref().unwrap().last.elapsed_ms;
            if paused {
                key(&mut app, Escape, Pressed)?;
                key(&mut app, Escape, Released)?;
                assert!(app.pause_menu_open());
                draw(&mut app, 700)?;
                assert_eq!(app.session.as_ref().unwrap().last.phase, 5);
                key(&mut app, Escape, Pressed)?;
                key(&mut app, Escape, Released)?;
                assert!(!app.pause_menu_open());
            }
            let frozen = (app.clock.sim_ms() - start, app.clock.accumulator_ms());
            draw(&mut app, 16)?;
            let last = &app.session.as_ref().unwrap().last;
            assert_eq!(last.phase, 2);
            trace.push((
                frozen,
                app.clock.sim_ms() - start,
                last.elapsed_ms - elapsed,
                app.clock.accumulator_ms(),
            ));
        }
        if paused {
            assert_eq!(trace, reference);
        } else {
            assert_eq!(
                trace,
                [((0., 0.), 16., 16., 0.), ((0., 201.), 217., 217., 0.)]
            );
            reference = trace;
        }
    }
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn story_trace_escape_freezes_then_resumes_the_same_pursuit() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }

    check_story_pause("chapter_tomb:3:0", "tomb_R01", false, "lostContact")
}

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn story_dynamic_pause_keeps_the_moving_road_in_sync() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    check_story_pause("chapter_camelot2:9:0", "camelot_S06", true, "timeout")
}

fn check_story_pause(
    selector: &str,
    track: &str,
    moving: bool,
    failure: &str,
) -> Result<(), String> {
    use ElementState::{Pressed, Released};
    use KeyCode::{ArrowUp, Enter, Escape};
    let mut app = story_desktop(selector, track)?;
    let key = |app: &mut Desktop, code, state, repeat| -> Result<(), String> {
        assert!(app
            .keyboard_input(PhysicalKey::Code(code), state, repeat, 0.)?
            .is_none());
        Ok(())
    };
    let draw = |app: &mut Desktop, dt: u64| -> Result<(), String> {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app
            .draw_candidate(|| now + Duration::from_millis(dt))?
            .is_none());
        Ok(())
    };
    let snapshot = |app: &mut Desktop| {
        let session = app.session.as_mut().unwrap();
        assert_eq!(session.step_track_scene, moving);
        let center = moving.then(|| {
            let handle = session.story_track.as_ref().unwrap().moving_roads[0];
            session
                .engine
                .simulation_read(session.session, 5, 1, handle, 15, 3)
                .unwrap()
        });
        let last = &session.last;
        let report = &app.race.as_ref().unwrap().story.as_ref().unwrap().report;
        (
            last.time_ms,
            last.elapsed_ms,
            last.position,
            last.speed_kmh,
            report.lead_m,
            report.distance_m,
            report.collisions,
            report.checkpoints,
            report.finish_ms,
            report.reason,
            center,
            app.clock.sim_ms(),
        )
    };
    let mut reference = Vec::new();
    for attempt in 0..2 {
        draw(&mut app, 0)?;
        draw(&mut app, 100)?;
        assert_eq!(app.session.as_ref().unwrap().last.phase, 1);
        assert!(app.story_result_at.is_none());
        let countdown = snapshot(&mut app);
        key(&mut app, Escape, Pressed, false)?;
        key(&mut app, Escape, Released, false)?;
        assert_eq!(app.session.as_ref().unwrap().last.phase, 1);
        assert_eq!(snapshot(&mut app), countdown);
        for _ in 0..24 {
            if app.session.as_ref().unwrap().last.phase == 2 {
                break;
            }
            draw(&mut app, 500)?;
        }
        assert_eq!(app.session.as_ref().unwrap().last.phase, 2);
        key(&mut app, ArrowUp, Pressed, false)?;
        draw(&mut app, 100)?;
        assert!(app.input.action_state[2]);
        let driving = snapshot(&mut app);
        assert!(driving.8.is_none());
        if !moving {
            assert!(driving.5.is_some());
        }
        eprintln!(
            "ESC13 driving {attempt} dynamic={} sim={} {driving:?}",
            app.session.as_ref().unwrap().step_track_scene,
            app.clock.sim_ms()
        );
        if attempt == 1 {
            key(&mut app, Escape, Pressed, false)?;
            assert!(app.pause_menu_open());
            key(&mut app, Escape, Pressed, true)?;
            key(&mut app, Escape, Released, false)?;
            assert!(app.input.keys.is_empty() && app.input.pending_edges.is_empty());
            assert_eq!(app.input.action_state, [false; 8]);
            key(&mut app, ArrowUp, Released, false)?;
            // The uninterrupted run has already established a natural failure deadline.
            let held_wall_ms = reference.len() as u64 * 250 + 1000;
            for delta in [250, held_wall_ms, 16] {
                draw(&mut app, delta)?;
                let frozen = snapshot(&mut app);
                eprintln!(
                    "ESC13 paused +{delta} sim={} backlog={} phase={} {frozen:?}",
                    app.clock.sim_ms(),
                    app.clock.accumulator_ms(),
                    app.session.as_ref().unwrap().last.phase
                );
                assert!(app.pause_menu_open());
                assert_eq!(frozen, driving);
                assert!(app.story_result_at.is_none());
            }
            key(&mut app, Escape, Pressed, false)?;
            key(&mut app, Escape, Released, false)?;
            assert!(!app.pause_menu_open());
            assert_eq!(app.session.as_ref().unwrap().last.phase, 2);
            assert_eq!(app.input.action_state, [false; 8]);
        } else {
            key(&mut app, ArrowUp, Released, false)?;
        }
        // Compare each active draw with the same inputs on the uninterrupted run.
        let mut trace = Vec::new();
        for _ in 0..200 {
            draw(&mut app, 250)?;
            let sample = snapshot(&mut app);
            trace.push(sample);
            if app.story_result_at.is_some() {
                break;
            }
        }
        let report = &app.race.as_ref().unwrap().story.as_ref().unwrap().report;
        assert_eq!((report.passed, report.reason), (Some(false), Some(failure)));
        if attempt == 0 {
            if moving {
                assert!(trace.iter().any(|sample| sample.10 != driving.10));
            }
            reference = trace;
        } else {
            eprintln!(
                "ESC13 first={:?} last={:?} samples={}",
                trace.first(),
                trace.last(),
                trace.len()
            );
            assert_eq!(trace.len(), reference.len());
            for (i, (a, b)) in trace.iter().zip(&reference).enumerate() {
                assert_eq!(a, b, "effective sample {i}");
            }
        }
        key(&mut app, Enter, Pressed, false)?;
        assert!(app.story_result_at.is_none());
        assert_eq!(app.clock.sim_ms(), 0.);
        assert_eq!(app.clock.accumulator_ms(), 0.);
        let report = &app.race.as_ref().unwrap().story.as_ref().unwrap().report;
        assert!(
            report.passed.is_none() && report.distance_m.is_none() && report.finish_ms.is_none()
        );
    }
    draw(&mut app, 0)?;
    app.release_candidate();
    Ok(())
}
