use super::*;
use openkart_race_engine::race_display_handoff::RaceDisplayPromptIntent;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum FailureAction {
    Exit,
    Retry,
}

pub(super) fn failure_key(
    state: ElementState,
    repeat: bool,
    key: KeyCode,
) -> Option<FailureAction> {
    if state != ElementState::Pressed || repeat {
        return None;
    }
    match key {
        KeyCode::Escape => Some(FailureAction::Exit),
        KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => Some(FailureAction::Retry),
        _ => None,
    }
}

// A live room keeps ticking through the confirmation. Repeated keys and
// the driving controls must never accept it.
pub(super) fn leave_key(
    confirm: &mut bool,
    state: ElementState,
    repeat: bool,
    key: KeyCode,
) -> Option<Outcome> {
    if state != ElementState::Pressed || repeat {
        return None;
    }
    match key {
        KeyCode::Escape => *confirm = false,
        KeyCode::Enter | KeyCode::NumpadEnter => return Some(Outcome::Quit),
        _ => {}
    }
    None
}

pub(super) fn disconnect_key(state: ElementState, key: KeyCode) -> bool {
    state == ElementState::Pressed
        && matches!(key, KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter)
}

// Keep the explicit Direct exit shortcut, including after a DNF. A key
// intended for the lobby dialog must not accidentally skip the result pages.
pub(super) fn field_result_key(state: ElementState, key: KeyCode) -> Option<Outcome> {
    (state == ElementState::Pressed && key == KeyCode::Escape).then_some(Outcome::Finished)
}

pub(super) fn audio_hotkey(config: &mut AudioConfig, key: KeyCode) -> bool {
    let step = |value: f64, delta: f64| (value + delta / 10.).clamp(0., 1.);
    match key {
        KeyCode::F6 => config.road_sound = !config.road_sound,
        KeyCode::F7 => config.fx_enabled = !config.fx_enabled,
        KeyCode::F8 => config.bgm_enabled = !config.bgm_enabled,
        KeyCode::F1 => config.fx_volume = step(config.fx_volume, -1.),
        KeyCode::F2 => config.fx_volume = step(config.fx_volume, 1.),
        KeyCode::F3 => config.bgm_volume = step(config.bgm_volume, -1.),
        KeyCode::F9 => config.bgm_volume = step(config.bgm_volume, 1.),
        KeyCode::F11 => *config = AudioConfig::default(),
        _ => return false,
    }
    true
}

