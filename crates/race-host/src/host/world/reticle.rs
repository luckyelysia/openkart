//! Item aiming overlay. Lock authority belongs to the race, including remote
//! races where the camera driver's slot need not be zero.
use super::*;
use openkart_rules::item_presentation::project_reticle;
use openkart_rules::race_items::Aim;

#[derive(Clone, Copy)]
struct Target {
    position: [f64; 3],
    score: Option<f32>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Profile {
    P872,
    P1141Or1243,
    P1616,
    P2626,
    P3563,
    #[default]
    Other,
}

#[derive(Default)]
pub(super) struct Reticle {
    profile: Profile,
    kart_aim: bool,
    images: [Option<u32>; 3],
    aiming: bool,
    threatened: bool,
    targets: [Option<Target>; 2],
    now: u32,
}

pub(super) struct Sprite {
    image: u32,
    center: [f64; 2],
    size: f64,
    angle: f64,
    screen: [f64; 2],
}

fn rocket_lock(view: &openkart_rules::race_items::ItemView, focus: usize) -> bool {
    view.aims.iter().enumerate().any(|(owner, primary)| {
        owner != focus
            && view.aiming_rockets & (1 << owner) != 0
            && (*primary == Aim::Locked(focus) || view.secondary_aims[owner] == Aim::Locked(focus))
    })
}

impl Reticle {
    #[cfg(test)]
    pub(super) fn with_images(images: [Option<u32>; 3]) -> Self {
        Self {
            images,
            ..Default::default()
        }
    }

    pub(super) fn load(&mut self, renderer: &mut BevyRenderer, client: &mut Client<'_>) {
        self.profile = if client.is_p872() {
            Profile::P872
        } else if client.is_p3563() {
            Profile::P3563
        } else if client.is_p2626() {
            Profile::P2626
        } else {
            match client.legacy_time_attack().map(|pack| pack.era) {
                Some(crate::Era::Classic | crate::Era::Peak) => Profile::P1141Or1243,
                Some(crate::Era::Wide) => Profile::P1616,
                _ => Profile::Other,
            }
        };
        for (image, suffix) in self.images.iter_mut().zip(['a', 'b', 'c']) {
            let mut path = format!("item/common/crosshair{suffix}.png");
            let mut load = || {
                let file = match client.find_exact(&path)? {
                    Some(file) => file,
                    None => {
                        // Before the common directory, rocket and magnet each shipped this set.
                        path = format!("item/rocket/crosshair{suffix}.png");
                        client
                            .find_exact(&path)?
                            .ok_or_else(|| format!("missing {path}"))?
                    }
                };
                let ([width, height], pixels) = decode_image(&path, &file.bytes)?;
                renderer
                    .port_image(width, height, &[1001, 1001, 1006, 1006], &pixels, false)
                    .map_err(msg)
            };
            match load() {
                Ok(id) => *image = Some(id),
                Err(e) => eprintln!("item reticle {path}: {e}"),
            }
        }
    }
    pub(super) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        for image in self.images.iter_mut().filter_map(Option::take) {
            let _ = renderer.port_remove(2, image);
        }
    }
    pub(super) fn reset(&mut self) {
        *self = Self {
            images: self.images,
            profile: self.profile,
            ..Default::default()
        };
    }
    pub(super) fn update(&mut self, items: &crate::item_media::ItemMedia, now: u32) {
        if items.spectator {
            self.reset();
            return;
        }
        self.threatened = rocket_lock(&items.view, items.focus);
        self.aiming = items.view.aim(items.focus).is_some();
        self.kart_aim = self.profile != Profile::Other && items.targets.is_empty();
        self.targets = [&items.view.aims, &items.view.secondary_aims].map(|aims| {
            let (i, score) = match *aims.get(items.focus)? {
                Aim::Tracking(i, bits) => (i, Some(f32::from_bits(bits))),
                Aim::Locked(i) => (i, None),
                Aim::Idle | Aim::Seeking => return None,
            };
            if i == items.focus || items.view.hidden(items.focus, i) {
                return None;
            }
            let mut position = *items.positions.get(i)?;
            if self.kart_aim {
                // The target's rear and up columns are in client coordinates.
                let m = items.poses.get(i)?;
                let rear = [m[4], m[6], -m[5]];
                let up = [m[8], m[10], -m[9]];
                position = std::array::from_fn(|j| position[j] + 2. * rear[j] + 1.5 * up[j]);
            }
            Some(Target { position, score })
        });
        self.now = now;
    }
    pub(super) fn active(&self) -> bool {
        (self.aiming || self.threatened) && self.images.iter().any(Option::is_some)
    }

