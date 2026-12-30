use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn school_swap_ignores_room_opening_on_retry() -> Result<(), String> {
    let data = data(false);
    let dir = tempfile::tempdir().unwrap();
    let (mut lesson, prepared) =
        Session::prepare_session(&data, dir.path(), Id::School(8), "paragonV1", "dao")?;
    let mut race = prepared.unwrap();
    // Reopen the lesson field after supplying an incompatible room selection.
    let (spec, _) = race
        .0
        .legacy_mut()?
        .preparation
        .as_mut()
        .unwrap()
        .driving_fixture();
    spec["startItemId"] = 10.into();
    spec["startItemUid"] = 0xf000_0001_u32.into();
    lesson.simulation = Simulation::SchoolItems(Box::new(school_items::Field::load(
        &mut race,
        &data,
        lesson.course(),
    )?));
    for retry in [false, true] {
        if retry {
            lesson.retry()?;
        }
        assert_eq!(lesson.observe(DRIVER)?.slots, [13., 5., -1.]);
        assert_eq!(lesson.cards(), Some(5));
        for tick in 1..=220 {
            let frame = lesson.advance(
                Action {
                    swap: tick == 220,
                    ..Default::default()
                },
                false,
                false,
            )?;
            let expected = if tick == 220 {
                [5., 13., -1.]
            } else {
                [13., 5., -1.]
            };
            assert_eq!(frame.driver.slots, expected, "tick={tick} retry={retry}");
        }
        assert_eq!(lesson.cards(), Some(4));
    }
    Ok(())
}
