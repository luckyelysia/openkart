//! Exercise the focus event after Winit translation, without a window or renderer.
use super::*;
use crate::{
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    items::Item,
    session::{
        feed::{FieldUpdate, RaceFeed},
        Action,
    },
    InputEdge, PreparedRace, RaceMode, RaceOptions, RacePack, Region,
};

const BOXES: [[f64; 3]; 1] = [[142.5, 27., -527.5]];

// Capture only the outgoing controls. The room below resolves the item itself.
struct Controls(mpsc::Sender<Action>);

impl RaceFeed for Controls {
    fn item_teams(&self) -> bool {
        false
    }
    fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        Some(&BOXES)
    }
    fn manifest(&self) -> Option<&crate::authority::Manifest> {
        None
    }
    fn start(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn drive(&mut self, action: Action) -> Result<(), String> {
        self.0.send(action).map_err(|e| e.to_string())
    }
    fn reset(&mut self) -> Result<(), String> {
        panic!("unexpected reset")
    }
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
        Ok(None)
    }
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn room_focus_loss_discards_queued_press_but_releases_submitted_aim() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let (track, kart, rider) = ("village_R01", "dragonSaberX", "bazzi");
    let mut options = RaceOptions::new(1);
    options.mode = RaceMode::ItemSolo;
    let mut prepared = PreparedRace::load_room_driver(
        &data,
        track,
        kart,
        rider,
        options.clone(),
        Region::Cn,
        None,
    )?;
    let id = RaceId(42);
    let roster = Roster::new(
        id,
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
            })
            .collect(),
    )?;
    let mut world = prepared.world_session(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        None,
    )?;
    world.enable_items(88, BOXES.to_vec())?;
    let mut previous = [Action::default(); 2];
    let mut inputs = |tick: u64, local: Action| {
        let remote = Action {
            forward: tick > 195,
            ..Default::default()
        };
        [local, remote]
            .into_iter()
            .enumerate()
            .map(|(slot, held)| {
                let mut edges = [InputEdge::default(); 8];
                let before = std::mem::replace(&mut previous[slot], held);
                StepInput::from_edges(
                    id,
                    ParticipantId(slot as u64 + 1),
                    tick - 1,
                    tick - 1,
                    held,
                    held.edges(before, &mut edges),
                )
            })
            .collect::<Result<Vec<_>, _>>()
    };
    // As in the room pet fixture, the trailing driver picks up a rocket.
    for tick in 1..284 {
        world.advance(&inputs(
            tick,
            Action {
                forward: tick > 204,
                ..Default::default()
            },
        )?)?;
    }
    assert_eq!(world.items().unwrap().cars[0].slot, Some(Item::Rocket));

    let (mut app, rx) = item_desktop(&data, track, kart, rider, options)?;
    let poll = |app: &mut Desktop| -> Result<(), String> {
        let feed = app.race.as_mut().unwrap().feed.as_mut().unwrap();
        feed.poll(&mut app.input, None)?;
        Ok(())
    };
    let key = PhysicalKey::Code(KeyCode::ControlLeft);
    app.keyboard_input(key, ElementState::Pressed, false, 10.)?;
    assert!(app.input.has_pending_edges());
    app.activity(RaceDisplayEvent::FocusChanged { focused: false })?;
    poll(&mut app)?;
    assert!(rx.try_recv().is_err());
    assert!(!app.input.has_pending_edges());

    app.activity(RaceDisplayEvent::FocusChanged { focused: true })?;
    app.keyboard_input(key, ElementState::Pressed, false, 20.)?;
    poll(&mut app)?;
    let held = rx.try_recv().unwrap();
    assert!(held.boost);
    world.advance(&inputs(284, held)?)?;
    let state = world.items().unwrap();
    assert_eq!(state.presentation().aim(0), Some(Some(1)));
    assert!(state.casts.is_empty());

    app.activity(RaceDisplayEvent::FocusChanged { focused: false })?;
    let released = rx.try_recv().unwrap();
    assert_eq!(released.mask(), 0);
    world.advance(&inputs(285, released)?)?;
    let state = world.items().unwrap();
    assert_eq!(state.presentation().aim(0), None);
    assert_eq!(state.casts.len(), 1);
    let shot = &state.casts[0];
    assert_eq!((shot.item, shot.owner, shot.target), (Item::Rocket, 0, 1));
    poll(&mut app)?;
    assert!(rx.try_recv().is_err());
    Ok(())
}

fn item_desktop(
    data: &std::path::Path,
    track: &str,
    kart: &str,
    rider: &str,
    options: RaceOptions,
) -> Result<(Desktop, mpsc::Receiver<Action>), String> {
    let (pack, _) =
        RacePack::discover_for_race(data, Region::Cn, Some([track, kart, rider]), &mut |_| {})?;
    let mut race = Race::load_room_from_pack(pack, track, kart, rider, options, None, &mut |_| {})?;
    let (tx, rx) = mpsc::channel();
    race.follow_field(2, Some(0), Controls(tx))?;
    race.feed.as_mut().unwrap().start()?;
    let mut app = Desktop::new(Some(race), DesktopOptions::new(800, 600), None, None)?;
    app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
    app.send_display(RaceDisplayEvent::FramePresented);
    Ok((app, rx))
}

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn item_room_exit_releases_held_control_before_cancel_or_confirm() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut options = RaceOptions::new(1);
    options.mode = RaceMode::ItemSolo;
    let (mut app, rx) = item_desktop(&data, "village_R01", "dragonSaberX", "bazzi", options)?;
    let press = |app: &mut Desktop, key, repeat, now| {
        app.keyboard_input(PhysicalKey::Code(key), ElementState::Pressed, repeat, now)
    };
    assert!(press(&mut app, KeyCode::ControlLeft, false, 10.)?.is_none());
    app.race
        .as_mut()
        .unwrap()
        .feed
        .as_mut()
        .unwrap()
        .poll(&mut app.input, None)?;
    assert!(rx.try_recv().unwrap().boost);
    assert!(press(&mut app, KeyCode::Escape, false, 20.)?.is_none());
    assert!(app.confirm_leave);
    assert_eq!(rx.try_recv().unwrap().mask(), 0);
    assert!(press(&mut app, KeyCode::Enter, true, 30.)?.is_none());
    assert!(app.confirm_leave);
    assert!(press(&mut app, KeyCode::Escape, false, 40.)?.is_none());
    assert!(!app.confirm_leave);
    assert!(press(&mut app, KeyCode::Escape, false, 50.)?.is_none());
    assert!(app.confirm_leave);
    assert!(matches!(
        press(&mut app, KeyCode::Enter, false, 60.)?,
        Some(Outcome::Quit)
    ));
    assert!(rx.try_recv().is_err());
    Ok(())
}