impl Desktop {
    pub(super) fn keyboard_input(
        &mut self,
        physical_key: PhysicalKey,
        state: ElementState,
        repeat: bool,
        elapsed_ms: f64,
    ) -> Result<Option<Outcome>, String> {
        let PhysicalKey::Code(key) = physical_key else {
            return Ok(None);
        };
        let plan = self.display.plan();
        if !plan.input_active {
            return Ok(None);
        }
        let shortcut = state == ElementState::Pressed
            && !repeat
            && !self.input.is_bound(key)
            && !self.session.as_ref().is_some_and(|session| {
                session
                    .local_drivers
                    .iter()
                    .any(|driver| driver.is_bound(key))
            });
        if shortcut
            && plan.prompt.is_none()
            && !self.confirm_leave
            && self.room_error.is_none()
            && audio_hotkey(&mut self.audio_config, key)
        {
            if let Some(audio) = &mut self.audio {
                audio.set_config(self.audio_config.clone());
            }
            return Ok(None);
        }
        let advancing = matches!(
            plan.action,
            RaceDisplayAction::Draw {
                advance_clock: true
            }
        );
        let event_at_ms = self.clock.event_time_ms(elapsed_ms, advancing);
        if plan.prompt.is_some() {
            if state == ElementState::Pressed && !repeat {
                let intent = match key {
                    KeyCode::Enter | KeyCode::NumpadEnter => RaceDisplayPromptIntent::Accept,
                    KeyCode::Escape => RaceDisplayPromptIntent::Dismiss,
                    _ => return Ok(None),
                };
                self.send_display(RaceDisplayEvent::PromptInput { intent });
                if self.display.plan().action == RaceDisplayAction::Exit {
                    return Ok(Some(Outcome::Quit));
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            return Ok(None);
        }
        match state {
            _ if self
                .lesson
                .as_ref()
                .is_some_and(lesson::Run::holding_result) =>
            {
                Ok(None)
            }
            _ if self.lesson.as_ref().is_some_and(lesson::Run::finished) => {
                if self
                    .lesson
                    .as_ref()
                    .is_some_and(lesson::Run::tutorial_retry)
                {
                    if key == KeyCode::Escape && state == ElementState::Pressed && !repeat {
                        return self.pause_input(PauseIntent::Escape);
                    }
                    if self.pause_keyboard.focused().is_some()
                        || matches!(
                            key,
                            KeyCode::ArrowLeft
                                | KeyCode::ArrowUp
                                | KeyCode::ArrowRight
                                | KeyCode::ArrowDown
                        )
                    {
                        return self.pause_menu_key(key, state, repeat);
                    }
                }
                match failure_key(state, repeat, key) {
                    Some(FailureAction::Exit) => Ok(Some(Outcome::Finished)),
                    Some(FailureAction::Retry) => self.replay_after_results(),
                    None => Ok(None),
                }
            }
            ElementState::Pressed
                if plan.input_active
                    && key == KeyCode::KeyX
                    && !repeat
                    && self.session.as_ref().is_some_and(|s| s.last.phase == 2)
                    && self
                        .lesson
                        .as_mut()
                        .is_some_and(|lesson| lesson.change(event_at_ms)) =>
            {
                Ok(None)
            }
            _ if self.story_result_at.is_some() => {
                if !self
                    .race
                    .as_ref()
                    .and_then(|r| r.story.as_ref())
                    .is_some_and(|m| m.report.passed == Some(false))
                {
                    return Ok(None);
                }
                match failure_key(state, repeat, key) {
                    Some(FailureAction::Exit) => Ok(Some(Outcome::Finished)),
                    Some(FailureAction::Retry) => self.replay_after_results(),
                    None => Ok(None),
                }
            }
            _ if self.room_error.is_some() => {
                if !repeat && disconnect_key(state, key) {
                    Err(self.room_error.take().unwrap())
                } else {
                    Ok(None)
                }
            }
            _ if self.confirm_leave => {
                let result = leave_key(&mut self.confirm_leave, state, repeat, key);
                if !self.confirm_leave {
                    self.reset_room_notice_pointer();
                }
                Ok(result)
            }
            _ if self.settlement_complete
                && self.race.as_ref().is_some_and(|r| r.feed.is_some()) =>
            {
                Ok((!repeat).then(|| field_result_key(state, key)).flatten())
            }
            ElementState::Pressed if !repeat && self.spectator().is_some_and(|o| o.key(key)) => {
                match (&self.world, &mut self.session) {
                    (Some(Scene::Legacy(scene)), Some(session)) => scene
                        .reproject_observer(&mut session.engine, self.ticks)
                        .map(|()| None),
                    _ => Ok(None),
                }
            }
            ElementState::Pressed if key == KeyCode::Escape => self.escape_pressed(repeat),
            ElementState::Pressed if self.pause_menu_open() && plan.prompt.is_none() => {
                self.pause_menu_key(key, state, repeat)
            }
            ElementState::Pressed
                if shortcut && key == KeyCode::KeyI && advancing && self.lesson.is_none() =>
            {
                if let (Some(Scene::Legacy(world)), Some(session)) =
                    (&mut self.world, &self.session)
                {
                    if session.last.phase == 2 && !session.last.finished {
                        world.hud.cycle_speed_ui(session.last.time_ms as u32);
                    }
                }
                Ok(None)
            }
            ElementState::Pressed if key == KeyCode::Backquote && !repeat => {
                if let Some(Scene::Legacy(world)) = &mut self.world {
                    world.toggle_rider_names();
                }
                Ok(None)
            }
            ElementState::Pressed => {
                // finished describes P1. Peers can still drive until shared settlement.
                if !self.settlement_complete && advancing {
                    if let Some(session) = self.session.as_mut() {
                        for driver in &mut session.local_drivers {
                            driver.press_peer(key, repeat, event_at_ms);
                        }
                    }
                }
                if self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.last.finished)
                {
                    match key {
                        KeyCode::KeyC if !repeat && self.results_ready() => {
                            self.copy_race();
                            Ok(None)
                        }
                        KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space
                            if !repeat && self.results_ready() =>
                        {
                            self.share_status = None;
                            self.replay_after_results()
                        }
                        _ => Ok(None),
                    }
                } else if shortcut && matches!(key, KeyCode::Pause | KeyCode::F10) {
                    self.pause_input(PauseIntent::Toggle)
                } else if advancing {
                    if self.input.press(key, repeat, event_at_ms) {
                        self.manual_reset().map(|_| None)
                    } else {
                        Ok(None)
                    }
                } else {
                    Ok(None)
                }
            }
            ElementState::Released if self.pause_menu_open() && plan.prompt.is_none() => {
                self.pause_menu_key(key, state, repeat)
            }
            ElementState::Released => {
                if let Some(session) = self.session.as_mut() {
                    for driver in &mut session.local_drivers {
                        driver.release(key, event_at_ms);
                    }
                }
                self.input.release(key, event_at_ms);
                Ok(None)
            }
        }
    }
}
