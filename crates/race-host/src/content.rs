//! Static content joins the legacy path at the numerical upload boundary.
use super::*;
use host::{
    bootstrap::{
        configure_native_race, upload_collision, upload_driver, upload_route, RoadKey,
        TrackCapabilities,
    },
    engine::call_sim,
    RaceEngine,
};
use openkart_content::{Collection, RaceIdentity, RaceInputs};

pub(super) struct StaticRace {
    pub(super) inputs: RaceInputs,
    #[cfg(feature = "desktop")]
    pub(super) scene: Option<openkart_content::SceneData>,
    #[cfg(feature = "desktop")]
    pub(super) ghost_character: Option<(String, openkart_content::ModelData)>,
    #[cfg(feature = "desktop")]
    pub(super) peers: Vec<openkart_content::SceneData>,
    #[cfg(feature = "desktop")]
    pub(super) projected_grid: Option<Vec<[f64; 3]>>,
    road: [f64; 12],
    pub(super) identity: RaceIdentity,
}

impl StaticRace {
    pub(super) fn grid(&self, slots: &[u8]) -> Result<Vec<[f64; 3]>, String> {
        self.inputs
            .course
            .grid(&self.inputs.vehicle, slots)
            .map_err(|e| e.to_string())
    }

    /// Peer rows omit the focus car. Reconstruct starting order before
    /// checking slot availability and clearance for each actual footprint.
    pub(crate) fn grid_positions(
        &self,
        slots: &[u8],
        focus: usize,
        peers: &[openkart_content::VehicleData],
    ) -> Result<Vec<[f64; 3]>, String> {
        if focus > peers.len() || peers.len() + 1 != slots.len() {
            return Err("Incomplete grid vehicles".into());
        }
        let mut rows = peers.iter().collect::<Vec<_>>();
        rows.insert(focus, &self.inputs.vehicle);
        self.inputs
            .course
            .grid_for(slots, &rows)
            .map_err(|e| e.to_string())
    }
}

fn layout(identity: &RaceIdentity) -> String {
    format!(
        "static-{}-{}",
        openkart_content::storage::hex(&identity.resources),
        openkart_content::storage::hex(&identity.room_rules)
    )
}

fn invalid_selection(message: String) -> openkart_content::Error {
    openkart_content::Error {
        code: "invalid_selection",
        field: "--input".into(),
        message,
    }
}

fn compile(
    collection: &Collection,
    track: Option<&str>,
    kart: Option<&str>,
    character: Option<&str>,
    laps: Option<u32>,
    options: &mut RaceOptions,
) -> Result<(RaceInputs, [f64; 12], RaceIdentity), openkart_content::Error> {
    if options.speed != SpeedGrade::Standard
        || options.era != SpeedGrade::Standard.driving_era(Era::Auto)
    {
        let field = if options.speed != SpeedGrade::Standard {
            "speed"
        } else {
            "era"
        };
        return Err(openkart_content::Error{
            code:"missing_capability",field:field.into(),
            message:"Missing vehicle parameters for requested speed or driving era (available: standard, modern)".into(),
        });
    }
    let mut inputs = collection.prepare(track, kart, character, laps)?;
    options.laps = inputs.laps;
    if let Some(value) = options.mode.equipment_mode().drift_max_gauge_override() {
        inputs.vehicle.values[292] = value;
    }
    let road = RoadKey::default().encode().map_err(invalid_selection)?;
    const { assert!(openkart_content::RaceInputs::TICK_MS == crate::TICK_MS) };
    let identity = inputs.identity(&road, openkart_race_engine::GRID_COUNTDOWN_MS)?;

    Ok((inputs, road, identity))
}

