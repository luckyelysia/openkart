use super::*;

#[test]
fn missing_optional_siren_lookup_is_reported_without_failing_audio_load() {
    let mut issues = Vec::new();
    let mut diagnostics = Vec::new();
    let path = resolve_optional_siren_path(Err("cue unavailable".into()), &mut issues, |message| {
        diagnostics.push(message.to_owned())
    });
    assert_eq!(path, None);
    assert_eq!(
        issues,
        ["optional audio asset unavailable: siren: cue unavailable"]
    );
    assert_eq!(diagnostics, issues);
}
use crate::host::session::FrameObservation;
use serde_json::json;

#[test]
fn ksv_vehicle_audio_voices_pause_and_clear_on_discontinuity() {
    let pcm = openkart_content::Pcm {
        rate: 44_100,
        channels: 1,
        samples: vec![8192; 441],
    };
    let mut bank = AudioBank::replay_engine_pcm(&pcm);
    let clip = bank.clip(ClipKind::Motor).unwrap().clone();
    for kind in [
        ClipKind::Drift,
        ClipKind::Boost(3),
        ClipKind::DualBoost,
        ClipKind::Exceed,
    ] {
        bank.clips.insert(kind, clip.clone());
    }
    let (mixer, mut stream) = rodio::mixer::mixer(clip.channels(), clip.sample_rate());
    let mut audio = AudioEngine::from_prepared_bank(bank, AudioConfig::default(), |bank| {
        Ok(AudioOutput::new(mixer, None, bank))
    });
    let mut frame = AudioFrame {
        phase: 2,
        speed: 40.,
        drifting: true,
        boost_state: 3,
        exceed: true,
        ..Default::default()
    };
    audio.update(&frame);
    frame.boost_state = 10;
    audio.update(&frame);
    assert!(stream.by_ref().take(1024).any(|sample| sample != 0.));
    let output = audio.output.as_ref().unwrap();
    assert_eq!(output.boost_state, 10);
    assert!(output.bgm.is_none());
    for voice in [
        &output.motor,
        &output.drift,
        &output.boost,
        &output.dual,
        &output.exceed,
    ] {
        assert!(!voice.as_ref().unwrap().is_paused());
    }
    frame.paused = true;
    audio.update(&frame);
    let output = audio.output.as_ref().unwrap();
    for voice in [
        &output.motor,
        &output.drift,
        &output.boost,
        &output.dual,
        &output.exceed,
    ] {
        assert!(voice.as_ref().unwrap().is_paused());
    }
    audio.reset_replay();
    let output = audio.output.as_ref().unwrap();
    assert!([
        &output.motor,
        &output.drift,
        &output.boost,
        &output.dual,
        &output.exceed
    ]
    .into_iter()
    .all(Option::is_none));
    audio.update(&AudioFrame {
        phase: 2,
        race_generation: 1,
        ..Default::default()
    });
    let output = audio.output.as_ref().unwrap();
    assert!(!output.motor.as_ref().unwrap().is_paused());
    assert!(output.drift.is_none() && output.dual.is_none() && output.exceed.is_none());
}
fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn track_node(id: &str, attrs: &[(&str, &str)]) -> Value {
    let mut attributes: Vec<Value> = vec![json!({"name": "id", "value": id})];
    for (name, value) in attrs {
        attributes.push(json!({"name": name, "value": value}));
    }
    json!({"name": "track", "text": "", "children": [], "attributes": attributes})
}

#[test]
fn audio_config_defaults_are_enabled_with_sensible_volumes() {
    let config = AudioConfig::default();
    assert!(config.bgm_enabled);
    assert!(config.fx_enabled);
    assert!(!config.road_sound);
    assert!((0.0..=1.0).contains(&config.bgm_volume));
    assert!((0.0..=1.0).contains(&config.fx_volume));
    assert!(config.bgm_volume > 0.0);
    assert!(config.fx_volume > 0.0);
    assert!(config.validate().is_ok());
    assert!(config.ensure_supported().is_ok());
    assert!(config.output_enabled());
    assert_eq!(config.bgm_volume, 1.0);
    assert_eq!(config.fx_volume, 1.0);
    assert_eq!(config.bgm_gain(), 1.0);
    assert_eq!(config.fx_gain(), config.fx_volume as f32);
}

#[test]
fn bgm_gain_uses_the_legacy_audio_gain_curve() {
    let half = AudioConfig {
        bgm_volume: 0.5,
        ..AudioConfig::default()
    };
    let quarter = AudioConfig {
        bgm_volume: 0.25,
        ..AudioConfig::default()
    };
    assert_eq!(
        half.bgm_gain(),
        openkart_race_engine::audio::audio_gain(0.5, 1.0, true) as f32
    );
    assert_eq!(
        quarter.bgm_gain(),
        openkart_race_engine::audio::audio_gain(0.25, 1.0, true) as f32
    );
    assert!(half.bgm_gain() < 0.5);
    assert!(quarter.bgm_gain() < 0.25);
}

#[test]
fn audio_config_rejects_invalid_volumes_and_clamps_gains() {
    for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
        assert!(AudioConfig {
            bgm_volume: bad,
            ..AudioConfig::default()
        }
        .validate()
        .is_err());
        assert!(AudioConfig {
            fx_volume: bad,
            ..AudioConfig::default()
        }
        .validate()
        .is_err());
    }
    assert_eq!(crate::options::clamp_audio_volume(-1.0), 0.0);
    assert_eq!(crate::options::clamp_audio_volume(2.0), 1.0);
    assert_eq!(crate::options::clamp_audio_volume(f64::NAN), 0.0);
    assert_eq!(crate::options::clamp_audio_volume(0.25), 0.25);
    let muted = AudioConfig {
        bgm_enabled: false,
        fx_enabled: false,
        road_sound: true,
        ..AudioConfig::default()
    };
    assert_eq!(muted.bgm_gain(), 0.0);
    assert_eq!(muted.fx_gain(), 0.0);
    assert!(!muted.road_sound_enabled());
    assert!(!muted.output_enabled());
    let zero = AudioConfig {
        bgm_enabled: true,
        bgm_volume: 0.0,
        fx_enabled: true,
        fx_volume: 0.0,
        road_sound: true,
    };
    assert!(!zero.output_enabled());
    assert!(!zero.road_sound_enabled());
    let oversized = AudioConfig {
        bgm_volume: 4.0,
        fx_volume: 4.0,
        ..AudioConfig::default()
    };
    assert_eq!(oversized.bgm_gain(), 1.0);
    assert_eq!(oversized.fx_gain(), 1.0);
    assert!(oversized.validate().is_err());
}

#[test]
fn track_theme_resolution_follows_metadata_then_prefix_then_texture() {
    let root = json!({
        "name": "trackList",
        "children": [
            track_node("explicit_R01", &[("bgmTheme", "village"), ("texTheme", "forest")]),
            track_node("themeOnly_R01", &[("theme", "ice")]),
            track_node("forest_R01", &[]),
            track_node("custom_R01", &[("texTheme", "china|desert")]),
            track_node("remapped_R01", &[("folder", "pirate_I01")]),
            track_node("unsafe_R01", &[("bgmTheme", "../escape")]),
        ],
    });
    let meta = TrackAudioMetadata::from_track_list(&root, "explicit_R01");
    assert_eq!(
        resolve_track_theme("explicit_R01", &meta).as_deref(),
        Some("village")
    );
    let meta = TrackAudioMetadata::from_track_list(&root, "themeOnly_R01");
    assert_eq!(
        resolve_track_theme("themeOnly_R01", &meta).as_deref(),
        Some("ice")
    );
    let meta = TrackAudioMetadata::from_track_list(&root, "forest_R01");
    assert_eq!(
        resolve_track_theme("forest_R01", &meta).as_deref(),
        Some("forest")
    );
    let meta = TrackAudioMetadata::from_track_list(&root, "custom_R01");
    assert_eq!(
        resolve_track_theme("custom_R01", &meta).as_deref(),
        Some("china")
    );
    let meta = TrackAudioMetadata::from_track_list(&root, "remapped_R01");
    assert_eq!(
        resolve_track_theme("remapped_R01", &meta).as_deref(),
        Some("pirate")
    );
    let meta = TrackAudioMetadata::from_track_list(&root, "unsafe_R01");
    assert_eq!(resolve_track_theme("unsafe_R01", &meta), None);
    let meta = TrackAudioMetadata::from_track_list(&root, "missing_R01");
    assert_eq!(meta, TrackAudioMetadata::default());
}

