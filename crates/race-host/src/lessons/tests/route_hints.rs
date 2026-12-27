use super::*;

#[test]
fn only_registered_events_can_request_a_driving_prompt() {
    for surface in ["devil0", "devil1", "cloud70", "turnLeft", "event:blink"] {
        assert_eq!(action_name(surface), None, "{surface}");
    }
    assert_eq!(action_name("event:devil0"), Some("devil0"));
    assert_eq!(driving_hint("event:devil0"), None);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn backing_over_the_first_turn_replays_its_prompt() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&data(false), dir.path(), Id::School(3), "monster10", "dao")?;
    let mut previous = 0;
    let mut reverse = false;
    let mut shown = vec![];
    for _ in 0..1100 {
        let forward = !reverse && s.observe(DRIVER)?.speed_kmh < 70.;
        let frame = s.advance(
            Action {
                forward,
                brake: reverse,
                ..Default::default()
            },
            false,
            false,
        )?;
        let d = frame.driver;
        if previous != d.section {
            eprintln!(
                "{previous} -> {} at {} completed {} kmh {}",
                d.section, d.time_ms, d.completed_distance, d.speed_kmh
            );
        }
        for cue in frame.cues {
            if let LessonAction::ShowAction { name, at_ms } = cue {
                assert_eq!(at_ms, d.time_ms as u32);
                shown.push((previous, d.section, name, at_ms));
            }
        }
        reverse |= d.section == 2;
        if frame.verdict.is_some() || reverse && d.section == 0 {
            break;
        }
        previous = d.section;
    }
    assert_eq!(shown, [(1, 2, "좌회전", 17_424), (2, 1, "좌회전", 19_504)]);
    Ok(())
}

fn check(session: &mut Session, start: u32, steps: &[(u32, Option<&str>)]) -> Result<(), String> {
    for (i, &(section, expected)) in steps.iter().enumerate() {
        let now = start + 16 * i as u32;
        let driver = crate::RolloutFrame {
            phase: 2,
            lap: 1,
            section,
            completed_distance: f64::from(section) * 10.,
            time_ms: f64::from(now),
            elapsed_ms: f64::from(now - 3000),
            ..Default::default()
        };
        let frame = session.accept_driver(driver, Action::default(), false, false)?;
        assert_eq!(frame.verdict, None);
        let shown: Vec<_> = frame
            .cues
            .iter()
            .filter_map(|cue| match cue {
                LessonAction::ShowAction { name, at_ms } => Some((*name, *at_ms)),
                LessonAction::ClearActions => None,
                _ => panic!("unexpected driving script"),
            })
            .collect();
        let want = expected.map(|name| (name, now));
        assert_eq!(shown, want.as_slice(), "section {section} at {now}");
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn turn_prompts_follow_the_crossed_boundary_and_retry_clock() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::enter(&data(false), dir.path(), Id::School(3), "monster10", "dao")?;
    assert_eq!(s.course().track, "village_L01_04");
    let left = Some("좌회전");
    let right = Some("우회전");
    check(
        &mut s,
        4200,
        &[
            (1, None),
            (2, left),
            (2, None),
            (3, None),
            (7, None),
            (8, right),
            (8, None),
            (9, None),
            // On the way back the same boundary is the exit, not the entry.
            (8, None),
            (8, None),
            (7, right),
            (7, None),
            (3, None),
            (2, None),
            (2, None),
            (1, left),
            (1, None),
        ],
    )?;
    s.retry()?;
    check(&mut s, 3800, &[(1, None), (3, None), (7, None), (9, None)])?;
    s.retry()?;
    check(&mut s, 4100, &[(1, None), (2, left), (1, left), (2, left)])?;
    s.retry()?;
    assert_eq!(s.attempt.hint, None);
    check(&mut s, 3300, &[(2, left), (2, None)])?;
    let ended = s.accept_driver(
        crate::RolloutFrame {
            phase: 2,
            section: 2,
            time_ms: 3332.,
            elapsed_ms: 332.,
            ..Default::default()
        },
        Action::default(),
        false,
        true,
    )?;
    assert!(matches!(
        ended.cues.as_slice(),
        [LessonAction::ClearActions]
    ));
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn speed_lessons_only_show_their_own_scene_keys() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let data = data(false);
    let mut s = Session::enter(&data, dir.path(), Id::School(16), "monster10", "dao")?;
    assert_eq!(s.course().track, "village_L03_01");
    check(
        &mut s,
        4500,
        &[
            (0, None),
            (2, None),
            (3, None),
            (4, None),
            (13, Some("슬로우")),
        ],
    )?;
    let mut s = Session::enter(&data, dir.path(), Id::School(6), "monster10", "dao")?;
    check(
        &mut s,
        4500,
        &[
            (2, Some("좌드립")),
            (6, Some("우드립")),
            (27, Some("아이템")),
        ],
    )
}
