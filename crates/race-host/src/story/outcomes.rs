//! Pack-backed integration checks. Button retries drive physics directly.
//! The other outcome probes script input observations.
//! The session, level data, opponents, item updates and verdict are production code.
use super::*;
use crate::{
    AssetKind, Catalog, EquipmentItem, HeadlessSession, Race, RaceEquipmentSelection, RaceOptions,
    Records, TICK_MS,
};
use std::collections::BTreeMap;

const CASES: &[(&str, &str, &str)] = &[
    ("chapter1:1:0", "TimeAttack", "finishLine"),
    ("chapter1:3:0", "Shadow", "finishLine"),
    ("chapter_olympos:9:0", "Shadow", "finishLine"),
    ("chapter1:7:0", "Delivery", "finishLine"),
    ("chapter1:8:0", "Tracing", "overtook"),
    ("chapter1:11:0", "KnockOut", "survived"),
    ("chapter1:12:0", "CheckpointTimeAttack", "finishLine"),
    ("chapter2:2:0", "CheckpointMaxSpeed", "allSpeedGates"),
    ("chapter2:3:0", "AiKart", "finishLine"),
    ("chapter4:6:0", "Escape", "escaped"),
    ("chapter_NewChina2:8:0", "AiKart", "finishLine"),
    ("chapter_black1:20:0", "ItemAttack", "finishLine"),
    ("chapter_black3:6:0", "StayZone", "heldZone"),
    ("chapter_fengshen:3:0", "ItemAttackCheckPoint", "finishLine"),
    ("extra1:11:0", "CheckpointTimeAttack", "finishLine"),
    (
        "chapter_fengshen2:6:0",
        "CheckpointTimeAttack",
        "finishLine",
    ),
    (
        "chapter_fengshen:9:0",
        "CheckpointMaxSpeed",
        "allSpeedGates",
    ),
    ("chapter_maple:8:0", "StayZone", "heldZone"),
    // Remaining historical losses, deduplicated against the representatives.
    ("Castle_Episode2:3:0", "CheckpointTimeAttack", "finishLine"),
    ("Castle_Episode3:6:0", "CheckpointMaxSpeed", "allSpeedGates"),
    ("chapter_1920y:1:0", "TimeAttack", "finishLine"),
    ("chapter_black2:9:0", "ItemAttack", "finishLine"),
    ("chapter_tomb:15:0", "ItemAttackCheckPoint", "finishLine"),
    ("chapter_maple:19:0", "ItemAttackCheckPoint", "finishLine"),
    (
        "chapter_fengshen2:12:0",
        "ItemAttackCheckPoint",
        "finishLine",
    ),
    ("Castle_Episode1:1:0", "Tracing", "overtook"),
    ("chapter_black2:1:0", "Shadow", "finishLine"),
    ("chapter_fengshen2:1:0", "Tracing", "overtook"),
    ("chapter_northeu:1:0", "Escape", "escaped"),
    ("chapter_world2:1:0", "Tracing", "overtook"),
    ("mecha_3:1:0", "Escape", "escaped"),
    ("Castle_Episode3:4:0", "Escape", "escaped"),
    ("Castle_Episode4:2:0", "TimeAttack", "finishLine"),
    ("chapter_beach:22:0", "Shadow", "finishLine"),
    ("chapter_black2:8:0", "TimeAttack", "finishLine"),
    ("chapter_sword:10:0", "Shadow", "finishLine"),
    ("chapter_themePark:4:0", "TimeAttack", "finishLine"),
    ("chapter_wkc:3:0", "Shadow", "finishLine"),
    ("mecha_1:5:0", "TimeAttack", "finishLine"),
    ("mecha_2:1:0", "TimeAttack", "finishLine"),
    ("mecha_3:6:0", "TimeAttack", "finishLine"),
    ("chapter_black2:17:0", "CheckpointMaxSpeed", "allSpeedGates"),
    ("chapter_flowerBazzi:1:0", "TimeAttack", "finishLine"),
    ("chapter_nemoBlock:5:0", "TimeAttack", "finishLine"),
    ("chapter_tomb:6:0", "Delivery", "finishLine"),
];

fn load(
    mut pack: RacePack,
    catalog: &Catalog,
    id: &str,
    fixture_for: Option<&str>,
) -> Result<Race, String> {
    let mut m = pack.story_mission(id)?;
    if let Some(missing) = fixture_for {
        assert_eq!(m.track, missing);
        // Test-only stand-in for geometry. Keep the original mission data,
        // opponent recording, vehicles and rules. Never count as a real start.
        if catalog.resolve(AssetKind::Track, missing).is_err() {
            m.track = "village_R01".into();
        }
    }
    assemble(pack, catalog, m)
}

fn assemble(mut pack: RacePack, catalog: &Catalog, mut m: Mission) -> Result<Race, String> {
    assert_eq!(m.resolve_track(catalog)?, m.track);
    let mut equipment = RaceEquipmentSelection {
        kart_item_id: m.kart,
        character_id: m.character.map(EquipmentItem::Id),
        ..Default::default()
    };
    let kart = match m.kart {
        Some(k) => catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(k))?,
        None => catalog.resolve(AssetKind::Kart, "cotton_9th")?,
    };
    let actor = match &equipment.character_id {
        Some(c) => catalog.resolve_item(AssetKind::Character, c)?,
        None => catalog.resolve(AssetKind::Character, "dao")?,
    };
    pack.prepare_story_loadout(&mut m, &kart, &mut equipment)?;
    let options = RaceOptions {
        speed: m.resolve_speed(catalog, None)?,
        ..RaceOptions::new(m.laps)
    };
    m.load_race(
        pack.for_story_sweep().with_records(Records::Disabled),
        &kart,
        &actor,
        options,
        equipment,
        None,
        &mut |_| {},
    )
}

#[test]
#[ignore = "requires the P2626 CN client pack"]
fn story_p2626_fixed_stock_starts_without_admitting_garage_builds() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let id = "chapter_sword:1:0";
    let mut mission = pack.story_mission(id)?;
    let fixed = mission.kart.unwrap();
    let model = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(fixed))?;
    let mut modified = RaceEquipmentSelection {
        kart_item_id: Some(fixed),
        pet_id: Some(EquipmentItem::Id(1)),
        ..Default::default()
    };
    pack.prepare_story_loadout(&mut mission, &model, &mut modified)?;
    assert_eq!(modified.kart_item_id, Some(fixed));
    assert!(modified.uses_explicit_build());
    let mut race = load(pack, &catalog, id, None)?;
    let mut session = race.start_headless(race.start_slot())?;
    session.advance(0., &[])?;
    session.try_end()
}

#[test]
#[ignore = "requires the P2626 CN client pack"]
fn story_p2626_fixed_drive_speed_keeps_its_own_stock_rules() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
    for (key, id, forward, escape) in [
        ("xyy_1:5:0", 1204, 2104., 4406.),
        ("chapter_factory:3:0", 1148, 2099., 4320.),
        ("chapter_factory:14:0", 1198, 2102., 4120.),
    ] {
        let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        assert!(catalog.resolve_speed(Some("s4")).is_err());
        let mut race = load(pack, &catalog, key, None)?;
        assert_eq!(race.speed, crate::SpeedGrade::S4);
        assert_eq!(race.effective_kart_item_id(), Some(id));
        // Retain the configuration used by bootstrap for inspection.
        race.legacy_mut()?.preparation = Some(Default::default());
        let mut session = race.start_headless(race.start_slot())?;
        session.advance(0., &[])?;
        session.try_end()?;
        let (spec, _) = race
            .legacy()?
            .preparation
            .as_ref()
            .unwrap()
            .driving_parameters()
            .unwrap();
        assert_eq!(spec["forwardAccel"].as_f64(), Some(forward));
        assert_eq!(spec["driftEscapeForce"].as_f64(), Some(escape));
        assert_eq!(spec["driftMaxGauge"].as_f64(), Some(1.));
    }
    Ok(())
}

#[test]
#[ignore = "requires the P2626 CN client pack"]
fn story_p2626_item_cube_uses_the_registered_theme() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
    for key in ["chapter_olympos2:3:0", "chapter_olympos:5:0"] {
        let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, key, None)?;
        let bank = &race.story.as_ref().unwrap().items.as_ref().unwrap().bank;
        assert_eq!(
            bank.media.models["cube"],
            "item/itemCube/brodi/zz/itemCube.1s"
        );
        assert_eq!(bank.rules.cubes.len(), 82);
        let mut session = race.start_headless(race.start_slot())?;
        session.advance(0., &[])?;
        session.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires the P2626 CN client pack"]