#[test]
fn bgm_and_sfx_paths_resolve_on_modern_and_classic_entry_layouts() {
    let entries = strings(&[
        "sound_/bgm/village/facelift_01.ogg",
        "sound_/bgm/village/village_01.ogg",
        "sound_/bgm/village/village_02.ogg",
        "sound_/bgm/village2/village_03_re.ogg",
        "sound_/bgm/forest/forest_01.ogg",
        "sound_/bgm/forest2/forest_02_re.ogg",
        "sound_/fx/etc/count_n.flac",
        "sound_/fx/etc/count_go.flac",
        "sound_/fx/etc/lab_count.flac",
        "sound_/fx/etc/final_lab.flac",
        "sound_/fx/etc/race_over.flac",
        "sound_/fx/etc/ro_count.flac",
        "sound_/fx/etc/reset.flac",
        "sound_/fx/kart/crash.ogg",
        "sound_/fx/kart/shock.ogg",
        "sound_/fx/kart/drift.ogg",
        "sound_/fx/kart/engine_common/motor.ogg",
        "sound_/fx/kart/engine_common/boosterStart.ogg",
        "sound_/fx/kart/engine_common/booster.ogg",
        "sound_/fx/road/road.bml",
        "sound_/fx/road/dirt.flac",
        "sound_/fx/road/ice.flac",
    ]);
    let modern = TrackAudioMetadata::from_track_list(
        &json!({
            "name": "trackList",
            "children": [track_node("village_R01", &[("folder", "village_R01")])],
        }),
        "village_R01",
    );
    let paths = resolve_audio_paths(&entries, "village_R01", &modern);
    assert_eq!(
        paths.bgm.as_deref(),
        Some("sound_/bgm/village/facelift_01.ogg")
    );
    assert_eq!(
        paths.bgm_candidates,
        strings(&[
            "sound_/bgm/village/facelift_01.ogg",
            "sound_/bgm/village/village_01.ogg",
            "sound_/bgm/village/village_02.ogg",
            "sound_/bgm/village2/village_03_re.ogg",
        ])
    );
    assert_eq!(
        paths.countdown.as_deref(),
        Some("sound_/fx/etc/count_n.flac")
    );
    assert_eq!(paths.go.as_deref(), Some("sound_/fx/etc/count_go.flac"));
    assert_eq!(paths.lap.as_deref(), Some("sound_/fx/etc/lab_count.flac"));
    assert_eq!(
        paths.final_lap.as_deref(),
        Some("sound_/fx/etc/final_lab.flac")
    );
    assert_eq!(
        paths.finish_count.as_deref(),
        Some("sound_/fx/etc/ro_count.flac")
    );
    assert_eq!(
        paths.finish.as_deref(),
        Some("sound_/fx/etc/race_over.flac")
    );
    assert_eq!(
        paths.motor.as_deref(),
        Some("sound_/fx/kart/engine_common/motor.ogg")
    );
    assert_eq!(paths.drift.as_deref(), Some("sound_/fx/kart/drift.ogg"));
    assert_eq!(
        paths.boost.as_deref(),
        Some("sound_/fx/kart/engine_common/boosterStart.ogg")
    );
    assert_eq!(paths.shock.as_deref(), Some(SHOCK_SOUND_PATH));
    assert_eq!(paths.collision.as_deref(), Some("sound_/fx/kart/crash.ogg"));
    assert_eq!(paths.reset.as_deref(), Some("sound_/fx/etc/reset.flac"));
    assert_eq!(
        paths.road_config.as_deref(),
        Some("sound_/fx/road/road.bml")
    );

    // Classic packs only author folder metadata for a few tracks; the
    // theme falls back to the track ID prefix and <theme>2 candidates.
    let classic = resolve_audio_paths(&entries, "forest_R01", &TrackAudioMetadata::default());
    assert_eq!(
        classic.bgm.as_deref(),
        Some("sound_/bgm/forest/forest_01.ogg")
    );
    let secondary = resolve_bgm_candidates(
        &strings(&[
            "sound_/bgm/village2/village_03_re.ogg",
            "sound_/bgm/forest2/forest_02_re.ogg",
        ]),
        "village_R01",
        &TrackAudioMetadata::default(),
    )
    .into_iter()
    .next()
    .unwrap();
    assert_eq!(secondary.theme, "village2");
    assert_eq!(secondary.path, "sound_/bgm/village2/village_03_re.ogg");
    let engine_entries = strings(&[
        "sound_/fx/kart/engine_common/motor.ogg",
        "sound_/fx/kart/engine_tank/motor.ogg",
    ]);
    assert_eq!(
        find_engine_motor(&engine_entries, "tank").as_deref(),
        Some("sound_/fx/kart/engine_tank/motor.ogg")
    );
    assert_eq!(
        find_engine_motor(
            &strings(&["sound_/fx/kart/engine_common/motor.ogg"]),
            "tank"
        )
        .as_deref(),
        Some(MOTOR_SOUND_PATH)
    );
}

#[test]
fn road_sound_config_parses_and_resolves_authored_paths() {
    let root = json!({
        "name": "road",
        "children": [
            {
                "name": "sound",
                "attributes": [
                    {"name": "name", "value": "dirt"},
                    {"name": "filename", "value": "dirt"},
                    {"name": "spacing", "value": "false"},
                    {"name": "volume0", "value": "20"},
                    {"name": "volume100", "value": "100"}
                ]
            },
            {
                "name": "sound",
                "attributes": [
                    {"name": "name", "value": "ice"},
                    {"name": "filename", "value": "ice"},
                    {"name": "spacing", "value": "true"},
                    {"name": "spacingLen", "value": "1"},
                    {"name": "volume100", "value": "80"}
                ]
            }
        ]
    });
    let configs = parse_road_sound_root(&root).unwrap();
    assert_eq!(configs.len(), 2);
    assert_eq!(configs[0].name, "dirt");
    assert!(!configs[0].spacing);
    assert_eq!(configs[0].volume0, 20.0);
    assert_eq!(configs[0].volume100, 100.0);
    assert!(configs[1].spacing);
    assert_eq!(configs[1].spacing_len, 1.0);
    assert_eq!(configs[1].volume0, 0.0);
    assert_eq!(configs[1].volume100, 80.0);
    let entries = strings(&[
        "sound_/fx/road/road.bml",
        "sound_/fx/road/dirt.flac",
        "sound_/fx/road/ice.flac",
    ]);
    let paths = resolve_road_sound_paths(&entries, &configs);
    assert_eq!(
        paths.get("dirt").map(String::as_str),
        Some("sound_/fx/road/dirt.flac")
    );
    assert_eq!(
        paths.get("ice").map(String::as_str),
        Some("sound_/fx/road/ice.flac")
    );
    assert!(parse_road_sound_root(&json!({"name": "other", "children": []})).is_err());
    assert!(parse_road_sound_root(&json!({
        "name": "road",
        "children": [{"name": "sound", "attributes": [
            {"name": "name", "value": "x"},
            {"name": "filename", "value": "../x"}
        ]}]
    }))
    .is_err());
}

#[test]
fn road_volume_follows_speed_between_authored_thresholds() {
    let config = RoadSoundConfig {
        name: "dirt".into(),
        filename: "dirt".into(),
        spacing: false,
        spacing_len: 5.0,
        volume0: 20.0,
        volume100: 100.0,
    };
    assert_eq!(road_volume_level(&config, 0.0), 0.0);
    assert_eq!(road_volume_level(&config, 20.0), 0.0);
    assert!((road_volume_level(&config, 60.0) - 0.5).abs() < 1e-9);
    assert_eq!(road_volume_level(&config, 100.0), 1.0);
    assert_eq!(road_volume_level(&config, 200.0), 1.0);
}

#[test]
fn countdown_audio_matches_shared_lifecycle_hud_and_release() {
    use openkart_race_engine::HeadlessRaceHost;
    use openkart_race_hud::presentation::CountdownDisplay;

    for skip_intro in [false, true] {
        let mut host = HeadlessRaceHost::new();
        let session = host.simulation_begin().unwrap();
        let race = host
            .race_lifecycle_create(session, &[0.], skip_intro)
            .unwrap();
        let mut director = AudioDirector::default();
        let go = if skip_intro { 13_000 } else { 17_000 };

        for time in [
            go - 7_000,
            go - 6_000,
            go - 3_001,
            go - 3_000,
            go - 2_001,
            go - 2_000,
            go - 1_001,
            go - 1_000,
            go - 1,
            go,
            go + 1,
        ]
        .into_iter()
        .filter(|&time| !skip_intro || time >= go - 3_000)
        {
            let now = f64::from(time);
            let reply = host
                .race_lifecycle_command(session, race, 2, &[now, 1., 1., 3., 3.])
                .unwrap();
            let obs = FrameObservation {
                time_ms: now,
                phase: reply[1] as u32,
                countdown_step: reply[2] as u32,
                lap: 1,
                ..FrameObservation::default()
            };
            let display =
                CountdownDisplay::from_lifecycle(obs.phase, obs.countdown_step, reply[3], now);
            let frame = AudioFrame::from_observation(&obs, 3);
            let actions = &reply[16..];
            let cue = match go - time {
                remaining @ (3_000 | 2_000 | 1_000) => {
                    assert!(display.visible);
                    assert_eq!(display.seconds_remaining, remaining as u32 / 1_000);
                    assert!(actions
                        .chunks_exact(5)
                        .any(|a| a[0] == 4. && a[1] == f64::from(display.seconds_remaining)));
                    Some(AudioEvent::CountdownBeep)
                }
                0 => {
                    assert!(!display.visible);
                    assert_eq!(obs.phase, 2);
                    assert_eq!(display.scene_start(now, 3_200.), Some(now - 3_000.));
                    assert!(actions.chunks_exact(5).any(|a| a[0] == 6. && a[1] == now));
                    Some(AudioEvent::CountdownGo)
                }
                _ => None,
            };
            assert_eq!(
                director.frame(&frame),
                cue.into_iter().collect::<Vec<_>>(),
                "skip_intro={skip_intro}, effective time={time}",
            );
            assert!(director.frame(&frame).is_empty());
        }
    }
}

#[test]
fn finish_count_only_plays_new_authoritative_beats_while_racing() {
    let mut director = AudioDirector::default();
    let mut frame = AudioFrame {
        phase: 2,
        ..Default::default()
    };
    assert!(director.frame(&frame).is_empty());
    for second in [0, 1, 5] {
        frame.finish_count_second = Some(second);
        assert_eq!(director.frame(&frame), [AudioEvent::FinishCount]);
        assert!(director.frame(&frame).is_empty());
    }
    frame.finish_count_second = Some(4);
    assert!(director.frame(&frame).is_empty());
    frame.finish_count_second = Some(6);
    frame.paused = true;
    assert!(director.frame(&frame).is_empty());
    frame.paused = false;
    frame.finished = true;
    assert_eq!(director.frame(&frame), [AudioEvent::Finish]);
    frame.finished = false;
    frame.race_generation += 1;
    frame.finish_count_second = Some(0);
    assert_eq!(
        director.frame(&frame),
        [AudioEvent::Retry, AudioEvent::FinishCount]
    );
}

#[test]
fn direct_crossing_uses_one_authored_cue_before_the_result_music() {
    for first in [true, false] {
        let mut director = AudioDirector::default();
        let mut frame = AudioFrame {
            finished: true,
            room_first_crossing: Some(first),
            ..Default::default()
        };
        assert_eq!(
            director.frame(&frame),
            vec![AudioEvent::RoomCrossing { first }]
        );
        assert!(director.frame(&frame).is_empty());
        frame.finish_outcome = Some(FinishOutcome::MissedTarget);
        assert_eq!(
            director.frame(&frame),
            vec![AudioEvent::ResultMusic(FinishOutcome::MissedTarget)]
        );
    }
}

#[test]
fn direct_result_music_waits_for_the_receipt_without_replaying_the_finish() {
    let mut director = AudioDirector::default();
    let mut frame = AudioFrame {
        finished: true,
        ..Default::default()
    };
    assert_eq!(director.frame(&frame), [AudioEvent::Finish]);
    assert!(director.frame(&frame).is_empty());
    frame.finish_outcome = Some(FinishOutcome::MissedTarget);
    assert_eq!(
        director.frame(&frame),
        [AudioEvent::ResultMusic(FinishOutcome::MissedTarget)]
    );
    assert!(director.frame(&frame).is_empty());
}

#[test]
fn story_retirement_plays_only_loss_music_once_and_rearms_on_retry() {
    let mut director = AudioDirector::default();
    let mut frame = AudioFrame::default();
    frame.retire();
    let loss = AudioEvent::ResultMusic(FinishOutcome::MissedTarget);
    assert_eq!(director.frame(&frame), [loss.clone()]);
    assert!(director.frame(&frame).is_empty());
    let mut retry = AudioFrame {
        race_generation: 1,
        ..Default::default()
    };
    assert_eq!(director.frame(&retry), [AudioEvent::Retry]);
    retry.retire();
    assert_eq!(director.frame(&retry), [loss]);
}

