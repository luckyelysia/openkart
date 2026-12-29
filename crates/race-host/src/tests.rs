use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA"]
fn p872_external_miss_keeps_embedded_identity_and_baseline_record_policy() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P872_DATA").unwrap());
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let file = dir.path().join("stock.json");
    let load = |model, path: Option<&Path>, records| {
        let mut options = RaceOptions::new(2);
        options.speed = SpeedGrade::L1;
        options.ghost = GhostMode::Best;
        let (pack, _) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
        Race::load_from_pack(
            pack.with_records(records),
            "village_R01",
            model,
            "dao",
            options,
            None,
            path,
            &mut |_| {},
        )
    };
    let rw = || Records::ReadWrite(Some(dir.path().to_owned()));
    let write = |model: &str| {
        let fields =
            openkart_resources::parameters::legacy_stock::p872_fields(232, "practiceR4", 1)?
                .unwrap();
        let values = vec![vec![1.; fields.len()]; 4];
        let stock = serde_json::json!({"fields":fields.keys().collect::<Vec<_>>(), "vehicles":[[232, model, values]]});
        std::fs::write(&file, stock.to_string()).map_err(|e| e.to_string())
    };
    let missing = load("practiceR4", Some(&file), rw()).err().unwrap();
    assert!(missing.contains("cannot read --legacy-stock"), "{missing}");
    std::fs::write(&file, b"{}").map_err(|e| e.to_string())?;
    let invalid = load("practiceR4", Some(&file), rw()).err().unwrap();
    assert!(invalid.contains("invalid --legacy-stock"), "{invalid}");
    write("other")?;
    let embedded = load("practiceR4", None, rw())?;
    let fallback = load("practiceR4", Some(&file), rw())?;
    assert_eq!(fallback.legacy_stock, embedded.legacy_stock);
    let digest = |race| match_rules::MatchRules::solo(race).digest();
    assert_eq!(digest(&fallback), digest(&embedded));
    assert_eq!(fallback.competition.path()?, embedded.competition.path()?);
    assert_eq!(fallback.effective_kart_item_id(), Some(232));
    assert!(fallback.recording_allowed);
    let baseline = load("practice4", Some(&file), rw())?;
    assert_eq!(baseline.stock_source(), "baseline");
    assert_eq!(baseline.ghost.mode, "off");
    assert!(!baseline.recording_allowed);
    write("practiceR4")?;
    let external = load("practiceR4", Some(&file), rw())?;
    assert_eq!(external.legacy_stock.as_ref().unwrap()["mass"], 1.);
    assert_ne!(external.competition.path()?, embedded.competition.path()?);
    let disabled = load("practiceR4", Some(&file), Records::Disabled)?;
    assert_eq!(external.legacy_stock, disabled.legacy_stock);
    assert_eq!(digest(&external), digest(&disabled));
    assert!(!disabled.recording_allowed);
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_exact_selection_matches_the_full_catalog() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let (mut full_pack, full) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
    for (track, kart) in [("village_R01", "dragonSaberX"), ("desert_I01", "cotton6R")] {
        let (mut pack, exact) = RacePack::discover_for_race(
            &data,
            Region::Cn,
            Some([track, kart, "BAZZI"]),
            &mut |_| {},
        )?;
        for (kind, id) in [
            (AssetKind::Track, track),
            (AssetKind::Kart, kart),
            (AssetKind::Character, "bazzi"),
        ] {
            assert_eq!(exact.entries(kind).len(), 1);
            assert_eq!(exact.resolve(kind, id)?, full.resolve(kind, id)?);
            assert_eq!(exact.actor_paint(kind, id), full.actor_paint(kind, id));
        }
        assert_eq!(exact.track_laps(track), full.track_laps(track));
        assert_eq!(exact.speed_grades(), full.speed_grades());
        assert_eq!(exact.default_speed(), full.default_speed());
        assert_eq!(
            pack.registered_kart(kart)?,
            full_pack.registered_kart(kart)?
        );
        assert_eq!(
            pack.prepared.as_mut().unwrap().read_kart(kart)?,
            full_pack.prepared.as_mut().unwrap().read_kart(kart)?
        );
        if kart == "dragonSaberX" {
            let load = |pack, catalog: &Catalog| {
                Race::load_from_pack(
                    pack,
                    track,
                    kart,
                    "bazzi",
                    RaceOptions::new(catalog.default_laps(track)),
                    None,
                    None,
                    &mut |_| {},
                )
            };
            let mut selected = load(pack, &exact)?;
            let (reference, _) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
            let reference = load(reference, &full)?;
            assert!(selected.recording_allowed);
            assert_eq!(selected.recording_allowed, reference.recording_allowed);
            assert_eq!(
                selected.competition.record_metadata(),
                reference.competition.record_metadata()
            );

            let mut client = selected.legacy_mut().unwrap().pack.take_client()?;
            let paints = discovery::PaintTable::load(&mut client);
            client.begin_equipment_reads();
            selected.bootstrap(
                &mut HeadlessRaceHost::new(),
                &mut client,
                selected.legacy().unwrap().visuals.as_ref().unwrap(),
                0,
                true,
                None,
                &mut [(1, [0.; 3])],
            )?;
            // WorldScene requests paints here when mounting player two.
            assert!(std::sync::Arc::ptr_eq(
                &paints,
                &discovery::PaintTable::load(&mut client)
            ));
            assert!(!client
                .end_equipment_reads()
                .iter()
                .any(|p| p.contains("itemtable")));
        }
    }
    let mut client = full_pack.take_client()?;
    let name = full
        .entries(AssetKind::Kart)
        .iter()
        .find(|k| k.id == "dragonSaberX")
        .unwrap()
        .name
        .as_deref()
        .unwrap();
    for query in [name, "dragonSab", "missing"] {
        assert!(Catalog::exact(&mut client, ["village_R01", query, "bazzi"], false)?.is_none());
    }
    Ok(())
}

