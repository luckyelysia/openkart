use super::*;

pub(super) fn drive_pickup(
    run: &mut Run,
    display: &mut NormalRaceDisplay,
    clock: &mut SimulationClock,
    input: &mut DesktopInput,
    ticks: &mut u32,
) -> Result<crate::RolloutFrame, String> {
    use openkart_race_engine::race_display_handoff::RaceDisplayEvent;
    let local = run.session.roster().entries()[0].participant;
    display.event(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    display.event(RaceDisplayEvent::FramePresented);
    for tick in 1..900 {
        let row = run.session.observe(local)?;
        let x = row.ahead[1].or(row.ahead[0]).unwrap_or_default()[0];
        let at = f64::from(tick * crate::TICK_MS);
        input.logical("forward", tick >= 186, at);
        input.logical("left", x > 2., at);
        input.logical("right", x < -2., at);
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
    let (boot, mut world, _) = app.build_candidate(&mut gpu, &mut client)?;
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
