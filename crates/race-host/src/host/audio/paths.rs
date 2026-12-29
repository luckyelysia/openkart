//! Resolve music and effect candidates from pack entry names alone.
use super::*;

fn canonical_path(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_owned()
}

// Resolve each outcome independently. A directory listing is not a
// preference order, so never pick the first of several numbered cues.
pub(super) fn result_music_path(
    entries: &[String],
    modern: bool,
    outcome: FinishOutcome,
    issues: &mut Vec<String>,
) -> Option<String> {
    use ResultMusicBank::{Classic, Numbered};
    let order = if modern {
        [Numbered, Classic]
    } else {
        [Classic, Numbered]
    };
    for (index, bank) in order.into_iter().enumerate() {
        let music = outcome.cue(bank).music;
        let mut matches = entries
            .iter()
            .map(|p| canonical_path(p))
            .filter(|path| match music {
                ResultMusic::Exact { path: expected } => path.eq_ignore_ascii_case(expected),
                ResultMusic::Numbered {
                    directory,
                    prefix,
                    extension,
                } => path.rsplit_once('/').is_some_and(|(dir, name)| {
                    dir.eq_ignore_ascii_case(directory)
                        && name.starts_with(prefix)
                        && name
                            .rsplit_once('.')
                            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(extension))
                }),
            });
        if let Some(path) = matches.next() {
            if matches.next().is_some() {
                issues.push(format!("result music {outcome:?}: ambiguous {music:?}"));
                continue;
            }
            if index > 0 {
                issues.push(format!(
                    "result music {outcome:?}: {:?} unavailable, using {path}",
                    order[0]
                ));
            }
            return Some(path);
        }
    }
    issues.push(format!(
        "result music {outcome:?}: no unique numbered or classic cue in sound_/bgm/main"
    ));
    None
}

pub(super) fn find_fixed(entries: &[String], candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        let wanted = canonical_path(candidate);
        if let Some(found) = entries
            .iter()
            .find(|path| canonical_path(path).eq_ignore_ascii_case(&wanted))
        {
            return Some(canonical_path(found));
        }
    }
    None
}

fn valid_theme(theme: &str) -> Option<String> {
    let trimmed = theme.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn theme_prefix(folder: &str) -> Option<&'static str> {
    let lower = folder.to_ascii_lowercase();
    MUSIC_THEMES
        .iter()
        .find(|theme| lower.starts_with(&theme.to_ascii_lowercase()))
        .copied()
}

fn theme_from_texture(texture: &str) -> Option<&'static str> {
    texture.split('|').find_map(|part| {
        let part = part.trim();
        MUSIC_THEMES
            .iter()
            .find(|theme| theme.eq_ignore_ascii_case(part))
            .copied()
    })
}

/// Resolve the BGM theme from track metadata using the reference precedence:
/// `bgmTheme`, `theme`, folder/id prefix, then the first `texTheme` entry.
pub fn resolve_track_theme(track_id: &str, metadata: &TrackAudioMetadata) -> Option<String> {
    let folder = metadata
        .folder
        .as_deref()
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
        .unwrap_or(track_id);
    let explicit = metadata
        .bgm_theme
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(valid_theme)
        .or_else(|| {
            metadata
                .theme
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .and_then(valid_theme)
        });
    if explicit.is_some() {
        return explicit;
    }
    if let Some(theme) = theme_prefix(folder).or_else(|| theme_prefix(track_id)) {
        return Some(theme.to_owned());
    }
    metadata
        .tex_theme
        .as_deref()
        .and_then(theme_from_texture)
        .map(str::to_owned)
}

fn select_theme_bgms(entries: &[String], theme: &str) -> Vec<String> {
    let Some(theme) = valid_theme(theme) else {
        return Vec::new();
    };
    let prefix = format!("sound_/bgm/{}/", theme.to_ascii_lowercase());
    let mut paths: Vec<String> = entries
        .iter()
        .filter(|path| {
            let lower = canonical_path(path).to_ascii_lowercase();
            lower.starts_with(&prefix)
                && lower.ends_with(".ogg")
                && !lower[prefix.len()..].contains('/')
        })
        .map(|path| canonical_path(path))
        .collect();
    paths.sort_by_key(|path| path.to_ascii_lowercase());
    paths.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    paths
}