#[test]
fn director_emits_lap_finish_drift_and_collision_edges() {
    let mut director = AudioDirector::default();
    let frame = |step: u32, phase: u32| AudioFrame {
        countdown_step: step,
        phase,
        total_laps: 3,
        lap: 1,
        ..AudioFrame::default()
    };
    assert_eq!(director.frame(&frame(4, 2)), vec![AudioEvent::CountdownGo]);

    let mut lap2 = frame(4, 2);
    lap2.lap = 2;
    assert_eq!(director.frame(&lap2), vec![AudioEvent::Lap]);
    let mut lap3 = frame(4, 2);
    lap3.lap = 3;
    assert_eq!(director.frame(&lap3), vec![AudioEvent::FinalLap]);
    let mut finished = frame(4, 2);
    finished.lap = 3;
    finished.finished = true;
    assert_eq!(director.frame(&finished), vec![AudioEvent::Finish]);
    assert!(director.frame(&finished).is_empty());

    let mut drifting = frame(4, 2);
    drifting.lap = 3;
    drifting.drifting = true;
    assert_eq!(director.frame(&drifting), vec![AudioEvent::DriftStart]);
    drifting.drifting = false;
    assert_eq!(director.frame(&drifting), vec![AudioEvent::DriftStop]);
    assert!(director.frame(&drifting).is_empty());
    drifting.collision = 15.0;
    assert_eq!(
        director.frame(&drifting),
        vec![AudioEvent::Collision {
            strength: 15.0,
            time_ms: 0
        }]
    );
    drifting.collision = 0.0;
    drifting.reset = true;
    assert_eq!(director.frame(&drifting), vec![AudioEvent::Reset]);
}

#[test]
fn retry_rearms_go_without_rearming_it_on_checkpoint_reset() {
    let mut director = AudioDirector::default();
    let mut frame = AudioFrame {
        countdown_step: 4,
        phase: 2,
        ..AudioFrame::default()
    };
    assert_eq!(director.frame(&frame), [AudioEvent::CountdownGo]);
    frame.reset = true;
    assert_eq!(director.frame(&frame), [AudioEvent::Reset]);
    frame.race_generation += 1;
    frame.countdown_step = 4;
    frame.phase = 1;
    assert_eq!(
        director.frame(&frame),
        [AudioEvent::Retry, AudioEvent::CountdownBeep]
    );
    frame.reset = false;
    frame.phase = 2;
    assert_eq!(director.frame(&frame), [AudioEvent::CountdownGo]);
    assert!(director.frame(&frame).is_empty());
}

#[test]
fn landing_shock_uses_its_own_idle_voice_and_clamped_gain() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Shock, clip.clone());
    bank.clips.insert(ClipKind::Collision, clip);
    let mut output = AudioOutput::new(mixer, None, bank);
    let config = AudioConfig::default();
    let mut director = AudioDirector::default();
    let mut frame = AudioFrame {
        phase: 2,
        collision: 5.,
        landing_strength: Some(0.),
        ..Default::default()
    };
    for event in director.frame(&frame) {
        output.play_event(&event, &config);
    }
    assert!(output.collision.is_some());
    assert_eq!(output.shock.as_ref().unwrap().volume(), 0.1);
    output.play_event(&AudioEvent::Landing { strength: 50. }, &config);
    assert_eq!(output.shock.as_ref().unwrap().volume(), 0.1);
    output.play_event(&AudioEvent::Retry, &config);
    assert!(output.shock.is_none());
    for (strength, gain) in [(12.5, 0.5), (50., 1.)] {
        output.play_event(&AudioEvent::Landing { strength }, &config);
        assert_eq!(output.shock.as_ref().unwrap().volume(), gain);
        stop_player(&mut output.shock);
    }
    frame.landing_strength = None;
    frame.collision = 0.;
    assert!(director.frame(&frame).is_empty());
}

#[test]
fn collision_voice_requires_both_cooldown_and_an_idle_slot() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Collision, clip.clone());
    bank.clips.insert(ClipKind::Motor, clip);
    let mut output = AudioOutput::new(mixer, None, bank);
    let config = AudioConfig::default();
    let hit = |time_ms| AudioEvent::Collision {
        strength: 5.,
        time_ms,
    };
    output.play_event(&hit(100), &config);
    assert_eq!(output.last_collision, Some(100));
    output.play_event(&hit(2201), &config);
    assert_eq!(output.last_collision, Some(100));
    stop_player(&mut output.collision);
    output.play_event(&hit(2100), &config);
    assert!(output.collision.is_none());
    output.play_event(&hit(2101), &config);
    assert_eq!(output.last_collision, Some(2101));
    output.play_event(&AudioEvent::SteeringCollision { gain: 0.5 }, &config);
    assert!(output.motor.is_none());
    assert_eq!(output.one_shots.len(), 1);
    assert_eq!(output.last_collision, Some(2101));
}

#[test]
fn drift_loop_is_created_and_stopped_on_each_drift_edge() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Drift, clip);
    let mut output = AudioOutput::new(mixer, None, bank);
    let config = AudioConfig::default();

    assert!(output.drift.is_none());
    output.play_event(&AudioEvent::DriftStart, &config);
    assert!(output.drift.is_some());
    output.play_event(&AudioEvent::DriftStop, &config);
    assert!(output.drift.is_none());
    output.play_event(&AudioEvent::DriftStart, &config);
    assert!(output.drift.is_some());
}

#[test]
fn reset_stops_a_drift_player_even_while_drift_is_still_reported() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let mut bank = AudioBank::default();
    bank.clips.insert(
        ClipKind::Drift,
        SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]),
    );
    let mut director = AudioDirector::default();
    let mut output = AudioOutput::new(mixer, None, bank);
    let mut frame = AudioFrame {
        drifting: true,
        phase: 2,
        ..Default::default()
    };
    for event in director.frame(&frame) {
        output.play_event(&event, &AudioConfig::default());
    }
    assert!(output.drift.is_some());
    frame.reset = true;
    for event in director.frame(&frame) {
        output.play_event(&event, &AudioConfig::default());
    }
    assert!(output.drift.is_none());
    frame.reset = false;
    assert_eq!(director.frame(&frame), [AudioEvent::DriftStart]);
}

#[test]
fn live_fx_bus_adjusts_existing_voices_without_removing_the_mixer() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let (effects, bus) = fx_bus(&mixer, samples.channels(), samples.sample_rate());
    let mut output = AudioOutput::new(effects.clone(), None, AudioBank::default());
    output.fx_bus = Some(bus);
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
    let mut config = AudioConfig {
        fx_enabled: false,
        ..Default::default()
    };
    output.apply_config(&config);
    assert!(samples.by_ref().take(128).all(|sample| sample == 0.));
    let voice = new_loop_player(&effects, &clip);
    voice.set_volume(1.0);
    assert!(samples.by_ref().take(128).all(|sample| sample == 0.));
    config.fx_enabled = true;
    config.fx_volume = 0.5;
    output.apply_config(&config);
    assert!(samples.by_ref().take(256).any(|sample| sample == 0.25));
}

#[test]
fn spaced_road_sound_uses_non_looping_interval_schedule() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8000]);
    let mut bank = AudioBank::default();
    bank.road_configs.push(RoadSoundConfig {
        name: "gravel".into(),
        filename: "gravel".into(),
        spacing: true,
        spacing_len: 1.0,
        volume0: 0.0,
        volume100: 100.0,
    });
    bank.road_clips.insert("gravel".into(), clip.clone());
    let mut output = AudioOutput::new(mixer, None, bank);
    let config = AudioConfig {
        road_sound: true,
        ..AudioConfig::default()
    };
    let frame = |time_ms| AudioFrame {
        time_ms,
        speed: 5.0,
        road_sound: Some("gravel".into()),
        ..AudioFrame::default()
    };

    output.update_road(&frame(0), &config, config.fx_gain());
    assert!(output.road.is_some());
    let audible = samples.take(16_000).filter(|sample| *sample > 0.).count();
    assert!((1..=8000).contains(&audible), "first clip plays once");
    output.update_road(&frame(1_000), &config, config.fx_gain());
    assert!(output.road.is_none());
    output.update_road(&frame(1_999), &config, config.fx_gain());
    assert!(output.road.is_none());
    output.update_road(&frame(2_000), &config, config.fx_gain());
    assert!(output.road.is_some());
    assert_eq!(road_spacing_interval_ms(&clip, 5.0), 1_000.0);
    assert_eq!(
        road_spacing_interval_ms(&clip, 0.5),
        1_048_576.0 / 8000.0 * 1_000.0
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn driving_ok_cue_plays_from_the_school_pack() {
    let pack = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
    let (mixer, samples) = rodio::mixer::mixer(2.try_into().unwrap(), 44100.try_into().unwrap());
    let mut engine = AudioEngine::headless(AudioConfig::default());
    engine.output = Some(AudioOutput::new(mixer, None, AudioBank::default()));
    engine.load_map_cue(&mut client, LESSON_OK_CUE, LESSON_OK_PATH);
    engine.play_map_item_cues(2, &[LESSON_OK_CUE]);
    assert!(samples.take(88200).any(|sample| sample.abs() > 0.001));
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn original_pet_cues_resolve_and_decode_without_a_device() {
    let pack = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
    let (mixer, _samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let mut engine = AudioEngine::headless(AudioConfig::default());
    engine.output = Some(AudioOutput::new(mixer, None, AudioBank::default()));
    engine.load_pet_cues(&mut client, "dog1");
    let bank = &engine.output.as_ref().unwrap().bank;
    assert!(bank.clip(ClipKind::PetJump).is_some());
}

#[test]
fn pet_cues_share_one_voice_and_retry_clears_it() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 80]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::PetJump, clip);
    let mut output = AudioOutput::new(mixer, None, bank);
    output.play_pet_cues(&[1, 1, 1], 0.);
    assert!(output.pet.is_none());
    output.play_pet_cues(&[1, 2, 2], 1.);
    assert!(output.pet.is_none());
    output.play_pet_cues(&[1, 3, 1, 1, 4, 1], 2.);
    assert_eq!(output.pet.as_ref().unwrap().volume(), 1.);
    output.play_event(&AudioEvent::Retry, &AudioConfig::default());
    assert!(output.pet.is_none());
    output.play_pet_cues(&[2, 1, 1], 0.5);
    assert_eq!(output.pet.as_ref().unwrap().volume(), 0.5);
    output.set_paused(true);
    assert!(output.pet.is_none());
}

