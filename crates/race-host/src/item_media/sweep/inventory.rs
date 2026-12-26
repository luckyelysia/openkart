use super::*;

/// A fixed landing point isolates inventory handling from terrain tests.
struct InventoryCourse;

impl game::ItemCourse for InventoryCourse {
    fn ahead(&mut self, owner: usize, distance: f64) -> Result<Point, &'static str> {
        fixed_destination(owner, distance)
    }

    fn cloud_frame(&mut self, _: usize) -> Result<[f64; 9], &'static str> {
        Ok([0., 0., 0., 0., 0., 1., 0., 1., 0.])
    }

    fn traps(
        &mut self,
        _: usize,
        _: &Racer,
        _: Item,
    ) -> Result<Option<Vec<game::TrapSite>>, &'static str> {
        Ok(Some(vec![game::TrapSite {
            point: [0., -2., 0.],
            normal: [0., 0., 1.],
            launch: None,
            fixed: None,
        }]))
    }
}

/// Injected inventory-only coverage: each ready slot is assigned directly,
/// the course uses a fixed landing point, kart conversions are disabled and
/// only two ticks are run. This checks one-press consumption and authored
/// variant binding; it is not evidence of natural drop reachability.
///
/// Real P3563 cloud sources are checked separately by
/// `p3563_story_item_evidence_matches_catalog` and
/// `p3563_grid_cloud_sources_cover_natural_states`. Cloud, RainbowCloud and
/// RainbowCloud2 have no natural P3563 source and remain marked as
/// injection-only here.
#[test]
#[ignore = "requires OPENKART_P3563_DATA"]
fn pack_inventory_consumes_one_press_and_binds_the_selected_variant() -> Result<(), String> {
    use Item::*;
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let mut client = Client::open_with_region(Path::new(&path), Region::Cn)?;
    let items = [
        WaterBomb,
        CokeBomb,
        SnowBomb,
        InfectedBomb,
        PrisonBomb,
        PumpkinBomb,
        TimeBomb,
        TimeCokeBomb,
        TimeInfectedBomb,
        TimeSnowBomb,
        Banana,
        BigBanana,
        Oil,
        ForceZone,
        Barricade,
        AbyssBarricade,
        Siren,
        SirenShield,
        Devil,
        NewDevil,
        Angel,
        GoldShield,
        ProtectShield,
        SlotLock,
        Booster,
        AnimalBooster,
        Cloud,
        DarkCloud,
        RainbowCloud,
        Cloud2,
        DarkCloud2,
        RainbowCloud2,
    ];
    for teams in [false, true] {
        for room in [false, true] {
            let mut bank = RaceItems::field_for_grid(
                &mut client,
                "village_R01",
                vec![1; 3],
                &[[1000.; 3]],
                teams,
                if room { Purpose::Grid } else { Purpose::Story },
            )?;
            // Exclude kart conversions from both paths.
            bank.rules.karts.fill(u16::MAX);
            bank.load_items(
                &mut client,
                items.iter().map(|i| i.name().to_owned()).collect(),
            )?;
            for item in items {
                let name = item.name();
                if !item.booster() {
                    let def = &bank.rules.defs[name];
                    def.validate(item)?;
                    // Grid deliberately omits presentation assets.
                    if !room {
                        assert!(model_columns(&mut client, &bank, name)? > 0, "{name}");
                    }
                    if item.cloud() {
                        assert_eq!(def.use_ms, 666);
                        assert_eq!(def.life("disappear"), 666);
                        assert_eq!(
                            def.life("set"),
                            if item.cloud_profile().is_some() {
                                10000
                            } else {
                                30000
                            }
                        );
                    }
                }
                let mut state = if room {
                    ItemState::for_grid([101, 102, 103], bank.rules.cubes.len(), 42)
                } else {
                    ItemState::new(3, bank.rules.cubes.len(), 42)
                };
                // Injection only; natural drop tests live in the P3563 tests above.
                state.cars[1].slot = Some(item);
                let mut cars = field();
                for car in &mut cars {
                    car.team = teams.then_some(car.slot % 2);
                }
                cars[1].pressed = true;
                let tick = |state: &mut ItemState, cars: &[Racer], step: u64| {
                    let now = step as u32 * 16;
                    if room {
                        state.tick_on_course(&bank.rules, cars, now, step, 0, &mut InventoryCourse)
                    } else {
                        state.tick(&bank.rules, cars, now, step, 0, fixed_destination)
                    }
                };
                let actions = tick(&mut state, &cars, 1)?;
                assert_eq!(
                    state.cars[1].slot, None,
                    "{name}, teams={teams}, room={room}"
                );
                // Slot 1 has no teammate here, so even Angel has just one recipient.
                let casts = state
                    .events
                    .iter()
                    .filter(|e| e.outcome == Outcome::Cast)
                    .map(|e| (e.item, e.owner))
                    .collect::<Vec<_>>();
                assert_eq!(casts, [(item, 1)], "{name}, teams={teams}, room={room}");
                match item {
                    Booster => assert!(matches!(actions.as_slice(), [Action::Boost(1, 2400)])),
                    AnimalBooster => {
                        assert!(matches!(actions.as_slice(), [Action::AnimalBoost(1, 3600)]))
                    }
                    _ => assert!(state.casts.iter().any(|c| c.item == item), "{name}"),
                }
                cars[1].pressed = false;
                tick(&mut state, &cars, 2)?;
                assert!(
                    !state.events.iter().any(|e| e.outcome == Outcome::Cast),
                    "{name}"
                );
            }
        }
    }
    Ok(())
}
