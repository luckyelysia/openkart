//! Assemble a playable mission from the selected scenario definition and assets.
use super::*;
use crate::host::ghost::StoryOpponentPreset;
use openkart_rules::ai::{Point, V};
use openkart_rules::lifecycle_rules::{checkpoint::CheckpointKind, knockout::KnockoutMode};

#[cfg(test)]
#[path = "knockout_rider_tests.rs"]
mod knockout_rider_tests;
#[cfg(all(test, feature = "desktop"))]
#[path = "mini_replay_tests.rs"]
mod mini_replay_tests;

impl RacePack {
    pub(super) fn load_story(
        &mut self,
        id: &str,
        checks: &mut admission::Checks,
    ) -> Result<Mission, String> {
        let mut parts = id.split(':');
        let chapter = token(parts.next().unwrap_or_default())?;
        let step = token(parts.next().ok_or("use --story CHAPTER:STEP[:LEVEL]")?)?;
        let level = token(parts.next().unwrap_or("0"))?;
        if parts.next().is_some() {
            return Err("unexpected story arguments".into());
        }
        let c = self.prepared.as_mut().ok_or("race pack already consumed")?;
        let base = format!("{}/{chapter}", root(c));
        let steps = document(c, &format!("{base}/scenarioSteps.bml"))?;
        let node = rows(&steps, "Step")
            .find(|r| attr(r, "id") == Some(step))
            .ok_or("story step missing")?;
        let path = definition_kind(node)?.ok_or_else(|| admission::multiplayer(chapter, step))?;
        let stage = token(required(node, "readyStage")?)?;
        let folder = format!("{base}/{stage}");
        let drive = document(c, &format!("{folder}/{path}.bml"))?;
        #[cfg(test)]
        let drive = checks.drive_fixture.take().unwrap_or(drive);
        let mode = mission_mode(&drive)?;
        let kind = mode["name"].as_str().ok_or("invalid mission type")?;
        let row = rows(mode, "LevelContent")
            .find(|r| attr(r, "level") == Some(level))
            .ok_or("story level missing")?;
        let get = |name: &str| attr(row, name).or_else(|| attr(mode, name));
        let num = |name: &str| {
            get(name)
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| format!("invalid story {name}"))
        };
        let fixed = |flag, key| -> Result<Option<u16>, String> {
            if get(flag) == Some("true") && get(key) != Some("0") {
                Ok(Some(
                    num(key)?.try_into().map_err(|_| "invalid story actor")?,
                ))
            } else {
                Ok(None)
            }
        };
        let track = token(get("track").ok_or("missing story track")?)?.to_owned();
        let p3563_knockout = c.is_p3563() && path == "knockout" && kind == "KnockOut";
        let laps = if p3563_knockout {
            // A missing or unreadable level value inherits the parent. Zero
            // remains explicit and is checked by Knockout::new.
            [row, mode]
                .into_iter()
                .find_map(|node| attr(node, "laps")?.trim().parse::<u32>().ok())
                .unwrap_or(1)
        } else {
            num("laps")?
        };
        let mut opponent = None;
        let mut pursuit = None;
        let limit_ms = match kind {
            "TimeAttack"
            | "MaxSpeed"
            | "Delivery"
            | "ItemAttack"
            | "ItemAttackCheckPoint"
            | "AiKart" => mission_limit(get("timeLimit"))?,
            "Shadow" | "Tracing" | "Escape" | "KnockOut" => {
                let name = required(row, "ksv")?;
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                {
                    return Err("invalid recording filename".into());
                }
                let file = c
                    .find_exact(&format!("{folder}/{name}.ksv"))?
                    .ok_or("missing story KSV")?;
                let mut ghost = GhostPlayback::from_ksv_bytes(&file.bytes)?;
                let legacy_village =
                    errata::legacy_village(chapter, step, name, &track, ghost.track());
                if !legacy_village && ghost.track() != track {
                    return Err(format!(
                        "story recording mismatch: expected {track}, got {} ({} ms)",
                        ghost.track(),
                        ghost.best_time_ms()
                    ));
                }
                let offset = story_start_offset(kind, get("startOffset"))?;
                ghost.story_offset(offset);
                if matches!(kind, "Shadow" | "Tracing" | "Escape") && (c.is_p872() || c.is_p3563())
                {
                    if c.is_p872() && matches!(kind, "Tracing" | "Escape") {
                        ghost.retain_first_story_driver();
                    }
                    if let Some(preset) = opponent_preset(get, c.is_p3563())? {
                        ghost.apply_story_opponent_preset_at(0, preset);
                    }
                } else if p3563_knockout {
                    // The KSV supplies the roster. Only matching seats have an authored override.
                    let count = ghost.drivers().len();
                    for (index, seat) in rows(row, "ShadowKart").take(count).enumerate() {
                        let Some(mut preset) = opponent_preset(|key| attr(seat, key), true)? else {
                            continue;
                        };
                        let names;
                        if preset.name.is_none_or(str::is_empty) {
                            let locales = crate::discovery::region_order(c.region(), true);
                            names = crate::discovery::load_item_names(c, &locales);
                            preset.name = preset.character.and_then(|id| {
                                names
                                    .get(&("1".to_owned(), id.to_string()))
                                    .map(String::as_str)
                            });
                        }
                        ghost.apply_story_opponent_preset_at(index, preset);
                    }
                }
                let (limit, rules) = recording_objective(kind, &ghost, offset, || num("distance"))?;
                pursuit = rules;
                opponent = Some(ghost);
                limit
            }
            _ => return Err(format!("{kind} requires a separate story objective")),
        };
        let fleet = if kind == "AiKart" {
            let ex = attr(node, "type") == Some("35");
            let count = rows(row, "AiKart").count();
            let capacity = admission::fleet_size(count);
            // A per-load test opt-in cannot leak into public selection or the audit cache.
            #[cfg(all(test, feature = "desktop"))]
            let capacity = if checks.nine_seat_pilot
                && count == 8
                && matches!(id, "chapter_item:24:0" | "chapter_item:22:0")
                && attr(node, "type") == Some("34")
                && c.is_p2626()
                && c.pack_region() == "cn"
                && c.region() == "cn"
            {
                Ok(())
            } else {
                capacity
            };
            capacity?;
            // Regular opponents fill the grid first. Ex keeps the player
            // at the origin and assigns each rival the following slot.
            let rivals_first = c.is_p3563() && attr(node, "type") == Some("34");
            let mut drivers = rows(row, "AiKart")
                .enumerate()
                .map(|(i, r)| {
                    let n = |key: &str| {
                        required(r, key)?
                            .parse::<f64>()
                            .map_err(|_| format!("invalid opponent {key}"))
                    };
                    Ok(ActorSource {
                        path_override: None,
                        ex,
                        speed: n("speed")?,
                        accel: n("accel")?,
                        start_tick: story_start_tick(attr(r, "startTick"))?,
                        start_slot: Some(if rivals_first { i } else { i + 1 }),
                        team: 0,
                        mass: 100.,
                        half_width: 0.8,
                        half_length: 1.,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let paths = if ex { ai_paths(c, &track)? } else { vec![] };
            if ex && c.is_p3563() {
                ex_collision::bind(c, row, &mut drivers)?;
                let mut cursor = None;
                for (driver, entry) in drivers.iter_mut().zip(rows(row, "AiKart")) {
                    let authored = attr(entry, "aiPath")
                        .filter(|s| !s.is_empty())
                        .unwrap_or("0")
                        .parse::<u32>()
                        .map_err(|_| "invalid opponent aiPath")?;
                    let draw = if authored == 0 {
                        rand::random::<u16>() >> 1
                    } else {
                        0
                    };
                    driver.path_override =
                        Some(path::select(&mut cursor, paths.len(), authored, draw));
                }
            }
            Some(StoryFleet {
                p3563: c.is_p3563(),
                player_slot: if rivals_first { count as u8 } else { 0 },
                drivers,
                paths: paths.into(),
            })
        } else {
            None
        };
        let mut rivals = Vec::new();
        let knockout = if kind == "KnockOut" {
            let g = opponent.as_ref().ok_or("missing knockout recording")?;
            for (words, _) in g.drivers() {
                rivals.push(GhostSampler::new(words, g.time_offset_ms())?)
            }
            // Unlike laps, the elimination rule belongs to the parent alone.
            let selector = if p3563_knockout {
                attr(mode, "type")
            } else {
                get("type")
            };
            let mode = match selector {
                Some("rank") => KnockoutMode::Rank,
                None | Some("lap") => KnockoutMode::Lap,
                _ if p3563_knockout => KnockoutMode::Lap,
                _ => return Err("Invalid knockout configuration".into()),
            };
            Some(Knockout::new(mode, rivals.len() + 1, laps)?)
        } else {
            None
        };
        let mut pilot_cap: f64 = 150.;
        let checkpoint = if path == "checkPoint"
            || kind == "ItemAttackCheckPoint" && get("timeValue").is_some()
        {
            let (mode, key) = match kind {
                "MaxSpeed" => (CheckpointKind::MaxSpeed, "speedValue"),
                "TimeAttack" | "ItemAttackCheckPoint" => (CheckpointKind::TimeAttack, "timeValue"),
                _ => return Err("Invalid checkpoint configuration".into()),
            };
            let values = get(key)
                .ok_or("checkpoint values missing")?
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.parse::<u32>().map_err(|_| "invalid checkpoint target"))
                .collect::<Result<Vec<_>, _>>()?;
            if mode == CheckpointKind::MaxSpeed {
                pilot_cap =
                    pilot_cap.max(f64::from(*values.iter().max().ok_or("no speed targets")?) + 5.);
            }
            Some(Checkpoint::new(mode, laps, values)?)
        } else {
            None
        };
        let items = items::source(kind, mode, row)
            .map(|source| items::StoryItems::load(c, source, &track))
            .transpose()?;
        let report = Report {
            zone: None,
            items: items.as_ref().map(|_| items::Stats::default()),
            ai_paths: fleet.as_ref().map_or(0, |f| f.paths.len()),
            opponents: fleet.as_ref().map_or_else(
                || opponent.as_ref().map_or(0, |g| g.drivers().len()),
                |f| f.drivers.len(),
            ),
            lead_m: None,
            collisions: 0,
            mission: id.into(),
            title: required(node, "title")?.into(),
            goal: attr(node, "howToClear")
                .unwrap_or_default()
                .replace('|', " "),
            kind: if attr(node, "type") == Some("37") {
                "StayZone".into()
            } else if path == "checkPoint" {
                format!("Checkpoint{kind}")
            } else {
                kind.into()
            },
            checkpoints: 0,
            retired: vec![],
            finish_ms: None,
            finish_since_base_ms: None,
            limit_ms,
            passed: None,
            reason: None,
            distance_m: None,
            checkpoint_speed: None,
            collision_limit: if kind == "Delivery" {
                get("collision")
                    .map(|s| s.parse().map_err(|_| "invalid collision limit"))
                    .transpose()?
            } else {
                None
            },
        };
        let speed = game_speed(&drive)
            .map(|raw| story_speed(raw, c.legacy_time_attack().is_some()))
            .transpose()
            .map_err(|e| format!("{chapter}:{step}:{level}: {e}"))?;
        let actors: Vec<_> = rows(row, "AiKart")
            .map(|r| {
                let field = |key: &str| attr(r, key).and_then(|s| s.parse::<u32>().ok());
                json!({"name":attr(r,"characterName"),"equipment":{
                    "kart":field("kartId"),
                    "character":field("characterId"),
                    "kartPaint":field("colorId"),
                    "characterColor":field("dyeId")
                }})
            })
            .collect();
        let devil = if track == errata::DEVIL_TRACK {
            let def = document(c, "item/devil/item.bml")?;
            let life = |key: &str| {
                rows(&def, "state")
                    .find(|r| attr(r, "name") == Some(key))
                    .and_then(|r| attr(r, "life"))
                    .and_then(|s| s.parse::<u32>().ok())
                    .ok_or("missing steering effect lifetime")
            };
            Some((life("Preaffect")?, life("Affect")?))
        } else {
            None
        };
        // Knockout and both AI stages always consume the warning.
        let check_wrong_way = (c.is_p3563() && matches!(path, "knockout" | "aiKart"))
            || rows(&drive, "BaseParam")
                .next()
                .and_then(|n| attr(n, "checkWrongway"))
                != Some("false");
        let kart = fixed("isFixedKart", "fixedKartId")?;
        let p2626_s4_kart = kart.filter(|_| {
            c.is_p2626()
                && kind == "TimeAttack"
                && speed == Some(crate::SpeedGrade::S4)
                && rows(&drive, "BaseParam")
                    .next()
                    .is_some_and(|base| attr(base, "levelSpec").is_none())
        });
        #[cfg(feature = "desktop")]
        let screen_image = get("isShowScreenImg") == Some("true");
        let mut mission = Mission {
            #[cfg(feature = "desktop")]
            npc_appearances: npc_appearances(NpcVisuals::for_client(c), node, mode, row),
            #[cfg(feature = "desktop")]
            mini_replay_riders: c.is_p3563()
                && opponent.is_some()
                && attr(mode, "miniNpc") == Some("true"),
            #[cfg(feature = "desktop")]
            hide_minimap: get("isMinimapHide") == Some("true"),
            #[cfg(feature = "desktop")]
            screen_image,
            #[cfg(feature = "desktop")]
            screen_result_ms: if screen_image && c.is_p3563() && attr(node, "type") == Some("30") {
                Some(screen_duration(get("screenShowTime"))?)
            } else {
                None
            },
            reset: match rows(&drive, "BaseParam").next().filter(|_| c.is_p3563()) {
                Some(base)
                    if kind == "Delivery"
                        && attr(base, "returnToPolePosOnReset") == Some("true") =>
                {
                    StoryReset::StartingSlot
                }
                Some(base)
                    if kind == "ItemAttackCheckPoint"
                        && attr(base, "setResetPosToLastCheckPoint") == Some("true") =>
                {
                    StoryReset::LastGate
                }
                _ => StoryReset::Course,
            },
            check_wrong_way,
            devil,
            test_drive: false,
            test_idle: false,
            pilot_cap,
            pursuit,
            zone: (attr(node, "type") == Some("37")).then(|| zone::Zone::new(c.is_p3563())),
            checkpoint,
            initial_limit: limit_ms,
            knockout,
            p3563_knockout,
            timed_lap: c.is_p3563()
                && limit_ms.is_some_and(|ms| ms > 0)
                && matches!(
                    (attr(node, "type"), kind),
                    (
                        Some("30"),
                        "TimeAttack" | "Delivery" | "Shadow" | "Tracing" | "Escape"
                    ) | (Some("36"), "ItemAttack" | "ItemAttackCheckPoint")
                ),
            lap_crossing_clock: None,
            p3563_checkpoint: c.is_p3563()
                && path == "checkPoint"
                && attr(node, "type") == Some("32"),
            // These stages sample the primary surface after world update.
            // A positive crash limit overwrites that flag with the crash
            // comparison before the next verdict.
            pending_retirement: (c.is_p3563()
                && matches!(attr(node, "type"), Some("30" | "36" | "37"))
                && report.collision_limit.unwrap_or_default() == 0)
                .then_some(false),
            lap_crossing_wins: c.is_p3563()
                && (path == "checkPoint" || matches!(kind, "ItemAttack" | "ItemAttackCheckPoint")),
            rivals,
            #[cfg(feature = "desktop")]
            hud_drivers: vec![hud::Driver::default(); actors.len()],
            #[cfg(feature = "desktop")]
            nine_seat_hud: c.is_p2626() && attr(node, "type") == Some("34") && actors.len() == 8,
            rider_results: Vec::new(),
            actors,
            last_tick: None,
            speed,
            report,
            items,
            fleet,
            track: track_asset(&track, c.is_p2626()),
            track_issue: None,
            laps,
            kart,
            p2626_s4_kart,
            character: fixed("isFixedChar", "fixedCharId")?,
            opponent,
        };
        // Check the authored geometry once, but report missing catalog assets first.
        mission.track_issue = checks
            .validate_track(c, &mission)
            .err()
            .map(|e| (mission.track.clone(), e));
        Ok(mission)
    }
}

fn story_start_tick(raw: Option<&str>) -> Result<i32, String> {
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return Ok(0);
    };
    raw.parse::<f64>()
        .ok()
        .filter(|tick| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(tick))
        .map(|tick| tick as i32)
        .ok_or_else(|| "invalid opponent startTick".into())
}

fn story_start_offset(kind: &str, raw: Option<&str>) -> Result<i32, String> {
    // Shadow starts both cars together, even when the level supplies startOffset.
    if kind == "Shadow" {
        return Ok(0);
    }
    raw.unwrap_or("0")
        .parse()
        .map_err(|_| "invalid opponent offset".into())
}

fn valid_deadline(time: i64) -> Result<u32, String> {
    u32::try_from(time)
        .ok()
        .filter(|t| *t > 0)
        .ok_or_else(|| "invalid opponent deadline".into())
}

fn opponent_preset<'a>(
    get: impl Fn(&str) -> Option<&'a str>,
    p3563: bool,
) -> Result<Option<StoryOpponentPreset<'a>>, String> {
    let id = |field| {
        get(field)
            // P3563 also uses an empty uniform selector for a stock rider.
            .filter(|s| !(p3563 && field == "uniformId" && s.is_empty()))
            .map(str::parse::<u16>)
            .transpose()
            .map_err(|_| format!("invalid story opponent {field}"))
    };
    let (kart, character, kart_paint, uniform) = (
        id("kartId")?,
        id("characterId")?,
        id("colorId")?,
        id("uniformId")?,
    );
    let dye = if p3563 { id("dyeId")? } else { None };
    let name = if p3563 { get("characterName") } else { None };
    if [kart, character, kart_paint, uniform, dye]
        .iter()
        .any(Option::is_some)
    {
        Ok(Some(StoryOpponentPreset {
            kart,
            character,
            kart_paint,
            dye,
            uniform: uniform.unwrap_or(0),
            name,
        }))
    } else {
        Ok(None)
    }
}

