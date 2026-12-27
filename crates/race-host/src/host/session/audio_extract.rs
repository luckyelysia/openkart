use super::{NativeSession, RaceEngine, RuntimeError};
use crate::host::AudioFrame;

impl<E: RaceEngine> NativeSession<E> {
    /// Build the audio-driving frame from the latest race observation plus
    /// the audio edges acknowledged by the shared physics planner.
    pub fn audio_frame(&mut self, total_laps: u32, paused: bool, reset: bool) -> AudioFrame {
        // Extraction consumes edges. Even a malformed reply must never be retried.
        let result = self.engine.race_audio_extract(self.session);
        self.audio_from_extract(total_laps, paused, reset, result)
    }

    fn audio_from_extract(
        &mut self,
        total_laps: u32,
        paused: bool,
        reset: bool,
        result: Result<Vec<f64>, RuntimeError>,
    ) -> AudioFrame {
        let mut frame = AudioFrame::from_observation(&self.last, total_laps);
        frame.paused = paused;
        frame.reset = reset;
        let raw = match result {
            Ok(raw) if raw.len() >= 12 => raw,
            Ok(raw) => {
                self.short_audio_frames = self.short_audio_frames.saturating_add(1);
                if self.short_audio_frames == 1 {
                    eprintln!(
                        "Session {}: audio frame has {} words, expected at least 12. Using observation.",
                        self.session, raw.len()
                    );
                }
                return frame;
            }
            Err(error) => {
                self.audio_errors = self.audio_errors.saturating_add(1);
                if self.audio_errors == 1 {
                    eprintln!(
                        "Session {}: audio extraction failed: {error}. Using observation.",
                        self.session
                    );
                }
                return frame;
            }
        };
        frame.speed = raw[0].max(0.0);
        frame.collision = raw[1].max(0.0);
        frame.landing_strength = (raw[10] != 0.).then_some(raw[11]);
        frame.steering_collision = raw[2].max(0.0);
        frame.boost_state = raw[3].max(0.0) as u32;
        frame.dual_boost = raw[4] as u32;
        frame.charger = raw[7] != 0.;
        frame.exceed = raw[8] != 0.;
        frame.transforming = raw[9] == 1.;
        if let Some(&[charge, active, pressed]) = raw.get(12..15) {
            frame.slipstream_charging = charge != 0.;
            frame.draft_active = active != 0.;
            frame.pressed = pressed != 0.;
        }
        frame.drifting = raw[5] != 0.0;
        let triangle = raw[6];
        if triangle >= 0.0 && triangle.is_finite() {
            if let Some(Some(name)) = self.road_sounds.get(triangle as usize) {
                frame.road_sound = Some(name.clone());
            }
        }
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::engine::DeliveryProbe;

    #[test]
    fn fallback_preserves_observation_and_recovers_without_retrying_edges() {
        let engine = DeliveryProbe {
            fail: "race_audio_extract",
            ..Default::default()
        };
        let mut s = NativeSession::new(engine, 1, 1, 3, [4.; 3], 0, 0, false, vec![]);
        s.road_sounds.push(Some("road".into()));
        s.last.speed_kmh = 42.;
        s.last.dashboard.draft_on = true;
        let mut fallback = AudioFrame::from_observation(&s.last, 3);
        fallback.paused = true;
        fallback.reset = true;
        assert_eq!(s.audio_frame(3, true, true), fallback);
        let words = [7., 2., 3., 4., 5., 1., 0., 1., 1., 1., 1., 6., 1., 0., 1.];
        for len in [0, 11, 12, 13, 14, 15] {
            let frame = s.audio_from_extract(3, true, true, Ok(words[..len].to_vec()));
            if len < 12 {
                assert_eq!(frame, fallback);
                continue;
            }
            assert!(frame.paused && frame.reset && frame.drifting);
            assert_eq!((frame.speed, frame.speed_kmh), (7., 42.));
            assert_eq!((frame.collision, frame.landing_strength), (2., Some(6.)));
            assert_eq!(frame.road_sound.as_deref(), Some("road"));
            assert_eq!(frame.slipstream_charging, len == 15);
            assert_eq!(frame.draft_active, len != 15);
            assert_eq!(frame.pressed, len == 15);
        }
        // A later failure must not replay the recovered collision or landing.
        assert_eq!(s.audio_frame(3, true, true), fallback);
        assert_eq!((s.audio_errors, s.short_audio_frames), (2, 2));
        assert_eq!(s.engine.calls, ["race_audio_extract"; 2]);
    }
}
