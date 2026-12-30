use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!(
            "openkart-ghost-unit-{}-{id}-{label}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn competition() -> CompetitionIdentity {
    CompetitionIdentity::new(
        "p3553",
        "village_R01",
        SpeedGrade::Standard,
        3,
        RaceMode::TimeAttack,
    )
}

fn candidate(identity: &CompetitionIdentity, millis: i64) -> Vec<u8> {
    let mut info = synthetic_ksv(
        "village_R01",
        millis,
        &[(0, 0, 0, 0), ((millis / 100) as i16, 80, 0, 0)],
    )
    .unwrap()
    .info()
    .clone();
    identity.encode(&mut info).unwrap();
    encode_ksv_bytes(&info, 1500.).unwrap()
}

fn save_time_attack(identity: &CompetitionIdentity, root: &Path, millis: i64) -> SavedBest {
    let samples = GhostPlayback::from_ksv_bytes(&candidate(identity, millis))
        .unwrap()
        .flat_words()
        .to_vec();
    BestRecorder::new(identity.clone(), "village_R01")
        .save_in(root, millis, Ok(samples))
        .unwrap()
}

#[test]
fn driving_revision_isolates_time_attack_bests() {
    let temp = TempDir::new("driving-revision");
    let current = competition()
        .with_driving_rules(crate::Era::Peak)
        .with_root(Some(temp.path().to_owned()));
    let mut previous = current.clone();
    previous.physics = Some(6);
    let old = save_time_attack(&previous, temp.path(), 1000);
    assert!(old.new_record && old.ghost_saved);
    let files =
        |path: &Path| [path.to_owned(), path.with_extension("json")].map(|p| fs::read(p).unwrap());
    let original = files(&old.path);
    assert!(current.read_best_record().unwrap().0.is_none());
    assert!(current.load_best().unwrap().is_none());
    assert!(current
        .import(&old.path)
        .err()
        .unwrap()
        .contains("physics version"));

    // The faster run under the previous rules must not win either comparison.
    let first = save_time_attack(&current, temp.path(), 2000);
    assert_ne!(old.path, first.path);
    assert!(first.new_record && first.ghost_saved);
    let slower = save_time_attack(&current, temp.path(), 2500);
    assert!(!slower.record_written && !slower.ghost_saved);
    assert_eq!(slower.best_time_ms, 2000);
    for (identity, time) in [(&previous, 1000), (&current, 2000)] {
        let (record, issues) = identity.read_best_record().unwrap();
        assert!(issues.is_empty());
        assert_eq!(record.unwrap().best_time_ms, time);
        assert_eq!(
            identity.load_best().unwrap().unwrap().best_time_ms(),
            i64::from(time)
        );
    }
    assert_eq!(files(&old.path), original);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn best_retry_reloads_saved_runs_and_releases_bad_playback() {
    use crate::{GhostMode, Race, RaceOptions};

    // Isolate the process-wide store override from concurrent tests.
    const CHILD: &str = "OPENKART_RETRY_TEST_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let temp = TempDir::new("retry");
        let status = std::process::Command::new(env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "host::ghost::tests::best_retry_reloads_saved_runs_and_releases_bad_playback",
            ])
            .env(GHOST_DIR_ENV, temp.path())
            .env(CHILD, temp.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    assert_eq!(env::var_os(GHOST_DIR_ENV).as_ref(), Some(&root));
    let pack = PathBuf::from(env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let load = |ghost| {
        let mut options = RaceOptions::new(1);
        options.ghost = ghost;
        Race::load_with_options(&pack, "village_R01", "dragonSaberX", "bazzi", options).unwrap()
    };
    let mut previous = load(GhostMode::Off).competition.clone();
    previous.physics = Some(6);
    let saved = save_time_attack(&previous, Path::new(&root), 1000);
    assert!(saved.new_record && saved.ghost_saved);
    let mut race = load(GhostMode::Best);
    assert!(race.current_best_ms.is_none());
    assert!(race.previous_best_ms.is_none());
    assert!(race.ghost_playback.is_none());
    assert_eq!(race.start_slot(), 0);
    let path = race.competition.path().unwrap();
    for (time, changed, target, slot) in [
        (2500, true, 2500, 1),
        (1800, true, 1800, 0),
        (2200, false, 1800, 0),
    ] {
        let words = GhostPlayback::from_ksv_bytes(&candidate(&race.competition, time))
            .unwrap()
            .flat_words()
            .to_vec();
        let saved = BestRecorder::new(race.competition.clone(), "village_R01")
            .with_start_slot(race.start_slot())
            .save_in(Path::new(&root), time, Ok(words))
            .unwrap();
        assert_eq!(saved.ghost_saved, changed);
        race.apply_save_result(Ok(Some(saved)));
        assert_eq!(race.refresh_best_for_retry(), changed);
        assert_eq!(race.ghost_playback.as_ref().unwrap().best_time_ms(), target);
        assert_eq!(race.start_slot(), slot);
    }
    let mut explicit = load(GhostMode::Path(path.clone()));
    let mut off = load(GhostMode::Off);
    fs::write(&path, b"bad").unwrap();
    assert!(race.refresh_best_for_retry());
    assert!(race.ghost_playback.is_none());
    assert_eq!(race.start_slot(), 0);
    assert!(race.ghost.status.contains("invalid saved best ghost"));
    assert_eq!(race.current_best_ms, Some(1800));
    assert!(!explicit.refresh_best_for_retry());
    assert_eq!(explicit.ghost_playback.unwrap().best_time_ms(), 1800);
    assert!(!off.refresh_best_for_retry());
    assert!(off.ghost_playback.is_none());
}

#[test]
fn explicit_root_wins_without_leaking_into_replay_metadata() {
    let dir = TempDir::new("isolated");
    let identity = competition();
    let isolated = identity.clone().with_root(Some(dir.path().to_owned()));
    assert_eq!(
        isolated.path().unwrap(),
        identity.path_in(dir.path()).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&isolated).unwrap(),
        serde_json::to_value(&identity).unwrap()
    );
    assert!(isolated.read_best_record().unwrap().0.is_none());
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn auto_follows_speed_and_preserves_explicit_record_keys() {
    use crate::RaceOptions;
    use SpeedGrade::*;
    assert_eq!(RaceOptions::new(1).era, Era::Auto);
    let mut seen = std::collections::HashSet::new();
    for (speeds, expected, key) in [
        (
            &[Standard, Infinite, S0, S4, S5, S8][..],
            Era::Modern,
            "-era-modern",
        ),
        (
            &[Rookie, Beginner, L3, L2, L1, Pro],
            Era::Origin,
            "-era-origin",
        ),
        (&[S1, S2, S3], Era::Peak, ""),
    ] {
        for &speed in speeds {
            assert!(seen.insert(speed));
            let auto = speed.driving_era(Era::Auto);
            assert_eq!(auto, expected);
            let base = CompetitionIdentity::new("pack", "track", speed, 1, RaceMode::TimeAttack);
            let layout = |era| base.clone().with_driving_rules(era).pack_layout;
            assert_eq!(layout(Era::Auto), format!("pack{key}"));
            assert_eq!(layout(Era::Auto), layout(expected));
            let mut keys = std::collections::HashSet::new();
            for selected in Era::ALL.into_iter().filter(|e| *e != Era::Auto) {
                let effective = speed.driving_era(selected);
                assert_eq!(effective, selected);
                if selected != Era::Peak {
                    assert_eq!(layout(selected), format!("pack-era-{}", selected.as_str()));
                }
                assert!(keys.insert(layout(selected)));
            }
        }
    }
    assert_eq!(seen.len(), SpeedGrade::ALL.len());
}

#[test]
fn track_variants_and_practice_use_separate_record_paths() {
    let base = competition().with_current_physics();
    let mut variant = base.clone();
    variant.track = "village_R01:alternate".into();
    let mut practice = base.clone();
    practice.mode = RaceMode::InfiniteBoost;
    let root = Path::new("ghosts");
    let normal_path = base.path_in(root).unwrap();
    assert_ne!(variant.path_in(root).unwrap(), normal_path);
    assert_ne!(practice.path_in(root).unwrap(), normal_path);
    let alternate = GhostPlayback::from_ksv_bytes(&candidate(&variant, 2000)).unwrap();
    assert!(base.admit(&normal_path, &alternate, true).is_err());
}

#[test]
fn stale_writer_cannot_clobber_new_best() {
    let temp = TempDir::new("competing");
    let identity = competition();
    let path = identity.path_in(temp.path()).unwrap();
    assert!(path.ends_with("p3553/village_r01/standard/3/time-attack/best.ksv"));
    let slow = candidate(&identity, 2500);
    let fast = candidate(&identity, 1500);
    let replace = |a: &Path, b: &Path| fs::rename(a, b);
    assert!(
        compare_and_replace(&identity, temp.path(), &candidate(&identity, 3000), replace).unwrap()
    );
    std::thread::scope(|scope| {
        let (ready, start) = std::sync::mpsc::channel();
        let (finished, wait) = std::sync::mpsc::channel();
        let identity = &identity;
        let path = &path;
        let slow = &slow;
        let root = temp.path();
        scope.spawn(move || {
            assert_eq!(
                identity.load_at(path).unwrap().unwrap().best_time_ms(),
                3000
            );
            ready.send(()).unwrap();
            wait.recv().unwrap();
            assert!(!compare_and_replace(identity, root, slow, replace).unwrap());
        });
        start.recv().unwrap();
        assert!(compare_and_replace(identity, root, &fast, replace).unwrap());
        finished.send(()).unwrap();
    });
    assert_eq!(fs::read(path).unwrap(), fast);
}

#[test]
fn concurrent_writers_keep_the_fastest_candidate() {
    let temp = TempDir::new("concurrent");
    let identity = competition();
    let path = identity.path_in(temp.path()).unwrap();
    let times = [1700, 1600, 2300, 1500, 2000, 1800];
    let barrier = std::sync::Barrier::new(times.len());
    std::thread::scope(|scope| {
        for millis in times {
            let (identity, root, barrier) = (&identity, temp.path(), &barrier);
            scope.spawn(move || {
                let bytes = candidate(identity, millis);
                barrier.wait();
                compare_and_replace(identity, root, &bytes, |a, b| fs::rename(a, b)).unwrap();
            });
        }
    });
    assert_eq!(
        identity.load_at(&path).unwrap().unwrap().best_time_ms(),
        1500
    );
}

#[test]
#[cfg(unix)]
fn first_save_syncs_through_the_preexisting_directory() {
    let temp = TempDir::new("first-save");
    let root = temp.path().join("new/ghost-root");
    let boundary = directory_sync_boundary(&root).unwrap();
    let path = competition().path_in(&root).unwrap();
    let leaf = path.parent().unwrap();
    fs::create_dir_all(leaf).unwrap();
    let mut synced = Vec::new();
    sync_directory_chain(leaf, boundary, |dir| {
        fs::File::open(dir)?.sync_all()?;
        synced.push(dir.to_owned());
        Ok(())
    })
    .unwrap();
    let relative = synced
        .iter()
        .map(|dir| dir.strip_prefix(temp.path()).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        relative,
        [
            Path::new("new/ghost-root/p3553/village_r01/standard/3/time-attack"),
            Path::new("new/ghost-root/p3553/village_r01/standard/3"),
            Path::new("new/ghost-root/p3553/village_r01/standard"),
            Path::new("new/ghost-root/p3553/village_r01"),
            Path::new("new/ghost-root/p3553"),
            Path::new("new/ghost-root"),
            Path::new("new"),
            Path::new(""),
        ]
    );
}

#[test]
fn corrupt_or_incompatible_incumbents_are_preserved_and_reported() {
    let temp = TempDir::new("invalid-incumbent");
    let root = temp.path().join("new/nested/ghosts");
    let identity = competition();
    let path = identity.path_in(&root).unwrap();
    let replace = |src: &Path, dst: &Path| fs::rename(src, dst);
    let first = candidate(&identity, 3500);
    assert!(compare_and_replace(&identity, &root, &first, replace).unwrap());

    let mut incomplete = GhostPlayback::from_ksv_bytes(&candidate(&identity, 1500))
        .unwrap()
        .info()
        .clone();
    incomplete["bestTimeMs"] = json!(0);
    let incomplete = encode_ksv_bytes(&incomplete, 1500.).unwrap();
    let corrupt = &first[..first.len() - 1];
    let complete = candidate(&identity, 2300);
    for invalid in [incomplete.as_slice(), corrupt] {
        fs::write(&path, invalid).unwrap();
        assert!(identity.load_at(&path).is_err());
        assert!(compare_and_replace(&identity, &root, invalid, replace).is_err());
        assert!(compare_and_replace(&identity, &root, &complete, replace).is_err());
        assert_eq!(fs::read(&path).unwrap(), invalid);
    }
}

#[test]
fn paired_save_recovers_missing_or_stale_ghost_and_keeps_strict_record_time() {
    let temp = TempDir::new("paired-save");
    let identity = competition().with_current_physics();
    let recorder = BestRecorder::new(identity.clone(), "village_R01");
    let stamp_stream = || {
        Ok(vec![
            0., 0., 0., 0., 10000., 0., 0., 0., 0., 10., 1., 1., 1., 10000., 0., 0., 0., 0.,
        ])
    };
    assert!(
        recorder
            .save_in(temp.path(), 3000, stamp_stream())
            .unwrap()
            .new_record
    );
    let failure = recorder
        .save_in(temp.path(), 1000, Err("injected export failure".into()))
        .unwrap();
    assert!(failure.new_record);
    assert_eq!(
        failure.ghost_error.as_deref(),
        Some("injected export failure")
    );
    let healed = recorder.save_in(temp.path(), 2000, stamp_stream()).unwrap();
    assert_eq!(healed.best_time_ms, 1000);
    assert!(!healed.new_record);
    assert!(healed.ghost_saved);
    let tie = recorder.save_in(temp.path(), 1000, stamp_stream()).unwrap();
    assert!(tie.ghost_saved && !tie.new_record);
    let slower = recorder.save_in(temp.path(), 1100, stamp_stream()).unwrap();
    assert!(!slower.record_written && !slower.ghost_saved);
    assert!(slower.ghost_error.is_none());
    let path = identity.path_in(temp.path()).unwrap();
    fs::remove_file(path.with_extension("json")).unwrap();
    assert_eq!(
        identity
            .load_best_record_in(temp.path())
            .unwrap()
            .unwrap()
            .best_time_ms,
        1000
    );
    fs::write(path.with_extension("json"), b"damaged JSON").unwrap();
    let (best, issues) = identity.read_best_record_in(temp.path()).unwrap();
    assert_eq!(best.unwrap().best_time_ms, 1000);
    assert!(issues[0].contains("invalid saved best record"));
    let slower = recorder.save_in(temp.path(), 1100, stamp_stream()).unwrap();
    assert!(!slower.new_record);
    assert_eq!(slower.best_time_ms, 1000);
    assert_eq!(
        fs::read(path.with_extension("json.corrupt-1")).unwrap(),
        b"damaged JSON"
    );
    assert_eq!(
        identity.load_at(&path).unwrap().unwrap().best_time_ms(),
        1000
    );
    let faster = recorder.save_in(temp.path(), 900, stamp_stream()).unwrap();
    assert!(faster.new_record);
    assert_eq!(
        identity
            .load_best_record_in(temp.path())
            .unwrap()
            .unwrap()
            .best_time_ms,
        900
    );
}

#[test]
fn corrupt_ksv_is_preserved_with_or_without_a_json_pb() {
    let temp = TempDir::new("corrupt-ksv-recovery");
    let identity = competition().with_current_physics();
    let recorder = BestRecorder::new(identity.clone(), "village_R01");
    let path = identity.path_in(temp.path()).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"first bad ghost").unwrap();
    let saved = recorder
        .save_in(temp.path(), 3000, Err("no samples".into()))
        .unwrap();
    assert!(saved.new_record && saved.recovery[0].contains("invalid saved best ghost"));
    fs::write(&path, b"second bad ghost").unwrap();
    assert_eq!(
        identity
            .read_best_record_in(temp.path())
            .unwrap()
            .0
            .unwrap()
            .best_time_ms,
        3000
    );
    let slower = recorder
        .save_in(temp.path(), 3500, Err("no samples".into()))
        .unwrap();
    assert!(!slower.new_record);
    assert_eq!(slower.best_time_ms, 3000);
    assert_eq!(
        fs::read(path.with_extension("ksv.corrupt-1")).unwrap(),
        b"first bad ghost"
    );
    assert_eq!(
        fs::read(path.with_extension("ksv.corrupt-2")).unwrap(),
        b"second bad ghost"
    );
}

#[test]
fn inaccessible_json_does_not_install_candidate_ghost() {
    let temp = TempDir::new("failed-json-save");
    let identity = competition().with_current_physics();
    let path = identity.path_in(temp.path()).unwrap();
    fs::create_dir_all(path.with_extension("json")).unwrap();
    let incumbent = candidate(&identity, 3000);
    fs::write(&path, &incumbent).unwrap();
    let result = BestRecorder::new(identity, "village_R01").save_in(
        temp.path(),
        1000,
        Ok(vec![
            0., 0., 0., 0., 10000., 0., 0., 0., 0., 10., 1., 1., 1., 10000., 0., 0., 0., 0.,
        ]),
    );
    assert!(result.is_err());
    assert_eq!(fs::read(path).unwrap(), incumbent);
}

#[test]
fn pre_grid_fix_bests_and_imports_stay_separate() {
    let temp = TempDir::new("grid-physics");
    let current = competition().with_driving_rules(crate::Era::Peak);
    let mut old = current.clone();
    old.physics = Some(1);
    let old_path = old.path_in(temp.path()).unwrap();
    let path = current.path_in(temp.path()).unwrap();
    assert_ne!(old_path, path);
    let bytes = candidate(&old, 2000);
    fs::create_dir_all(old_path.parent().unwrap()).unwrap();
    fs::write(&old_path, &bytes).unwrap();
    let record = record_from_ghost(&old.load_at(&old_path).unwrap().unwrap()).unwrap();
    let json = serde_json::to_vec(&record).unwrap();
    fs::write(old_path.with_extension("json"), &json).unwrap();
    assert!(current.load_best_record_in(temp.path()).unwrap().is_none());
    assert!(current
        .import(&old_path)
        .err()
        .unwrap()
        .contains("physics version"));
    // Even a manual copy into the new directory cannot establish a PB.
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &bytes).unwrap();
    fs::write(path.with_extension("json"), &json).unwrap();
    let (best, issues) = current.read_best_record_in(temp.path()).unwrap();
    assert!(best.is_none());
    assert_eq!(issues.len(), 2);
    assert!(issues.iter().all(|issue| issue.contains("physics version")));
    assert_eq!(fs::read(old_path).unwrap(), bytes);
}

