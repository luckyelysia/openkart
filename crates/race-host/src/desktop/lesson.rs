//! Project the lesson grid's committed driver into the race window.
//! The desktop scene owns rendering only. Never advance a second driver.
use super::*;
use crate::item_media::{kart_pose, ItemMedia, Purpose, RaceItems};
use crate::{host::ghost::outrun, lessons, session::Action, TICK_MS};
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

// Mount the lesson's recording in the normal scene. ReplayProgress already
// samples the projected driver's elapsed time and resets with the scene.
fn bind_outrun(race: &mut Race, course: &lessons::Course) -> Result<(), String> {
    let lessons::Id::School(step) = course.key else {
        return Ok(());
    };
    if !outrun::STEPS.contains(&step) {
        return Ok(());
    }
    let speed = race.speed;
    let pack = &mut race.legacy_mut()?.pack;
    let mut client = pack.take_client()?;
    let opponent = outrun::OutRun::from_client(&mut client, step, speed);
    pack.prepared = Some(client);
    let opponent = opponent?;
    if opponent.playback().track() != course.track || race.ids[0] != course.track {
        return Err("OutRun scene track mismatch".into());
    }
    if opponent.laps != course.laps
        || race.laps != course.laps
        || Some(opponent.limit_ms) != course.limit_ms
    {
        return Err("OutRun scene lap count or time limit mismatch".into());
    }
    race.recording_allowed = false;
    race.refresh_best = false;
    race.ghost = crate::host::ghost::status_for_playback("outrun".into(), opponent.playback());
    race.ghost_playback = Some(opponent.into_playback());
    Ok(())
}

impl lessons::Session {
    /// Prepare the presentation for the same course, using the session's rules.
    /// A check builds the scene without opening a window or advancing a tick.
    pub fn launch(
        data: &std::path::Path,
        directory: &std::path::Path,
        key: lessons::Id,
        kart: &str,
        character: &str,
        options: crate::DesktopOptions,
        check: bool,
    ) -> Result<(), String> {
        options.validate()?;
        let session = Self::enter(data, directory, key, kart, character)?;
        let scene = session.course().prepare(data, kart, character)?.0;
        let app = Desktop::for_lesson(scene, Box::new(session), options)?;
        if !check {
            run_app(app)?;
        }
        Ok(())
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
    // Keep the lesson grid authoritative. The race only supplies the scene.
    fn for_lesson(
        mut race: Race,
        session: Box<lessons::Session>,
        options: DesktopOptions,
    ) -> Result<Self, String> {
        bind_outrun(&mut race, session.course())?;
        if let crate::RaceSource::Legacy(pack) = &mut race.source {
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
    session: Box<lessons::Session>,
    pub(super) items: Option<ItemMedia>,
    held: Action,
    change_at: Option<f64>,
    hint: Option<&'static str>,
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
            hint: None,
            next_ms: f64::from(TICK_MS),
        }
    }

    pub(super) fn load_items(
        &mut self,
        client: &mut Client<'_>,
        race: &Race,
    ) -> Result<(), String> {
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
        self.items = Some(bank.media);
        Ok(())
    }

    pub(super) fn retry(&mut self, now: f64) -> Result<(), String> {
        self.session.retry()?;
        if let Some(items) = &mut self.items {
            items.reset();
        }
        self.clear();
        self.hint = None;
        self.next_ms = now + f64::from(TICK_MS);
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        self.held = Action::default();
        self.change_at = None;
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
        if self.finished() {
            return format!("{} · Enter: retry · Esc: exit", self.summary());
        }
        if let Some(limit) = course.limit_ms.filter(|&ms| ms > 0) {
            title.push_str(&format!(" · {:.2} s", f64::from(limit) / 1000.));
        }
        if let Some((item, remaining)) = self.session.inventory() {
            title.push_str(&format!(" · {item} · X: change ({remaining})"));
        }
        if let Some(hint) = self.hint {
            title.push_str(&format!(" · {hint}"));
        }
        title
    }

    pub(super) fn drive(
        &mut self,
        input: &mut DesktopInput,
        now: f64,
        ticks: &mut u32,
    ) -> Result<Option<crate::RolloutFrame>, String> {
        let mut latest = None;
        while self.next_ms <= now && !self.finished() {
            for edge in input.take_edges_through(self.next_ms) {
                self.held.apply_edge(edge.action, edge.down);
            }
            let change = self.change_at.take_if(|at| *at <= self.next_ms).is_some();
            let frame = self.session.advance_local(self.held, change)?;
            if let (Some(items), Some(view)) = (self.items.as_mut(), self.session.devil_view()) {
                project_devil(items, view, &frame.driver);
            }
            for cue in frame.cues {
                match cue {
                    LessonAction::ShowAction { name, .. } => self.hint = Some(driving_prompt(name)),
                    LessonAction::ClearActions => self.hint = None,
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
        let mut course = lessons::list(&data)?
            .into_iter()
            .find(|c| c.key == lessons::Id::School(21))
            .unwrap();
        let spec = outrun::OutRun::load(&data, 21, crate::SpeedGrade::Standard)?;
        let mut prepared = crate::PreparedRace::load(
            &data,
            &course.track,
            "monster10",
            "dao",
            crate::RaceOptions::new(course.laps),
            crate::Region::Cn,
        )?;
        let race = &mut prepared.0;
        race.refresh_best = true;
        race.recording_allowed = true;
        bind_outrun(race, &course)?;
        assert!(!race.recording_allowed);
        assert!(!race.refresh_best_for_retry());
        assert_eq!(
            race.ghost_playback.as_ref().unwrap().info(),
            spec.playback().info()
        );
        course.track = "factory_R03".into();
        assert!(bind_outrun(race, &course).unwrap_err().contains("track"));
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
    #[ignore = "requires local CN school pack"]
    fn physical_z_does_not_spend_a_swap_or_replacement_card() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        for step in [8, 19] {
            let mut run = enter(lessons::Id::School(step), dir.path())?;
            let mut input = DesktopInput::new(Default::default());
            let mut ticks = 0;
            input.press(KeyCode::KeyZ, false, 4000.);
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
