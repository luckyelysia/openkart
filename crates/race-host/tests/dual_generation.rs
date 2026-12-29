//! Earn and consume a single ordinary boost through a live race session.
use openkart_race_host::{
    action, InputEdge, PreparedRace, RaceEquipmentSelection, RaceOptions, Region, SpeedGrade,
};

fn run(kart: &str, id: u16, skill: bool) -> Result<(f64, Option<u32>, Option<u32>), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing Data")?;
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let mut gear = RaceEquipmentSelection {
        kart_item_id: Some(id),
        ..Default::default()
    };
    if skill {
        gear.xun_progression = Some(
            serde_json::from_value(serde_json::json!({
                "level": 5, "research": 4,
                "skills": [{"id":4,"points":5},{"id":0,"points":0},{"id":0,"points":0}]
            }))
            .unwrap(),
        );
    }
    let mut options = RaceOptions::new(1);
    options.speed = SpeedGrade::S4;
    let mut race = PreparedRace::load_with_equipment(
        data.as_ref(),
        "desert_I01",
        kart,
        "bazzi",
        options,
        Region::Cn,
        Some(gear),
    )?;
    let mut s = race.session()?;
    s.begin()?;
    let duration = s
        .engine
        .simulation_read(s.session, 1, 0, 0, 309, 1)
        .unwrap()[0];
    let edge = |action, down| InputEdge { action, down };
    let mut used = None;
    let mut armed = None;
    let mut burst = None;
    for tick in 1..=800_u32 {
        let mut edges = match tick {
            2 => vec![edge(action::FORWARD, true)],
            270 => vec![edge(action::RIGHT, true), edge(action::DRIFT, true)],
            305 => vec![edge(action::RIGHT, false), edge(action::DRIFT, false)],
            _ => vec![],
        };
        if used.is_none() && s.last.slots[0] == 6. && tick > 305 {
            edges.extend([edge(action::BOOST, true), edge(action::BOOST, false)]);
            used = Some(tick);
        }
        let frame = s.advance(f64::from(tick) * 20., &edges)?;
        if let Some(start) = used {
            if tick == start {
                assert_eq!(frame.booster_state, 3, "{kart}");
            }
            if frame.dashboard.dual_booster_state == Some(6) {
                armed.get_or_insert(tick - start);
            }
            if frame.booster_state == 10 {
                burst = Some(tick - start);
                break;
            }
            if frame.booster_state == 0 {
                break;
            }
        }
    }
    assert!(used.is_some(), "{kart} did not earn nitro");
    s.try_end()?;
    Ok((duration, armed, burst))
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn automatic_dual_windows_follow_generation_and_xun_duration_skill() -> Result<(), String> {
    // First armed and active samples relative to the press at 20 ms per step.
    // Grade 6 has no dual burst. X uses 40/60%, V1 and Xun use 20/30%.
    for (kart, id, skill, expected) in [
        ("cotton_9th", 849, false, (2900., None, None)),
        ("dragonSaberX", 1170, false, (3065., Some(61), Some(91))),
        ("cottonV1", 1336, false, (2920., Some(29), Some(43))),
        ("whiteKnightXUN", 1636, false, (3107., Some(31), Some(46))),
        // Five points in skill 4 add 210 ms and move both thresholds.
        ("whiteKnightXUN", 1636, true, (3317., Some(33), Some(49))),
    ] {
        assert_eq!(run(kart, id, skill)?, expected, "{kart} skill={skill}");
    }
    Ok(())
}
