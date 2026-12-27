use super::*;
use crate::item_media::{kart_pose, ItemMedia};
use openkart_rules::item_presentation::identity_mat4;
use Aim::*;

const PACKS: [u32; 4] = [1141, 1243, 1616, 2626];

fn check_frames(
    pack: u32,
    reticle: &mut Reticle,
    scale: u32,
    mut render: impl FnMut(&[Option<Sprite>; 3]),
) {
    let obs = FrameObservation {
        position: [-6., -1.5, 0.],
        forward: [1., 0., 0.],
        up: [0., 1., 0.],
        ..Default::default()
    };
    let mut items = ItemMedia::default();
    items.positions = vec![obs.position, [-4.9, 5., 2.], [7., -2., 0.]];
    items.poses = vec![
        identity_mat4(),
        kart_pose(
            items.positions[1],
            [0.8, -0.6, 0.],
            [0., 0., 1.],
            [0.6, 0.8, 0.],
        ),
        kart_pose(
            items.positions[2],
            [1., 0., 0.],
            [0., 0.6, 0.8],
            [0., 0.8, -0.6],
        ),
    ];
    // The first target is perpendicular to the shooter and banked. Its
    // rear marker is directly above search. The second target is pitched.
    let mut view = identity_mat4();
    view[14] = 10.;
    let mut proj = identity_mat4();
    proj[0] = 0.5;
    proj[5] = 0.5;
    proj[11] = 1.;
    proj[15] = 0.;
    let viewport = [800 * scale, 600 * scale];
    let scale = f64::from(scale);
    let images = reticle.images.map(Option::unwrap);
    let blend = if pack == 2626 {
        0.444444477558136
    } else {
        0.4444444477558136
    };
    let tracking = if pack <= 1243 {
        213.3333282470703
    } else {
        213.33334350585938
    };
    for (now, angle, lock, warning) in [
        (0, 0., 64., 192.),
        (19, 0., 70.08, 198.08),
        (20, 0.017453288659453392, 70.4, 198.4),
        (199, 0.15707960724830627, 127.68, 255.68),
        (200, 0.17453289031982422, 64., 192.),
    ] {
        let lock = f64::from(lock as f32);
        let warning = f64::from(warning as f32);
        let check = |s: &Sprite, image: usize, x: f64, y: f64, diameter: f64, rotation: f64| {
            for (actual, expected) in s.center.into_iter().zip([x * scale, y * scale]) {
                assert!(
                    (actual - expected).abs() < 1e-8,
                    "P{pack} at {now} ms: {actual} vs {expected}"
                );
            }
            assert_eq!(s.image, images[image]);
            assert_eq!(s.size, diameter * scale);
            assert_eq!(s.angle, rotation);
        };
        let draw = |r: &mut Reticle, items: &ItemMedia| {
            r.update(items, now);
            r.project(&obs, (view, proj), viewport, scale)
        };
        for rocket in [false, true] {
            items.view.aiming_rockets = u16::from(rocket);
            for aim in [Seeking, Tracking(1, 0.5_f32.to_bits()), Locked(1)] {
                items.view.aims[0] = aim;
                let sprites = draw(reticle, &items);
                let [None, Some(s), None] = &sprites else {
                    panic!("P{pack} {aim:?}")
                };
                match aim {
                    Seeking => check(s, 0, 320., 300., 256., angle),
                    Tracking(..) => check(s, 1, 320., 207. + 93. * blend, tracking, angle),
                    Locked(_) => check(s, 2, 320., 207., lock, angle),
                    Idle => unreachable!(),
                }
                render(&sprites);
            }
            // Behind the eye, even though z/w is still 1.
            items.positions[1][2] = -12.;
            let clipped = draw(reticle, &items);
            assert!(clipped.iter().all(Option::is_none));
            render(&clipped);
            items.positions[1][2] = 2.;
        }

        items.view.secondary_aims[0] = Locked(2);
        items.view.aims[1] = Locked(0);
        items.view.aiming_rockets = 3;
        let sprites = draw(reticle, &items);
        let [Some(alert), Some(a), Some(b)] = &sprites else {
            panic!("P{pack} double lock")
        };
        check(alert, 2, 240., 300., warning, angle);
        check(a, 2, 320., 207., lock, angle);
        check(b, 2, 400. + 1400. / 7.5, 340., lock, angle);
        render(&sprites);
        items.spectator = true;
        let hidden = draw(reticle, &items);
        assert!(!reticle.active() && hidden.iter().all(Option::is_none));
        render(&hidden);
        items.spectator = false;
        items.view.secondary_aims[0] = Idle;
        items.view.aims[1] = Idle;
        items.view.aiming_rockets = 1;

        // Mission targets have no kart basis. Keep their existing projection
        // and draw clock even after switching out of spectator mode.
        items.targets.push(true);
        let fixed = draw(reticle, &items);
        let [None, Some(s), None] = &fixed else {
            panic!("P{pack} fixed target")
        };
        check(
            s,
            2,
            285.,
            218.75,
            64. + f64::from(now % 200) * 64. / 200.,
            f64::from(now / 20) * 3.141592025756836 / 180.,
        );
        render(&fixed);
        items.targets.clear();
        items.view.aims[0] = Idle;
        items.view.aiming_rockets = 0;
        let released = draw(reticle, &items);
        assert!(!reticle.active() && released.iter().all(Option::is_none));
        render(&released);
    }
}

