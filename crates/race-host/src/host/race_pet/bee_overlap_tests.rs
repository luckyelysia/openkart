use super::*;
use crate::item_media::{Purpose, RaceItems};
use openkart_rules::race_items::{test_fixtures::NoCourse, Item::HoneyBee};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn overlapping_bee_hits_leave_the_target_pet_list_one_cast_at_a_time() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
    for teams in [false, true] {
        let sender =
            crate::item_tables::ItemTables::water_fly_sender(&mut client, teams, HoneyBee)?;
        let mut cars = [racer(0, 10.), racer(1, 0.), racer(2, 30.)];
        if teams {
            for (car, team) in cars.iter_mut().zip([1, 2, 2]) {
                car.team = Some(team);
            }
        }
        let boxes = [cars[1].pos, [0., 0., -10.]];
        let mut load = |purpose| {
            RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1, sender, 1],
                &boxes,
                teams,
                purpose,
            )
        };
        let bank = load(Purpose::Grid)?;
        let mut display = load(Purpose::Display)?.media;
        let rules = &bank.rules;
        let def = &rules.defs[HoneyBee.name()];
        let mut state = ItemState::for_grid([1, 2, 3], 2, if teams { 1044 } else { 1199 });
        let first = 512 + def.use_ms.div_ceil(16) * 16;
        let end = first + def.affect_ms.div_ceil(16) * 16;
        assert!(first + 512 < end);
        let mut ids = vec![];
        // The second pickup and first launch share a step. Track cast IDs
        // through the display so losing or duplicating a hit cannot hide behind a count.
        for now in (0..=end + 1024).step_by(16) {
            cars[1].pos[2] = match now {
                0..=511 => 0.,
                512..=1023 => -10.,
                _ => -20.,
            };
            cars[1].pressed = matches!(now, 512 | 1024);
            state.tick_on_course(rules, &cars, now, (now / 16).into(), 0, &mut NoCourse)?;
            if matches!(now, 0 | 512) {
                assert_eq!(state.cars[1].slot, Some(HoneyBee));
            }
            for event in &state.events {
                if event.outcome == openkart_rules::race_items::Outcome::Cast {
                    assert_eq!((event.item, event.owner, event.target), (HoneyBee, 1, 0));
                    ids.push(event.id);
                }
            }
            display.accept_view(state.presentation(), now);
            if now == 1024 {
                assert_eq!(ids.len(), 2);
                assert_ne!(ids[0], ids[1]);
            }
            let mut hits: Vec<_> = flying_hits(&display, 0).collect();
            hits.sort_unstable();
            let expected = if now < first || now >= end + 512 {
                &[][..]
            } else if now < first + 512 {
                &ids[..1]
            } else if now < end {
                &ids[..]
            } else {
                &ids[1..]
            };
            assert_eq!(hits, expected, "teams={teams}, now={now}");
            for slot in [1, 2] {
                assert!(flying_hits(&display, slot).next().is_none());
            }
        }
        assert_eq!(ids.len(), 2);
    }
    Ok(())
}
