use super::session::FrameObservation;
use openkart_race_hud::finish::FinishOutcome;
/// One frame of audio-relevant simulation state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioFrame {
    pub speed: f64,
    pub speed_kmh: f64,
    pub listener_position: [f64; 3],
    pub listener_right: [f64; 3],
    pub spectating: bool,
    pub drifting: bool,
    pub draft_active: bool,
    pub slipstream_charging: bool,
    pub transforming: bool,
    pub pressed: bool,
    pub focus: usize,
    /// Active magnetic locks as (owner, cast, target).
    pub magnets: Vec<(usize, u64, usize)>,
    /// Other drivers' sirens, one (gain, pan) per variant.
    pub sirens: [Option<(f32, f32)>; 2],
    pub boost_state: u32,
    /// Seated arm state (6) or observed display mode (1/2 ready, 3 burst).
    pub dual_boost: u32,
    pub charger: bool,
    pub exceed: bool,
    pub time_ms: u32,
    pub race_generation: u32,
    pub finish_outcome: Option<FinishOutcome>,
    pub finish_count_second: Option<u32>,
    pub room_first_crossing: Option<bool>,
    /// None until the result stage opens. Only a team receipt can mark a perfect game.
    pub room_result_perfect: Option<bool>,
    pub wrong_way_since: Option<f64>,
    pub collision: f64,
    pub landing_strength: Option<f64>,
    pub steering_collision: f64,
    pub road_sound: Option<String>,
    pub countdown_step: u32,
    pub phase: u32,
    pub lap: u32,
    pub total_laps: u32,
    pub finished: bool,
    pub retired: bool,
    pub paused: bool,
    pub reset: bool,
}

impl AudioFrame {
    pub(crate) fn retire(&mut self) {
        self.story_result(FinishOutcome::MissedTarget);
    }

    pub(crate) fn story_result(&mut self, outcome: FinishOutcome) {
        self.phase = 4;
        self.retired = outcome == FinishOutcome::MissedTarget;
        self.finished = true;
        self.wrong_way_since = None;
        self.finish_outcome = Some(outcome);
    }

    /// Project the seated driver's audio without consuming local simulation edges.
    pub fn from_room_driver(
        obs: &FrameObservation,
        total_laps: u32,
        driver: Option<&crate::RolloutFrame>,
    ) -> Self {
        let mut frame = Self::from_observation(obs, total_laps);
        frame.boost_state = obs.booster_state;
        frame.exceed = driver.is_some_and(crate::RolloutFrame::instant_acceleration_active);
        if let Some(motion) = driver.and_then(|sample| sample.motion) {
            frame.dual_boost = if motion.dual_ready { 6 } else { 0 };
            frame.charger = motion.charger_active;
        }
        frame
    }

    pub fn from_observation(obs: &FrameObservation, total_laps: u32) -> Self {
        Self {
            speed: obs.speed_kmh.max(0.0),
            speed_kmh: obs.speed_kmh.max(0.0),
            listener_position: obs.position,
            listener_right: obs.right,
            drifting: false,
            draft_active: obs.dashboard.draft_on,
            time_ms: obs.time_ms as u32,
            race_generation: obs.revision.generation,
            finish_outcome: obs.finish_outcome,
            wrong_way_since: obs.wrong_way_since,
            countdown_step: obs.countdown_step,
            phase: obs.phase,
            paused: obs.phase == 5,
            lap: obs.lap,
            total_laps,
            finished: obs.finished,
            ..Self::default()
        }
    }
}

#[cfg(any(feature = "desktop", test))]
impl AudioFrame {
    #[cfg(feature = "desktop")]
    pub(crate) fn from_observed_driver(
        room: &FrameObservation,
        view: openkart_race_hud::presentation::ObserverView,
        driver: Option<&crate::RolloutFrame>,
    ) -> Self {
        let phase = view.phase(room.phase);
        let speed = if view.fixed_camera {
            0.
        } else {
            room.speed_kmh.max(0.0)
        };
        let mut frame = Self {
            speed,
            speed_kmh: speed,
            listener_position: room.position,
            listener_right: room.right,
            spectating: true,
            focus: if view.fixed_camera {
                usize::MAX
            } else {
                view.seat
            },
            time_ms: room.time_ms as u32,
            race_generation: room.revision.generation,
            countdown_step: room.countdown_step,
            phase,
            paused: phase == 5,
            ..Self::default()
        };
        if let Some(driver) = driver.filter(|_| !view.fixed_camera) {
            frame.listener_position = driver.position;
            frame.listener_right = driver.right;
            frame.speed = driver.speed_kmh.max(0.0);
            frame.speed_kmh = frame.speed;
            frame.drifting = driver.drifting;
            frame.slipstream_charging = driver.draft.charging;
            frame.draft_active = driver.draft.hud_active;
            frame.boost_state = driver.booster_state;
            frame.dual_boost = driver.projected_dual_mode();
            frame.exceed = driver.instant_acceleration_active();
        }
        frame
    }

