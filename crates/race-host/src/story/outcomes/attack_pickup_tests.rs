#![cfg(feature = "desktop")]
use super::*;

fn start_attack(m: &mut Mission, s: &mut HeadlessSession) -> Result<(), String> {
    for tick in 0..225 {
        s.advance(f64::from(tick * TICK_MS), &[])?;
        m.update(s)?;
        if s.last.elapsed_ms > 0. {
            return Ok(());
        }
    }
    Err("attack countdown did not finish".into())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_attack_cube_lifetime_through_retry() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    // Both rocket and booster missions omit the one-time flag.
    for (id, count) in [
        ("chapter_fengshen:3:0", 5),
        ("chapter_fengshen2:12:0", 6),
        ("chapter_tomb:15:0", 2),
    ] {
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for retry in [false, true] {
            if retry {
                m.restart()?;
                s.restart(0.)?;
            }
            start_attack(m, &mut s)?;
            let bank = &m.items.as_ref().unwrap().bank;
            assert_eq!(bank.rules.cubes.len(), count, "{id}");
            let cooldown = bank.rules.cube_ms;
            let positions = bank.rules.cubes.clone();
            for (index, position) in positions.into_iter().enumerate() {
                let media = &m.items.as_ref().unwrap().bank.media;
                assert!(media
                    .placement("cube", index, s.last.elapsed_ms as u32)
                    .is_some());
                s.last.position = position;
                frame(m, &mut s, 16)?;
                let picked = s.last.elapsed_ms as u32;
                for delta in [0, cooldown - 1, 1] {
                    if delta != 0 {
                        frame(m, &mut s, delta)?;
                    }
                    let now = s.last.elapsed_ms as u32;
                    let stats = m.report.items.as_ref().unwrap();
                    assert_eq!(
                        stats.collected as usize,
                        index + 1,
                        "{id} retry={retry} cube={index} delta={delta}"
                    );
                    let media = &m.items.as_ref().unwrap().bank.media;
                    assert!(media.placement("cube", index, now).is_none());
                    assert_eq!(
                        media
                            .placement("eaten", 0, now)
                            .and_then(|(_, start)| start),
                        (now < picked + cooldown).then_some(picked)
                    );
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
fn p3563_attack_cube_lifetime_respects_explicit_flag() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (raw, one_time) in [
        ("false", false),
        ("true", true),
        (" 0 ", false),
        ("1", true),
        ("OfF", false),
        ("ON", true),
        (" FaLsE ", false),
        ("false!", true),
        ("", true),
    ] {
        let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
        let mut mission = pack.story_mission("chapter_tomb:15:0")?;
        // The pack omits this switch. Supply only the level input and run the
        // same item loader, track preparation and mission update as the game.
        let c = pack.prepared.as_mut().unwrap();
        let path = format!("{}/chapter_tomb/1-15/drive.bml", root(c));
        let drive = document(c, &path)?;
        let mode = mission_mode(&drive)?;
        let mut row = rows(mode, "LevelContent").next().unwrap().clone();
        row["attributes"].as_array_mut().unwrap().push(json!({
            "name": "isItemCubeOneTime", "value": raw
        }));
        let source = items::source(&mission.report.kind, mode, &row).unwrap();
        mission.items = Some(items::StoryItems::load(c, source, &mission.track)?);
        let mut race = assemble(pack, &catalog, mission)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        start_attack(m, &mut s)?;
        let bank = &m.items.as_ref().unwrap().bank;
        let cooldown = bank.rules.cube_ms;
        s.last.position = bank.rules.cubes[0];
        frame(m, &mut s, 16)?;
        assert_eq!(m.report.items.as_ref().unwrap().collected, 1);
        let media = &m.items.as_ref().unwrap().bank.media;
        assert_eq!(
            media
                .placement("cube", 0, s.last.elapsed_ms as u32 + cooldown)
                .is_some(),
            !one_time,
            "{raw:?}"
        );
        frame(m, &mut s, cooldown)?;
        assert_eq!(
            m.report.items.as_ref().unwrap().collected,
            if one_time { 1 } else { 2 }
        );
        s.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_speed_story_converts_and_spends_full_gauge() -> Result<(), String> {
    use crate::{session::Action, InputEdge};
    // Simulation buffer offsets for DRIFT_MAX_GAUGE and RuntimeField::CommittedGauge.
    const MAX_GAUGE: u32 = 292;
    const COMMITTED: u32 = 32 + 3;
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let mut race = load(pack, &catalog, "chapter_wkc:8:0", None)?;
    let mut s = race.start_headless(race.start_slot())?;
    let m = race.story.as_mut().unwrap();
    assert!(m.items.is_none());
    let mut held = Action::default();
    let mut edges = [InputEdge::default(); 8];
    for tick in 0..=242 {
        if tick == 240 || tick == 241 {
            let max = s
                .engine
                .simulation_read(s.session, 1, 0, 0, MAX_GAUGE, 1)
                .map_err(|e| e.to_string())?[0];
            assert!(max > 1.);
            let gauge = if tick == 240 { max - 1. } else { max };
            s.engine
                .simulation_write(s.session, 1, 0, 0, COMMITTED, &[gauge])
                .map_err(|e| e.to_string())?;
        }
        let next = Action {
            forward: tick > 0,
            boost: tick == 242,
            ..Default::default()
        };
        s.advance(f64::from(tick * TICK_MS), next.edges(held, &mut edges))?;
        m.update(&mut s)?;
        held = next;
        match tick {
            240 => assert_eq!(s.last.slots[0], -1.),
            241 => assert_eq!(s.last.slots[0], 6.),
            242 => {
                assert_eq!(s.last.slots[0], -1.);
                assert_eq!(s.last.booster_state, 3);
            }
            _ => {}
        }
    }
    s.try_end()?;
    Ok(())
}
