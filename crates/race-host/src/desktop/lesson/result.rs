//! Freeze the verdict and its time while the same driver keeps moving
//! under neutral controls during the course result action.
use super::{lessons, DesktopInput, NormalRaceDisplay, Run, SimulationClock};
use crate::{FrameObservation, RolloutFrame};
use openkart_race_hud::finish::FinishOutcome;

pub(super) struct Presentation {
    frame: RolloutFrame,
    outcome: FinishOutcome,
    age_ms: f64,
    next_motion_ms: Option<u32>,
    duration_ms: u32,
}

impl Presentation {
    fn new(mut frame: RolloutFrame, verdict: lessons::Verdict, school: bool) -> Self {
        // A crossing can still fail the exercise. A drill can also succeed
        // before a crossing. Neither gets to override the course verdict.
        let outcome = if verdict.passed {
            FinishOutcome::BeatTarget
        } else {
            FinishOutcome::MissedTarget
        };
        let rolling = school && matches!(frame.phase, 2 | 3);
        // A target hit has no line crossing. Give only the presentation copy
        // a completion time so the normal finish action has a stable origin.
        if verdict.passed && frame.finish_ms.is_none() {
            frame.finish_ms = Some(frame.elapsed_ms);
        }
        Self::set_finish_pose(&mut frame, outcome);
        Self {
            frame,
            outcome,
            age_ms: 0.,
            next_motion_ms: rolling.then_some(crate::TICK_MS),
            duration_ms: if school { 5000 } else { 3000 },
        }
    }

    fn set_finish_pose(frame: &mut RolloutFrame, outcome: FinishOutcome) {
        frame.phase = 3;
        frame.camera_mode = 2;
        frame.wrong_way = false;
        if let Some(rider) = &mut frame.rider {
            rider.finish_motion = outcome.rider_motion();
        }
    }

    fn drive_to(&mut self, session: &mut lessons::Session, age_ms: f64) -> Result<(), String> {
        while let Some(next) = self
            .next_motion_ms
            .filter(|&next| f64::from(next) <= age_ms)
        {
            let mut pose = session.advance_finish()?;
            self.next_motion_ms = (next <= self.duration_ms).then_some(next + crate::TICK_MS);
            pose.time_ms = self.frame.time_ms;
            pose.elapsed_ms = self.frame.elapsed_ms;
            pose.finish_ms = self.frame.finish_ms;
            Self::set_finish_pose(&mut pose, self.outcome);
            self.frame = pose;
        }
        Ok(())
    }

    pub(super) fn complete(&self) -> bool {
        let age = self.age_ms.floor();
        age > f64::from(self.duration_ms)
    }

    fn advance(&mut self, delta_ms: f64) -> RolloutFrame {
        self.age_ms += delta_ms;
        // The HUD reconstructs the action start from integer milliseconds.
        // Keep the fractional remainder without restarting it on each draw.
        let mut frame = self.frame;
        let age = self.age_ms.floor();
        frame.time_ms += age;
        frame.reset_kart_action = false;
        if self.complete() {
            frame.phase = 4;
        }
        frame
    }
}

impl Run {
    pub(in crate::desktop) fn present(
        &mut self,
        display: &mut NormalRaceDisplay,
        clock: &mut SimulationClock,
        input: &mut DesktopInput,
        ticks: &mut u32,
        elapsed_ms: f64,
    ) -> Result<Option<RolloutFrame>, String> {
        if let Some(result) = &mut self.result {
            let Some(step) = display.finish_step(elapsed_ms, clock.max_frame_advance_ms()) else {
                return Ok(None);
            };
            result.drive_to(&mut self.session, result.age_ms + step)?;
            let frame = result.advance(step);
            if self.session.course().kind == lessons::Kind::Targets {
                if let Some(items) = &mut self.items {
                    self.session.project_items(items, &frame)?;
                }
            }
            return Ok(Some(frame));
        }
        if !display.plan().input_active {
            return Ok(None);
        }
        clock.accumulate(elapsed_ms);
        let Some(frame) = self.drive(input, clock.sim_ms(), ticks)? else {
            return Ok(None);
        };
        let Some(verdict) = self.session.verdict() else {
            return Ok(Some(frame));
        };
        self.hint = None;
        display.stage_finish_event();
        let school = self.session.course().p3563_school();
        if school {
            self.session.lock_driver_motion()?;
        }
        let result = self
            .result
            .insert(Presentation::new(frame, verdict, school));
        Ok(Some(result.frame))
    }