    pub(crate) fn read_sirens(
        &mut self,
        view: &openkart_rules::race_items::ItemView,
        positions: &[[f64; 3]],
    ) {
        use openkart_rules::race_items::Item;
        self.sirens = [None; 2];
        let Some(listener) = positions.get(self.focus) else {
            return;
        };
        if self.spectating || self.finished || self.retired {
            return;
        }
        for row in &view.active {
            let channel = match (row.item, row.phase.as_str()) {
                (Item::Siren, "use") => 0,
                (Item::SirenShield, "use" | "siren") => 1,
                _ => continue,
            };
            if row.owner == self.focus || !(row.at..row.until).contains(&view.now) {
                continue;
            }
            let Some(source) = positions.get(row.owner) else {
                continue;
            };
            // The native listener traverses one shared channel per siren kind.
            let [x, y, z] = std::array::from_fn(|i| source[i] as f32 - listener[i] as f32);
            let d = (x * x + z * z + y * y).sqrt();
            // Same-kind rows retain traversal-order last-write behavior; the
            // original's precedence for overlapping casts is UNKNOWN.
            self.sirens[channel] = (d <= 25.).then(|| {
                let gain = 1. - (1. - 0.2) / (25. - 2.) * (d - 2.).max(0.);
                let [a, b, c] = self.listener_right.map(|v| v as f32);
                let pan = if d < 3. {
                    0.
                } else {
                    (a * x + c * z + b * y) / d
                };
                (gain, pan.clamp(-1., 1.))
            });
        }
    }

