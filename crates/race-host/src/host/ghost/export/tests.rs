use super::super::{CompetitionIdentity, FrameObservation, GhostPlayback, RaceMode, SpeedGrade};
use super::*;

#[test]
fn standalone_export_never_replaces() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("test.ksv");
    assert_eq!(export_new(&path, b"first"), ExportOutcome::Saved);
    assert_eq!(export_new(&path, b"next"), ExportOutcome::Exists);
    assert_eq!(fs::read(path).unwrap(), b"first");
}

fn export_stamps(last_time: usize) -> Vec<f64> {
    let mut stamps = Vec::with_capacity((last_time + 1) * 9);
    for time in 0..=last_time {
        stamps.extend_from_slice(&[time as f64, 0., 0., 0., 10000., 0., 0., 0., 0.]);
    }
    stamps
}

fn export_test_competition() -> CompetitionIdentity {
    CompetitionIdentity::new(
        "p3553",
        "village_R01",
        SpeedGrade::Standard,
        3,
        RaceMode::TimeAttack,
    )
}

#[test]
fn export_case_probe_uses_the_export_directory_and_leaves_it_empty() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("123");
    assert!(probe_export_case(&dir).is_err());
    assert!(folds_export_case(&dir));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("lower"), []).unwrap();
    let insensitive = dir.join("LOWER").try_exists().unwrap();
    fs::remove_file(dir.join("lower")).unwrap();
    assert_eq!(probe_export_case(&dir).unwrap(), insensitive);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn explicit_export_reserves_case_aliases_on_case_insensitive_volumes() {
    for name in ["BEST.JSON", "Best.Ksv", "BEST.LOCK"] {
        let temp = tempfile::tempdir().unwrap();
        let identity = export_test_competition().with_root(Some(temp.path().into()));
        let best = identity.path().unwrap();
        let parent = best.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        let target = parent.join(name);
        let probe = parent.join("probe");
        fs::write(&probe, []).unwrap();
        let insensitive = parent.join("PROBE").exists();
        fs::remove_file(probe).unwrap();
        if !insensitive {
            #[cfg(target_os = "linux")]
            assert!(!conflicts_with_best(&target, &best));
            continue;
        }
        assert_reserved_export(
            identity,
            &target,
            ExportOutcome::WriteFailed(io::ErrorKind::InvalidInput),
        );
        assert!(target.symlink_metadata().is_err());
        assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
    }
}

fn assert_reserved_export(identity: CompetitionIdentity, target: &Path, expected: ExportOutcome) {
    let mut recorder = BestRecorder::new(identity, "village_R01");
    recorder.recorder = Some(42);
    let last = FrameObservation {
        finished: true,
        elapsed_ms: 500.,
        ..Default::default()
    };
    let result = recorder.finish_with(&last, Some(target), true, |_, op| match op {
        11 => Ok(vec![1., 400.]),
        5 => Ok(export_stamps(3)),
        8 => Ok(vec![]),
        _ => panic!("unexpected recording command {op}"),
    });
    assert_eq!(result.export, Some(expected));
    assert!(result.best.is_err());
}

#[test]
#[cfg(unix)]
fn explicit_export_reserves_dangling_best_destinations() {
    use std::os::unix::fs::symlink;

    for ext in ["json", "ksv", "lock"] {
        for absolute in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let identity = export_test_competition().with_root(Some(temp.path().into()));
            let managed = identity.path().unwrap().with_extension(ext);
            let parent = managed.parent().unwrap();
            fs::create_dir_all(parent).unwrap();
            let target = if absolute { temp.path() } else { parent }.join("out.ksv");
            let link = if absolute {
                target.as_path()
            } else {
                Path::new("out.ksv")
            };
            symlink(link, &managed).unwrap();
            assert_reserved_export(
                identity,
                &target,
                ExportOutcome::WriteFailed(io::ErrorKind::InvalidInput),
            );
            assert!(target.symlink_metadata().is_err());
            assert_eq!(fs::read_link(&managed).unwrap(), link);
            assert_eq!(fs::read_dir(parent).unwrap().count(), 1);
        }
    }
}

