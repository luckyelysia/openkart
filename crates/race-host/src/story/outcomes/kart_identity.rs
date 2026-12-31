use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_p3563_item_effects_follow_the_equipped_kart_row() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    // Two regional rows share a model whose base ID has been reassigned.
    // A genuine alias still resolves to the registered owner.
    for (row, expected) in [(641, 641), (676, 676), (567, 590)] {
        let (mut pack, catalog) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
        let mut m = pack.story_mission("Castle_Episode1:5:0")?;
        m.kart = Some(row);
        let kart = catalog.resolve_item(AssetKind::Kart, &EquipmentItem::Id(row))?;
        pack.prepare_story_kart(&mut m, &kart)?;
        assert_eq!(m.items.as_ref().unwrap().bank.rules.karts[0], expected);
        let mut race = assemble(pack, &catalog, m)?;
        assert_eq!(race.effective_kart_item_id(), Some(expected));
        let mut session = race.start_headless(race.start_slot())?;
        session.advance(0., &[])?;
        post_step(race.story.as_mut(), &mut session)?;
        let items = race.story.as_ref().unwrap().items.as_ref().unwrap();
        assert_eq!(items.bank.rules.karts[0], expected);
        session.try_end()?;
    }
    Ok(())
}