    pub(super) fn project(
        &self,
        obs: &FrameObservation,
        camera: ([f64; 16], [f64; 16]),
        size: [u32; 2],
        scale_factor: f64,
    ) -> [Option<Sprite>; 3] {
        // Search starts in front of the shooter. An incoming warning is
        // centered behind the victim, even while that victim is also aiming.
        let anchor = |p: [f64; 3], distance: f64| {
            std::array::from_fn(|i| p[i] + distance * obs.forward[i] + 1.5 * obs.up[i])
        };
        let origin = anchor(obs.position, if self.kart_aim { 2. } else { -2. });
        let [primary, secondary] = if self.kart_aim {
            self.targets
        } else {
            self.targets.map(|t| {
                t.map(|t| Target {
                    position: anchor(t.position, -2.),
                    ..t
                })
            })
        };
        let incoming = self
            .threatened
            .then(|| self.alert(anchor(obs.position, -2.), camera, size))
            .flatten();
        let own = self
            .aiming
            .then(|| self.sprite(origin, primary, camera, size))
            .flatten();
        // A second lock or tracking marker has its own score. Both shots
        // share the same search circle while looking for a target.
        let second = secondary.and_then(|target| self.sprite(origin, Some(target), camera, size));
        [incoming, own, second].map(|sprite| {
            sprite.map(|mut s| {
                // Projection already returns framebuffer coordinates. Only the
                // texture extent is expressed in logical window pixels.
                s.size *= scale_factor;
                s
            })
        })
    }
    // Fixed mission targets have no kart pose. Keep their previous draw
    // clock and clipping rules when these packs switch to a mission.
    fn draw_profile(&self) -> Profile {
        match self.profile {
            Profile::P1141Or1243 | Profile::P1616 | Profile::P2626 if !self.kart_aim => {
                Profile::Other
            }
            profile => profile,
        }
    }

    fn angle(&self) -> f64 {
        let degrees = (self.now / 20) % 360;
        let half_turn = 3.141592025756836;
        match self.draw_profile() {
            Profile::P2626 | Profile::P3563 => f64::from(degrees as f32 * half_turn as f32 / 180.),
            Profile::P872 | Profile::P1141Or1243 | Profile::P1616 => {
                f64::from((f64::from(degrees) * half_turn / 180.) as f32)
            }
            Profile::Other => f64::from(degrees) * half_turn / 180.,
        }
    }
    fn pulse(&self, base: f64) -> f64 {
        let elapsed = self.now % 200;
        match self.draw_profile() {
            Profile::P2626 | Profile::P3563 => f64::from(base as f32 + elapsed as f32 * 64. / 200.),
            Profile::P872 | Profile::P1141Or1243 | Profile::P1616 => {
                f64::from((base + f64::from(elapsed) * 64. / 200.) as f32)
            }
            Profile::Other => base + f64::from(elapsed) * 64. / 200.,
        }
    }
    fn center(
        &self,
        position: [f64; 3],
        phase: i32,
        (view, projection): &([f64; 16], [f64; 16]),
        [width, height]: [f64; 2],
    ) -> Option<[f64; 2]> {
        let [x, y] = match self.draw_profile() {
            Profile::P1141Or1243 | Profile::P1616 | Profile::P2626 => {
                // HUD markers clip at the eye, independently of the near and
                // far planes used for the 3D scene.
                let transform = |m: &[f64; 16], [x, y, z, w]: [f64; 4]| -> [f64; 4] {
                    std::array::from_fn(|i| m[i] * x + m[i + 4] * y + m[i + 8] * z + m[i + 12] * w)
                };
                let [x, y, z] = position;
                let eye = transform(view, [x, y, z, 1.]);
                let [x, y, _, w] = transform(projection, eye);
                if !w.is_finite() || (w as f32) < 1e-5 {
                    return None;
                }
                [x / w * width * 0.5, y / w * height * 0.5]
            }
            _ => {
                let q = project_reticle(position, phase, view, projection, width, height);
                if !q.visible {
                    return None;
                }
                [q.position[0], q.position[1]]
            }
        };
        (x.is_finite() && y.is_finite()).then_some([width * 0.5 + x, height * 0.5 - y])
    }