#[test]
#[cfg(unix)]
fn explicit_export_preserves_dangling_target_and_bounds_link_loops() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let identity = export_test_competition().with_root(Some(temp.path().into()));
    let best = identity.path().unwrap();
    let parent = best.parent().unwrap();
    let root_alias = temp.path().join("root");
    symlink(temp.path(), &root_alias).unwrap();
    let target = temp.path().join("out.ksv");
    let alias = temp.path().join("alias.ksv");
    symlink(&alias, &target).unwrap();
    symlink(identity.path_in(&root_alias).unwrap(), &alias).unwrap();
    assert_reserved_export(identity, &target, ExportOutcome::Exists);
    assert_eq!(fs::read_link(&target).unwrap(), alias);
    assert!(!parent.exists());

    fs::create_dir_all(parent).unwrap();
    symlink(&target, &best).unwrap();
    assert!(!conflicts_with_best(
        &temp.path().join("unrelated.ksv"),
        &best
    ));
    assert!(conflicts_with_best(&target, &best));
}

#[test]
fn explicit_export_finish_matrix_with_and_without_personal_bests() {
    use ExportOutcome::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Target {
        Existing,
        Absent,
        NoSamples,
        #[cfg(unix)]
        AliasedParent,
        #[cfg(unix)]
        AliasedFile,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Command11,
        InvalidFinish,
        Command5,
        Status0,
        Status2,
        Short,
        BadStamp,
        ExistingFile,
        MissingParent,
        BrokenBestRoot,
        BestTarget(&'static str, Target),
        Success,
    }

    let last = FrameObservation {
        finished: true,
        elapsed_ms: 500.,
        ..Default::default()
    };
    for pb in [false, true] {
        let (vacant, vacant_status) = if pb {
            (WriteFailed(io::ErrorKind::InvalidInput), "writeFailed")
        } else {
            (Saved, "saved")
        };
        let managed = ["ksv", "json", "lock"].into_iter().flat_map(|ext| {
            let target = |kind| Case::BestTarget(ext, kind);
            [
                (target(Target::Existing), Exists, "exists"),
                (target(Target::Absent), vacant, vacant_status),
                (target(Target::NoSamples), NoSamples, "noSamples"),
                #[cfg(unix)]
                (target(Target::AliasedParent), vacant, vacant_status),
                #[cfg(unix)]
                (target(Target::AliasedFile), Exists, "exists"),
            ]
        });
        for (case, expected, status) in [
            (Case::Command11, FinishFailed, "encodeFailed"),
            (Case::InvalidFinish, FinishFailed, "encodeFailed"),
            (Case::Command5, ExportFailed, "encodeFailed"),
            (Case::Status0, Unfinished, "unfinished"),
            (Case::Status2, NoSamples, "noSamples"),
            (Case::Short, NoSamples, "noSamples"),
            (Case::BadStamp, EncodeFailed, "encodeFailed"),
            (Case::ExistingFile, Exists, "exists"),
            (
                Case::MissingParent,
                WriteFailed(io::ErrorKind::NotFound),
                "writeFailed",
            ),
            (Case::BrokenBestRoot, Saved, "saved"),
            (Case::Success, Saved, "saved"),
        ]
        .into_iter()
        .chain(managed)
        {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("pb");
            let identity = export_test_competition().with_root(Some(root.clone()));
            let mut path = temp.path().join("out.ksv");
            match case {
                Case::ExistingFile => fs::write(&path, b"original").unwrap(),
                Case::MissingParent => path = temp.path().join("missing/out.ksv"),
                Case::BrokenBestRoot => fs::write(&root, b"blocked").unwrap(),
                Case::BestTarget(ext, kind) => {
                    let target = identity.path().unwrap().with_extension(ext);
                    let parent = target.parent().unwrap();
                    fs::create_dir_all(parent).unwrap();
                    path = target.clone();
                    match kind {
                        Target::Existing => fs::write(&target, b"original").unwrap(),
                        Target::Absent | Target::NoSamples => {}
                        #[cfg(unix)]
                        Target::AliasedParent => {
                            let alias = temp.path().join("alias");
                            std::os::unix::fs::symlink(parent, &alias).unwrap();
                            path = alias.join(target.file_name().unwrap());
                        }
                        #[cfg(unix)]
                        Target::AliasedFile => {
                            fs::write(&target, b"original").unwrap();
                            path = temp.path().join("alias.ksv");
                            std::os::unix::fs::symlink(&target, &path).unwrap();
                        }
                    }
                }
                _ => {}
            }
            let mut recorder = BestRecorder::new(identity.clone(), "village_R01");
            recorder.recorder = Some(42);
            let mut commands = Vec::new();
            let result = recorder.finish_with(&last, Some(&path), pb, |id, op| {
                assert_eq!(id, 42);
                commands.push(op);
                match (op, case) {
                    (11, Case::Command11) | (5, Case::Command5) => {
                        Err("private/engine/path".into())
                    }
                    (11, Case::InvalidFinish) => Ok(vec![1., f64::NAN]),
                    (11, Case::Status0) => Ok(vec![0.]),
                    (11, Case::Status2 | Case::BestTarget(_, Target::NoSamples)) => Ok(vec![2.]),
                    (11, _) => Ok(vec![1., 400.]),
                    (5, Case::Short) => Ok(vec![0.; 17]),
                    (5, Case::BadStamp) => Ok(vec![-1.; 18]),
                    (5, _) => Ok(export_stamps(3)),
                    (8, _) => Ok(vec![]),
                    _ => panic!("unexpected recording command {op}"),
                }
            });
            let context = format!("{case:?}, pb={pb}");
            assert!(!recorder.is_recording(), "{context}");
            let calls: &[u32] = match case {
                Case::Command11
                | Case::InvalidFinish
                | Case::Status0
                | Case::Status2
                | Case::BestTarget(_, Target::NoSamples) => &[11, 8],
                _ => &[11, 5, 8],
            };
            assert_eq!(commands, calls, "{context}");
            assert_eq!(result.export, Some(expected), "{context}");
            assert_eq!(result.export.unwrap().status(), status, "{context}");
            match expected {
                Saved => assert_eq!(
                    fs::read(&path).unwrap(),
                    recorder.encoded(400, &export_stamps(3)).unwrap()
                ),
                Exists => assert_eq!(fs::read(&path).unwrap(), b"original"),
                _ => assert!(!path.exists(), "{context}"),
            }
            assert!(!format!("{:?}", result.best).contains("private/engine/path"));
            if let Case::BestTarget(..) = case {
                if pb {
                    assert!(result.best.is_err(), "{context}");
                } else {
                    assert_eq!(result.best.unwrap(), None, "{context}");
                }
                let best = identity.path().unwrap();
                assert_eq!(
                    fs::read_dir(best.parent().unwrap()).unwrap().count(),
                    usize::from(matches!(expected, Exists | Saved)),
                    "{context}"
                );
            } else if !pb || case == Case::Status0 {
                assert_eq!(result.best.unwrap(), None, "{context}");
                assert!(
                    !identity.path().unwrap().with_extension("lock").exists(),
                    "{context}"
                );
            } else if matches!(
                case,
                Case::Command11 | Case::InvalidFinish | Case::BrokenBestRoot
            ) {
                assert!(result.best.is_err(), "{context}");
                assert!(!root.is_dir(), "{context}");
            } else {
                let saved = result.best.unwrap().unwrap();
                let time = if case == Case::Status2 { 500 } else { 400 };
                assert!(saved.record_written && saved.new_record, "{context}");
                assert_eq!(saved.best_time_ms, time, "{context}");
                assert!(saved.path.with_extension("json").is_file(), "{context}");
                let playable = matches!(expected, Saved | Exists | WriteFailed(_));
                assert_eq!(saved.ghost_saved, playable, "{context}");
                assert_eq!(saved.ghost_error.is_none(), playable, "{context}");
                assert_eq!(
                    identity.load_best().unwrap().is_some(),
                    playable,
                    "{context}"
                );
            }
        }
    }
}

#[test]
fn long_export_last_nonnegative_i16_timestamp_round_trips() {
    let recorder = BestRecorder::new(export_test_competition(), "village_R01");
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("long.ksv");
    let stamps = export_stamps(i16::MAX as usize);

    assert_eq!(
        export_recording_new(&recorder, &path, 3_276_700, &stamps, false).unwrap(),
        ExportOutcome::Saved
    );
    let playback = GhostPlayback::from_file(&path).unwrap();
    let words = playback.flat_words();
    assert_eq!(words[words.len() - 9], i16::MAX as f64);
    assert_eq!(playback.samples(), i16::MAX as usize + 1);
}

#[test]
fn long_export_rejects_first_unreadable_timestamp_without_creating_file() {
    let recorder = BestRecorder::new(export_test_competition(), "village_R01");
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("overflow.ksv");
    let stamps = export_stamps(i16::MAX as usize + 1);

    let error = export_recording_new(&recorder, &path, 3_276_800, &stamps, false).unwrap_err();
    assert!(error.contains("non-negative i16 range"), "{error}");
    assert!(!path.exists());

    let existing = root.path().join("existing.ksv");
    fs::write(&existing, b"prior valid file").unwrap();
    let error = export_recording_new(&recorder, &existing, 3_276_800, &stamps, false).unwrap_err();
    assert!(error.contains("non-negative i16 range"), "{error}");
    assert_eq!(fs::read(existing).unwrap(), b"prior valid file");
}

#[test]
fn explicit_export_preserves_bytes_order_and_existing_file() {
    let recorder = BestRecorder::new(export_test_competition(), "village_R01");
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("normal.ksv");
    let stamps = export_stamps(3);
    let expected = recorder.encoded(400, &stamps).unwrap();

    assert_eq!(
        export_recording_new(&recorder, &path, 400, &stamps, false).unwrap(),
        ExportOutcome::Saved
    );
    assert_eq!(fs::read(&path).unwrap(), expected);
    GhostPlayback::from_file(&path).unwrap();
    assert_eq!(
        export_recording_new(&recorder, &path, 400, &stamps, false).unwrap(),
        ExportOutcome::Exists
    );
    assert_eq!(fs::read(&path).unwrap(), expected);

    let descending = [
        0., 0., 0., 0., 10000., 0., 0., 0., 0., 2., 0., 0., 0., 10000., 0., 0., 0., 0., 1., 0., 0.,
        0., 10000., 0., 0., 0., 0.,
    ];
    let error = export_recording_new(
        &recorder,
        &root.path().join("descending.ksv"),
        400,
        &descending,
        false,
    )
    .unwrap_err();
    assert!(error.contains("playback order"), "{error}");
}

#[test]
fn timestamp_overflow_does_not_block_personal_best_record() {
    let identity = export_test_competition();
    let root = tempfile::tempdir().unwrap();
    let recorder = BestRecorder::new(identity.clone(), "village_R01");
    let ghost_path = identity.path_in(root.path()).unwrap();
    fs::create_dir_all(ghost_path.parent().unwrap()).unwrap();
    let old_ghost = recorder
        .encoded(
            7_000,
            &[
                0., 0., 0., 0., 10000., 0., 0., 0., 0., 70., 70., 0., 0., 10000., 0., 0., 0., 0.,
            ],
        )
        .unwrap();
    fs::write(&ghost_path, &old_ghost).unwrap();
    let stamps = [
        65536., 0., 0., 0., 10000., 0., 0., 0., 0., 65537., 0., 0., 0., 10000., 0., 0., 0., 0.,
    ];

    let saved = recorder
        .save_in(root.path(), 6_000, Ok(stamps.to_vec()))
        .unwrap();

    assert!(saved.record_written);
    assert!(saved.new_record);
    assert!(!saved.ghost_saved);
    assert!(saved
        .ghost_error
        .as_deref()
        .is_some_and(|error| error.contains("non-negative i16 range")));
    assert_eq!(fs::read(ghost_path).unwrap(), old_ghost);
    assert_eq!(
        identity
            .load_best_record_in(root.path())
            .unwrap()
            .unwrap()
            .best_time_ms,
        6_000
    );
}