fn story_p2626_missing_cube_and_unassigned_speed_still_fail() -> Result<(), String> {
    let root = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission("chapter_olympos:5:0")?;
    mission
        .items
        .as_mut()
        .unwrap()
        .bank
        .media
        .models
        .remove("cube");
    let client = pack.prepared.as_mut().unwrap();
    assert_eq!(
        admission::Checks::default().validate_track(client, &mission),
        Err("missing cube model".into())
    );
    mission.speed = Some(crate::SpeedGrade::S4);
    assert!(mission.resolve_speed(&catalog, None).is_err());

    let fixed = pack.story_mission("xyy_1:5:0")?;
    let speed = fixed.resolve_speed(&catalog, None)?;
    let kart = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(fixed.kart.unwrap()))?;
    let standalone = Race::load_from_pack(
        pack.with_records(Records::Disabled),
        &fixed.track,
        &kart,
        "dao",
        RaceOptions {
            speed,
            ..RaceOptions::new(fixed.laps)
        },
        None,
        None,
        &mut |_| {},
    );
    assert!(standalone
        .err()
        .unwrap()
        .contains("P2626 time attack speed"));
    Ok(())
}

fn frame(m: &mut Mission, s: &mut HeadlessSession, delta: u32) -> Result<(), String> {
    if m.report.passed.is_some() {
        return Err(format!("premature verdict {:?}", m.report.reason));
    }
    s.last.revision.simulation += 1;
    s.last.elapsed_ms += f64::from(delta);
    s.last.time_ms += f64::from(delta);
    m.update(s)?;
    Ok(())
}

fn attack(m: &mut Mission, s: &mut HeadlessSession, mut now: f64) -> Result<(), String> {
    use crate::{action, InputEdge};
    let mut advance =
        |s: &mut HeadlessSession, dt: f64, edges: &[InputEdge]| -> Result<(), String> {
            now += dt;
            s.advance(now, edges)?;
            Ok(())
        };
    let media = &m.items.as_ref().unwrap().bank.media;
    let targets = media.targets.len();
    #[cfg(feature = "desktop")]
    if targets > 0 {
        assert_eq!(media.inset_driver_count, Some(1));
        assert_eq!(media.positions.len(), targets + 1);
    }
    if targets == 0 {
        // Pick up the booster, then apply throttle outside the launch window.
        advance(s, 16., &[])?;
        s.last.position = m.items.as_ref().unwrap().bank.media.cubes[0].pos;
        post_step(Some(m), s)?;
        while s.last.elapsed_ms < 320. {
            advance(s, 16., &[])?;
            post_step(Some(m), s)?;
        }
        advance(
            s,
            16.,
            &[InputEdge {
                action: action::FORWARD,
                down: true,
            }],
        )?;
        post_step(Some(m), s)?;
        for _ in 0..10 {
            if s.last.item_booster_ready {
                break;
            }
            advance(s, 16., &[])?;
            post_step(Some(m), s)?;
        }
        assert!(s.last.item_booster_ready);
        advance(
            s,
            16.,
            &[InputEdge {
                action: action::BOOST,
                down: true,
            }],
        )?;
        post_step(Some(m), s)?;
        assert_eq!(m.report.items.as_ref().unwrap().used, 1);
        return Ok(());
    }
    for i in 0..targets {
        if m.report.items.as_ref().unwrap().ammo == 0 {
            advance(s, 16., &[])?;
            let item = m.items.as_ref().unwrap();
            // A previous aim position can also touch a nearby cube. Use
            // an uncollected box instead of assuming one box per shot.
            s.last.position = item
                .bank
                .media
                .cubes
                .iter()
                .find(|cube| cube.ready == 0)
                .ok_or("no uncollected ammo cube")?
                .pos;
            post_step(Some(m), s)?;
        }
        let [x, y, z] = m.items.as_ref().unwrap().bank.media.positions[i + 1];
        let ammo = m.report.items.as_ref().unwrap().ammo;
        assert!(ammo > 0, "no ammo for target {i}, {:?}", m.report.items);
        for down in [true, false] {
            advance(
                s,
                16.,
                &[InputEdge {
                    action: action::BOOST,
                    down,
                }],
            )?;
            s.last.position = [x, y, z - 10.];
            s.last.forward = [0., 0., 1.];
            s.last.right = [1., 0., 0.];
            post_step(Some(m), s)?;
            if down {
                let items = m.items.as_ref().unwrap();
                assert_eq!(
                    items.bank.media.view.aim(0),
                    Some(Some(i + 1)),
                    "elapsed={} reset={} finished={} cancel={} held={} stats={:?}",
                    s.last.elapsed_ms,
                    s.last.reset_kart_action,
                    s.last.finished,
                    s.story_cancel,
                    s.story_held,
                    m.report.items
                );
            }
            assert_eq!(m.report.items.as_ref().unwrap().ammo, ammo - 1);
        }
        assert_eq!(m.items.as_ref().unwrap().bank.media.view.aim(0), None);
        let hit = m
            .items
            .as_ref()
            .unwrap()
            .game
            .casts
            .iter()
            .find(|c| c.target == i + 1 && !c.hit)
            .ok_or("no projectile")?
            .impact;
        while s.last.elapsed_ms < f64::from(hit) {
            advance(s, 16., &[])?;
            post_step(Some(m), s)?;
            assert!(m.report.passed.is_none());
        }
        assert_eq!(m.report.items.as_ref().unwrap().destroyed, i + 1);
    }
    Ok(())
}

fn gates(m: &mut Mission, s: &mut HeadlessSession) -> Result<(), String> {
    let sections = &s.story_track.as_ref().unwrap().sections;
    let mut gates = BTreeMap::new();
    for (index, tag) in sections.iter().enumerate() {
        if let Some(n) = tag
            .strip_prefix("checkPoint")
            .and_then(|v| v.parse::<u32>().ok())
        {
            gates.entry(n).or_insert(index as u32);
        }
    }
    let mut count = 0;
    'laps: for lap in 1..=m.laps {
        for &index in gates.values() {
            // Authored speed objectives can end before all physical laps.
            if m.checkpoint.as_ref().unwrap().all_passed() {
                break 'laps;
            }
            s.last.section = index;
            s.last.lap = lap;
            s.last.speed_kmh = m.checkpoint.as_ref().unwrap().next_speed().unwrap_or(180.);
            frame(m, s, 16)?;
            count += 1;
            assert_eq!(m.report.checkpoints, count);
            #[cfg(feature = "desktop")]
            assert_eq!(s.last.map_audio_cues.pop(), Some(CHECKPOINT_CUE));
        }
    }
    assert!(count > 0 && m.checkpoint.as_ref().unwrap().all_passed());
    match m.report.mission.as_str() {
        "chapter1:12:0" => assert_eq!(m.report.limit_ms, Some(110000)),
        "extra1:11:0" => {
            assert_eq!(count, 10);
            assert_eq!(m.report.limit_ms, Some(m.initial_limit.unwrap() + 133000));
        }
        "chapter_fengshen2:6:0" => assert_eq!(count, 10),
        "chapter_fengshen:9:0" => assert_eq!(count, 6),
        _ => {}
    }
    Ok(())
}