#[test]
fn pause_resume_and_stop_cover_the_entire_race_player_pool() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![1.; 1024]);
    let voice = || new_clip_player(&mixer, &clip, 1.);
    let mut output = AudioOutput::new(mixer.clone(), None, AudioBank::default());
    output.one_shots = vec![voice(), voice()];
    let slots = [
        &mut output.motor,
        &mut output.drift,
        &mut output.road,
        &mut output.finish,
        &mut output.wrong_way,
        &mut output.shock,
        &mut output.collision,
        &mut output.boost,
        &mut output.dual,
        &mut output.charger,
        &mut output.exceed,
    ];
    let pool_size = slots.len() + output.one_shots.len();
    for slot in slots {
        *slot = Some(voice());
    }
    output.bgm = Some(voice());
    output.pet = Some(voice());
    output.countdown_one_shots = vec![voice(), voice()];

    // Each voice contributes one unit. Allow 16 ms for mixer startup and control changes.
    let mut level = || samples.nth(128).unwrap();
    output.set_paused(true);
    assert_eq!(level(), 1.); // BGM only
    output.set_paused(false);
    assert_eq!(level(), pool_size as f32 + 1.);
    output.pet = Some(voice());
    output.countdown_one_shots = vec![voice(), voice()];
    assert_eq!(level(), pool_size as f32 + 4.);
    output.stop();
    assert_eq!(level(), 0.);
}

#[test]
fn pausing_stops_countdown_one_shots_without_changing_other_one_shots() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 80]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Countdown, clip.clone());
    bank.clips.insert(ClipKind::Go, clip.clone());
    bank.clips.insert(ClipKind::Lap, clip);
    let mut output = AudioOutput::new(mixer, None, bank);

    output.play_clip(ClipKind::Countdown, 1.);
    output.play_clip(ClipKind::Go, 1.);
    output.play_clip(ClipKind::Lap, 1.);
    assert_eq!(output.countdown_one_shots.len(), 2);
    assert_eq!(output.one_shots.len(), 1);

    output.set_paused(true);
    assert!(output.countdown_one_shots.is_empty());
    assert_eq!(output.one_shots.len(), 1);
    output.set_paused(false);
    assert!(output.countdown_one_shots.is_empty());
    assert_eq!(output.one_shots.len(), 1);
}

#[test]
fn transforming_prefers_exact_engine_and_falls_back_to_generic() {
    let entries = strings(&[
        "sound_/fx/kart/transforming.ogg",
        "sound_/fx/kart/engine_12/transforming.ogg",
        "sound_/fx/kart/engine_12_rudolf/transforming.ogg",
    ]);
    for (engine, expected) in [("12", 1), ("12_rudolf", 2), ("9", 0)] {
        let paths = state_audio_paths(&entries, engine);
        assert_eq!(paths[3].1.as_ref(), Some(&entries[expected]));
    }
    assert!(state_audio_paths(&[], "12")[3].1.is_none());
}

#[test]
fn siren_channels_loop_move_and_stop_independently() {
    let (mixer, mut samples) = rodio::mixer::mixer(2.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.1; 80]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::NearbySiren, clip);
    let mut state = StateVoices::default();
    let mut frame = AudioFrame {
        sirens: [Some((1., -1.)), Some((0.5, 1.))],
        ..Default::default()
    };
    state.update(&frame, &mixer, &bank);
    assert!(samples.by_ref().take(640).skip(480).any(|v| v != 0.));
    let pan = state.sirens[0].as_ref().unwrap().1.clone();
    frame.sirens = [Some((0.25, 0.5)), None];
    state.update(&frame, &mixer, &bank);
    assert!(state.sirens[1].is_none());
    assert_eq!(state.sirens[0].as_ref().unwrap().0.volume(), 0.25);
    assert_eq!(pan.load(Ordering::Relaxed), 0.5_f32.to_bits());
    frame.sirens = [None, Some((0.75, -0.5))];
    state.update(&frame, &mixer, &bank);
    assert!(state.sirens[0].is_none());
    assert_eq!(state.sirens[1].as_ref().unwrap().0.volume(), 0.75);
    state.stop();
    assert!(state.sirens.iter().all(Option::is_none));
}

#[test]
fn state_voices_hold_edges_stop_on_unlock_focus_pause_reset_and_finish() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.1; 80]);
    let mut bank = AudioBank::default();
    for kind in [
        ClipKind::Draft,
        ClipKind::SlipStream,
        ClipKind::Pressed,
        ClipKind::Transforming,
        ClipKind::Magnet,
    ] {
        bank.clips.insert(kind, clip.clone());
    }
    let mut engine = AudioEngine::headless(AudioConfig::default());
    engine.output = Some(AudioOutput::new(mixer, None, bank));
    let mut frame = AudioFrame {
        phase: 2,
        slipstream_charging: true,
        pressed: true,
        transforming: true,
        magnets: vec![(0, 7, 1), (0, 8, 2)],
        ..Default::default()
    };
    engine.update(&frame);
    let voices = &engine.output.as_ref().unwrap().states;
    assert_eq!(voices.vehicle.len(), 3);
    assert_eq!(voices.vehicle[&ClipKind::Pressed].volume(), 1.4);
    assert_eq!(voices.vehicle[&ClipKind::Transforming].volume(), 1.);
    assert_eq!(voices.magnets.len(), 2);
    for _ in 0..500 {
        let _ = samples.next();
    }
    engine.update(&frame);
    let voices = &engine.output.as_ref().unwrap().states;
    assert!(!voices.vehicle[&ClipKind::SlipStream].empty());
    assert!(voices.vehicle[&ClipKind::Pressed].empty());
    assert!(voices.vehicle[&ClipKind::Transforming].empty());
    assert!(voices.magnets.values().all(Player::empty));
    frame.slipstream_charging = false;
    frame.draft_active = true;
    frame.pressed = false;
    frame.transforming = false;
    frame.magnets.remove(0);
    engine.update(&frame);
    for _ in 0..500 {
        let _ = samples.next();
    }
    engine.update(&frame);
    let voices = &engine.output.as_ref().unwrap().states;
    assert_eq!(voices.vehicle.len(), 1);
    assert!(voices.vehicle[&ClipKind::Draft].empty());
    assert_eq!(voices.magnets.len(), 1);
    assert!(voices.magnets[&(0, 8, 2)].empty());
    frame.focus = 2;
    engine.update(&frame);
    assert!(!engine.output.as_ref().unwrap().states.magnets[&(0, 8, 2)].empty());
    let stopped = |engine: &AudioEngine| {
        let voices = &engine.output.as_ref().unwrap().states;
        assert!(voices.vehicle.is_empty() && voices.magnets.is_empty());
    };
    frame.draft_active = false;
    frame.magnets.clear();
    engine.update(&frame);
    let voices = &engine.output.as_ref().unwrap().states;
    assert!(voices.magnets.is_empty());
    assert!(!voices.vehicle[&ClipKind::Draft].empty());
    for _ in 0..500 {
        let _ = samples.next();
    }
    engine.update(&frame);
    stopped(&engine);
    frame.slipstream_charging = true;
    frame.magnets.push((0, 9, 2));
    engine.update(&frame);
    engine.set_paused(true);
    stopped(&engine);
    engine.update(&frame);
    assert_eq!(engine.output.as_ref().unwrap().states.magnets.len(), 1);
    frame.reset = true;
    engine.update(&frame);
    stopped(&engine);
    frame.reset = false;
    engine.update(&frame);
    engine.reset();
    stopped(&engine);
    engine.update(&frame);
    frame.phase = 4;
    engine.update(&frame);
    stopped(&engine);
}

#[test]
fn draft_one_shot_finishes_after_expiry_and_does_not_restart_on_resume() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.1; 80]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Draft, clip);
    let mut audio = AudioEngine::headless(AudioConfig::default());
    audio.output = Some(AudioOutput::new(mixer, None, bank));
    let mut frame = AudioFrame {
        phase: 2,
        draft_active: true,
        ..Default::default()
    };
    audio.update(&frame);
    audio.set_paused(true);
    audio.update(&frame);
    let draft_voice = |audio: &AudioEngine| {
        audio
            .output
            .as_ref()
            .unwrap()
            .states
            .vehicle
            .get(&ClipKind::Draft)
            .map(Player::empty)
    };
    assert_eq!(draft_voice(&audio), None);

    frame.draft_active = false;
    audio.update(&frame);
    frame.draft_active = true;
    audio.update(&frame);
    assert_eq!(draft_voice(&audio), Some(false));
    frame.draft_active = false;
    audio.update(&frame);
    assert_eq!(draft_voice(&audio), Some(false));
    for _ in 0..500 {
        let _ = samples.next();
    }
    audio.update(&frame);
    assert_eq!(draft_voice(&audio), None);
}

#[test]
#[ignore = "set OPENKART_P3563_DATA to the CN client"]
fn local_pack_vehicle_state_audio_decodes() {
    let path = std::env::var("OPENKART_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&path)).unwrap();
    for engine in ["12", "9"] {
        let bank = EncodedBank::read(&mut client, "village_R01", engine, 9, false).decode();
        for kind in [
            ClipKind::Draft,
            ClipKind::SlipStream,
            ClipKind::Pressed,
            ClipKind::Transforming,
        ] {
            let clip = bank.clip(kind).unwrap();
            println!("{engine} {kind:?} {:?}", clip.total_duration());
            assert!(clip.clone().any(|sample| sample.abs() > 0.001));
        }
    }
}

#[test]
fn observer_motor_changes_to_the_admitted_vehicle_and_back() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip =
        |value| SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![value; 128]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Motor, clip(0.5));
    let mut output = AudioOutput::new(mixer, None, bank);
    output.observed_motors.insert(1, clip(-0.5));
    let config = AudioConfig::default();
    for (focus, polarity) in [(0, 1.0), (1, -1.0), (0, 1.0)] {
        output.update_frame(
            &AudioFrame {
                spectating: true,
                focus,
                speed: 64.,
                ..Default::default()
            },
            &config,
        );
        // Rodio applies stop and volume every 5 ms. Render a 16 ms tick
        // at 8 kHz, then check the entire next block for one motor only.
        samples.by_ref().take(128).for_each(drop);
        for _ in 0..32 {
            let value = samples.next().expect("selected motor samples");
            let expected = polarity * 0.5 * MOTOR_MIX;
            assert!(
                (value - expected).abs() < 1e-5,
                "seat {focus} mixed {value}, expected {expected}"
            );
        }
    }
}

