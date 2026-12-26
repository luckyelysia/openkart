use super::*;

pub(super) enum Choice {
    Chapter(String),
    Launch(Event),
    Disabled,
    DefinitionError(String),
}

pub(super) struct Activities {
    data: PathBuf,
    region: Region,
    progress: PathBuf,
    pub(super) rows: Vec<(String, Choice)>,
    pub(super) tab: KeyCode,
    pub(super) chapter: Option<String>,
    positions: std::collections::HashMap<Option<String>, usize>,
    lesson_cursor: usize,
    passed: Vec<Event>,
    last: Option<(Event, String)>,
    pub(super) cursor: usize,
}

impl Activities {
    pub(super) fn new(data: PathBuf, region: Region, progress: PathBuf) -> Self {
        Self {
            data,
            region,
            progress,
            rows: vec![],
            tab: KeyCode::KeyS,
            chapter: None,
            positions: Default::default(),
            lesson_cursor: 0,
            cursor: 0,
            passed: vec![],
            last: None,
        }
    }

    fn remember(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        if self.tab == KeyCode::KeyL {
            self.lesson_cursor = self.cursor;
        } else {
            self.positions.insert(self.chapter.clone(), self.cursor);
        }
    }

    fn open(&mut self, key: KeyCode, chapter: Option<&str>) -> Result<(), String> {
        let mut rows = Vec::new();
        if key == KeyCode::KeyL {
            let progress = lessons::Progress::read(&self.progress).map_err(|e| e.to_string())?;
            for course in lessons::list(&self.data)? {
                let id = match course.key {
                    lessons::Id::Exam(id) => format!("Exam 0x{id:02X}"),
                    lessons::Id::School(id) => format!("School {id}"),
                };
                let mut label = format!("{id} · {}", course.title);
                let choice = if course.kind == lessons::Kind::Unsupported {
                    Choice::Disabled
                } else {
                    if let Some(ms) = progress.completion_ms(&course) {
                        let event = Event::Lesson(course.key);
                        if !self.passed.contains(&event) {
                            self.passed.push(event);
                        }
                        label.push_str(&format!(" · {ms} ms"));
                    }
                    Choice::Launch(Event::Lesson(course.key))
                };
                rows.push((label, choice));
            }
        } else {
            rows = Self::story_rows(story::list(&self.data, self.region, chapter)?, chapter)?;
        }
        if rows.is_empty() {
            return Err("No activities in this pack".into());
        }
        self.remember();
        self.tab = key;
        self.chapter = chapter.map(String::from);
        self.cursor = if key == KeyCode::KeyL {
            self.lesson_cursor
        } else {
            self.positions.get(&self.chapter).copied().unwrap_or(0)
        };
        self.cursor = self.cursor.min(rows.len() - 1);
        self.rows = rows;
        Ok(())
    }

    fn story_rows(
        source: Vec<serde_json::Value>,
        chapter: Option<&str>,
    ) -> Result<Vec<(String, Choice)>, String> {
        let mut rows = Vec::new();
        for row in source {
            let id = row["id"].as_str().ok_or("Missing story id")?;
            let title = row["title"].as_str().unwrap_or(id);
            if chapter.is_none() {
                rows.push((format!("Story · {title}"), Choice::Chapter(id.into())));
                continue;
            }
            if row["status"] == "definition_error" {
                let reason = row["error"].as_str().unwrap_or("Invalid story definition");
                rows.push((
                    format!("{id} · {title}"),
                    Choice::DefinitionError(reason.into()),
                ));
                continue;
            }
            let levels = row["levels"].as_array().ok_or("Missing story levels")?;
            if levels.is_empty() {
                rows.push((format!("{id} · {title}"), Choice::Disabled));
            }
            for level in levels {
                let selector = level["launchSelector"]
                    .as_str()
                    .ok_or("Missing story selector")?;
                rows.push((
                    format!("{selector} · {title}"),
                    Choice::Launch(Event::Story(selector.into())),
                ));
            }
        }
        Ok(rows)
    }

    pub(super) fn hint(&self) -> &str {
        match &self.rows[self.cursor].1 {
            Choice::Disabled => "Disabled · unsupported",
            Choice::DefinitionError(reason) => reason,
            Choice::Chapter(_) => "Enter · View missions",
            Choice::Launch(event) => self
                .last
                .as_ref()
                .filter(|(e, _)| e == event)
                .map_or("Enter · Start", |(_, text)| text),
        }
    }