#[cfg(feature = "desktop")]
pub(crate) fn replay_inputs(
    collection: &Collection,
    path: &Path,
    replay: &host::ghost::GhostPlayback,
) -> Result<RaceInputs, String> {
    // Read-only chase still requires one verified driver and matching rules.
    // Only the viewer may suggest a marker-only alternative to the user.
    let chase_error = |reason: String| {
        format!(
            "{reason}. Chase requires one qualified driver and matching physics. \
             Use --view overview for a track marker"
        )
    };
    let ([track, kart, character], mut options) =
        replay.qualified_selection().map_err(chase_error)?;
    options
        .normalize(SelectionPurpose::Playback, &Records::Disabled)
        .map_err(chase_error)?;
    let (inputs, _, identity) = compile(
        collection,
        Some(&track),
        Some(&kart),
        Some(&character),
        Some(options.laps),
        &mut options,
    )
    .map_err(|e| chase_error(e.to_string()))?;
    host::ghost::CompetitionIdentity::new(
        &layout(&identity),
        &track,
        options.speed,
        options.laps,
        options.mode,
    )
    .with_driving_rules(options.era)
    .admit(path, replay, false)
    .map_err(chase_error)?;
    Ok(inputs)
}

impl PreparedRace {
    /// Resolve presentation only for a desktop peer, using the same snapshot as its physics.
    pub fn load_static_driver(
        root: &Path,
        track: &str,
        kart: &str,
        character: &str,
        display: bool,
    ) -> Result<Self, String> {
        let collection = Collection::open(root).map_err(|e| e.to_string())?;
        Self::static_driver(
            &collection,
            track,
            kart,
            character,
            display,
            RaceMode::TimeAttack,
        )
    }

    /// Keep all selections in one admission pass on the same catalog.
    pub fn static_driver(
        collection: &Collection,
        track: &str,
        kart: &str,
        character: &str,
        display: bool,
        mode: RaceMode,
    ) -> Result<Self, String> {
        let race = Race::prepare_static(
            collection,
            Some(track),
            Some(kart),
            Some(character),
            None,
            RaceOptions {
                mode,
                ..RaceOptions::new(1)
            },
            Records::Disabled,
        )?;
        #[cfg(feature = "desktop")]
        let race = if display {
            race.with_content_scene(collection)?
        } else {
            race
        };
        #[cfg(not(feature = "desktop"))]
        if display {
            return Err("Desktop scene support required".into());
        }
        Ok(Self(race, Default::default()))
    }

    /// Verified leaf pins and compiled identity frozen at selection time.
    pub fn content_identity(&self) -> Option<(&[openkart_content::Dependency], RaceIdentity)> {
        self.0.content_identity()
    }

    pub fn load_content(
        root: &Path,
        track: &str,
        kart: &str,
        character: &str,
        laps: Option<u32>,
    ) -> Result<Self, String> {
        Ok(Self(
            Race::load_content(root, track, kart, character, laps)?,
            Default::default(),
        ))
    }
}

impl Race {
    /// Load CPU presentation from the same collection passed to prepare_content.
    /// Headless sessions never call this method.
    pub fn content_scene(
        &self,
        collection: &Collection,
    ) -> Result<openkart_content::SceneData, String> {
        let race = self.content().ok_or("Expected a content race")?;
        collection
            .presentation(&race.inputs)
            .map_err(|e| e.to_string())
    }

    /// Verified leaf pins and compiled identity frozen at selection time.
    pub fn content_identity(&self) -> Option<(&[openkart_content::Dependency], RaceIdentity)> {
        let race = self.content()?;
        Some((&race.inputs.package_pins, race.identity))
    }

    pub fn load_content(
        root: &Path,
        track: &str,
        kart: &str,
        character: &str,
        laps: Option<u32>,
    ) -> Result<Self, String> {
        let collection = Collection::open(root).map_err(|e| e.to_string())?;
        Self::prepare_content(&collection, Some(track), Some(kart), Some(character), laps)
    }

    /// Resolve CLI defaults in the same snapshot used for the numerical inputs.
    pub fn prepare_content(
        collection: &Collection,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
    ) -> Result<Self, String> {
        Self::prepare_static(
            collection,
            track,
            kart,
            character,
            laps,
            RaceOptions::new(1),
            Records::Disabled,
        )
    }

    /// A missing lap override uses the selected course default.
    pub fn prepare_static(
        collection: &Collection,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
        options: RaceOptions,
        records: Records,
    ) -> Result<Self, String> {
        Self::prepare_static_checked(collection, track, kart, character, laps, options, records)
            .map_err(|e| e.to_string())
    }