fn propulsion_mixer() -> (AudioOutput, impl Iterator<Item = f32>) {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    mixer.add(rodio::source::Zero::new(
        samples.channels(),
        samples.sample_rate(),
    ));
    let mut bank = AudioBank::default();
    for state in [1, 3] {
        bank.clips.insert(
            ClipKind::Boost(state),
            SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 80]),
        );
    }
    (AudioOutput::new(mixer, None, bank), samples)
}

#[test]
fn nitro_plays_once_until_the_slot_is_released() {
    let (mut output, mut samples) = propulsion_mixer();
    for state in 3..=9 {
        let mut frame = AudioFrame {
            boost_state: state,
            ..Default::default()
        };
        output.update_propulsion(&frame, 1.);
        // Ignore mixer startup latency and check the tail after the clip.
        assert!(samples.by_ref().take(1024).any(|s| s > 0.), "state {state}");
        assert!(
            samples.by_ref().skip(320).take(160).all(|s| s == 0.),
            "state {state}"
        );
        assert!(output.boost.as_ref().unwrap().empty());
        frame.boost_state = 4;
        output.update_propulsion(&frame, 1.);
        assert!(samples.by_ref().take(160).all(|s| s == 0.));
        output.update_propulsion(&AudioFrame::default(), 1.);
        assert!(output.boost.is_none());
    }
}

#[test]
fn nitro_keeps_its_voice_through_variants_and_dual_boost() {
    let (mut output, _samples) = propulsion_mixer();
    for (i, state) in [3, 4, 5, 6, 7, 8, 9, 10, 11, 3].into_iter().enumerate() {
        output.update_propulsion(
            &AudioFrame {
                boost_state: state,
                ..Default::default()
            },
            1.,
        );
        let voice = output.boost.as_ref().unwrap();
        if i == 0 {
            // Mark the original player so a fresh player cannot pass.
            voice.pause();
        }
        assert!(voice.is_paused(), "state {state}");
    }
    output.update_propulsion(&AudioFrame::default(), 1.);
    assert!(output.boost.is_none());
}

#[test]
fn dual_boost_preserves_only_an_existing_nitro_slot() {
    for state in [10, 11] {
        let (mut output, mut samples) = propulsion_mixer();
        let mut frame = AudioFrame {
            boost_state: 1,
            ..Default::default()
        };
        output.update_propulsion(&frame, 1.);
        assert!(samples.by_ref().take(1024).any(|s| s > 0.));
        frame.boost_state = state;
        output.update_propulsion(&frame, 1.);
        assert!(output.boost.is_none());
        assert!(samples.by_ref().skip(160).take(8).all(|s| s == 0.));
        frame.boost_state = 4;
        frame.dual_boost = 4;
        output.update_propulsion(&frame, 1.);
        assert!(samples.take(1024).any(|s| s > 0.));
    }
}

#[test]
fn propulsion_owns_each_sound_until_its_state_changes() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 8]);
    let mut bank = AudioBank::default();
    for kind in [
        ClipKind::Boost(3),
        ClipKind::DualReady,
        ClipKind::DualBoost,
        ClipKind::Charger,
        ClipKind::Exceed,
    ] {
        bank.clips.insert(kind, clip.clone());
    }
    let mut output = AudioOutput::new(mixer, None, bank);
    let mut frame = AudioFrame {
        boost_state: 4,
        dual_boost: 6,
        charger: true,
        exceed: true,
        ..AudioFrame::default()
    };
    output.update_propulsion(&frame, 1.);
    assert!(output.boost.is_some() && output.charger.is_some() && output.exceed.is_some());
    assert_eq!(output.dual_mode, 1);
    frame.boost_state = 10;
    frame.dual_boost = 4;
    output.update_propulsion(&frame, 1.);
    assert_eq!(output.dual_mode, 3);
    output.update_propulsion(&AudioFrame::default(), 1.);
    assert!(output.boost.is_none() && output.charger.is_none() && output.exceed.is_none());
    assert!(output.dual.is_none());
}

#[test]
fn result_music_replaces_track_music_with_fx_disabled() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip =
        |value| SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![value; 80]);
    let mut bank = AudioBank {
        bgm: vec![("test".into(), BgmTrack::Ready(clip(0.1)))],
        selected_bgm: Some(0),
        ..AudioBank::default()
    };
    bank.clips.insert(ClipKind::Win, clip(0.25));
    bank.clips.insert(ClipKind::Lose, clip(0.5));
    let mut output = AudioOutput::new(mixer, None, bank);
    let config = AudioConfig {
        fx_enabled: false,
        ..AudioConfig::default()
    };
    output.play_event(
        &AudioEvent::ResultMusic(FinishOutcome::MissedTarget),
        &config,
    );
    let rendered: Vec<_> = samples.by_ref().take(240).collect();
    assert!(rendered.contains(&(0.5 * config.bgm_gain())));
    assert!(!rendered.contains(&(0.1 * config.bgm_gain())));
    assert!(output.bgm.as_ref().unwrap().empty());
    assert!(output.finish.is_none());
}

#[test]
fn result_music_uses_unique_available_cues_and_reports_fallback() {
    let win = FinishOutcome::BeatTarget;
    let exact = "sound_/bgm/main/game_win.ogg".to_string();
    let numbered = "sound_/bgm/main/008_win.ogg".to_string();
    let mut paths = vec![exact.clone(), numbered.clone()];
    let mut issues = Vec::new();
    assert_eq!(
        result_music_path(&paths, true, win, &mut issues),
        Some(numbered.clone())
    );
    assert_eq!(
        result_music_path(&paths, false, win, &mut issues),
        Some(exact.clone())
    );
    assert!(issues.is_empty());
    paths.push("sound_/bgm/main/008_other.ogg".into());
    assert_eq!(
        result_music_path(&paths, true, win, &mut issues),
        Some(exact.clone())
    );
    assert!(issues[0].contains("ambiguous"));
    assert!(issues[1].contains("using"));
    issues.clear();
    assert!(result_music_path(&[exact], true, win, &mut issues).is_some());
    assert!(issues[0].contains("unavailable"));
    assert!(result_music_path(&paths, true, FinishOutcome::MissedTarget, &mut issues).is_none());
    assert!(issues.last().unwrap().contains("no unique"));
}

#[test]
fn missing_result_music_stops_the_track_bgm() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.1; 80]);
    let mut output = AudioOutput::new(
        mixer,
        None,
        AudioBank {
            bgm: vec![("test".into(), BgmTrack::Ready(clip))],
            selected_bgm: Some(0),
            ..AudioBank::default()
        },
    );
    output.bgm.as_ref().unwrap().set_volume(1.0);
    let config = AudioConfig::default();
    output.play_event(
        &AudioEvent::ResultMusic(FinishOutcome::MissedTarget),
        &config,
    );
    assert!(output.bgm.is_none());
    assert!(!samples.by_ref().take(80).any(|sample| sample != 0.0));
}

#[test]
fn race_music_keeps_playing_when_race_audio_is_paused() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.25; 80]);
    let mut output = AudioOutput::new(
        mixer,
        None,
        AudioBank {
            bgm: vec![("test".into(), BgmTrack::Ready(clip))],
            selected_bgm: Some(0),
            ..AudioBank::default()
        },
    );
    output.bgm.as_ref().unwrap().set_volume(1.0);
    output.set_paused(true);
    assert!(!output.bgm.as_ref().unwrap().is_paused());
}

#[test]
fn result_phase_stops_race_loops() {
    let (mixer, samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 80]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Motor, clip.clone());
    bank.clips.insert(ClipKind::Drift, clip.clone());
    bank.road_configs.push(RoadSoundConfig {
        name: "road".into(),
        filename: "road".into(),
        spacing: false,
        spacing_len: 5.0,
        volume0: 100.0,
        volume100: 100.0,
    });
    bank.road_clips.insert("road".into(), clip);
    let mut engine = AudioEngine {
        config: AudioConfig {
            road_sound: true,
            ..AudioConfig::default()
        },
        director: AudioDirector::default(),
        catch_up_countdown: false,
        output: Some(AudioOutput::new(mixer, None, bank)),
        status: AudioStatus::Active,
        missing_optional: Vec::new(),
        course: None,
    };
    engine.update(&AudioFrame {
        phase: 2,
        drifting: true,
        road_sound: Some("road".into()),
        ..AudioFrame::default()
    });
    let output = engine.output.as_ref().unwrap();
    assert!(output.motor.is_some());
    assert!(output.drift.is_some());
    assert!(output.road.is_some());

    engine.update(&AudioFrame {
        phase: 4,
        drifting: true,
        road_sound: Some("road".into()),
        ..AudioFrame::default()
    });
    let output = engine.output.as_ref().unwrap();
    assert!(output.motor.is_none());
    assert!(output.drift.is_none());
    assert!(output.road.is_none());
}

#[test]
fn audio_frame_reads_observation_fields() {
    let mut obs = FrameObservation::default();
    obs.speed_kmh = 185.0;
    obs.countdown_step = 2;
    obs.phase = 1;
    obs.lap = 2;
    obs.finished = false;
    let frame = AudioFrame::from_observation(&obs, 3);
    assert_eq!(frame.speed_kmh, 185.0);
    assert_eq!(frame.countdown_step, 2);
    assert_eq!(frame.phase, 1);
    assert_eq!(frame.lap, 2);
    assert_eq!(frame.total_laps, 3);
    assert!(!frame.paused);
}

#[test]
fn headless_engine_is_inert_and_safe_to_update_pause_reset_and_stop() {
    let mut engine = AudioEngine::headless(AudioConfig::default());
    assert_eq!(engine.status(), &AudioStatus::Headless);
    assert!(!engine.has_output());
    let mut frame = AudioFrame {
        speed: 120.0,
        speed_kmh: 210.0,
        drifting: true,
        boost_state: 1,
        collision: 20.0,
        countdown_step: 4,
        phase: 2,
        lap: 2,
        total_laps: 3,
        ..AudioFrame::default()
    };
    engine.update(&frame);
    frame.reset = true;
    frame.paused = true;
    engine.update(&frame);
    engine.set_paused(true);
    engine.set_paused(false);
    engine.reset();
    assert_eq!(engine.status(), &AudioStatus::Headless);
    engine.stop();
    assert_eq!(engine.status(), &AudioStatus::Headless);
    assert!(!engine.has_output());
}

