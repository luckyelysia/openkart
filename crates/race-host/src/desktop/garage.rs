//! Local races, lessons and story missions share the garage window and renderer.
use super::*;
use crate::{lessons, story, Region};
use crate::{AssetEntry, AssetKind, Catalog, RacePack};
mod paint;
mod stage;
use stage::Stage;

struct Page {
    stage: Stage,
    entries: Vec<AssetEntry>,
    cursor: usize,
}

impl Page {
    fn new(stage: Stage, entries: &[AssetEntry], saved: Option<&str>) -> Result<Self, String> {
        if entries.is_empty() {
            return Err("No choices in this pack".into());
        }
        let cursor = entries
            .iter()
            .position(|entry| Some(entry.id.as_str()) == saved)
            .unwrap_or(0);
        Ok(Self {
            stage,
            entries: entries.to_vec(),
            cursor,
        })
    }

    fn step(&mut self, delta: isize) {
        self.cursor =
            (self.cursor as isize + delta).rem_euclid(self.entries.len() as isize) as usize;
    }

    fn selected(&self) -> &AssetEntry {
        &self.entries[self.cursor]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Exit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    TimeAttack,
    Lesson(lessons::Id),
    Story(String),
}

pub struct Launch {
    pub race: Race,
    pub lesson: Option<Box<lessons::Session>>,
}

mod activities;
use activities::{Activities, Choice};

pub struct Menu {
    pages: [Page; 2],
    page: usize,
    message: String,
    activities: Option<Activities>,
}

impl Menu {
    pub fn new(
        pack: &mut RacePack,
        catalog: &Catalog,
        kart: Option<&str>,
        track: Option<&str>,
    ) -> Result<Self, String> {
        let client = pack.prepared.as_mut().ok_or("Pack already consumed")?;
        let [garage, ready] = Stage::load(client)?;
        Ok(Self {
            pages: [
                Page::new(garage, catalog.entries(AssetKind::Kart), kart)?,
                Page::new(ready, catalog.entries(AssetKind::Track), track)?,
            ],
            page: 0,
            message: String::new(),
            activities: None,
        })
    }

    pub fn set_activities(&mut self, data: PathBuf, region: Region, progress: PathBuf) {
        self.activities = Some(Activities::new(data, region, progress));
    }

    fn hall(&self) -> Option<&Activities> {
        self.activities.as_ref().filter(|a| !a.rows.is_empty())
    }

    fn event(&self) -> Result<Event, String> {
        let Some(a) = self.hall() else {
            return Ok(Event::TimeAttack);
        };
        match &a.rows[a.cursor].1 {
            Choice::Launch(event) => Ok(event.clone()),
            _ => Err("Activity unavailable".into()),
        }
    }

    /// The selected rider, equipment and independent rider paint, if configured.
    pub fn preview_selection(&self) -> Option<(&str, &crate::RaceEquipmentSelection, Option<u32>)> {
        let rider = self.pages[0].stage.rider.as_ref()?;
        Some((&rider.id, &rider.equipment, rider.color))
    }

    pub fn selection(&self) -> (&str, &str) {
        (&self.pages[0].selected().id, &self.pages[1].selected().id)
    }

    pub fn browse(&mut self, delta: i32) {
        self.pages[self.page].step(delta as isize);
        self.message.clear();
    }

    pub fn confirm(&mut self) -> Option<Action> {
        if self.page == 0 {
            self.page = 1;
            self.message.clear();
            None
        } else {
            Some(Action::Start)
        }
    }

    pub fn returned(&mut self, summary: &Summary) {
        if let Some(a) = self.activities.as_mut().filter(|a| !a.rows.is_empty()) {
            a.returned(summary.story.as_ref(), summary.outcome, summary.elapsed_ms);
            self.message.clear();
            return;
        }
        self.page = 0;
        self.message = format!("{:?}   ·   {} ms", summary.outcome, summary.elapsed_ms);
    }

