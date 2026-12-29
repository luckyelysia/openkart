//! The two GoItemCloud2 triangles span a vertical curtain. Test the swept
//! segment, not distance to the emitter or the car at the end of a frame.
use super::*;

pub(super) const SCREEN_MS: u32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Goggles {
    pub trans: f32,
    pub cloud_time: f32,
}

impl Default for Goggles {
    fn default() -> Self {
        Self {
            trans: 0.5,
            cloud_time: 0.7,
        }
    }
}

impl Item {
    pub(super) fn screen_override(self, mode: ItemMode, gear: Accessories) -> Option<u32> {
        let goggles = gear.goggles?;
        let scale = if mode == ItemMode::CrossoverIndi {
            goggles.cloud_time
        } else {
            0.7
        };
        (self == Self::Cloud2).then_some((SCREEN_MS as f32 * scale) as u32)
    }

    pub fn cloud_profile(self) -> Option<usize> {
        match self {
            Self::Cloud2 => Some(0),
            Self::DarkCloud2 => Some(1),
            Self::RainbowCloud2 => Some(2),
            _ => None,
        }
    }
}

impl ItemView {
    /// Active curtain profiles in cue order, with start and remaining time in ms.
    pub fn cloud_screens(
        &self,
        slot: usize,
    ) -> impl DoubleEndedIterator<Item = (usize, u32, u32)> + '_ {
        self.cues.iter().filter_map(move |cue| {
            if cue.target != slot || cue.phase != "cloudScreen" {
                return None;
            }
            let elapsed = self.now.checked_sub(cue.time)?;
            let duration = cue.cloud_ms.unwrap_or(SCREEN_MS);
            if elapsed >= duration {
                return None;
            }
            Some((cue.item?.cloud_profile()?, cue.time, duration - elapsed))
        })
    }

    pub fn cloud_screen(&self, slot: usize) -> Option<(usize, u32)> {
        self.cloud_screens(slot)
            .next_back()
            .map(|(i, at, _)| (i, at))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cloud {
    right: [f64; 2],
    previous: SeatRows<Option<Point>>,
}

impl Cloud {
    /// A single-driver challenge places the curtain along the horizontal
    /// route tangent, independent of the driver's current steering.
    pub fn challenge(frame: [f64; 9], ahead: f32) -> Result<(Self, Point), &'static str> {
        let cloud = Self::new(frame, 1)?;
        let [a, b] = cloud.right;
        let center = [
            f64::from(frame[0] as f32 - b as f32 * ahead),
            frame[1],
            f64::from(frame[2] as f32 + a as f32 * ahead),
        ];
        Ok((cloud, center))
    }

    pub(super) fn new(frame: [f64; 9], count: usize) -> Result<Self, &'static str> {
        let [x, z] = [frame[5] as f32, -frame[3] as f32];
        let len = (x * x + z * z).sqrt();
        if len == 0. || !len.is_finite() {
            return Err("Cloud has no horizontal route direction");
        }
        Ok(Self {
            right: [f64::from(x / len), f64::from(z / len)],
            previous: SeatRows::from_fn(count, |_| None),
        })
    }
    pub(super) fn observe(&mut self, field: &[Racer]) {
        for (prev, car) in self.previous.iter_mut().zip(field) {
            *prev = car.active.then_some(car.pos);
        }
    }
    pub(super) fn pose(&self, [x, y, z]: Point) -> [f64; 16] {
        let [a, b] = self.right;
        [a, -b, 0., 0., b, a, 0., 0., 0., 0., 1., 0., x, -z, y, 1.]
    }
    pub(super) fn crosses(&mut self, slot: usize, car: &Racer, center: Point) -> bool {
        let before = std::mem::replace(&mut self.previous[slot], car.active.then_some(car.pos));
        // Scenario AI cars neither remove the old curtain nor receive a screen.
        car.active
            && car.parameters.capacity != 0
            && before.is_some_and(|p| self.intersects(p, car.pos, center))
    }
    fn intersects(&self, p: Point, q: Point, center: Point) -> bool {
        use openkart_simulation::track::segment_hits_triangle;
        let [a, b] = self.right.map(|v| v as f32);
        let [x, y, z] = center.map(|v| v as f32);
        let corner = |side: f32| [x + side * a, y - 1., z + side * b].map(f64::from);
        let top = |[x, y, z]: Point| [x, f64::from(y as f32 + 5.), z];
        let (right, left) = (corner(20.), corner(-20.));
        let [p, q] = [p, q].map(|point| point.map(|v| f64::from(v as f32)));
        segment_hits_triangle(p, q, [right, left, top(right)])
            || segment_hits_triangle(p, q, [top(left), top(right), left])
    }
}

#[test]
fn segment_must_cut_the_curtain() {
    let c = Cloud {
        right: [1., 0.],
        previous: Default::default(),
    };
    let cross = |x, y| c.intersects([x, y, -6.], [x, y, 3.], [0.; 3]);
    assert!(cross(19.99, 0.) && cross(0., 4.));
    assert!(!cross(20.01, 0.) && !cross(0., 4.1) && !cross(0., -1.01));
    assert!(!c.intersects([0., 1., 0.], [4., 1., 0.], [0.; 3]));
}

#[test]
fn cloud_contacts_include_closed_edges_and_reject_parallel_motion() {
    let curtain = Cloud {
        right: [1., 0.],
        previous: Default::default(),
    };
    for x in [-20., 20.] {
        assert!(curtain.intersects([x, 0., -1.], [x, 0., 1.], [0.; 3]));
    }
    assert!(curtain.intersects([0., 0., 0.], [0., 0., 1.], [0.; 3]));
    assert!(!curtain.intersects([0., 0., -1e-8], [0., 0., 1e-8], [0.; 3]));
}