#[test]
#[ignore = "set OPENKART_TEST_PACK to a local Data pack"]
fn local_pack_audio_bank_resolves_and_decodes() {
    let pack = std::env::var("OPENKART_TEST_PACK").expect("set OPENKART_TEST_PACK");
    let track = std::env::var("OPENKART_TEST_TRACK").unwrap_or_else(|_| "village_R01".into());
    let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
    let encoded = EncodedBank::read(&mut client, &track, "", 0, false);
    for (kind, path, _) in &encoded.clips {
        if matches!(kind, ClipKind::Win | ClipKind::Lose) {
            eprintln!("{kind:?}={path}");
        }
    }
    let mut bank = encoded.decode();
    bank.validate_minimum(&AudioConfig::default(), &track);
    assert!(bank.issues.is_empty(), "{pack}: {:?}", bank.issues);
    assert_eq!(decoded_tracks(&bank), 1);
    if client.is_p3563() {
        assert!(bank.clip(ClipKind::FinishCount).is_some());
    }
    for kind in [ClipKind::WrongWay, ClipKind::Win, ClipKind::Lose] {
        assert!(bank.clip(kind).is_some(), "{pack}: missing {kind:?}");
    }
    assert!(!bank.road_configs.is_empty());
    assert!(!bank.road_clips.is_empty());
}

#[test]
#[ignore = "set OPENKART_P3563_DATA to the CN client"]
fn pack_item_cues_survive_preload_and_produce_audio_without_a_device() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open(std::path::Path::new(&path))?;
    use crate::item_media::{Purpose, RaceItems};
    let mut items = RaceItems::all_item_cues(&mut client)?.media;
    let room = RaceItems::field_for_kart(
        &mut client,
        "desert_I01",
        1555,
        2,
        &[[0.; 3]],
        true,
        Purpose::Display,
    )?;
    assert!(room.media.opening_slot);
    assert!(!items.opening_slot);
    items.sounds.insert(
        "opening-slot".into(),
        room.media.sounds["opening-slot"].clone(),
    );
    let bytes = client
        .find(&items.sounds["magnet"])?
        .ok_or("missing magnet sample")?;
    let stream = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(bytes))
        .map_err(|e| e.to_string())?;
    assert!(!stream
        .comment_hdr
        .comment_list
        .iter()
        .any(|(key, _)| key.to_ascii_uppercase().starts_with("LOOP")));
    let test_output = || rodio::mixer::mixer(2.try_into().unwrap(), 44100.try_into().unwrap());
    let (mixer, _) = test_output();
    let mut engine = AudioEngine {
        config: AudioConfig::default(),
        director: AudioDirector::default(),
        catch_up_countdown: false,
        output: Some(AudioOutput::new(mixer, None, AudioBank::default())),
        status: AudioStatus::Active,
        missing_optional: Vec::new(),
        course: None,
    };
    engine.load_item_cues(&mut client, &items);
    assert!(
        engine.missing_optional.is_empty(),
        "{:?}",
        engine.missing_optional
    );
    assert!(engine
        .output
        .as_ref()
        .unwrap()
        .bank
        .clip(ClipKind::NearbySiren)
        .is_some());
    // Both magnets use the same sustained loop outside the one-shot bank.
    assert_eq!(items.sounds["magnet"], items.sounds["superMagnet"]);
    let clips = &engine.output.as_ref().unwrap().bank.map_clips;
    assert_eq!(clips.len(), items.sounds.len() - 2);
    for (index, cue) in items.sounds.keys().enumerate() {
        assert_eq!(
            clips.contains_key(&(u32::MAX, index as u32)),
            !matches!(cue.as_str(), "magnet" | "superMagnet"),
            "{cue}"
        );
    }
    for cue in [
        "eaten",
        "waterFly-warn",
        "waterFly-hit:target",
        "waterFly-escape:target",
        "waterBomb",
        "waterBomb-set",
        "waterBomb-hit:target",
        "rocket-warn",
        "rocket-hit",
        "rocket-small",
        "rocket-guard:target",
        "ufo:owner",
        "ufo:target",
        "ufo-headband:target",
        "mine-eat:target",
        "forceZone-eatBonus:target",
        "magnet",
        "angel",
        "shield-guard:owner",
        "infectedWaterFly-post:target",
        "waterbombFly-countdown:target",
        "waterbombFly-set:target",
        "lockdownRocket-countdown",
        "lockdownRocket-sub:target",
        "sirenShield-siren",
        "scanning-hit:target",
        "waterMine-explode",
        "thunderbolt-warn:target",
    ] {
        assert!(items.sounds.contains_key(cue), "missing {cue}");
    }
    let mut checked = std::collections::BTreeSet::new();
    for (index, (cue, path)) in items.sounds.iter().enumerate() {
        if !checked.insert(path) {
            continue;
        }
        // Isolate the mix so a previous voice cannot mask an empty cue.
        let (mixer, samples) = test_output();
        engine.output.as_mut().unwrap().mixer = mixer;
        let phase = if cue == "opening-slot" { 1 } else { 2 };
        engine.play_map_item_cues(phase, &[(u32::MAX, index as u32)]);
        let output = engine.output.as_mut().unwrap();
        if cue == "magnet" {
            assert!(output.one_shots.is_empty());
            let frame = AudioFrame {
                magnets: vec![(0, 1, 1)],
                ..Default::default()
            };
            output.states.update(&frame, &output.mixer, &output.bank);
            let voice = output.states.magnets.remove(&(0, 1, 1)).unwrap();
            println!(
                "magnet duration {:?}",
                output.bank.clip(ClipKind::Magnet).unwrap().total_duration()
            );
            voice.detach();
        } else {
            output.one_shots.pop().unwrap().detach();
        }
        let peak = samples
            .take(44_100 * 2 * 10)
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        assert!(peak > 0.001, "{cue} is silent ({path})");
    }
    let timer = items
        .sounds
        .keys()
        .position(|cue| cue == "waterbombFly-countdown:target")
        .unwrap();
    engine.play_map_item_cues(2, &[(u32::MAX, timer as u32); 2]);
    assert_eq!(engine.output.as_ref().unwrap().one_shots.len(), 2);
    println!(
        "Mixed {} distinct clips across {} item cues",
        checked.len(),
        items.sounds.len()
    );
    Ok(())
}

#[test]
#[ignore = "requires a real audio output device and OPENKART_TEST_PACK"]
fn local_pack_engine_opens_output_when_requested() {
    let pack = std::env::var("OPENKART_TEST_PACK").expect("set OPENKART_TEST_PACK");
    let track = std::env::var("OPENKART_TEST_TRACK").unwrap_or_else(|_| "village_R01".into());
    let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
    let mut engine = AudioEngine::open(
        Some(EncodedBank::read(&mut client, &track, "", 0, false).decode()),
        &track,
        AudioConfig::default(),
    );
    assert_eq!(engine.status(), &AudioStatus::Active);
    assert!(engine.has_output());
    engine.stop();
    assert!(!engine.has_output());
}

#[test]
fn one_finish_event_drives_results_rider_and_cue_through_delayed_frames() {
    use crate::host::session::{results_from_actions, SimulationClock};
    use openkart_race_engine::{finish_test_fixture::Rider, HeadlessRaceHost};
    use openkart_race_hud::{
        finish::{FinishPresentation, FinishStage},
        AttributeKind, DisplayLayout, HudInput, HudStyle, OverlayNodes, PackNodes, RaceHud,
    };

    let mut host = HeadlessRaceHost::new();
    let session = host.simulation_begin().unwrap();
    let race = host
        .race_lifecycle_create(session, &[72_000.], true)
        .unwrap();
    let mut tick = |time, lap| {
        host.race_lifecycle_command(session, race, 2, &[time, lap, lap, 3., 3.])
            .unwrap()
    };
    for time in [0., 1_000., 2_000., 3_000., 24_000., 45_000.] {
        tick(
            time,
            if time >= 45_000. {
                3.
            } else if time >= 24_000. {
                2.
            } else {
                1.
            },
        );
    }
    let finish_time = 67_230.;
    let event = tick(finish_time, 4.);
    assert!(event[16..].chunks_exact(5).any(|action| action[0] == 8.));
    let won = event[16..]
        .chunks_exact(5)
        .find(|action| action[0] == 10.)
        .unwrap()[1]
        != 0.;
    // The resident driver consumes the finish action and enters phase 3.
    let finish = host.race_lifecycle_command(session, race, 5, &[]).unwrap();
    assert_eq!(finish[1], 3.);

    let mut rider = Rider::new(1);
    rider.advance(66_000, None);
    assert_eq!(rider.advance(finish_time as u32, Some(won)), (12, 22.));

    let (mixer, mut samples) =
        rodio::mixer::mixer(1.try_into().unwrap(), 8_000.try_into().unwrap());
    let clip = SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 72_000]);
    let mut bank = AudioBank::default();
    bank.clips.insert(ClipKind::Win, clip);
    bank.clips.insert(
        ClipKind::Finish,
        SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![0.5; 400]),
    );
    let mut audio = AudioEngine {
        config: AudioConfig::default(),
        director: AudioDirector::default(),
        catch_up_countdown: false,
        output: Some(AudioOutput::new(mixer, None, bank)),
        status: AudioStatus::Active,
        missing_optional: Vec::new(),
        course: None,
    };
    let mut presentation = FinishPresentation::default();
    presentation.stage_finish_event();
    let mut hud = RaceHud::new(
        HudStyle::Classic,
        PackNodes {
            finish_panel: Some(1),
            result_panel: Some(2),
            result_time: [Some(3), Some(4), Some(5)],
            ..PackNodes::default()
        },
        OverlayNodes::default(),
        Vec::new(),
    );
    let layout = DisplayLayout::from_metrics([800, 600], 1., [800., 600.], true);
    let visible = |plan: &openkart_race_hud::HudFramePlan, node| {
        plan.patches.iter().any(|patch| {
            patch.node == node && patch.kind == AttributeKind::Visible && patch.value == "true"
        })
    };
    let mut input = HudInput {
        phase: 3,
        finished: true,
        lap: 3,
        total_laps: 3,
        ..HudInput::default()
    };
    assert!(visible(&hud.plan(&input, &layout).unwrap(), 1));
    audio.update(&AudioFrame {
        phase: 3,
        finished: true,
        finish_outcome: Some(FinishOutcome::BeatTarget),
        ..AudioFrame::default()
    });
    assert!(!presentation.presented(FinishStage::Finish, false, audio.result_music_complete()));
    assert!(
        samples
            .by_ref()
            .take(800)
            .filter(|sample| *sample > 0.)
            .count()
            > 400
    );
    assert!(audio
        .output
        .as_ref()
        .unwrap()
        .finish
        .as_ref()
        .unwrap()
        .empty());

    audio.set_paused(true);
    assert!(presentation
        .stage_frame(false, 25_000., SimulationClock::MAX_FRAME_ADVANCE_MS)
        .is_none());
    assert!(!audio.result_music_complete());
    let mut now = finish_time;
    let mut saw_results = false;
    let mut lifecycle_complete = false;
    let mut tick = |time| {
        host.race_lifecycle_command(session, race, 2, &[time, 4., 4., 3., 3.])
            .unwrap()
    };
    let budget = SimulationClock::MAX_FRAME_ADVANCE_MS;
    for frame in 1..=81 {
        let wall_delta = if frame == 1 { 25_000. } else { 100. };
        let step = presentation.stage_frame(true, wall_delta, budget).unwrap();
        assert_eq!(step, if frame == 1 { 500. } else { 100. });
        // A failed surface submission retries the staged pose and uses no extra time.
        assert!(presentation.stage_frame(true, wall_delta, budget).is_none());
        now += step;
        let life = tick(now);
        input.phase = life[1] as u32;
        let actions = &life[16..];
        let result = results_from_actions(actions);
        input.results = result.or(input.results);
        let pose = rider.advance(now as u32, None);
        let finish_elapsed_ms = now - finish_time;
        if finish_elapsed_ms == 6_200. {
            assert_eq!(
                pose,
                (12, 22.),
                "alternate finish motion still runs after six seconds"
            );
        } else if finish_elapsed_ms == 6_400. {
            assert_eq!(
                pose,
                (3, 10.),
                "rider returns to idle after the finish motion"
            );
        }
        let plan = hud.plan(&input, &layout).unwrap();
        if let Some(result) = result {
            assert_eq!(result.finish_ms, 64_230.);
            assert!(visible(&plan, 2));
            assert!(plan
                .patches
                .iter()
                .any(|patch| patch.node == 4 && patch.value == "04"));
            saw_results = true;
        }
        lifecycle_complete |= actions.chunks_exact(5).any(|action| action[0] == 14.);
        assert_eq!(lifecycle_complete, finish_elapsed_ms > 8_000.);
        audio.update(&AudioFrame {
            phase: input.phase,
            finished: true,
            ..AudioFrame::default()
        });
        assert!(!presentation.presented(
            FinishStage::from_race(true, input.phase),
            lifecycle_complete,
            audio.result_music_complete()
        ));
        samples.by_ref().take(800).for_each(drop);
    }
    assert!(saw_results && lifecycle_complete);
    assert!(!audio.result_music_complete());
    let remainder = samples
        .by_ref()
        .take(16_000)
        .filter(|sample| *sample > 0.)
        .count();
    assert!(
        remainder > 0 && remainder <= 8_000,
        "only the tail of one cue remains"
    );
    assert!(audio.result_music_complete());
    assert!(presentation.presented(FinishStage::Results, lifecycle_complete, true));
    audio.stop();
    assert_eq!(audio.status(), &AudioStatus::Stopped);
}