/// Resolve all available BGM files in `<theme>` and `<theme>2` as one pool.
pub fn resolve_bgm_candidates(
    entries: &[String],
    track_id: &str,
    metadata: &TrackAudioMetadata,
) -> Vec<ResolvedBgm> {
    let Some(theme) = resolve_track_theme(track_id, metadata) else {
        return Vec::new();
    };
    [theme.clone(), format!("{theme}2")]
        .into_iter()
        .flat_map(|candidate| {
            select_theme_bgms(entries, &candidate)
                .into_iter()
                .map(move |path| ResolvedBgm {
                    theme: candidate.clone(),
                    path,
                })
        })
        .collect()
}

/// Resolve every fixed BGM/SFX pack path from a list of pack entry paths.
/// Road-surface clips are resolved separately once `road.bml` is parsed.
pub fn resolve_audio_paths(
    entries: &[String],
    track_id: &str,
    metadata: &TrackAudioMetadata,
) -> AudioAssetPaths {
    let bgm_candidates: Vec<String> = resolve_bgm_candidates(entries, track_id, metadata)
        .into_iter()
        .map(|bgm| bgm.path)
        .collect();
    AudioAssetPaths {
        bgm: bgm_candidates.first().cloned(),
        bgm_candidates,
        countdown: find_fixed(
            entries,
            &[COUNTDOWN_NUMBER_PATH, "sound_/fx/etc/count_n.ogg"],
        ),
        go: find_fixed(entries, &[COUNTDOWN_GO_PATH, "sound_/fx/etc/count_go.ogg"]),
        lap: find_fixed(entries, &[LAP_CUE_PATH, "sound_/fx/etc/lab_count.ogg"]),
        final_lap: find_fixed(
            entries,
            &[FINAL_LAP_CUE_PATH, "sound_/fx/etc/final_lab.ogg"],
        ),
        finish_count: find_fixed(
            entries,
            &[FINISH_CUE_FALLBACK_PATH, "sound_/fx/etc/ro_count.ogg"],
        ),
        finish: find_fixed(
            entries,
            &[
                FINISH_CUE_PATH,
                FINISH_CUE_FALLBACK_PATH,
                "sound_/fx/etc/race_over.ogg",
                "sound_/fx/etc/ro_count.ogg",
            ],
        ),
        motor: find_fixed(entries, &[MOTOR_SOUND_PATH]),
        drift: find_fixed(entries, &[DRIFT_SOUND_PATH]),
        boost: find_fixed(
            entries,
            &[BOOST_SOUND_PATH, "sound_/fx/kart/engine_common/booster.ogg"],
        ),
        shock: find_fixed(entries, &[SHOCK_SOUND_PATH]),
        collision: find_fixed(
            entries,
            &[COLLISION_SOUND_PATH, "sound_/fx/kart/collide.ogg"],
        ),
        reset: find_fixed(entries, &[RESET_SOUND_PATH, "sound_/fx/etc/reset.ogg"]),
        road_config: find_fixed(entries, &[ROAD_CONFIG_PATH, "sound_/fx/road/road.xml"]),
        road_sounds: BTreeMap::new(),
    }
}

pub(super) fn state_audio_paths(
    entries: &[String],
    engine: &str,
) -> [(ClipKind, Option<String>); 4] {
    [
        (
            ClipKind::Draft,
            find_fixed(entries, &["sound_/fx/kart/draft.ogg"]),
        ),
        (
            ClipKind::SlipStream,
            find_fixed(entries, &["sound_/fx/kart/slipStream.ogg"]),
        ),
        (
            ClipKind::Pressed,
            find_fixed(entries, &["sound_/fx/kart/pressed.ogg"]),
        ),
        (
            ClipKind::Transforming,
            find_fixed(
                entries,
                &[
                    &format!("sound_/fx/kart/engine_{engine}/transforming.ogg"),
                    "sound_/fx/kart/transforming.ogg",
                ],
            ),
        ),
    ]
}

pub(super) fn engine_effect(entries: &[String], engine: &str, name: &str) -> Option<String> {
    find_fixed(
        entries,
        &[
            &format!("sound_/fx/kart/engine_{engine}/{name}.ogg"),
            &format!("sound_/fx/kart/engine_common/{name}.ogg"),
        ],
    )
}

