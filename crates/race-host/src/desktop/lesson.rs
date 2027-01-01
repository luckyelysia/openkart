//! Project the lesson grid's committed driver into the race window.
//! The desktop scene owns rendering only. Never advance a second driver.
mod result;
use super::*;
use crate::item_media::{kart_pose, ItemMedia, Purpose, RaceItems};
use crate::{lessons, session::Action, TICK_MS};
use openkart_rules::lesson::LessonAction;
use openkart_rules::race_items::{Draws, Item, ItemView};

fn project_devil(media: &mut ItemMedia, mut view: ItemView, driver: &crate::RolloutFrame) {
    media.positions[0] = driver.position;
    media.poses[0] = kart_pose(driver.position, driver.right, driver.forward, driver.up);
    // The school caster stays on the starting grid. It has a Use anchor,
    // but no driver, listener or place in the race.
    if media.poses.len() > 1 && media.view.now == 0 {
        media.positions[1] = driver.position;
        media.poses[1] = media.poses[0];
    }
    view.active.retain(|row| row.item == Item::Devil);
    view.cues.retain(|cue| cue.item == Some(Item::Devil));
    // Gates insert casts directly, without launch history. Only the rider's
    // warning is local, even on courses that use the rider as the owner.
    for row in &view.active {
        if row.phase == "pre"
            && row.target == media.focus
            && !media
                .view
                .active
                .iter()
                .any(|old| old.cast == row.cast && old.phase == "pre")
            && media.sounds.contains_key("devil-pre:target")
        {
            media.cues.push("devil-pre:target".into());
        }
    }
    let now = view.now;
    media.accept_view(view, now);
}

impl lessons::Session {
    /// Prepare the presentation for the same course, using the session's rules.
    /// A check builds the scene without opening a window or advancing a tick.
    pub fn launch(
        data: &std::path::Path,
        directory: impl Into<lessons::ProgressSource>,
        key: lessons::Id,
        kart: &str,
        character: &str,
        options: crate::DesktopOptions,
        check: bool,
    ) -> Result<(), String> {
        let mut app = Self::prepare_desktop(data, directory, key, kart, character, options, false)?;
        if !check {
            run_app(&mut app)?;
        }
        Ok(())
    }

    /// Return the outcome of this attempt. A previous clear in the profile
    /// must never advance a tutorial after closing the window or giving up.
    pub fn launch_tutorial_step(
        data: &std::path::Path,
        directory: impl Into<lessons::ProgressSource>,
        key: lessons::Id,
        kart: &str,
        character: &str,
        options: crate::DesktopOptions,
    ) -> Result<bool, String> {
        let mut app = Self::prepare_desktop(data, directory, key, kart, character, options, true)?;
        let outcome = run_app(&mut app)?.outcome;
        Ok(app.tutorial_passed(outcome))
    }

    fn prepare_desktop(
        data: &std::path::Path,
        directory: impl Into<lessons::ProgressSource>,
        key: lessons::Id,
        kart: &str,
        character: &str,
        options: crate::DesktopOptions,
        tutorial: bool,
    ) -> Result<Desktop, String> {
        if tutorial && !lessons::Tutorial::load(data)?.steps().contains(&key) {
            return Err("Not an introductory school course".into());
        }
        options.validate()?;
        let (session, prepared) = Self::prepare_session(data, directory, key, kart, character)?;
        // Ranked grids retain their loader to restart the scenario fleet.
        let scene = match prepared {
            Some(race) => race.0,
            None => session.course().prepare(data, kart, character)?.0,
        };
        let mut app = Desktop::for_lesson(scene, Box::new(session), options)?;
        app.lesson.as_mut().unwrap().tutorial = tutorial;
        Ok(app)
    }
}

// Short practice courses may contain projection metadata but no route image.
// Only omit the minimap for lessons with no matching image. Propagate pack
// errors and let the HUD validate any texture it does find.
pub(super) fn has_minimap(client: &mut Client<'_>, track: &str) -> Result<bool, String> {
    let (root, _) = track
        .rsplit_once('/')
        .ok_or("Missing lesson track directory")?;
    let candidates = [root, "stage_/common", "stage/common"]
        .into_iter()
        .flat_map(|dir| ["dds", "png", "tga"].map(|ext| format!("{dir}/xt_minimap.{ext}")))
        .collect::<Vec<_>>();
    Ok(client.find_ui(&candidates)?.is_some())
}

