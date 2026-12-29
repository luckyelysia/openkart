use super::*;
use crate::{authority::Authority, items::Item};

const CONTACTS: [[f64; 3]; 2] = [BOXES[0], [144.65, 27., -539.]];
const FIRST: u32 = 210;
const SAMPLES: &[(u32, &[u8])] = &[
    (0, &[]),
    (112, &[10]),
    (256, &[]),
    (368, &[10]),
    (384, &[10]),
    (400, &[10, 8]),
    (496, &[10, 8]),
    (512, &[8]),
    (640, &[]),
    (768, &[8]),
    (880, &[8]),
    (896, &[]),
];

#[test]
#[ignore = "requires P3563 and an offscreen desktop GPU"]
fn room_overlap_notices_follow_the_accepted_frame() -> Result<(), String> {
    crate::tests::run_item_gpu_test(check_overlap)
}

fn samples(prepared: &mut PreparedRace, teams: bool) -> Result<Feed, String> {
    let mut roster = Roster::new(
        RaceId(42),
        (0..2)
            .map(|slot| Entry {
                slot,
                participant: ParticipantId(u64::from(slot) + 1),
                vehicle: VehicleId(u64::from(slot) + 1),
            })
            .collect(),
    )?;
    if teams {
        roster = roster.with_teams(vec![1, 2])?;
    }
    let mut room: Authority = prepared.authority(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            grace_steps: 600,
            first_finish_steps: None,
            finish_steps: 100,
        },
    )?;
    room.enable_items(42, CONTACTS.to_vec())?;
    let manifest = load_pair(&mut room)?;
    let mut updates = Vec::new();
    for step in 0..=FIRST + 56 {
        if step == FIRST {
            room.place_for_pickup(CONTACTS[0], Item::Shield)?;
        }
        if step == FIRST + 24 {
            room.place_for_pickup(CONTACTS[1], Item::Banana)?;
        }
        room.advance(manifest.roster.race(), u64::from(step + 1), &[])?;
        if step < FIRST {
            continue;
        }
        let state = room.items().unwrap();
        let dt = (step - FIRST) * 16;
        let held = state.cars[0].names().collect::<Vec<_>>();
        if dt < 384 {
            assert_eq!(held, ["shield"]);
        } else {
            assert_eq!(held, ["shield", "banana"]);
        }
        if !SAMPLES.iter().any(|s| s.0 == dt) {
            continue;
        }
        let wire = serde_json::to_vec(&state.presentation()).unwrap();
        let view: crate::items::ItemView = serde_json::from_slice(&wire).unwrap();
        assert!(view.validate(2, room.steps(), CONTACTS.len()));
        updates.push(FieldUpdate {
            step: room.steps(),
            frames: room.frames().to_vec(),
            status: FieldStatus {
                team: manifest.roster.teams().map(|ids| ids[0]),
                scores: room.team_scores()?,
                item: state.cars[0].slot,
                item_view: Some(view),
                ..Default::default()
            },
            receipt: None,
        });
    }
    Ok(Feed {
        manifest,
        updates: updates.into_iter(),
    })
}

fn check_overlap() -> Result<(), String> {
    let data = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap());
    let mut gpu =
        pollster::block_on(BevyRenderer::offscreen([480, 270], true)).map_err(|e| e.to_string())?;
    let mut failures = Vec::new();
    for team in [false, true] {
        let mut options = RaceOptions::new(1);
        options.mode = crate::RaceMode::grid(true, team);
        let mut prepared = PreparedRace::load_room_driver(
            &data,
            "village_R01",
            "dragonSaberX",
            "bazzi",
            options.clone(),
            Region::Cn,
            None,
        )?;
        let feed = samples(&mut prepared, team)?;
        let mut app = mount_item_room(gpu, &data, &options, Some(0), PairFeed(feed))?;
        for sample in std::iter::once(None).chain(SAMPLES.iter().copied().map(Some)) {
            app.world.as_mut().unwrap().legacy()?.trace_room_hud();
            let now = Instant::now();
            app.pacing = FramePacing::new(now);
            assert!(app
                .draw_candidate(|| now + Duration::from_millis(16))?
                .is_none());
            let Some((dt, expected)) = sample else {
                continue;
            };
            assert_eq!(app.ticks, FIRST + dt / 16 + 1);
            let feed = app.race.as_ref().unwrap().feed.as_ref().unwrap();
            let view = &feed.items.as_ref().unwrap().view;
            assert_eq!(view.now, FIRST * 16 + dt);
            let slots = match dt {
                512..=880 => [10., -1., -1.],
                896 => [10., 8., -1.],
                _ => [-1.; 3],
            };
            assert_eq!(view.slots[0].0, slots, "team={team} at {dt}");
            let icons = app
                .world
                .as_mut()
                .unwrap()
                .legacy()?
                .submitted_pickup_icons();
            eprintln!(
                "NOTICE {team} {dt} {:?} {:?} {icons:?}",
                view.slots[0].0, view.pickups[0]
            );
            if icons != expected {
                failures.push((team, dt, icons, expected));
            }
        }
        app.release_candidate();
        gpu = app.entry_renderer.take().unwrap();
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}

struct PairFeed(Feed);

impl RaceFeed for PairFeed {
    fn item_teams(&self) -> bool {
        self.0.item_teams()
    }
    fn item_boxes(&self) -> Option<&[[f64; 3]]> {
        Some(&CONTACTS)
    }
    fn manifest(&self) -> Option<&Manifest> {
        self.0.manifest()
    }
    fn start(&mut self) -> Result<(), String> {
        self.0.start()
    }
    fn drive(&mut self, action: Action) -> Result<(), String> {
        self.0.drive(action)
    }
    fn reset(&mut self) -> Result<(), String> {
        self.0.reset()
    }
    fn poll(&mut self) -> Result<Option<FieldUpdate>, String> {
        self.0.poll()
    }
}