    fn alert(
        &self,
        origin: [f64; 3],
        camera: ([f64; 16], [f64; 16]),
        size: [u32; 2],
    ) -> Option<Sprite> {
        let screen = size.map(f64::from);
        Some(Sprite {
            image: self.images[2]?,
            center: self.center(origin, 2, &camera, screen)?,
            size: self.pulse(192.),
            screen,
            angle: if self.draw_profile() == Profile::Other {
                f64::from((self.now / 20) % 360).to_radians()
            } else {
                self.angle()
            },
        })
    }
    fn sprite(
        &self,
        origin: [f64; 3],
        target: Option<Target>,
        camera: ([f64; 16], [f64; 16]),
        size: [u32; 2],
    ) -> Option<Sprite> {
        let screen = size.map(f64::from);
        let point = |p, index| self.center(p, index, &camera, screen);
        let start = point(origin, 0)?;
        let (index, center, size) = match target {
            None => (0, start, 256.),
            Some(Target {
                position,
                score: Some(score),
            }) => {
                let end = point(position, 1)?;
                // P1616 rounds the square root but still carries the
                // subtraction through division before storing the ratio.
                let (blend, diameter) = match self.draw_profile() {
                    Profile::P872 | Profile::P1141Or1243 | Profile::P1616 => {
                        let t =
                            ((f64::from(score) - f64::from(0.1_f32)) / f64::from(0.9_f32)) as f32;
                        let root = if self.profile == Profile::P1616 {
                            f64::from(t.sqrt())
                        } else {
                            f64::from(t).sqrt()
                        };
                        (f64::from(t), f64::from((128. + 128. * root) as f32))
                    }
                    Profile::P2626 | Profile::P3563 => {
                        let t = (score - 0.1) / 0.9;
                        (f64::from(t), f64::from(128. + 128. * t.sqrt()))
                    }
                    Profile::Other => {
                        let t = f64::from((score - 0.1) / 0.9);
                        (t, 128. + 128. * t.sqrt())
                    }
                };
                (
                    1,
                    std::array::from_fn(|i| end[i] + (start[i] - end[i]) * blend),
                    diameter,
                )
            }
            Some(Target {
                position,
                score: None,
            }) => (2, point(position, 2)?, self.pulse(64.)),
        };
        Some(Sprite {
            // Each texture carries its own phase color. Loading reports missing assets.
            image: self.images[index]?,
            center,
            size,
            screen,
            angle: self.angle(),
        })
    }
}

impl Sprite {
    pub(super) fn append(&self, target: u32, commands: &mut Vec<u32>, bytes: &mut Vec<u8>) {
        let [x, y] = self.center;
        let (sin, cos) = self.angle.sin_cos();
        let r = self.size / 2.;
        let Some(quad) = openkart_native_ui::quads::encode(
            [-r, -r, self.size, self.size],
            [cos, sin, -sin, cos, x, y],
            [0., 0., 1., 1.],
            [1.; 4],
            [0., 0., self.screen[0], self.screen[1]],
        ) else {
            return;
        };
        let mut row = [0; 40];
        row[..5].copy_from_slice(&[12, target, self.image, 1, bytes.len() as u32]);
        commands.extend_from_slice(&row);
        bytes.extend_from_slice(&quad);
    }
}

