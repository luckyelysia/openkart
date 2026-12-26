use super::*;
use openkart_native_ui::host_tree::viewport_rect_for_logical_bounds;

mod preview;
type Rect = [f64; 4];
pub(super) struct View {
    pub window: Arc<Window>,
    pub gpu: Option<BevyRenderer>,
    paint: Paint,
    font: ab_glyph::FontVec,
}

#[derive(Default)]
struct Paint {
    preview: preview::Preview,
    pointer: Option<[f64; 2]>,
    down: bool,
    buttons: Vec<(Rect, KeyCode)>,
}

fn buffer_size(size: PhysicalSize<u32>) -> [u32; 2] {
    clamp_physical_size(size.width, size.height)
}

fn buffer_pointer(size: PhysicalSize<u32>, [x, y]: [f64; 2]) -> [f64; 2] {
    let [w, h] = buffer_size(size);
    [
        x * f64::from(w) / f64::from(size.width.max(1)),
        y * f64::from(h) / f64::from(size.height.max(1)),
    ]
}

#[test]
fn garage_buffer_limits_both_axes() {
    for (physical, expected) in [
        ([5120, 2880], [4096, 2880]),
        ([2880, 5120], [2880, 4096]),
        ([0, 0], [0, 0]),
        ([1920, 1080], [1920, 1080]),
    ] {
        assert_eq!(buffer_size(physical.into()), expected);
        let center = |[w, h]: [u32; 2]| [f64::from(w) / 2., f64::from(h) / 2.];
        assert_eq!(
            buffer_pointer(physical.into(), center(physical)),
            center(expected)
        );
    }
}

impl View {
    pub fn new(events: &ActiveEventLoop) -> Result<Self, String> {
        let window = Arc::new(
            events
                .create_window(
                    Window::default_attributes()
                        .with_title("OpenKart · Garage")
                        .with_inner_size(LogicalSize::new(1120, 720))
                        .with_min_inner_size(LogicalSize::new(640, 480))
                        .with_max_inner_size(PhysicalSize::new(
                            MAX_BACKBUFFER_DIM,
                            MAX_BACKBUFFER_DIM,
                        )),
                )
                .map_err(|e| e.to_string())?,
        );
        let gpu = pollster::block_on(BevyRenderer::create_desktop_with_options(
            window.clone(),
            buffer_size(window.inner_size()),
            false,
            true,
        ))
        .map_err(|e| e.to_string())?;
        let font = notice::system_font().map_err(|e| e.to_string())?;
        window.request_redraw();
        Ok(Self {
            window,
            gpu: Some(gpu),
            font,
            paint: Paint::default(),
        })
    }

    pub fn invalidate_hits(&mut self) {
        self.paint.buttons.clear();
    }

    pub fn hit(&self, pointer: [f64; 2]) -> Option<KeyCode> {
        self.paint.hit(self.window.inner_size(), pointer)
    }

    /// Update input independently of dispatch so disabled buttons cannot fire.
    pub fn pointer(&mut self, position: Option<[f64; 2]>, down: bool) {
        self.paint.pointer = position;
        self.paint.down = down;
    }

    pub fn draw(&mut self, menu: &Menu) -> Result<(), String> {
        let physical = self.window.inner_size();
        if buffer_size(physical).contains(&0) {
            return Ok(());
        }
        let gpu = self.gpu.as_mut().ok_or("Missing garage renderer")?;
        if !self.paint.draw(gpu, &self.font, physical, menu)? {
            self.window.request_redraw();
        }
        Ok(())
    }
}

impl Paint {
    fn register(&mut self, controls: &[Control], project: impl Fn(Rect) -> Rect) {
        self.buttons.extend(
            controls
                .iter()
                .filter(|button| button.enabled)
                .map(|button| (project(button.rect), button.key)),
        );
    }

    fn controls(
        &mut self,
        menu: &Menu,
        layout: &Layout,
        project: impl Fn(Rect) -> Rect + Copy,
    ) -> Vec<Control> {
        let page = &menu.pages[menu.page];
        let [w, h] = layout.size;
        self.buttons.clear();
        let controls = if menu.activities.is_some() {
            hall_controls(menu.hall(), [w, h])
        } else {
            vec![]
        };
        self.register(&controls, project);
        if menu.hall().is_none() {
            for (key, rect) in layout.buttons() {
                if page.entries.len() > 1
                    || !matches!(key, KeyCode::ArrowLeft | KeyCode::ArrowRight)
                {
                    self.buttons.push((project(rect), key));
                }
            }
        }
        controls
    }