    fn key(&mut self, key: KeyCode) -> Option<Action> {
        use KeyCode::*;
        if let Some(a) = &mut self.activities {
            if matches!(key, KeyL | KeyS) || !a.rows.is_empty() {
                self.message.clear();
                return a.input(key).unwrap_or_else(|e| {
                    self.message = e;
                    None
                });
            }
        }
        let page = &mut self.pages[self.page];
        match key {
            ArrowUp | ArrowLeft => self.browse(-1),
            ArrowDown | ArrowRight => self.browse(1),
            PageUp => self.browse(-10),
            PageDown => self.browse(10),
            Home => page.cursor = 0,
            End => page.cursor = page.entries.len() - 1,
            Enter | NumpadEnter => return self.confirm(),
            Escape if self.page == 1 => self.page = 0,
            Escape => return Some(Action::Exit),
            _ => return None,
        }
        self.message.clear();
        None
    }

    pub fn run(
        mut self,
        mut prepare: impl FnMut(&str, &str) -> Result<Race, String>,
    ) -> Result<(), String> {
        self.activities = None;
        self.message.clear();
        self.run_events(|kart, track, _| {
            Ok(Launch {
                race: prepare(kart, track)?,
                lesson: None,
            })
        })
    }

    pub fn run_events(
        mut self,
        mut prepare: impl FnMut(&str, &str, Event) -> Result<Launch, String>,
    ) -> Result<(), String> {
        let events = EventLoop::new().map_err(|e| e.to_string())?;
        let mut picker = Picker {
            menu: &mut self,
            view: None,
            prepare: &mut prepare,
            race: None,
            result: Ok(()),
            pointer: Pointer::default(),
        };
        events.run_app(&mut picker).map_err(|e| e.to_string())?;
        picker.result
    }
}

struct Picker<'a> {
    menu: &'a mut Menu,
    view: Option<paint::View>,
    prepare: &'a mut dyn FnMut(&str, &str, Event) -> Result<Launch, String>,
    race: Option<Box<Desktop>>,
    result: Result<(), String>,
    pointer: Pointer,
}

#[derive(Default)]
struct Pointer {
    position: Option<[f64; 2]>,
    down: bool,
}

impl Pointer {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => self.position = Some((*position).into()),
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => self.clear(),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.down = state.is_pressed() && self.position.is_some();
            }
            _ => return false,
        }
        true
    }
}

impl Picker<'_> {
    // A process can initialize Bevy only once. Transfer the renderer into the
    // desktop's existing load/retry path and recover it after session teardown.
    fn start(&mut self) -> Result<(), String> {
        let (kart, track) = self.menu.selection();
        let Launch { mut race, lesson } = (self.prepare)(kart, track, self.menu.event()?)?;
        if lesson.is_some() {
            if let crate::RaceSource::Legacy(pack) = &mut race.source {
                pack.preparation
                    .get_or_insert_with(Default::default)
                    .lesson_hints = true;
            }
        }
        let view = self.view.as_mut().ok_or("Missing garage window")?;
        let mut app = Box::new(Desktop::new(
            Some(race),
            DesktopOptions::new(1120, 720),
            None,
            None,
        )?);
        app.return_to_garage = true;
        app.lesson = lesson.map(super::lesson::Run::new);
        app.entry_renderer = view.gpu.take();
        app.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        app.attach_window(view.window.clone());
        self.race = Some(app);
        Ok(())
    }

    fn resume_menu(&mut self, events: &ActiveEventLoop) {
        let Some(app) = &mut self.race else { return };
        let Some(result) = app.result.take() else {
            return;
        };
        let view = self.view.as_mut().expect("race owns a garage window");
        view.gpu = app.entry_renderer.take();
        let lesson = app.lesson.take();
        self.race = None;
        self.pointer.clear();
        view.pointer(None, false);
        match result {
            Ok(summary) => self.menu.returned(&summary),
            Err(e) => self.menu.message = e,
        }
        if let (Some(run), Some(a)) = (lesson, &mut self.menu.activities) {
            if let Err(e) = a.lesson_returned(&run) {
                if !self.menu.message.is_empty() {
                    self.menu.message.push_str(" · ");
                }
                self.menu.message.push_str(&e);
            }
        }
        events.set_control_flow(ControlFlow::Wait);
        view.window.set_title("OpenKart · Garage");
        view.window.request_redraw();
    }
}

