//! Exercise queue delivery through a committed field, without injecting gauge state.
use openkart_race_host::{
    authority::Limits,
    host::inputs::{Entry, ParticipantId, Policy, RaceId, Roster, StepInput, VehicleId},
    session::Action,
    InputEdge, PreparedRace, RaceMode, RaceOptions, Region, SpeedGrade, TICK_MS,
};

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn a_drift_publishes_to_teammates_before_their_gauges_advance() -> Result<(), String> {
    exercise_gauge(SpeedGrade::Standard, false)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn s4_upgrades_locally_without_contributing_to_the_team_pool() -> Result<(), String> {
    exercise_gauge(SpeedGrade::S4, true)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn infinite_speed_upgrades_locally_without_contributing_to_the_team_pool() -> Result<(), String> {
    exercise_gauge(SpeedGrade::Infinite, true)
}

fn exercise_gauge(speed: SpeedGrade, direct: bool) -> Result<(), String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut pack = PreparedRace::load(
        data.as_ref(),
        "desert_I01",
        "dragonSaberX",
        "bazzi",
        RaceOptions {
            speed,
            mode: RaceMode::SpeedTeam,
            ..RaceOptions::new(3)
        },
        Region::Cn,
    )?;
    let id = RaceId(42);
    let entries = (0..3)
        .map(|slot| Entry {
            slot,
            participant: ParticipantId(u64::from(slot) + 1),
            vehicle: VehicleId(20 - u64::from(slot)),
        })
        .collect();
    let roster = Roster::new(id, entries)?.with_teams(vec![2, 1, 2])?;
    let mut race = pack.authority(
        roster,
        Policy {
            ahead: 2,
            hold_steps: 1,
        },
        Limits {
            loading_steps: 10,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 12,
        },
    )?;
    let manifest = race.manifest().clone();
    race.begin_loading(0)?;
    for seat in manifest.roster.entries() {
        race.loaded(0, id, seat.participant, &manifest)?;
    }

    // Publication happens after physics. The next frame sets the queue clock,
    // then increments accumulate from that same origin at +16, +32 and +48 ms.
    assert_eq!(TICK_MS, 16);
    let expected = [0., 0., 0.0016000001_f32, 0.0048000002, 0.0096000005];
    let mut published = None;
    let mut conversion = Vec::new();
    let mut previous = [Action::default(); 3];
    for step in 0..400 {
        let mut batch = Vec::new();
        for (slot, prior) in previous.iter_mut().enumerate() {
            let action = Action {
                forward: slot == 0 && step > 0,
                left: slot == 0 && (250..290).contains(&step),
                drift: slot == 0 && (250..275).contains(&step),
                right: slot == 0 && (290..314).contains(&step),
                ..Action::default()
            };
            let mut edges = [InputEdge::default(); 8];
            let mut edges = action.edges(*prior, &mut edges).to_vec();
            // Tap immediately after the first grant, then tap again the next
            // frame. Only the second press can consume the upgraded slot.
            if slot == 0 && matches!(conversion.len(), 1 | 2) {
                edges.extend([true, false].map(|down| InputEdge {
                    action: openkart_race_host::action::BOOST,
                    down,
                }));
            }
            batch.push(StepInput::from_edges(
                id,
                ParticipantId(slot as u64 + 1),
                step,
                step,
                action,
                &edges,
            )?);
            *prior = action;
        }
        race.advance(id, step + 1, &batch)?;
        let pools = race.team_nitro_pools().unwrap();
        let frames = race.frames();
        assert_eq!(pools[0], 0.);
        assert_eq!(frames[1].team_nitro, Some(Default::default()));
        assert_eq!(frames[0].team_nitro, frames[2].team_nitro);
        let ratio = frames[2].team_nitro.unwrap().ratio;
        if direct {
            assert_eq!(pools[1], 0., "{speed:?} on step {step}");
            assert_eq!(ratio, 0.);
            let car = frames[0];
            if conversion.len() < 3 && (!conversion.is_empty() || car.slots[0] != -1.) {
                conversion.push((car.slots[0], car.slot_disabled[0], car.booster_state));
            }
            assert!(!frames[2].slots.contains(&14.));
            continue;
        }
        if pools[1] == 0. && published.is_none() {
            assert_eq!(ratio, 0.);
            continue;
        }
        let elapsed = (step - *published.get_or_insert(step)) as usize;
        assert_eq!(ratio, f64::from(expected[elapsed]), "frame {elapsed}");
        if elapsed + 1 == expected.len() {
            return Ok(());
        }
    }
    if direct {
        assert_eq!(
            conversion,
            [(14., true, 0), (14., false, 0), (-1., false, 4)],
            "{speed:?} grant, locked tap, unlocked tap"
        );
        return Ok(());
    }
    Err(format!(
        "No team gauge sequence after the drift for {speed:?}"
    ))
}
