use super::*;

fn pickup_input(run: &mut Run, input: &mut DesktopInput, tick: u32, at: f64) -> Result<(), String> {
    let local = run.session.roster().entries()[0].participant;
    let row = run.session.observe(local)?;
    let x = row.ahead[1].or(row.ahead[0]).unwrap_or_default()[0];
    input.logical("forward", tick >= 186, at);
    input.logical("boost", tick == 470, at);
    input.logical("left", x > 2., at);
    input.logical("right", x < -2., at);
    Ok(())
}

pub(super) fn drive_pickup(
    run: &mut Run,
    display: &mut NormalRaceDisplay,
    clock: &mut SimulationClock,
    input: &mut DesktopInput,
    ticks: &mut u32,
) -> Result<crate::RolloutFrame, String> {
    use openkart_race_engine::race_display_handoff::RaceDisplayEvent;
    display.event(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    display.event(RaceDisplayEvent::FramePresented);
    for tick in 1..900 {
        pickup_input(run, input, tick, f64::from(tick * crate::TICK_MS))?;
        let frame = run.present(display, clock, input, ticks, f64::from(crate::TICK_MS))?;
        if run.finished() {
            assert!(run.session.verdict().unwrap().passed);
            return frame.ok_or_else(|| "Missing pickup finish".into());
        }
    }
    Err("Pickup lesson did not finish".into())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an offscreen GPU"]
fn school_scene() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    // A GPU app owns process-wide state. Use one process per course and
    // report every broken launch in one run, including late-loading artwork.
    let Ok(step) = std::env::var("OPENKART_TEST_SCHOOL") else {
        let mut failed = Vec::new();
        for course in lessons::list(&data)? {
            let lessons::Id::School(step) = course.key else {
                continue;
            };
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--ignored",
                    "--exact",
                    std::thread::current().name().unwrap(),
                ])
                .env("OPENKART_TEST_SCHOOL", step.to_string());
            if let Some(out) = std::env::var_os("OPENKART_TEST_SCHOOL_CAPTURE") {
                child.env(
                    "OPENKART_TEST_SCHOOL_CAPTURE",
                    PathBuf::from(out).with_extension(format!("{step}.png")),
                );
            }
            let result = child.output().map_err(|e| e.to_string())?;
            if !result.status.success()
                || !String::from_utf8_lossy(&result.stdout).contains("1 passed")
            {
                eprintln!(
                    "school-{step} {} {}",
                    String::from_utf8_lossy(&result.stdout),
                    String::from_utf8_lossy(&result.stderr)
                );
                failed.push(step);
            }
        }
        assert!(failed.is_empty(), "failed school scenes {failed:?}");
        return Ok(());
    };
    let step = step.parse::<u8>().map_err(|e| e.to_string())?;
    let id = lessons::Id::School(step);
    let course = lessons::list(&data)?
        .into_iter()
        .find(|c| c.key == id)
        .unwrap();
    let kart = course.school_kart.as_deref().unwrap();
    let (session, prepared) =
        lessons::Session::prepare_session(&data, dir.path(), id, kart, "dao")?;
    let race = match prepared {
        Some(r) => r.0,
        None => session.course().prepare(&data, kart, "dao")?.0,
    };
    let mut app = Desktop::for_lesson(race, Box::new(session), DesktopOptions::new(960, 540))?;
    let mut client = app.race.as_mut().unwrap().scene_client()?.unwrap();
    let size = [960, 540];
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    let (boot, mut world, bank) = app.build_candidate(&mut gpu, &mut client)?;
    bank.unwrap().check_school_results(&mut client)?;
    world.offscreen = true;
    let mut run = app.lesson.take().unwrap();
    let mut obs = crate::FrameObservation::default();
    if matches!(
        course.kind,
        lessons::Kind::Items(_)
            | lessons::Kind::Targets
            | lessons::Kind::Devil
            | lessons::Kind::Swap
            | lessons::Kind::ChangeItem
            | lessons::Kind::Ranked
    ) {
        assert!(
            run.items.is_some(),
            "Missing item media for {:?}",
            course.kind
        );
    }
    if course.kind == lessons::Kind::Ranked {
        assert_eq!(
            run.session.school_actors().len() + 1,
            run.session.roster().entries().len()
        );
    }
    let now = match step {
        1 => 7408.,
        4 => 3952.,
        21 => 3088.,
        // School opponents have a head start and may round the first
        // corner before GO. Capture them during the countdown.
        15 | 22 | 26 => 4208.,
        _ => 4608.,
    };
    if step == 3 {
        app.input.press(KeyCode::ArrowUp, false, 3000.);
        for tick in 1..(now as u32 / crate::TICK_MS) {
            let moving = run
                .drive(
                    &mut app.input,
                    f64::from(tick * crate::TICK_MS),
                    &mut app.ticks,
                )?
                .unwrap();
            assert!(!moving.wrong_way, "tick {tick}");
        }
    }
    if step == 4 {
        app.input.press(KeyCode::ControlLeft, false, 3800.);
    }
    let frame = if step == 2 {
        use openkart_race_engine::race_display_handoff::RaceDisplayEvent;
        let display = &mut app.display;
        let finish = drive_pickup(
            &mut run,
            display,
            &mut app.clock,
            &mut app.input,
            &mut app.ticks,
        )?;
        world.project_drivers(&mut gpu, &[finish], app.ticks, None, [false; 8])?;
        let mut shown = None;
        for _ in 0..60 {
            display.event(RaceDisplayEvent::FinishPresented {
                stage: openkart_race_hud::finish::FinishStage::Finish,
                results_visible: false,
                lifecycle_complete: false,
                cue_complete: false,
                settlement_complete: true,
            });
            shown = run.present(display, &mut app.clock, &mut app.input, &mut app.ticks, 16.)?;
        }
        shown.unwrap()
    } else {
        run.drive(&mut app.input, now, &mut app.ticks)?.unwrap()
    };
    if course.kind == lessons::Kind::Ranked {
        assert!(frame.rider.is_some());
    }
    if matches!(step, 1 | 4 | 7 | 19) {
        assert_eq!(frame.slot_count, 1);
    }
    if step == 8 {
        assert_eq!(frame.slot_count, 2);
    }
    if step == 21 {
        let opp = app
            .race
            .as_ref()
            .unwrap()
            .ghost_playback
            .as_ref()
            .unwrap()
            .sampler()?
            .sample(0.)?;
        let [x, y, z] = opp.position;
        let distance = frame
            .position
            .into_iter()
            .zip([x, z, -y])
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt();
        eprintln!("grid distance {distance}");
        assert!(distance > 1.5);
    }
    if step == 3 {
        assert!(!frame.wrong_way && frame.speed_kmh > 0.);
    }
    if matches!(step, 1 | 4) {
        assert!(run.hint.is_some());
    }
    world.project_drivers(&mut gpu, &[frame], app.ticks, None, [false; 8])?;
    obs.project(&frame, app.ticks, false);
    world.update_school_fleet(&mut gpu, &mut run.session)?;
    world.hud.set_lesson_hint(run.hint);
    world.hud.story_result_age_ms = run.project_result(&mut obs);
    if let Some(items) = run.items.as_mut() {
        world.update_items(&mut gpu, items, items.view.now, &obs)?;
    }
    world
        .draw(
            &mut gpu,
            &mut client,
            &obs,
            0.,
            course.laps,
            ViewportMetrics::from_physical(size, 1.),
            (false, None),
        )
        .map_err(|e| e.to_string())?;
    if let Some(out) = std::env::var_os("OPENKART_TEST_SCHOOL_CAPTURE") {
        world
            .save_png(&mut gpu, &PathBuf::from(out))
            .map_err(|e| e.to_string())?;
    }
    if course.kind == lessons::Kind::Ranked {
        let racing = run.drive(&mut app.input, 8064., &mut app.ticks)?.unwrap();
        assert_eq!(racing.phase, 2);
        assert_eq!(racing.camera_mode, 1, "still in the opening camera");
        assert!(racing.rider.is_some());
        world.update_school_fleet(&mut gpu, &mut run.session)?;
    }
    if step == 4 {
        run.retry(0.)?;
        app.input.clear();
        app.ticks = 0;
        app.input.press(KeyCode::ArrowUp, false, 186. * 16.);
        app.input.press(KeyCode::ArrowRight, false, 201. * 16.);
        app.input.press(KeyCode::ControlLeft, false, 211. * 16.);
        app.input.release(KeyCode::ControlLeft, 219. * 16.);
        app.input.release(KeyCode::ArrowRight, 250. * 16.);
        let mut locked = false;
        let mut launched = false;
        for tick in 1..400 {
            run.drive(
                &mut app.input,
                f64::from(tick * crate::TICK_MS),
                &mut app.ticks,
            )?;
            let media = run.items.as_ref().unwrap();
            locked |= media.view.aim(0) == Some(Some(1));
            launched |= media.placement("rocket", 0, media.view.now).is_some();
            if run.finished() {
                break;
            }
        }
        assert!(
            locked && launched && run.session.verdict().is_some_and(|v| v.passed),
            "locked={locked} launched={launched} verdict={:?}",
            run.session.verdict()
        );
    }
    world.dispose(&mut gpu);
    drop(boot);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_pause_and_grid_after_reset() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let step = std::env::var("OPENKART_TEST_SCHOOL").unwrap_or_else(|_| "4".into());
    let step = step.parse::<u8>().map_err(|e| e.to_string())?;
    let id = lessons::Id::School(step);
    let course = lessons::list(&data)?
        .into_iter()
        .find(|c| c.key == id)
        .unwrap();
    let kart = course.school_kart.as_deref().unwrap();
    let (session, prepared) =
        lessons::Session::prepare_session(&data, dir.path(), id, kart, "dao")?;
    let race = match prepared {
        Some(r) => r.0,
        None => session.course().prepare(&data, kart, "dao")?.0,
    };
    let mut app = Desktop::for_lesson(race, Box::new(session), DesktopOptions::new(960, 540))?;

    let size = [960, 540];
    let gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    let client = app.race.as_mut().unwrap().scene_client()?;
    app.send_display(RaceDisplayEvent::BeginEntry {
        previous_owns_simulation: false,
    });
    app.mount_candidate(gpu, client)?;
    app.audio = None;
    app.clock = SimulationClock::with_max_frame_advance(300000.);
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    app.world.as_mut().unwrap().legacy()?.offscreen = true;
    let racers = if course.kind == lessons::Kind::OutRun {
        2
    } else {
        app.lesson
            .as_ref()
            .unwrap()
            .session
            .roster()
            .entries()
            .len()
    };
    let draw = |app: &mut Desktop, delta: u64| -> Result<(), String> {
        let start = Instant::now();
        app.pacing = FramePacing::new(start);
        assert!(app
            .draw_candidate(|| start + Duration::from_millis(delta))?
            .is_none());
        let session = app.session.as_mut().unwrap();
        let scene = app.world.as_mut().unwrap().legacy()?;
        let cards = app.lesson.as_ref().unwrap().session.changer_count();
        scene
            .hud
            .check_school_hud(&course, &session.last, racers, cards);
        if session.last.phase == 3 {
            let result = session.last.finish_outcome.expect("missing lesson result");
            assert_eq!(
                scene.rider_motion(&mut session.engine)?.0,
                result.rider_motion()
            );
            if course.kind == lessons::Kind::OutRun {
                assert_eq!(
                    scene.replay_motion(&mut session.engine)? == 12,
                    result == openkart_race_hud::finish::FinishOutcome::MissedTarget
                );
            }
        }
        Ok(())
    };
    let esc = |app: &mut Desktop| {
        app.keyboard_input(
            PhysicalKey::Code(KeyCode::Escape),
            ElementState::Pressed,
            false,
            0.,
        )
    };
    let running = if course.kind == lessons::Kind::Ranked {
        8016
    } else {
        4016
    };
    draw(&mut app, 0)?;
    draw(&mut app, running)?;
    let ticks = app.ticks;
    let now = app.session.as_ref().unwrap().last.elapsed_ms;
    assert!(esc(&mut app)?.is_none(), "Esc exited the lesson");
    assert!(app.pause_menu_open());
    draw(&mut app, 12000)?;
    assert_eq!(app.ticks, ticks);
    assert_eq!(app.session.as_ref().unwrap().last.elapsed_ms, now);
    assert!(esc(&mut app)?.is_none());
    assert!(!app.pause_menu_open());
    draw(&mut app, 16)?;
    assert_eq!(app.ticks, ticks + 1);
    if let Some(limit) = course.limit_ms.filter(|&ms| ms > 0) {
        draw(&mut app, u64::from(limit))?;
        assert_eq!(
            app.session.as_ref().unwrap().last.finish_outcome,
            Some(openkart_race_hud::finish::FinishOutcome::MissedTarget)
        );
        draw(&mut app, 5000)?;
        assert!(!app.session.as_ref().unwrap().last.results_complete);
        draw(&mut app, 1)?;
        assert!(app.session.as_ref().unwrap().last.results_complete);
        assert!(app
            .keyboard_input(
                PhysicalKey::Code(KeyCode::Enter),
                ElementState::Pressed,
                false,
                0.
            )?
            .is_none());
        draw(&mut app, 0)?;
        draw(&mut app, running)?;
    }
    assert!(esc(&mut app)?.is_none());
    assert!(app.pause_input(PauseIntent::Retry)?.is_none());
    assert_eq!(app.ticks, 0);
    draw(&mut app, 0)?;
    draw(&mut app, running)?;
    assert!(esc(&mut app)?.is_none());
    assert_eq!(app.pause_input(PauseIntent::Leave)?, Some(Outcome::Quit));
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_tutorial_sequence() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let sequence = lessons::Tutorial::load(&data)?;
    assert_eq!(
        sequence.steps(),
        &[lessons::Id::School(1), lessons::Id::School(2)]
    );
    if let Some(dir) = std::env::var_os("OPENKART_TEST_TUTORIAL_DIR") {
        let step = std::env::var("OPENKART_TEST_SCHOOL")
            .unwrap()
            .parse::<u8>()
            .unwrap();
        let passed = run_tutorial_step(data, step, std::path::Path::new(&dir))?;
        println!("tutorial_passed={passed}");
        return Ok(());
    }
    let dir = tempfile::tempdir().unwrap();
    let courses = lessons::list(&data)?;
    // Repeat with the same profile, but leave the first window from pause.
    // Its previous pass must neither advance to the second step nor be lost.
    for leave in [false, true] {
        let mut visited = Vec::new();
        let completed = sequence.run(|key| {
            let lessons::Id::School(step) = key else {
                unreachable!()
            };
            visited.push(key);
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--ignored",
                    "--exact",
                    "--nocapture",
                    std::thread::current().name().unwrap(),
                ])
                .env("OPENKART_TEST_SCHOOL", step.to_string())
                .env("OPENKART_TEST_TUTORIAL_DIR", dir.path());
            if leave {
                child.env("OPENKART_TEST_TUTORIAL_LEAVE", "1");
            }
            let result = child.output().map_err(|e| e.to_string())?;
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "school-{step} {stdout} {}",
                String::from_utf8_lossy(&result.stderr)
            );
            let progress = lessons::Progress::read(dir.path()).unwrap();
            let expected = if leave {
                sequence.steps()
            } else {
                visited.as_slice()
            };
            for course in &courses {
                assert_eq!(
                    progress.completion_ms(course).is_some(),
                    expected.contains(&course.key),
                    "{:?}",
                    course.key
                );
            }
            stdout
                .split_once("tutorial_passed=")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap()
                .parse::<bool>()
                .map_err(|e| e.to_string())
        })?;
        assert_eq!(completed, !leave);
        let expected = if leave {
            &sequence.steps()[..1]
        } else {
            sequence.steps()
        };
        assert_eq!(visited, expected);
    }
    Ok(())
}