fn recording_objective(
    kind: &str,
    ghost: &GhostPlayback,
    offset: i32,
    distance: impl FnOnce() -> Result<u32, String>,
) -> Result<(Option<u32>, Option<pursuit::StoryPursuit>), String> {
    use openkart_rules::lifecycle_rules::pursuit::{Mode, Pursuit};

    if kind == "KnockOut" {
        return Ok((None, None));
    }
    let duration =
        u32::try_from(ghost.best_time_ms()).map_err(|_| "invalid opponent recording duration")?;
    if kind == "Shadow" {
        return Ok(((duration != 0).then_some(duration), None));
    }
    let mode = if kind == "Tracing" {
        Mode::Tracing
    } else {
        Mode::Escape
    };
    let rules = Pursuit::new(mode, distance()?, offset, duration);
    let limit = rules.limit_ms().map(valid_deadline).transpose()?;
    Ok((
        limit,
        Some(pursuit::StoryPursuit::new(rules, ghost.sampler()?)),
    ))
}

fn ai_paths(c: &mut Client<'_>, track: &str) -> Result<Vec<AiPath>, String> {
    let bytes: Vec<_> = track.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let hash = match openkart_archive::checksum(&bytes, 0) {
        0 => 1,
        u32::MAX => 2,
        v => v,
    };
    let mut paths = Vec::new();
    for i in 1..=32 {
        let key = format!("track_/common/aiPath/{track}_{i}.kap");
        let Some(file) = c.find_exact(&key)? else {
            break;
        };
        let path = openkart_resources::ai::decode_path(&file.bytes, hash)
            .map_err(|e| format!("{key}: {e}"))?;
        if !AiPath::POINT_COUNT.contains(&path.points.len()) {
            return Err(format!("invalid AI path {key}"));
        }
        paths.push(AiPath {
            points: path
                .points
                .into_iter()
                .map(|p| Point {
                    position: V::read(&p.position),
                    direction: V::read(&p.direction),
                })
                .collect(),
            lap_markers: path.lap_markers,
        });
    }
    if paths.is_empty() || paths.len() == 32 {
        return Err(format!("missing or excessive AI paths for {track}"));
    }
    Ok(paths)
}

