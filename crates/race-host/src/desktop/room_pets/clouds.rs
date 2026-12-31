use super::*;
use crate::authority::{Authority, MemoryResults};
use crate::items::{Item, Outcome as ItemOutcome};

#[test]
#[ignore = "requires P3563 and offscreen desktop GPU"]
fn room_cloud_draw_follows_receiver_through_exit_prompt_spectating_and_rematch(
) -> Result<(), String> {
    crate::tests::run_item_gpu_test(check_room)
}

fn drive(grid: &mut Authority, delay: u64, samples: &[u32]) -> Result<Feed, String> {
    let manifest = load_pair(grid)?;
    let race_id = manifest.roster.race();
    let mut updates = Vec::new();
    let mut previous = [Action::default(); 2];
    for tick in 1..=u64::from(*samples.last().unwrap()) {
        let inputs = [0, 1].map(|seat| {
            let held = Action {
                forward: tick > 204 + if seat == 1 { delay } else { 0 },
                boost: seat == 0 && tick == 284,
                ..Action::default()
            };
            let mut edges = [InputEdge::default(); 8];
            let before = std::mem::replace(&mut previous[seat], held);
            StepInput::from_edges(
                race_id,
                manifest.roster.entries()[seat].participant,
                tick - 1,
                tick - 1,
                held,
                held.edges(before, &mut edges),
            )
            .unwrap()
        });
        grid.advance(race_id, tick, &inputs)?;
        let state = grid.items().unwrap();
        if tick == 247 || tick == 284 {
            let expected = if tick == 247 {
                ItemOutcome::Pickup(0)
            } else {
                ItemOutcome::Cast
            };
            assert!(state
                .events
                .iter()
                .any(|e| e.owner == 0 && e.item == Item::Cloud2 && e.outcome == expected));
            assert_eq!(state.cars[0].slot, (tick == 247).then_some(Item::Cloud2));
        }
        if !samples.contains(&grid.steps()) {
            continue;
        }
        let mut status = FieldStatus {
            item_view: Some(state.presentation()),
            ..Default::default()
        };
        for entry in manifest.roster.entries() {
            status.dnf[entry.slot as usize] = grid.is_dnf(entry.participant)?;
        }
        let receipt = grid.pending().map(|result| {
            let mut ranks = vec![None; 2];
            for event in &result.finishers {
                ranks[event.slot as usize] = event.rank;
            }
            ranks
        });
        updates.push(FieldUpdate {
            step: grid.steps(),
            frames: grid.frames().to_vec(),
            status,
            receipt,
        });
    }
    Ok(Feed {
        manifest,
        updates: updates.into_iter(),
    })
}

fn key(app: &mut Desktop, code: KeyCode) -> Result<(), String> {
    assert!(app
        .keyboard_input(PhysicalKey::Code(code), ElementState::Pressed, false, 0.)?
        .is_none());
    Ok(())
}

fn draw(app: &mut Desktop, tick: u32, active: bool, visible: bool) -> Result<(), String> {
    app.world.as_mut().unwrap().legacy()?.trace_room_hud();
    let now = Instant::now();
    app.pacing = FramePacing::new(now);
    assert!(app
        .draw_candidate(|| now + Duration::from_millis(16))?
        .is_none());
    if tick == 0 {
        return Ok(());
    }
    assert_eq!(app.ticks, tick);
    let feed = app.race.as_ref().unwrap().feed.as_ref().unwrap();
    let media = feed.items.as_ref().unwrap();
    // The screen can be suppressed while the receiver still has the cue.
    if feed.slot.is_none() {
        assert!(media.spectator);
        let watching = match tick {
            426 => 1,
            427 => 0,
            _ => usize::MAX,
        };
        assert_eq!(media.focus, watching);
    }
    assert_eq!(media.view.cloud_screen(0), None);
    assert_eq!(media.view.cloud_screen(1).is_some(), active, "tick={tick}");
    let draws = app.world.as_mut().unwrap().legacy()?.submitted_clouds();
    assert_eq!(draws, visible.then_some(0).as_slice(), "tick={tick}");
    Ok(())
}

fn check_room() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut options = RaceOptions::new(1);
    options.mode = crate::RaceMode::ItemSolo;
    let mut prepared = PreparedRace::load_room_driver(
        &data,
        "village_R01",
        "dragonSaberX",
        "bazzi",
        options.clone(),
        Region::Cn,
        None,
    )?;
    // Seed 42 gives the leader Cloud2 at the shared box. The trailing
    // driver starts late enough to cross it after deployment.
    let mut grid = pair(&mut prepared, std::iter::empty(), Some(520))?;
    grid.enable_items(42, BOXES.to_vec())?;
    let feed = drive(&mut grid, 140, &[424, 425, 426, 427, 428, 519, 520])?;
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen([480, 270], true)).map_err(|e| e.to_string())?;
    for seat in [Some(1), None] {
        let mut app = mount_item_room(gpu, &data, &options, seat, feed.clone())?;
        draw(&mut app, 0, false, false)?;
        draw(&mut app, 424, false, false)?;
        draw(&mut app, 425, true, seat.is_some())?;
        if seat.is_some() {
            // A network room keeps receiving frames during the exit prompt.
            assert!(app.pause_input(PauseIntent::Toggle)?.is_none());
            assert!(!app.pause_menu_open());
            draw(&mut app, 426, true, true)?;
            key(&mut app, KeyCode::Escape)?;
            assert!(app.confirm_leave);
            draw(&mut app, 427, true, true)?;
            key(&mut app, KeyCode::Escape)?;
            assert!(!app.confirm_leave);
            draw(&mut app, 428, true, true)?;
        } else {
            for (tick, code, focus) in [
                (426, KeyCode::Digit2, Some(1)),
                (427, KeyCode::Digit1, Some(0)),
                (428, KeyCode::Digit0, None),
            ] {
                key(&mut app, code)?;
                assert_eq!(app.spectator().unwrap().seat(), focus);
                draw(&mut app, tick, true, false)?;
            }
        }
        // The next accepted frame times out both drivers before the cue expires.
        draw(&mut app, 519, true, seat.is_some())?;
        draw(&mut app, 520, true, false)?;
        assert!(app.settlement_complete);
        app.release_candidate();
        gpu = app.entry_renderer.take().unwrap();
    }
    let result = grid.pending().ok_or("missing timeout")?;
    assert_eq!(result.dnf.len(), 2);
    grid.acknowledge(MemoryResults::default().commit(result)?)?;
    grid.rematch(&mut prepared, RaceId(43))?;
    // Start 40 ticks earlier to observe natural expiry in the same time limit.
    // The screen lasts 125 ticks (2000 ms), including 509 but excluding 510.
    let next = drive(&mut grid, 100, &[230, 384, 385, 509, 510])?;
    let mut app = mount_item_room(gpu, &data, &options, Some(1), next)?;
    draw(&mut app, 0, false, false)?;
    for (tick, shown) in [
        (230, false),
        (384, false),
        (385, true),
        (509, true),
        (510, false),
    ] {
        draw(&mut app, tick, shown, shown)?;
    }
    app.release_candidate();
    Ok(())
}
