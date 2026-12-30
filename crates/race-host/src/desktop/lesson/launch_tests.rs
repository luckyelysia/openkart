use super::*;
use crate::{AudioDirector, AudioEvent, AudioFrame, FrameObservation};

fn school_run(step: u8, dir: &std::path::Path) -> Result<Run, String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let id = lessons::Id::School(step);
    let course = lessons::list(&data)?
        .into_iter()
        .find(|c| c.key == id)
        .unwrap();
    let kart = course.school_kart.as_deref().unwrap();
    Ok(Run::new(Box::new(lessons::Session::enter(
        &data, dir, id, kart, "dao",
    )?)))
}

fn audio_frame(run: &Run, driver: &crate::RolloutFrame, ticks: u32) -> AudioFrame {
    let mut obs = FrameObservation::default();
    obs.project(driver, ticks, false);
    let mut frame = AudioFrame::from_observation(&obs, run.course().laps);
    run.project_audio(&obs, &mut frame);
    frame
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_start_boost_uses_the_event_timestamp_on_both_edges() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    // The ranked grid retains the camera intro, other grids have skipped it.
    for (step, go) in [
        (3, 3000.),
        (4, 3000.),
        (8, 3000.),
        (9, 3000.),
        (14, 3000.),
        (19, 3000.),
        (15, 7000.),
        (21, 3000.),
    ] {
        let mut run = school_run(step, dir.path())?;
        for offset in [-101, -100, -99, 0, 99, 100, 101] {
            run.retry(0.)?;
            let mut input = DesktopInput::new(Default::default());
            let mut ticks = 0;
            input.press(KeyCode::ArrowUp, false, go + f64::from(offset));
            let row = run.drive(&mut input, go + 160., &mut ticks)?.unwrap();
            assert_eq!(row.phase, 2, "school-{step} {offset}");
            assert_eq!(row.result_booster_count, 0);
            assert_eq!(
                row.booster_state == 1,
                (-100..=100).contains(&offset),
                "school-{step} {offset} state {}",
                row.booster_state
            );
            assert_eq!(
                audio_frame(&run, &row, ticks).boost_state,
                row.booster_state
            );
        }
        if step == 3 {
            for (press, release, expected) in [
                (go - 200., go - 101., false),
                (go - 200., go - 100., true),
                // Forward release clears the active burst before the
                // school checks that release against the same window.
                (go + 99., go + 100., true),
                (go + 99., go + 101., false),
                (go + 101., go + 102., false),
            ] {
                run.retry(0.)?;
                let mut input = DesktopInput::new(Default::default());
                input.press(KeyCode::ArrowUp, false, press);
                input.release(KeyCode::ArrowUp, release);
                let row = run.drive(&mut input, go + 160., &mut 0)?.unwrap();
                assert_eq!(row.booster_state == 1, expected, "tap {press}..{release}");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_countdown_delivers_all_due_cues_across_frame_gaps() -> Result<(), String> {
    use AudioEvent::{CountdownBeep, CountdownGo};
    let dir = tempfile::tempdir().unwrap();
    for (step, go) in [(1, 3000u32), (3, 3000), (4, 3000), (15, 7000), (21, 3000)] {
        let mut run = school_run(step, dir.path())?;
        let end = go + TICK_MS;
        let schedule =
            [go - 3000, go - 2000, go - 1000, go].map(|n| n.max(1).div_ceil(TICK_MS) * TICK_MS);
        for draws in [
            (TICK_MS..=end)
                .step_by(TICK_MS as usize)
                .collect::<Vec<_>>(),
            vec![schedule[0], end],
            vec![end],
        ] {
            run.retry(0.)?;
            let mut director = AudioDirector::default();
            let mut input = DesktopInput::new(Default::default());
            let mut ticks = 0;
            let mut cues = Vec::new();
            for now in draws {
                let row = run.drive(&mut input, f64::from(now), &mut ticks)?.unwrap();
                let frame = audio_frame(&run, &row, ticks);
                for _ in 0..2 {
                    cues.extend(
                        director
                            .frame_with_countdown(&frame, run.school_countdown())
                            .into_iter()
                            .filter(|e| matches!(e, CountdownBeep | CountdownGo)),
                    );
                }
                let due = if step == 1 {
                    0
                } else {
                    schedule.iter().filter(|&&at| at <= now).count()
                };
                assert_eq!(
                    cues,
                    [CountdownBeep, CountdownBeep, CountdownBeep, CountdownGo][..due],
                    "school-{step} at {now}"
                );
            }
        }
    }
    Ok(())
}