#[test]
#[ignore = "requires four CN data packs and an isolated GPU process"]
fn kart_reticles_offscreen() -> Result<(), String> {
    use openkart_race_engine::race_frame_presentation::FramePass;

    let mut gpu = pollster::block_on(BevyRenderer::offscreen([1600, 1200], true)).map_err(msg)?;
    for pack in PACKS {
        let key = format!("OPENKART_TEST_P{pack}_DATA");
        let data = std::env::var_os(&key).ok_or(key)?;
        let mut client = Client::open_with_region(std::path::Path::new(&data), crate::Region::Cn)?;
        let mut reticle = Reticle::default();
        reticle.load(&mut gpu, &mut client);
        let images = reticle.images.map(Option::unwrap);
        for scale in [1, 2] {
            let size @ [w, h] = [800 * scale, 600 * scale];
            let target = gpu
                .port_image(w, h, &[1001, 1001, 1006, 1006], &[], true)
                .map_err(msg)?;
            check_frames(pack, &mut reticle, scale, |sprites| {
                let mut commands = FramePass::Clear.port_row(target, 0, size).unwrap().to_vec();
                let mut bytes = vec![0; 256];
                for sprite in sprites.iter().flatten() {
                    sprite.append(target, &mut commands, &mut bytes);
                }
                gpu.port_frame(0., &commands, &[0., 0., 0., 1.], &bytes, target, &[], 4)
                    .unwrap();
                let (actual, pixels) = gpu.read_presented_rgba(target).unwrap();
                assert_eq!(actual, size);
                if sprites.iter().all(Option::is_none) {
                    assert!(pixels.chunks_exact(4).all(|p| p[..3] == [0; 3]));
                }
                for s in sprites.iter().flatten() {
                    let [x, y] = s.center.map(|n| n.round() as usize);
                    let r = (s.size / 2.).ceil() as usize;
                    let mut colors = [0usize; 3];
                    for row in y - r..y + r {
                        let i = (row * w as usize + x - r) * 4;
                        for pixel in pixels[i..i + 8 * r].chunks_exact(4) {
                            let [red, green, blue, _]: [u8; 4] = pixel.try_into().unwrap();
                            colors[0] += usize::from(green > red && green > blue);
                            colors[1] += usize::from(red > green && green > blue && green > 32);
                            colors[2] += usize::from(red > 128 && green < 32 && blue < 32);
                        }
                    }
                    let phase = images.iter().position(|&id| id == s.image).unwrap();
                    assert!(
                        colors[phase] * 2 > colors.iter().sum::<usize>(),
                        "P{pack} phase {phase} {colors:?}"
                    );
                }
            });
            gpu.port_remove(2, target).map_err(msg)?;
        }
        reticle.dispose(&mut gpu);
    }
    Ok(())
}

#[test]
fn kart_reticle_vectors_and_eye_plane() {
    for (pack, profile) in [
        (1141, Profile::P1141Or1243),
        (1243, Profile::P1141Or1243),
        (1616, Profile::P1616),
        (2626, Profile::P2626),
    ] {
        let mut reticle = Reticle {
            profile,
            images: [Some(10), Some(11), Some(12)],
            ..Default::default()
        };
        for scale in [1, 2] {
            check_frames(pack, &mut reticle, scale, |_| {});
        }

        // Most clock samples round identically. These distinguish intermediate
        // single precision from rounding only the final value.
        reticle.now = 36;
        assert_eq!(
            reticle.pulse(64.),
            if pack == 2626 {
                75.52000427246094
            } else {
                75.5199966430664
            }
        );
        reticle.now = 260;
        assert_eq!(
            reticle.angle(),
            if pack == 2626 {
                0.22689276933670044
            } else {
                0.22689275443553925
            }
        );

        let threshold = 1e-5_f32;
        for (w, visible) in [
            (-1., false),
            (0., false),
            (threshold.next_down(), false),
            (threshold, true),
            (threshold.next_up(), true),
            (1., true),
        ] {
            let mut projection = identity_mat4();
            projection[15] = f64::from(w);
            let camera = (identity_mat4(), projection);
            // Outside the scene's depth interval, with both points on axis.
            let pos = [0., 0., 3.];
            assert_eq!(
                reticle.sprite(pos, None, camera, [800, 600]).is_some(),
                visible
            );
            assert_eq!(reticle.alert(pos, camera, [800, 600]).is_some(), visible);
        }
    }
}