    pub fn prepare_static_checked(
        collection: &Collection,
        track: Option<&str>,
        kart: Option<&str>,
        character: Option<&str>,
        laps: Option<u32>,
        mut options: RaceOptions,
        records: Records,
    ) -> Result<Self, openkart_content::Error> {
        options
            .normalize(SelectionPurpose::Standalone, &records)
            .map_err(invalid_selection)?;
        let (inputs, road, identity) =
            compile(collection, track, kart, character, laps, &mut options)?;
        let race = Self::assemble(RaceBuild {
            explicit_playback: options.explicit_playback().map_err(invalid_selection)?,
            ids: inputs.ids.clone(),
            layout: layout(&identity),
            record_metadata: host::ghost::RecordMetadata {
                kart: inputs.ids[1].clone(),
                character: inputs.ids[2].clone(),
                ..Default::default()
            },
            options,
            records,
            training: false,
            external_route: false,
            legacy_stock: None,
            p872_baseline: false,
            equipment: None,
            cosmetics: Default::default(),
            loadout: Default::default(),
            source: RaceSource::Content(Box::new(StaticRace {
                inputs,
                #[cfg(feature = "desktop")]
                scene: None,
                #[cfg(feature = "desktop")]
                ghost_character: None,
                #[cfg(feature = "desktop")]
                peers: Vec::new(),
                #[cfg(feature = "desktop")]
                projected_grid: None,
                road,
                identity,
            })),
        })
        .map_err(invalid_selection)?;
        if let Some(replay) = &race.ghost_playback {
            let ([_, _, character], _) = replay.qualified_selection().map_err(invalid_selection)?;
            if !collection.catalog().characters.contains_key(&character) {
                return Err(invalid_selection(
                    "Missing recorded character in the local catalog".into(),
                ));
            }
        }
        Ok(race)
    }

    /// Bind presentation while the caller still owns the preparation snapshot.
    #[cfg(feature = "desktop")]
    pub fn with_content_scene(self, collection: &Collection) -> Result<Self, String> {
        self.bind_scene(collection).map_err(|e| e.to_string())
    }

    #[cfg(feature = "desktop")]
    pub fn bind_scene(mut self, collection: &Collection) -> Result<Self, openkart_content::Error> {
        let RaceSource::Content(c) = &mut self.source else {
            return Err(openkart_content::Error {
                code: "invalid_selection",
                field: "--content".into(),
                message: "Expected content race".into(),
            });
        };
        let scene = collection.presentation(&c.inputs)?;
        scene.check_generation(&c.inputs)?;
        if let Some(replay) = &self.ghost_playback {
            let ([_, _, character], _) = replay.qualified_selection().map_err(invalid_selection)?;
            if character != c.inputs.ids[2] {
                let model = collection.model(openkart_content::Kind::Character, &character)?;
                c.ghost_character = Some((character, model));
            }
        }
        c.scene = Some(scene);
        Ok(self)
    }

    pub fn check_content(&self) -> Result<(&[String; 3], u32), String> {
        let c = self.content().ok_or("Expected content race")?;
        c.grid(&[self.start_slot()])?;
        Ok(self.selection())
    }
}

impl StaticRace {
    pub(super) fn lines(&self) -> Vec<Vec<[f64; 3]>> {
        let c = &self.inputs.course;
        c.sections
            .iter()
            .map(|row| {
                let start = row[1] as usize;
                c.frames[start..start + row[2] as usize]
                    .iter()
                    .map(|v| [v[0], v[1], v[2]])
                    .collect()
            })
            .collect()
    }