#[test]
fn legacy_and_current_physics_store_separate_best_results() {
    let temp = TempDir::new("physics-version");
    let old = competition();
    let new = old.clone().with_current_physics();
    let old_bytes = candidate(&old, 2000);
    compare_and_replace(&old, temp.path(), &old_bytes, |a, b| fs::rename(a, b)).unwrap();
    assert_eq!(
        old.load_best_record_in(temp.path())
            .unwrap()
            .unwrap()
            .best_time_ms,
        2000
    );
    assert!(new.load_best_record_in(temp.path()).unwrap().is_none());
    let ghost = GhostPlayback::from_ksv_bytes(&old_bytes).unwrap();
    let path = old.path_in(temp.path()).unwrap();
    assert!(new
        .admit(&path, &ghost, false)
        .unwrap_err()
        .contains("competition"));
    assert_eq!(fs::read(path).unwrap(), old_bytes);
}

#[test]
fn old_multi_driver_ksv_keeps_eight_separate_trajectories_and_names() {
    let identity = competition();
    let mut info = GhostPlayback::from_ksv_bytes(&candidate(&identity, 2000))
        .unwrap()
        .info;
    info["headerVersion"] = json!(8);
    info["recordVersion"] = json!(8);
    info.as_object_mut().unwrap().remove("speed");
    info["opaqueBlob"] = json!([0; 8].to_vec());
    let mut players = Vec::new();
    let mut records = Vec::new();
    for slot in 0..8 {
        let mut player = info["players"][0].clone();
        player["playerName"] = json!(format!("Driver {slot}"));
        player["equipment"]["startSlot"] = json!(slot);
        player["equipment"]
            .as_object_mut()
            .unwrap()
            .remove("kartPaint");
        players.push(player);
        let mut record = info["records"][0].clone();
        record["stamps"][0]["x"] = json!(slot * 10);
        records.push(record);
    }
    info["players"] = json!([players[1], players[3]]);
    info["records"] = json!([records[1], records[3]]);
    let sparse = GhostPlayback::from_ksv_bytes(&encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
    assert_eq!(
        sparse.vacant_start_slots().take(3).collect::<Vec<_>>(),
        [0, 2, 4]
    );
    info["players"] = json!(players);
    info["records"] = json!(records);
    let bytes = encode_ksv_bytes(&info, 1500.).unwrap();
    let playback = GhostPlayback::from_ksv_bytes(&bytes).unwrap();
    assert_eq!(playback.drivers().count(), 8);
    assert_eq!(playback.vacant_start_slot(), 8);
    for (slot, (words, player)) in playback.drivers().enumerate() {
        assert_eq!(words[1], (slot * 10) as f64);
        assert_eq!(player_name(player), Some(format!("Driver {slot}")));
    }
}

#[test]
fn independent_best_record_keeps_vehicle_and_garage_metadata() {
    let temp = TempDir::new("record-metadata");
    let metadata = RecordMetadata {
        kart: "dragonSaberX".into(),
        player_name: "Racer".into(),
        kart_item_id: Some(107),
        character: "bazzi".into(),
        character_item_id: Some(15),
        kart_paint_id: Some(3),
        character_color_id: Some(8),
        factory_abilities: vec![11, 29],
        equipment: Some(Box::new(
            serde_json::from_value(json!({
                "flyingPetId": 7, "xunParts": {"engine": 8}
            }))
            .unwrap(),
        )),
        performance_modified: true,
        ..RecordMetadata::default()
    };
    let identity = competition().with_record_metadata(metadata.clone());
    let mut info = build_ksv_info_with_metadata(
        "village_R01",
        7,
        700_000,
        &[
            0., 0., 0., 0., 10000., 0., 0., 0., 0., 1., 80., 0., 0., 10000., 0., 0., 0., 0.,
        ],
        Some(&metadata),
        0,
    )
    .unwrap();
    identity.encode(&mut info).unwrap();
    assert_eq!(player_name(&info["players"][0]).as_deref(), Some("Racer"));
    assert_eq!(info["players"][0]["equipment"]["kart"], 107);
    assert_eq!(info["players"][0]["equipment"]["character"], 15);
    assert_eq!(info["players"][0]["equipment"]["kartPaint"], 3);
    assert_eq!(info["players"][0]["equipment"]["characterColor"], 8);
    let blob: Vec<u8> = serde_json::from_value(info["opaqueBlob"].clone()).unwrap();
    let embedded: CompetitionIdentity =
        serde_json::from_slice(&blob[COMPETITION_TAG.len()..]).unwrap();
    assert_eq!(embedded.record_metadata(), Some(&metadata));
    let first = StoredRecord {
        version: 1,
        physics: None,
        best_time_ms: 700_000,
        metadata: metadata.clone(),
    };
    let mut legacy = serde_json::to_value(&first).unwrap();
    legacy["metadata"]["garage"] = json!({"xunProgression":{"tuning":{
        "name":"kart12TuningData", "text":"x".repeat(100_000), "attributes":{}, "children":[]
    }}});
    let restored: StoredRecord = serde_json::from_value(legacy).unwrap();
    let compact = serde_json::to_string(&restored).unwrap();
    assert!(compact.len() < 1024);
    for key in [
        "garage",
        "kart12TuningData",
        "text",
        "attributes",
        "children",
    ] {
        assert!(!compact.contains(key));
    }
    assert_eq!(restored.metadata, metadata);
    assert!(compare_record_and_replace(&identity, temp.path(), &first).unwrap());
    let loaded = identity.load_best_record_in(temp.path()).unwrap().unwrap();
    assert_eq!(loaded.best_time_ms, 700_000);
    assert_eq!(loaded.metadata, metadata);
    let slower = StoredRecord {
        version: 1,
        physics: None,
        best_time_ms: 700_001,
        metadata: RecordMetadata::default(),
    };
    assert!(!compare_record_and_replace(&identity, temp.path(), &slower).unwrap());
    assert!(identity
        .path_in(temp.path())
        .unwrap()
        .with_extension("json")
        .exists());
}

#[test]
fn saved_ghost_accepts_times_over_ten_minutes_without_terminal_time_lockstep() {
    let identity = competition();
    let mut info = synthetic_ksv("village_R01", 720_000, &[(0, 0, 0, 0), (1, 80, 0, 0)])
        .unwrap()
        .info()
        .clone();
    info["bestTimeMs"] = json!(720_000);
    identity.encode(&mut info).unwrap();
    let playback = GhostPlayback::from_ksv_bytes(&encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
    identity
        .admit(Path::new("best.ksv"), &playback, true)
        .unwrap();
}

#[test]
fn ksv_input_rejects_multidriver_mismatch_and_bad_quaternions() {
    let mut info = synthetic_ksv("village_R01", 2_000, &[(0, 0, 0, 0), (20, 80, 0, 0)])
        .unwrap()
        .info()
        .clone();
    let second_player = info["players"][0].clone();
    let second_record = info["records"][0].clone();
    info["players"].as_array_mut().unwrap().push(second_player);
    info["records"].as_array_mut().unwrap().push(second_record);
    assert_eq!(
        GhostPlayback::from_info(info.clone(), 1500.)
            .unwrap()
            .drivers()
            .count(),
        2
    );

    info["records"].as_array_mut().unwrap().pop();
    let error = GhostPlayback::from_info(info.clone(), 1500.).unwrap_err();
    assert!(error.contains("count mismatch"), "{error}");

    let mut single = synthetic_ksv("village_R01", 2_000, &[(0, 0, 0, 0), (20, 80, 0, 0)])
        .unwrap()
        .info()
        .clone();
    single["records"][0]["stamps"][0]["w"] = json!(0);
    let error = GhostPlayback::from_info(single, 1500.).unwrap_err();
    assert!(error.contains("quaternion norm"), "{error}");
}

#[test]
fn independent_processes_serialize_best_replacement() {
    const HELPER: &str = "host::ghost::tests::independent_processes_serialize_best_replacement";
    const ROOT: &str = "OPENKART_GHOST_TEST_CHILD_ROOT";
    const TIME: &str = "OPENKART_GHOST_TEST_CHILD_TIME";
    let identity = competition();
    if let Some(root) = env::var_os(ROOT) {
        let root = PathBuf::from(root);
        let millis = env::var(TIME).unwrap().parse::<i64>().unwrap();
        fs::write(root.join(format!("ready-{millis}")), []).unwrap();
        let bytes = candidate(&identity, millis);
        let playback = GhostPlayback::from_ksv_bytes(&bytes).unwrap();
        BestRecorder::new(identity, "village_R01")
            .save_in(&root, millis, Ok(playback.flat_words().to_vec()))
            .unwrap();
        return;
    }

    let temp = TempDir::new("process-lock");
    let path = identity.path_in(temp.path()).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let lock = fs::File::create(path.with_extension("lock")).unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();
    let mut children = [2500, 1500].map(|millis| {
        let child = std::process::Command::new(env::current_exe().unwrap())
            .args(["--exact", HELPER])
            .env(ROOT, temp.path())
            .env(TIME, millis.to_string())
            .spawn()
            .unwrap();
        (millis, child)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !children
        .iter()
        .all(|(time, _)| temp.path().join(format!("ready-{time}")).is_file())
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let blocked = children.iter_mut().all(|(time, child)| {
        temp.path().join(format!("ready-{time}")).is_file() && child.try_wait().unwrap().is_none()
    }) && !path.exists();
    drop(lock);
    for (_, mut child) in children {
        assert!(child.wait().unwrap().success());
    }
    assert!(
        blocked,
        "both writers must wait on the lock owned by this process"
    );
    assert_eq!(
        identity.load_at(&path).unwrap().unwrap().best_time_ms(),
        1500
    );
    assert_eq!(
        identity
            .load_json_at(&path.with_extension("json"))
            .unwrap()
            .unwrap()
            .best_time_ms,
        1500
    );
}

#[test]
fn failed_replacement_preserves_incumbent() {
    let temp = TempDir::new("replace-failure");
    let identity = competition();
    let path = identity.path_in(temp.path()).unwrap();
    let old = candidate(&identity, 2500);
    assert!(compare_and_replace(&identity, temp.path(), &old, |a, b| fs::rename(a, b)).unwrap());
    let faster = candidate(&identity, 1200);
    let mut temporary = None;
    let failure = compare_and_replace(&identity, temp.path(), &faster, |src, dst| {
        assert_eq!(dst, path);
        assert_eq!(src.parent(), dst.parent());
        let name = src.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with(".best.") && name.ends_with(".tmp"));
        assert_eq!(fs::read(src).unwrap(), faster);
        temporary = Some(src.to_owned());
        Err(io::Error::other("injected failure"))
    })
    .unwrap_err();
    assert!(!temporary.unwrap().try_exists().unwrap());
    assert!(failure.contains("injected failure"));
    assert_eq!(fs::read(&path).unwrap(), old);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
}

#[test]
fn explicit_import_rejects_wrong_track_and_speed() {
    let temp = TempDir::new("import");
    let path = temp.path().join("rival.ksv");
    let rival = synthetic_ksv("village_R02", 2500, &[(0, 0, 0, 0)]).unwrap();
    fs::write(
        &path,
        encode_ksv_bytes(rival.info(), rival.ceiling()).unwrap(),
    )
    .unwrap();
    let error = competition().import(&path).unwrap_err();
    assert!(
        error.contains("rival.ksv")
            && error.contains("village_R02")
            && error.contains("village_r01")
    );
    let wrong_speed = CompetitionIdentity::new(
        "p3553",
        "village_R02",
        SpeedGrade::S1,
        3,
        RaceMode::TimeAttack,
    );
    assert!(wrong_speed.import(&path).unwrap_err().contains("speed 7"));
}

fn import_cases() -> Vec<(Value, Option<&'static str>)> {
    let identity = competition();
    let baseline = GhostPlayback::from_ksv_bytes(&candidate(&identity, 2000)).unwrap();
    let mut legacy = baseline.info().clone();
    legacy["headerVersion"] = json!(8);
    legacy["recordVersion"] = json!(8);
    legacy["opaqueBlob"] = json!([0; 8].to_vec());
    legacy.as_object_mut().unwrap().remove("speed");
    legacy["players"][0]["equipment"]
        .as_object_mut()
        .unwrap()
        .remove("kartPaint");
    let mut blank = legacy.clone();
    blank["trackName"] = json!("");
    let mut cases = vec![(legacy, None), (blank, Some("track \"\""))];
    let mismatches = [
        CompetitionIdentity {
            pack_layout: "p872".into(),
            ..identity.clone()
        },
        CompetitionIdentity {
            laps: 2,
            ..identity.clone()
        },
        CompetitionIdentity {
            mode: RaceMode::SpeedSolo,
            ..identity.clone()
        },
    ];
    for other in mismatches {
        let mut tagged = baseline.info().clone();
        other.encode(&mut tagged).unwrap();
        cases.push((tagged, Some("competition")));
    }
    cases
}

#[test]
#[cfg(feature = "desktop")]
fn replay_equipment_preserves_signed_slots_and_unsigned_story_overrides() {
    let metadata = RecordMetadata {
        character_item_id: Some(84),
        ..Default::default()
    };
    let player = json!({"equipment": {
        "character": 0, "kart": 65535, "balloon": -1, "kartPaint": -32768,
        "characterColor": 65536, "aura": -32769,
    }});
    let replay = ReplayEquipment::new(&player, Some(&metadata), None);
    assert_eq!(replay.item("character"), None);
    assert_eq!(replay.character_id(), Some(84));
    assert_eq!(replay.item("kart"), None);
    let story = ReplayEquipment::new(&player, Some(&metadata), Some(0));
    assert!(story.recorded.is_none());
    assert_eq!(story.character_id(), Some(0));
    assert_eq!(story.item("kart"), Some(65535));
    for equipment in [story, replay] {
        assert_eq!(equipment.item("balloon"), Some(65535));
        assert_eq!(equipment.item("kartPaint"), Some(32768));
        assert_eq!(equipment.item("characterColor"), None);
        assert_eq!(equipment.item("aura"), None);
    }
}

#[test]
fn malformed_tagged_identity_is_optional_for_display_but_never_a_legacy_challenge() {
    let temp = TempDir::new("tagged");
    let path = temp.path().join("rival.ksv");
    let identity = competition();
    let mut info = GhostPlayback::from_ksv_bytes(&candidate(&identity, 2000))
        .unwrap()
        .info;
    info["opaqueBlob"] = json!([COMPETITION_TAG, b"{"].concat());
    fs::write(&path, encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
    let replay = GhostPlayback::from_file(&path).unwrap();
    assert!(replay.recorded_metadata().is_none());
    assert!(replay.qualified_selection().is_err());
    let error = identity.import(&path).unwrap_err();
    assert!(error.contains("rival.ksv") && error.contains("invalid competition identity"));
    assert!(identity.admit(&path, &replay, true).is_err());
}

#[test]
fn explicit_import_requires_available_competition_metadata() {
    let temp = TempDir::new("import-identity");
    let path = temp.path().join("rival.ksv");
    for (info, expected) in import_cases() {
        fs::write(&path, encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
        let result = competition().import(&path);
        if let Some(expected) = expected {
            let error = result.unwrap_err();
            assert!(
                error.contains("rival.ksv") && error.contains(expected),
                "{error}"
            );
        } else {
            assert!(result.unwrap().speed().is_none());
        }
    }
}

#[test]
#[ignore = "set OPENKART_TEST_P3563_DATA to a local Data pack"]
fn race_loading_admits_legacy_and_rejects_missing_or_wrong_competition_fields() {
    use crate::{GhostMode, Race, RaceOptions};
    let pack = env::var_os("OPENKART_TEST_P3563_DATA").expect("set OPENKART_TEST_P3563_DATA");
    let temp = TempDir::new("race-import-identity");
    let path = temp.path().join("rival.ksv");
    for (info, expected) in import_cases() {
        fs::write(&path, encode_ksv_bytes(&info, 1500.).unwrap()).unwrap();
        let mut options = RaceOptions::new(3);
        options.ghost = GhostMode::Path(path.clone());
        let race = Race::load_with_options(
            Path::new(&pack),
            "village_R01",
            "dragonSaberX",
            "bazzi",
            options,
        );
        if let Some(expected) = expected {
            let error = race.err().expect("incompatible ghost must fail admission");
            assert!(
                error.contains("rival.ksv") && error.contains(expected),
                "{error}"
            );
        } else {
            let admitted = race.unwrap();
            assert!(admitted.ghost_playback.as_ref().unwrap().speed().is_none());
        }
    }
}

#[test]
fn ghost_sampler_advances_pose_transform_and_wheels_with_elapsed_ms() {
    let playback = synthetic_ksv(
        "village_R01",
        2_000,
        &[
            (0, 0, 0, 0),
            (10, 100, 20, 0),
            (20, 200, 40, 0),
            (30, 300, 60, 0),
        ],
    )
    .unwrap();
    let mut sampler = playback.sampler().unwrap();
    let start = sampler.sample(0.0).unwrap();
    let middle = sampler.sample(1_000.0).unwrap();
    let end = sampler.sample(2_000.0).unwrap();
    assert!(
        start.position[0] < middle.position[0],
        "{start:?} {middle:?}"
    );
    assert!(middle.position[0] < end.position[0], "{middle:?} {end:?}");
    assert_eq!(start.time_ms, 0.0);
    assert_eq!(middle.time_ms, 1_000.0);
    assert_eq!(end.time_ms, 2_000.0);
    for sample in [&start, &middle, &end] {
        assert!(sample.position.iter().all(|v| v.is_finite()));
        assert!(sample.basis.iter().flatten().all(|v| v.is_finite()));
        assert!(sample.velocity.iter().all(|v| v.is_finite()));
        assert!(sample.wheel_steer.is_finite());
        assert!(sample.wheel_spin_speed.is_finite());
        assert!(sample.animation_state < 32);
        assert!(sample.visible);
    }
    let unit = |i: usize, j: usize| -> f64 {
        (0..3)
            .map(|k| middle.basis[i][k] * middle.basis[j][k])
            .sum()
    };
    assert!((unit(0, 0) - 1.0).abs() < 1e-6);
    assert!(unit(1, 0).abs() < 1e-6);
}

#[test]
fn ghost_sampler_rewinds_with_the_legacy_countdown_intact() {
    let replay = synthetic_ksv(
        "village_R01",
        1000,
        &[(0, 0, 0, 0), (70, 100, 0, 0), (80, 200, 0, 0)],
    )
    .unwrap();
    let mut sampler = replay.sampler().unwrap();
    let first = sampler.sample(500.).unwrap();
    assert_eq!((first.time_ms, first.position[0]), (7500., 15.));
    sampler.sample(1000.).unwrap();
    sampler.reset().unwrap();
    assert_eq!(sampler.last_time_ms(), None);
    let again = sampler.sample(500.).unwrap();
    assert_eq!(again.position, first.position);
    assert_eq!(again.velocity, first.velocity);
    assert_eq!(sampler.last_time_ms(), Some(first.time_ms));
}

#[test]
fn ghost_sampler_reset_clears_previous_race_sample_time() {
    let playback = synthetic_ksv(
        "village_R01",
        2_000,
        &[(0, 0, 0, 0), (10, 10, 0, 0), (20, 20, 0, 0)],
    )
    .unwrap();
    let mut sampler = playback.sampler().unwrap();
    sampler.sample(1_500.).unwrap();
    assert_eq!(sampler.last_time_ms(), Some(1_500.));
    sampler.reset().unwrap();
    assert_eq!(sampler.last_time_ms(), None);
    assert_eq!(sampler.sample(0.).unwrap().time_ms, 0.);
}

#[test]
fn invalid_or_missing_ksv_files_fail_loudly() {
    let temp = TempDir::new("invalid");
    let missing = temp.path().join("missing.ksv");
    let err = GhostPlayback::from_file(&missing).unwrap_err();
    assert!(err.contains("missing.ksv"), "{err}");
    let corrupt = temp.path().join("corrupt.ksv");
    fs::write(&corrupt, b"not a ksv file").unwrap();
    let err = GhostPlayback::from_file(&corrupt).unwrap_err();
    assert!(err.contains("corrupt.ksv"), "{err}");
    assert!(err.contains("KSV"), "{err}");
    let err = GhostPlayback::from_ksv_bytes(&[]).unwrap_err();
    assert!(err.contains("shorter than 4 bytes"), "{err}");
    fs::write(&corrupt, [8, 0, 0, 0, 1]).unwrap();
    let err = competition().import(&corrupt).unwrap_err();
    assert!(err.contains("corrupt.ksv") && err.contains("KSV header length 8"));
}

#[test]
fn unfinished_recording_does_not_write_a_best_result() {
    let mut host = openkart_race_engine::HeadlessRaceHost::new();
    let id = host.recording_create(1500.).unwrap();
    for elapsed in [0., 100., 600_000.] {
        host.recording_command(id, 2, &[elapsed, 0., 0., 0., 1., 0., 0., 0., 0.])
            .unwrap();
    }
    assert_eq!(host.recording_command(id, 11, &[]).unwrap(), [0.]);
    let mut session = NativeSession::new(host, 0, 0, 3, [0.; 3], 0, 0, false, Vec::new());
    session.last.finished = true;
    session.last.elapsed_ms = 600_100.;
    let mut best = BestRecorder::new(competition(), "village_R01");
    best.recorder = Some(id);
    assert!(best.finish_and_save(&mut session).unwrap().is_none());
    assert!(session.engine.recording_command(id, 11, &[]).is_err());
}
