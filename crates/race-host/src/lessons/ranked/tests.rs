use super::*;
use openkart_rules::race_items::Outcome;

pub(in crate::lessons) fn boost_words(field: &mut Field) -> Result<[f64; 5], String> {
    let driver = &mut field.session;
    let words = driver
        .engine
        .simulation_read(driver.session, 1, 0, 0, 0, 357)
        .map_err(|e| e.to_string())?;
    Ok([267, 312, 269, 355, 356].map(|i| words[i]))
}

// Recorded key edges on the stock kart. Only buttons are replayed, with no
// access to positions, prizes, race clocks or opponents for steering.
fn replay(step: u8, t: u32) -> Action {
    let held = |edges: &[u32]| edges.partition_point(|&n| n <= t) % 2 == 1;
    let pulse = t % 4 < 2;
    match step {
        15 => Action {
            forward: held(&[438, 1351]),
            left: held(&[
                471, 472, 484, 486, 508, 510, 532, 534, 566, 567, 613, 614, 854, 866, 881, 884,
                913, 915,
            ]),
            right: held(&[
                2, 456, 731, 733, 849, 853, 869, 875, 891, 895, 948, 967, 978, 989, 998, 1005,
                1014, 1020, 1029, 1034, 1045, 1050, 1061, 1066, 1078, 1083, 1094, 1099, 1110, 1115,
                1125, 1129, 1136, 1138,
            ]),
            boost: held(&[712, 713, 1320, 1321]),
            ..Default::default()
        },
        22 => Action {
            forward: held(&[
                438, 699, 700, 877, 878, 1077, 1078, 1287, 1288, 1462, 1463, 1642, 1643, 1828,
                1829, 2620,
            ]),
            left: held(&[
                1, 445, 660, 699, 722, 729, 777, 841, 884, 895, 909, 914, 948, 951, 1035, 1046,
                1049, 1073, 1095, 1101, 1126, 1128, 1168, 1171, 1177, 1248, 1291, 1311, 1329, 1335,
                1424, 1462, 1482, 1488, 1511, 1514, 1541, 1603, 1641, 1657, 1672, 1679, 1784, 1794,
                1799, 1826, 1846, 1853, 1876, 1879, 1933, 1936, 1972, 1975, 2076, 2081, 2142, 2153,
                2223, 2230, 2261, 2266, 2291, 2295, 2315, 2358, 2446, 2461, 2513, 2518, 2570, 2582,
            ]),
            right: held(&[
                501, 502, 532, 533, 605, 660, 700, 720, 734, 741, 841, 883, 899, 903, 984, 1035,
                1047, 1049, 1074, 1093, 1107, 1113, 1248, 1290, 1314, 1323, 1349, 1353, 1360, 1424,
                1463, 1479, 1495, 1501, 1603, 1640, 1660, 1666, 1688, 1691, 1732, 1784, 1795, 1799,
                1827, 1844, 1857, 1864, 2020, 2026, 2081, 2142, 2154, 2218, 2240, 2243, 2362, 2372,
                2375, 2446, 2462, 2507, 2532, 2535,
            ]),
            drift: held(&[
                605, 684, 789, 862, 984, 1038, 1192, 1278, 1373, 1445, 1554, 1620, 1732, 1787,
                1801, 1808,
            ]),
            boost: held(&[1055, 1067]),
            instant_boost: pulse
                && held(&[
                    440, 565, 660, 756, 777, 789, 841, 984, 1036, 1373, 1424, 1556, 1604, 1732,
                    1784, 2020, 2076, 2081, 2144, 2376, 2448, 2620,
                ]),
            ..Default::default()
        },
        26 => Action {
            forward: held(&[
                438, 699, 700, 877, 878, 1077, 1078, 1287, 1288, 1462, 1463, 1642, 1643, 1828,
                1829, 1906,
            ]),
            left: held(&[
                1, 445, 660, 699, 722, 729, 777, 841, 884, 895, 909, 914, 948, 951, 1035, 1046,
                1049, 1073, 1095, 1101, 1126, 1128, 1168, 1171, 1177, 1248, 1291, 1311, 1329, 1335,
                1424, 1462, 1482, 1488, 1511, 1514, 1541, 1603, 1641, 1657, 1672, 1679, 1784, 1794,
                1799, 1826,
            ]),
            right: held(&[
                501, 502, 532, 533, 605, 660, 700, 720, 734, 741, 841, 883, 899, 903, 984, 1035,
                1047, 1049, 1074, 1093, 1107, 1113, 1248, 1290, 1314, 1323, 1349, 1353, 1360, 1424,
                1463, 1479, 1495, 1501, 1603, 1640, 1660, 1666, 1688, 1691, 1732, 1784, 1795, 1799,
                1827, 1845, 1890, 1906,
            ]),
            drift: held(&[
                605, 684, 789, 862, 984, 1038, 1192, 1278, 1373, 1445, 1554, 1620, 1732, 1787,
                1801, 1809, 1890, 1906,
            ]),
            boost: held(&[853, 854, 1784, 1785, 1803, 1825]),
            instant_boost: pulse
                && held(&[
                    440, 565, 660, 756, 777, 789, 841, 984, 1036, 1373, 1424, 1556, 1604, 1732,
                    1784, 1804, 1904, 1906,
                ]),
            ..Default::default()
        },
        _ => unreachable!(),
    }
}