    pub(crate) fn read_magnets(
        &mut self,
        view: &openkart_rules::race_items::ItemView,
        focus: usize,
    ) {
        use openkart_rules::race_items::Item;
        self.focus = focus;
        self.magnets.clear();
        for lock in &view.active {
            if matches!(lock.item, Item::Magnet | Item::SuperMagnet)
                && lock.phase == "use"
                && lock.at <= view.now
                && view.now < lock.until
                && lock.owner != lock.target
                && lock.target < view.slots.len()
                && lock.owner < view.slots.len()
                && (focus == lock.owner || focus == lock.target)
            {
                self.magnets.push((lock.owner, lock.cast, lock.target));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_rules::race_items::{Item, ItemView, Visible};

    #[test]
    #[cfg(feature = "desktop")]
    fn observer_audio_follows_the_watched_car_without_personal_finish_feedback() {
        let room = FrameObservation {
            position: [1., 2., 3.],
            speed_kmh: 10.,
            lap: 3,
            phase: 4,
            finished: true,
            finish_outcome: Some(FinishOutcome::BeatTarget),
            wrong_way_since: Some(1.),
            ..Default::default()
        };
        let second = crate::RolloutFrame {
            position: [4., 5., 6.],
            speed_kmh: 99.,
            drifting: true,
            draft: crate::DraftOutput {
                charging: true,
                hud_active: true,
                ..Default::default()
            },
            booster_state: 3,
            ..Default::default()
        };
        use openkart_race_hud::presentation::ObserverView;
        let watch = ObserverView {
            seat: 1,
            ..Default::default()
        };
        let mut frame = AudioFrame::from_observed_driver(&room, watch, Some(&second));
        assert_eq!(frame.phase, 2);
        assert_eq!(frame.focus, 1);
        assert_eq!(frame.listener_position, second.position);
        assert_eq!(frame.speed_kmh, 99.);
        assert!(frame.drifting && frame.draft_active && frame.slipstream_charging);
        assert_eq!(frame.boost_state, 3);
        assert_eq!(frame.wrong_way_since, None);

        use crate::host::audio::{AudioDirector, AudioEvent};
        let mut director = AudioDirector::default();
        frame.finish_count_second = Some(2);
        assert_eq!(
            director.frame(&frame),
            vec![AudioEvent::FinishCount, AudioEvent::DriftStart]
        );
        let first = crate::RolloutFrame {
            position: room.position,
            finish_ms: Some(500.),
            ..Default::default()
        };
        let mut frame =
            AudioFrame::from_observed_driver(&room, ObserverView::default(), Some(&first));
        frame.finish_count_second = Some(2);
        assert_eq!(director.frame(&frame), vec![AudioEvent::DriftStop]);
        let mut watched = AudioFrame::from_observed_driver(&room, watch, Some(&second));
        watched.finish_count_second = Some(2);
        assert_eq!(director.frame(&watched), vec![AudioEvent::DriftStart]);
        let mut fixed = AudioFrame::from_observed_driver(
            &room,
            ObserverView {
                fixed_camera: true,
                ..watch
            },
            Some(&second),
        );
        assert_eq!(fixed.focus, usize::MAX);
        assert_eq!(fixed.speed, 0.);
        assert!(!fixed.drifting && !fixed.draft_active);
        assert_eq!(fixed.boost_state, 0);
        fixed.finish_count_second = Some(2);
        assert_eq!(director.frame(&fixed), vec![AudioEvent::DriftStop]);
        let frame = AudioFrame::from_observed_driver(
            &room,
            ObserverView {
                settled: true,
                ..watch
            },
            Some(&second),
        );
        assert_eq!(frame.phase, 4);
        assert!(director.frame(&frame).is_empty());
    }

    #[test]
    fn siren_proximity_follows_positions_and_excludes_self_and_expired_hits() {
        let mut view = ItemView {
            now: 10,
            active: vec![Visible {
                cast: 42,
                item: Item::Siren,
                phase: "use".into(),
                owner: 1,
                target: 1,
                at: 10,
                until: 3010,
                flight: None,
                ground: None,
                from: [0.; 3],
            }],
            ..Default::default()
        };
        let mut frame = AudioFrame {
            listener_right: [1., 0., 0.],
            ..Default::default()
        };
        let mut positions = [[0.; 3], [2., 0., 0.]];
        frame.read_sirens(&view, &positions);
        assert_eq!(frame.sirens[0], Some((1., 0.)));
        positions[1][0] = 3.;
        frame.read_sirens(&view, &positions);
        let (gain, _) = frame.sirens[0].unwrap();
        assert!((gain - (1. - 0.8 / 23.)).abs() < 1e-6);
        positions[1][0] = 25.;
        frame.read_sirens(&view, &positions);
        let (gain, pan) = frame.sirens[0].unwrap();
        assert!((gain - 0.2).abs() < 1e-6);
        assert_eq!(pan, 1.);
        positions[1][0] = 25.001;
        frame.read_sirens(&view, &positions);
        assert_eq!(frame.sirens, [None; 2]);
        positions[1][0] = 25.;
        positions[1][1] = 0.1;
        frame.read_sirens(&view, &positions);
        assert_eq!(frame.sirens, [None; 2]);
        positions[1] = [-2., 0., 0.];
        frame.read_sirens(&view, &positions);
        assert_eq!(frame.sirens, [Some((1., 0.)), None]);
        view.active[0].item = Item::SirenShield;
        positions[1][0] = -3.;
        for phase in ["use", "siren"] {
            view.active[0].phase = phase.into();
            frame.read_sirens(&view, &positions);
            assert_eq!(frame.sirens[0], None);
            assert_eq!(frame.sirens[1].unwrap().1, -1.);
        }
        for (phase, now, focus, observer) in [
            ("siren", 10, 1, false),
            ("siren", 10, 0, true),
            ("siren", 3010, 0, false),
            ("hit", 10, 0, false),
        ] {
            view.active[0].phase = phase.into();
            view.now = now;
            frame.focus = focus;
            frame.spectating = observer;
            frame.read_sirens(&view, &positions);
            assert_eq!(frame.sirens, [None; 2]);
        }
    }

    fn paired_sirens() -> ItemView {
        let source = |owner, item, phase: &str, until| Visible {
            cast: owner as u64,
            item,
            phase: phase.into(),
            owner,
            target: owner,
            at: 10,
            until,
            flight: None,
            ground: None,
            from: [0.; 3],
        };
        ItemView {
            now: 10,
            active: vec![
                source(1, Item::Siren, "use", 20),
                source(2, Item::SirenShield, "siren", 30),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn siren_channels_sample_adjacent_distances_independently() {
        let view = paired_sirens();
        let mut frame = AudioFrame {
            listener_right: [0.6, 0., 0.8],
            ..Default::default()
        };
        // The first float above 2 still rounds to full gain. At 25 the
        // intermediate f32 operations leave gain just below 0.2.
        for (d, gain, directional) in [
            (2_f32.next_down(), 1., false),
            (2., 1., false),
            (2_f32.next_up(), 1., false),
            (2.5, 0.9826087, false),
            (3_f32.next_down(), 0.9652174, false),
            (3., 0.9652174, true),
            (3_f32.next_up(), 0.96521735, true),
            (25_f32.next_down(), 0.19999999, true),
            (25., 0.19999993, true),
        ] {
            let d = f64::from(d);
            frame.read_sirens(&view, &[[0.; 3], [d, 0., 0.], [0., 0., -d]]);
            for (sample, dot) in frame.sirens.into_iter().zip([0.6, -0.8]) {
                let (volume, pan) = sample.unwrap();
                assert_eq!(volume, gain, "distance {d}");
                let expected = if directional { dot } else { 0. };
                assert!(
                    (pan - expected).abs() <= f32::EPSILON,
                    "distance {d}, pan {pan}"
                );
            }
        }
        let outside = f64::from(25_f32.next_up());
        for (x, z, live) in [
            (outside, 2., [None, Some((1., 0.))]),
            (2., outside, [Some((1., 0.)), None]),
        ] {
            frame.read_sirens(&view, &[[0.; 3], [x, 0., 0.], [0., 0., -z]]);
            assert_eq!(frame.sirens, live);
        }
    }

    #[test]
    fn sirens_follow_listener_and_right_axis_until_each_cast_expires() {
        let mut view = paired_sirens();
        let positions = [[0.; 3], [3., 0., 0.], [0., 4., 0.], [3., 4., 0.]];
        let mut frame = AudioFrame {
            listener_right: [1., 0., 0.],
            ..Default::default()
        };
        let near = 0.9652174;
        let far = 0.93043476;
        frame.read_sirens(&view, &positions);
        assert_eq!(frame.sirens, [Some((near, 1.)), Some((far, 0.))]);
        frame.focus = 3;
        frame.read_sirens(&view, &positions);
        assert_eq!(frame.sirens, [Some((far, 0.)), Some((near, -1.))]);
        frame.listener_right = [0.6, 0.8, 0.];
        frame.read_sirens(&view, &positions);
        assert_eq!(frame.sirens, [Some((far, -0.8)), Some((near, -0.6))]);
        for first in 0..2 {
            view.active[first].until = 20;
            view.active[1 - first].until = 30;
            let mut expected = [Some((far, -0.8)), Some((near, -0.6))];
            for now in [19, 20, 29, 30] {
                view.now = now;
                if now == 20 {
                    expected[first] = None;
                }
                if now == 30 {
                    expected[1 - first] = None;
                }
                frame.read_sirens(&view, &positions);
                assert_eq!(frame.sirens, expected, "first {first}, time {now}");
            }
        }
    }

    #[test]
    fn magnet_tracks_only_live_locks_for_the_listener() {
        let mut view = ItemView {
            now: 10,
            slots: vec![Default::default(); 3],
            active: vec![Visible {
                cast: 42,
                item: Item::Magnet,
                phase: "use".into(),
                owner: 0,
                target: 1,
                at: 10,
                until: 40,
                flight: None,
                ground: None,
                from: [0.; 3],
            }],
            ..Default::default()
        };
        let mut frame = AudioFrame::default();
        frame.read_magnets(&view, 0);
        assert_eq!(frame.magnets, [(0, 42, 1)]);
        view.active[0].item = Item::SuperMagnet;
        let mut shield = view.active[0].clone();
        shield.phase = "shield".into();
        shield.target = shield.owner;
        view.active.push(shield);
        frame.read_magnets(&view, 0);
        assert_eq!(frame.magnets, [(0, 42, 1)]);
        frame.read_magnets(&view, 2);
        assert!(frame.magnets.is_empty());
        frame.read_magnets(&view, 1);
        assert_eq!(frame.magnets, [(0, 42, 1)]);
        view.slots.truncate(1);
        frame.read_magnets(&view, 0);
        assert!(frame.magnets.is_empty());
        view.slots.push(Default::default());
        view.now = 40;
        frame.read_magnets(&view, 0);
        assert!(frame.magnets.is_empty());
        view.now = 20;
        view.active.clear();
        frame.read_magnets(&view, 0);
        assert!(frame.magnets.is_empty());
    }
}
