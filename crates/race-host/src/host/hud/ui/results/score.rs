use super::{row_attr, Column, ScoreGlyph, ScoreRoll, Value};

const MAX_SCORE_STEP_MS: u32 = 50;

#[derive(Clone, Copy)]
struct SpinConfig {
    glyph_count: u8,
    height: f32,
    max_speed: f32,
    brake: f32,
    min_stop_speed: f32,
    min_speed: f32,
    final_speed: f32,
    final_brake: f32,
}

impl SpinConfig {
    fn bind(row: &Value) -> Result<Self, String> {
        let number = |attr| {
            row_attr(row, attr)
                .and_then(|raw| raw.parse::<u16>().ok())
                .filter(|&value| value > 0)
                .map(f32::from)
                .ok_or_else(|| format!("Invalid TpBoard {attr}"))
        };
        let height = row_attr(row, "fontSize")
            .and_then(|raw| raw.split_whitespace().nth(1))
            .and_then(|raw| raw.parse().ok())
            .filter(|height: &f32| height.is_finite() && *height > 0.)
            .ok_or("Invalid TpBoard glyph height")?;
        let glyphs = row_attr(row, "fontStr")
            .filter(|glyphs| glyphs.starts_with("0123456789"))
            .ok_or("Invalid TpBoard glyphs")?;
        let glyph_count =
            u8::try_from(glyphs.chars().count()).map_err(|_| "Too many TpBoard glyphs")?;
        if row_attr(row, "charNum") != Some("3") {
            return Err("Invalid TpBoard column count".into());
        }
        Ok(Self {
            glyph_count,
            height,
            max_speed: number("maxSpinSpeed")?,
            brake: number("breakVal")?,
            min_stop_speed: number("minStopSpeed")?,
            min_speed: number("minSpinSpeed")?,
            final_speed: number("slowestSpinSpeed")?,
            final_brake: number("slowestBreakVal")?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReelMotion {
    Spinning,
    Braking,
    Settling,
    Stopped,
}

#[derive(Clone, Copy)]
struct Reel {
    glyph: ScoreGlyph,
    speed: f32,
    target: u8,
    motion: ReelMotion,
}

impl Reel {
    fn new(config: SpinConfig, current: u8, target: u8) -> Self {
        Self {
            glyph: ScoreGlyph {
                previous: current.checked_sub(1).unwrap_or(config.glyph_count - 1),
                current,
                offset: 0.,
            },
            speed: config.max_speed,
            target,
            motion: ReelMotion::Spinning,
        }
    }

    fn update(&mut self, config: SpinConfig, elapsed_ms: f32) {
        let seconds = elapsed_ms * 0.001;
        match self.motion {
            ReelMotion::Spinning | ReelMotion::Braking => {
                self.glyph.offset -= seconds * self.speed;
                if self.glyph.offset < 0. {
                    self.glyph.previous = self.glyph.current;
                    self.glyph.current = (self.glyph.current + 1) % config.glyph_count;
                    self.glyph.offset += config.height;
                }
                if self.motion == ReelMotion::Braking {
                    self.speed -= (config.brake * 0.001) * elapsed_ms;
                    if self.glyph.current == self.target && self.speed < config.min_stop_speed {
                        self.motion = ReelMotion::Settling;
                    }
                    self.speed = self.speed.max(config.min_speed);
                }
            }
            ReelMotion::Settling => {
                self.speed = (self.speed - config.final_brake).max(config.final_speed);
                self.glyph.offset -= seconds * self.speed;
                if self.glyph.offset <= 0. {
                    self.glyph.offset = 0.;
                    self.speed = 0.;
                    self.motion = ReelMotion::Stopped;
                }
            }
            ReelMotion::Stopped => {}
        }
    }
}

struct ScoreMotion {
    reels: [[Reel; 3]; 4],
    started_at: u32,
    last_frame: u32,
    last_stop: Option<u32>,
    next_stop: usize,
}

impl ScoreMotion {
    fn new(config: SpinConfig, points: [u8; 4], now: u32) -> Self {
        Self {
            reels: points.map(|points| {
                let [hundreds, tens, units] = [points / 100, points / 10 % 10, points % 10];
                [
                    Reel::new(config, hundreds, hundreds),
                    Reel::new(config, tens, tens),
                    Reel::new(config, (units + 5) % 10, units),
                ]
            }),
            started_at: now,
            last_frame: now,
            last_stop: None,
            next_stop: 0,
        }
    }

    fn update(&mut self, config: SpinConfig, now: u32) {
        if now <= self.last_frame {
            return;
        }
        // Only an actual board update can request a stop. The next delay
        // starts at this frame, even if several draws were missed.
        if self.next_stop < 3
            && now - self.started_at > 300
            && self.last_stop.is_none_or(|last| now - last > 1000)
        {
            for reels in &mut self.reels {
                reels[self.next_stop].motion = ReelMotion::Braking;
            }
            self.next_stop += 1;
            self.last_stop = Some(now);
        }

        // Only catch up reel motion: each step can cross one glyph boundary.
        while self.last_frame < now {
            let elapsed = (now - self.last_frame).min(MAX_SCORE_STEP_MS);
            self.last_frame += elapsed;
            for reel in self.reels.iter_mut().flatten() {
                reel.update(config, elapsed as f32);
            }
        }
    }
}

pub(super) struct ScoreBoards {
    pub(super) column: Column,
    pub(super) nodes: [Option<u32>; 4],
    config: SpinConfig,
    motion: Option<ScoreMotion>,
}

impl ScoreBoards {
    pub(super) fn bind(
        column: Column,
        nodes: [Option<u32>; 4],
        row: &Value,
    ) -> Result<Self, String> {
        Ok(Self {
            column,
            nodes,
            config: SpinConfig::bind(row)?,
            motion: None,
        })
    }

    #[cfg(test)]
    pub(super) fn glyph_metrics(&self) -> (u8, f32) {
        (self.config.glyph_count, self.config.height)
    }

    pub(super) fn reset(&mut self) {
        self.motion = None;
    }

    pub(super) fn sample(&mut self, age: Option<f64>, points: [u8; 4]) -> ScoreRoll {
        // The right page begins rolling on its hold stage. During entry the
        // native board still has its three initial zeroes.
        let Some(now) = age.map(|age| age as u32) else {
            self.reset();
            return self.nodes.map(|id| {
                Some((
                    id?,
                    [ScoreGlyph {
                        previous: 9,
                        current: 0,
                        offset: 0.,
                    }; 3],
                ))
            });
        };
        let motion = self.motion.get_or_insert_with(|| {
            // Preserve the first rendered hold update at normal cadence. If
            // rendering missed the transition by a whole slow frame, catch
            // up from the start of the hold.
            let start = if now > MAX_SCORE_STEP_MS { 0 } else { now };
            ScoreMotion::new(self.config, points, start)
        });
        motion.update(self.config, now);
        std::array::from_fn(|i| Some((self.nodes[i]?, motion.reels[i].map(|reel| reel.glyph))))
    }
}

#[cfg(test)]
fn test_spin_config() -> SpinConfig {
    SpinConfig {
        glyph_count: 11,
        height: 40.,
        max_speed: 200.,
        brake: 300.,
        min_stop_speed: 100.,
        min_speed: 80.,
        final_speed: 40.,
        final_brake: 40.,
    }
}

#[test]
fn tp_board_long_update_requests_only_one_stop_at_the_actual_frame_time() {
    let config = test_spin_config();
    let mut motion = ScoreMotion::new(config, [18, 0, 0, 0], 3251);
    motion.update(config, 5554);
    assert_eq!(motion.next_stop, 1);
    assert_eq!(motion.last_stop, Some(5554));
    motion.update(config, 6554);
    assert_eq!(motion.next_stop, 1);
    motion.update(config, 6555);
    assert_eq!(motion.next_stop, 2);
}

#[test]
fn tp_board_uses_ordered_stop_requests_and_reaches_the_receipt_score() {
    let config = test_spin_config();
    let mut motion = ScoreMotion::new(config, [18, 0, 7, 4], 3251);
    let digits = |motion: &ScoreMotion| motion.reels.map(|reels| reels.map(|r| r.glyph.current));
    assert_eq!(
        digits(&motion),
        [[0, 1, 3], [0, 0, 5], [0, 0, 2], [0, 0, 9]]
    );
    let mut hyphen = Reel::new(config, 9, 0);
    hyphen.update(config, 10.);
    assert_eq!(
        (
            hyphen.glyph.previous,
            hyphen.glyph.current,
            hyphen.glyph.offset
        ),
        (9, 10, 38.)
    );
    for t in 1..=2303 {
        motion.update(config, 3251 + t);
        let requested = match t {
            300 => 0,
            301 | 1301 => 1,
            1302 | 2302 => 2,
            2303 => 3,
            _ => continue,
        };
        assert_eq!(motion.next_stop, requested, "at +{t} ms");
    }
    for t in (2313..=7000).step_by(10) {
        motion.update(config, 3251 + t);
    }
    assert_eq!(
        digits(&motion),
        [[0, 1, 8], [0, 0, 0], [0, 0, 7], [0, 0, 4]]
    );
    for reel in motion.reels.iter().flatten() {
        assert_eq!(reel.motion, ReelMotion::Stopped);
        assert_eq!(reel.glyph.offset, 0.);
    }
}

#[test]
fn tp_board_catches_up_after_a_late_first_draw_and_long_frames() {
    let mut boards = ScoreBoards {
        column: Column { id: 1, width: 674. },
        nodes: [Some(2), Some(3), None, None],
        config: test_spin_config(),
        motion: None,
    };
    let mut roll = boards.sample(Some(1049.), [6, 18, 0, 0]);
    assert_eq!(boards.motion.as_ref().unwrap().started_at, 0);
    assert_eq!(boards.motion.as_ref().unwrap().last_stop, Some(1049));
    let digits = |roll: ScoreRoll| {
        roll.into_iter()
            .flatten()
            .map(|(_, glyphs)| glyphs.map(|g| (g.current, g.offset)))
            .collect::<Vec<_>>()
    };
    assert_ne!(digits(roll), [[(0, 0.); 3]; 2]);
    for age in [4750., 6020., 7650., 9100., 9650.] {
        roll = boards.sample(Some(age - 3251.), [6, 18, 0, 0]);
        for (_, glyphs) in roll.into_iter().flatten() {
            assert!(glyphs
                .iter()
                .all(|glyph| (0. ..=40.).contains(&glyph.offset)));
        }
    }
    assert_eq!(
        digits(roll),
        [[(0, 0.), (0, 0.), (6, 0.)], [(0, 0.), (1, 0.), (8, 0.)]]
    );
}

#[test]
fn tp_board_resets_and_restarts_after_repeated_frame_times() {
    let ids = [41, 7, 12, 4];
    let mut boards = ScoreBoards {
        column: Column { id: 1, width: 674. },
        nodes: ids.map(Some),
        config: test_spin_config(),
        motion: None,
    };
    let points = [103, 18, 7, 4];
    let zero = ScoreGlyph {
        previous: 9,
        current: 0,
        offset: 0.,
    };
    let idle = ids.map(|id| Some((id, [zero; 3])));
    assert_eq!(boards.sample(None, points), idle);
    assert!(boards.motion.is_none());

    let first = boards.sample(Some(16.), points);
    assert_eq!(
        first.map(|entry| {
            let (id, glyphs) = entry.unwrap();
            (id, glyphs.map(|g| g.current))
        }),
        [
            (41, [1, 0, 8]),
            (7, [0, 1, 3]),
            (12, [0, 0, 2]),
            (4, [0, 0, 9]),
        ]
    );
    assert_eq!(boards.sample(Some(16.), points), first);
    boards.sample(Some(316.), points);
    assert_eq!(boards.motion.as_ref().unwrap().next_stop, 0);
    let rolling = boards.sample(Some(317.), points);
    assert_ne!(rolling, first);
    assert_eq!(boards.sample(Some(317.), points), rolling);
    assert_eq!(boards.motion.as_ref().unwrap().next_stop, 1);

    assert_eq!(boards.sample(None, points), idle);
    assert!(boards.motion.is_none());
    assert_eq!(boards.sample(Some(16.), points), first);
    assert_eq!(boards.motion.as_ref().unwrap().next_stop, 0);
}
