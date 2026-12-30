use super::*;
use crate::{PreparedRace, RaceOptions, TICK_MS};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_ai_ignores_room_opening_on_retry() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    let mut mission = pack.story_mission("Castle_Episode1:5:0")?;
    let kart = "DolphintubeXUN";
    mission.resolve_track(&catalog)?;
    let mut equipment = Default::default();
    pack.prepare_story_loadout(&mut mission, kart, &mut equipment)?;
    let options = RaceOptions {
        speed: mission.resolve_speed(&catalog, None)?,
        ..RaceOptions::new(mission.laps)
    };
    // Prepare the same track with the testable driver cache so only the
    // vehicle selection is injected before attaching the mission.
    let mut race = PreparedRace::load_with_equipment(
        data.as_ref(),
        &mission.track,
        kart,
        "bazzi",
        options,
        Region::Cn,
        Some(equipment),
    )?;
    race.session_for_grid(0, &mut [])?;
    let (spec, _) = race
        .0
        .legacy_mut()?
        .preparation
        .as_mut()
        .unwrap()
        .driving_fixture();
    spec["startItemId"] = 10.into();
    spec["startItemUid"] = 0xf000_0001_u32.into();
    race.0.attach_story(mission)?;
    let slot = race.0.start_slot();
    let mut session = race.session_for_grid(slot, &mut [])?;
    let mission = race.0.story.as_mut().unwrap();
    for retry in [false, true] {
        if retry {
            mission.restart()?;
            session.restart(0.)?;
        }
        assert!(session.item_parameters?.opening.is_none());
        for tick in 0..225 {
            session.advance(f64::from(tick * TICK_MS), &[])?;
            post_step(Some(mission), &mut session)?;
            let player = &mission.items.as_ref().unwrap().game.cars[0];
            assert!(player.slot.is_none());
            assert_eq!(player.front_uid(), None);
            if session.last.elapsed_ms > 0. {
                break;
            }
        }
        assert!(session.story_items_active && session.last.elapsed_ms > 0.);
    }
    session.try_end()
}