fn challenge(
    m: &mut Mission,
    s: &mut HeadlessSession,
    kind: &str,
    reason: &str,
) -> Result<(), String> {
    assert_eq!(m.report.kind, kind);
    let mut now = 0.;
    for tick in 0..225 {
        now = f64::from(tick * TICK_MS);
        s.advance(now, &[])?;
        m.update(s)?;
        if s.last.elapsed_ms > 0. {
            break;
        }
    }
    assert!(s.last.elapsed_ms > 0. && m.report.passed.is_none());
    match kind {
        "StayZone" => {
            let (goal, other) = m.zone.as_ref().unwrap().test_centers();
            if let Some(p) = other {
                s.last.position = p;
                frame(m, s, 16)?;
                frame(m, s, 3100)?;
                assert!(m.report.zone.as_ref().unwrap().wrong_ring);
            }
            s.last.position = goal;
            frame(m, s, 16)?;
            frame(m, s, 4484)?;
            frame(m, s, 1)?;
        }
        "Tracing" | "Escape" => {
            let pursuit = m.pursuit.as_mut().unwrap();
            let [x, y, z] = pursuit.sampler.sample(s.last.elapsed_ms + 16.)?.position;
            s.last.position = [x, z, -y];
            if kind == "Tracing" {
                // Take first by route progress, even with a negative display lead.
                s.last.continuous_distance = -1000.;
                s.last.route_lap = 1;
                s.last.local_distance = 10000.;
                frame(m, s, 16)?;
                assert!(m.report.lead_m.unwrap() < 0.);
                assert_eq!(m.report.passed, None);
                frame(m, s, 16)?;
            } else {
                // Distance is live before the recording starts moving.
                assert!(s.last.elapsed_ms + 16. < f64::from(-pursuit.rules.start_offset_ms()));
                s.last.position[0] += 8. * (f64::from(pursuit.rules.max_distance_m()) + 1.);
                frame(m, s, 16)?;
            }
        }
        "ItemAttack" | "ItemAttackCheckPoint" => attack(m, s, now)?,
        "AiKart" => {
            assert!(s.story_fleet.is_some() && m.report.opponents > 0);
            match m.report.mission.as_str() {
                "chapter_NewChina2:8:0" => assert!(m.report.ai_paths > 0),
                "chapter2:3:0" => assert_eq!(m.report.ai_paths, 0),
                _ => {}
            }
        }
        "KnockOut" => assert!(!m.rivals.is_empty()),
        _ => {}
    }
    if m.checkpoint.is_some() {
        gates(m, s)?;
    }
    if reason == "finishLine" || kind == "KnockOut" {
        s.last.lap = m.laps + 1;
        s.last.finished = true;
        frame(m, s, 16)?;
        if kind == "CheckpointTimeAttack" || m.timed_lap {
            assert!(m.report.passed.is_none());
            frame(m, s, 16)?;
        }
    }
    if m.report.passed != Some(true) || m.report.reason != Some(reason) {
        return Err(format!("{:?}", m.report));
    }
    assert!(m.report.finish_ms.is_some());
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_shadow_clock() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    // A level with startOffset=-3000 and a control without an offset.
    for (id, duration) in [
        ("chapter_olympos:9:0", 192_240_u32),
        ("chapter1:3:0", 113_550),
    ] {
        let mission = pack.story_mission(id)?;
        let ghost = mission.opponent.as_ref().unwrap();
        assert_eq!(mission.report.kind, "Shadow");
        assert_eq!(ghost.best_time_ms(), i64::from(duration));
        assert_eq!(
            (
                mission.report.limit_ms,
                ghost.sampler()?.effective_time_ms(0.)
            ),
            (Some(duration), 7000.),
            "{id}"
        );
        for time in [duration - 1, duration, duration + 1] {
            for finished in [false, true] {
                let mut report = mission.report.clone();
                report.resolve(f64::from(time), finished, false, None);
                let expected = if time > duration {
                    Some("timeout")
                } else {
                    finished.then_some("finishLine")
                };
                assert_eq!(
                    report.reason, expected,
                    "{id} at {time}, finished={finished}"
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_outcomes() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let extra = std::env::var("OPENKART_STORY_PROBES").unwrap_or_default();
    let mut cases = Vec::new();
    if extra.is_empty() {
        cases.extend_from_slice(CASES);
    } else {
        for row in extra.lines() {
            let (id, kind) = row
                .split_once(' ')
                .ok_or("expected a mission ID and kind")?;
            let reason = CASES
                .iter()
                .find(|c| c.1 == kind)
                .ok_or("unknown story family")?
                .2;
            cases.push((id, kind, reason));
        }
    }
    for (id, kind, reason) in cases {
        eprintln!("START {id} {kind}");
        let mut race = load(pack, &catalog, id, None)?;
        assert!(
            !race.recording_allowed,
            "story must not create a time-trial PB"
        );
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        #[cfg(feature = "desktop")]
        let initial = serde_json::to_value(&m.report).unwrap();
        challenge(m, &mut session, kind, reason)?;
        #[cfg(feature = "desktop")]
        {
            // Retry the same loaded race and compare the *whole* report.
            // The mission owns objectives. The session owns physics, poses,
            // routes and input state. Restart both just like the desktop.
            let first = serde_json::to_value(&m.report).unwrap();
            let generation = session.last.revision.generation;
            m.restart()?;
            session.restart(0.)?;
            assert_eq!(session.last.revision.generation, generation + 1);
            assert!(session.story_fleet.is_none() && session.story_routes.is_empty());
            assert_eq!(
                serde_json::to_value(&m.report).unwrap(),
                initial,
                "reset {id}"
            );
            challenge(m, &mut session, kind, reason)?;
            assert_eq!(
                serde_json::to_value(&m.report).unwrap(),
                first,
                "retry {id}"
            );
        }
        eprintln!("PASS {id} {kind} {reason}");
        session.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
fn finish_line_does_not_override_unmet_objectives() {
    let mut target = Report {
        items: Some(items::Stats {
            targets: 2,
            destroyed: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    target.resolve(100., true, false, None);
    assert_eq!(target.reason, Some("remainingTargets"));
    let mut gate = Report::default();
    gate.resolve(100., true, true, None);
    assert_eq!(gate.reason, Some("missedGate"));
    let mut zone = Report {
        zone: Some(zone::Status {
            held_ms: 4500,
            ..Default::default()
        }),
        ..Default::default()
    };
    zone.resolve(100., true, false, None);
    assert_eq!(zone.reason, Some("zoneNotHeld"));
    let mut collision = Report {
        collisions: 2,
        collision_limit: Some(2),
        ..Default::default()
    };
    collision.resolve(100., true, false, None);
    assert_eq!(collision.reason, Some("collisionLimit"));
    for report in [target, gate, zone, collision] {
        assert_eq!(report.passed, Some(false))
    }
}

#[test]
fn only_a_timely_finish_counts_and_the_first_result_sticks() {
    for (time, ok) in [(1000., true), (1001., false)] {
        let mut r = Report {
            limit_ms: Some(1000),
            ..Default::default()
        };
        r.resolve(time, true, false, None);
        r.resolve(time + 1., false, false, Some((!ok, "conflict")));
        assert_eq!(r.passed, Some(ok));
        assert_eq!(r.finish_ms, Some(time as u32));
        assert_eq!(r.reason, Some(if ok { "finishLine" } else { "timeout" }));
    }
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_missing_track_rules_on_fixture() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, track, kind, reason) in [
        (
            "chapter_themePark:7:0",
            "village_R07",
            "TimeAttack",
            "finishLine",
        ),
        ("xyy_1:1:0", "xyy_I01", "TimeAttack", "finishLine"),
        ("xyy_1:3:0", "xyy_R01", "KnockOut", "survived"),
        ("xyy_1:6:0", "xyy_R01", "TimeAttack", "finishLine"),
        ("xyy_1:7:0", "xyy_I01", "Tracing", "overtook"),
        ("xyy_1:8:0", "xyy_I01", "Shadow", "finishLine"),
        ("xyy_1:9:0", "xyy_I01", "AiKart", "finishLine"),
    ] {
        let mut race = load(pack, &catalog, id, Some(track))?;
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.report.mission, id);
        challenge(m, &mut session, kind, reason)?;
        eprintln!(
            "RULE_ONLY {id} {kind} {reason} required={track} fixture={}",
            m.track
        );
        session.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
fn ai_optional_deadline() {
    for raw in [None, Some("0"), Some("6000")] {
        let r = Report {
            kind: "AiKart".into(),
            limit_ms: mission_limit(raw).unwrap(),
            ..Default::default()
        };
        assert_eq!(r.limit_ms.is_some(), raw == Some("6000"));
        assert!(!r.expired(6000.));
        assert_eq!(r.expired(6001.), raw == Some("6000"));
    }
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires the P3563 CN client pack"]
fn simultaneous_story_finish_uses_the_local_crossing_only_on_the_verdict_tick() -> Result<(), String>
{
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter2:19", None)?;
    let mut session = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    // Let the fleet run without player input. On retry supply only the
    // player's finish observation at the same update as the first NPC.
    let mut crossing = None;
    for retry in [false, true] {
        if retry {
            m.restart()?;
            session.restart(0.)?;
        }
        for tick in 0..=12000 {
            session.advance(f64::from(tick * TICK_MS), &[])?;
            if crossing == Some(tick) {
                session.last.lap = m.laps + 1;
                session.last.finished = true;
            }
            let (finished, passed) = post_step(Some(m), &mut session)?;
            assert_eq!(finished, passed.is_some());
            if finished {
                assert_eq!(passed, Some(retry));
                assert_eq!(post_step(Some(m), &mut session)?, (retry, passed));
                if retry {
                    assert_eq!(Some(tick), crossing);
                    assert_eq!(m.report.reason, Some("finishLine"));
                    assert_eq!(m.report.passed, Some(true));
                    assert_eq!(
                        m.rider_results,
                        vec![
                            (1, FinishOutcome::MissedTarget),
                            (2, FinishOutcome::MissedTarget),
                            (3, FinishOutcome::MissedTarget),
                        ]
                    );
                } else {
                    crossing = Some(tick);
                    assert_eq!(m.report.reason, Some("opponentFinished"));
                    assert!(!m.rider_results.is_empty());
                    assert!(m
                        .rider_results
                        .iter()
                        .all(|(_, result)| *result == FinishOutcome::BeatTarget));
                    session.last.revision.simulation += 1;
                    session.last.finished = true;
                    assert_eq!(post_step(Some(m), &mut session)?, (true, Some(false)));
                }
                break;
            }
        }
        assert!(m.report.passed.is_some());
    }
    session.try_end()
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_vehicle_contacts_reach_player_physics() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    for id in ["chapter2:3:0", "chapter_NewChina2:8:0"] {
        let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        // Keep the closing pair isolated. Other starting paths can put the
        // two Ex cars in contact before the player reaches them.
        let fleet = m.fleet.as_mut().unwrap();
        for (i, driver) in fleet.drivers.iter_mut().enumerate() {
            if driver.ex {
                driver.path_override = Some(i);
            }
        }
        for tick in 0..=250 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            m.update(&mut s)?;
        }
        let observe = |s: &mut HeadlessSession| first_npc(s, ScenarioRequest::observe());
        let npc = observe(&mut s)?;
        assert!(npc.contact_at.is_none(), "{id} already in contact");
        // Set up a closing pair after the player step, before Mission::update.
        // The NPC follows the real course and the impulse must reach the live kart.
        s.advance(f64::from(251 * TICK_MS), &[])?;
        let ahead = |p: f64, v: f64| p + v * f64::from(TICK_MS) / 1000.;
        let p = npc.position;
        let v = npc.velocity;
        let body = [
            ahead(p.x, v.x) - 1.,
            ahead(p.z, v.z),
            -ahead(p.y, v.y),
            80.,
            0.,
            0.,
        ];
        s.engine
            .simulation_write(s.session, 1, 0, 0, 0, &body)
            .map_err(|e| e.to_string())?;
        m.update(&mut s)?;
        assert_eq!(observe(&mut s)?.contact_at, Some(0), "{id}");
        let read =
            |s: &mut HeadlessSession| s.engine.simulation_read(s.session, 1, 0, 0, 3, 3).unwrap();
        let velocity = read(&mut s);
        assert_ne!(velocity, &body[3..], "{id}");
        m.update(&mut s)?;
        assert_eq!(read(&mut s), velocity);
        s.advance(f64::from(252 * TICK_MS), &[])?;
        m.update(&mut s)?;
        assert_eq!(
            observe(&mut s)?.contact_at,
            Some(s.last.elapsed_ms as u32),
            "{id}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_pursuit_launch_and_delayed_failure() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, reason) in [
        ("chapter1:8:0", "overtook"),
        ("chapter1:8:0", "lostContact"),
        ("chapter4:6:0", "escaped"),
        ("chapter4:6:0", "caught"),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for tick in 0..225 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            if s.last.phase == 2 {
                break;
            }
            assert!(!m.update(&mut s)?);
            assert!(m.report.distance_m.is_none() && s.story_routes.is_empty());
        }
        assert_eq!(s.last.phase, 2);
        assert_eq!((s.last.route_lap, s.last.lap), (0, 1));
        assert_eq!(m.report.opponents, 1);
        // Script GO at exactly zero, with no preceding observation of a deficit.
        s.last.elapsed_ms = 0.;
        let sampler = &mut m.pursuit.as_mut().unwrap().sampler;
        let [x, y, z] = sampler.sample(0.)?.position;
        s.last.position = [x, z, -y];
        if matches!(reason, "escaped" | "lostContact") {
            s.last.position[0] += 21. * 8.;
        }
        s.last.route_lap = 1;
        s.last.continuous_distance = -1000.;
        assert_eq!(m.update(&mut s)?, reason == "escaped");
        assert_eq!(s.story_routes.len(), 1);
        assert!(m.report.distance_m.is_some());
        assert!(!m.update(&mut s)?);
        if reason != "escaped" {
            assert_eq!(m.report.passed, None);
            s.last.position = [x, z, -y];
            s.last.route_lap = 0;
            s.last.local_distance = -1000.;
            if reason == "caught" {
                // Losing first at the shared start is safe. One ms later
                // it sticks, even if the driver recovers on the next step.
                s.last.continuous_distance = 1000.;
                frame(m, &mut s, 2000)?;
                frame(m, &mut s, 1)?;
                assert_eq!(m.report.passed, None);
                s.last.route_lap = 1;
            }
            frame(m, &mut s, 1)?;
        }
        assert_eq!(m.report.reason, Some(reason));
        assert_eq!(
            m.report.passed,
            Some(matches!(reason, "overtook" | "escaped"))
        );
        assert_eq!(m.report.finish_ms, Some(s.last.elapsed_ms as u32));
        let report = serde_json::to_value(&m.report).unwrap();
        let expected = match reason {
            "overtook" | "escaped" => json!(
                s.last.elapsed_ms as i64
                    + i64::from(m.pursuit.as_ref().unwrap().rules.start_offset_ms())
            ),
            _ => Value::Null,
        };
        assert_eq!(report["finish_since_base_ms"], expected, "{id} {reason}");
        s.last.revision.simulation += 1;
        s.last.elapsed_ms += 5001.;
        assert!(!m.update(&mut s)?);
        assert_eq!(
            serde_json::to_value(&m.report).unwrap(),
            report,
            "{id} {reason}"
        );
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

fn original_story_recording(
    pack: &mut RacePack,
    chapter: &str,
    step_id: &str,
) -> Result<GhostPlayback, String> {
    let client = pack.prepared.as_mut().unwrap();
    let chapter = format!("{}/{chapter}", super::root(client));
    let steps = document(client, &format!("{chapter}/scenarioSteps.bml"))?;
    let step = rows(&steps, "Step")
        .find(|row| attr(row, "id") == Some(step_id))
        .unwrap();
    let folder = format!("{chapter}/{}", required(step, "readyStage")?);
    let drive = document(client, &format!("{folder}/drive.bml"))?;
    let level = rows(mission_mode(&drive)?, "LevelContent")
        .find(|row| attr(row, "level") == Some("0"))
        .unwrap();
    let source_ksv = client
        .find_exact(&format!("{folder}/{}.ksv", required(level, "ksv")?))?
        .unwrap();
    GhostPlayback::from_ksv_bytes(&source_ksv.bytes)
}

#[cfg(test)]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_p3563_recording_keeps_motion_but_uses_the_scenario_rider() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    for (chapter, step, kind, kart, character, paint, dye, uniform) in [
        ("chapter_tomb", "3", "Tracing", 1528, 5, 5, 7, 0),
        ("chapter_tomb", "9", "Shadow", 1630, 501, 14, 7, 0),
        ("chapter_tomb", "13", "Escape", 1630, 501, 9, 84, 0),
        ("chapter_NewMoonhill", "15", "Shadow", 903, 2, 8, 8, 46),
        ("chapter_brodi", "1", "Shadow", 15, 7, 3, 3, 0),
    ] {
        let original = original_story_recording(&mut pack, chapter, step)?;
        let mission = pack.story_mission(&format!("{chapter}:{step}:0"))?;
        assert_eq!(mission.report.kind, kind);
        let playback = mission.opponent.unwrap();
        assert_eq!(playback.drivers().len(), 1);
        let (words, player) = playback.drivers().next().unwrap();
        let (stamps, recorded) = original.drivers().next().unwrap();
        assert_eq!(words, stamps);
        assert_eq!(playback.best_time_ms(), original.best_time_ms());
        let equipment = &player["equipment"];
        assert_eq!(equipment["startSlot"], recorded["equipment"]["startSlot"]);
        assert_eq!(equipment["kart"], kart);
        assert_eq!(equipment["character"], character);
        assert_eq!(equipment["kartPaint"], paint);
        assert_eq!(equipment["characterColor"], dye);
        assert_eq!(playback.story_opponent_uniform(), Some(uniform));
        if chapter == "chapter_tomb" && step == "9" {
            assert_eq!(player["playerName"], "卡米拉");
        }
    }
    let knockout = pack.story_mission("chapter_tomb:1:0")?.opponent.unwrap();
    assert_eq!(knockout.drivers().len(), 3);
    assert_eq!(knockout.story_opponent_uniform(), Some(0));
    Ok(())
}

#[test]
#[ignore = "requires the P872 CN client pack"]
fn story_p872_pursuit_uses_only_record_zero_on_the_grid() -> Result<(), String> {
    let root = std::env::var("OPENKART_P872_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let original = original_story_recording(&mut pack, "chapter_pirate", "10")?;
    assert_eq!(original.drivers().len(), 3);
    assert_eq!(original.info()["headerVersion"], 8);
    let (original_words, original_player) = original.drivers().next().unwrap();

    let mut mission = pack.story_mission("chapter_pirate:10:0")?;
    let ghost = mission.opponent.take().unwrap();
    assert_eq!(mission.report.kind, "Escape");
    assert_eq!(mission.report.opponents, 1);
    assert_eq!(ghost.drivers().len(), 1);
    let (words, player) = ghost.drivers().next().unwrap();
    assert_eq!(words, original_words);
    assert_eq!(
        ghost.info()["headerVersion"],
        original.info()["headerVersion"]
    );
    assert_eq!(words, mission.pursuit.unwrap().sampler.words);
    assert_eq!(player["equipment"]["kart"], 85);
    assert_eq!(player["equipment"]["kartPaint"], 8);
    let recorded_slot = &original_player["equipment"]["startSlot"];
    assert_eq!(&player["equipment"]["startSlot"], recorded_slot);
    let recorded_slot = recorded_slot.as_u64().unwrap();
    assert_eq!(ghost.vacant_start_slot(), u8::from(recorded_slot == 0));

    let knockout = pack.story_mission("chapter1:11:0")?;
    assert_eq!(knockout.report.kind, "KnockOut");
    assert_eq!(knockout.report.opponents, 2);
    let knockout_ghost = knockout.opponent.unwrap();
    assert_eq!(knockout_ghost.drivers().len(), 2);
    assert_eq!(knockout_ghost.story_opponent_uniform(), None);
    Ok(())
}

#[test]
#[ignore = "requires the P872 CN client pack"]
fn story_p872_shadow_uses_the_authored_appearance() -> Result<(), String> {
    let root = std::env::var("OPENKART_P872_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mission = pack.story_mission("chapter1:3:0")?;
    assert_eq!(mission.report.kind, "Shadow");
    let ghost = mission.opponent.unwrap();
    let (_, player) = ghost.drivers().next().unwrap();
    for (field, expected) in [("kart", 0), ("character", 3), ("kartPaint", 2)] {
        assert_eq!(player["equipment"][field], expected, "{field}");
    }
    assert_eq!(ghost.story_opponent_uniform(), Some(0));
    assert!(player["equipment"]["characterColor"].is_null());
    Ok(())
}

#[test]
#[ignore = "requires the P1141 and P1616 CN client packs"]
fn story_classic_layout_keeps_recorded_opponents_outside_p872() -> Result<(), String> {
    for version in ["P1141", "P1616"] {
        let root =
            std::env::var(format!("OPENKART_TEST_{version}_DATA")).map_err(|e| e.to_string())?;
        let (mut pack, _) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        assert_eq!(pack.prepared.as_mut().unwrap().resource_version()?, "p872");
        for (chapter, step) in [("chapter_pirate", "10"), ("chapter1", "3")] {
            let original = original_story_recording(&mut pack, chapter, step)?;
            let id = format!("{chapter}:{step}:0");
            let mission = pack.story_mission(&id)?;
            let ghost = mission.opponent.unwrap();
            assert_eq!(
                ghost.drivers().len(),
                original.drivers().len(),
                "{version} {id}"
            );
            assert!(ghost.drivers().eq(original.drivers()), "{version} {id}");
            assert_eq!(ghost.story_opponent_uniform(), None, "{version} {id}");
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
fn drive_attempt(m: &mut Mission, s: &mut HeadlessSession, drive: bool) -> Result<(), String> {
    use crate::{action, session::Action, InputEdge};
    let mut pilot = pilot::Pilot::default();
    let mut held = Action::default();
    let mut edges = Vec::with_capacity(10);
    let (mut next, mut boost) = (0, 0);
    for tick in 0..10_000 {
        let now = s.last.elapsed_ms as u32;
        edges.clear();
        // Tap the accelerator near GO, then hold it and steer every 32 ms.
        // Only ordinary control edges enter the session, including on retry.
        if drive && tick >= 160 && now >= next {
            let buttons = if now == 0 {
                Action {
                    forward: tick % 2 == 0,
                    ..Default::default()
                }
            } else {
                let points = s
                    .engine
                    .sample_ahead(s.session, pilot::Pilot::lookahead(s.last.speed_kmh))
                    .map_err(|e| e.to_string())?;
                next = now + 32;
                Action {
                    forward: true,
                    brake: false,
                    ..pilot.buttons(&s.last, points, 300.)?
                }
            };
            let mut buffer = [InputEdge::default(); 8];
            edges.extend_from_slice(buttons.edges(held, &mut buffer));
            held = buttons;
        }
        if drive && now > 0 && now >= boost {
            for down in [true, false] {
                edges.push(InputEdge {
                    action: action::BOOST,
                    down,
                });
            }
            boost = now + 1000;
        }
        s.advance(f64::from(tick * TICK_MS), &edges)?;
        if post_step(Some(m), s)?.0 {
            return Ok(());
        }
    }
    Err(format!("no verdict for {}", m.report.mission))
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires the P3563 CN client pack"]
fn story_p3563_button_retries() -> Result<(), String> {
    let root = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, kind, win, loss) in [
        ("chapter_olympos:3:0", "TimeAttack", "finishLine", "timeout"),
        (
            "chapter_nemoBlock:18:0",
            "CheckpointTimeAttack",
            "finishLine",
            "timeout",
        ),
        ("chapter_boomhill:7:0", "KnockOut", "survived", "eliminated"),
        ("chapter_NewMoonhill:16:0", "Escape", "escaped", "caught"),
        (
            "chapter_NewChina:17:0",
            "Tracing",
            "overtook",
            "lostContact",
        ),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        assert!(!race.recording_allowed);
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert!(m.items.is_none());
        assert_eq!(m.report.kind, kind);
        let initial = serde_json::to_value(&m.report).unwrap();
        let mut first = None;
        for (attempt, drive) in [true, false, true].into_iter().enumerate() {
            if attempt > 0 {
                let generation = s.last.revision.generation;
                m.restart()?;
                s.restart(0.)?;
                assert_eq!(s.last.revision.generation, generation + 1);
                assert!(s.story_routes.is_empty());
                assert_eq!(serde_json::to_value(&m.report).unwrap(), initial);
            }
            drive_attempt(m, &mut s, drive)?;
            let reason = if drive { win } else { loss };
            assert_eq!(m.report.reason, Some(reason), "{id} attempt {attempt}");
            assert_eq!(m.report.passed, Some(drive));
            let time = m.report.finish_ms.unwrap();
            assert!(time > 0);
            eprintln!("{id} {kind} {reason} {time} ms");
            if drive {
                let report = serde_json::to_value(&m.report).unwrap();
                assert_eq!(first.get_or_insert_with(|| report.clone()), &report, "{id}");
            }
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[cfg(feature = "desktop")]
mod nine_seat {
    use super::*;
    use crate::{action, session::Action, InputEdge};
    use openkart_rules::race_items::{Item, Outcome, StoryAi};

    fn load_stage(id: &str) -> Result<Race, String> {
        let root = std::env::var("OPENKART_TEST_P2626_DATA").map_err(|e| e.to_string())?;
        let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
        let rejection = admission::fleet_size(8).unwrap_err();
        assert_eq!(pack.story_mission(id).err(), Some(rejection.clone()));
        let mut checks = admission::Checks {
            nine_seat_pilot: true,
            ..Default::default()
        };
        for other in ["chapter_item:30:0", "chapter_item:24"] {
            assert_eq!(
                pack.load_story(other, &mut checks).err(),
                Some(rejection.clone())
            );
        }
        assert_eq!(
            pack.load_story("chapter_item:22:1", &mut checks)
                .err()
                .as_deref(),
            Some("story level missing")
        );
        let m = pack.load_story(id, &mut checks)?;
        assert_eq!(pack.story_mission(id).err(), Some(rejection));
        let (track, laps, kart, level, karts, characters) = match id {
            "chapter_item:24:0" => (
                "world_I02",
                3,
                931,
                1,
                [932, 932, 932, 931, 854, 872, 891, 963],
                [60, 61, 62, 188, 189, 190, 191, 204],
            ),
            "chapter_item:22:0" => (
                "camelot_I03_old",
                5,
                1220,
                3,
                [1220, 1219, 1220, 1220, 1220, 1220, 1220, 1220],
                [314, 315, 316, 317, 318, 319, 319, 319],
            ),
            _ => unreachable!(),
        };
        assert_eq!(
            (m.track.as_str(), m.laps, m.kart, m.character),
            (track, laps, Some(kart), Some(84))
        );
        assert_eq!(m.report.mission, id);
        assert_eq!(m.report.kind, "AiKart");
        assert_eq!(m.report.opponents, 8);
        assert!(m.nine_seat_hud && !m.hide_minimap);
        assert_eq!(m.actors.len(), 8);
        assert_eq!(m.hud_drivers.len(), 8);
        assert_eq!(checks.track_checks[track]["cubes"], 42);
        let drivers = &m.fleet.as_ref().unwrap().drivers;
        assert_eq!(drivers.len(), 8);
        let c = pack.prepared.as_mut().unwrap();
        let paints = crate::discovery::PaintTable::load(c);
        for (i, (k, d)) in karts.into_iter().zip(characters).enumerate() {
            let actor = &m.actors[i]["equipment"];
            assert_eq!(actor["kart"], k);
            assert_eq!(actor["character"], d);
            let driver = &drivers[i];
            assert_eq!(driver.start_slot, Some(i + 1));
            assert!(!driver.ex);
            for (_, bytes) in [
                c.read_kart(
                    paints
                        .actor_name(AssetKind::Kart, k)
                        .ok_or("missing kart")?,
                )?,
                c.read_character(
                    paints
                        .actor_name(AssetKind::Character, d)
                        .ok_or("missing character")?,
                )?,
            ] {
                openkart_resources::parse_model(&bytes, "model").map_err(|e| e.to_string())?;
            }
        }
        let race = assemble(pack, &catalog, m)?;
        assert!(!race.recording_allowed);
        assert_eq!(race.loadout.rider.character, Some(84));
        assert!(
            race.legacy()?
                .visuals
                .as_ref()
                .unwrap()
                .disable_character_root
        );
        let items = race.story.as_ref().unwrap().items.as_ref().unwrap();
        assert_eq!(items.bank.rules.cubes.len(), 42);

        assert_eq!(
            items.game.story_ai,
            Some(StoryAi::with_basic_cloud(level, true, ""))
        );
        Ok(race)
    }

    fn observe(s: &mut HeadlessSession) -> Result<Vec<ScenarioObservation>, String> {
        let field = s
            .engine
            .story_fleet_command(s.story_fleet.unwrap(), ScenarioRequest::observe())
            .map_err(|e| e.to_string())?
            .into_observations()?;
        assert_eq!(field.len(), 8);
        for (i, o) in field.iter().enumerate() {
            assert_eq!(o.route_actor, i as u32 + 1);
        }
        Ok(field)
    }

    fn standings(s: &HeadlessSession, field: &[ScenarioObservation]) -> Vec<u32> {
        let mut rows = vec![(0, 0., s.last.continuous_distance)];
        rows.extend(field.iter().map(|o| (o.route_actor, 0., o.route.distance)));
        openkart_race_hud::rank::rank_rows(&rows)
            .into_iter()
            .map(|(slot, _, _)| slot)
            .collect()
    }

    fn idle(m: &mut Mission, s: &mut HeadlessSession) -> Result<(), String> {
        let (order, events) = match m.report.mission.as_str() {
            "chapter_item:24:0" => ([8, 1, 2, 7, 3, 6, 4, 5, 0], [0, 2, 6]),
            "chapter_item:22:0" => ([1, 8, 2, 3, 6, 7, 4, 5, 0], [1, 3, 29]),
            _ => unreachable!(),
        };
        let mut counts = [0; 3];
        for tick in 0..10_000 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            let done = m.update(s)?;
            let field = inspect(m, s, &mut counts)?;
            assert!(!s.last.finished);
            if done {
                assert_eq!(m.report.reason, Some("opponentFinished"));
                assert_eq!(m.report.passed, Some(false));
                assert_eq!(m.rider_results, [(order[0], FinishOutcome::BeatTarget)]);
                for o in &field {
                    assert_eq!(o.route.lap > f64::from(m.laps), o.route_actor == order[0]);
                }
                assert_eq!(standings(s, &field), order);
                assert_eq!(counts, events);
                eprintln!(
                    "{} idle step {tick}, standings {order:?}, slot 8 casts/hits/boxes {counts:?}",
                    m.report.mission
                );
                return Ok(());
            }
        }
        Err(format!("no idle verdict for {}", m.report.mission))
    }

    type Sample = ([(u32, f64, u64); 9], u64);
    fn sample(
        m: &Mission,
        s: &HeadlessSession,
        tick: u32,
        field: &[ScenarioObservation],
    ) -> Result<Sample, String> {
        let mut progress = [(
            s.last.section,
            f64::from(s.last.route_lap),
            s.last.continuous_distance.to_bits(),
        ); 9];
        for (slot, o) in progress[1..].iter_mut().zip(field) {
            *slot = (o.route.section(), o.route.lap, o.route.distance.to_bits());
        }
        Ok((progress, m.items.as_ref().unwrap().game.checksum(tick)?))
    }

    enum Drive {
        Center { ahead: f64, dead_zone: f64 },
        InsideLine,
    }

    // Use ordinary edges throughout. Look one steering sample ahead and counter
    // inverted steering while the player is affected. No writes to race state.
    fn drive_to_verdict(
        m: &mut Mission,
        s: &mut HeadlessSession,
        drive: Drive,
    ) -> Result<Vec<(Vec<InputEdge>, Sample)>, String> {
        let mut pilot = pilot::Pilot::default();
        let mut held = Action::default();
        let inside = matches!(drive, Drive::InsideLine);
        let mut previous = 0.;
        let mut next_item = 0;
        let mut recording = Vec::new();
        let mut counts = [0; 3];
        let sections = s.story_track.as_ref().unwrap().sections.len() as u32;
        let mut gates = [sections - 1; 9];
        let mut edges = Vec::with_capacity(10);
        for tick in 0..15_000 {
            let now = s.last.elapsed_ms as u32;
            edges.clear();
            let buttons = if now == 0 {
                Action {
                    forward: tick >= 160 && tick % 2 == 0,
                    ..Default::default()
                }
            } else {
                // On the oval, vary the lookahead and aim a few units inside
                // the center line to take the bends clear of the pack.
                let (ahead, dead_zone, offset) = match drive {
                    Drive::Center { ahead, dead_zone } => (ahead, dead_zone, 0.),
                    Drive::InsideLine => match s.last.route_lap {
                        0 | 1 => (50., 0.04, 6.),
                        2 => (40., 0.02, 0.),
                        3 => (58., 0.02, 3.),
                        4 => (46., 0.02, 6.),
                        _ => (75., 0.02, 0.),
                    },
                };
                let points = s
                    .engine
                    .sample_ahead(s.session, [ahead, ahead * 2.])
                    .map_err(|e| e.to_string())?;
                let mut keys = pilot.buttons(&s.last, points, 300.)?;
                let [x, _, z] = s.last.position;
                let [a, _, b] = points[0].ok_or("missing lookahead")?;
                let dot = |v: [f64; 3]| (a - x) * v[0] + (b - z) * v[2];
                let angle = dot(s.last.right).atan2(dot(s.last.forward));
                let mut steer = angle + (angle - previous) + offset / ahead;
                previous = angle;
                if m.items
                    .as_ref()
                    .unwrap()
                    .game
                    .casts
                    .iter()
                    .any(|c| c.target == 0 && c.hit && c.item == Item::Devil && now < c.end)
                {
                    steer = -steer;
                }
                if !keys.brake || s.last.speed_kmh > 35. {
                    keys = Action {
                        forward: if inside {
                            s.last.speed_kmh < 220.
                                && !(held.forward && s.last.small_boost_ready == Some(true))
                        } else {
                            s.last.speed_kmh < 300.
                        },
                        left: steer > dead_zone,
                        right: steer < -dead_zone,
                        drift: steer.abs() > 0.27 && s.last.speed_kmh > 120.,
                        instant_boost: if inside {
                            tick % 4 < 2
                        } else {
                            s.last.small_boost_ready == Some(true) && !held.instant_boost
                        },
                        ..Default::default()
                    };
                }
                keys
            };
            edges.extend_from_slice(buttons.edges(held, &mut [InputEdge::default(); 8]));
            held = buttons;
            if now > 0 && now >= next_item && (!inside || use_on_oval(m, s)) {
                edges.extend([true, false].map(|down| InputEdge {
                    action: action::BOOST,
                    down,
                }));
                next_item = now + 400;
            }
            s.advance(f64::from(tick * TICK_MS), &edges)?;
            let done = m.update(s)? || s.last.finished;
            let field = inspect(m, s, &mut counts)?;
            // Both authored routes are single loops with consecutive sections.
            let local = (s.last.route_lap as u32, s.last.section);
            let others = field
                .iter()
                .map(|o| (o.route.lap as u32, o.route.section()));
            for (i, (lap, section)) in std::iter::once(local).chain(others).enumerate() {
                let gate = lap * sections + section;
                assert!(
                    (gates[i]..=gates[i] + 1).contains(&gate),
                    "slot {i} tick {tick}"
                );
                gates[i] = gate;
            }
            if inside || tick <= 600 {
                recording.push((edges.clone(), sample(m, s, tick, &field)?));
            }
            if done {
                let places = standings(s, &field);
                eprintln!(
                    "{} step {tick}, {} ms, standings {places:?}, slot 8 casts/hits/boxes {counts:?}, lead {:.3} m",
                    m.report.mission, m.report.finish_ms.unwrap(), m.report.lead_m.unwrap()
                );
                if inside {
                    check_win(m, s, &field);
                } else {
                    assert!(counts.iter().all(|&n| n > 0), "{counts:?}");
                    assert_eq!(s.last.route_lap, m.laps as i32);
                    assert!(field.iter().all(|o| o.route.lap >= f64::from(m.laps)));
                    assert_eq!(field[7].route.lap, f64::from(m.laps + 1));
                    assert_eq!(m.rider_results, [(8, FinishOutcome::BeatTarget)]);
                    assert_eq!(places[0], 8);
                }
                return Ok(recording);
            }
        }
        Err(format!("no verdict for {}", m.report.mission))
    }

    fn use_on_oval(m: &Mission, s: &HeadlessSession) -> bool {
        // Save speed items for the exits and straights. In the last two laps
        // hold targeted attacks while leading, until another kart passes.
        match m.items.as_ref().unwrap().game.cars[0].slot {
            Some(Item::Magnet | Item::Booster) => {
                matches!(s.last.section, 3 | 7 | 8)
                    || (s.last.section == 4 && s.last.position[2] < -320.)
            }
            Some(Item::Rocket | Item::Ufo) if s.last.route_lap >= 4 => {
                m.report.lead_m.unwrap() <= 0.
            }
            _ => true,
        }
    }

    fn check_win(m: &Mission, s: &HeadlessSession, field: &[ScenarioObservation]) {
        assert!(s.last.finished);
        assert_eq!(s.last.route_lap, m.laps as i32 + 1);
        assert!(field.iter().all(|o| o.route.lap <= f64::from(m.laps)));
        assert_eq!(standings(s, field)[0], 0);
        assert!(m.report.lead_m.unwrap() > 0.);
        assert_eq!(m.report.reason, Some("finishLine"));
        assert_eq!(m.report.passed, Some(true));
        // The story verdict is available on the crossing tick, before results.
        assert_eq!(m.report.finish_ms, Some(s.last.elapsed_ms as u32));
        let missed: Vec<_> = (1..=8)
            .map(|slot| (slot, FinishOutcome::MissedTarget))
            .collect();
        assert_eq!(m.rider_results, missed);
    }

    #[test]
    #[ignore = "requires the P2626 CN client pack"]
    fn story_p2626_nine_seat_22_player_win() -> Result<(), String> {
        let mut race = load_stage("chapter_item:22:0")?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let initial = serde_json::to_value(&m.report).unwrap();
        let items = m.items.as_ref().unwrap().game.checksum(0)?;
        let run = drive_to_verdict(m, &mut s, Drive::InsideLine)?;
        let report = serde_json::to_value(&m.report).unwrap();

        restart(m, &mut s, &initial)?;
        assert!(!s.last.finished && s.last.results.is_none());
        assert_eq!(s.last.elapsed_ms, 0.);
        assert_eq!(m.items.as_ref().unwrap().game.checksum(0)?, items);
        // Replay the exact edges through the first crossing, including the
        // local route and the complete field's item state on every tick.
        for (tick, (edges, want)) in run.iter().enumerate() {
            let last = tick + 1 == run.len();
            let tick = tick as u32;
            s.advance(f64::from(tick * TICK_MS), edges)?;
            assert!(!m.update(&mut s)?);
            assert_eq!(s.last.finished, last, "retry step {tick}");
            let field = observe(&mut s)?;
            assert_eq!(sample(m, &s, tick, &field)?, *want, "retry step {tick}");
            if last {
                check_win(m, &s, &field);
                assert_eq!(serde_json::to_value(&m.report).unwrap(), report);
                eprintln!(
                    "{} win replay matched {} steps",
                    m.report.mission,
                    run.len()
                );
            }
        }
        s.try_end()
    }

    fn inspect(
        m: &Mission,
        s: &mut HeadlessSession,
        counts: &mut [usize; 3],
    ) -> Result<Vec<ScenarioObservation>, String> {
        let field = observe(s)?;
        let game = &m.items.as_ref().unwrap().game;
        assert_eq!(game.cars.len(), 9);
        assert_eq!(game.capacity[8], 0);
        assert_eq!(game.cars[8].names().next(), None);
        for (driver, o) in m.hud_drivers.iter().zip(&field) {
            assert_eq!(driver.distance, o.route.distance);
            assert_eq!(
                driver.marker.unwrap().position,
                o.position.course().values()
            );
        }
        for e in &game.events {
            counts[0] += usize::from(e.owner == 8 && e.outcome == Outcome::Cast);
            counts[1] += usize::from(e.target == 8 && e.outcome == Outcome::Hit);
        }
        for e in game
            .history
            .events
            .iter()
            .filter(|e| e.owner == 8 && e.phase == "eaten" && e.time == game.now)
        {
            assert_eq!(e.item, None);
            counts[2] += 1;
        }
        Ok(field)
    }

    fn restart(m: &mut Mission, s: &mut HeadlessSession, initial: &Value) -> Result<(), String> {
        let old = s.story_fleet.unwrap();
        let generation = s.last.revision.generation;
        m.restart()?;
        s.restart(0.)?;
        assert_eq!(s.last.revision.generation, generation + 1);
        assert!(s.story_fleet.is_none() && s.story_routes.is_empty());
        assert!(s
            .engine
            .story_fleet_command(old, ScenarioRequest::observe())
            .is_err());
        assert!(m
            .hud_drivers
            .iter()
            .all(|d| d.marker.is_none() && d.distance == 0.));
        assert!(m.rider_results.is_empty());
        assert_eq!(serde_json::to_value(&m.report).unwrap(), *initial);
        Ok(())
    }

    fn pilot(id: &str, ahead: f64, dead_zone: f64) -> Result<(), String> {
        let mut race = load_stage(id)?;
        let mut s = race.start_headless(race.start_slot())?;
        let track = s.story_track.as_ref().unwrap();
        assert!(track
            .sections
            .iter()
            .all(|tag| !tag.to_lowercase().contains("warp")));
        let m = race.story.as_mut().unwrap();
        let initial = serde_json::to_value(&m.report).unwrap();
        let prefix = drive_to_verdict(m, &mut s, Drive::Center { ahead, dead_zone })?;
        assert_eq!(prefix.len(), 601);
        assert_eq!(m.report.reason, Some("opponentFinished"));
        assert_eq!(m.report.passed, Some(false));

        // Replay the recorded edges after the verdict and again from a live race.
        for retry in 0..2 {
            restart(m, &mut s, &initial)?;
            for (tick, (edges, want)) in prefix.iter().enumerate() {
                let tick = tick as u32;
                s.advance(f64::from(tick * TICK_MS), edges)?;
                assert!(!m.update(&mut s)?);
                let field = observe(&mut s)?;
                let got = sample(m, &s, tick, &field)?;
                assert_eq!(got, *want, "{id} retry {retry} step {tick}");
            }
        }
        restart(m, &mut s, &initial)?;
        idle(m, &mut s)?;
        s.try_end()
    }

    #[test]
    #[ignore = "requires the P2626 CN client pack"]
    fn story_p2626_nine_seat_24() -> Result<(), String> {
        pilot("chapter_item:24:0", 45., 0.03)
    }

    #[test]
    #[ignore = "requires the P2626 CN client pack"]
    fn story_p2626_nine_seat_22() -> Result<(), String> {
        pilot("chapter_item:22:0", 38., 0.04)
    }
}

mod attack_countdown;
mod attack_finish;
mod attack_pickup_tests;
mod checkpoint_finish;
mod cube_contacts;
mod delivery_retry;
mod grid;
mod kart_identity;
mod knockout_finish;
mod npc_schedule;
mod reset_targets;
mod retry_paths;
mod stay_priority;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_ai_inventory_keeps_two_slots_across_retry() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for id in [
        "chapter_penguin:12:0",
        "chapter_fengshen2:13:0",
        "chapter_mabinogi:14:0",
        "chapter_camelot:9:0",
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for attempt in 0..2 {
            if attempt == 1 {
                m.restart()?;
                s.restart(0.)?;
            }
            // Contact reserves a cube immediately. The following update
            // confirms it, even when the third request finds both slots full.
            let mut full_inventory = None;
            for tick in 0..=193 {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                let items = m.items.as_ref().unwrap();
                let before = items.game.rng;
                if (189..=191).contains(&tick) {
                    let cube = (tick - 189) as usize;
                    assert_eq!(items.game.ready[cube], 0);
                    s.last.position = items.bank.rules.cubes[cube];
                }
                assert!(!post_step(Some(m), &mut s)?.0);
                assert_eq!(s.last.slot_count, 2, "{id} tick {tick}");
                if tick < 188 {
                    continue;
                }
                let game = &m.items.as_ref().unwrap().game;
                let stats = m.report.items.as_ref().unwrap();
                let expected = [0, 0, 1, 2, 2, 2][(tick - 188) as usize];
                assert_eq!(stats.inventory.len(), expected, "{id} tick {tick}");
                assert_eq!(stats.collected as usize, expected, "{id} tick {tick}");
                if tick >= 189 {
                    let latest = (tick.min(191) - 189) as usize;
                    assert!(game.ready[latest] > game.step, "{id} tick {tick}");
                    assert_eq!(
                        game.rng != before,
                        (190..=192).contains(&tick),
                        "{id} tick {tick}"
                    );
                }
                let pickups: Vec<_> = game
                    .events
                    .iter()
                    .filter_map(|e| match e.outcome {
                        openkart_rules::race_items::Outcome::Pickup(cube) if e.owner == 0 => {
                            Some(cube)
                        }
                        _ => None,
                    })
                    .collect();
                let confirmed: &[u32] = match tick {
                    190 => &[0],
                    191 => &[1],
                    _ => &[],
                };
                assert_eq!(pickups, confirmed, "{id} tick {tick}");
                if tick == 191 {
                    full_inventory = Some(stats.inventory.clone());
                } else if tick >= 192 {
                    assert_eq!(full_inventory.as_ref(), Some(&stats.inventory), "{id}");
                }
            }
            assert_eq!(s.item_parameters?.capacity, 3);
            assert_eq!(s.last.slot_count, 2);
            assert_eq!(m.items.as_ref().unwrap().game.capacity[0], 2);
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn drive_deadline_from_pack_controls_timer_and_late_crossing() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, limit) in [
        ("chapter_tomb:2:0", None),    // explicit zero
        ("Castle_Episode4:1:0", None), // omitted
        ("chapter_tomb:4:0", Some(115_100)),
    ] {
        let mission = pack.story_mission(id)?;
        assert_eq!(mission.report.limit_ms, limit, "{id}");
        #[cfg(feature = "desktop")]
        {
            let windows = hud::windows(pack.prepared.as_mut().unwrap(), &mission)?;
            let clock = windows
                .iter()
                .any(|w| attr(w, "name") == Some("storyClock"));
            assert_eq!(clock, limit.is_some(), "{id}");
        }
        let mut race = assemble(pack, &catalog, mission)?;
        let mut session = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for late in [false, true] {
            if late {
                m.restart()?;
                session.restart(0.)?;
            }
            assert_eq!(m.report.limit_ms, limit);
            for tick in 0..=200 {
                session.advance(f64::from(tick * TICK_MS), &[])?;
                assert!(!post_step(Some(m), &mut session)?.0);
            }
            // Match the timed control's deadline, then cross at equality or
            // one millisecond later. Untimed drives can keep racing much longer.
            let elapsed = session.last.elapsed_ms as u32;
            frame(m, &mut session, 115_100 - elapsed)?;
            assert_eq!(m.report.passed, None);
            if late && limit.is_none() {
                frame(m, &mut session, 600_000)?;
                assert_eq!(m.report.passed, None);
            }
            session.last.lap = m.laps + 1;
            session.last.finished = true;
            frame(m, &mut session, u32::from(late))?;
            if limit.is_some() && !late {
                assert!(m.report.passed.is_none());
                frame(m, &mut session, 0)?;
            }
            let reason = match (limit, late) {
                (Some(_), true) => "timeout",
                _ => "finishLine",
            };
            assert_eq!(m.report.reason, Some(reason), "{id}");
            assert_eq!(m.report.passed, Some(reason == "finishLine"));
        }
        session.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn delivery_without_a_crash_limit_still_runs_to_its_deadline() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_nymph:10:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let mission = race.story.as_mut().unwrap();
    assert_eq!(mission.report.kind, "Delivery");
    for attempt in 0..2 {
        if attempt == 1 {
            mission.restart()?;
            s.restart(0.)?;
        }
        assert_eq!(mission.report.collision_limit, None);
        assert_eq!(mission.report.limit_ms, Some(115_000));
        assert!(mission.report.passed.is_none());
        let mut moving = false;
        let mut collisions = 0;
        for tick in 0..7500 {
            let forward = crate::InputEdge {
                action: crate::action::FORWARD,
                down: true,
            };
            let edges = if !moving && s.last.elapsed_ms > 0. {
                moving = true;
                std::slice::from_ref(&forward)
            } else {
                &[]
            };
            s.advance(f64::from(tick * TICK_MS), edges)?;
            collisions = s
                .engine
                .driving_events(s.session)
                .map_err(|e| e.to_string())?
                .1;
            if tick == 0 {
                assert_eq!(collisions, 0);
            }
            if post_step(Some(mission), &mut s)?.0 {
                break;
            }
            if attempt == 1 && collisions >= 2 {
                // Model the crossing only. The mission still decides the outcome.
                s.last.lap = mission.laps + 1;
                s.last.finished = true;
                frame(mission, &mut s, 16)?;
                assert!(mission.report.passed.is_none());
                frame(mission, &mut s, 16)?;
                break;
            }
        }
        assert!(collisions >= 2);
        assert_eq!(mission.report.passed, Some(attempt == 1));
        let reason = if attempt == 0 {
            "timeout"
        } else {
            "finishLine"
        };
        assert_eq!(mission.report.reason, Some(reason));
    }
    s.try_end()?;
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn knockout_recordings_cross_the_lap_after_a_jump() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    // The first two races share a jump. The third has continuous recordings.
    for (id, expected) in [
        ("chapter_penguin:15:0", &[2., 2.][..]),
        ("chapter_penguin:8:0", &[3.][..]),
        ("chapter_olympos2:8:0", &[2., 2.][..]),
    ] {
        let rivals = expected.len();
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.rivals.len(), rivals);
        for attempt in 0..2 {
            if attempt == 1 {
                m.restart()?;
                s.restart(0.)?;
                assert!(s.story_routes.is_empty());
                assert!(m.report.reason.is_none());
            }
            for tick in 0..14000 {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                if post_step(Some(m), &mut s)?.0 {
                    break;
                }
            }
            assert_eq!(s.story_routes.len(), rivals);
            let mut laps = Vec::new();
            for (i, r) in m.rivals.iter().enumerate() {
                let clock = r.effective_time_ms(s.last.elapsed_ms);
                let route = s
                    .engine
                    .ghost_route_owner_sample(s.story_routes[i].1, clock)
                    .map_err(|e| e.to_string())?;
                laps.push(route[1]);
            }
            eprintln!(
                "{id} {attempt} {:?} {} {laps:?}",
                m.report.reason, s.last.elapsed_ms
            );
            assert_eq!(
                m.report.reason,
                Some("eliminated"),
                "{id} attempt {attempt}"
            );
            assert_eq!(laps, expected, "{id} attempt {attempt}");
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_direction_controls_preserve_stationary_recovery_on_retry() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut results = Vec::new();
    for (id, visible, stationary) in [
        ("chapter_tomb:2:0", true, false),
        ("chapter_tomb:15:0", false, false),
        ("chapter_penguin:10:0", false, false),
        ("chapter_maple:8:0", false, false),
        ("chapter_maple:19:0", false, true),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.check_wrong_way, visible);
        for attempt in 0..2 {
            if attempt == 1 {
                m.restart()?;
                s.restart(0.)?;
            }
            let mut reverse: Option<Vec<f64>> = None;
            let mut raw = None;
            let mut shown = None;
            #[cfg(feature = "desktop")]
            let mut audio = crate::AudioDirector::default();
            #[cfg(feature = "desktop")]
            let mut heard = None;
            let mut reset = None;
            for tick in 0..850 {
                if let Some(pose) = &reverse {
                    s.engine
                        .simulation_write(s.session, 1, 0, 0, 0, pose)
                        .map_err(|e| e.to_string())?;
                }
                let key = crate::InputEdge {
                    action: crate::action::FORWARD,
                    down: true,
                };
                let time = f64::from(tick * TICK_MS);
                s.advance(
                    time,
                    if tick == 195 {
                        std::slice::from_ref(&key)
                    } else {
                        &[]
                    },
                )?;
                if s.last.wrong_way_since.is_some() {
                    raw.get_or_insert(time);
                }
                if s.last.reset_kart_action {
                    reset.get_or_insert(time);
                }
                let done = post_step(Some(m), &mut s)?.0;
                if s.last.wrong_way_since.is_some() {
                    shown.get_or_insert(time);
                }
                #[cfg(feature = "desktop")]
                if audio
                    .frame(&s.audio_frame(m.laps, false, false))
                    .contains(&crate::AudioEvent::WrongWay(true))
                {
                    heard.get_or_insert(time);
                }
                if reset.is_some() {
                    break;
                }
                assert!(!done, "{id} ended before the observation window");
                if !stationary && reverse.is_none() && s.last.elapsed_ms > 100. {
                    // Keep a moving kart facing backwards without altering route or timer state.
                    let f = &s.last;
                    let mut body = Vec::new();
                    body.extend(f.position);
                    body.extend(f.forward.map(|x| -15. * x));
                    body.extend([0.; 3]);
                    body.extend(f.right.map(|x| -x));
                    body.extend(f.forward.map(|x| -x));
                    body.extend(f.up);
                    reverse = Some(body);
                }
            }
            #[cfg(feature = "desktop")]
            assert_eq!(heard, shown, "{id} attempt {attempt}");
            results.push((id, visible, stationary, raw, shown, reset));
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    for (id, visible, stationary, raw, shown, reset) in results {
        assert_eq!(raw.is_some(), visible, "{id}");
        assert_eq!(shown, raw, "{id}");
        assert_eq!(reset.is_some(), stationary, "{id}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_player_equipment_is_independently_fixed() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let free = pack.story_mission("extra1:10:0")?;
    assert_eq!((free.kart, free.character), (Some(8), None));
    let fixed = pack.story_mission("chapter_tomb:1:0")?;
    assert_eq!((fixed.kart, fixed.character), (Some(1539), Some(1)));
    Ok(())
}
