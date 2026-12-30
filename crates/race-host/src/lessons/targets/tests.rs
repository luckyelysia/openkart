use super::*;
use crate::assets::{document, rows};
use game::{Aim, Outcome};
use openkart_rules::lesson::targets::ClassicEvent;

fn pack(version: u16) -> PathBuf {
    std::env::var_os(format!("OPENKART_TEST_P{version}_DATA"))
        .unwrap()
        .into()
}

fn open(step: u8, directory: &Path) -> Result<Session, String> {
    // Use one explicit kart for the straight and series drills. Both
    // positive and negative runs use the same launch and route.
    let kart = "paragonV1";
    let s = Session::enter(&pack(3563), directory, Id::School(step), kart, "dao")?;
    assert_eq!(s.course().kind, Kind::Targets);
    assert!(s.hints.is_empty());
    assert_eq!(s.roster().entries().len(), 1);
    Ok(s)
}

fn field(s: &Session) -> &Field {
    let Simulation::Targets(f) = &s.simulation else {
        panic!("missing targets")
    };
    f
}

fn check_save(s: &Session, expected: Option<u32>) {
    assert_eq!(s.progress().completion_ms(s.course()), expected);
    assert_eq!(
        Progress::read(&s.directory)
            .unwrap()
            .completion_ms(s.course()),
        expected
    );
}

fn reset(s: &mut Session) -> Result<(), String> {
    s.retry()?;
    assert_eq!(s.verdict(), None);
    let f = field(s);
    assert_eq!(f.items, inventory(f.drill, &f.bank));
    assert_eq!(f.script, Script::new(f.drill));
    assert_eq!(f.previous, Action::default());
    assert_eq!(f.grid.revision().simulation, 1);
    assert!(f.grid.finishers().is_empty());
    Ok(())
}

#[test]
#[ignore = "requires P3563 CN school pack"]
fn missile_misses_then_hits_without_crossing() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(4, dir.path())?;
    for aim in [false, true] {
        reset(&mut s)?;
        let mut prompts = 0;
        let mut settled = false;
        let mut receipts = Vec::new();
        for tick in 1..2200 {
            let frame = s.advance(
                Action {
                    forward: aim && tick >= 186,
                    right: aim && (201..250).contains(&tick),
                    boost: (211..219).contains(&tick),
                    ..Default::default()
                },
                false,
                false,
            )?;
            let f = field(&s);
            assert_eq!(f.items.cars[0].slot, Some(Item::Rocket));
            assert!(frame.driver.finish_ms.is_none());
            for cue in frame.cues {
                assert!(
                    matches!(cue, LessonAction::ShowAction { name: "아이템_미사일", at_ms } if at_ms == frame.driver.time_ms as u32)
                );
                prompts += 1;
            }
            for e in &f.items.events {
                receipts.push(e.outcome);
                assert_eq!(frame.verdict.is_some(), e.outcome == Outcome::Hit);
            }
            if let Some(v) = frame.verdict {
                assert_eq!(v.passed, aim);
                assert_eq!(v.elapsed_ms, if aim { 2008 } else { 30008 });
                settled = true;
                eprintln!("missile aim={aim} {v:?}");
                break;
            }
        }
        assert!(settled);
        assert_eq!(prompts, 1);
        if aim {
            assert_eq!(receipts, [Outcome::Cast, Outcome::Hit]);
        } else {
            assert_eq!(receipts, [Outcome::Miss]);
        }
        assert_eq!(field(&s).script.removed(0), aim);
        check_save(&s, aim.then_some(2008));
    }
    Ok(())
}

