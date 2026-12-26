use super::{attr, document, rows, Client, GhostPlayback, OutRun, SpeedGrade};
use serde_json::Value;

// The stage leaves the driver's speed at its default. Level 1 selects the
// recording, independently of the speed used to prepare the local kart.
pub(in crate::lessons) const SPEED: SpeedGrade = SpeedGrade::S1;

pub(in crate::lessons) struct Challenge {
    pub track: &'static str,
    recording: &'static str,
    pub limit_ms: u32,
    pub laps: u32,
}

// The school index only carries a step. List the pinned pack's metadata
// without opening any opponent files until the player selects a lesson.
pub(in crate::lessons) fn challenge(step: u8) -> Result<Challenge, String> {
    let (track, recording, limit_ms) = match step {
        21 => ("beach_R01", "L2_3_beach_R01_1", 117380),
        23 => ("china_R01", "L2_5_china_R01_1", 109900),
        29 => ("castle_R01", "L1_5_castle_R01_0", 126890),
        32 => ("moonhill_R02", "PRO_2_moonhill_R02_1", 115190),
        34 => ("nemo_R01", "PRO_4_nemo_R01_1", 98670),
        36 => ("sword_R01", "PRO_6_sword_R01_1", 100360),
        _ => return Err("Unknown P2626 OutRun step".into()),
    };
    Ok(Challenge {
        track,
        recording,
        limit_ms,
        laps: 2,
    })
}

impl Challenge {
    fn check_level(&self, doc: &Value) -> Result<(), String> {
        let mut levels = rows(doc, "LevelContent");
        let level = levels.next().ok_or("Missing P2626 OutRun level")?;
        if doc["name"] != "OutRun"
            || attr(doc, "track") != Some(self.track)
            || attr(doc, "gameSpeed") != Some("1")
            || levels.next().is_some()
            || attr(level, "level") != Some("1")
            || attr(level, "ksv") != Some(self.recording)
            || attr(level, "timeLimit").is_some()
        {
            return Err("P2626 OutRun level mismatch".into());
        }
        Ok(())
    }

    fn deadline(&self, playback: &GhostPlayback) -> Result<u32, String> {
        let info = playback.info();
        if playback.track() != self.track
            || playback.speed() != Some(1)
            || info["headerVersion"] != 9
            || info["recordVersion"] != 9
            || info["regionCode"] != 241
            || playback.drivers().len() != 1
            || playback.best_time_ms() != i64::from(self.limit_ms)
        {
            return Err("P2626 OutRun recording mismatch".into());
        }
        Ok(playback.best_time_ms() as u32)
    }
}

pub(super) fn load(
    client: &mut Client<'_>,
    row: &Value,
    step: u8,
    speed: SpeedGrade,
) -> Result<OutRun, String> {
    if speed != SPEED
        || attr(row, "id") != Some("21")
        || attr(row, "speed").unwrap_or("1") != "1"
        || attr(row, "track").is_some()
        || attr(row, "time").is_some()
    {
        return Err("Expected P2626 OutRun school rule and speed".into());
    }
    let spec = challenge(step)?;
    let (doc, bytes) = client.p2626_school_opponent(step, spec.recording)?;
    spec.check_level(&doc)?;
    let mut playback = GhostPlayback::from_ksv_bytes(&bytes)?;
    let limit_ms = spec.deadline(&playback)?;
    playback.story_offset(0);
    let tracks = document(client, "track_/common/track@zz.bml")?;
    let mut matches = rows(&tracks, "track").filter(|r| attr(r, "id") == Some(spec.track));
    let laps = matches
        .next()
        .and_then(|r| attr(r, "laps"))
        .and_then(|n| n.parse().ok());
    if matches.next().is_some() || laps != Some(spec.laps) {
        return Err("P2626 OutRun lap count mismatch".into());
    }
    Ok(OutRun {
        playback,
        limit_ms,
        laps: spec.laps,
        p2626: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::read_pack_document;
    use crate::{Region, RolloutFrame};
    use std::path::PathBuf;

    #[test]
    fn only_the_authored_recording_and_level_are_eligible() -> Result<(), String> {
        let spec = challenge(21)?;
        let xml = r#"<?xml version="1.0" encoding="UTF-16"?><OutRun track="beach_R01" gameSpeed="1"><LevelContent level="1" ksv="L2_3_beach_R01_1"/></OutRun>"#;
        let check = |text: &str| spec.check_level(&read_pack_document(text.as_bytes())?);
        check(xml)?;
        for bad in [
            xml.replace("beach_R01", "china_R01"),
            xml.replace("gameSpeed=\"1\"", "gameSpeed=\"7\""),
            xml.replace("level=\"1\"", "level=\"0\""),
            xml.replace("L2_3_beach_R01_1", "PRO_6_sword_R01_1"),
            xml.replace("/>", " timeLimit=\"117380\"/>"),
            xml.replace("</OutRun>", "<LevelContent level=\"1\"/></OutRun>"),
        ] {
            assert!(check(&bad).is_err());
        }
        assert!(challenge(22).is_err());
        assert!(challenge(38).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires OPENKART_TEST_P2626_DATA"]
    fn selected_recording_and_rewind() -> Result<(), String> {
        let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P2626_DATA").unwrap());
        let client = Client::open_with_region(&data, Region::Cn)?;
        let spec = challenge(21)?;
        assert!(client
            .p2626_school_opponent(22, spec.recording)
            .unwrap_err()
            .contains("outRun22.xml"));
        assert!(client
            .p2626_school_opponent(21, "missing")
            .unwrap_err()
            .contains("missing.ksv"));
        assert!(OutRun::load(&data, 22, SPEED).is_err());
        assert!(OutRun::load(&data, 21, SpeedGrade::S2).is_err());
        let other = OutRun::load(&data, 36, SPEED)?;
        assert!(spec.deadline(other.playback()).is_err());
        let run = OutRun::load(&data, 21, SPEED)?;
        let pb = run.playback();
        for (field, value) in [
            ("headerVersion", 11),
            ("recordVersion", 11),
            ("speed", 7),
            ("regionCode", 0),
            ("bestTimeMs", 0),
        ] {
            let mut info = pb.info().clone();
            info[field] = value.into();
            assert!(
                spec.deadline(&GhostPlayback::from_info(info, pb.ceiling())?)
                    .is_err(),
                "{field}"
            );
        }
        let mut info = pb.info().clone();
        for field in ["players", "records"] {
            let values = info[field].as_array_mut().unwrap();
            values.push(values[0].clone());
        }
        assert!(spec
            .deadline(&GhostPlayback::from_info(info, pb.ceiling())?)
            .is_err());
        for step in [21, 36, 23, 29, 32, 34] {
            let run = OutRun::load(&data, step, SPEED)?;
            let mut a = run.start()?;
            let first = a.advance(&RolloutFrame::default(), false)?;
            assert_eq!(first.time_ms, 7000.);
            let later = a.advance(
                &RolloutFrame {
                    phase: 2,
                    lap: 2,
                    elapsed_ms: 12345.,
                    finish_ms: Some(12000.),
                    ..Default::default()
                },
                false,
            )?;
            assert_eq!(later.time_ms, 19345.);
            assert_eq!(a.verdict(), None);
            a.retry()?;
            assert_eq!(a.sampler.last_time_ms(), None);
            let reset = a.advance(&RolloutFrame::default(), false)?;
            assert_eq!(
                (reset.time_ms, reset.position),
                (first.time_ms, first.position)
            );
        }
        Ok(())
    }
}