#[test]
fn each_cloud_uses_the_course_frame_and_expires_on_the_authored_clock() -> Result<(), String> {
    use super::test_fixtures::*;
    use Item::*;
    for item in [
        Cloud,
        DarkCloud,
        RainbowCloud,
        Cloud2,
        DarkCloud2,
        RainbowCloud2,
    ] {
        let life = if item.cloud_profile().is_some() {
            10000
        } else {
            30000
        };
        let mut bank = test_rules(item);
        let def = bank.defs.get_mut(item.name()).unwrap();
        def.use_ms = 666;
        def.duration.extend([("set", life), ("disappear", 666)]);
        let mut state = ItemState::new(3, 0, 1);
        state.cars[1].slot = Some(item);
        let mut cars = field();
        cars[1].pressed = true;
        for now in [0, 672, 688, 666 + life, 1332 + life] {
            cars[0].pos = [if now < 688 { 4. } else { 6. }, 1., 25.];
            state.tick_story(&bank, &cars, now, steps(now), 0, |owner, d| {
                assert_eq!((owner, d), (1, 0.));
                Ok([5., 1., 5., 1., 0.3, 0., 0., 1., 0.])
            })?;
            cars[1].pressed = false;
            if now == 672 {
                assert_eq!(
                    (state.casts[0].impact, state.casts[0].end),
                    (666, 666 + life)
                );
                assert_eq!(state.casts[0].from, [5., 1., 5.]);
            } else if now == 688 {
                if let Some(profile) = item.cloud_profile() {
                    assert_eq!(state.presentation().cloud_screen(0), Some((profile, 688)));
                    assert_eq!(state.casts[0].phase, "set");
                } else {
                    assert_eq!(state.presentation().cloud_screen(0), None);
                    assert_eq!(
                        (state.casts[0].phase, state.casts[0].end),
                        ("disappear", 1354)
                    );
                }
            } else if now == 666 + life {
                if item.cloud_profile().is_some() {
                    assert_eq!(state.casts[0].phase, "disappear");
                } else {
                    assert!(state.casts.is_empty());
                }
            }
        }
        assert!(state.casts.is_empty());
    }
    Ok(())
}

#[test]
fn crossing_on_the_first_set_update_excludes_scenario_bots() -> Result<(), String> {
    use super::test_fixtures::*;
    for item in [Item::Cloud, Item::DarkCloud, Item::Cloud2, Item::DarkCloud2] {
        let mut bank = test_rules(item);
        let d = bank.defs.get_mut(item.name()).unwrap();
        d.duration.insert("disappear", 666);
        for bot in [false, true] {
            let mut state = ItemState::new(3, 0, 42);
            state.cars[1].slot = Some(item);
            let mut cars = field();
            if bot {
                cars[2].parameters = ItemParameters::STORY_NPC;
            }
            for now in [0, 1488, 1504] {
                cars[1].pressed = now == 0;
                if now == 1504 {
                    cars[2].pos[2] = -1.;
                    if !bot {
                        // Two eligible drivers cross in the same update.
                        cars[0].pos[2] = -1.;
                    }
                }
                state.tick(&bank, &cars, now, steps(now), 0, fixed_destination)?;
            }
            assert_eq!(
                state.casts[0].phase == "disappear",
                item.cloud_profile().is_none() && !bot
            );
            for slot in [0, 2] {
                assert_eq!(
                    state.presentation().cloud_screen(slot),
                    item.cloud_profile().filter(|_| !bot).map(|p| (p, 1504))
                );
            }
        }
    }
    Ok(())
}

#[test]
fn curtain_reentry_is_scoped_to_each_crossing_driver() -> Result<(), String> {
    use super::test_fixtures::*;
    use Item::*;
    for item in [
        Cloud,
        DarkCloud,
        RainbowCloud,
        Cloud2,
        DarkCloud2,
        RainbowCloud2,
    ] {
        let mut bank = test_rules(item);
        let def = bank.defs.get_mut(item.name()).unwrap();
        def.use_ms = 666;
        def.duration.insert("disappear", 666);
        for target in 0..3 {
            let mut cars = field();
            for (car, team) in cars.iter_mut().zip([1, 1, 2]) {
                car.team = Some(team);
                car.pos = [20.01, 0., 1.];
            }
            let mut game = ItemState::new(3, 0, 42);
            game.cars[0].slot = Some(item);
            // Cross just outside, move parallel onto the edge, then cross back.
            for (now, x, z) in [
                (0, 20.01, 1.),
                (666, 20.01, -1.),
                (680, 20., -1.),
                (700, 20., 1.),
                (800, 20., -1.),
                (2700, 20., 1.),
                (2701, 20., -1.),
            ] {
                cars[0].pressed = now == 0;
                cars[target].pos = [x, 0., z];
                game.tick_story(&bank, &cars, now, steps(now), 0, |_, _| {
                    Ok([0., 0., 0., 0., 0., 1., 0., 1., 0.])
                })?;
                let view = game.presentation();
                for slot in 0..3 {
                    let expected = item.cloud_profile().and_then(|profile| match now {
                        700 | 800 if slot == target => Some((profile, 700)),
                        2701 if slot == target => Some((profile, 2701)),
                        _ => None,
                    });
                    assert_eq!(
                        view.cloud_screen(slot),
                        expected,
                        "{item:?} at {now} for {slot}"
                    );
                }
                if item.cloud_profile().is_none() && now >= 666 {
                    let phase = match now {
                        666 | 680 => Some("set"),
                        700 | 800 => Some("disappear"),
                        _ => None,
                    };
                    assert_eq!(
                        game.casts.first().map(|c| c.phase),
                        phase,
                        "{item:?} at {now}"
                    );
                }
            }
        }
    }
    Ok(())
}