#[test]
#[ignore = "requires P3563 CN school pack"]
fn beam_and_bomb_need_the_target_and_a_real_finish() -> Result<(), String> {
    for step in [5, 11] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = open(step, dir.path())?;
        let magnet = step == 5;
        if !magnet {
            let water = &field(&s).bank.rules.defs["waterBomb"];
            assert_eq!(
                (water.use_ms, water.life("set"), water.radius),
                (1000, 1000, 10.)
            );
        }
        for success in [false, true] {
            reset(&mut s)?;
            let mut cast = None;
            let mut hit = false;
            let mut end = None;
            #[cfg(feature = "desktop")]
            let (mut media, mut lifted) = {
                let data = pack(3563);
                let mut client = Client::open_with_region(&data, Region::Cn)?;
                (s.load_item_media(&mut client)?.unwrap(), false)
            };
            for tick in 1..800 {
                let o = s.observe(DRIVER)?;
                let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
                let frame = s.advance(
                    Action {
                        forward: tick >= 186,
                        left: x > 2.,
                        right: x < -2.,
                        boost: if magnet {
                            success && tick == 211
                        } else {
                            tick == if success { 290 } else { 240 }
                        },
                        ..Default::default()
                    },
                    false,
                    false,
                )?;
                #[cfg(feature = "desktop")]
                if !magnet {
                    s.project_items(&mut media, &frame.driver)?;
                    let target = &field(&s).layout.targets[0];
                    if let Some((pose, _)) = media.placement("target", 0, media.view.now) {
                        lifted |= pose[13] > target.pos[1] + 0.1;
                    }
                }
                let f = field(&s);
                for e in &f.items.events {
                    assert!(frame.verdict.is_none());
                    match e.outcome {
                        Outcome::Cast => {
                            assert!(cast.replace(e.id).is_none());
                            if magnet {
                                assert_eq!((e.item, e.target), (Item::Magnet, 1));
                                hit = true;
                            }
                        }
                        Outcome::Hit => {
                            assert_eq!((e.item, e.target, e.cast), (Item::WaterBomb, 1, cast));
                            hit = true;
                        }
                        _ => panic!("unexpected target event {e:?}"),
                    }
                }
                assert_eq!(
                    f.script.removed(0),
                    !magnet && hit && f.items.cars[1].hit_until == 0
                );
                if magnet {
                    assert_eq!(f.items.cars[0].slot, Some(Item::Magnet));
                } else if cast.is_some() {
                    assert_eq!(f.items.cars[0].slot, None);
                }
                if let Some(v) = frame.verdict {
                    assert!(frame.driver.finish_ms.is_some());
                    assert!(v.elapsed_ms <= f.drill.limit_ms());
                    assert_eq!(v.passed, success);
                    eprintln!(
                        "step={step} hit={hit} finish={:?} {v:?}",
                        frame.driver.finish_ms
                    );
                    end = Some(v);
                    break;
                }
            }
            #[cfg(feature = "desktop")]
            if !magnet {
                assert_eq!(lifted, success);
                assert_eq!(
                    media.placement("target", 0, media.view.now).is_none(),
                    success
                );
            }
            assert_eq!(hit, success);
            assert_eq!(cast.is_some(), !magnet || success);
            assert_eq!(end.map(|v| v.passed), Some(success));
            check_save(&s, end.filter(|v| v.passed).map(|v| v.elapsed_ms));
        }
    }
    Ok(())
}

// Follow the route between pickups, then point at the next authored dummy
// until the reticle locks. No item, pose, timer or gate injections.
fn steer(s: &mut Session, tick: u32, target: usize) -> Result<Action, String> {
    let o = s.observe(DRIVER)?;
    let Simulation::Targets(f) = &mut s.simulation else {
        unreachable!()
    };
    let lookahead = match tick {
        0..340 => 25.,
        340..570 => 66.,
        _ if f.drill == Drill::P2626Series && target == 4 => 61.,
        _ => 60.,
    };
    let car = f.items.cars[0];
    let boost = target != 0
        && match car.aim {
            Aim::Idle => car.slot.is_some(),
            Aim::Locked(index) => index != target,
            _ => true,
        };
    let point = if boost {
        Some(f.layout.targets[target - 1].pos)
    } else {
        f.grid.sample_ahead(0, [lookahead])?[0]
    };
    let x = point.map_or_else(
        || o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0],
        |p| {
            (0..3)
                .map(|i| (p[i] as f32 - o.position[i]) * o.right[i])
                .sum::<f32>()
        },
    );
    Ok(Action {
        forward: tick >= 186,
        left: x > 1.,
        right: x < -1.,
        boost,
        ..Default::default()
    })
}

#[test]
#[ignore = "requires P3563 CN school pack"]
fn series_replays_one_early_release_with_the_same_goal() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(20, dir.path())?;
    let data = pack(3563);
    let mut client = Client::open_with_region(&data, Region::Cn)?;
    let graph = parse_track(&client.read_track(&s.course().track)?.bytes)?;
    let cube = graph
        .root_course()
        .unwrap()
        .placement_ids()
        .filter_map(|id| graph.object(id))
        .filter(|row| row["kind"] == "ToItemCube")
        .nth(field(&s).layout.magnet_cube.unwrap())
        .unwrap();
    assert_eq!(cube["name"], "ic05");
    assert_eq!(cube["instanceOrdinal"], 5);
    let mut controls = Vec::new();
    let mut goal = None;
    for miss in [false, true] {
        reset(&mut s)?;
        let mut pickups = Vec::new();
        let mut hits = Vec::new();
        let mut misses = 0;
        let mut beam = false;
        let mut end = None;
        for tick in 1..1700 {
            let action = if miss {
                let mut a: Action = controls[tick - 1];
                if pickups.len() == 3 && (field(&s).previous.boost || misses > 0) {
                    a.boost = false;
                }
                a
            } else {
                let a = steer(&mut s, tick as u32, pickups.len())?;
                controls.push(a);
                a
            };
            let frame = s.advance(action, false, false)?;
            let f = field(&s);
            for e in &f.items.events {
                match e.outcome {
                    Outcome::Pickup(index) => pickups.push((index, e.item)),
                    Outcome::Hit => {
                        assert!(frame.verdict.is_none());
                        assert_eq!(e.item, Item::Rocket);
                        hits.push(e.target);
                    }
                    Outcome::Miss => misses += 1,
                    Outcome::Cast if e.item == Item::Magnet => {
                        assert_eq!(e.target, 6);
                        beam = true;
                    }
                    _ => {}
                }
            }
            assert!(!f.script.removed(5));
            if let Some(v) = frame.verdict {
                assert!(frame.driver.finish_ms.is_some() && v.elapsed_ms <= 23500);
                assert_eq!(v.passed, !miss);
                eprintln!("series hits={hits:?} {v:?}");
                end = Some(v.elapsed_ms);
                break;
            }
        }
        assert_eq!(
            pickups,
            [
                (0, Item::Rocket),
                (1, Item::Rocket),
                (2, Item::Rocket),
                (5, Item::Rocket),
                (3, Item::Rocket),
                (4, Item::Magnet)
            ]
        );
        assert!(beam);
        assert_eq!(misses, usize::from(miss));
        if miss {
            assert_eq!(hits, [1, 2, 4, 5]);
            assert_eq!(end, goal);
        } else {
            assert_eq!(hits, [1, 2, 3, 4, 5]);
            assert!(end.is_some());
            goal = end;
        }
        check_save(&s, goal);
    }
    Ok(())
}