#[test]
fn unavailable_device_or_missing_audio_degrades_without_panicking() {
    let mut bank = AudioBank::default();
    bank.validate_minimum(&AudioConfig::default(), "test_R01");
    assert!(bank.issues.iter().any(|err| err.contains(FINISH_CUE_PATH)));
    assert!(!bank.has_audio());
    assert!(decode_clip("sound_/bad.flac", b"broken".to_vec())
        .err()
        .unwrap()
        .contains("sound_/bad.flac"));
    assert!(bank.clip(ClipKind::Motor).is_none());
    assert!(bank.road_config("missing").is_none());
    // Headless remains inert even when runtime preferences change.
    let mut engine = AudioEngine::headless(AudioConfig {
        bgm_enabled: false,
        fx_enabled: false,
        road_sound: false,
        ..AudioConfig::default()
    });
    engine.update(&AudioFrame::default());
    assert_eq!(engine.status(), &AudioStatus::Headless);
}

fn decoded_tracks(bank: &AudioBank) -> usize {
    bank.bgm
        .iter()
        .filter(|(_, track)| matches!(track, BgmTrack::Ready(_)))
        .count()
}

#[test]
fn cancelled_scene_discards_the_pending_bank() {
    let encoded = EncodedBank {
        clips: vec![(ClipKind::Countdown, "number.wav".into(), test_wave())],
        ..Default::default()
    };
    let result = EncodedBank::decode_during(Some(encoded), || Err::<(), _>("closed".into()));
    assert_eq!(result.err().as_deref(), Some("closed"));
    let (_, bank) = EncodedBank::decode_during(None, || Ok(())).unwrap();
    assert!(bank.is_none());
}