pub(crate) fn drive_lap(
    session: &mut HeadlessSession,
    mut recorder: Option<&mut host::ghost::BestRecorder>,
) -> Result<(), String> {
    use session::{trace_action, Action, Observation, DISTANCES};
    let mut held = Action::default();
    for tick in 0..12000 {
        let points = session
            .engine
            .sample_ahead(session.session, DISTANCES)
            .map_err(|e| e.to_string())?;
        let obs = Observation::project(&session.last.driving_frame(false, 0), points);
        let next = trace_action(obs, tick);
        let mut edges = [InputEdge::default(); 8];
        let obs = session
            .advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?
            .clone();
        held = next;
        if let Some(recorder) = recorder.as_deref_mut() {
            recorder.arm_before_start(session, &obs)?;
        }
        if obs.finished {
            break;
        }
    }
    assert!(session.last.finished);
    Ok(())
}

#[cfg(unix)]
#[test]
fn qualified_race_records_reload_only_with_matching_physics() -> Result<(), String> {
    let (dir, path) = crate::world_session::content::fixture();
    let root = dir.path().join("records");
    let load = || {
        let source = openkart_content::Collection::open(&path).map_err(|e| e.to_string())?;
        Race::prepare_static(
            &source,
            None,
            None,
            None,
            None,
            RaceOptions {
                ghost: GhostMode::Best,
                ..RaceOptions::new(1)
            },
            Records::ReadWrite(Some(root.clone())),
        )
    };
    let mut race = load()?;
    assert!(race.ghost_playback.is_none());
    let mut recorder = host::ghost::BestRecorder::new(race.competition.clone(), &race.ids[0]);
    let mut session = race.start_headless(race.start_slot())?;
    drive_lap(&mut session, Some(&mut recorder))?;
    let saved = recorder.finish_and_save(&mut session)?.unwrap();
    assert!(saved.new_record && saved.ghost_saved);
    let replay = load()?;
    assert_eq!(replay.current_best_ms, Some(saved.best_time_ms as u32));
    assert!(replay
        .ghost_playback
        .as_ref()
        .unwrap()
        .track()
        .starts_with("ok_"));
    assert_eq!(replay.start_slot(), 1);
    #[cfg(feature = "desktop")]
    let file = replay.competition.path()?;
    #[cfg(feature = "desktop")]
    {
        let source = openkart_content::Collection::open(&path).map_err(|e| e.to_string())?;
        let playback = host::ghost::GhostPlayback::from_file(&file)?;
        for multi in [false, true] {
            let mut info = playback.info().clone();
            if multi {
                for key in ["players", "records"] {
                    let row = info[key][0].clone();
                    info[key].as_array_mut().unwrap().push(row);
                }
            } else {
                info["headerVersion"] = serde_json::json!(8);
                info["recordVersion"] = serde_json::json!(8);
                info["opaqueBlob"] = serde_json::json!(vec![0; 8]);
                info.as_object_mut().unwrap().remove("speed");
                info["players"][0]["equipment"]
                    .as_object_mut()
                    .unwrap()
                    .remove("kartPaint");
            }
            let variant = dir.path().join(if multi { "multi.ksv" } else { "old.ksv" });
            std::fs::write(
                &variant,
                host::ghost::encode_ksv_bytes(&info, playback.ceiling())?,
            )
            .unwrap();
            let sample = host::ghost::GhostPlayback::from_file(&variant)?;
            let tracks = &source.catalog().tracks;
            assert_eq!(sample.overview_track(tracks.keys())?, replay.ids[0]);
            assert!(sample
                .overview_track(tracks.keys().chain(tracks.keys()))
                .is_err());
            assert!(sample.overview_track(std::iter::empty()).is_err());
            assert!(content::replay_inputs(&source, &variant, &sample)
                .err()
                .unwrap()
                .contains("--view overview"));
            let check = Race::prepare_static(
                &source,
                None,
                None,
                None,
                None,
                RaceOptions {
                    ghost: GhostMode::Path(variant.clone()),
                    ..RaceOptions::new(1)
                },
                Records::Disabled,
            );
            assert!(check.is_err());
        }
        assert_eq!(
            content::replay_inputs(&source, &file, &playback)?.ids,
            replay.ids
        );
    }
    // The ghost changes the vacant slot. Compare retries at the same slot.
    let mut solo = race.start_headless(replay.start_slot())?;
    let mut with_ghost = replay.into_headless_session()?;
    for run in [&mut solo, &mut with_ghost] {
        run.advance(0., &[])?;
        run.restart(0.)?;
        drive_lap(run, None)?;
    }
    let finish = solo.last.driving_frame(false, 0);
    assert!(finish.finish_ms.is_some());
    assert_eq!(with_ghost.last.driving_frame(false, 0), finish);
    let physics = path.join("karts/box/physics.json");
    let data = std::fs::read_to_string(&physics)
        .unwrap()
        .replace("6000", "6500");
    std::fs::write(physics, data).unwrap();
    let changed = load()?;
    assert!(changed.current_best_ms.is_none() && changed.ghost_playback.is_none());
    #[cfg(feature = "desktop")]
    {
        let source = openkart_content::Collection::open(&path).map_err(|e| e.to_string())?;
        let playback = host::ghost::GhostPlayback::from_file(&file)?;
        assert!(content::replay_inputs(&source, &file, &playback)
            .err()
            .unwrap()
            .contains("matching physics"));
        assert_eq!(
            playback.overview_track(source.catalog().tracks.keys())?,
            changed.ids[0]
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA with CN tuning row 1170"]
fn selected_socket_reaches_the_countdown() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut race = PreparedRace::load_with_equipment(
        &data,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
        Some(RaceEquipmentSelection {
            kart_item_id: Some(1170),
            factory_abilities: Some(vec![101]),
            ..Default::default()
        }),
    )?
    .0;
    let mut client = race.legacy_mut()?.pack.take_client()?;
    let boot = race.bootstrap(
        &mut HeadlessRaceHost::new(),
        &mut client,
        race.legacy()?.visuals.as_ref().unwrap(),
        0,
        true,
        None,
        &mut [],
    )?;
    assert_eq!(boot.opening_tunes, [101]);
    Ok(())
}

#[test]
#[ignore = "requires a local pack and isolated record storage"]
fn performance_build_completes_a_lap_and_reloads_its_record_and_ghost() -> Result<(), String> {
    use host::ghost::BestRecorder;
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let root = PathBuf::from(std::env::var_os("OPENKART_GHOST_DIR").unwrap())
        .join(format!("equipped-test-{}", std::process::id()));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let track = "village_R01";
    let kart = "dragonSaberX";
    let load = || {
        let (mut pack, _) = RacePack::discover(&data, Region::Cn, &mut |_| {})?;
        let (id, _) = pack.registered_kart(kart)?.ok_or("missing vehicle")?;
        let catalog = pack.equipment_catalog()?;
        let pet = catalog
            .items(EquipmentSlot::FlyingPet)?
            .into_iter()
            .find(|row| row.id != 0)
            .ok_or("missing pet")?
            .id;
        let equipment = RaceEquipmentSelection {
            kart_item_id: Some(id),
            flying_pet_id: Some(EquipmentItem::Id(pet)),
            ..Default::default()
        };
        Race::load_from_pack(
            pack.with_records(Records::ReadWrite(Some(root.clone()))),
            track,
            kart,
            "bazzi",
            RaceOptions {
                ghost: GhostMode::Best,
                ..RaceOptions::new(1)
            },
            Some(equipment),
            None,
            &mut |_| {},
        )
    };
    let mut race = load()?;
    assert!(race.recording_allowed && race.ghost_playback.is_none());
    #[cfg(feature = "desktop")]
    {
        let mut local = load()?;
        assert!(local.desktop_recorder(false).is_some());
        local.add_local_driver(ControlBindings::default())?;
        assert!(local.eligibility.local_multiplayer);
        assert!(!local.recording_allowed && !local.eligibility.qualifies());
        assert!(local.desktop_recorder(false).is_none());
        assert!(local
            .recording_disabled_reason()
            .unwrap()
            .contains("multiplayer"));
        let mut extra = [(1, [0.; 3])];
        let mut client = local.legacy_mut().unwrap().pack.take_client()?;
        let mut field = local.bootstrap_headless(
            0,
            local.legacy().unwrap().visuals.as_ref().unwrap(),
            &mut client,
            &mut extra,
            HeadlessRaceHost::new(),
        )?;
        local.attach_desktop_drivers(
            &mut field.engine,
            field.session,
            field.race,
            &extra,
            field.step_track_scene && field.track_scene_nodes > 0,
        )?;
        field
            .local_drivers
            .push(session::live::DrivingInput::new(ControlBindings::default()));
        let mut recorder = local.desktop_recorder(false);
        drive_lap(&mut field, recorder.as_mut())?;
        session::live::settle(&mut field, &mut local, recorder.as_mut(), &mut None);
        assert!(!local.new_record);
        assert!(local.competition.read_best_record()?.0.is_none());
        assert!(local.competition.load_best()?.is_none());
    }
    let mut recorder = BestRecorder::new(race.competition.clone(), track);
    let mut session = race.start_headless(race.start_slot())?;
    drive_lap(&mut session, Some(&mut recorder))?;
    let settlement = session::Settlement::new(&race, &session.last, false);
    let event = serde_json::to_string(&session::Event::Settled(settlement.clone())).unwrap();
    assert!(event.len() < 2048 && !event.contains("garage"));
    let meta = settlement.race_metadata.unwrap();
    assert!(meta.performance_modified && meta.equipment.as_ref().unwrap().flying_pet_id.is_some());
    let saved = recorder.finish_and_save(&mut session)?.unwrap();
    assert!(saved.new_record && saved.record_written && saved.ghost_saved);
    let reloaded = load()?;
    assert_eq!(reloaded.current_best_ms, Some(saved.best_time_ms as u32));
    assert_eq!(reloaded.current_best_metadata.as_ref(), Some(meta.as_ref()));
    assert_eq!(
        reloaded
            .ghost_playback
            .unwrap()
            .recorded_metadata()
            .as_ref(),
        Some(meta.as_ref())
    );
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())
}

#[test]
fn grid_admission_preserves_general_loaders_and_room_requirements() {
    use SelectionPurpose::*;
    for mode in RaceMode::ALL {
        let mut options = RaceOptions {
            mode,
            ..RaceOptions::new(1)
        };
        for purpose in [Standalone, Training, Room, RoomGrid, Playback] {
            let allowed = match purpose {
                Room | RoomGrid => matches!(
                    mode,
                    RaceMode::SpeedSolo
                        | RaceMode::SpeedTeam
                        | RaceMode::ItemSolo
                        | RaceMode::ItemTeam
                ),
                Playback => mode.supported(),
                _ => true,
            };
            assert_eq!(
                options.normalize(purpose, &Records::Disabled).is_ok(),
                allowed
            );
        }
        for records in [Records::ReadOnly(None), Records::ReadWrite(None)] {
            assert_eq!(
                options.normalize(Standalone, &records).is_ok(),
                mode.supported()
            );
        }
        options.ghost = GhostMode::Best;
        assert_eq!(
            options.normalize(Standalone, &Records::Disabled).is_ok(),
            mode.supported()
        );
        assert_eq!(
            options.normalize(RoomGrid, &Records::Disabled).unwrap_err(),
            "training requires ghost mode off"
        );
    }
}

#[test]
fn training_rejects_playback_before_pack_or_replay_access() {
    for ghost in [GhostMode::Best, GhostMode::Path("missing.ksv".into())] {
        let options = RaceOptions {
            ghost,
            ..RaceOptions::new(1)
        };
        let error = PreparedRace::load(Path::new("missing"), "", "", "", options, Region::Cn)
            .err()
            .unwrap();
        assert_eq!(error, "training requires ghost mode off");
    }
}

#[test]
fn cli_summary_serializes_best_time_new_record_and_loadout_metadata() {
    let summary = Summary {
        ranks: None,
        team_scores: Vec::new(),
        winning_team: None,
        story: None,
        recording: None,
        origin: Default::default(),
        outcome: Outcome::Finished,
        track: "village_R01".into(),
        kart: "dragonSaberX".into(),
        kart_item_id: Some(107),
        character: "bazzi".into(),
        laps: 3,
        completed_laps: 3,
        section: 0,
        ticks: 20,
        elapsed_ms: 12_345,
        best_ms: Some(12_345),
        new_record: true,
        record_notice: None,
        race_metadata: None,
        best_metadata: Some(host::ghost::RecordMetadata {
            kart: "dragonSaberX".into(),
            kart_item_id: Some(107),
            character: "bazzi".into(),
            factory_abilities: vec![11],
            performance_modified: true,
            ..Default::default()
        }),
        position: [0.; 3],
        velocity: [0.; 3],
        distance: 0.,
        speed: "standard".into(),
        era: Era::Peak,
        mode: "time-attack".into(),
        ghost: "off".into(),
        ghost_status: "saved new best record and ghost".into(),
        physics_source: None,
    };
    let bytes = serde_json::to_vec(&summary).unwrap();
    assert!(bytes.len() < 2048);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(value["best_metadata"].get("garage").is_none());
    assert_eq!(value["best_ms"], 12_345);
    assert_eq!(value["new_record"], true);
    assert_eq!(value["best_metadata"]["factoryAbilities"][0], 11);
}

#[test]
fn speed_grade_baselines_increase_forward_accel_across_tiers() {
    let accel = |g: SpeedGrade| g.baseline_json()["forwardAccel"].as_f64().unwrap();
    assert!(accel(SpeedGrade::S0) < accel(SpeedGrade::S1));
    assert!(accel(SpeedGrade::S1) < accel(SpeedGrade::Standard));
    assert!(accel(SpeedGrade::Standard) < accel(SpeedGrade::S2));
    assert!(accel(SpeedGrade::S2) < accel(SpeedGrade::S3));
    assert!(accel(SpeedGrade::Rookie) < accel(SpeedGrade::L3));
    assert!(accel(SpeedGrade::L3) < accel(SpeedGrade::L2));
    assert!(accel(SpeedGrade::L2) < accel(SpeedGrade::L1));
}

#[test]
#[cfg(feature = "desktop")]
fn desktop_options_defaults_preserve_video_settings() {
    let opts = DesktopOptions::new(1280, 720);
    assert_eq!(opts.antialiasing, AntialiasingMode::Off);
    assert!(!opts.boost_blur);
    assert!(!opts.adaptive_fov);
    assert!(opts.z7_head_effect);
    assert_eq!(opts.display_filter, DisplayFilter::Off);
    assert_eq!(opts.audio, AudioConfig::default());
    assert!(opts.audio.bgm_enabled);
    assert!(opts.audio.fx_enabled);
}

#[test]
#[cfg(feature = "desktop")]
fn desktop_options_validate_antialiasing_and_dimension_limits() {
    for mode in [
        AntialiasingMode::Off,
        AntialiasingMode::Fxaa,
        AntialiasingMode::Smaa,
    ] {
        for (width, height) in [(1, 4096), (4096, 1)] {
            let mut options = DesktopOptions::new(width, height);
            options.antialiasing = mode;
            assert_eq!(options.validate(), Ok(()));
        }
    }
    let zero = "window width and height must be greater than zero";
    let large = "window width and height must not exceed 4096 pixels";
    for (width, height, error) in [
        (0, 1, zero),
        (1, 0, zero),
        (4097, 1, large),
        (1, 4097, large),
        (4097, 0, zero),
    ] {
        assert_eq!(
            DesktopOptions::new(width, height).validate().unwrap_err(),
            error
        );
    }
}

#[test]
fn runtime_accepts_smaa_and_ghost_modes_while_rejecting_unwired_multi_racer_modes() {
    assert!(RaceMode::TimeAttack.ensure_supported().is_ok());
    assert!(RaceMode::InfiniteBoost.ensure_supported().is_ok());
    for mode in [
        RaceMode::SpeedSolo,
        RaceMode::SpeedTeam,
        RaceMode::ItemSolo,
        RaceMode::ItemTeam,
    ] {
        let err = mode.ensure_supported().unwrap_err();
        assert!(err.contains(mode.as_str()), "{err}");
        assert!(err.contains("time-attack"), "{err}");
        assert!(err.contains("infinite-boost"), "{err}");
    }
}

// A Bevy App can be restored in place, but a second App cannot be created
// after disposal. Give each independent offscreen item test its own App.
#[cfg(feature = "desktop")]
pub(crate) fn run_item_gpu_test(body: fn() -> Result<(), String>) -> Result<(), String> {
    const CHILD: &str = "OPENKART_ITEM_GPU_TEST";
    let thread = std::thread::current();
    let name = thread.name().ok_or("missing item test name")?;
    if std::env::var(CHILD).as_deref() == Ok(name) {
        return body();
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let result = std::process::Command::new(exe)
        .args(["--ignored", "--exact", name])
        .env(CHILD, name)
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&result.stdout);
    if !result.status.success() || !stdout.contains("test result: ok. 1 passed;") {
        return Err(format!(
            "{name} ({}): {stdout}{}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    Ok(())
}