    pub(super) fn status(&self, index: usize) -> &'static str {
        match &self.rows[index].1 {
            Choice::Disabled => "Unavailable",
            Choice::DefinitionError(_) => "Data error",
            Choice::Chapter(_) => "Chapter",
            Choice::Launch(e) if self.passed.contains(e) => "PASS",
            Choice::Launch(_) => "Ready",
        }
    }

    pub(super) fn confirm(&self) -> Option<&'static str> {
        match &self.rows[self.cursor].1 {
            Choice::Chapter(_) => Some("Open"),
            Choice::Launch(e) if self.last.as_ref().is_some_and(|(last, _)| last == e) => {
                Some("Retry")
            }
            Choice::Launch(_) => Some("Start"),
            _ => None,
        }
    }

    pub(super) fn lesson_returned(
        &mut self,
        run: &super::super::lesson::Run,
    ) -> Result<(), String> {
        if run.finished() {
            if let Choice::Launch(Event::Lesson(key)) = &self.rows[self.cursor].1 {
                self.last = Some((Event::Lesson(*key), run.summary()));
            }
        }
        // A previous attempt may have saved a pass before an unfinished retry.
        self.open(KeyCode::KeyL, None)
    }

    pub(super) fn returned(
        &mut self,
        report: Option<&story::Report>,
        outcome: Outcome,
        elapsed_ms: u32,
    ) {
        let Choice::Launch(event) = &self.rows[self.cursor].1 else {
            return;
        };

        let passed = report.and_then(|r| r.passed);
        let verdict = match passed {
            Some(true) => "WIN",
            Some(false) => "LOSS",
            None if outcome == Outcome::Quit => "QUIT",
            None => "INCOMPLETE",
        };
        if passed == Some(true) && !self.passed.contains(event) {
            self.passed.push(event.clone());
        }
        let reason = report
            .and_then(|r| r.reason)
            .map_or(String::new(), |r| format!(" · {r}"));
        self.last = Some((
            event.clone(),
            format!("{verdict}{reason} · {} ms", elapsed_ms),
        ));
    }

    pub(super) fn next(&self) -> Option<usize> {
        (self.cursor + 1..self.rows.len()).find(|&i| matches!(self.rows[i].1, Choice::Launch(_)))
    }

    pub(super) fn first(&self) -> usize {
        self.cursor / ROW_KEYS.len() * ROW_KEYS.len()
    }

    pub(super) fn input(&mut self, key: KeyCode) -> Result<Option<Action>, String> {
        use KeyCode::*;
        match key {
            KeyL | KeyS => self.open(key, None)?,
            Escape if self.chapter.is_some() => self.open(KeyS, None)?,
            Escape => {
                self.remember();
                self.rows.clear();
            }
            ArrowLeft | ArrowUp => {
                self.cursor = (self.cursor + self.rows.len() - 1) % self.rows.len()
            }
            ArrowDown | ArrowRight => self.cursor = (self.cursor + 1) % self.rows.len(),
            PageUp => self.cursor = self.cursor.saturating_sub(ROW_KEYS.len()),
            PageDown => self.cursor = (self.cursor + ROW_KEYS.len()).min(self.rows.len() - 1),
            Home => self.cursor = 0,
            End => self.cursor = self.rows.len() - 1,
            KeyN => {
                if let Some(i) = self.next() {
                    self.cursor = i;
                }
            }
            Enter | NumpadEnter => match &self.rows[self.cursor].1 {
                Choice::Launch(_) => return Ok(Some(Action::Start)),
                Choice::Chapter(id) => self.open(KeyS, Some(&id.clone()))?,
                _ => {}
            },
            _ => {
                if let Some(slot) = ROW_KEYS.iter().position(|&k| k == key) {
                    let i = self.first() + slot;
                    if matches!(
                        self.rows.get(i),
                        Some((_, Choice::Chapter(_) | Choice::Launch(_)))
                    ) {
                        self.cursor = i;
                    }
                }
            }
        }
        Ok(None)
    }
}

pub(super) const ROW_KEYS: [KeyCode; 5] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
];
#[test]
fn garage_review_story_definition_error_is_visible() {
    let rows = Activities::story_rows(vec![
        serde_json::json!({"id":"1","levels":[],"status":"definition_error","error":"Missing level table"}),
        serde_json::json!({"id":"2","levels":[],"status":"requires_multiplayer"}),
    ],Some("chapter")).unwrap();
    let mut menu = Activities {
        rows,
        ..Activities::new(Default::default(), Region::Cn, Default::default())
    };
    assert!(menu.hint().contains("Missing level table"));
    assert!(!menu.hint().contains("unsupported"));
    menu.cursor = 1;
    assert!(menu.hint().contains("unsupported"));
}