    fn hit(&self, physical: PhysicalSize<u32>, pointer: [f64; 2]) -> Option<KeyCode> {
        let [x, y] = buffer_pointer(physical, pointer);
        self.buttons
            .iter()
            .find(|([l, t, w, h], _)| x >= *l && x < l + w && y >= *t && y < t + h)
            .map(|(_, key)| *key)
    }

    fn draw(
        &mut self,
        gpu: &mut BevyRenderer,
        font: &ab_glyph::FontVec,
        physical: PhysicalSize<u32>,
        menu: &Menu,
    ) -> Result<bool, String> {
        let size = buffer_size(physical);
        gpu.resize(size[0], size[1]).map_err(|e| e.to_string())?;
        // A missing actor must not block browsing or race preparation.
        if menu.hall().is_none() && self.preview.update(gpu, menu).is_err() {
            self.preview.image = None;
        }
        let page = &menu.pages[menu.page];
        let stage = &page.stage;
        let [w, h] = stage.size;
        let project = |rect| {
            let (x, y, w, h) = viewport_rect_for_logical_bounds(size, stage.size, rect);
            [x, y, w, h]
        };
        let accent = match stage.dialect {
            "Classic2009" => [1., 0.72, 0.16, 1.],
            "Revolution2012" => [0.42, 0.88, 0.49, 1.],
            _ => [0.21, 0.81, 1., 1.],
        };
        let dark = [0.035, 0.073, 0.14, 1.];
        let muted = [0.62, 0.74, 0.89, 1.];
        let bright = [1.; 4];
        let panel = [0.08, 0.15, 0.26, 1.];
        let garage = menu.page == 0;
        let layout = Layout::new(stage);
        let [x, y, width, height] = layout.list;
        let [px, py, pw, ph] = layout.preview;
        let controls = self.controls(menu, &layout, project);
        let hover = self.pointer.and_then(|p| self.hit(physical, p));
        let hint =
            "Arrows   Browse       PgUp / PgDn   Skip 10       Enter   Confirm       Esc   Back";
        let shown = notice::paint(gpu, size, None, |gpu, images, white, quad| {
            let mut labels = Vec::new();
            let mut label = |text: &str, cx: f64, cy: f64, px: f64, max: f64, color| {
                let [x, y, width, height] = project([cx, cy, max, px]);
                let ([tw, th], pixels) =
                    notice::fitted_title(font, text, height as f32, width as u32);
                let image = (tw, th, pixels);
                let (tw, th) = (tw as f64, th as f64);
                labels.push((image, [x - tw / 2., y - th / 2., tw, th], color));
                Ok::<_, openkart_race_engine::RuntimeError>(())
            };
            quad(white, project([0., 0., w, h]), dark);
            quad(white, project([0., 0., w, h * 0.009]), accent);
            for button in &controls {
                let [x, y, bw, bh] = button.rect;
                let over = hover == Some(button.key);
                let (bg, fg) = match button_state(!button.enabled, over, self.down) {
                    3 => (panel, muted),
                    2 => (dark, accent),
                    1 => ([0.21, 0.41, 0.58, 1.], bright),
                    _ if button.selected => (accent, dark),
                    _ => ([0.13, 0.24, 0.38, 1.], bright),
                };
                quad(white, project(button.rect), bg);
                if button.selected && !button.enabled {
                    quad(white, project([x, y, w * 0.006, bh]), accent);
                }
                if let Some(status) = button.status {
                    label(
                        &button.text,
                        x + bw * 0.41,
                        y + bh / 2.,
                        h * 0.035,
                        bw * 0.78,
                        fg,
                    )?;
                    label(status, x + bw * 0.9, y + bh / 2., h * 0.029, bw * 0.18, fg)?;
                } else {
                    label(
                        &button.text,
                        x + bw / 2.,
                        y + bh / 2.,
                        h * 0.034,
                        bw * 0.92,
                        fg,
                    )?;
                }
            }
            if let Some(a) = menu.hall() {
                label(
                    "ACTIVITY HALL",
                    w * 0.22,
                    h * 0.077,
                    h * 0.05,
                    w * 0.36,
                    bright,
                )?;
                let title = a.chapter.as_deref().unwrap_or(if a.tab == KeyCode::KeyL {
                    "Driving school"
                } else {
                    "Story chapters"
                });
                label(
                    &format!("{title}    {} / {}", a.cursor + 1, a.rows.len()),
                    w * 0.5,
                    h * 0.18,
                    h * 0.037,
                    w * 0.9,
                    bright,
                )?;
                let message = if menu.message.is_empty() {
                    a.hint()
                } else {
                    &menu.message
                };
                label(message, w * 0.5, h * 0.74, h * 0.036, w * 0.91, accent)?;
                let help =
                    "1–5   Select    Arrows   Browse    PgUp / PgDn   Page    Enter   Confirm";
                label(help, w * 0.5, h * 0.94, h * 0.028, w * 0.91, muted)?;
            } else {
                let heading = if garage {
                    "01    GARAGE"
                } else {
                    "02    TIME ATTACK"
                };
                label(heading, w * 0.2, h * 0.075, h * 0.051, w * 0.35, bright)?;
                let other = menu.pages[1 - menu.page].selected();
                label(
                    other.display_name(),
                    w * 0.72,
                    h * 0.075,
                    h * 0.036,
                    w * 0.47,
                    muted,
                )?;
                quad(white, project(layout.preview), panel);
                quad(white, project(layout.list), panel);
                if let Some(stage::Sprite(iw, ih, pixels)) = &self.preview.image {
                    let id = gpu.port_image(*iw, *ih, &notice::SAMPLER, pixels, false)?;
                    images.push(id);
                    let [l, t, bw, bh] = project(layout.preview);
                    let scale = (bw / f64::from(*iw)).min(bh / f64::from(*ih));
                    let (dw, dh) = (scale * f64::from(*iw), scale * f64::from(*ih));
                    quad(id, [l + (bw - dw) / 2., t + (bh - dh) / 2., dw, dh], bright);
                } else {
                    label(
                        "Preview unavailable",
                        px + pw / 2.,
                        py + ph / 2.,
                        h * 0.03,
                        pw * 0.9,
                        muted,
                    )?;
                }
                if let Some(rider) = &menu.pages[0].stage.rider {
                    label(
                        &rider.id,
                        px + pw / 2.,
                        py + ph * 0.9,
                        h * 0.028,
                        pw * 0.86,
                        muted,
                    )?;
                }
                let cx = x + width / 2.;
                let entry = page.selected();
                label(
                    &format!("{}   /   {}", page.cursor + 1, page.entries.len()),
                    cx,
                    y + height * 0.16,
                    h * 0.03,
                    width * 0.5,
                    accent,
                )?;
                label(
                    entry.display_name(),
                    cx,
                    y + height * 0.46,
                    h * 0.049,
                    width * 0.68,
                    bright,
                )?;
                if entry.name.is_some() {
                    label(
                        &entry.id,
                        cx,
                        y + height * 0.72,
                        h * 0.026,
                        width * 0.66,
                        muted,
                    )?;
                }
                for (i, (key, rect)) in layout.buttons().into_iter().enumerate() {
                    let state = button_state(
                        i < 2 && page.entries.len() == 1,
                        hover == Some(key),
                        self.down,
                    );
                    let [l, t, bw, bh] = rect;
                    let (cx, cy) = (l + bw / 2., t + bh / 2.);
                    let color = match state {
                        1 => [0.21, 0.41, 0.58, 1.],
                        2 => [0.06, 0.11, 0.2, 1.],
                        3 => panel,
                        _ if i == 3 => accent,
                        _ => [0.13, 0.24, 0.38, 1.],
                    };
                    quad(white, project(rect), color);
                    if let Some(stage::Sprite(iw, ih, pixels)) = menu.pages[0]
                        .stage
                        .arrows
                        .get(i)
                        .and_then(|a| a[state].as_ref())
                    {
                        let id = gpu.port_image(*iw, *ih, &notice::SAMPLER, pixels, false)?;
                        images.push(id);
                        let scale = 0.8 * (bw / f64::from(*iw)).min(bh / f64::from(*ih));
                        let (dw, dh) = (scale * f64::from(*iw), scale * f64::from(*ih));
                        quad(id, project([cx - dw / 2., cy - dh / 2., dw, dh]), bright);
                    } else {
                        let text = [
                            "<",
                            ">",
                            if garage { "Exit" } else { "Back" },
                            if garage {
                                "Choose track"
                            } else {
                                "Save & race"
                            },
                        ][i];
                        label(
                            text,
                            cx,
                            cy,
                            h * 0.036,
                            bw * 0.9,
                            if i == 3 && state == 0 {
                                dark
                            } else if state == 3 {
                                muted
                            } else {
                                bright
                            },
                        )?;
                    }
                }
                if !menu.message.is_empty() {
                    label(
                        &menu.message,
                        w * 0.5,
                        h * 0.717,
                        h * 0.03,
                        w * 0.92,
                        accent,
                    )?;
                }
                if controls.is_empty() {
                    label(hint, w * 0.5, h * 0.93, h * 0.028, w * 0.92, muted)?;
                } else {
                    label(
                        "Arrows · Browse    Enter · Confirm",
                        w * 0.24,
                        h * 0.93,
                        h * 0.028,
                        w * 0.42,
                        muted,
                    )?;
                }
            }
            for ((tw, th, pixels), rect, color) in labels {
                let id = gpu.port_image(tw, th, &notice::SAMPLER, &pixels, false)?;
                images.push(id);
                quad(id, rect, color);
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        if !shown {
            self.buttons.clear();
        }
        Ok(shown)
    }
}

fn button_state(disabled: bool, hover: bool, down: bool) -> usize {
    if disabled {
        3
    } else if hover && down {
        2
    } else {
        usize::from(hover)
    }
}

struct Layout {
    list: Rect,
    preview: Rect,
    size: [f64; 2],
}

impl Layout {
    fn new(stage: &Stage) -> Self {
        let [w, h] = stage.size;
        let [x, _, width, _] = stage.anchor;
        let left = stage
            .preview
            .map_or(x + width / 2. >= w / 2., |[px, _, pw, _]| {
                px + pw / 2. < w / 2.
            });
        let (preview, list) = if stage.dialect == "Monocoque" && stage.preview.is_some() {
            let y = stage.anchor[1].clamp(h * 0.49, h * 0.52);
            (
                [w * 0.04, h * 0.14, w * 0.92, y - h * 0.16],
                [w * 0.04, y, w * 0.92, h * 0.68 - y],
            )
        } else {
            let width = width.clamp(w * 0.46, w * 0.54);
            let pw = w * 0.90 - width;
            let (px, lx) = if left {
                (w * 0.04, w * 0.06 + pw)
            } else {
                (w * 0.06 + width, w * 0.04)
            };
            (
                [px, h * 0.14, pw, h * 0.54],
                [lx, h * 0.14, width, h * 0.54],
            )
        };
        Self {
            preview,
            list,
            size: stage.size,
        }
    }

    fn buttons(&self) -> [(KeyCode, Rect); 4] {
        let [w, h] = self.size;
        let [x, y, width, height] = self.list;
        let d = h * 0.08;
        let top = y + (height - d) / 2.;
        [
            (KeyCode::ArrowLeft, [x + width * 0.025, top, d, d]),
            (KeyCode::ArrowRight, [x + width * 0.975 - d, top, d, d]),
            (KeyCode::Escape, [w * 0.18, h * 0.765, w * 0.22, h * 0.095]),
            (KeyCode::Enter, [w * 0.46, h * 0.765, w * 0.36, h * 0.095]),
        ]
    }
}

#[cfg(test)]
mod tests;

struct Control {
    key: KeyCode,
    rect: Rect,
    text: String,
    status: Option<&'static str>,
    selected: bool,
    enabled: bool,
}

fn hall_controls(hall: Option<&Activities>, [w, h]: [f64; 2]) -> Vec<Control> {
    use KeyCode::*;
    let mut controls = vec![];
    let mut add = |key, [x, y, width, height]: Rect, text: String, status, selected, enabled| {
        controls.push(Control {
            key,
            rect: [x * w, y * h, width * w, height * h],
            text,
            status,
            selected,
            enabled,
        });
    };
    let y = if hall.is_some() { 0.036 } else { 0.89 };
    for (key, x, text) in [(KeyL, 0.48, "L · Lessons"), (KeyS, 0.73, "S · Story")] {
        add(
            key,
            [x, y, 0.23, 0.08],
            text.into(),
            None,
            hall.is_some_and(|a| a.tab == key),
            true,
        );
    }
    if let Some(a) = hall {
        for (slot, key) in activities::ROW_KEYS.into_iter().enumerate() {
            let i = a.first() + slot;
            let Some((title, choice)) = a.rows.get(i) else {
                break;
            };
            add(
                key,
                [0.04, 0.23 + slot as f64 * 0.094, 0.92, 0.083],
                format!("{}    {title}", slot + 1),
                Some(a.status(i)),
                i == a.cursor,
                matches!(choice, Choice::Chapter(_) | Choice::Launch(_)),
            );
        }
        add(
            Escape,
            [0.04, 0.8, 0.20, 0.09],
            "Esc · Back".into(),
            None,
            false,
            true,
        );
        add(
            ArrowUp,
            [0.26, 0.8, 0.09, 0.09],
            "↑".into(),
            None,
            false,
            a.rows.len() > 1,
        );
        add(
            ArrowDown,
            [0.36, 0.8, 0.09, 0.09],
            "↓".into(),
            None,
            false,
            a.rows.len() > 1,
        );
        add(
            KeyN,
            [0.47, 0.8, 0.20, 0.09],
            "N · Next".into(),
            None,
            false,
            a.next().is_some(),
        );
        let action = a.confirm();
        add(
            Enter,
            [0.69, 0.8, 0.27, 0.09],
            action.unwrap_or("Unavailable").into(),
            None,
            true,
            action.is_some(),
        );
    }
    controls
}

#[test]
fn garage_hall_hit_targets() {
    let mut hall = Activities::new(Default::default(), Region::Cn, Default::default());
    hall.rows = vec![
        ("race".into(), Choice::Launch(Event::Story("one".into()))),
        ("locked".into(), Choice::Disabled),
        ("broken".into(), Choice::DefinitionError("bad".into())),
    ];
    for logical in [[800., 600.], [1024., 768.], [1600., 900.]] {
        for [w, h] in [
            [640, 480],
            [1120, 720],
            [1920, 1080],
            [5120, 2880],
            [2880, 5120],
        ] {
            let physical = PhysicalSize::new(w, h);
            let size = buffer_size(physical);
            let project = |rect| {
                let (x, y, w, h) = viewport_rect_for_logical_bounds(size, logical, rect);
                [x, y, w, h]
            };
            for cursor in 0..hall.rows.len() {
                hall.cursor = cursor;
                let controls = hall_controls(Some(&hall), logical);
                let mut paint = Paint::default();
                paint.register(&controls, project);
                for button in controls {
                    let [x, y, bw, bh] = project(button.rect);
                    let expected = match button.key {
                        KeyCode::Digit2 | KeyCode::Digit3 | KeyCode::KeyN => None,
                        KeyCode::Enter if cursor != 0 => None,
                        key => Some(key),
                    };
                    for fraction in [0.01, 0.5, 0.99] {
                        let p = [
                            (x + bw * fraction) * w as f64 / size[0] as f64,
                            (y + bh * fraction) * h as f64 / size[1] as f64,
                        ];
                        assert_eq!(paint.hit(physical, p), expected);
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a local CN pack"]
fn garage_hall_pack_hits() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("OPENKART_GARAGE_DATA").unwrap());
    let temp = tempfile::tempdir().unwrap();
    let (mut pack, catalog) = RacePack::discover(&dir, Region::Cn, &mut |_| {})?;
    let mut menu = Menu::new(&mut pack, &catalog, None, None)?;
    menu.set_activities(dir, Region::Cn, temp.path().into());
    menu.key(KeyCode::KeyL);
    if menu.hall().is_none() {
        menu.key(KeyCode::KeyS);
    }
    assert!(menu.hall().is_some(), "{}", menu.message);
    let stage = &menu.pages[0].stage;
    eprintln!("Hall {}", stage.dialect);
    let mut paint = Paint::default();
    let layout = Layout::new(stage);
    for [w, h] in [[640, 480], [1120, 720], [5120, 2880], [2880, 5120]] {
        let physical = PhysicalSize::new(w, h);
        let size = buffer_size(physical);
        let controls = paint.controls(&menu, &layout, |rect| {
            let (x, y, w, h) = viewport_rect_for_logical_bounds(size, stage.size, rect);
            [x, y, w, h]
        });
        assert_eq!(
            paint.buttons.len(),
            controls.iter().filter(|button| button.enabled).count()
        );
        for button in controls {
            let (x, y, bw, bh) = viewport_rect_for_logical_bounds(size, stage.size, button.rect);
            let center = [
                (x + bw / 2.) * w as f64 / size[0] as f64,
                (y + bh / 2.) * h as f64 / size[1] as f64,
            ];
            assert_eq!(
                paint.hit(physical, center),
                button.enabled.then_some(button.key)
            );
        }
    }
    Ok(())
}
