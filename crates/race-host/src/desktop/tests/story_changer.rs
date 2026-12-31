use super::*;

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn story_item_ai_mounts_inactive_swap_cards() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    let mut app = story_desktop("chapter_camelot:9:0", "forest_I05")?;
    let now = Instant::now();
    app.pacing = FramePacing::new(now);
    assert!(app.draw_candidate(|| now)?.is_none());
    let obs = &app.session.as_ref().unwrap().last;
    assert_eq!(obs.slot_count, 2);
    app.world
        .as_mut()
        .unwrap()
        .legacy()?
        .hud
        .check_changer_hud(obs, Some(0));
    app.release_candidate();
    Ok(())
}
