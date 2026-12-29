use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_npc_schedule_starts_on_the_first_racing_observation() -> Result<(), String> {
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    for (id, ex, grade) in [
        ("mecha_3:9:0", false, 4),
        ("chapter_tomb:10:0", true, 1),
        ("chapter3:5:0", false, 0),
    ] {
        let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        assert_eq!(m.fleet.as_ref().unwrap().drivers[0].ex, ex, "{id}");
        let schedule =
            |m: &Mission| serde_json::json!(m.items.as_ref().unwrap().game.story_ai.unwrap());
        assert_eq!(schedule(m)["level"], grade, "{id}");
        for first in [8u32, 16] {
            if first == 16 {
                m.restart()?;
                s.restart(0.)?;
            }
            assert_eq!(schedule(m)["anchor"], 0, "{id}");
            for now in (0..3000u32).step_by(16).chain([3000]) {
                s.advance(f64::from(now), &[])?;
                assert_eq!(crate::story::post_step(Some(m), &mut s)?, (false, None));
            }
            assert_eq!(s.last.elapsed_ms, 0., "{id}");
            assert_eq!(schedule(m)["anchor"], 0, "{id}");
            s.advance(f64::from(3000 + first), &[])?;
            assert_eq!(s.last.elapsed_ms, f64::from(first), "{id}");
            assert_eq!(crate::story::post_step(Some(m), &mut s)?, (false, None));
            let initial = if grade == 0 { 0 } else { first };
            assert_eq!(schedule(m)["anchor"], initial, "{id}");
            // Keep the race simulation running to the inclusive boundary.
            for dt in (16..3000u32).step_by(16).chain([3000]) {
                s.advance(f64::from(3000 + first + dt), &[])?;
                assert_eq!(crate::story::post_step(Some(m), &mut s)?, (false, None));
            }
            assert_eq!(s.last.elapsed_ms, f64::from(first + 3000), "{id}");
            assert_eq!(schedule(m)["anchor"], initial, "{id}");
            // Isolate the one-millisecond edge from the physics step size.
            // A repeated observation cannot advance the item schedule.
            s.last.elapsed_ms += 1.;
            s.last.time_ms += 1.;
            crate::story::post_step(Some(m), &mut s)?;
            assert_eq!(schedule(m)["anchor"], initial, "{id}");
            s.last.revision.simulation += 1;
            assert_eq!(crate::story::post_step(Some(m), &mut s)?, (false, None));
            let next = if grade == 0 { 0 } else { first + 3001 };
            assert_eq!(schedule(m)["anchor"], next, "{id}");
        }
        s.try_end()?;
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn npc_schedule_uses_published_rank_before_the_current_overtake() -> Result<(), String> {
    use openkart_rules::race_items::{Item, Outcome};
    let root = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    // Both pools can select a rocket against a player in front. A change
    // in order on the draw tick only affects the next request.
    for (id, seed) in [("chapter_tomb:10:0", 19), ("chapter3:18:0", 56)] {
        let (pack, catalog) = RacePack::discover(root.as_ref(), Region::Cn, &mut |_| {})?;
        let mut race = load(pack, &catalog, id, None)?;
        let mut s = race.start_headless(race.start_slot())?;
        let m = race.story.as_mut().unwrap();
        for lead in [true, false, true] {
            m.restart()?;
            s.restart(0.)?;
            for now in (0..=6000).step_by(16) {
                s.advance(f64::from(now), &[])?;
                if now == 6000 {
                    s.last.route_lap = if lead { 1 } else { -1 };
                    s.last.continuous_distance = if lead { 10000. } else { -10000. };
                }
                assert_eq!(post_step(Some(m), &mut s)?, (false, None));
            }
            s.advance(6016., &[])?;
            s.last.route_lap = if lead { -1 } else { 1 };
            s.last.continuous_distance = if lead { -10000. } else { 10000. };
            m.items.as_mut().unwrap().game.rng = seed;
            assert_eq!(post_step(Some(m), &mut s)?, (false, None));
            let events = &m.items.as_ref().unwrap().game.events;
            let cast = events
                .iter()
                .find(|e| e.owner == 1 && e.outcome == Outcome::Cast);
            assert_eq!(
                cast.map(|e| (e.item, e.target)) == Some((Item::Rocket, 0)),
                lead,
                "{id}"
            );
            assert_eq!(m.report.items.as_ref().unwrap().ai_used, 1, "{id}");
        }
        s.try_end()?;
    }
    Ok(())
}
