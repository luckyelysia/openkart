//! Versioned compact features and progress reward, separate from raw simulation.
use openkart_rl::{Status, DISTANCES};

pub const FEATURES: usize = 40;
pub const TAIL: usize = 6;

/// Raw v1 Observation::row offsets, shared by projection and reward tracking.
pub(super) mod column {
    pub const VELOCITY: usize = 3;
    pub const AXES: [usize; 3] = [6, 9, 12];
    pub const SPEED_KMH: usize = 15;
    pub const LAP: usize = 16;
    pub const SECTION: usize = 17;
    pub const DISTANCE: usize = 18;
    pub const SLOTS: usize = 19;
    pub const GAUGE: usize = 22;
    pub const BOOSTER_STATE: usize = 23;
    pub const FLAGS: std::ops::Range<usize> = 24..28;
    pub const CRASHES: usize = 28;
    pub const ELAPSED_MS: usize = 30;
    pub const RESET_KART: usize = 31;
    pub const AHEAD: usize = 32;
}

pub fn project(f: &mut [f32], o: &[f32], s: Status) {
    let v = &o[column::VELOCITY..][..3];
    f[0] = o[column::SPEED_KMH] / 300.;
    for (j, k) in column::AXES.into_iter().enumerate() {
        f[1 + j] = (v[0] * o[k] + v[1] * o[k + 1] + v[2] * o[k + 2]) / 80.;
    }
    f[4..8].copy_from_slice(&o[column::FLAGS]);
    f[8] = o[column::DISTANCE] / 3500.;
    f[9] = o[column::SECTION] / 61.;
    f[10] = o[column::RESET_KART];
    f[11] = o[column::GAUGE];
    let slots = &o[column::SLOTS..][..2];
    f[12] = 0.5 * slots.iter().filter(|x| **x >= 0.).count() as f32;
    f[13] = slots[0] / 10.;
    f[14] = slots[1] / 10.;
    f[15] = (s.collisions > 0).into();
    f[16] = 0.;
    f[17] = (o[column::BOOSTER_STATE] > 0.).into();
    f[18] = o[column::BOOSTER_STATE] / 10.;
    f[19] = o[column::ELAPSED_MS] / 100000.;
    f[20] = (s.drift_starts > 0).into();
    f[21] = 0.;
    f[22] = o[column::CRASHES] / 10.;
    f[23] = o[column::LAP];
    for (j, d) in DISTANCES.into_iter().enumerate() {
        let point = &o[column::AHEAD + j * 4..][..4];
        for k in 0..3 {
            f[24 + j * 4 + k] = point[k] / d as f32;
        }
        f[27 + j * 4] = point[3];
    }
}

pub fn transition(o: &[f32], s: Status, prev: f32, repeat: u32, preroll: u32) -> [f32; TAIL] {
    let bound = 3. * s.advanced as f32;
    let reward = (o[column::DISTANCE] - prev).clamp(-bound, bound) - 0.4 * s.collisions as f32
        + if s.terminated { 10. } else { 0. };
    [
        reward,
        if s.terminated {
            1.
        } else if s.truncated {
            2.
        } else {
            0.
        },
        if s.terminated {
            1.
        } else if s.truncated {
            5.
        } else {
            0.
        },
        o[column::DISTANCE],
        s.ticks.saturating_sub(preroll).div_ceil(repeat) as f32,
        s.finish_ms.unwrap_or_default() as _,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn early_finish_and_timeout_use_actual_ticks() {
        let mut o = [0.; 48];
        o[18] = 15.;
        let mut s = Status {
            ticks: 196,
            advanced: 1,
            terminated: true,
            collisions: 1,
            finish_ms: Some(136.),
            ..Default::default()
        };
        assert_eq!(transition(&o, s, 2., 8, 187), [12.6, 1., 1., 15., 2., 136.]);
        s.terminated = false;
        s.truncated = true;
        s.finish_ms = None;
        assert_eq!(transition(&o, s, 20., 8, 187), [-3.4, 2., 5., 15., 2., 0.]);
    }

    #[test]
    fn layout_overwrites_every_column() {
        // Use raw column numbers as sentinels independent of the projection.
        let mut o: [f32; 48] = std::array::from_fn(|i| i as f32);
        o[19] = -1.;
        o[36] = 2.5;
        o[39] = 1.;
        let mut features = [f32::NAN; FEATURES];
        project(&mut features, &o, Status::default());
        assert!(features.iter().all(|f| f.is_finite()));
        assert_eq!(
            &features[..4],
            &[15. / 300., 86. / 80., 122. / 80., 158. / 80.]
        );
        assert_eq!(&features[4..8], &[24., 25., 26., 27.]);
        assert_eq!(&features[8..12], &[18. / 3500., 17. / 61., 31., 22.]);
        assert_eq!(&features[12..16], &[0.5, -0.1, 2., 0.]);
        assert_eq!(&features[16..20], &[0., 1., 2.3, 30. / 100000.]);
        assert_eq!(&features[20..24], &[0., 0., 2.8, 16.]);
        assert_eq!(&features[28..32], &[0.1, 37. / 25., 38. / 25., 1.]);
    }
}