#[cfg(feature = "desktop")]
fn screen_duration(value: Option<&str>) -> Result<u32, String> {
    value
        .unwrap_or("0")
        .parse()
        .map_err(|_| "invalid screenShowTime".into())
}

#[cfg(all(test, feature = "desktop"))]
#[test]
fn screen_duration_defaults_to_immediate_expiry() {
    assert_eq!(screen_duration(None), Ok(0));
    assert_eq!(screen_duration(Some("0")), Ok(0));
    assert_eq!(screen_duration(Some("3000")), Ok(3000));
}

// gameSpeed is a protocol channel, distinct from the license-era levelSpec.
fn story_speed(raw: &str, legacy_series: bool) -> Result<crate::SpeedGrade, String> {
    let selector = raw
        .parse::<u8>()
        .map_err(|_| format!("invalid gameSpeed {raw:?}"))?;
    crate::SpeedGrade::ALL
        .into_iter()
        .find(|grade| {
            if legacy_series {
                grade.historical_s_selector() == Some(selector)
            } else {
                grade.available_in(true) && grade.speed_type() == selector
            }
        })
        .ok_or_else(|| format!("unsupported gameSpeed {raw:?}"))
}

pub(super) fn mission_limit(raw: Option<&str>) -> Result<Option<u32>, String> {
    Ok(raw
        .map(str::parse::<u32>)
        .transpose()
        .map_err(|_| "invalid story timeLimit")?
        .filter(|&ms| ms != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as06_start_tick_preserves_defaults_bounds_and_truncation() {
        for (raw, expected) in [
            (None, 0),
            (Some(""), 0),
            (Some("-3000"), -3000),
            (Some("-12.75"), -12),
            (Some("12.75"), 12),
            (Some("-2147483648"), i32::MIN),
            (Some("2147483647"), i32::MAX),
        ] {
            assert_eq!(story_start_tick(raw), Ok(expected), "{raw:?}");
        }
    }

    #[test]
    fn as06_start_tick_rejects_invalid_and_nonfinite_values() {
        for raw in ["bad", "NaN", "inf", "-inf"] {
            assert_eq!(
                story_start_tick(Some(raw)),
                Err("invalid opponent startTick".into()),
                "{raw}"
            );
        }
    }

    #[test]
    fn as06_start_tick_rejects_overflow_before_truncation() {
        for raw in ["2147483648", "-2147483649", "2147483647.5", "-2147483648.5"] {
            assert!(story_start_tick(Some(raw)).is_err(), "{raw}");
        }
    }

    #[test]
    fn story_channels_do_not_alias_license_grades() {
        use crate::SpeedGrade::*;
        for (raw, grade) in [("0", S1), ("1", S2), ("2", S3)] {
            assert_eq!(story_speed(raw, true), Ok(grade));
            assert_eq!(story_speed(raw, false), Ok(grade));
        }
        assert!(story_speed("3", true).is_err());
        assert!(story_speed("bad", true).is_err());
        assert_eq!(story_speed("7", false), Ok(Standard));
    }

    #[test]
    fn only_shadow_ignores_the_configured_start_offset() {
        for raw in [None, Some("-3000"), Some("2000"), Some("invalid")] {
            assert_eq!(story_start_offset("Shadow", raw).unwrap(), 0);
        }
        for kind in ["Tracing", "Escape", "KnockOut"] {
            assert_eq!(story_start_offset(kind, None).unwrap(), 0);
            assert_eq!(story_start_offset(kind, Some("-3000")).unwrap(), -3000);
            assert_eq!(story_start_offset(kind, Some("2000")).unwrap(), 2000);
            assert!(story_start_offset(kind, Some("invalid")).is_err());
        }
    }

    #[test]
    fn story_zero_duration_recordings_enter_without_a_deadline() {
        let ghost =
            crate::host::ghost::synthetic_ksv("village_R05", 0, &[(0, 0, 0, 0), (100, 50, 0, 0)])
                .unwrap();
        for (kind, offset) in [("Shadow", 0), ("Tracing", 2000), ("Escape", -1350)] {
            let (limit, pursuit) = recording_objective(kind, &ghost, offset, || Ok(20))
                .unwrap_or_else(|error| {
                    panic!("{kind} rejected a zero-duration recording: {error}")
                });
            assert_eq!(limit, None, "{kind}");
            if kind != "Shadow" {
                let pursuit = pursuit.unwrap();
                assert_eq!(pursuit.rules.start_offset_ms(), offset);
                assert_eq!(pursuit.rules.limit_ms(), None);
            }
        }
    }
}
