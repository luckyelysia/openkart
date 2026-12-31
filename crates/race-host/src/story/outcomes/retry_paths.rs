use super::*;

fn restart(m: &mut Mission, s: &mut HeadlessSession) -> Result<(), String> {
    let generation = s.last.revision.generation;
    m.restart()?;
    s.restart(0.)?;
    assert_eq!(s.last.revision.generation, generation + 1);
    assert!(s.story_fleet.is_none());
    assert!(m.report.reason.is_none() && m.report.finish_ms.is_none());
    assert_eq!(m.report.checkpoints, 0);
    assert_eq!(m.report.limit_ms, m.initial_limit);
    assert!(m.report.checkpoint_speed.is_none());
    assert!(m.rider_results.is_empty());
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn last_lap_speed_failure_clears_before_retry() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_camelot:11:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    assert_eq!(m.laps, 3);
    let sections = &s.story_track.as_ref().unwrap().sections;
    let gates: Vec<_> = (1..=5)
        .map(|n| {
            sections
                .iter()
                .position(|v| *v == format!("checkPoint{n}"))
                .unwrap() as u32
        })
        .collect();
    for lap in 1..=3 {
        s.last.lap = lap;
        for &gate in &gates {
            s.last.section = gate;
            let goal = m.checkpoint.as_ref().unwrap().next_speed().unwrap();
            s.last.speed_kmh = if m.report.checkpoints == 14 {
                goal - 0.01
            } else {
                goal
            };
            frame(m, &mut s, 16)?;
        }
        if lap < 3 {
            frame(m, &mut s, 16)?;
            assert_eq!(m.report.checkpoints, lap * 5);
            assert!(m.report.reason.is_none());
        }
    }
    assert_eq!(m.report.reason, Some("speedBelowTarget"));
    assert_eq!(m.report.checkpoint_speed, Some([249., 250.]));
    assert!(!s.last.finished);
    restart(m, &mut s)?;
    assert_eq!(m.checkpoint.as_ref().unwrap().next_speed(), Some(185.));
    challenge(m, &mut s, "CheckpointMaxSpeed", "allSpeedGates")?;
    assert_eq!(m.report.checkpoints, 15);
    assert!(!s.last.finished);
    s.try_end()
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn retry_clears_bonus_and_replays_fractional_and_zero_gates() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, first_limit, second_limit, final_limit, count) in [
        ("chapter2:6:0", 19000, 29000, 130000, 12),
        ("chapter_jurassic:16:0", 18500, 26000, 81500, 10),
        // Seven physical gates. The unused trailing zero grants no eighth bonus.
        ("chapter_world:8:0", 27000, 39500, 95500, 7),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let sections = &s.story_track.as_ref().unwrap().sections;
        if id == "chapter_world:8:0" {
            assert!(sections.iter().any(|s| s == "checkPoint7"));
            assert!(!sections.iter().any(|s| s == "checkPoint8"));
        }
        let at = |name: &str| sections.iter().position(|v| v == name).unwrap() as u32;
        let (a, b) = (at("checkPoint1"), at("checkPoint2"));
        s.last.lap = 1;
        s.last.section = a;
        let initial = m.initial_limit.unwrap();
        frame(m, &mut s, initial)?;
        assert_eq!(m.report.limit_ms, Some(first_limit));
        s.last.section = b;
        let delta = first_limit + 1 - initial;
        frame(m, &mut s, delta)?;
        assert_eq!(m.report.reason, Some("timeout"));
        assert_eq!(m.report.passed, Some(false));
        assert_eq!(m.report.finish_ms, Some(first_limit + 1));
        assert_eq!(m.report.checkpoints, 2);
        assert_eq!(m.report.limit_ms, Some(second_limit));
        restart(m, &mut s)?;
        assert_eq!(m.checkpoint.as_ref().unwrap().bonus_ms(), 0);
        challenge(m, &mut s, "CheckpointTimeAttack", "finishLine")?;
        assert_eq!(m.report.checkpoints, count, "{id}");
        assert_eq!(m.report.limit_ms, Some(final_limit), "{id}");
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
fn item_fleet_loss_releases_opponents_before_a_new_finish() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, laps, cars) in [
        ("Castle_Episode1:5:0", 1, 1),
        ("chapter_god:17:0", 2, 3),
        ("chapter_mabinogi:14:0", 2, 1),
        ("chapter_olympos:5:0", 2, 5),
        ("extra1:20:0", 3, 1),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!((m.laps, m.report.opponents), (laps, cars), "{id}");
        for tick in 0..20000 {
            s.advance(f64::from(tick * TICK_MS), &[])?;
            if post_step(Some(m), &mut s)?.0 {
                break;
            }
        }
        eprintln!("{id} {:?} {:?}", m.report.reason, m.report.finish_ms);
        assert_eq!(m.report.reason, Some("opponentFinished"), "{id}");
        assert!(!s.last.finished && !m.rider_results.is_empty());
        let owner = s.story_fleet.unwrap();
        restart(m, &mut s)?;
        assert!(s
            .engine
            .story_fleet_command(owner, ScenarioRequest::observe())
            .is_err());
        assert!(m.report.lead_m.is_none());
        challenge(m, &mut s, "AiKart", "finishLine")?;
        assert_eq!(m.rider_results.len(), cars);
        assert!(m
            .rider_results
            .iter()
            .all(|(_, result)| *result == FinishOutcome::MissedTarget));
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
fn drive_retirement_is_a_deferred_surface_event() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;

    for id in [
        "chapter_boomhill:4:0",
        "chapter_boomhill:5:0",
        "chapter_boomhill:6:0",
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let roads = &s.story_track.as_ref().unwrap().road_surfaces;
        let n = s.engine.simulation_read(s.session, 2, 0, 0, 40, 1).unwrap()[0] as u32;
        let descriptors = s
            .engine
            .simulation_read(s.session, 2, 1, 0, 0, 4 * n)
            .unwrap();
        let triangles = s
            .engine
            .simulation_read(s.session, 0, 0, 0, 0, 12 * n)
            .unwrap();
        let ids: Vec<_> = descriptors
            .chunks_exact(4)
            .enumerate()
            .filter_map(|(i, d)| (roads[d[0] as usize] == "retire").then_some(i))
            .collect();
        let mut candidates: Vec<_> = ids
            .iter()
            .map(|&i| &triangles[i * 12..][..12])
            .filter(|t| t[10] > 0.1)
            .collect();
        let area =
            |t: &[f64]| ((t[3] - t[0]) * (t[8] - t[2]) - (t[6] - t[0]) * (t[5] - t[2])).abs();
        candidates.sort_by(|a, b| area(b).total_cmp(&area(a)));
        for attempt in 0..4 {
            if attempt != 0 {
                restart(m, &mut s)?;
            }
            for tick in 0..210 {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                assert!(!post_step(Some(m), &mut s)?.0);
            }
            let mut tick = 210;
            let mut hit = false;
            for t in candidates.iter().take(50) {
                let mut body = [0.; 6];
                for i in 0..3 {
                    body[i] = (t[i] + t[i + 3] + t[i + 6]) / 3.;
                }
                s.engine
                    .simulation_write(s.session, 1, 0, 0, 0, &body)
                    .unwrap();
                s.advance(f64::from(tick * TICK_MS), &[])?;
                tick += 1;
                let tri = s.engine.simulation_read(s.session, 2, 0, 0, 16, 1).unwrap()[0];
                hit = tri >= 0. && ids.contains(&(tri as usize));
                if hit && attempt == 3 {
                    s.last.lap = m.laps + 1;
                    s.last.finished = true;
                    if m.report.limit_ms.is_some() {
                        assert_eq!(post_step(Some(m), &mut s)?, (false, None));
                        s.last.revision.simulation += 1;
                        s.last.time_ms += 16.;
                    }
                    assert_eq!(post_step(Some(m), &mut s)?, (true, Some(true)));
                    assert_eq!(m.report.reason, Some("finishLine"));
                    break;
                }
                assert_eq!(post_step(Some(m), &mut s)?, (false, None));
                if hit {
                    assert_eq!(post_step(Some(m), &mut s)?, (false, None));
                    break;
                }
            }
            assert!(hit, "{id}");
            if attempt == 3 {
                continue;
            }
            s.advance(f64::from(tick * TICK_MS), &[])?;
            if attempt == 1 {
                s.last.lap = m.laps + 1;
                s.last.finished = true;
            } else if attempt == 2 {
                s.last.elapsed_ms = f64::from(m.initial_limit.unwrap()) + 1.;
            }
            assert_eq!(
                post_step(Some(m), &mut s)?,
                (true, Some(false)),
                "{id} attempt {attempt}"
            );
            assert_eq!(
                m.report.reason,
                Some(if attempt == 2 { "timeout" } else { "retire" })
            );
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
fn drive_lap_deadline_uses_the_next_update_only_for_timed_runs() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, kind, laps) in [
        ("chapter_tomb:9:0", "Shadow", 2),
        ("chapter_tomb:6:0", "Delivery", 3),
        ("chapter_tomb:2:0", "TimeAttack", 2),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.report.kind, kind);
        assert_eq!(m.laps, laps);
        match kind {
            "Delivery" => {
                assert_eq!(m.report.collision_limit, Some(5));
                assert_eq!(m.report.limit_ms, Some(100880));
            }
            "Shadow" => assert!(m.report.limit_ms.is_some_and(|t| t > 1)),
            _ => assert_eq!(m.report.limit_ms, None),
        }
        let limit = m.report.limit_ms.unwrap_or(180000);
        // Only the simulation revision advances on a same-millisecond update.
        // The first timed crossing is abandoned before the next lap read.
        for (crossing, next, expected) in [
            (limit, None, None),
            (limit - 1, Some(1), Some(true)),
            (limit, Some(0), Some(true)),
            (limit, Some(1), Some(false)),
            (limit + 1, None, Some(false)),
        ] {
            restart(m, &mut s)?;
            assert!(m.report.passed.is_none());
            s.last.lap = m.laps;
            s.last.elapsed_ms = f64::from(crossing - 1);
            s.last.time_ms = s.last.elapsed_ms + 3000.;
            assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
            s.last.revision.simulation += 1;
            s.last.elapsed_ms += 1.;
            s.last.time_ms += 1.;
            s.last.lap += 1;
            s.last.finished = true;
            let result = post_step(Some(m), &mut s)?;
            if kind == "TimeAttack" {
                assert_eq!(result, (true, Some(true)), "{id}");
                assert_eq!(m.report.reason, Some("finishLine"));
                assert_eq!(m.report.finish_ms, Some(crossing));
                continue;
            }
            if crossing > limit {
                assert_eq!(result, (true, Some(false)), "{id}");
                assert_eq!(m.report.reason, Some("timeout"));
                assert_eq!(m.report.finish_ms, Some(crossing));
                continue;
            }
            assert_eq!(result, (false, None), "{id}");
            assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
            assert!(m.report.finish_ms.is_none() && m.report.reason.is_none());
            let Some(delta) = next else { continue };
            s.last.revision.simulation += 1;
            s.last.time_ms += f64::from(delta);
            assert_eq!(post_step(Some(m), &mut s)?, (true, expected), "{id}");
            assert_eq!(m.report.finish_ms, Some(crossing + delta));
            let reason = if expected == Some(true) {
                "finishLine"
            } else {
                "timeout"
            };
            assert_eq!(m.report.reason, Some(reason));
            assert_eq!(s.last.elapsed_ms, f64::from(crossing));
            assert_eq!(m.report.collisions, 0);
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
fn timed_drives_read_the_lap_after_a_long_frame() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, kind) in [
        ("chapter_god2:7:0", "TimeAttack"),
        ("chapter_god2:14:0", "Shadow"),
        ("chapter_god2:18:0", "Delivery"),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.report.kind, kind);
        assert_eq!(m.laps, 3);
        let limit = m.report.limit_ms.unwrap();
        match kind {
            "TimeAttack" => assert_eq!(limit, 110_000),
            "Delivery" => {
                assert_eq!(limit, 120_000);
                assert_eq!(m.report.collision_limit, Some(10));
            }
            _ => assert!(limit > 500),
        }

        // An unfinished lap is still live at equality. The first later
        // observation without a crossing must fail on the running clock.
        s.last.lap = m.laps;
        s.last.elapsed_ms = f64::from(limit);
        s.last.time_ms = s.last.elapsed_ms + 3000.;
        assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
        s.last.revision.simulation += 1;
        s.last.time_ms += 250.;
        s.last.elapsed_ms += 250.;
        assert_eq!(post_step(Some(m), &mut s)?, (true, Some(false)), "{id}");
        assert_eq!(m.report.reason, Some("timeout"));
        assert_eq!(m.report.finish_ms, Some(limit + 250));

        // Inject observation intervals, keeping the physical finish clock
        // frozen. Only the next simulation revision may consume the lap.
        for (margin, gap, passed) in [
            (100, 100, true),
            (100, 250, false),
            (0, 500, false),
            (500, 250, true),
        ] {
            restart(m, &mut s)?;
            let crossing = limit - margin;
            s.last.lap = m.laps;
            s.last.elapsed_ms = f64::from(crossing - 16);
            s.last.time_ms = s.last.elapsed_ms + 3000.;
            assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
            s.last.revision.simulation += 1;
            s.last.time_ms += 16.;
            s.last.elapsed_ms += 16.;
            s.last.lap += 1;
            s.last.finished = true;
            assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
            assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
            assert!(m.report.finish_ms.is_none());
            s.last.revision.simulation += 1;
            s.last.time_ms += f64::from(gap);
            assert_eq!(post_step(Some(m), &mut s)?, (true, Some(passed)), "{id}");
            assert_eq!(s.last.elapsed_ms, f64::from(crossing));
            assert_eq!(m.report.finish_ms, Some(crossing + gap));
            let reason = if passed { "finishLine" } else { "timeout" };
            assert_eq!(m.report.reason, Some(reason), "{id}");
            s.last.revision.simulation += 1;
            s.last.time_ms += 500.;
            assert_eq!(post_step(Some(m), &mut s)?, (true, Some(passed)), "{id}");
            assert_eq!(m.report.finish_ms, Some(crossing + gap));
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
fn delivery_crash_at_the_limit_preempts_a_simultaneous_crossing() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter1:7:1", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    assert_eq!(m.report.kind, "Delivery");
    assert_eq!(m.report.collision_limit, Some(2));
    assert_eq!(m.report.limit_ms, Some(26_000));
    let forward = crate::InputEdge {
        action: crate::action::FORWARD,
        down: true,
    };
    for target in [1, 2, 1] {
        restart(m, &mut s)?;
        assert_eq!(m.report.collisions, 0);
        let mut moving = false;
        let mut seen = 0;
        for tick in 0..2000 {
            let edges = if !moving && s.last.elapsed_ms > 0. {
                moving = true;
                std::slice::from_ref(&forward)
            } else {
                &[]
            };
            s.advance(f64::from(tick * TICK_MS), edges)?;
            let crashes = s
                .engine
                .driving_events(s.session)
                .map_err(|e| e.to_string())?
                .1;
            if tick == 0 {
                assert_eq!(crashes, 0);
            }
            if crashes < target {
                assert_eq!(post_step(Some(m), &mut s)?, (false, None));
                seen = crashes;
                continue;
            }
            assert_eq!((seen, crashes), (target - 1, target));
            assert!(!s.last.finished);
            assert!(s.last.elapsed_ms < 26_000.);
            // The crash is real. Only the simultaneous crossing is scripted.
            s.last.lap = m.laps + 1;
            s.last.finished = true;
            let crossing = s.last.elapsed_ms;
            let result = post_step(Some(m), &mut s)?;
            assert_eq!(m.report.collisions, target);
            if target == 2 {
                assert_eq!(result, (true, Some(false)));
                assert_eq!(m.report.reason, Some("collisionLimit"));
                assert_eq!(m.report.finish_ms, Some(crossing.round() as u32));
            } else {
                assert_eq!(result, (false, None));
                assert!(m.report.reason.is_none());
                s.last.revision.simulation += 1;
                s.last.time_ms += 100.;
                assert_eq!(post_step(Some(m), &mut s)?, (true, Some(true)));
                assert_eq!(m.report.reason, Some("finishLine"));
                assert_eq!(m.report.finish_ms, Some(crossing.round() as u32 + 100));
            }
            break;
        }
        assert_eq!(m.report.collisions, target);
        assert!(m.report.passed.is_some());
    }
    s.try_end()
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn pursuit_crossing_still_checks_the_current_distance_before_the_lap() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for (id, tracing) in [("chapter_god2:8:0", true), ("chapter_northeu:1:0", false)] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.laps, 1);
        let limit = m.report.limit_ms.unwrap();
        assert!(limit > 1500);
        let rules = &m.pursuit.as_ref().unwrap().rules;
        assert_eq!(rules.max_distance_m(), 20.);
        let offset = rules.start_offset_ms();
        // Sample the actual recording, scripting only the player's position,
        // progress and observation clock. Abandon a pending lap on retry.
        for (far, margin, next) in [
            (false, 16, None),
            (true, 16, Some(16)),
            (false, 0, Some(16)),
            (false, 16, Some(16)),
            (false, limit - 2000, Some(16)),
        ] {
            restart(m, &mut s)?;
            for tick in 0..225 {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                if s.last.phase == 2 {
                    break;
                }
                assert_eq!(post_step(Some(m), &mut s)?, (false, None));
            }
            assert_eq!(s.last.phase, 2);
            let [x, y, z] = m.pursuit.as_mut().unwrap().sampler.sample(0.)?.position;
            s.last.elapsed_ms = 0.;
            s.last.position = [x, z, -y];
            s.last.local_distance = if tracing { -1000. } else { 1000. };
            assert_eq!(post_step(Some(m), &mut s)?, (false, None));
            let crossing = limit - margin;
            let at = f64::from(crossing);
            let [x, y, z] = m.pursuit.as_mut().unwrap().sampler.sample(at)?.position;
            s.last.revision.simulation += 1;
            s.last.elapsed_ms = at;
            s.last.time_ms += at;
            s.last.position = [x, z, -y];
            if far {
                s.last.position[0] += 21. * 8.;
            }
            s.last.route_lap = 1;
            s.last.lap = 2;
            s.last.finished = true;
            let result = post_step(Some(m), &mut s)?;
            assert_eq!(m.report.distance_m.unwrap() > 20., far, "{id}");
            if far && !tracing {
                assert_eq!(result, (true, Some(true)));
                assert_eq!(m.report.reason, Some("escaped"));
                assert_eq!(m.report.finish_ms, Some(crossing));
                assert_eq!(
                    m.report.finish_since_base_ms,
                    Some(i64::from(crossing) + i64::from(offset))
                );
                continue;
            }
            assert_eq!(result, (false, None), "{id}");
            assert_eq!(post_step(Some(m), &mut s)?, (false, None));
            let Some(delta) = next else { continue };
            s.last.revision.simulation += 1;
            s.last.time_ms += f64::from(delta);
            let decision = crossing + delta;
            let result = post_step(Some(m), &mut s)?;
            if far {
                assert_eq!(result, (true, Some(false)));
                assert_eq!(m.report.reason, Some("lostContact"));
            } else if margin == 0 {
                assert_eq!(result, (true, Some(false)));
                assert_eq!(m.report.reason, Some("timeout"));
            } else if !tracing && margin == 16 {
                // The recording is already ahead at this point. The same
                // loss of position at the deadline lost to timeout above.
                assert_eq!(result, (true, Some(false)));
                assert_eq!(m.report.reason, Some("caught"));
            } else {
                assert_eq!(result, (true, Some(true)), "{id} {:?}", m.report.reason);
                assert_eq!(
                    m.report.finish_since_base_ms,
                    Some(i64::from(decision) + i64::from(offset))
                );
            }
            assert_eq!(m.report.finish_ms, Some(decision));
            assert_eq!(s.last.elapsed_ms, at);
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
fn story_surface_verdict_follows_the_primary_contact_and_resets() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for id in [
        "chapter_black1:20:0",
        "chapter_tomb:15:0",
        "chapter_maple:8:0",
        "chapter_tomb:9:0",
        "chapter_tomb:3:0",
        "chapter_tomb:13:0",
        "chapter_nymph:10:0",
        "chapter_tomb:6:0",
        "chapter1:12:0",
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        let retires = !matches!(id, "chapter_tomb:6:0" | "chapter1:12:0");
        for retry in [false, true] {
            if retry {
                restart(m, &mut s)?;
            }
            let mut tick = 0;
            while s.last.elapsed_ms <= 0. {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                tick += 1;
                assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
                assert!(tick < 600, "{id}");
            }
            // Only change the tag under the actual primary wheel. Let the
            // production session select the triangle and judge the contact.
            for tag in ["reset", "retire"] {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                tick += 1;
                let io = s
                    .engine
                    .simulation_read(s.session, 2, 0, 0, 16, 25)
                    .unwrap();
                assert!(io[0] >= 0. && io[0] < io[24], "{id}");
                let road = s
                    .engine
                    .simulation_read(s.session, 2, 1, 0, 4 * io[0] as u32, 1)
                    .unwrap()[0] as usize;
                let old = std::mem::replace(
                    &mut s.story_track.as_mut().unwrap().road_surfaces[road],
                    tag.to_owned(),
                );
                assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
                s.story_track.as_mut().unwrap().road_surfaces[road] = old;
                assert_eq!(post_step(Some(m), &mut s)?, (false, None), "{id}");
            }
            if retry {
                s.advance(f64::from(tick * TICK_MS), &[])?;
                let result = post_step(Some(m), &mut s)?;
                if retires {
                    assert_eq!(result, (true, Some(false)), "{id}");
                    assert_eq!(m.report.reason, Some("retire"), "{id}");
                } else {
                    assert_eq!(result, (false, None), "{id}");
                }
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

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_launch_checks_both_edges_against_the_scheduled_go() -> Result<(), String> {
    use crate::{action, host::TimedInputEdge};
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(Path::new(&root), Region::Cn, &mut |_| {})?;
    for id in [
        "chapter_tomb:2:0",
        "chapter_tomb:1:0",
        "chapter1:12:0",
        "chapter_camelot:9:0",
        "chapter_penguin:12:0",
        "chapter_tomb:15:0",
        "chapter_maple:8:0",
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for (attempt, (press, release, expected)) in [
            (-101, None, false),
            (-100, None, true),
            (-99, None, true),
            (99, None, true),
            (100, None, true),
            (101, None, false),
            (-200, Some(-100), true),
            (99, Some(100), true),
            (99, Some(101), false),
        ]
        .into_iter()
        .enumerate()
        {
            if attempt != 0 {
                restart(m, &mut s)?;
            }
            let mut now = 0.;
            let go = loop {
                s.advance(now, &[])?;
                post_step(Some(m), &mut s)?;
                now += f64::from(TICK_MS);
                if let Some(start) = s.last.countdown_start_ms {
                    // Input edges use the caller clock. The countdown and
                    // observation share a separate engine time origin.
                    let remaining =
                        start + openkart_race_hud::presentation::COUNTDOWN_MS - s.last.time_ms;
                    break now - f64::from(TICK_MS) + remaining;
                }
                assert!(now < 10000., "{id}");
            };
            let mut edges = std::iter::once((press, true))
                .chain(release.map(|r| (r, false)))
                .map(|(offset, down)| TimedInputEdge {
                    action: action::FORWARD,
                    down,
                    event_at_ms: go + f64::from(offset),
                })
                .peekable();
            // The first frame gap spans the remaining countdown. A press
            // outside the window must not be clamped into it by GO.
            if attempt == 0 {
                now = go + 144.;
            }
            while now < go + 160. {
                let mut due = Vec::new();
                while let Some(e) = edges.next_if(|e| e.event_at_ms <= now) {
                    due.push(e);
                }
                s.advance_timed(now, &due)?;
                post_step(Some(m), &mut s)?;
                now += f64::from(TICK_MS);
            }
            assert!(edges.next().is_none());
            assert_eq!(s.last.phase, 2, "{id}");
            #[cfg(feature = "desktop")]
            if attempt == 0 {
                use crate::{AudioDirector, AudioEvent::*, AudioFrame};
                let mut director = AudioDirector::default();
                let frame = AudioFrame::from_observation(&s.last, m.laps);
                let mut beats = || {
                    director
                        .frame_with_countdown(&frame, true)
                        .into_iter()
                        .filter(|e| matches!(e, CountdownBeep | CountdownGo))
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    beats(),
                    [CountdownBeep, CountdownBeep, CountdownBeep, CountdownGo]
                );
                assert!(beats().is_empty());
            }
            assert_eq!(
                s.last.booster_state == 1,
                expected,
                "{id} press={press} release={release:?}"
            );
        }
        s.try_end()?;
        let crate::RaceSource::Legacy(l) = race.source else {
            unreachable!()
        };
        pack = l.pack;
    }
    Ok(())
}
