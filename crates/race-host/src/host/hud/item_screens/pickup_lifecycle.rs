use super::*;
use crate::item_media::{Purpose, RaceItems};
use openkart_race_engine::race_frame_presentation::FramePass;
use openkart_rules::race_items::{
    test_fixtures::{racer, NoCourse},
    ItemState,
};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and an offscreen adapter"]
fn room_pickup_art_keeps_the_reserve_deadline_when_the_shield_is_used() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    let size = [800, 600];
    let mut gpu = pollster::block_on(BevyRenderer::offscreen(size, true)).map_err(msg)?;
    let session = gpu.simulation_begin().map_err(msg)?;
    let target = gpu
        .port_image(size[0], size[1], &[1001, 1001, 1006, 1006], &[], true)
        .map_err(msg)?;

    for team in [false, true] {
        let mut cars = [racer(0, 100.), racer(1, 0.)];
        if team {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
        }
        let boxes = [cars[0].pos, [20., 0., 100.]];
        let mut load = |purpose| {
            RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1, 1],
                &boxes,
                team,
                purpose,
            )
        };
        let rules = load(Purpose::Grid)?.rules;
        let mut media = load(Purpose::Display)?.media;
        let seed = (1..10000)
            .find(|&seed| {
                let mut rng = seed;
                rules.draws.choose(&mut rng, &cars, &cars[0]).0 == "shield"
                    && rules.draws.choose(&mut rng, &cars, &cars[0]).0 == "banana"
            })
            .ok_or("missing shield and banana draws")?;
        let mut hud = HudRenderer::load(
            &mut gpu,
            &mut client,
            session,
            "village_R01",
            true,
            VehicleDashboard {
                observer: false,
                room_mode: Some(crate::RaceMode::grid(true, team)),
                primary_slot: 0,
                name_colors: &[],
                kart_items_by_seat: &[Some(1), Some(1)],
                item_mode: true,
                animal_icon: None,
                story: None,
                school: None,
                has_live_peers: true,
                driver_name: "A",
                rank_colors: &[None, None],
                rank_exceed: &[],
                opening_tunes: &[],
                path: None,
                nine_faces: None,
                manual_dual_boost: false,
                item_slot: "",
                boost_gauge: "",
            },
            None,
            None,
            false,
            &["B".to_string()],
        )?;
        let ui = hud.ui.as_mut().unwrap();
        assert_eq!(ui.changer_cards.len(), 2);
        ui.layout = DisplayLayout::from_metrics(size, 1., ui.logical_size, true);
        let shield = ui.pickup_images[&10];
        let banana = ui.pickup_images[&8];
        assert_ne!(shield, banana);
        let mut screens = ItemScreens::default();
        let mut state = ItemState::for_grid([1, 2], boxes.len(), seed);
        let mut reserve_pixels = None;
        for now in (0..=896u32).step_by(16) {
            if now == 384 {
                cars[0].pos = boxes[1];
            }
            cars[0].pressed = now == 528;
            state.tick_on_course(&rules, &cars, now, u64::from(now / 16), 0, &mut NoCourse)?;
            let (front, images): (f64, &[u32]) = match now {
                112 => (-1., &[shield]),
                256 | 640 => (-1., &[]),
                384 => (-1., &[shield]),
                400 | 496 => (-1., &[shield, banana]),
                512 => (10., &[banana]),
                528 | 768 | 880 => (-1., &[banana]),
                896 => (8., &[]),
                _ => continue,
            };
            let wire = serde_json::to_vec(&state.presentation()).unwrap();
            media.accept_view(serde_json::from_slice(&wire).unwrap(), now);
            assert_eq!(media.view.slots[0].0, [front, -1., -1.], "at {now}");
            if now == 528 {
                assert!(state.cars[0].shield_expiry() > u64::from(now / 16));
                assert_eq!(state.cars[0].slot, Some(Item::Banana));
            }
            screens.observe(&media, &FrameObservation::default());
            let mut commands = FramePass::Clear.port_row(target, 0, size).unwrap().to_vec();
            let mut bytes = vec![0; 256];
            screens.emit_pickup(&hud, target, &mut commands, &mut bytes);
            let drawn: Vec<_> = commands[40..]
                .chunks_exact(40)
                .map(|row| {
                    assert_eq!((row[0], row[1], row[3]), (12, target, 1));
                    row[2]
                })
                .collect();
            assert_eq!(drawn, images, "team={team} at {now}");
            gpu.port_frame(0., &commands, &[0., 0., 0., 1.], &bytes, target, &[], 4)
                .map_err(msg)?;
            let (actual, pixels) = gpu.read_presented_rgba(target).map_err(msg)?;
            assert_eq!(actual, size);
            let lit = pixels.chunks_exact(4).any(|p| p[..3] != [0; 3]);
            assert_eq!(lit, !images.is_empty(), "team={team} at {now}");
            if matches!(now, 384 | 400 | 496) {
                // The second notice still occupies the right half on its dark frame.
                let mut halves = [false; 2];
                for (i, p) in pixels.chunks_exact(4).enumerate() {
                    if p[..3] != [0; 3] {
                        halves[i % 800 / 400] = true;
                    }
                }
                assert_eq!(halves, [true, now != 384], "team={team} at {now}");
            }
            if now == 400 {
                media.focus = 1;
                screens.observe(&media, &FrameObservation::default());
                assert!(screens.pickup_prefix.is_empty() && screens.pickup.is_none());
                media.focus = 0;
                screens.observe(&media, &FrameObservation::default());
                assert_eq!(screens.pickup_prefix, [Some(10)]);
                assert_eq!(screens.pickup, Some(8));
                screens.reset();
                assert!(screens.pickup_prefix.is_empty() && screens.pickup.is_none());
            }
            if now == 512 {
                reserve_pixels = Some(pixels);
            } else if now == 528 {
                assert!(reserve_pixels.as_ref() == Some(&pixels));
            }
        }
        hud.dispose(&mut gpu);
    }
    gpu.port_remove(2, target).map_err(msg)?;
    gpu.simulation_end(session).map_err(msg)?;
    Ok(())
}