pub(super) fn vehicle_audio_paths<'a>(
    entries: &'a [String],
    engine: &'a str,
    grade: u16,
    booster_delivery: bool,
    boost_fallback: Option<&'a str>,
) -> impl Iterator<Item = (ClipKind, &'static str, Option<String>)> + use<'a> {
    let effects = [
        (ClipKind::Boost(1), "boosterStart", true),
        (ClipKind::Boost(2), "boosterDrift", true),
        (ClipKind::Boost(3), "booster", true),
        (ClipKind::Boost(13), "boosterZone", true),
        (ClipKind::Boost(14), "boosterJumpZone", true),
        (ClipKind::Boost(15), "boosterDelivery", booster_delivery),
        (ClipKind::Boost(18), "boosterPlay", true),
        (ClipKind::DualReady, "dualBoosterReady", grade >= 7),
        (ClipKind::DualBoost, "dualBooster", grade >= 7),
        (ClipKind::Charger, "charger", grade == 9),
        (ClipKind::Exceed, "exceed", grade >= 8),
    ];
    effects
        .into_iter()
        .filter(|(_, _, enabled)| *enabled)
        .map(move |(kind, name, _)| {
            let selected = engine_effect(entries, engine, name).or_else(|| {
                (kind == ClipKind::Boost(1))
                    .then(|| boost_fallback.map(str::to_owned))
                    .flatten()
            });
            (kind, name, selected)
        })
}

pub(super) fn find_engine_motor(entries: &[String], engine: &str) -> Option<String> {
    let engine = engine.trim();
    let specific = (!engine.is_empty()
        && !engine.eq_ignore_ascii_case("common")
        && !engine.contains('/')
        && !engine.contains('\\')
        && !engine.contains(".."))
    .then(|| format!("sound_/fx/kart/engine_{engine}/motor.ogg"));
    specific
        .as_deref()
        .and_then(|path| find_fixed(entries, &[path]))
        .or_else(|| find_fixed(entries, &[MOTOR_SOUND_PATH]))
}

/// Resolve descriptor filenames against pack entries under `sound_/fx/road/`.
pub fn resolve_road_sound_paths(
    entries: &[String],
    configs: &[RoadSoundConfig],
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for config in configs {
        for extension in ["flac", "ogg", "wav"] {
            let wanted = format!("sound_/fx/road/{}.{}", config.filename, extension);
            if let Some(found) = find_fixed(entries, &[&wanted]) {
                out.insert(config.name.clone(), found);
                break;
            }
        }
    }
    out
}

#[test]
fn numbered_conflict_reports_ambiguity_before_classic_fallback() {
    let classic = "Sound_/BGM/main/Game_Lose.OGG";
    let entries = [
        "sound_/bgm/main/009_a.ogg".into(),
        "sound_/bgm/main/009_b.ogg".into(),
        classic.into(),
    ];
    let outcome = FinishOutcome::MissedTarget;
    let numbered = outcome.cue(ResultMusicBank::Numbered).music;
    let mut issues = Vec::new();
    let chosen = result_music_path(&entries, true, outcome, &mut issues);
    assert_eq!(chosen.as_deref(), Some(classic));
    let conflict = format!("result music MissedTarget: ambiguous {numbered:?}");
    let fallback = format!("result music MissedTarget: Numbered unavailable, using {classic}");
    assert_eq!(issues, [conflict, fallback]);
}

#[test]
fn vehicle_effects_follow_engine_grade_and_delivery() {
    let entries = [
        BOOST_SOUND_PATH.into(),
        "sound_/fx/kart/engine_9/BoosterStart.OGG".into(),
        "sound_/fx/kart/engine_common/boosterDrift.ogg".into(),
    ];
    for grade in 6..=9 {
        for delivery in [false, true] {
            let paths: BTreeMap<_, _> = vehicle_audio_paths(&entries, "9", grade, delivery, None)
                .map(|(kind, _, path)| (kind, path))
                .collect();
            assert_eq!(paths[&ClipKind::Boost(1)].as_ref(), Some(&entries[1]));
            assert_eq!(paths[&ClipKind::Boost(2)].as_ref(), Some(&entries[2]));
            assert_eq!(paths.contains_key(&ClipKind::Boost(15)), delivery);
            assert_eq!(paths.contains_key(&ClipKind::DualReady), grade >= 7);
            assert_eq!(paths.contains_key(&ClipKind::DualBoost), grade >= 7);
            assert_eq!(paths.contains_key(&ClipKind::Exceed), grade >= 8);
            assert_eq!(paths.contains_key(&ClipKind::Charger), grade == 9);
        }
    }
}

#[test]
fn road_prefers_flac_then_ogg_then_wav() {
    let configs = [RoadSoundConfig {
        name: "road".into(),
        filename: "ice".into(),
        spacing: false,
        spacing_len: 5.0,
        volume0: 0.0,
        volume100: 1.0,
    }];
    let entries = ["WAV", "Ogg", "FLAC"].map(|ext| format!("sound_/fx/road/Ice.{ext}"));
    for end in 0..entries.len() {
        let paths = resolve_road_sound_paths(&entries[..=end], &configs);
        assert_eq!(paths["road"], entries[end]);
    }
}