    pub(super) fn start_on<E: RaceEngine>(
        &self,
        mut host: E,
        lifecycle: &Race,
        slot: u8,
        extra: &mut [(u8, [f64; 3])],
    ) -> Result<NativeSession<E>, String> {
        let slots = Race::grid_slots(slot, extra);
        #[cfg(feature = "desktop")]
        let positions = match &self.projected_grid {
            Some(positions) if positions.len() == slots.len() => positions.clone(),
            Some(_) => return Err("Mismatched projected grid".into()),
            None => self.grid(&slots)?,
        };
        #[cfg(not(feature = "desktop"))]
        let positions = self.grid(&slots)?;

        let session = host.simulation_begin().map_err(|e| e.to_string())?;
        let race = match self.upload(&mut host, session, positions[0], lifecycle) {
            Ok(race) => race,
            Err(e) => {
                let _ = host.simulation_end(session);
                return Err(e);
            }
        };
        let mut native = NativeSession::new(
            host,
            session,
            race,
            self.inputs.laps,
            positions[0],
            0,
            0,
            false,
            vec![],
        );
        if let Err(e) = native.begin() {
            let _ = native.try_end();
            return Err(e);
        }
        for ((_, p), pos) in extra.iter_mut().zip(&positions[1..]) {
            *p = *pos;
        }
        Ok(native)
    }

    fn upload(
        &self,
        engine: &mut impl RaceEngine,
        session: u32,
        position: [f64; 3],
        lifecycle: &Race,
    ) -> Result<u32, String> {
        let c = &self.inputs.course;
        let v = &self.inputs.vehicle;
        let n = c.triangles.len();
        upload_collision(
            engine,
            session,
            n,
            n,
            1,
            0,
            c.triangles.as_flattened(),
            c.descriptors.as_flattened(),
            &self.road,
        )?;
        upload_route(
            engine,
            session,
            c.sections.len(),
            c.gates.len(),
            0,
            0,
            c.sections.as_flattened(),
            c.frames.as_flattened(),
            c.gates.as_flattened(),
            c.edges.as_flattened(),
        )?;
        let mut route = [0.; 128];
        route[120..125].copy_from_slice(&c.route);
        engine
            .simulation_write(session, 3, 5, 0, 0, &route)
            .map_err(|e| e.to_string())?;
        call_sim(engine, session, "track_prepare_prefixes", &[])?;
        // Query 5 invokes the shared projection and seeds all nine actor words.
        // Roster attachment invokes the same seed_actor for each extra position.
        engine
            .simulation_write(session, 3, 5, 0, 1, &position)
            .map_err(|e| e.to_string())?;
        call_sim(engine, session, "track_query", &[5., 0.])?;
        let mut values = v.values;
        values[..3].copy_from_slice(&position);
        values[9..18].copy_from_slice(&c.basis);
        let restore_opposite = v.profile == openkart_content::DrivingProfile::Standard2;
        let race = upload_driver(
            engine,
            session,
            &values,
            &v.flags,
            lifecycle.previous_best_ms.as_slice(),
            true, // no authored introduction
            restore_opposite,
            !lifecycle.recording_allowed,
        )?;
        configure_native_race(
            engine,
            session,
            race,
            &v.packet,
            v.slots,
            TrackCapabilities {
                course_mode: Default::default(),
                surfaces: &[String::new()],
                section_surfaces: &vec![String::new(); c.sections.len()],
                moving_road_id: None,
                rail_capture_distance: None,
                events: &[],
            },
        )?;
        Ok(race)
    }
}

#[cfg(all(test, unix))]
#[test]
fn static_selection_checks_mode_before_capabilities_and_ghost_files() {
    let (_dir, path) = crate::world_session::content::fixture();
    let source = Collection::open(&path).unwrap();
    let mut options = RaceOptions {
        mode: RaceMode::SpeedTeam,
        speed: SpeedGrade::S1,
        ghost: GhostMode::Path(path.join("missing.ksv")),
        ..RaceOptions::new(1)
    };
    let check = |options| {
        Race::prepare_static_checked(&source, None, None, None, None, options, Records::Disabled)
    };
    let err = check(options.clone()).err().unwrap();
    assert_eq!(
        (err.code, err.field.as_str()),
        ("invalid_selection", "--input")
    );
    assert!(err.message.contains("speed-team"));
    options.mode = RaceMode::TimeAttack;
    let err = check(options.clone()).err().unwrap();
    assert_eq!(
        (err.code, err.field.as_str()),
        ("missing_capability", "speed")
    );
    options.speed = SpeedGrade::Standard;
    options.era = Era::Origin;
    let err = check(options).err().unwrap();
    assert_eq!(
        (err.code, err.field.as_str()),
        ("missing_capability", "era")
    );
}