#[cfg(test)]
mod kart_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORTS: [[u32; 2]; 2] = [[800, 600], [1280, 720]];

    // Geometry and phase selection only. No paired native frames are available.
    fn held_rocket_frames(
        viewport: [u32; 2],
        scale: u32,
        profile: Profile,
        images: [u32; 3],
        times: impl Iterator<Item = u32> + Clone,
        mut check: impl FnMut(&Sprite, usize, [f64; 2]),
    ) -> Result<(), String> {
        use openkart_race_engine::race_camera_binding::race_camera_projection;
        use openkart_rules::race_items::{test_fixtures::*, Item, ItemState};
        use openkart_simulation::race_driver::Driver;

        let rules = test_rules(Item::Rocket);
        let mut cars = [racer(0, 0.), racer(1, 100.)];
        cars[0].held = true;
        let mut game = ItemState::new(2, 0, 42);
        game.cars[0].slot = Some(Item::Rocket);
        let mut items = crate::item_media::ItemMedia::default();
        let mut reticle = Reticle {
            profile,
            images: images.map(Some),
            ..Default::default()
        };
        let [w, h] = viewport.map(f64::from);
        // At 100 units forward the half-width is 13.33. Sample both adjacent
        // floats at the lock boundary, then lose the target at full width.
        let half = 6.665_f32;
        for (step, (side, expected)) in [
            (13.33 * 0.325, Aim::Locked(1)),
            (half.next_down(), Aim::Locked(1)),
            (half, Aim::Tracking(1, 0.5_f32.to_bits())),
            (
                half.next_up(),
                Aim::Tracking(1, 0.5_f32.next_up().to_bits()),
            ),
            (
                13.33_f32.next_down(),
                Aim::Tracking(1, 1_f32.next_down().to_bits()),
            ),
            (13.33, Aim::Seeking),
        ]
        .into_iter()
        .enumerate()
        {
            cars[0].pressed = step == 0;
            let x = f64::from(side);
            cars[1].pos[0] = x;
            cars[1].anchor = Driver::kart_anchor_from_client(
                [x, -100., 0.],
                [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                false,
            );
            game.tick(
                &rules,
                &cars,
                step as u32 * openkart_rules::TICK_MS,
                step as u64,
                0,
                fixed_destination,
            )?;
            items.view = game.presentation();
            assert!(items.view.validate(2, step as u32 + 1, 0));
            assert_eq!(items.view.aims[0], expected);
            items.positions = cars.iter().map(|c| c.pos).collect();
            items.poses = cars.iter().map(|c| c.anchor).collect();
            for focus in 0..2 {
                items.focus = focus;
                let [px, _, pz] = cars[focus].pos;
                let obs = FrameObservation {
                    position: cars[focus].pos,
                    forward: [0., 0., 1.],
                    up: [0., 1., 0.],
                    ..Default::default()
                };
                // Look down +Z from 12 units behind the focused kart. The
                // half-turn around Y reverses screen X. At 90 degrees vertical
                // FOV the focal length is h/2. Search is ahead of the shooter,
                // whereas both red markers sit behind their respective karts.
                let eye = [px, 4.8, pz - 12., 0., 1., 0., 0., 90., 1., 500.];
                let projection = race_camera_projection(&eye, &[w, h])
                    .map_err(msg)?
                    .try_into()
                    .unwrap();
                let mut view = openkart_rules::item_presentation::identity_mat4();
                view[0] = -1.;
                view[10] = -1.;
                view[12..15].copy_from_slice(&[eye[0], -eye[1], eye[2]]);
                let local = [w / 2., h / 2. + h * 1.65 / 14.];
                let victim = [w / 2., h / 2. + h * 0.165];
                let target = [w / 2. - h * x / 220., h / 2. + h * 0.015];
                // Freeze each legal simulation snapshot and sample the independent draw clock.
                for now in times.clone() {
                    let pulse = f64::from(now % 200) * 0.32;
                    let degrees = f64::from((now % 7200) / 20);
                    reticle.update(&items, now);
                    let [alert, own, second] =
                        reticle.project(&obs, (view, projection), viewport, f64::from(scale));
                    assert!(second.is_none());
                    let (sprite, phase, center, size) = if focus == 1 {
                        assert!(own.is_none());
                        if expected != Aim::Locked(1) {
                            assert!(alert.is_none());
                            continue;
                        }
                        (alert.unwrap(), 2, victim, 192. + pulse)
                    } else {
                        assert!(alert.is_none());
                        let (phase, center, size) = match expected {
                            Aim::Seeking => (0, local, 256.),
                            Aim::Locked(_) => (2, target, 64. + pulse),
                            Aim::Tracking(_, bits) => {
                                let t = (f64::from(f32::from_bits(bits)) - 0.1) / 0.9;
                                (
                                    1,
                                    std::array::from_fn(|i| local[i] * t + target[i] * (1. - t)),
                                    128. * (1. + t.sqrt()),
                                )
                            }
                            Aim::Idle => unreachable!(),
                        };
                        (own.unwrap(), phase, center, size)
                    };
                    assert_eq!(sprite.image, images[phase]);
                    assert!((sprite.size - size * f64::from(scale)).abs() < 1e-4);
                    let angle = match profile {
                        Profile::P3563 => degrees as f32 * f32::from_bits(0x40490fd8) / 180.,
                        _ => (degrees * 3.141592025756836 / 180.) as f32,
                    };
                    assert_eq!(sprite.angle, f64::from(angle));
                    for (actual, expected) in sprite.center.into_iter().zip(center) {
                        assert!((actual - expected).abs() < 1e-4, "{actual} vs {expected}");
                    }
                    check(&sprite, phase, center);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn held_rocket_projects_valid_tick_snapshots() -> Result<(), String> {
        for profile in [Profile::P872, Profile::P3563] {
            for logical in VIEWPORTS {
                for scale in [1, 2] {
                    let viewport = logical.map(|n| n * scale);
                    held_rocket_frames(
                        viewport,
                        scale,
                        profile,
                        [11, 12, 13],
                        0..=7200,
                        |_, _, _| {},
                    )?;
                }
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires an isolated desktop GPU process"]
    fn held_rocket_offscreen_centers_and_phase_colors() -> Result<(), String> {
        use openkart_race_engine::race_frame_presentation::FramePass;

        // Solid test textures make the covered samples independent of artwork.
        let colors = [[0, 255, 0, 255], [255, 128, 0, 255], [255, 0, 0, 255]];
        let flags = [1001, 1001, 1006, 1006];
        let mut gpu =
            pollster::block_on(BevyRenderer::offscreen(VIEWPORTS[1], true)).map_err(msg)?;
        let images = colors.map(|rgba| gpu.port_image(1, 1, &flags, &rgba, false).unwrap());
        for viewport @ [width, height] in VIEWPORTS {
            let target = gpu
                .port_image(width, height, &flags, &[], true)
                .map_err(msg)?;
            held_rocket_frames(
                viewport,
                1,
                Profile::P3563,
                images,
                [0, 19, 20, 100, 199, 200, 7199, 7200].into_iter(),
                |sprite, phase, center| {
                    let mut commands = FramePass::Clear
                        .port_row(target, 0, viewport)
                        .unwrap()
                        .to_vec();
                    let mut bytes = vec![0; 256];
                    sprite.append(target, &mut commands, &mut bytes);
                    gpu.port_frame(0., &commands, &[0., 0., 0., 1.], &bytes, target, &[], 4)
                        .unwrap();
                    let (size, pixels) = gpu.read_presented_rgba(target).unwrap();
                    assert_eq!(size, viewport);
                    let (sin, cos) = sprite.angle.sin_cos();
                    for (i, pixel) in pixels.chunks_exact(4).enumerate() {
                        let x = (i % width as usize) as f64 + 0.5 - center[0];
                        let y = (i / width as usize) as f64 + 0.5 - center[1];
                        let distance = (x * cos + y * sin).abs().max((y * cos - x * sin).abs());
                        let edge = distance - sprite.size * 0.5;
                        let covered = pixel[..3] != [0; 3];
                        // Rasterization snaps vertices to a subpixel grid. Test
                        // every sample except the two 1/256 px units at the edge.
                        // Rounding the centroid instead loses half-pixel centers.
                        if edge.abs() > 2. / 256. {
                            assert_eq!(covered, edge < 0., "{viewport:?} phase {phase} at {x},{y}");
                        }
                        if covered {
                            assert_eq!(pixel, colors[phase]);
                        }
                    }
                },
            )?;
            gpu.port_remove(2, target).map_err(msg)?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires both CN data packs and an isolated desktop GPU process"]
    fn pack_reticles_render_each_phase_and_clear_on_spectating() -> Result<(), String> {
        use openkart_race_engine::race_frame_presentation::FramePass;
        use openkart_rules::item_presentation::identity_mat4;

        let mut gpu =
            pollster::block_on(BevyRenderer::offscreen([2560, 1440], true)).map_err(msg)?;
        let obs = FrameObservation {
            position: [0., -1.5, 0.],
            forward: [0., 0., 1.],
            up: [0., 1., 0.],
            ..Default::default()
        };
        let mut items = crate::item_media::ItemMedia::default();
        items.positions = vec![obs.position, [-5., -1.5, 20.], [5., -1.5, 20.]];
        items.poses = vec![identity_mat4(); 3];
        let mut projection = identity_mat4();
        projection[0] = 0.1;
        projection[5] = 0.1;
        projection[10] = 0.01;
        for (key, profile) in [
            ("OPENKART_TEST_P872_DATA", Profile::P872),
            ("OPENKART_TEST_P3563_DATA", Profile::P3563),
            ("OPENKART_TEST_P219_DATA", Profile::Other),
        ] {
            let Some(data) = std::env::var_os(key) else {
                assert!(profile == Profile::Other, "missing {key}");
                continue;
            };
            let mut client =
                Client::open_with_region(std::path::Path::new(&data), crate::Region::Cn)?;
            let mut reticle = Reticle::default();
            reticle.load(&mut gpu, &mut client);
            assert!(reticle.profile == profile && reticle.images.iter().all(Option::is_some));
            for logical in VIEWPORTS {
                for scale in [1, 2] {
                    let size @ [width, height] = logical.map(|n| n * scale);
                    let target = gpu
                        .port_image(width, height, &[1001, 1001, 1006, 1006], &[], true)
                        .map_err(msg)?;
                    use Aim::*;
                    // Distinct left/right targets, then a victim warning and a
                    // switch to an observer while both locks remain in the feed.
                    for (aim, second, victim, spectator, centers) in [
                        (Seeking, Idle, false, false, &[4][..]),
                        (Tracking(1, 0.55f32.to_bits()), Idle, false, false, &[3]),
                        (Locked(1), Idle, false, false, &[2]),
                        (Locked(1), Locked(2), false, false, &[2, 6]),
                        (Idle, Idle, true, false, &[4]),
                        (Locked(1), Locked(2), true, true, &[]),
                    ] {
                        items.spectator = spectator;
                        items.view.aims[0] = aim;
                        items.view.secondary_aims[0] = second;
                        items.view.aims[1] = if victim { Locked(0) } else { Idle };
                        items.view.aiming_rockets =
                            u16::from(aim != Idle) | (u16::from(victim) << 1);
                        reticle.update(&items, 100);
                        let sprites = reticle.project(
                            &obs,
                            (identity_mat4(), projection),
                            size,
                            f64::from(scale),
                        );
                        let mut commands =
                            FramePass::Clear.port_row(target, 0, size).unwrap().to_vec();
                        let mut bytes = vec![0; 256];
                        assert_eq!(sprites.iter().flatten().count(), centers.len());
                        for (s, &eighths) in sprites.iter().flatten().zip(centers) {
                            let x = f64::from(width) * f64::from(eighths) / 8.;
                            assert!((s.center[0] - x).abs() < 1e-4);
                            assert_eq!(s.center[1], f64::from(height) / 2.);
                            let diameter = match aim {
                                Seeking => 256.,
                                Tracking(..) => 128. * (1. + 0.5_f64.sqrt()),
                                Locked(_) => 96.,
                                Idle => 224.,
                            };
                            assert!((s.size - diameter * f64::from(scale)).abs() < 1e-4);
                            s.append(target, &mut commands, &mut bytes);
                        }
                        gpu.port_frame(0., &commands, &[0., 0., 0., 1.], &bytes, target, &[], 4)
                            .map_err(msg)?;
                        let (actual, pixels) = gpu.read_presented_rgba(target).map_err(msg)?;
                        assert_eq!(actual, size);
                        // Check the artwork's dominant colors, not a comparison
                        // against an original-client framebuffer.
                        let mut colors = [[0usize; 3]; 2];
                        for (i, p) in pixels.chunks_exact(4).enumerate() {
                            let [r, g, b] = [p[0], p[1], p[2]];
                            if spectator {
                                assert_eq!([r, g, b], [0; 3]);
                                continue;
                            }
                            let side = (i % width as usize) * 2 / width as usize;
                            colors[side][0] += usize::from(g > r && g > b);
                            colors[side][1] += usize::from(r > g && g > b && g > 32);
                            colors[side][2] += usize::from(r > 128 && g < 32 && b < 32);
                        }
                        let phase = match aim {
                            Seeking => 0,
                            Tracking(..) => 1,
                            _ => 2,
                        };
                        for &x in centers {
                            let side = usize::from(x >= 4);
                            let counts = colors[side];
                            assert!(
                                counts[phase] * 2 > counts.iter().sum::<usize>(),
                                "{key} {size:?} {aim:?} {counts:?}"
                            );
                        }
                    }
                    gpu.port_remove(2, target).map_err(msg)?;
                }
            }
            reticle.dispose(&mut gpu);
        }
        Ok(())
    }

    #[test]
    fn magnet_projects_each_kart_in_its_own_basis() {
        let obs = FrameObservation {
            position: [0.; 3],
            forward: [1., 0., 0.],
            up: [0., 1., 0.],
            ..Default::default()
        };
        let mut items = crate::item_media::ItemMedia::default();
        items.positions = vec![obs.position, [6., 2., 0.]];
        let identity = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        // The target's longitudinal axis projects along Z, perpendicular to local X.
        items.poses = vec![identity; 2];
        let mut projection = identity;
        for i in [0, 5, 10] {
            projection[i] = 0.1;
        }
        let mut r = Reticle {
            profile: Profile::P872,
            images: [Some(11), Some(12), Some(13)],
            ..Default::default()
        };
        let mut worst = [0_f64; 3];
        for (now, locked, degrees) in [(0, 64., 0.), (100, 96., 5.), (199, 127.68, 9.)] {
            // At 40 px/unit horizontally and 30 vertically, both origins
            // move 45 px up. Only the shooter moves 80 px to the right.
            // Score 0.6625 blends 5/8 toward local.
            for (aim, image, x, y, size) in [
                (Aim::Seeking, 11, 480., 255., 256.),
                (
                    Aim::Tracking(1, 0.6625f32.to_bits()),
                    12,
                    540.,
                    232.5,
                    128. + 128. * 0.625_f64.sqrt(),
                ),
                (Aim::Locked(1), 13, 640., 195., locked),
            ] {
                items.view.aims[0] = aim;
                r.update(&items, now);
                let [_, Some(s), _] = r.project(&obs, (identity, projection), [800, 600], 1.)
                else {
                    panic!("missing {aim:?} at {now} ms");
                };
                assert_eq!(s.image, image);
                assert!((s.angle - degrees * 3.141592025756836 / 180.).abs() < 1e-7);
                let error = (s.center[0] - x).hypot(s.center[1] - y);
                assert_eq!(s.size as f32, size as f32);
                let index = (image - 11) as usize;
                worst[index] = worst[index].max(error);
            }
        }
        assert!(
            worst.iter().all(|&e| e <= 1.),
            "center errors in px: {worst:?}"
        );
    }

    #[test]
    fn pitched_and_banked_karts_keep_their_own_anchors_when_locks_swap() {
        use crate::item_media::{kart_pose, ItemMedia};
        use openkart_rules::item_presentation::identity_mat4;

        let car = |position, pitch: f64, roll: f64| {
            let (sp, cp) = pitch.sin_cos();
            let (sr, cr) = roll.sin_cos();
            FrameObservation {
                position,
                forward: [0., sp, cp],
                right: [cr, sr * cp, -sr * sp],
                up: [-sr, cr * cp, -cr * sp],
                ..Default::default()
            }
        };
        let cars = [
            car([-4., 1., 7.], 0.35, -0.45),
            car([5., -1., 9.], -0.4, 0.55),
            car([1., 0.5, 2.], 0.2, 0.25),
        ];
        let mut items = ItemMedia::default();
        items.focus = 2;
        items.positions = cars.iter().map(|c| c.position).collect();
        items.poses = cars
            .iter()
            .map(|c| kart_pose(c.position, c.right, c.forward, c.up))
            .collect();
        items.view.aiming_rockets = 1;
        items.view.aims[0] = Aim::Locked(2);
        let mut projection = identity_mat4();
        projection[0] = 0.125;
        projection[5] = 0.2;
        projection[10] = 0.05;
        projection[11] = 0.0625;
        let camera = (identity_mat4(), projection);

        for profile in [Profile::P872, Profile::P3563] {
            let mut reticle = Reticle {
                profile,
                images: [Some(1), Some(2), Some(3)],
                ..Default::default()
            };
            for viewport in VIEWPORTS {
                let [w, h] = viewport.map(f64::from);
                // Project directly from the input basis, including depth in
                // the perspective divide, without decoding the pose matrix.
                let pixel = |seat: usize, offset: f64| {
                    let c = &cars[seat];
                    let [x, y, z] = std::array::from_fn(|i| {
                        c.position[i] + offset * c.forward[i] + 1.5 * c.up[i]
                    });
                    let depth = 1. + z / 16.;
                    [w * (0.5 + x / (16. * depth)), h * (0.5 - y / (10. * depth))]
                };
                for scale in [1., 2.] {
                    let check = |s: &Sprite, center: [f64; 2], image, diameter| {
                        assert_eq!(s.image, image);
                        assert_eq!(s.size, diameter * scale);
                        for (actual, expected) in s.center.into_iter().zip(center) {
                            assert!(
                                (actual - expected).abs() < 1e-9,
                                "got {:?}, expected {center:?}",
                                s.center
                            );
                        }
                    };
                    items.view.aims[2] = Aim::Seeking;
                    items.view.secondary_aims[2] = Aim::Seeking;
                    reticle.update(&items, 0);
                    let [Some(alert), Some(search), None] =
                        reticle.project(&cars[2], camera, viewport, scale)
                    else {
                        panic!("missing alert or shared search")
                    };
                    check(&alert, pixel(2, -2.), 3, 192.);
                    check(&search, pixel(2, 2.), 1, 256.);
                    for (a, b) in [(0, 1), (1, 0)] {
                        items.view.aims[2] = Aim::Locked(a);
                        items.view.secondary_aims[2] = Aim::Locked(b);
                        reticle.update(&items, 0);
                        let [Some(alert), Some(primary), Some(secondary)] =
                            reticle.project(&cars[2], camera, viewport, scale)
                        else {
                            panic!("missing alert or lock")
                        };
                        check(&alert, pixel(2, -2.), 3, 192.);
                        check(&primary, pixel(a, -2.), 3, 64.);
                        check(&secondary, pixel(b, -2.), 3, 64.);
                    }
                }
            }
        }
    }

    #[test]
    fn reticle_turns_clockwise_in_screen_coordinates() {
        let r = Reticle {
            images: [Some(1), None, None],
            now: 1819,
            ..Default::default()
        };
        let m = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let sprite = r.sprite([0.; 3], None, (m, m), [800, 600]).unwrap();
        assert_eq!(sprite.angle, 3.141592025756836 / 2.);
    }

    #[test]
    fn missing_phase_texture_never_uses_another_color() {
        let identity = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let target = |score| {
            Some(Target {
                position: [0.; 3],
                score,
            })
        };
        for (index, phase) in [None, target(Some(0.55)), target(None)]
            .into_iter()
            .enumerate()
        {
            let mut r = Reticle {
                images: [Some(1), Some(2), Some(3)],
                ..Default::default()
            };
            r.images[index] = None;
            assert!(r
                .sprite([0.; 3], phase, (identity, identity), [800, 600])
                .is_none());
        }
    }

    #[test]
    fn high_dpi_scales_the_sprite_without_moving_its_projection() {
        let mut r = Reticle {
            images: [Some(1), Some(2), Some(3)],
            aiming: true,
            now: 100,
            ..Default::default()
        };
        let m = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let mut obs = FrameObservation::default();
        obs.forward = [0.; 3];
        obs.up = [0.; 3];
        let draw = |r: &Reticle| {
            r.project(&obs, (m, m), [1600, 1200], 2.)[1]
                .as_ref()
                .map(|s| (s.center, s.size))
        };
        assert_eq!(draw(&r), Some(([800., 600.], 512.)));
        r.targets[0] = Some(Target {
            position: [0.5, 0.25, 0.],
            score: None,
        });
        assert_eq!(draw(&r), Some(([1200., 450.], 192.)));
    }

    #[test]
    fn only_held_ordinary_rockets_alert_the_local_victim() {
        use openkart_rules::race_items::ItemView;
        let mut view = ItemView::default();
        view.slots = vec![([7., -1., -1.], [false; 3]); 3];
        view.aims[0] = Aim::Locked(2);
        view.aiming_rockets = 1;
        view.slots[0].0[0] = 5.;
        assert!(rocket_lock(&view, 2));
        assert!(!rocket_lock(&view, 1));
        view.aiming_rockets = 0;
        for item in [5., 7., 32.] {
            view.slots[0].0[0] = item;
            assert!(!rocket_lock(&view, 2));
        }
        view.slots[0].0[0] = 7.;
        view.aims[0] = Aim::Idle;
        assert!(!rocket_lock(&view, 2));
        let r = Reticle {
            profile: Profile::P3563,
            images: [None, None, Some(13)],
            now: 100,
            ..Default::default()
        };
        let m = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let alert = r.alert([0.; 3], (m, m), [800, 600]).unwrap();
        assert_eq!(
            (alert.image, alert.size, alert.center),
            (13, 224., [400., 300.])
        );
        assert_eq!(alert.angle as f32, 0.087266445);
    }

    #[test]
    fn secondary_rocket_warns_only_its_locked_victim() {
        let mut view = openkart_rules::race_items::ItemView::default();
        view.aiming_rockets = 1 << 3;
        view.aims[3] = Aim::Locked(0);
        view.secondary_aims[3] = Aim::Tracking(2, 0.55f32.to_bits());
        assert!(rocket_lock(&view, 0));
        assert!(!rocket_lock(&view, 2));
        view.secondary_aims[3] = Aim::Locked(2);
        assert!(rocket_lock(&view, 0));
        assert!(rocket_lock(&view, 2));
        assert!(!rocket_lock(&view, 1));
        view.aiming_rockets = 0;
        assert!(!rocket_lock(&view, 2));
    }

    #[test]
    fn two_aims_share_search_but_project_separate_targets_and_an_incoming_alert() {
        use openkart_rules::race_items::{Item, Visible};

        let mut items = crate::item_media::ItemMedia::default();
        items.focus = 2;
        items.positions = vec![[-0.5, 0., 0.], [0.5, 0., 0.], [0.; 3]];
        items.poses = vec![[0.; 16]; 3];
        let mut r = Reticle {
            images: [Some(1), Some(2), Some(3)],
            ..Default::default()
        };
        let obs = FrameObservation {
            forward: [0.; 3],
            up: [0.; 3],
            ..Default::default()
        };
        let m = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let draw = |r: &Reticle| {
            r.project(&obs, (m, m), [800, 600], 1.)
                .map(|s| s.map(|s| (s.image, s.center[0].round())))
        };

        items.view.aims[2] = Aim::Seeking;
        items.view.secondary_aims[2] = Aim::Seeking;
        r.update(&items, 0);
        assert_eq!(draw(&r), [None, Some((1, 400.)), None]);

        items.view.aims[0] = Aim::Locked(1);
        items.view.secondary_aims[0] = Aim::Locked(2);
        items.view.aiming_rockets = 1;
        items.view.aims[2] = Aim::Locked(0);
        items.view.secondary_aims[2] = Aim::Tracking(1, 0.55f32.to_bits());
        r.update(&items, 0);
        assert_eq!(
            draw(&r),
            [Some((3, 400.)), Some((3, 200.)), Some((2, 500.))]
        );

        items.view.secondary_aims[2] = Aim::Locked(1);
        r.update(&items, 0);
        assert_eq!(draw(&r)[2], Some((3, 600.)));
        items.view.active.push(Visible {
            cast: 1,
            item: Item::TigerGhost,
            phase: "hit".into(),
            owner: 1,
            target: 1,
            at: 0,
            until: 7000,
            flight: None,
            ground: None,
            from: [0.; 3],
        });
        r.update(&items, 0);
        assert_eq!(draw(&r), [Some((3, 400.)), Some((3, 200.)), None]);
    }

    #[test]
    fn observer_does_not_inherit_either_side_of_a_rocket_lock() {
        use openkart_rules::race_items::Aim;
        let mut media = crate::item_media::ItemMedia::default();
        media.view.aims[0] = Aim::Locked(1);
        media.view.aiming_rockets = 1;
        let mut reticle = Reticle::default();
        for slot in [0, 1, 0] {
            media.focus = slot;
            media.spectator = false;
            reticle.update(&media, 100);
            assert_eq!((reticle.aiming, reticle.threatened), (slot == 0, slot == 1));
            media.spectator = true;
            reticle.update(&media, 101);
            assert!(!reticle.aiming && !reticle.threatened);
        }
    }

    #[test]
    fn aiming_tracks_projected_target_and_rejects_clipped_depth() {
        let mut reticle = Reticle {
            images: [Some(7), Some(8), Some(9)],
            ..Default::default()
        };
        let identity = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let project = |r: &Reticle, p| r.sprite([0.; 3], p, (identity, identity), [800, 600]);
        let aim = project(&reticle, None).unwrap();
        assert_eq!((aim.image, aim.center, aim.size), (7, [400., 300.], 256.));
        let mut target = Target {
            position: [0.5, 0.25, 0.],
            score: Some(0.55),
        };
        let moving = project(&reticle, Some(target)).unwrap();
        assert_eq!(moving.image, 8);
        assert!(
            (moving.center[0] - 500.).abs() < 0.001 && (moving.center[1] - 262.5).abs() < 0.001
        );
        target.score = None;
        reticle.now = 100;
        let locked = project(&reticle, Some(target)).unwrap();
        assert_eq!(
            (locked.image, locked.center, locked.size),
            (9, [600., 225.], 96.)
        );
        target.position = [0., 0., 2.];
        assert!(project(&reticle, Some(target)).is_none());
        let mut commands = vec![];
        let mut bytes = vec![0; 256];
        locked.append(42, &mut commands, &mut bytes);
        assert_eq!(&commands[..5], &[12, 42, 9, 1, 256]);
        assert!(bytes.len() > 256);
    }
}