    /// Restore the lesson's outcome after generic field projection, which
    /// would otherwise wait for a multiplayer receipt that will never come.
    pub(in crate::desktop) fn project_result(&self, obs: &mut FrameObservation) -> Option<u32> {
        let result = self.result.as_ref()?;
        obs.finished = true;
        obs.finish_outcome = Some(result.outcome);
        obs.results_complete = obs.phase == 4;
        (result.outcome == FinishOutcome::MissedTarget).then_some(result.age_ms as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_race_engine::race_display_handoff::RaceDisplayEvent;
    use openkart_race_hud::finish::FinishStage;

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn school_end_missile_releases_the_driver_and_keeps_the_judged_slots() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let mut run = Run::new(Box::new(lessons::Session::enter(
            data.as_ref(),
            dir.path(),
            lessons::Id::School(4),
            "paragonV1",
            "dao",
        )?));
        for hit in [false, true] {
            let mut trace = Vec::new();
            let mut end_tick = 0;
            for control in [false, true] {
                run.retry(0.)?;
                let mut input = DesktopInput::new(Default::default());
                let mut clock = SimulationClock::new();
                let mut display = NormalRaceDisplay::new(false).with_result_confirmation();
                display.event(RaceDisplayEvent::ResourcesReady { attempt: 1 });
                display.event(RaceDisplayEvent::FramePresented);
                let mut ticks = 0;
                // Omit the missile or start the same short steering run
                // earlier to leave time for real key-up events.
                let shift = if control && !hit { 32 } else { 0 };
                let mut finish = None;
                for tick in 1..2200u32 {
                    let at = f64::from(tick * crate::TICK_MS);
                    let step = tick + shift;
                    let driving = !control || step <= end_tick;
                    input.logical(
                        "forward",
                        driving && step >= if hit { 186 } else { 2000 },
                        at,
                    );
                    input.logical(
                        "right",
                        driving
                            && if hit {
                                (201..250).contains(&step)
                            } else {
                                step >= 2055
                            },
                        at,
                    );
                    input.logical("boost", hit && !control && (211..219).contains(&step), at);
                    if finish.is_some() {
                        display.event(RaceDisplayEvent::FinishPresented {
                            stage: FinishStage::Finish,
                            results_visible: false,
                            lifecycle_complete: false,
                            cue_complete: false,
                            settlement_complete: true,
                        });
                    }
                    let frame = run
                        .present(&mut display, &mut clock, &mut input, &mut ticks, 16.)?
                        .unwrap();
                    if control {
                        assert!(!run.finished());
                        if step == end_tick {
                            // The reference drive has no verdict. Apply the
                            // normal finish lock at the matching physical tick.
                            run.session.lock_driver_motion()?;
                        }
                        if step >= end_tick {
                            let index = (step - end_tick) as usize;
                            let expected: &RolloutFrame = &trace[index];
                            assert_eq!(frame.position, expected.position, "hit={hit} step={index}");
                            assert_eq!(frame.velocity, expected.velocity, "hit={hit} step={index}");
                            assert_eq!(frame.forward, expected.forward, "hit={hit} step={index}");
                            if index + 1 == trace.len() {
                                break;
                            }
                        }
                    } else if let Some(v) = run.session.verdict() {
                        assert_eq!(v.passed, hit);
                        assert_eq!(v.elapsed_ms, if hit { 2008 } else { 30008 });
                        let first = finish.get_or_insert_with(|| {
                            end_tick = tick;
                            frame
                        });
                        assert_eq!(frame.phase, 3);
                        assert_eq!(frame.elapsed_ms, f64::from(v.elapsed_ms));
                        assert_eq!(frame.finish_ms, hit.then_some(frame.elapsed_ms));
                        assert_eq!(ticks, end_tick);
                        assert_eq!(frame.slot_count, 1);
                        assert_eq!(frame.slots, first.slots);
                        assert_eq!(frame.slot_disabled, first.slot_disabled);
                        assert_eq!(
                            run.session.progress().completion_ms(run.course()),
                            hit.then_some(2008)
                        );
                        trace.push(frame);
                        if trace.len() == 17 {
                            break;
                        }
                    }
                }
                assert_eq!(trace.len(), 17);
                assert_ne!(trace[0].position, trace[16].position);
                assert!(trace[16].speed_kmh < trace[0].speed_kmh);
            }
        }
        Ok(())
    }

    #[test]
    fn motion_follows_the_verdict_even_without_a_crossing_or_after_a_failed_crossing() {
        for (passed, finish_ms, expected) in [
            (true, None, FinishOutcome::BeatTarget),
            (false, Some(1500.), FinishOutcome::MissedTarget),
            (false, None, FinishOutcome::MissedTarget),
        ] {
            let frame = RolloutFrame {
                phase: 2,
                wrong_way: true,
                reset_kart_action: true,
                rider: Some(openkart_race_engine::RiderPose {
                    resetting: false,
                    visible: true,
                    visual_mode: 0,
                    scale: [1.; 3],
                    secondary: [1.; 3],
                    finish_motion: 12,
                    affect: None,
                    pose_revision: 0,
                }),
                time_ms: 4500.,
                elapsed_ms: 1500.,
                finish_ms,
                ..Default::default()
            };
            let mut r = Presentation::new(
                frame,
                lessons::Verdict {
                    passed,
                    elapsed_ms: 1500,
                },
                false,
            );
            assert_eq!(r.outcome, expected);
            assert_eq!(r.frame.camera_mode, 2);
            assert!(!r.frame.wrong_way);
            assert_eq!(
                r.frame.rider.unwrap().finish_motion,
                expected.rider_motion()
            );
            assert_eq!(r.advance(3000.75).phase, 3);
            let shown = r.advance(0.25);
            assert!(!shown.reset_kart_action);
            assert_eq!(shown.phase, 4);
            assert_eq!(shown.time_ms, 7501.);
            assert_eq!(shown.elapsed_ms, 1500.);
            assert_eq!(
                shown.finish_ms,
                finish_ms.or(passed.then_some(frame.elapsed_ms))
            );
        }
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn pickup_victory_advances_the_scene_without_advancing_the_lesson() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        let course = lessons::list(data.as_ref())?
            .into_iter()
            .find(|c| c.key == lessons::Id::School(2))
            .unwrap();
        let mut run = Run::new(Box::new(lessons::Session::enter(
            data.as_ref(),
            dir.path(),
            lessons::Id::School(2),
            course.school_kart.as_deref().unwrap(),
            "dao",
        )?));
        let mut input = DesktopInput::new(Default::default());
        let mut clock = SimulationClock::new();
        let mut display = NormalRaceDisplay::new(false).with_result_confirmation();
        let mut ticks = 0;
        let finish = super::super::school_tests::drive_pickup(
            &mut run,
            &mut display,
            &mut clock,
            &mut input,
            &mut ticks,
        )?;
        let verdict = run.session.verdict().unwrap();
        assert_eq!(finish.phase, 3);
        assert_eq!(
            finish.rider.unwrap().finish_motion,
            FinishOutcome::BeatTarget.rider_motion()
        );
        let mut obs = FrameObservation::default();
        obs.project(&finish, ticks, false);
        assert_eq!(run.project_result(&mut obs), None);
        assert_eq!(obs.finish_outcome, Some(FinishOutcome::BeatTarget));
        let final_tick = ticks;
        // No advance until the first pose is actually presented.
        assert!(run
            .present(&mut display, &mut clock, &mut input, &mut ticks, 16.)?
            .is_none());
        let mut frame = finish;
        for delta in [500.; 10].into_iter().chain([1.]) {
            display.event(RaceDisplayEvent::FinishPresented {
                stage: FinishStage::Finish,
                results_visible: false,
                lifecycle_complete: false,
                cue_complete: false,
                settlement_complete: true,
            });
            frame = run
                .present(&mut display, &mut clock, &mut input, &mut ticks, delta)?
                .unwrap();
            if delta == 500. {
                assert_eq!(frame.phase, 3);
            }
        }
        assert_eq!(frame.phase, 4);
        assert_eq!(frame.time_ms, finish.time_ms + 5001.);
        let forward_travel: f64 = (0..3)
            .map(|i| (frame.position[i] - finish.position[i]) * finish.velocity[i])
            .sum();
        assert!(forward_travel > 0., "stalled at the finish");
        assert!(frame.speed_kmh < 0.1);

        assert_eq!(frame.finish_ms, finish.finish_ms);
        assert_eq!(frame.elapsed_ms, finish.elapsed_ms);
        assert_eq!(ticks, final_tick);
        assert_eq!(run.session.verdict(), Some(verdict));
        run.retry(0.)?;
        assert!(run.result.is_none());
        assert!(!run.finished());
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn school_timeout_holds_exit_and_retry_until_after_five_seconds() -> Result<(), String> {
        use crate::desktop::{
            Desktop, DesktopOptions, ElementState, KeyCode, Outcome, PhysicalKey,
        };

        let dir = tempfile::tempdir().unwrap();
        let data = std::path::PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let id = lessons::Id::School(4);
        let course = lessons::list(&data)?
            .into_iter()
            .find(|c| c.key == id)
            .unwrap();
        let kart = course.school_kart.as_deref().unwrap();
        let (session, prepared) =
            lessons::Session::prepare_session(&data, dir.path(), id, kart, "dao")?;
        let race = match prepared {
            Some(race) => race.0,
            None => session.course().prepare(&data, kart, "dao")?.0,
        };
        let mut app = Desktop::for_lesson(race, Box::new(session), DesktopOptions::new(800, 600))?;
        app.display
            .event(RaceDisplayEvent::ResourcesReady { attempt: 1 });
        app.display.event(RaceDisplayEvent::FramePresented);
        let draw = |app: &mut Desktop, delta| {
            app.lesson.as_mut().unwrap().present(
                &mut app.display,
                &mut app.clock,
                &mut app.input,
                &mut app.ticks,
                delta,
            )
        };
        for _ in 0..240 {
            draw(&mut app, 500.)?;
            if app.lesson.as_ref().unwrap().finished() {
                break;
            }
        }
        let verdict = app.lesson.as_ref().unwrap().session.verdict().unwrap();
        assert!(!verdict.passed);
        let press = |app: &mut Desktop, key| {
            app.keyboard_input(PhysicalKey::Code(key), ElementState::Pressed, false, 0.)
        };
        for i in 0..=10 {
            assert!(!app
                .lesson
                .as_ref()
                .unwrap()
                .title()
                .contains("Enter: retry"));
            assert_eq!(press(&mut app, KeyCode::Escape)?, None);
            assert_eq!(press(&mut app, KeyCode::Enter)?, None);
            assert_eq!(
                app.lesson.as_ref().unwrap().session.verdict(),
                Some(verdict)
            );
            app.display.event(RaceDisplayEvent::FinishPresented {
                stage: FinishStage::Finish,
                results_visible: false,
                lifecycle_complete: false,
                cue_complete: false,
                settlement_complete: true,
            });
            let frame = draw(&mut app, if i == 10 { 1. } else { 500. })?.unwrap();
            assert_eq!(frame.phase, if i == 10 { 4 } else { 3 });
        }
        assert!(app
            .lesson
            .as_ref()
            .unwrap()
            .title()
            .contains("Enter: retry"));
        assert_eq!(press(&mut app, KeyCode::Escape)?, Some(Outcome::Finished));
        Ok(())
    }
}
