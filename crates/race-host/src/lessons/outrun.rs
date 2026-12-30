//! One local school opponent. The caller owns the grid and its race clock.
use crate::{
    assets::{document, rows, table_attr as attr, token, Client},
    host::ghost::{GhostPlayback, GhostSample, GhostSampler},
    lessons::Verdict,
    Region, RolloutFrame, SpeedGrade,
};
use openkart_rules::lesson::course::{CourseDecision, CourseFrame};
use serde_json::Value;
use std::path::Path;

pub(super) mod p2626;

const ROOT: &str = "etc_/riderSchool/outRun";
pub(crate) const STEPS: [u8; 9] = [21, 23, 29, 32, 34, 36, 38, 40, 42];

#[derive(Debug)]
pub struct OutRun {
    playback: GhostPlayback,
    p2626: bool,
    pub limit_ms: u32,
    pub laps: u32,
}

fn level(doc: &Value, track: &str) -> Result<(String, u32), String> {
    if doc["name"] != "OutRun" || attr(doc, "track") != Some(track) {
        return Err(format!("OutRun XML track mismatch: expected {track}"));
    }
    if attr(doc, "gameSpeed") != Some("7") {
        return Err("OutRun XML requires gameSpeed 7".into());
    }
    let mut levels = rows(doc, "LevelContent").filter(|row| attr(row, "level") == Some("7"));
    let row = levels.next().ok_or("Missing OutRun level 7")?;
    if levels.next().is_some() {
        return Err("Duplicate OutRun level 7".into());
    }
    let name = token(attr(row, "ksv").ok_or("Missing OutRun ksv")?)
        .map_err(|_| "Invalid OutRun ksv name")?;
    let limit = attr(row, "timeLimit")
        .unwrap_or("0")
        .parse::<u32>()
        .map_err(|_| "Invalid OutRun timeLimit")?;
    Ok((format!("{ROOT}/{name}.ksv"), limit))
}

impl OutRun {
    /// Resolve the school rule and both opponent files in a single client.
    pub fn load(data: &Path, step: u8, speed: SpeedGrade) -> Result<Self, String> {
        let mut client = Client::open_with_region(data, Region::Auto)?;
        Self::from_client(&mut client, step, speed)
    }

    pub(crate) fn from_client(
        client: &mut Client<'_>,
        step: u8,
        speed: SpeedGrade,
    ) -> Result<Self, String> {
        let rules = document(client, "etc_/riderSchool/riderSchool@cn.xml")?;
        let key = step.to_string();
        let mut matches = rows(&rules, "item").filter(|r| attr(r, "step") == Some(&key));
        let row = matches.next().ok_or("Missing school step")?;
        if matches.next().is_some() {
            return Err("Duplicate school step".into());
        }
        Self::from_rule(client, row, speed)
    }

    pub(crate) fn from_rule(
        client: &mut Client<'_>,
        row: &Value,
        speed: SpeedGrade,
    ) -> Result<Self, String> {
        let step = attr(row, "step").and_then(|v| v.parse::<u8>().ok());
        if client.is_p2626() {
            return p2626::load(client, row, step.ok_or("Invalid school step")?, speed);
        }
        if !client.is_p3563() || attr(row, "id") != Some("21") {
            return Err("Expected P3563 school runner 21".into());
        }
        let step = step
            .filter(|s| STEPS.contains(s))
            .ok_or("Unknown OutRun step")?;
        if speed != SpeedGrade::Standard {
            return Err("OutRun requires standard speed 7".into());
        }
        let track = attr(row, "track").ok_or("Missing school track")?;
        let path = format!("{ROOT}/outRun{step}@zz.xml");
        let doc = document(client, &path)?;
        let (ksv, limit) = level(&doc, track).map_err(|e| format!("{path}: {e}"))?;
        let file = client
            .find_exact(&ksv)?
            .ok_or_else(|| format!("Missing {ksv}"))?;
        let mut playback =
            GhostPlayback::from_ksv_bytes(&file.bytes).map_err(|e| format!("{ksv}: {e}"))?;
        let limit_ms = deadline(&playback, track, limit).map_err(|e| format!("{ksv}: {e}"))?;
        // Like scenario replays these include stamps after the finish.
        // Anchor GO at the end of the countdown, not at last stamp - best.
        playback.story_offset(0);
        let id = |key| {
            attr(&doc, key)
                .and_then(|v| v.parse::<u16>().ok())
                .ok_or_else(|| format!("{path}: invalid {key}"))
        };
        playback.apply_story_opponent_preset(
            Some(id("kartId")?),
            Some(id("characterId")?),
            Some(id("colorId")?),
            Some(id("dyeId")?),
            0,
            None,
        );
        let laps = crate::discovery::load_track_laps(client)
            .get(&track.to_ascii_lowercase())
            .copied()
            .filter(|n| (1..=8).contains(n))
            .ok_or_else(|| format!("Missing or invalid lap count for {track}"))?;
        Ok(Self {
            playback,
            p2626: false,
            limit_ms,
            laps,
        })
    }