impl Desktop {
    fn tutorial_passed(&self, outcome: Outcome) -> bool {
        outcome == Outcome::Finished && self.lesson.as_ref().is_some_and(Run::advance_tutorial)
    }

    // Keep the lesson grid authoritative. The race only supplies the scene.
    fn for_lesson(
        mut race: Race,
        session: Box<lessons::Session>,
        options: DesktopOptions,
    ) -> Result<Self, String> {
        if race.ids[0] != session.course().track || race.laps != session.course().laps {
            return Err("Lesson scene track or lap count mismatch".into());
        }
        race.recording_allowed = false;
        race.refresh_best = false;
        if let crate::RaceSource::Legacy(pack) = &mut race.source {
            if matches!(
                session.course().kind,
                lessons::Kind::OutRun | lessons::Kind::Ranked
            ) {
                let client = pack.pack.prepared.as_mut().ok_or("Missing school client")?;
                client.include_opponent_karts();
            }
            pack.preparation
                .get_or_insert_with(Default::default)
                .lesson_hints = true;
        }
        let mut app = Self::new(Some(race), options, None, None)?;
        app.lesson = Some(Run::new(session));
        Ok(app)
    }
}

pub(super) struct Run {
    pub(super) session: Box<lessons::Session>,
    pub(super) items: Option<ItemMedia>,
    held: Action,
    change_at: Option<f64>,
    pub(super) audio_cues: Vec<(u32, u32)>,
    pub(super) hint: Option<(&'static str, u32)>,
    result: Option<result::Presentation>,
    tutorial: bool,
    next_ms: f64,
}

// These names select pack animations. Only the window title needs text.
fn driving_prompt(name: &'static str) -> &'static str {
    use std::{collections::BTreeMap, sync::OnceLock};
    static PROMPTS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    PROMPTS
        .get_or_init(|| {
            serde_json::from_str(include_str!("lesson_prompts.json")).expect("valid lesson prompts")
        })
        .get(name)
        .map(String::as_str)
        .unwrap_or(name)
}

impl Run {
    fn new(session: Box<lessons::Session>) -> Self {
        Self {
            session,
            items: None,
            held: Action::default(),
            change_at: None,
            audio_cues: Vec::new(),
            hint: None,
            result: None,
            tutorial: false,
            next_ms: f64::from(TICK_MS),
        }
    }

    pub(super) fn course(&self) -> &lessons::Course {
        self.session.course()
    }

    pub(super) fn load_items(
        &mut self,
        client: &mut Client<'_>,
        race: &Race,
    ) -> Result<(), String> {
        if self.items.is_none() {
            self.items = self.session.load_item_media(client)?;
        }
        let course = self.session.course();
        if course.kind != lessons::Kind::Devil || self.items.is_some() {
            return Ok(());
        }
        let mut karts = vec![race
            .loadout
            .kart_item_id
            .ok_or("Missing lesson kart identity")?];
        if client.is_p2626() {
            karts.push(0);
        }
        let tables = crate::item_tables::ItemTables::load(client, &course.track, "ItemIndi", None)?;
        let pool = vec![Item::Devil.name().to_owned()];
        let (mut bank, _) = RaceItems::from_tables(
            client,
            &course.track,
            karts,
            false,
            Purpose::Display,
            tables,
            (pool.clone(), Draws::list(&[])),
        )?;
        bank.load_items(client, pool)?;
        bank.media.models.retain(|key, _| key.starts_with("devil"));
        bank.media.sounds.retain(|key, _| key.starts_with("devil"));
        bank.media.inset_driver_count = Some(self.session.roster().entries().len());
        self.items = Some(bank.media);
        Ok(())
    }

    pub(super) fn retry(&mut self, now: f64) -> Result<(), String> {
        self.session.retry()?;
        self.result = None;
        if let Some(items) = &mut self.items {
            items.reset();
        }
        self.clear();
        self.audio_cues.clear();
        self.hint = None;
        self.next_ms = now + f64::from(TICK_MS);
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        self.held = Action::default();
        self.change_at = None;
    }

    pub(super) fn change_key(&self) -> KeyCode {
        if self.course().p3563_school() {
            KeyCode::KeyZ
        } else {
            KeyCode::KeyX
        }
    }

    pub(super) fn change(&mut self, event_at_ms: f64) -> bool {
        if self.session.course().kind != lessons::Kind::ChangeItem {
            return false;
        }
        // The single replacement card only needs the first press.
        self.change_at.get_or_insert(event_at_ms);
        true
    }

    pub(super) fn finished(&self) -> bool {
        self.session.verdict().is_some()
    }

    pub(super) fn holding_result(&self) -> bool {
        self.course().p3563_school() && self.result.as_ref().is_some_and(|r| !r.complete())
    }

    pub(super) fn advance_tutorial(&self) -> bool {
        self.tutorial
            && self.result.as_ref().is_some_and(|r| r.complete())
            && self.session.verdict().is_some_and(|v| v.passed)
    }

    pub(super) fn tutorial_retry(&self) -> bool {
        self.tutorial
            && self.result.as_ref().is_some_and(|r| r.complete())
            && self.session.verdict().is_some_and(|v| !v.passed)
    }

    fn summary(&self) -> String {
        let Some(result) = self.session.verdict() else {
            return String::new();
        };
        let verdict = if result.passed { "PASS" } else { "FAIL" };
        format!(
            "{} · {verdict} {} ms",
            self.session.course().title,
            result.elapsed_ms
        )
    }

    pub(super) fn title(&self) -> String {
        let course = self.session.course();
        let mut title = format!("{} · {}", course.title, course.track);
        if self.holding_result() || self.advance_tutorial() {
            return self.summary();
        }
        if self.finished() {
            return format!("{} · Enter: retry · Esc: exit", self.summary());
        }
        if let Some(limit) = course.limit_ms.filter(|&ms| ms > 0) {
            title.push_str(&format!(" · {:.2} s", f64::from(limit) / 1000.));
        }
        if let Some((item, remaining)) = self.session.inventory() {
            let key = if self.change_key() == KeyCode::KeyZ {
                "Z"
            } else {
                "X"
            };
            title.push_str(&format!(" · {item} · {key}: change ({remaining})"));
        }
        if let Some((name, _)) = self.hint {
            let hint = driving_prompt(name);
            title.push_str(&format!(" · {hint}"));
        }
        title
    }

    pub(super) fn display_pose(
        &mut self,
        clock: &SimulationClock,
    ) -> Result<Option<crate::RolloutFrame>, String> {
        let committed = self.next_ms - f64::from(TICK_MS);
        let age = (clock.sim_ms() - committed + clock.render_remainder_ms()) as u32;
        self.session.display_pose(age)
    }

    pub(super) fn school_countdown(&self) -> bool {
        self.course().p3563_school() && !self.course().p3563_driving()
    }

    pub(super) fn project_audio(
        &self,
        obs: &crate::FrameObservation,
        frame: &mut crate::AudioFrame,
    ) {
        if self.course().p3563_school() {
            // The desktop scene does not advance the lesson's kart.
            frame.boost_state = obs.booster_state;
        }
    }

    pub(super) fn drive(
        &mut self,
        input: &mut DesktopInput,
        now: f64,
        ticks: &mut u32,
    ) -> Result<Option<crate::RolloutFrame>, String> {
        let mut latest = None;
        while self.next_ms <= now && !self.finished() {
            // A press and release can both arrive within one simulation step.
            // Keep one aiming frame and let the next step publish the release.
            let mut tap = false;
            let mut edges = input.take_edges_through(self.next_ms);
            for edge in &edges {
                tap |= edge.action == crate::action::BOOST && edge.down && !self.held.boost;
                self.held.apply_edge(edge.action, edge.down);
            }
            let change = self.change_at.take_if(|at| *at <= self.next_ms).is_some();
            let mut action = self.held;
            action.boost |= tap;
            edges.retain(|e| e.action == crate::action::FORWARD);
            let frame = if self.school_countdown()
                && (edges.len() > 1 || edges.first().is_some_and(|e| e.event_at_ms < self.next_ms))
            {
                self.session.advance_at(action, change, false, &edges)?
            } else {
                self.session.advance_local(action, change)?
            };
            if let Some(items) = self.items.as_mut() {
                if let Some(view) = self.session.devil_view() {
                    project_devil(items, view, &frame.driver);
                } else {
                    self.session.project_items(items, &frame.driver)?;
                }
            }
            for cue in frame.cues {
                match cue {
                    LessonAction::ShowAction { name, .. } => {
                        self.hint = Some((name, frame.driver.time_ms as u32))
                    }
                    LessonAction::ClearActions => self.hint = None,
                    LessonAction::PlayOk if self.course().p3563_driving() => {
                        self.audio_cues.push(LESSON_OK_CUE);
                    }
                    _ => {}
                }
            }
            latest = Some(frame.driver);
            *ticks += 1;
            self.next_ms += f64::from(TICK_MS);
        }
        Ok(latest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_uses_directions_instead_of_pack_animation_ids() {
        for cue in ["앞으로1@zz", "뒤로2@zz", "왼쪽1@zz", "오른쪽2@zz", "ok@zz"] {
            assert!(!driving_prompt(cue).contains("@zz"));
        }
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn outrun_scene_keeps_the_school_recording_on_retry() -> Result<(), String> {
        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let dir = tempfile::tempdir().unwrap();
        let (session, prepared) = lessons::Session::prepare_session(
            &data,
            dir.path(),
            lessons::Id::School(21),
            "monster10",
            "dao",
        )?;
        let mut race = prepared.unwrap().0;
        assert_eq!(race.start_slot(), session.roster().entries()[0].slot);
        assert_eq!(race.start_slot(), 1);
        race.refresh_best = true;
        race.recording_allowed = true;
        let mut app = Desktop::for_lesson(race, Box::new(session), DesktopOptions::new(800, 600))?;
        let race = app.race.as_mut().unwrap();
        assert!(!race.recording_allowed);
        assert!(!race.refresh_best_for_retry());
        assert_eq!(
            race.ghost_playback.as_ref().unwrap().info()["players"][0]["equipment"]["kart"],
            1430
        );
        app.lesson.as_mut().unwrap().retry(0.)?;
        assert_eq!(race.start_slot(), 1);
        Ok(())
    }

    #[test]
    #[ignore = "requires local CN school pack"]
    fn lesson_owns_inputs_without_a_window() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
        let session = lessons::Session::enter(
            &data,
            dir.path(),
            lessons::Id::School(19),
            "monster10",
            "dao",
        )?;
        let course = session.course();
        let (pack, _) = crate::RacePack::discover(&data, crate::Region::Cn, &mut |_| {})?;
        let race = Race::load_from_pack(
            pack.with_records(crate::Records::Disabled),
            &course.track,
            "monster10",
            "dao",
            crate::RaceOptions::new(course.laps),
            None,
            None,
            &mut |_| {},
        )?;
        let mut app = Desktop::for_lesson(race, Box::new(session), DesktopOptions::new(800, 600))?;
        assert!(app.window.is_none());
        let run = app.lesson.as_mut().unwrap();
        assert!(run.change(4064.));
        run.drive(&mut app.input, 4064., &mut app.ticks)?;
        assert_eq!(run.session.inventory(), Some(("magnet", 0)));
        Ok(())
    }

    fn enter(id: lessons::Id, dir: &std::path::Path) -> Result<Run, String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
        Ok(Run::new(Box::new(lessons::Session::enter(
            data.as_ref(),
            dir,
            id,
            "monster10",
            "dao",
        )?)))
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P3563_DATA"]
    fn driving_script_owns_opening_camera_and_ok_cues() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut run = enter(lessons::Id::School(1), dir.path())?;
        let mut input = DesktopInput::new(Default::default());
        let mut ticks = 0;
        input.press(KeyCode::ArrowUp, false, 16.);
        for at in [1600., 3200., 3904., 7104., 9200.] {
            let frame = run.drive(&mut input, at, &mut ticks)?.unwrap();
            assert_eq!(frame.countdown_step, 0);
            assert_eq!(frame.countdown_start_ms, None);
            assert_eq!(frame.camera_mode, u32::from(at > 3500.));
            assert_eq!(run.hint.is_some(), at > 3500.);
        }
        assert_eq!(run.hint.map(|(name, _)| name), Some("ok@zz"));
        assert_eq!(run.audio_cues, [LESSON_OK_CUE]);
        run.retry(9200.)?;
        let frame = run.drive(&mut input, 9600., &mut ticks)?.unwrap();
        assert_eq!(frame.camera_mode, 0);
        assert!(run.hint.is_none() && run.audio_cues.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "requires local CN school pack"]
    fn movement_input_does_not_dispatch_card_events() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        for step in [8, 19] {
            let mut run = enter(lessons::Id::School(step), dir.path())?;
            let mut input = DesktopInput::new(Default::default());
            let mut ticks = 0;
            input.press(KeyCode::KeyX, false, 4000.);
            let frame = run.drive(&mut input, 4016., &mut ticks)?.unwrap();
            assert_eq!(frame.phase, 2);
            assert!(!run.held.swap);
            if step == 8 {
                assert_eq!(run.session.cards(), Some(5));
                assert_eq!(frame.slots, [13., 5., -1.]);
                assert!(!run.change(4032.));
                input.press(KeyCode::KeyS, false, 4048.);
                let frame = run.drive(&mut input, 4064., &mut ticks)?.unwrap();
                assert_eq!(run.session.cards(), Some(4));
                assert_eq!(frame.slots, [5., 13., -1.]);
            } else {
                assert_eq!(run.session.inventory(), Some(("timeBomb", 1)));
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires local CN school pack"]
    fn garage_review_change_waits_for_its_step() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut run = enter(lessons::Id::School(19), dir.path())?;
        let mut input = DesktopInput::new(Default::default());
        let mut ticks = 0;
        assert_eq!(run.drive(&mut input, 4000., &mut ticks)?.unwrap().phase, 2);
        assert!(run.change(4064.));
        run.drive(&mut input, 4048., &mut ticks)?;
        assert_eq!(run.session.inventory(), Some(("timeBomb", 1)));
        run.drive(&mut input, 4064., &mut ticks)?;
        assert_eq!(run.session.inventory(), Some(("magnet", 0)));
        run.retry(4064.)?;
        assert!(run.change(8064.));
        run.clear();
        run.drive(&mut input, 8080., &mut ticks)?;
        assert_eq!(run.session.inventory(), Some(("timeBomb", 1)));
        Ok(())
    }

    #[test]
    #[ignore = "requires local CN school pack"]
    fn garage_review_timed_keeps_instant_boost() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let mut run = enter(lessons::Id::School(3), dir.path())?;
        let mut input = DesktopInput::new(Default::default());
        if !run.change(16.) {
            input.press(KeyCode::KeyX, false, 16.);
        }
        let mut ticks = 0;
        run.drive(&mut input, 16., &mut ticks)?;
        assert!(run.held.instant_boost);
        Ok(())
    }

    #[test]
    #[ignore = "requires three classic CN school packs"]
    fn legacy_card_needs_a_fresh_press_and_an_in_time_finish() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        for version in [1141, 1243, 1616] {
            let data = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
            let mut run = Run::new(Box::new(lessons::Session::enter(
                data.as_ref(),
                dir.path(),
                lessons::Id::School(9),
                "monster10",
                "bazzi",
            )?));
            let mut ticks = 0;
            let mut input = DesktopInput::new(Default::default());
            // Holding X through countdown produces no new press in the race.
            input.press(KeyCode::KeyX, false, 16.);
            let drive_route = |input: &mut DesktopInput, start: f64| {
                input.press(KeyCode::ArrowUp, false, start + 3008.);
                input.press(KeyCode::ArrowRight, false, start + 5536.);
                input.release(KeyCode::ArrowRight, start + 5632.);
            };
            drive_route(&mut input, 0.);
            input.press(KeyCode::KeyX, true, 4200.);
            let finish = run.drive(&mut input, 12000., &mut ticks)?.unwrap();
            assert!(
                finish.finish_ms.is_some(),
                "{version}: {:?}",
                run.session.verdict()
            );
            assert!(!run.session.verdict().unwrap().passed);
            assert_eq!(run.session.inventory(), Some(("timeBomb", 1)));
            input.release(KeyCode::KeyX, 12000.);
            input.release(KeyCode::ArrowUp, 12000.);
            run.retry(12000.)?;
            assert!(run.change(16000.));
            run.drive(&mut input, 24000., &mut ticks)?;
            let timeout = run.session.verdict().unwrap();
            assert!(!timeout.passed && timeout.elapsed_ms > 6000);
            assert_eq!(run.session.inventory(), Some(("magnet", 0)));
            assert!(run
                .session
                .progress()
                .completion_ms(run.session.course())
                .is_none());
            run.retry(24000.)?;
            assert_eq!(run.session.inventory(), Some(("timeBomb", 1)));
            drive_route(&mut input, 24000.);
            assert!(run.change(28000.));
            run.drive(&mut input, 28000., &mut ticks)?;
            assert_eq!(run.session.inventory(), Some(("magnet", 0)));
            assert!(run.change(28016.));
            let finish = run.drive(&mut input, 36000., &mut ticks)?.unwrap();
            assert!(finish.finish_ms.is_some());
            let result = run.session.verdict().unwrap();
            assert!(result.passed && result.elapsed_ms <= 6000);
            assert_eq!(run.session.inventory(), Some(("magnet", 0)));
            let progress = lessons::Progress::read(dir.path()).unwrap();
            assert_eq!(
                progress.completion_ms(run.session.course()),
                Some(result.elapsed_ms)
            );
            eprintln!("P{version} timeout={timeout:?} retry={result:?}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires CN P2626 and P3563 school packs"]
    fn reversal_media_follows_the_grid_across_skipped_draws_and_retry() -> Result<(), String> {
        for version in [2626, 3563] {
            let dir = tempfile::tempdir().unwrap();
            let data =
                PathBuf::from(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap());
            let session = lessons::Session::enter(
                &data,
                dir.path(),
                lessons::Id::School(14),
                "monster10",
                "dao",
            )?;
            let course = session.course();
            let (pack, _) = crate::RacePack::discover(&data, crate::Region::Cn, &mut |_| {})?;
            let mut race = Race::load_from_pack(
                pack.with_records(crate::Records::Disabled),
                &course.track,
                "monster10",
                "dao",
                crate::RaceOptions::new(course.laps),
                None,
                None,
                &mut |_| {},
            )?;
            let mut client = race.scene_client()?.unwrap();
            let mut run = Run::new(Box::new(session));
            run.load_items(&mut client, &race)?;
            let mut input = DesktopInput::new(Default::default());
            input.press(KeyCode::ArrowUp, false, 3008.);
            let mut ticks = 0;
            let mut phases = Vec::new();
            let mut warnings = 0;
            let mut last = None;
            for tick in 1..=660 {
                let frame = run
                    .drive(&mut input, f64::from(tick * 16), &mut ticks)?
                    .unwrap();
                let items = run.items.as_mut().unwrap();
                let stage = items.view.active.iter().find(|row| row.target == 0);
                if let Some(row) = stage {
                    let key = format!("devil-{}", row.phase);
                    assert!(items.placement(&key, 0, items.view.now).is_some());
                    assert_eq!(
                        items.poses[0],
                        kart_pose(frame.position, frame.right, frame.forward, frame.up)
                    );
                    if phases.last() != Some(&row.phase) {
                        phases.push(row.phase.clone());
                    }
                }
                for cue in items.cues.drain(..) {
                    assert_eq!(cue, "devil-pre:target");
                    assert_eq!(stage.unwrap().at, items.view.now);
                    warnings += 1;
                }
                last = Some(frame);
            }
            assert_eq!(phases, ["pre", "hit"]);
            assert_eq!(warnings, 1);
            assert!(run.items.as_ref().unwrap().view.active.is_empty());
            run.retry(0.)?;
            let mut input = DesktopInput::new(Default::default());
            input.press(KeyCode::ArrowUp, false, 3008.);
            assert_eq!(run.drive(&mut input, 10560., &mut ticks)?, last);
            let items = run.items.unwrap();
            assert_eq!(items.cues, ["devil-pre:target"]);
            assert!(items.view.active.is_empty());
        }
        Ok(())
    }
}

#[cfg(test)]
mod school_tests;

#[cfg(test)]
mod launch_tests;
