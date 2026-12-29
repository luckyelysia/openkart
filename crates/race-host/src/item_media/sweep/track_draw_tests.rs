use super::*;
use game::test_fixtures::NoCourse;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_ice_and_village_grid_draws_keep_the_same_kart_conversions() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut client = Client::open_with_region(data.as_ref(), Region::Cn)?;
    for teams in [false, true] {
        let mut load = |track| {
            RaceItems::field_for_grid(
                &mut client,
                track,
                vec![972, 32],
                &[[0.; 3]],
                teams,
                Purpose::Grid,
            )
        };
        let village = load("village_R01")?.rules;
        let ice = load("ice_I01")?.rules;
        // This pair exercises a real change in resistance on the second seat.
        // That change must not leak into the first seat's pickup.
        assert_eq!(village.bonuses[&32].chance.get("banana"), None);
        assert_eq!(ice.bonuses[&32].chance.get("banana"), Some(&100));
        assert_eq!(ice.draws.tiers, village.draws.tiers);
        assert_eq!(ice.bonuses.len(), village.bonuses.len());
        for (kart, bonus) in &village.bonuses {
            assert_eq!(ice.bonuses[kart].transforms, bonus.transforms, "{kart}");
        }
        let mut cars = [racer(0, 0.), racer(1, -20.)];
        if teams {
            cars[0].team = Some(1);
            cars[1].team = Some(2);
        }
        // Select a leader cloud draw using the real table. Do not inject the
        // resulting item or the kart's conversion into either inventory.
        let seed = (1..=10_000)
            .find(|&seed| {
                let mut rng = seed;
                village.draws.choose(&mut rng, &cars, &cars[0]).0 == "cloud2"
            })
            .ok_or("no leader cloud draw")?;
        let mut rolls = Vec::new();
        for rules in [&village, &ice] {
            let mut state = ItemState::for_grid([1, 2], 1, seed);
            state.tick_on_course(rules, &cars, 0, 0, 0, &mut NoCourse)?;
            assert_eq!(state.cars[0].slot, Some(Item::DarkCloud));
            assert!(state.cars[1].slot.is_none());
            assert!(state.events.iter().any(|e| e.owner == 0
                && e.item == Item::DarkCloud
                && e.outcome == Outcome::Pickup(0)));
            rolls.push(state.rng);
        }
        assert_eq!(rolls[0], rolls[1]);
    }
    Ok(())
}