    pub fn playback(&self) -> &GhostPlayback {
        &self.playback
    }

    pub fn into_playback(self) -> GhostPlayback {
        self.playback
    }

    pub fn start(&self) -> Result<Attempt, String> {
        Ok(Attempt {
            sampler: self.playback.sampler()?,
            laps: self.laps,
            defer_retirement: self.p2626,
            pending_retirement: false,
            limit_ms: self.limit_ms,
            verdict: None,
        })
    }
}

fn deadline(playback: &GhostPlayback, track: &str, limit: u32) -> Result<u32, String> {
    if playback.track() != track {
        return Err(format!(
            "OutRun KSV track {} does not match {track}",
            playback.track()
        ));
    }
    if playback.speed() != Some(7) {
        return Err(format!(
            "OutRun KSV speed {:?} does not match level 7",
            playback.speed()
        ));
    }
    if playback.info()["headerVersion"] != 11 || playback.drivers().len() != 1 {
        return Err("Expected one OutRun driver in a v11 KSV".into());
    }
    if limit != 0 {
        return Ok(limit);
    }
    u32::try_from(playback.best_time_ms())
        .ok()
        .filter(|ms| *ms > 0)
        .ok_or_else(|| "Missing positive OutRun bestTimeMs".into())
}

pub struct Attempt {
    sampler: GhostSampler,
    laps: u32,
    defer_retirement: bool,
    pending_retirement: bool,
    limit_ms: u32,
    verdict: Option<Verdict>,
}

impl Attempt {
    pub fn verdict(&self) -> Option<Verdict> {
        self.verdict
    }

    pub fn retry(&mut self) -> Result<(), String> {
        self.sampler.reset()?;
        self.pending_retirement = false;
        self.verdict = None;
        Ok(())
    }

    /// Only a committed crossing supplies a finish. A replay stamp or a
    /// countdown tick must never be used as the driver's finish time.
    pub fn advance(&mut self, driver: &RolloutFrame, retired: bool) -> Result<GhostSample, String> {
        if self.verdict.is_some() {
            return Err("OutRun finished".into());
        }
        // Both schools read the route and the current stage tick. An
        // interpolated race finish cannot rescue a late crossing.
        let elapsed = driver.elapsed_ms;
        let crossed = driver.phase >= 2 && driver.lap > self.laps;
        // P2626 defers caller withdrawal. P3563 defers only the special
        // surface, and only if no result was committed on that step.
        let withdrawal_failed = self.pending_retirement || (!self.defer_retirement && retired);
        let ghost = self.sampler.sample(elapsed)?;
        let frame = CourseFrame {
            now_ms: elapsed as u32,
            limit_ms: self.limit_ms.into(),
            left_course: driver.left_course
                && (self.defer_retirement || driver.retire_contact.is_none()),
            checkpoint_failed: withdrawal_failed || (driver.phase >= 3 && !crossed),
            checkpoint_complete: crossed,
            ..Default::default()
        };
        if let CourseDecision::Finish { passed, elapsed_ms } =
            frame.decide(None, Default::default())?
        {
            self.verdict = Some(Verdict { passed, elapsed_ms });
        } else {
            self.pending_retirement = if self.defer_retirement {
                retired
            } else {
                driver.retire_contact == Some(true) && !crossed
            };
        }
        Ok(ghost)
    }
}

#[cfg(test)]
#[path = "outrun/tests.rs"]
mod tests;
