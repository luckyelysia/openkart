//! Local pickup panels, sampled from the accepted race snapshot.
use super::*;

fn panel(layout: &DisplayLayout, offset: f64) -> [f64; 4] {
    // Shift each icon from the canvas center in 800 x 600 HUD units.
    let unit = layout.canvas_height / 600.;
    let side = 64. * unit;
    layout.project_rect(
        Rect::new(
            (layout.canvas_width - side) / 2. + offset * unit,
            200. * unit,
            side,
            side,
        ),
        0.,
    )
}

impl ItemScreens {
    pub(crate) fn emit_pickup(
        &self,
        hud: &HudRenderer,
        target: u32,
        commands: &mut Vec<u32>,
        bytes: &mut Vec<u8>,
    ) {
        let Some(ui) = &hud.ui else { return };
        // Keep every pending position in the centered row, even when a
        // panel is dark or the selected kart has no matching artwork.
        let icons = self.pickup_prefix.iter().chain([&self.pickup]);
        const SPACING: f64 = 84.;
        let left = -0.5 * SPACING * self.pickup_prefix.len() as f64;
        for (index, icon) in icons.enumerate() {
            if let Some(image) = icon.and_then(|id| ui.pickup_images.get(&id)) {
                submit(
                    &ui.layout,
                    target,
                    *image,
                    left + index as f64 * SPACING,
                    commands,
                    bytes,
                );
            }
        }
    }
}

fn submit(
    layout: &DisplayLayout,
    target: u32,
    image: u32,
    offset: f64,
    commands: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
) {
    let identity = [1., 0., 0., 1., 0., 0.];
    let rect = panel(layout, offset);
    let size = layout.physical;
    sprite(target, image, rect, identity, size, commands, bytes);
}

#[test]
fn pickup_notice_tracks_the_local_driver_and_clears_on_reset() {
    let mut media = ItemMedia::default();
    let mut screens = ItemScreens::default();
    let mut obs = FrameObservation::default();
    media.view.pickups[0] = Some(7);
    media.focus = 1;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
    media.view.pickups[1] = Some(0);
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, Some(0));
    media.spectator = true;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
    media.spectator = false;
    screens.observe(&media, &obs);
    obs.finished = true;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
    obs.finished = false;
    screens.observe(&media, &obs);
    obs.reset_kart_action = true;
    screens.observe(&media, &obs);
    assert_eq!(screens.pickup, None);
}

#[test]
fn pickup_notice_scales_with_the_hud() {
    for (screen, dpi, logical, expected) in [
        ([800, 600], 1., [800., 600.], [368., 200., 64., 64.]),
        ([1920, 900], 1., [1024., 768.], [912., 300., 96., 96.]),
        ([1600, 1200], 2., [800., 600.], [736., 400., 128., 128.]),
        ([800, 800], 1., [800., 600.], [368., 300., 64., 64.]),
    ] {
        let layout = DisplayLayout::from_metrics(screen, dpi, logical, true);
        for (a, b) in panel(&layout, 0.).into_iter().zip(expected) {
            assert!((a - b).abs() < 1e-6, "{screen:?}: {a} != {b}");
        }
    }
}

#[test]
fn partial_talisman_then_pickup_preserves_rows_offsets_and_geometry() {
    let mut screens = ItemScreens::default();
    // Left has normal and press_big, right and up have only press, down has no art.
    let mut images = [1, 0, 0, 2, 0, 0, 3, 0, 0, 0, 4].into_iter();
    let warnings = screens.load_arrows(|_| images.next().filter(|&id| id != 0).ok_or("absent"));
    assert_eq!(warnings.len(), 2);
    assert_eq!(warnings[0], "down direction unavailable");
    let state = json!({
        "cast": 1, "keys": [0, 1, 2, 3, 0], "matched": 2, "settled": 1, "wrong": false
    });
    screens.talisman = serde_json::from_value(state).unwrap();
    let (mut commands, mut bytes) = (vec![77; 40], vec![88; 3]);
    let layout = DisplayLayout::from_metrics([1600, 1200], 2., [800., 600.], true);
    screens.emit_talisman(9, [0., 1200.], &mut commands, &mut bytes);
    screens.emit_talisman(9, layout.physical, &mut commands, &mut bytes);
    screens.reset();
    screens.emit_talisman(9, layout.physical, &mut commands, &mut bytes);
    submit(&layout, 9, 5, 0., &mut commands, &mut bytes);
    let small = [-52., -80., 104., 160.];
    let big = [-81., -124., 162., 248.];
    let arrow = |x| [1.5625, 0., 0., 1.5625, x, 342.1875];
    let mut expected = vec![88; 3];
    assert_eq!(&commands[..40], &[77; 40]);
    assert_eq!(commands.len(), 240);
    let draws = [
        (2, small, arrow(318.75)),
        (3, big, arrow(559.375)),
        (4, big, arrow(800.)),
        (1, small, arrow(1281.25)),
        (5, [736., 400., 128., 128.], [1., 0., 0., 1., 0., 0.]),
    ];
    for (i, (image, rect, matrix)) in draws.into_iter().enumerate() {
        let mut row = [0; 40];
        row[..5].copy_from_slice(&[12, 9, image, 1, 3 + 128 * i as u32]);
        assert_eq!(commands[40 + i * 40..80 + i * 40], row);
        let clip = [0., 0., 1600., 1200.];
        expected.extend(encode(rect, matrix, [0., 0., 1., 1.], [1.; 4], clip).unwrap());
    }
    assert_eq!(bytes, expected);
    assert_eq!(screens.take_arrows().collect::<Vec<_>>(), [1, 2, 3, 4]);
    assert_eq!(screens.take_arrows().count(), 0);
}
