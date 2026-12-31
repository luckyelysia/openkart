use super::*;

#[test]
#[ignore = "requires the CN P3563 pack and an offscreen GPU"]
fn story_recording_launch() -> Result<(), String> {
    if ran_in_fresh_process() {
        return Ok(());
    }
    // Both recorded cars in this knockout start on the player's GO. Their
    // recorded launch pose and exhaust must not leak into the countdown.
    let mut app = story_desktop("chapter1:11:0", "village_R01")?;
    let mut countdown_seen = false;
    let mut started = false;
    for delta in std::iter::once(0).chain(std::iter::repeat_n(500, 16)) {
        let now = Instant::now();
        app.pacing = FramePacing::new(now);
        assert!(app
            .draw_candidate(|| now + Duration::from_millis(delta))?
            .is_none());
        let session = app.session.as_mut().unwrap();
        let scene = app.world.as_mut().unwrap().legacy()?;
        let motion = scene.replay_motion(&mut session.engine)?;
        let evidence: serde_json::Value =
            serde_json::from_str(&scene.race_vehicle_evidence(&session.engine)?).unwrap();
        let mounts = evidence["participantBoosters"].as_array().unwrap();
        let flame = mounts
            .iter()
            .any(|m| m["visible"] == true && m["indices"].as_u64().unwrap() > 0);
        started = session.last.phase == 2;
        assert_eq!(motion, if started { 14 } else { 3 });
        assert_eq!(flame, started);
        if started {
            break;
        }
        countdown_seen |= session.last.countdown_start_ms.is_some();
    }
    assert!(countdown_seen && started);
    app.release_candidate();
    Ok(())
}