impl ApplicationHandler for Picker<'_> {
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let Some(app) = &mut self.race {
            app.about_to_wait(events);
            self.resume_menu(events);
        }
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.view.is_none() {
            match paint::View::new(events) {
                Ok(view) => self.view = Some(view),
                Err(e) => {
                    self.result = Err(e);
                    events.exit();
                }
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(app) = &mut self.race {
            app.window_event(events, id, event);
            self.resume_menu(events);
            return;
        }
        let Some(view) = &mut self.view else { return };
        if view.window.id() != id || events.exiting() {
            return;
        }
        if self.pointer.update(&event) {
            view.pointer(self.pointer.position, self.pointer.down);
            view.window.request_redraw();
        }
        let key = match event {
            WindowEvent::CloseRequested => {
                events.exit();
                return;
            }
            WindowEvent::Resized(_) => {
                view.invalidate_hits();
                view.window.request_redraw();
                return;
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = view.draw(self.menu) {
                    self.result = Err(e);
                    events.exit();
                }
                return;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.pointer.position.and_then(|p| view.hit(p)),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                if event.repeat
                    && matches!(
                        key,
                        KeyCode::Enter
                            | KeyCode::NumpadEnter
                            | KeyCode::Escape
                            | KeyCode::KeyL
                            | KeyCode::KeyN
                            | KeyCode::KeyS
                    )
                {
                    return;
                }
                Some(key)
            }
            _ => None,
        };
        if let Some(key) = key {
            view.invalidate_hits();
            match self.menu.key(key) {
                Some(Action::Exit) => events.exit(),
                Some(Action::Start) => {
                    if let Err(e) = self.start() {
                        eprintln!("Garage: {e}");
                        self.menu.message = e;
                        if let Some(view) = &self.view {
                            view.window.request_redraw();
                        }
                    }
                }
                None => view.window.request_redraw(),
            }
        }
    }
}

#[test]
fn garage_wiring_pointer_tracks_drag_release_and_reset() {
    let device_id = winit::event::DeviceId::dummy();
    let moved = |x| WindowEvent::CursorMoved {
        device_id,
        position: winit::dpi::PhysicalPosition::new(x, 24.),
    };
    let mouse = |state| WindowEvent::MouseInput {
        device_id,
        state,
        button: MouseButton::Left,
    };
    let mut pointer = Pointer::default();
    for event in [
        WindowEvent::CursorLeft { device_id },
        WindowEvent::Focused(false),
    ] {
        assert!(pointer.update(&moved(10.)));
        assert_eq!(pointer.position, Some([10., 24.]));
        assert!(pointer.update(&mouse(ElementState::Pressed)));
        assert!(pointer.update(&moved(18.)));
        assert!(pointer.down);
        assert_eq!(pointer.position, Some([18., 24.]));
        assert!(pointer.update(&mouse(ElementState::Released)));
        assert!(!pointer.down);
        assert_eq!(pointer.position, Some([18., 24.]));
        pointer.update(&mouse(ElementState::Pressed));
        assert!(pointer.update(&event));
        assert_eq!(pointer.position, None);
        assert!(!pointer.down);
    }
    pointer.update(&moved(20.));
    pointer.update(&mouse(ElementState::Pressed));
    pointer.clear();
    assert_eq!(pointer.position, None);
    assert!(!pointer.down);
}