#[test]
fn parallel_decode_reports_broken_music_and_keeps_the_first_beep() {
    let mut encoded = EncodedBank::default();
    encoded
        .bank
        .bgm
        .push(("bad.ogg".into(), BgmTrack::Encoded(vec![0])));
    encoded
        .clips
        .push((ClipKind::Countdown, "number.wav".into(), test_wave()));
    let (_, bank) = EncodedBank::decode_during(Some(encoded), || Ok(())).unwrap();
    let mut bank = bank.unwrap();
    assert!(bank.bgm.is_empty());
    bank.shuffle_bgm();
    assert_eq!(bank.issues.len(), 1);
    assert!(bank.issues[0].contains("bad.ogg"));
    let (mixer, _samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let mut output = AudioOutput::new(mixer, None, bank);
    output.play_event(&AudioEvent::CountdownBeep, &AudioConfig::default());
    assert_eq!(output.countdown_one_shots.len(), 1);
}

#[test]
fn parallel_decode_leaves_other_tracks_encoded_and_retry_reuses_pcm() {
    let mut encoded = EncodedBank::default();
    for index in 0..6 {
        encoded
            .bank
            .bgm
            .push((format!("{index}.wav"), BgmTrack::Encoded(test_wave())));
    }
    let (_, bank) = EncodedBank::decode_during(Some(encoded), || Ok(())).unwrap();
    let mut bank = bank.unwrap();
    assert_eq!(decoded_tracks(&bank), 1);
    bank.bgm
        .retain(|(_, track)| matches!(track, BgmTrack::Ready(_)));
    bank.selected_bgm = Some(0);
    let (mixer, _samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let mut output = AudioOutput::new(mixer, None, bank);
    for _ in 0..2 {
        output.play_event(&AudioEvent::Retry, &AudioConfig::default());
        assert!(output.bgm.is_some());
        assert_eq!(decoded_tracks(&output.bank), 1);
        assert!(output.bank.issues.is_empty());
    }
}

#[test]
fn six_tracks_decode_only_on_first_selection() {
    let mut bank = AudioBank {
        bgm: (0..6)
            .map(|i| (format!("{i}.wav"), BgmTrack::Encoded(test_wave())))
            .collect(),
        ..Default::default()
    };
    for (index, expected) in [(4, 1), (4, 1), (1, 2), (4, 2), (1, 2)] {
        bank.select_bgm(|count| {
            assert_eq!(count, 6);
            index
        });
        assert_eq!(bank.selected_bgm, Some(index));
        assert_eq!(bank.current_bgm().unwrap().clone().count(), 4);
        assert_eq!(decoded_tracks(&bank), expected);
        assert!(bank.issues.is_empty());
    }
}

#[test]
fn corrupt_music_reports_the_path_and_redraws_without_replacement() {
    let mut bank = AudioBank {
        bgm: vec![
            ("bad.ogg".into(), BgmTrack::Encoded(vec![0])),
            ("good.wav".into(), BgmTrack::Encoded(test_wave())),
        ],
        ..Default::default()
    };
    bank.select_bgm(|_| 0);
    assert_eq!(bank.issues.len(), 1);
    assert!(bank.issues[0].contains("bad.ogg"));
    assert_eq!(bank.bgm.len(), 1);
    assert!(bank.current_bgm().is_some());
    bank.shuffle_bgm();
    assert!(bank.current_bgm().is_some());
    assert_eq!(bank.issues.len(), 1);
}

#[test]
fn retry_decodes_a_new_track_then_reuses_it() {
    let (mixer, _samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let mut output = AudioOutput::new(mixer, None, AudioBank::default());
    // A single candidate makes both retry draws deterministic.
    output
        .bank
        .bgm
        .push(("next.wav".into(), BgmTrack::Encoded(test_wave())));
    for _ in 0..2 {
        output.play_event(&AudioEvent::Retry, &AudioConfig::default());
        assert!(output.bgm.is_some());
        assert_eq!(decoded_tracks(&output.bank), 1);
        assert!(output.bank.issues.is_empty());
    }
}

#[test]
fn no_decodable_music_degrades_without_opening_an_empty_bank() {
    let mut bank = AudioBank {
        bgm: vec![("bad.ogg".into(), BgmTrack::Encoded(vec![]))],
        ..Default::default()
    };
    bank.shuffle_bgm();
    let engine = AudioEngine::from_bank(bank, "test_R01", AudioConfig::default(), |_| {
        panic!("empty bank")
    });
    let AudioStatus::Degraded { assets, .. } = engine.status() else {
        panic!("expected degraded music")
    };
    assert!(assets.iter().any(|issue| issue.contains("bad.ogg")));
    assert!(assets
        .iter()
        .any(|issue| issue.contains("no playable music")));
}

fn test_wave() -> Vec<u8> {
    let mut wave = Vec::from(&b"RIFF"[..]);
    wave.extend(44_u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16_u32.to_le_bytes());
    wave.extend(1_u16.to_le_bytes()); // integer PCM
    wave.extend(1_u16.to_le_bytes()); // mono
    wave.extend(8000_u32.to_le_bytes());
    wave.extend(16000_u32.to_le_bytes());
    wave.extend(2_u16.to_le_bytes()); // frame stride
    wave.extend(16_u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(8_u32.to_le_bytes()); // four samples
    wave.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    wave
}

#[test]
fn truncated_wav_cannot_satisfy_required_bank_validation() {
    let mut wave = test_wave();
    let path = "sound_/fx/etc/race_over.wav";
    assert_eq!(decode_clip(path, wave.clone()).unwrap().count(), 4);
    wave.truncate(wave.len() - 4);
    let error = decode_clip(path, wave.clone()).err().unwrap();
    assert!(error.contains(path), "{error}");

    let mut bank = AudioBank::default();
    let clip = decode_bank_clip(path, wave, &mut bank.issues);
    assert!(clip.is_none());
    let engine = AudioEngine::from_bank(bank, "test_R01", AudioConfig::default(), |_| {
        panic!("an empty bank must not open a device")
    });
    let AudioStatus::Degraded { assets, .. } = engine.status() else {
        panic!("unexpected audio status {:?}", engine.status())
    };
    assert!(assets.iter().any(|issue| issue.contains(path)));
    assert!(assets.iter().any(|issue| issue.contains(FINISH_CUE_PATH)));
}

#[test]
fn catch_up_countdown_catches_up_without_changing_room_join_audio() {
    use AudioEvent::{CountdownBeep, CountdownGo};
    let mut frame = AudioFrame {
        phase: 2,
        countdown_step: 4,
        ..Default::default()
    };
    assert_eq!(AudioDirector::default().frame(&frame), [CountdownGo]);
    let mut director = AudioDirector::default();
    for generation in 0..2 {
        frame.race_generation = generation;
        let mut events = director.frame_with_countdown(&frame, true);
        if generation > 0 {
            assert_eq!(events.remove(0), AudioEvent::Retry);
        }
        assert_eq!(
            events,
            [CountdownBeep, CountdownBeep, CountdownBeep, CountdownGo]
        );
        assert!(director.frame_with_countdown(&frame, true).is_empty());
    }
}

#[test]
#[ignore = "P3563 CN observed vehicle samples, no output device required"]
fn observed_peer_propulsion_follows_the_vehicle_and_releases_on_focus_change() -> Result<(), String>
{
    use crate::{
        authority::Limits,
        host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
        session::Action,
        PreparedRace, RaceMode, RaceOptions, Region,
    };
    use openkart_race_hud::presentation::ObserverView;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let load = |name: &str| {
        PreparedRace::load_room_driver(
            data.as_ref(),
            "village_R01",
            name,
            "brodi",
            RaceOptions {
                mode: RaceMode::SpeedSolo,
                ..RaceOptions::new(1)
            },
            Region::Cn,
            None,
        )
    };
    let mut peer = load("whiteKnightXUN")?;
    peer.0.gameplay_digests()?;
    let display = crate::host::bootstrap::peer_kart(&mut peer.0)?;
    let engine = display.presentation["engineSound"].as_str().unwrap();
    let mut client = Client::open_race((&data).into(), Region::Cn)?;
    let (mixer, _samples) = rodio::mixer::mixer(2.try_into().unwrap(), 44100.try_into().unwrap());
    let mut audio = AudioEngine {
        config: AudioConfig::default(),
        director: AudioDirector::default(),
        catch_up_countdown: false,
        output: Some(AudioOutput::new(mixer, None, AudioBank::default())),
        status: AudioStatus::Active,
        missing_optional: vec![],
        course: None,
    };
    assert_eq!(display.engine_grade, 9);
    let mut primary = load("cotton_9th")?;
    primary.0.gameplay_digests()?;
    let first = crate::host::bootstrap::peer_kart(&mut primary.0)?;
    assert_eq!(first.engine_grade, 6);
    let secondary = (
        engine,
        display.engine_grade,
        peer.0.effective_kart_item_id(),
    );
    audio.load_observed_vehicles(
        &mut client,
        (
            first.presentation["engineSound"].as_str().unwrap(),
            first.engine_grade,
            primary.0.effective_kart_item_id(),
        ),
        2,
        std::iter::once(secondary),
    );
    let banks = &audio.output.as_ref().unwrap().observed_propulsion;
    assert!(banks[&0].is_empty());
    assert!(banks[&1].contains_key(&ClipKind::DualBoost));
    assert!(banks[&1].contains_key(&ClipKind::DualReady));
    let race = RaceId(80);
    let roster = Roster::new(
        race,
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(15 + u64::from(slot)),
            })
            .collect(),
    )?;
    let mut grid = load("cotton_9th")?.authority_with_peers(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 12,
        },
        std::iter::once(load("whiteKnightXUN")),
    )?;
    let m = grid.manifest().clone();
    grid.begin_loading(0)?;
    for seat in m.roster.entries() {
        grid.loaded(0, race, seat.participant, &m)?;
    }
    grid.advance(race, 1, &[])?;
    let mut prev = Action::default();
    let obs = FrameObservation {
        phase: 2,
        ..Default::default()
    };
    for tick in 1..=1100 {
        let next = Action {
            forward: (187..600).contains(&tick),
            instant_boost: tick == 600,
            ..Default::default()
        };
        let mut buf = [crate::InputEdge::default(); 8];
        let input = StepInput::from_edges(
            race,
            ParticipantId(2),
            tick,
            tick,
            next,
            next.edges(prev, &mut buf),
        )?;
        prev = next;
        grid.advance(race, tick + 1, &[input])?;
        let watch = |seat| {
            AudioFrame::from_observed_driver(
                &obs,
                ObserverView {
                    seat,
                    ..Default::default()
                },
                Some(&grid.frames()[seat]),
            )
        };
        audio.update(&watch(1));
        if tick < 600 {
            assert!(audio.output.as_ref().unwrap().exceed.is_none());
        } else if tick <= 601 {
            assert!(grid.frames()[1].instant_acceleration_active());
            assert!(
                audio.output.as_ref().unwrap().exceed.is_some(),
                "missing instant sound on {engine}"
            );
            let fixed = AudioFrame::from_observed_driver(
                &obs,
                ObserverView {
                    seat: 1,
                    fixed_camera: true,
                    ..Default::default()
                },
                Some(&grid.frames()[1]),
            );
            audio.update(&fixed);
            assert!(audio.output.as_ref().unwrap().exceed.is_none());
            audio.update(&watch(1));
            assert!(audio.output.as_ref().unwrap().exceed.is_some());
            audio.update(&watch(0));
            assert!(audio.output.as_ref().unwrap().exceed.is_none());
        } else if !grid.frames()[1].instant_acceleration_active() {
            assert!(audio.output.as_ref().unwrap().exceed.is_none());
            // The same model in a shared grid needs no extra peer descriptors.
            audio.output.as_mut().unwrap().observed_motors.clear();
            audio.output.as_mut().unwrap().observed_propulsion.clear();
            audio.load_observed_vehicles(&mut client, secondary, 2, std::iter::empty());
            let out = audio.output.as_ref().unwrap();
            assert!(out.observed_motors.contains_key(&1));
            assert!(out.observed_propulsion[&1].contains_key(&ClipKind::Exceed));
            return Ok(());
        }
    }
    Err("instant acceleration never ended".into())
}

#[test]
fn observed_peer_propulsion_releases_burst_between_identical_states() {
    use openkart_race_hud::presentation::ObserverView;
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let mut output = AudioOutput::new(mixer, None, AudioBank::default());
    for (seat, value) in [(0, 0.25), (1, -0.25)] {
        output.observed_propulsion.entry(seat).or_default().insert(
            ClipKind::DualBoost,
            SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![value; 80]),
        );
    }
    let mut audio = AudioEngine {
        config: AudioConfig::default(),
        director: AudioDirector::default(),
        catch_up_countdown: false,
        output: Some(output),
        status: AudioStatus::Active,
        missing_optional: vec![],
        course: None,
    };
    let room = FrameObservation {
        phase: 2,
        ..Default::default()
    };
    let burst = crate::RolloutFrame {
        booster_state: 10,
        ..Default::default()
    };
    for seat in [0, 1, 0] {
        let frame = AudioFrame::from_observed_driver(
            &room,
            ObserverView {
                seat,
                ..Default::default()
            },
            Some(&burst),
        );
        audio.update(&frame);
        assert!(
            samples
                .by_ref()
                .take(512)
                .any(|v| if seat == 0 { v > 0. } else { v < 0. }),
            "missing burst at seat {seat}"
        );
        samples.by_ref().take(512).for_each(drop);
        audio.update(&frame);
        assert!(samples.by_ref().take(256).all(|v| v == 0.));
    }
}

#[test]
fn observed_peer_propulsion_ready_is_independent_of_burst_and_focus() {
    let (mixer, mut samples) = rodio::mixer::mixer(1.try_into().unwrap(), 8000.try_into().unwrap());
    let mut output = AudioOutput::new(mixer, None, AudioBank::default());
    for (seat, value) in [(0, 0.25), (1, -0.25)] {
        output.observed_propulsion.entry(seat).or_default().insert(
            ClipKind::DualReady,
            SamplesBuffer::new(samples.channels(), samples.sample_rate(), vec![value; 80]),
        );
    }
    let mut audio = AudioEngine {
        config: AudioConfig::default(),
        director: AudioDirector::default(),
        catch_up_countdown: false,
        output: Some(output),
        status: AudioStatus::Active,
        missing_optional: vec![],
        course: None,
    };
    for (focus, mode, boost_state, sign) in [
        (0, 0, 3, 0),
        (0, 1, 3, 1),
        (0, 2, 3, 0),
        (1, 2, 3, -1),
        (1, 3, 10, 0),
        (1, 1, 10, -1),
        (1, 0, 3, 0),
        (1, 1, 3, -1),
        (usize::MAX, 0, 0, 0),
        (1, 1, 3, -1),
    ] {
        audio.update(&AudioFrame {
            phase: 2,
            spectating: true,
            focus,
            dual_boost: mode,
            boost_state,
            ..Default::default()
        });
        let values: Vec<_> = samples.by_ref().take(512).collect();
        if sign == 0 {
            assert!(values.iter().all(|v| *v == 0.));
        } else {
            assert!(
                values.iter().any(|v| *v * sign as f32 > 0.),
                "seat={focus} mode={mode} state={boost_state}"
            );
        }
    }
}

impl AudioBank {
    pub(crate) fn check_school_results(&self, client: &mut Client<'_>) -> Result<(), String> {
        for (kind, path) in [
            (ClipKind::Win, "sound_/bgm/main/clear.ogg"),
            (ClipKind::Lose, "sound_/bgm/main/game_lose.ogg"),
        ] {
            let expected = load_clip(client, path, &mut Vec::new()).ok_or(path)?;
            let selected = self.clip(kind).ok_or(path)?;
            assert_eq!(selected.channels(), expected.channels());
            assert_eq!(selected.sample_rate(), expected.sample_rate());
            assert!(selected.clone().eq(expected), "{path}");
        }
        Ok(())
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn speed_room_loads_named_retirement_and_result_cues() {
    let pack = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open(std::path::Path::new(&pack)).unwrap();
    for team in [false, true] {
        let (mixer, _samples) =
            rodio::mixer::mixer(2.try_into().unwrap(), 44100.try_into().unwrap());
        let mut engine = AudioEngine::headless(AudioConfig::default());
        engine.output = Some(AudioOutput::new(mixer, None, AudioBank::default()));
        engine.load_speed_result_cues(&mut client, team);
        let bank = &engine.output.as_ref().unwrap().bank;
        assert!(bank.clip(ClipKind::Lose).is_some());
        assert!(bank.clip(ClipKind::RoomResults).is_some());
        assert_eq!(bank.clip(ClipKind::RoomPerfect).is_some(), team);
    }
}