#[test]
#[ignore = "requires three classic CN school packs"]
fn classic_target_rows_and_callbacks() -> Result<(), String> {
    for version in [1141, 1243, 1616] {
        let data = pack(version);
        let mut client = Client::open_with_region(&data, Region::Cn)?;
        let table = document(&mut client, "etc/riderSchool/riderSchool@cn.bml")?;
        for (id, drill, model, state) in [
            (3, Drill::ClassicMissile, Some("target2"), 2),
            (5, Drill::ClassicWater, None, 2),
            (8, Drill::ClassicMagnet, Some("iron"), 1),
        ] {
            let row = rows(&table, "item")
                .find(|r| attr(r, "id").unwrap().parse::<u8>() == Ok(id))
                .unwrap();
            assert_eq!(classic(id, row), Some(drill));
            assert!(select(id, row).is_none());
            assert_eq!(attr(row, "targetName"), model);
            for key in [
                "time",
                "track",
                "itemslot0",
                "targetName",
                "nonLimitItem",
                "startTutoScene",
                "itemslot1",
                "step",
            ] {
                let mut altered = row.clone();
                altered["attributes"]
                    .as_array_mut()
                    .unwrap()
                    .insert(0, serde_json::json!({"name":key,"value":"unexpected"}));
                assert_eq!(classic(id, &altered), None, "{version} {id} {key}");
            }
            let item = drill.slot().unwrap();
            let mut script = Script::new(drill);
            script.classic(ClassicEvent::Section);
            script.classic(ClassicEvent::TargetDied);
            script.classic(ClassicEvent::Item {
                item,
                state: 3 - state,
            });
            script.classic(ClassicEvent::Item {
                item: Item::Shield,
                state: 2,
            });
            assert_eq!(script.verdict(false, 0, false), None);
            assert_eq!(script.verdict(true, 0, false), (id != 3).then_some(false));
            script.classic(ClassicEvent::Item { item, state });
            assert_eq!(script.verdict(false, 1, false), (id == 3).then_some(true));
            assert_eq!(script.verdict(id != 3, drill.limit_ms(), false), Some(true));
        }
    }
    Ok(())
}

// Release one shot facing away, then steer and hold for a lock.
fn missile_input(pass: bool, tick: u32) -> Action {
    Action {
        forward: pass && tick >= 186,
        right: pass && (201..250).contains(&tick),
        boost: tick == 193 || (pass && (211..219).contains(&tick)),
        ..Default::default()
    }
}

fn classic_input(s: &mut Session, id: u8, pass: bool, tick: u32) -> Result<Action, String> {
    if id == 3 {
        return Ok(missile_input(pass, tick));
    }
    let o = s.observe(DRIVER)?;
    let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
    let aim_away = id == 8 && !pass && tick < 230;
    let shot = match id {
        5 if pass => 319,
        5 => 350,
        8 => 211,
        _ => unreachable!(),
    };
    Ok(Action {
        forward: tick >= 186,
        left: if aim_away { tick >= 189 } else { x > 2. },
        right: !aim_away && x < -2.,
        boost: tick == shot,
        ..Default::default()
    })
}