fn mount_school(
    data: &std::path::Path,
    step: u8,
    directory: &std::path::Path,
    tutorial: bool,
) -> Result<(Desktop, lessons::Course), String> {
    let id = lessons::Id::School(step);
    let course = lessons::list(data)?
        .into_iter()
        .find(|c| c.key == id)
        .unwrap();
    let size = [640, 360];
    let mut app = lessons::Session::prepare_desktop(
        data,
        directory,
        id,
        course.school_kart.as_deref().unwrap(),
        "dao",
        DesktopOptions::new(size[0], size[1]),
        tutorial,
    )?;
    let gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(|e| e.to_string())?;
    let client = app.race.as_mut().unwrap().scene_client()?;
    app.send_display(RaceDisplayEvent::BeginEntry {
        previous_owns_simulation: false,
    });
    app.mount_candidate(gpu, client)?;
    app.audio = None;
    app.clock = SimulationClock::with_max_frame_advance(300000.);
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    app.world.as_mut().unwrap().legacy()?.offscreen = true;
    Ok((app, course))
}

fn draw_school(app: &mut Desktop, delta: u64) -> Result<(), String> {
    let start = Instant::now();
    app.pacing = FramePacing::new(start);
    assert!(app
        .draw_candidate(|| start + Duration::from_millis(delta))?
        .is_none());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_swap_moves_the_mounted_slots() -> Result<(), String> {
    if crate::desktop::tests::ran_in_fresh_process() {
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (mut app, course) = mount_school(&data, 8, dir.path(), false)?;
    draw_school(&mut app, 0)?;
    draw_school(&mut app, 3488)?;
    // Both presses land before the next draw. The second is blocked
    // and must not restart the motion or spend another card.
    app.input.press(KeyCode::KeyS, false, 3520.);
    app.input.release(KeyCode::KeyS, 3536.);
    app.input.press(KeyCode::KeyS, false, 3552.);
    for (delta, front_y, reserve_y, front_width) in [
        (128, 5., 43., 81.6),        // 96 ms into travel
        (0, 5., 43., 81.6),          // redraw
        (176, 17.56, 18.96, 104.88), // 272 ms, settling
        (80, 24., 24., 92.),         // 352 ms, at rest
    ] {
        draw_school(&mut app, delta)?;
        let lesson = app.lesson.as_ref().unwrap();
        assert_eq!(lesson.session.cards(), Some(4));
        let s = app.session.as_mut().unwrap();
        let hud = &app.world.as_mut().unwrap().legacy()?.hud;
        hud.check_school_hud(&course, &s.last, 1, Some(4));
        assert_eq!(s.last.slots, [5., 13., -1.]);
        let [key, card, front, reserve, first, second] = hud.school_swap_bounds(&mut s.engine)?;
        assert_eq!(key, [209., 28., 34., 34.]);
        assert_eq!(card, [243., 28., 34., 34.]);
        assert!((front[1] - front_y).abs() < 0.001);
        assert!((reserve[1] - reserve_y).abs() < 0.001);
        assert!((front[2] - front_width).abs() < 0.001);
        for (item, frame) in [(first, front), (second, reserve)] {
            assert!((item[0] - frame[0] - 4.).abs() < 0.001);
            assert!((item[1] - frame[1] - 4.).abs() < 0.001);
        }
    }
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_duel_launch() -> Result<(), String> {
    if crate::desktop::tests::ran_in_fresh_process() {
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = mount_school(&data, 21, dir.path(), false)?;
    for delta in [0, 1808, 1088, 240, 400] {
        draw_school(&mut app, delta)?;
        let s = app.session.as_mut().unwrap();
        let scene = app.world.as_mut().unwrap().legacy()?;
        let motion = scene.replay_motion(&mut s.engine)?;
        let started = s.last.phase == 2;
        assert_eq!(motion, if started { 14 } else { 3 });
        let evidence: serde_json::Value =
            serde_json::from_str(&scene.race_vehicle_evidence(&s.engine)?).unwrap();
        let mounts = evidence["participantBoosters"].as_array().unwrap();
        assert!(!mounts.is_empty());
        assert_eq!(
            mounts
                .iter()
                .any(|m| m["visible"] == true && m["indices"].as_u64().unwrap() > 0),
            started
        );
    }
    app.release_candidate();
    Ok(())
}

fn check_turn_camera(step: u8) -> Result<(), String> {
    if crate::desktop::tests::ran_in_fresh_process() {
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = mount_school(&data, step, dir.path(), false)?;
    let loaded = app
        .world
        .as_mut()
        .unwrap()
        .legacy()?
        .hud
        .loaded_lesson_hints();
    let expected: std::collections::BTreeSet<_> = app
        .lesson
        .as_ref()
        .unwrap()
        .session
        .route_actions()
        .collect();
    assert!(!expected.is_empty());
    assert_eq!(loaded, expected.into_iter().collect::<Vec<_>>());
    let camera = |app: &mut Desktop| {
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .follow_camera(&app.session.as_ref().unwrap().engine)
    };
    draw_school(&mut app, 0)?;
    assert!(app.input.logical("forward", true, 3000.));
    draw_school(&mut app, 4480)?;
    assert!(app.input.logical("left", true, 4496.));
    for _ in 0..16 {
        draw_school(&mut app, 16)?;
    }
    // Two samples in one driving step. The host substep remainder goes
    // from 1 ms to 0 ms without a new lesson tick.
    draw_school(&mut app, 17)?;
    let first = camera(&mut app)?;
    let ticks = app.ticks;
    assert_eq!(app.clock.accumulator_ms(), 1.);
    assert_eq!(app.lesson.as_ref().unwrap().hint.is_some(), step == 6);
    assert_eq!(
        app.world
            .as_mut()
            .unwrap()
            .legacy()?
            .hud
            .loaded_lesson_hints(),
        loaded
    );
    draw_school(&mut app, 9)?;
    assert_eq!(ticks, app.ticks);
    assert_eq!(app.clock.accumulator_ms(), 0.);
    let second = camera(&mut app)?;
    assert_ne!(first, second, "driver froze between two committed steps");
    let turn = (40..43)
        .map(|i| (first[i] - second[i]).powi(2))
        .sum::<f64>()
        .sqrt();
    assert!(turn < 0.04, "camera snapped on a clock wrap: {turn}");
    draw_school(&mut app, 0)?;
    assert_eq!(
        second,
        camera(&mut app)?,
        "a redraw advanced the same pose twice"
    );
    draw_school(&mut app, 6)?;
    assert_eq!(app.ticks, ticks + 1);
    assert_ne!(second, camera(&mut app)?, "camera froze on the next pose");
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_turn_camera_without_hint() -> Result<(), String> {
    check_turn_camera(3)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_turn_camera_with_drift_hint() -> Result<(), String> {
    check_turn_camera(6)
}

fn run_tutorial_step(data: PathBuf, step: u8, directory: &std::path::Path) -> Result<bool, String> {
    use openkart_race_hud::finish::FinishOutcome;
    let (mut app, course) = mount_school(&data, step, directory, true)?;
    let draw = |app: &mut Desktop, delta: u64| -> Result<Option<Outcome>, String> {
        let start = Instant::now();
        app.pacing = FramePacing::new(start);
        let result = app
            .draw_candidate(|| start + Duration::from_millis(delta))
            .unwrap_or_else(|err| panic!("school-{step}, {} ticks, +{delta} ms: {err}", app.ticks));
        let s = app.session.as_mut().unwrap();
        assert_eq!(
            result,
            (s.last.results_complete && s.last.finish_outcome == Some(FinishOutcome::BeatTarget))
                .then_some(Outcome::Finished)
        );
        let scene = app.world.as_mut().unwrap().legacy()?;
        let cards = app.lesson.as_ref().unwrap().session.changer_count();
        scene.hud.check_school_hud(&course, &s.last, 1, cards);
        if s.last.phase == 3 {
            let result = s.last.finish_outcome.expect("missing lesson result");
            assert_eq!(scene.rider_motion(&mut s.engine)?.0, result.rider_motion());
        }
        Ok(result)
    };
    let key = |app: &mut Desktop, code| {
        app.keyboard_input(PhysicalKey::Code(code), ElementState::Pressed, false, 0.)
    };
    let running = 4016;
    draw(&mut app, 0)?;
    draw(&mut app, running)?;
    let ticks = app.ticks;
    let now = app.session.as_ref().unwrap().last.elapsed_ms;
    assert!(
        key(&mut app, KeyCode::Escape)?.is_none(),
        "Esc exited the lesson"
    );
    assert!(app.pause_menu_open());
    if std::env::var_os("OPENKART_TEST_TUTORIAL_LEAVE").is_some() {
        let exit = app.pause_input(PauseIntent::Leave)?.expect("pause exit");
        app.release_candidate();
        return Ok(app.tutorial_passed(exit));
    }
    draw(&mut app, 12000)?;
    assert_eq!(app.ticks, ticks);
    assert_eq!(app.session.as_ref().unwrap().last.elapsed_ms, now);
    assert!(key(&mut app, KeyCode::Escape)?.is_none());
    assert!(!app.pause_menu_open());
    draw(&mut app, 16)?;
    assert_eq!(app.ticks, ticks + 1);
    if let Some(limit) = course.limit_ms.filter(|ms| *ms > 0) {
        draw(&mut app, u64::from(limit))?;
        assert_eq!(
            app.session.as_ref().unwrap().last.finish_outcome,
            Some(FinishOutcome::MissedTarget)
        );
        draw(&mut app, 5000)?;
        assert!(!app.session.as_ref().unwrap().last.results_complete);
        assert!(key(&mut app, KeyCode::Enter)?.is_none());
        assert!(app.lesson.as_ref().unwrap().finished());
        draw(&mut app, 1)?;
        assert!(app.session.as_ref().unwrap().last.results_complete);
        assert!(app.pause_menu_open());
        assert!(!app.lesson.as_ref().unwrap().advance_tutorial());
        {
            assert_eq!(key(&mut app, KeyCode::Escape)?, Some(Outcome::Quit));
            for focus in [PauseIntent::Retry, PauseIntent::Leave, PauseIntent::Retry] {
                assert!(key(&mut app, KeyCode::ArrowRight)?.is_none());
                assert_eq!(app.pause_keyboard.focused(), Some(focus));
            }
            assert!(key(&mut app, KeyCode::Enter)?.is_none());
            assert!(app
                .keyboard_input(
                    PhysicalKey::Code(KeyCode::Enter),
                    ElementState::Released,
                    false,
                    0.
                )?
                .is_none());
        }
    } else {
        assert_eq!(course.kind, lessons::Kind::Driving);
        assert!(key(&mut app, KeyCode::Escape)?.is_none());
        assert!(app.pause_input(PauseIntent::Retry)?.is_none());
    }
    assert_eq!(
        lessons::Progress::read(directory)
            .unwrap()
            .completion_ms(&course),
        None
    );
    draw(&mut app, 0)?;
    assert!(!app.session.as_ref().unwrap().last.finished);
    assert_eq!(app.ticks, 0);
    if course.kind == lessons::Kind::Driving {
        let mut direction = 0;
        for _ in 0..160 {
            let at = app.clock.sim_ms() + f64::from(TICK_MS);
            for (name, down) in [
                ("forward", direction != 1),
                ("brake", direction == 1),
                ("right", direction == 2),
                ("left", direction == 3),
            ] {
                assert!(app.input.logical(name, down, at));
            }
            draw(&mut app, 32 * u64::from(TICK_MS))?;
            if app.muted_frame_cues.contains(&LESSON_OK_CUE) {
                direction += 1;
            }
            if app.lesson.as_ref().unwrap().finished() {
                break;
            }
        }
        assert_eq!(direction, 3);
    } else {
        for tick in 1..900 {
            let at = app.clock.sim_ms() + f64::from(crate::TICK_MS);
            pickup_input(app.lesson.as_mut().unwrap(), &mut app.input, tick, at)?;
            draw(&mut app, u64::from(crate::TICK_MS))?;
            if app.lesson.as_ref().unwrap().finished() {
                break;
            }
        }
    }
    let verdict = app
        .lesson
        .as_ref()
        .unwrap()
        .session
        .verdict()
        .expect("no verdict after winning inputs");
    assert!(verdict.passed, "school-{step} {verdict:?}");
    assert_eq!(
        app.session.as_ref().unwrap().last.finish_outcome,
        Some(FinishOutcome::BeatTarget)
    );
    assert!(app.lesson.as_ref().unwrap().hint.is_none());
    draw(&mut app, 5000)?;
    assert!(!app.session.as_ref().unwrap().last.results_complete);
    assert!(key(&mut app, KeyCode::Escape)?.is_none());
    let automatic = draw(&mut app, 1)?;
    assert!(app.session.as_ref().unwrap().last.results_complete);
    assert_eq!(
        lessons::Progress::read(directory)
            .unwrap()
            .completion_ms(&course),
        Some(verdict.elapsed_ms)
    );
    assert!(app.lesson.as_ref().unwrap().advance_tutorial());
    let outcome = automatic.expect("missing tutorial advance");
    assert_eq!(outcome, Outcome::Finished);
    app.release_candidate();
    Ok(app.tutorial_passed(outcome))
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_charges_and_renders_instant_acceleration() -> Result<(), String> {
    if crate::desktop::tests::ran_in_fresh_process() {
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = mount_school(&data, 12, dir.path(), false)?;
    draw_school(&mut app, 0)?;
    assert!(app.input.logical("forward", true, 3000.));
    draw_school(&mut app, 3008)?;
    let mut activated = false;
    for _ in 0..75 {
        let run = app.lesson.as_mut().unwrap();
        let local = run.session.roster().entries()[0].participant;
        let o = run.session.observe(local)?;
        let x = o.ahead[2].or(o.ahead[1]).unwrap_or_default()[0];
        let at = app.clock.sim_ms() + 1.;
        app.input.logical("left", x > 1., at);
        app.input.logical("right", x < -1., at);
        let hud = &app.session.as_ref().unwrap().last.dashboard;
        if hud.exceed.usable && !activated {
            assert!(hud.instant_ratio >= hud.exceed.usable_threshold_ratio.unwrap());
            app.input.press(KeyCode::KeyX, false, at);
            activated = true;
        }
        draw_school(&mut app, if activated { 32 } else { 144 })?;
        let s = app.session.as_ref().unwrap();
        if s.last.dashboard.exceed.active {
            let scene = app.world.as_mut().unwrap().legacy()?;
            let evidence: serde_json::Value =
                serde_json::from_str(&scene.race_vehicle_evidence(&s.engine)?).unwrap();
            let sources = evidence["boosters"].as_array().unwrap();
            for kind in [8, 9] {
                assert!(sources.iter().any(|m| m["kind"] == kind));
            }
            if sources.iter().any(|m| {
                m["kind"] == 7 && m["visible"] == true && m["indices"].as_u64().unwrap() > 0
            }) {
                app.release_candidate();
                return Ok(());
            }
        }
    }
    Err(format!(
        "missing instant acceleration, activated={activated}"
    ))
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_replacement_card_uses_its_displayed_key() -> Result<(), String> {
    if crate::desktop::tests::ran_in_fresh_process() {
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = mount_school(&data, 19, dir.path(), false)?;
    draw_school(&mut app, 0)?;
    draw_school(&mut app, 3488)?;
    for (key, expected) in [
        (KeyCode::KeyX, ("timeBomb", 1)),
        (KeyCode::KeyZ, ("magnet", 0)),
    ] {
        app.keyboard_input(PhysicalKey::Code(key), ElementState::Pressed, false, 0.)?;
        draw_school(&mut app, 32)?;
        assert_eq!(
            app.lesson.as_ref().unwrap().session.inventory(),
            Some(expected)
        );
        app.keyboard_input(PhysicalKey::Code(key), ElementState::Released, false, 0.)?;
    }
    app.release_candidate();
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an isolated offscreen GPU"]
fn school_duel_camera_advances_between_steps_on_the_opening_climb() -> Result<(), String> {
    if crate::desktop::tests::ran_in_fresh_process() {
        return Ok(());
    }
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = mount_school(&data, 21, dir.path(), false)?;
    draw_school(&mut app, 0)?;
    app.input.logical("forward", true, 3000.);
    draw_school(&mut app, 3008)?;
    let mut heights = Vec::new();
    for step in 0..340 {
        let run = app.lesson.as_mut().unwrap();
        let local = run.session.roster().entries()[0].participant;
        let o = run.session.observe(local)?;
        let x = o.ahead[2].or(o.ahead[1]).unwrap_or_default()[0];
        let at = app.clock.sim_ms() + 1.;
        app.input.logical("left", x > 1., at);
        app.input.logical("right", x < -1., at);
        app.input
            .logical("boost", o.slots[0] == 6. && step % 2 == 0, at);
        if step < 270 {
            run.drive(&mut app.input, app.clock.step_fixed(16.), &mut app.ticks)?;
            continue;
        }
        for _ in 0..2 {
            draw_school(&mut app, 8)?;
            let eye = app
                .world
                .as_mut()
                .unwrap()
                .legacy()?
                .follow_camera(&app.session.as_ref().unwrap().engine)?;
            heights.push(eye[45]);
        }
    }
    // On a sustained climb every display sample should rise, including
    // the sample halfway between consecutive committed frames.
    assert!(heights
        .windows(32)
        .any(|span| span[31] - span[0] > 1. && span.windows(2).all(|p| p[1] > p[0])));
    app.release_candidate();
    Ok(())
}
