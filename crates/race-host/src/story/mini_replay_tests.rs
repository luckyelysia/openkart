use super::*;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_p3563_mini_replay_riders() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let (mut pack, _) = RacePack::discover(data.as_ref(), Region::Cn, &mut |_| {})?;
    for (id, mini) in [
        ("chapter_jurassic:4:0", true),
        ("chapter_wkc:4:0", true),
        ("chapter_wkc:5:0", true),
        ("chapter_wkc:9:0", true),
        ("chapter_wkc:10:0", true),
        ("mecha_3:1:0", true),
        ("mecha_3:3:0", true),
        ("mecha_2:5:0", true),
        ("mecha_1:3:0", true),
        ("mecha_1:8:0", true),
        ("chapter_tomb:1:0", false),
        ("chapter_tomb:3:0", false),
        ("chapter_tomb:9:0", false),
        ("chapter_tomb:13:0", false),
    ] {
        let mut mission = pack.story_mission(id)?;
        // The world receives the playback separately from the mission.
        let playback = mission.opponent.take().unwrap();
        assert!(playback.drivers().len() > 0, "{id}");
        assert!(mission.npc_appearances.is_empty(), "{id}");
        assert_eq!(mission.mini_replay_riders, mini, "{id}");
    }
    for id in [
        "chapter_wkc:8:0",
        "mecha_3:2:0",
        "mecha_2:2:0",
        "mecha_1:7:0",
    ] {
        let mission = pack.story_mission(id)?;
        assert!(!mission.mini_replay_riders, "{id}");
        assert!(!mission.npc_appearances.is_empty(), "{id}");
        assert!(mission.npc_appearances.iter().all(|npc| npc.mini), "{id}");
    }
    Ok(())
}