#[test]
#[ignore = "requires three classic CN school packs"]
fn classic_target_drives() -> Result<(), String> {
    for version in [1141, 1243, 1616] {
        drive_single_targets(version)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P872 CN challenge pack"]
fn exam_single_targets() -> Result<(), String> {
    drive_single_targets(872)
}

fn drive_single_targets(version: u16) -> Result<(), String> {
    let exam = version == 872;
    for (id, key) in [(3, 4), (5, 0x11), (8, 0x14)] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::enter(
            &pack(version),
            dir.path(),
            if exam { Id::Exam(key) } else { Id::School(id) },
            if exam { "practiceR4" } else { "solid5" },
            if exam { "dao" } else { "bazzi" },
        )?;
        assert_eq!(s.course().kind, Kind::Targets);
        assert_eq!(s.roster().entries().len(), 1);
        assert_eq!(field(&s).layout.targets.len(), 1);
        let drill = field(&s).drill;
        for pass in [false, true] {
            reset(&mut s)?;
            let mut outcomes = Vec::new();
            let mut prompts = 0;
            let mut cast = None;
            let mut locked = false;
            let mut water_gate = false;
            let mut in_range = None;
            let mut marked = None;
            for tick in 1..2200 {
                let action = if exam && id == 3 && pass {
                    Action {
                        forward: tick >= 186,
                        right: (201..235).contains(&tick),
                        boost: tick == 193 || (211..226).contains(&tick),
                        ..Default::default()
                    }
                } else {
                    classic_input(&mut s, id, pass, tick)?
                };
                let frame = s.advance(action, false, false)?;
                let f = field(&s);
                assert_eq!(frame.driver.slot_count, 1);
                for cue in frame.cues {
                    assert!(
                        matches!(cue, LessonAction::ShowAction { name: "아이템_미사일", at_ms } if at_ms == frame.driver.time_ms as u32)
                    );
                    prompts += 1;
                }
                let car = f.items.cars[0];
                locked |= car.aim == Aim::Locked(1);
                if id == 5 {
                    water_gate |= f
                        .grid
                        .gate_events()
                        .iter()
                        .any(|g| g.slot == 0 && g.pass.gate == 2);
                    if let Some(c) = f.items.casts.iter().find(|c| c.phase == "set") {
                        in_range = Some(game::diff(c.from, f.layout.targets[0].pos) <= 100.);
                    }
                }
                for e in &f.items.events {
                    assert_eq!(e.owner, 0);
                    assert_eq!(Some(e.item), drill.slot());
                    outcomes.push(e.outcome);
                    match e.outcome {
                        Outcome::Cast => {
                            assert!(cast.replace(e.id).is_none());
                            if id != 5 {
                                assert!(locked);
                                assert_eq!(e.target, 1);
                            }
                            if id == 8 {
                                let beam = f.items.casts.iter().find(|c| c.id == e.id).unwrap();
                                assert_eq!(beam.impact - beam.start, 3000);
                            }
                        }
                        Outcome::Hit => {
                            assert_eq!((e.target, e.cast), (1, cast));
                            assert_ne!(id, 8);
                        }
                        Outcome::Miss => assert!(matches!(id, 3 | 8)),
                        _ => panic!("unexpected event {e:?}"),
                    }
                }
                let consumed = match id {
                    3 => false,
                    5 => cast.is_some(),
                    _ => tick >= 211,
                };
                assert_eq!(car.slot, if consumed { None } else { drill.slot() });
                assert_eq!(
                    f.script.removed(0),
                    exam && id == 3 && outcomes.contains(&Outcome::Hit)
                );
                let goal = frame.driver.finish_ms.is_some();
                let hit = match id {
                    8 => cast.is_some(),
                    _ => outcomes.contains(&Outcome::Hit),
                };
                assert_eq!(f.script.verdict(true, 0, false) == Some(true), hit);
                if hit && marked.is_none() {
                    assert!(!goal);
                    assert_eq!(frame.verdict.is_some(), id == 3);
                    marked = Some(frame.driver.elapsed_ms as u32);
                }
                if let Some(v) = frame.verdict {
                    eprintln!(
                        "P{version} {:?} {outcomes:?} M={marked:?} G={:?} {v:?}",
                        s.course().key,
                        frame.driver.finish_ms
                    );
                    assert_eq!(v.passed, pass);
                    assert_eq!(goal, id == 5 || (id == 8 && (exam || pass)));
                    if pass {
                        let limit = drill.limit_ms();
                        for ms in [limit - 1, limit, limit + 1] {
                            assert_eq!(f.script.verdict(goal, ms, false), Some(ms <= limit));
                        }
                        assert_eq!(f.script.verdict(goal, limit, true), Some(false));
                    }
                    break;
                }
            }
            let v = s.verdict().expect("missing target verdict");
            assert_eq!(prompts, usize::from(id == 3 && !exam));
            assert_eq!(marked.is_some(), pass);
            if id == 5 {
                assert!(water_gate);
                assert_eq!(in_range, Some(pass));
            }
            use Outcome::*;
            let expected: &[_] = match (id, pass) {
                (3, true) => &[Miss, Cast, Hit],
                (3, false) | (8, false) => &[Miss],
                (5, true) => &[Cast, Hit],
                _ => &[Cast],
            };
            assert_eq!(outcomes, expected);
            check_save(&s, pass.then_some(v.elapsed_ms));
        }
        reset(&mut s)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires P872 CN challenge pack"]
fn exam_series_drive() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&pack(872), dir.path(), Id::Exam(0x31), "practiceR4", "dao")?;
    let four = &[1, 2, 3, 4][..];
    let iron = &[6][..];
    let all = &[1, 2, 3, 4, 5][..];
    for expected in [four, iron, all] {
        reset(&mut s)?;
        let mut pickups = Vec::new();
        let mut hits = Vec::new();
        let mut casts = 0;
        for tick in 1..=1950 {
            // Save a rocket for the post on the last straight, or aim at
            // each successive target as soon as we collect its rocket.
            let target = if expected == iron {
                if tick > 1350 && casts == 0 {
                    6
                } else {
                    0
                }
            } else if expected == four && pickups.len() == 5 {
                0
            } else {
                pickups.len()
            };
            let mut action = steer(&mut s, tick, target)?;
            if expected == all && (1100..1103).contains(&tick) {
                // Move inside the fifth rocket's pickup radius.
                action.left = true;
                action.right = false;
            }
            if expected == four && pickups.len() == 5 {
                action.forward = false;
            }
            let frame = s.advance(action, false, false)?;
            let f = field(&s);
            assert_eq!(frame.driver.slot_count, 2);
            for e in &f.items.events {
                match e.outcome {
                    Outcome::Pickup(index) => pickups.push((index, e.item)),
                    Outcome::Cast => {
                        assert_eq!(e.item, Item::Rocket);
                        casts += 1;
                    }
                    Outcome::Hit => {
                        assert_eq!(e.item, Item::Rocket);
                        hits.push(e.target);
                        assert_eq!(frame.verdict.is_some(), hits.len() == 5);
                    }
                    _ => panic!("unexpected exam event {e:?}"),
                }
            }
            assert!(!f.script.removed(5));
            if let Some(v) = frame.verdict {
                eprintln!(
                    "exam hits={hits:?} pickups={pickups:?} finish={:?} {v:?}",
                    frame.driver.finish_ms
                );
                assert_eq!(hits, expected);
                assert_eq!(casts, hits.len());
                assert_eq!(v.passed, hits.len() == 5);
                if v.passed {
                    assert!(v.elapsed_ms <= 27000 && frame.driver.finish_ms.is_none());
                    assert_eq!(pickups, [0, 1, 2, 5, 3].map(|i| (i, Item::Rocket)));
                } else if expected == iron {
                    assert!(frame.driver.finish_ms.is_some());
                } else {
                    assert!(v.elapsed_ms > 27000);
                    assert_eq!(pickups.last(), Some(&(4, Item::Magnet)));
                }
                check_save(&s, v.passed.then_some(v.elapsed_ms));
                break;
            }
        }
        assert!(s.verdict().is_some());
        assert!(s.advance(Action::default(), false, false).is_err());
    }
    reset(&mut s)?;
    Ok(())
}

#[test]
#[ignore = "requires P872 CN challenge pack"]
fn exam_factory_targets() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&pack(872), dir.path(), Id::Exam(0x17), "practiceR4", "dao")?;
    assert_eq!(field(&s).layout.targets.len(), 2);
    assert_eq!(field(&s).bank.rules.cubes.len(), 8);
    for both in [false, true] {
        reset(&mut s)?;
        let mut hits = Vec::new();
        let mut pickups = Vec::new();
        let mut casts = Vec::new();
        for tick in 1..=4000 {
            let target = match hits.len() {
                0 => 1,
                1 if both => 2,
                _ => 0,
            };
            let action = steer(&mut s, tick, target)?;
            let frame = s.advance(action, false, false)?;
            let f = field(&s);
            assert!(frame.cues.is_empty());
            assert_eq!(frame.driver.slot_count, 2);
            for e in &f.items.events {
                assert_eq!((e.owner, e.item), (0, Item::Rocket));
                match e.outcome {
                    Outcome::Pickup(i) => pickups.push(i),
                    Outcome::Cast => casts.push(e.target),
                    Outcome::Hit => {
                        hits.push(e.target);
                        assert!(f.script.removed(usize::from(e.target) - 1));
                        assert_eq!(frame.verdict.is_some(), hits.len() == 2);
                    }
                    _ => panic!("unexpected event {e:?}"),
                }
            }
            if let Some(v) = frame.verdict {
                assert_eq!(v.passed, both);
                assert_eq!(frame.driver.finish_ms.is_some(), !both);
                assert_eq!(pickups, [1, 5]);
                assert_eq!(casts, hits);
                assert_eq!(hits, if both { vec![1, 2] } else { vec![1] });
                for ms in [59999, 60000, 60001] {
                    assert_eq!(
                        f.script.verdict(!both, ms, false),
                        Some(both && ms <= 60000)
                    );
                }
                eprintln!("exam 17 hits={hits:?} {v:?}");
                break;
            }
        }
        let v = s.verdict().unwrap();
        check_save(&s, both.then_some(v.elapsed_ms));
    }
    reset(&mut s)
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_target_rows_are_pack_specific() -> Result<(), String> {
    let data = pack(2626);
    let mut client = Client::open_with_region(&data, Region::Cn)?;
    let table = document(&mut client, "etc_/riderSchool/riderSchool@cn.xml")?;
    for (step, drill) in [
        (5, Drill::P2626Magnet),
        (11, Drill::P2626Water),
        (4, Drill::P2626Missile),
        (20, Drill::P2626Series),
    ] {
        let key = Id::School(step);
        let number = step.to_string();
        let row = rows(&table, "item")
            .find(|r| attr(r, "step") == Some(&number))
            .unwrap();
        assert_eq!(p2626(key, row), Some(drill));
        assert_eq!(select(step, row), None);
        for name in [
            "step",
            "id",
            "track",
            "speed",
            "time",
            "lap",
            "itemSlotCnt",
            "itemslot0",
            "itemslot1",
            "itemslot2",
            "targetName",
            "goalArrow",
            "targetArrow",
            "wrongWayOff",
            "hideMiniMap",
            "showTimeUI",
            "nonLimitItem",
            "startTutoScene",
            "cubeItem",
            "oneTime",
        ] {
            let mut altered = row.clone();
            let value = match (step, name) {
                (5, "time") => "5500",
                (11, "time") => "8000",
                (20, "time") => "23500",
                _ => "unexpected",
            };
            let attrs = altered["attributes"].as_array_mut().unwrap();
            attrs.retain(|a| a["name"] != name);
            attrs.push(serde_json::json!({"name":name,"value":value}));
            assert_eq!(p2626(key, &altered), None, "{step} {name}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_target_drives() -> Result<(), String> {
    use Outcome::{Cast, Hit, Miss};
    for step in [5, 11, 4] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::enter(
            &pack(2626),
            dir.path(),
            Id::School(step),
            "kart_/baramX",
            "dao",
        )?;
        assert_eq!(s.course().kind, Kind::Targets);
        assert_eq!(s.roster().entries().len(), 1);
        assert_eq!(field(&s).layout.targets.len(), 1);
        let drill = field(&s).drill;
        let missile = step == 4;
        let water = step == 11;
        for pass in [false, true] {
            reset(&mut s)?;
            let mut events = Vec::new();
            let mut prompts = 0;
            let mut locked = false;
            let mut in_range = None;
            let mut water_gate = false;
            let mut hit = None;
            for tick in 1..2200 {
                let mut action = if missile {
                    missile_input(pass, tick)
                } else {
                    let o = s.observe(DRIVER)?;
                    let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
                    Action {
                        forward: tick >= 186,
                        left: x > 2.,
                        right: x < -2.,
                        boost: if water {
                            // A second press within range cannot refill a spent bomb.
                            let shot = if pass { 310 } else { 300 };
                            tick == shot || tick == 319
                        } else {
                            tick == 211 || (!pass && tick > 211)
                        },
                        ..Default::default()
                    }
                };
                action.swap = tick == 190;
                let frame = s.advance(action, false, false)?;
                let f = field(&s);
                for cue in frame.cues {
                    assert!(matches!(
                        cue,
                        LessonAction::ShowAction {
                            name: "아이템_미사일",
                            ..
                        }
                    ));
                    prompts += 1;
                }
                assert_eq!(frame.driver.slot_count, 1);
                let car = f.items.cars[0];
                locked |= car.aim == Aim::Locked(1);
                if water {
                    water_gate |= f.grid.gate_events().iter().any(|e| e.pass.gate == 2);
                    if let Some(c) = f.items.casts.iter().find(|c| c.phase == "set") {
                        in_range = Some(game::diff(c.from, f.layout.targets[0].pos) <= 100.);
                    }
                }
                for e in &f.items.events {
                    assert_eq!(e.owner, 0);
                    assert_eq!(Some(e.item), drill.slot());
                    assert!(frame.verdict.is_none());
                    if e.outcome == Hit || (!water && e.outcome == Cast) {
                        assert_eq!(e.target, 1);
                    }
                    if e.outcome == Hit {
                        hit = Some(tick);
                    }
                    events.push(e.outcome);
                }
                if water {
                    let recovered = hit.is_some_and(|at| tick >= at + 125);
                    assert_eq!(f.script.removed(0), recovered);
                    assert_eq!(f.script.verdict(true, 0, false), Some(hit.is_some()));
                }
                assert_eq!(
                    car.slot,
                    if water && !events.is_empty() {
                        None
                    } else {
                        drill.slot()
                    }
                );
                if let Some(v) = frame.verdict {
                    assert_eq!(v.passed, pass);
                    assert_eq!(frame.driver.lap > 1, water || (step == 5 && pass));
                    assert_eq!(v.elapsed_ms <= drill.limit_ms(), water || pass);
                    if missile && pass {
                        assert_eq!(hit, Some(tick - 1));
                        assert!(frame.driver.finish_ms.is_none());
                    }
                    break;
                }
            }
            assert_eq!(s.verdict().map(|v| v.passed), Some(pass));
            assert_eq!(prompts, usize::from(missile));
            assert_eq!(locked, step == 5 || (missile && pass));
            assert_eq!(water_gate, water);
            assert_eq!(in_range, water.then_some(pass));
            let expected: &[_] = match (step, pass) {
                (4, false) => &[Miss],
                (4, true) => &[Miss, Cast, Hit],
                (5, false) => &[],
                (5, true) | (11, false) => &[Cast],
                (11, true) => &[Cast, Hit],
                _ => unreachable!(),
            };
            assert_eq!(events, expected);
            check_save(&s, None);
        }
        reset(&mut s)?;
        assert!(
            !s.advance(Action::default(), false, true)?
                .verdict
                .unwrap()
                .passed
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P2626_DATA"]
fn p2626_series_drive() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(
        &pack(2626),
        dir.path(),
        Id::School(20),
        "kart_/baramX",
        "dao",
    )?;
    assert_eq!(field(&s).drill, Drill::P2626Series);
    assert_eq!(s.course().limit_ms, Some(24000));
    assert_eq!(s.roster().entries().len(), 1);
    assert_eq!(field(&s).items.cars.len(), 7);
    assert!(
        !s.advance(Action::default(), false, true)?
            .verdict
            .unwrap()
            .passed
    );
    let mut crossing = None;
    let mut controls = vec![];
    for miss in [false, true] {
        reset(&mut s)?;
        let mut grants = vec![];
        let mut hits = vec![];
        let mut misses = 0;
        let mut beam = false;
        for tick in 1..1800 {
            let a = if miss {
                let mut a: Action = controls[tick - 1];
                if grants.len() == 3 && (field(&s).previous.boost || misses > 0) {
                    a.boost = false;
                }
                a
            } else {
                let a = steer(&mut s, tick as u32, grants.len())?;
                controls.push(a);
                a
            };
            let previous = field(&s).items.cars[0].slot;
            let f = s.advance(a, false, false)?;
            let q = field(&s);
            if let Some(item) = q.items.cars[0].slot.filter(|_| previous.is_none()) {
                grants.push(item);
            }
            for e in &q.items.events {
                match e.outcome {
                    Outcome::Hit => {
                        assert_eq!(e.item, Item::Rocket);
                        hits.push(e.target);
                    }
                    Outcome::Miss => misses += 1,
                    Outcome::Cast if e.item == Item::Magnet => {
                        beam = e.target == 6;
                    }
                    _ => {}
                }
            }
            if let Some(v) = f.verdict {
                eprintln!("P2626 series {miss} {grants:?} {hits:?} {misses} {beam} {v:?}");
                assert!(f.driver.lap > 1 && v.elapsed_ms <= 24000);
                assert_eq!(*crossing.get_or_insert(v.elapsed_ms), v.elapsed_ms);
                assert_eq!(v.passed, !miss);
                assert!(!q.script.removed(5));
                break;
            }
        }
        assert!(s.verdict().is_some() && beam);
        assert_eq!(
            grants,
            [
                Item::Rocket,
                Item::Rocket,
                Item::Rocket,
                Item::Rocket,
                Item::Rocket,
                Item::Magnet
            ]
        );
        assert_eq!(misses, usize::from(miss));
        assert_eq!(
            hits,
            if miss {
                vec![1, 2, 4, 5]
            } else {
                vec![1, 2, 3, 4, 5]
            }
        );
        s.save()?;
        assert!(s.progress().completion_ms(s.course()).is_none());
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_target_media_follows_the_aim_shot_hit_and_retry() -> Result<(), String> {
    use openkart_rules::item_presentation::place_world_matrix;
    let data = pack(3563);
    let mut client = Client::open_with_region(&data, Region::Cn)?;
    let dir = tempfile::tempdir().unwrap();
    let mut session = open(4, dir.path())?;
    let mut media = session.load_item_media(&mut client)?.unwrap();
    assert_eq!(media.models["target"], "stage_/riderSchoolItem/target2.1s");
    let target = &field(&session).layout.targets[0];
    let expected = Some((place_world_matrix(target.anchor), None));
    assert_eq!(media.placement("target", 0, 0), expected);
    assert_eq!(media.positions[1], target.pos);
    // The painted side of target2 faces local -Y and looks toward the grid.
    let m = expected.unwrap().0;
    let to_grid = [0, 2].map(|i| media.positions[0][i] - target.pos[i]);
    let dot = -m[4] * to_grid[0] - m[6] * to_grid[1];
    assert!(dot > 0.95 * to_grid[0].hypot(to_grid[1]));

    let mut locked = false;
    let mut in_flight = false;
    for tick in 1..400 {
        let frame = session.advance_local(
            Action {
                forward: tick >= 186,
                right: (201..250).contains(&tick),
                boost: (211..219).contains(&tick),
                ..Default::default()
            },
            false,
        )?;
        session.project_items(&mut media, &frame.driver)?;
        assert_eq!(media.view.slots[0].0, frame.driver.slots);
        locked |= media.view.aim(0) == Some(Some(1));
        in_flight |= media.placement("rocket", 0, media.view.now).is_some();
        if let Some(verdict) = frame.verdict {
            assert!(verdict.passed);
            break;
        }
        assert_eq!(media.placement("target", 0, media.view.now), expected);
    }
    assert!(locked && in_flight);
    assert!(session.verdict().is_some_and(|v| v.passed));
    session.lock_driver_motion()?;
    let mut lifted = false;
    for _ in 1..=200 {
        let f = session.advance_finish()?;
        session.project_items(&mut media, &f)?;
        if let Some((pose, _)) = media.placement("target", 0, media.view.now) {
            lifted |= pose[13] > m[13] + 1.;
        }
    }
    assert!(lifted);
    assert!(media.placement("target", 0, media.view.now).is_none());
    reset(&mut session)?;
    media.reset();
    session.project_items(&mut media, &field(&session).driver())?;
    assert_eq!(media.placement("target", 0, 0), expected);
    assert_eq!(media.view.aim(0), None);
    assert!(media.view.active.is_empty());
    Ok(())
}

#[cfg(feature = "desktop")]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_target_media_keeps_the_series_iron_separate_from_rocket_targets() -> Result<(), String> {
    let data = pack(3563);
    let mut client = Client::open_with_region(&data, Region::Cn)?;
    let dir = tempfile::tempdir().unwrap();
    for (step, model, count) in [(5, "iron", 1), (11, "target", 1), (20, "target2", 5)] {
        let mut session = open(step, dir.path())?;
        let media = session.load_item_media(&mut client)?.unwrap();
        assert_eq!(
            media.models["target"],
            format!("stage_/riderSchoolItem/{model}.1s")
        );
        assert_eq!(media.instances("target"), count);
        assert_eq!(media.cubes.len(), field(&session).bank.rules.cubes.len());
        assert_eq!(media.models.contains_key("school-iron"), step == 20);
        if step == 20 {
            assert_eq!(
                media.models["school-iron"],
                "stage_/riderSchoolItem/iron.1s"
            );
            assert_eq!(
                media.placement("school-iron", 0, 0),
                Some((
                    openkart_rules::item_presentation::place_world_matrix(
                        field(&session).layout.targets[5].anchor
                    ),
                    None
                ))
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_slot_key_never_fires_or_holds_an_item() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let data = pack(3563);
    let courses = crate::lessons::list(&data)?;
    for step in [4, 5, 9, 11] {
        let id = Id::School(step);
        let kart = courses
            .iter()
            .find(|course| course.key == id)
            .and_then(|course| course.school_kart.as_deref())
            .ok_or("Missing school kart")?;
        let mut s = Session::enter(&data, dir.path(), id, kart, "dao")?;
        let opening = s.observe(DRIVER)?.slots[0];
        assert!(opening >= 0.);
        for tick in 1..=215 {
            let f = s.advance(
                Action {
                    swap: (208..211).contains(&tick),
                    ..Default::default()
                },
                false,
                false,
            )?;
            assert!(f.verdict.is_none());
            if tick >= 208 {
                assert_eq!(f.driver.phase, 2);
                assert_eq!(f.driver.slots[0], f64::from(opening), "school-{step}");
                match &s.simulation {
                    Simulation::Targets(field) => {
                        assert!(field.items.events.is_empty());
                        assert_eq!(field.items.presentation().aim(0), None);
                    }
                    Simulation::Items(_) => {}
                    _ => unreachable!(),
                }
            }
        }
        let fire = s.advance(
            Action {
                boost: true,
                ..Default::default()
            },
            false,
            false,
        )?;
        if step == 9 || step == 11 {
            assert!(fire.driver.slots[0] < 0.);
        } else {
            let f = field(&s);
            assert!(f.items.presentation().aim(0).is_some(), "school-{step}");
            s.advance(
                Action {
                    swap: true,
                    ..Default::default()
                },
                false,
                false,
            )?;
            assert_eq!(field(&s).items.presentation().aim(0), None);
        }
        s.retry()?;
        assert_eq!(s.observe(DRIVER)?.slots[0], opening);
        check_save(&s, None);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_rocket_acquires_in_target_order_then_tracks_the_better_candidate() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(20, dir.path())?;
    for tick in 1..800 {
        let input = steer(&mut s, tick, 0)?;
        s.advance(input, false, false)?;
        if field(&s).items.cars[0].slot == Some(Item::Rocket) {
            break;
        }
    }
    assert_eq!(field(&s).items.cars[0].slot, Some(Item::Rocket));
    // Both targets are in the firing cone. The first is farther away
    // and off center. Leave item pickup, scoring and launch to the grid.
    let Simulation::Targets(f) = &mut s.simulation else {
        unreachable!()
    };
    for (i, target) in f.layout.targets.iter_mut().enumerate() {
        let mut pose = f.grid.frames()[0];
        let (distance, side) = match i {
            0 => (100., 4.),
            1 => (50., 0.),
            _ => (-50., 0.),
        };
        for axis in 0..3 {
            pose.position[axis] += distance * pose.forward[axis] + side * pose.right[axis];
        }
        *target = Target::at_driver(&pose);
    }
    let held = Action {
        boost: true,
        ..Action::default()
    };
    s.advance(held, false, false)?;
    assert_eq!(
        field(&s).items.cars[0].aim,
        Aim::Locked(1),
        "first candidate"
    );
    s.advance(held, false, false)?;
    assert_eq!(field(&s).items.cars[0].aim, Aim::Locked(2), "better score");
    s.advance(Action::default(), false, false)?;
    assert!(field(&s)
        .items
        .events
        .iter()
        .any(|e| e.outcome == Outcome::Cast && e.target == 2));
    Ok(())
}