#[test]
fn garage_verdict_retry_and_next() {
    use KeyCode::*;
    let mut a = Activities::new(Default::default(), Region::Cn, Default::default());
    let row = |id: &str| (id.to_owned(), Choice::Launch(Event::Story(id.into())));
    a.rows = vec![row("a"), ("locked".into(), Choice::Disabled), row("b")];
    for (passed, reason, verdict) in [
        (Some(true), Some("finishLine"), "WIN"),
        (Some(false), Some("timeout"), "LOSS"),
        (None, None, "QUIT"),
    ] {
        a.returned(
            Some(&story::Report {
                passed,
                reason,
                ..Default::default()
            }),
            if passed.is_some() {
                Outcome::Finished
            } else {
                Outcome::Quit
            },
            123,
        );
        assert!(a.hint().starts_with(verdict));
        assert!(a.hint().contains(reason.unwrap_or("123 ms")));
        assert_eq!(a.status(0), "PASS");
        assert_eq!(a.confirm(), Some("Retry"));
        assert_eq!(a.input(Enter).unwrap(), Some(Action::Start));
        assert_eq!(a.cursor, 0);
    }
    for outcome in [Outcome::TickLimit, Outcome::Finished] {
        a.returned(None, outcome, 123);
        assert!(a.hint().starts_with("INCOMPLETE"));
    }
    a.input(Digit2).unwrap();
    assert_eq!(a.cursor, 0);
    a.input(ArrowDown).unwrap();
    assert_eq!(a.confirm(), None);
    assert_eq!(a.input(NumpadEnter).unwrap(), None);
    a.input(ArrowUp).unwrap();
    a.input(KeyN).unwrap();
    assert_eq!(a.cursor, 2);
    assert_eq!(a.confirm(), Some("Start"));
    assert_eq!(a.next(), None);
}

#[test]
#[ignore = "requires local CN story and exam packs"]
fn garage_hall_selection_round_trip() -> Result<(), String> {
    use KeyCode::*;
    let temp = tempfile::tempdir().unwrap();
    for (version, key, target) in [
        (3563, KeyS, Event::Story("chapter_NewMoonhill:1:0".into())),
        (872, KeyL, Event::Lesson(lessons::Id::Exam(3))),
    ] {
        let data =
            PathBuf::from(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap());
        let (mut pack, catalog) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
        let mut menu = Menu::new(&mut pack, &catalog, None, None)?;
        menu.set_activities(data, Region::Cn, temp.path().into());
        menu.key(key);
        let chapter = if key == KeyS {
            let index = menu
                .hall()
                .unwrap()
                .rows
                .iter()
                .position(|(_, c)| matches!(c,Choice::Chapter(id) if id=="chapter_NewMoonhill"))
                .unwrap();
            for _ in 0..index {
                menu.key(ArrowDown);
            }
            menu.key(Enter);
            Some(index)
        } else {
            None
        };
        for _ in 0..menu.hall().unwrap().rows.len() {
            if menu.event().ok().as_ref() == Some(&target) {
                break;
            }
            menu.key(ArrowDown);
        }
        assert_eq!(menu.event()?, target);
        assert_eq!(menu.key(Enter), Some(Action::Start));
        menu.key(Escape);
        if let Some(index) = chapter {
            assert_eq!(menu.hall().unwrap().cursor, index);
            menu.key(Enter);
        } else {
            menu.key(key);
        }
        assert_eq!(menu.event()?, target);
        assert_eq!(menu.key(Enter), Some(Action::Start));
    }
    Ok(())
}

#[test]
#[ignore = "requires local CN exam pack"]
fn garage_lesson_first_pass_survives_unfinished_retry() -> Result<(), String> {
    use openkart_rules::lesson::LessonAction;
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P872_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let mut hall = Activities::new(data.clone(), Region::Cn, dir.path().into());
    hall.input(KeyCode::KeyL)?;
    let key = lessons::Id::Exam(0);
    hall.cursor = hall
        .rows
        .iter()
        .position(|(_, choice)| matches!(choice, Choice::Launch(Event::Lesson(id)) if *id == key))
        .unwrap();
    let selected = hall.cursor;
    assert_eq!(hall.status(selected), "Ready");
    let mut lesson = lessons::Session::enter(&data, dir.path(), key, "practiceR4", "dao")?;
    let mut direction = 0;
    for _ in 0..5000 {
        let input = crate::session::Action {
            forward: direction != 1,
            brake: direction == 1,
            right: direction == 2,
            left: direction == 3,
            ..Default::default()
        };
        let frame = lesson.advance(input, false, false)?;
        for cue in frame.cues {
            if matches!(cue, LessonAction::PlayOk) {
                direction += 1;
            }
        }
        if frame.verdict.is_some() {
            break;
        }
    }
    let first = lesson.verdict().expect("exam must finish");
    assert!(first.passed);
    assert_eq!(
        lessons::Progress::read(dir.path())
            .unwrap()
            .completion_ms(lesson.course()),
        Some(first.elapsed_ms)
    );
    let mut run = super::super::lesson::Run::new(Box::new(lesson));
    run.retry(0.)?;
    assert!(!run.finished());
    hall.returned(None, Outcome::Quit, 123);
    hall.lesson_returned(&run)?;
    assert_eq!(hall.cursor, selected);
    assert_eq!(hall.hint(), "QUIT · 123 ms");
    assert_eq!(hall.status(selected), "PASS");
    assert!(hall.rows[selected]
        .0
        .ends_with(&format!(" · {} ms", first.elapsed_ms)));
    Ok(())
}