fn field(s: &Session) -> &Field {
    let Simulation::Ranked(f) = &s.simulation else {
        unreachable!()
    };
    f
}

#[test]
fn p3563_ranked_dispatch_does_not_authorize_legacy_lesson_11() {
    let row = serde_json::json!({
        "attributes": [
            {"name": "id", "value": "4"},
            {"name": "track", "value": "village_L04_05"},
            {"name": "time", "value": "20000"},
            {"name": "wrongWayOff", "value": "TRUE"},
            {"name": "showTimeUI", "value": "FALSE"},
            {"name": "cubeItem", "value": "emp"}
        ]
    });
    assert!(matches(15, &row));
    assert!(!matches(11, &row));
}

#[test]
fn exact_deadlines_and_failures() -> Result<(), String> {
    for limit in [20000, 47500, 40500] {
        let mut frame = RolloutFrame {
            elapsed_ms: f64::from(limit),
            ..Default::default()
        };
        assert_eq!(judge(&frame, limit, false, false, false)?, None);
        for (left, won, lost, passed) in [
            (false, true, false, true),
            (false, false, true, false),
            (true, true, false, false),
            (false, true, true, false),
            (true, false, false, false),
        ] {
            assert_eq!(
                judge(&frame, limit, left, won, lost)?,
                Some(Verdict {
                    passed,
                    elapsed_ms: limit
                })
            );
        }
        frame.left_course = true;
        frame.retire_contact = Some(true);
        assert_eq!(
            judge(&frame, limit, false, true, false)?,
            Some(Verdict {
                passed: false,
                elapsed_ms: limit
            })
        );
        frame.left_course = false;
        frame.retire_contact = None;
        // An interpolated solo finish is not the standings deadline.
        frame.finish_ms = Some(f64::from(limit));
        assert_eq!(judge(&frame, limit, false, false, false)?, None);
        frame.elapsed_ms += 1.;
        for won in [false, true] {
            assert_eq!(
                judge(&frame, limit, false, won, false)?,
                Some(Verdict {
                    passed: false,
                    elapsed_ms: limit + 1
                })
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn ranked_races_require_the_right_winner() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    for (step, slots) in [(15, &[6, 1, 2, 3][..]), (22, &[3, 1]), (26, &[3, 0, 1, 2])] {
        let mut s = Session::enter(&data, dir.path(), Id::School(step), "paragonV1", "dao")?;
        let roster = s.roster();
        assert_eq!(roster.entries().len(), slots.len());
        assert_eq!(roster.teams(), (step != 22).then_some(&[1, 2, 2, 1][..]));
        for e in roster.entries() {
            assert_eq!(e.slot, slots[e.participant.0 as usize - 1]);
        }
        let start = s.observe(DRIVER)?.position;
        let npc = s.observe(ParticipantId(2))?.position;
        assert_ne!(npc, start);
        assert!(s.observe(ParticipantId(99)).is_err());
        let initial = field(&s).items.game.clone();
        let mut first_win = None;
        for trial in ["idle", "drive", "win", "deadline", "late"] {
            let idle = trial == "idle";
            let unarmed = trial == "drive";
            let contender = !idle && !unarmed;
            if matches!(trial, "deadline" | "late") {
                // Replay the same finish at the deadline and one millisecond late.
                // No racer, item or clock is changed.
                let Simulation::Ranked(f) = &mut s.simulation else {
                    unreachable!()
                };
                f.limit = first_win.unwrap() - u32::from(trial == "late");
            }
            assert_eq!(s.verdict(), None);
            assert_eq!(s.observe(DRIVER)?.position, start);
            assert_eq!(s.observe(ParticipantId(2))?.position, npc);
            assert_eq!(field(&s).items.game, initial);
            let mut events = vec![];
            let mut prompts = vec![];
            let mut reduced_at = None;
            for tick in 1..=3500 {
                let mut buttons = if idle {
                    Action::default()
                } else {
                    replay(step, tick)
                };
                if unarmed {
                    buttons.boost = false;
                }
                let frame = s.advance(buttons, false, false)?;
                let f = field(&s);
                if step == 26 && f.stats.reduced_hits == 1 {
                    let elapsed = (tick - *reduced_at.get_or_insert(tick)) * crate::TICK_MS;
                    if (1..1000).contains(&elapsed) {
                        assert_eq!(f.actors[2].speed, 27.5);
                    } else if elapsed >= 1000 {
                        assert!(f.actors[2].speed > 27.5);
                    }
                }
                let release_tick = if step == 15 { 312 } else { 250 };
                if tick == release_tick {
                    assert!(f.actors.iter().all(|a| a.speed == 0.));
                }
                if tick == release_tick + 1 {
                    assert!(f.actors.iter().all(|a| (a.speed - 0.32).abs() < 0.001));
                }
                if tick == 437 {
                    assert!(frame.driver.phase < 2);
                    assert_eq!(frame.driver.elapsed_ms, 0.);
                    assert_eq!(frame.driver.position.map(|n| n as f32), start);
                    assert!(f.actors.iter().all(|a| a.speed > 0.));
                }
                if step == 26 && matches!(tick, 437 | 500) {
                    assert_eq!(
                        f.items
                            .game
                            .casts
                            .iter()
                            .filter(|c| c.item == Item::Mine)
                            .count(),
                        if tick == 437 { 0 } else { 3 }
                    );
                }
                if tick == 438 {
                    assert_eq!(frame.driver.elapsed_ms, 8.);
                    assert_eq!(frame.driver.slot_count, 2);
                }
                if idle {
                    assert!(frame.driver.continuous_distance.abs() < 0.1);
                    assert_eq!(frame.driver.speed_kmh, 0.);
                }
                for cue in frame.cues {
                    if let LessonAction::ShowAction { name, .. } = cue {
                        prompts.push(name);
                    }
                }
                events.extend(
                    f.items
                        .game
                        .events
                        .iter()
                        .map(|e| (e.item, e.outcome, e.target)),
                );
                if let Some(v) = frame.verdict {
                    eprintln!("school {step} trial={trial} {v:?} {events:?}");
                    assert_eq!(v.passed, matches!(trial, "win" | "deadline"));
                    if trial == "win" {
                        first_win = Some(v.elapsed_ms);
                    }
                    if contender {
                        assert_eq!(Some(v.elapsed_ms), first_win);
                    }
                    assert_eq!(frame.driver.finish_ms.is_some(), step == 22 && contender);
                    if !contender {
                        if unarmed {
                            assert!(frame.driver.continuous_distance > 100.);
                            assert_eq!(f.stats.used, 0);
                        }
                        assert!(f
                            .actors
                            .iter()
                            .skip(usize::from(step != 22))
                            .any(|a| a.route.lap > 1.));
                    } else if step != 22 {
                        assert!(f.actors[0].route.lap > 1.);
                    }
                    assert_eq!(s.progress().completion_ms(s.course()), first_win);
                    break;
                }
            }
            assert!(s.verdict().is_some());
            assert!(s.advance(Action::default(), false, false).is_err());
            if step == 15 {
                assert_eq!(
                    prompts,
                    [Attack::TimedBomb, Attack::Ufo]
                        .map(|attack| attack.prompt(Exercise::Team).unwrap())
                );
            }
            if idle {
                assert_eq!(field(&s).stats.collected, 0);
            } else if contender {
                use Outcome::*;
                match step {
                    15 => {
                        assert!(events.contains(&(Item::TimeBomb, Blocked, 1)));
                        assert!(events.contains(&(Item::Emp, Hit, 1)));
                    }
                    22 => {
                        assert_eq!(field(&s).stats.reduced_hits, 0);
                        assert_eq!(
                            events
                                .iter()
                                .filter(|&&e| e == (Item::Rocket, Hit, 1))
                                .count(),
                            1
                        );
                    }
                    26 => {
                        assert_eq!(field(&s).stats.reduced_hits, 1);
                        assert!(events.contains(&(Item::Angel, Cast, 1)));
                        assert!(events.contains(&(Item::Rocket, Hit, 3)));
                    }
                    _ => unreachable!(),
                }
            }
            s.retry()?;
        }
        assert_eq!(field(&s).items.game, initial);
        assert_eq!(s.observe(DRIVER)?.position, start);
        assert_eq!(s.observe(ParticipantId(2))?.position, npc);
        assert_eq!(s.verdict(), None);
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn earlier_release_exercises_double_hit_and_trap_defense() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    for step in [22, 26] {
        let mut s = Session::enter(&data, dir.path(), Id::School(step), "paragonV1", "dao")?;
        // Trigger an earlier NPC launch so the second rocket has an opponent
        // ahead and the banana is already on the road when the driver arrives.
        let Simulation::Ranked(f) = &mut s.simulation else {
            unreachable!()
        };
        (f.session, f.fleet, f.actors) = start_with_lead(&mut f.race, step, COUNTDOWN_MS as i32)?;
        let mut events = vec![];
        for tick in 1..=3500 {
            let mut action = replay(step, tick);
            action.boost = if step == 22 {
                (1055..1224).contains(&tick) || (1803..1820).contains(&tick)
            } else {
                matches!(tick, 853 | 1784 | 1890..=1904)
            };
            let frame = s.advance(action, false, false)?;
            events.extend(
                field(&s)
                    .items
                    .game
                    .events
                    .iter()
                    .map(|e| (e.item, e.outcome, e.target)),
            );
            if let Some(v) = frame.verdict {
                assert!(v.passed);
                break;
            }
        }
        assert!(s.verdict().is_some());
        if step == 22 {
            assert_eq!(
                events
                    .iter()
                    .filter(|&&e| e == (Item::Rocket, Outcome::Hit, 1))
                    .count(),
                2
            );
        } else {
            assert!(events.contains(&(Item::Banana, Outcome::Blocked, 0)));
            assert!(events.contains(&(Item::Rocket, Outcome::Hit, 3)));
        }
    }
    Ok(())
}