#[cfg(all(test, unix))]
#[test]
fn grid_rejects_incomplete_rows_and_invalid_slots() -> Result<(), String> {
    let (_dir, path) = crate::world_session::content::fixture();
    let race = Race::load_content(&path, "ring", "box", "pilot", None)?;
    let grid = race.content().unwrap();
    for (slots, focus) in [(&[0][..], 1), (&[0, 1][..], 0), (&[][..], 0)] {
        assert_eq!(
            grid.grid_positions(slots, focus, &[]),
            Err("Incomplete grid vehicles".into())
        );
    }
    assert!(grid
        .grid(&[0, 0])
        .unwrap_err()
        .contains("footprints overlap"));
    let missing = grid.grid(&[8]).unwrap_err();
    assert!(missing.contains("Missing grid slot 8"));
    assert_eq!(grid.grid_positions(&[8], 0, &[]), Err(missing));
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn grid_checks_the_footprint_at_the_actual_focus_slot() -> Result<(), String> {
    let (_dir, path) = crate::world_session::content::fixture();
    let source = Collection::open(&path).unwrap();
    let mut race = Race::prepare_content(&source, None, None, None, None)?;
    let RaceSource::Content(grid) = &mut race.source else {
        unreachable!()
    };
    // Slot 1 is one metre from the edge. Only the narrower focus kart fits.
    grid.inputs.course.slots[1][2] = -71.;
    let mut peer = source.prepare(None, None, None, None).unwrap().vehicle;
    peer.values[257] = 1.; // half width in metres
    let peers = [peer];
    assert_eq!(
        grid.grid_positions(&[0, 1], 1, &peers)?,
        grid.grid(&[0, 1])?
    );
    assert!(grid
        .grid_positions(&[0, 1], 0, &peers)
        .unwrap_err()
        .contains("insufficient gate margin"));
    Ok(())
}

#[cfg(all(test, unix, feature = "desktop"))]
#[test]
fn projected_grid_must_cover_every_requested_slot() -> Result<(), String> {
    let (_dir, path) = crate::world_session::content::fixture();
    let mut race = PreparedRace::load_content(&path, "ring", "box", "pilot", None)?;
    let RaceSource::Content(grid) = &mut race.0.source else {
        unreachable!()
    };
    grid.projected_grid = Some(grid.grid(&[0])?);
    let mut extra = [(1, [0.; 3])];
    let err = race.session_for_grid(0, &mut extra).err().unwrap();
    assert_eq!(err, "Mismatched projected grid");
    assert_eq!(extra, [(1, [0.; 3])]);
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn static_driver_preserves_admission_errors_and_display_policy() -> Result<(), String> {
    let (_dir, path) = crate::world_session::content::fixture();
    let load =
        |kart, display| PreparedRace::load_static_driver(&path, "ring", kart, "pilot", display);
    let err = load("missing", true).err().unwrap();
    assert!(err.starts_with("missing_asset --kart:"), "{err}");
    let driver = load("box", false)?;
    assert_eq!(driver.0.mode, RaceMode::TimeAttack);
    driver.0.check_content()?;
    #[cfg(not(feature = "desktop"))]
    assert_eq!(
        load("box", true).err().unwrap(),
        "Desktop scene support required"
    );
    #[cfg(feature = "desktop")]
    {
        assert!(driver.0.content().unwrap().scene.is_none());
        assert!(load("box", true)?.0.content().unwrap().scene.is_some());
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn content_scene_requires_the_preparation_snapshot() -> Result<(), String> {
    let (_dir, path) = crate::world_session::content::fixture();
    let source = Collection::open(&path).unwrap();
    let race = Race::prepare_content(&source, None, None, None, Some(3))?;
    let (ids, laps) = race.check_content()?;
    assert_eq!(laps, 3);
    assert_eq!(&race.content_scene(&source)?.ids, ids);
    let reopened = Collection::open(&path).unwrap();
    let err = race.content_scene(&reopened).err().unwrap();
    assert!(err.starts_with("stale_revision"), "{err}");
    Ok(())
}
