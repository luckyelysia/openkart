use super::*;

#[test]
#[ignore = "P3563 and isolated ghost storage"]
fn team_emp_checks_retirement_on_the_commit_that_expires_grace() -> Result<(), String> {
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let mut prepared = PreparedRace::load_room_driver(
        data.as_ref(),
        "village_R01",
        "cotton5",
        "bazzi",
        crate::RaceOptions {
            mode: RaceMode::ItemTeam,
            ..crate::RaceOptions::new(1)
        },
        crate::Region::Cn,
        None,
    )?;
    let mut room = prepared.authority(
        roster(4).with_teams(vec![1, 2, 1, 2])?,
        POLICY,
        Limits {
            loading_steps: 10,
            first_finish_steps: None,
            grace_steps: 4,
            finish_steps: 50,
        },
    )?;
    room.enable_items(1474, vec![[140.6, 26.85, -532.], [146.9, 26.85, -535.]])?;
    let manifest = room.manifest().clone();
    room.begin_loading(0)?;
    for id in 1..=4 {
        room.loaded(0, RACE, ParticipantId(id), &manifest)?;
    }
    let neutral = |t, id| super::super::m2_authority::neutral(RACE, t, id);
    let mut prior = [Action::default()];
    for t in 0..=1210 {
        let mut inputs = if t >= 300 {
            pilot(&mut room.world, &mut prior, t)?
        } else {
            vec![neutral(t, 1)]
        };
        for (id, start, release) in [(2, 1100, 1180), (3, 210, 270)] {
            let action = |step| Action {
                forward: (start..release).contains(&step),
                ..Default::default()
            };
            let mut buf = [InputEdge::default(); 8];
            inputs.push(if id == 2 && t == 1210 {
                tap(t, id)
            } else {
                StepInput::from_edges(
                    RACE,
                    ParticipantId(id),
                    t,
                    t,
                    action(t),
                    action(t).edges(action(t.saturating_sub(1)), &mut buf),
                )?
            });
        }
        inputs.push(neutral(t, 4));
        room.advance(RACE, t + 1, &inputs)?;
    }
    let items = room.items().unwrap();
    assert_eq!(items.cars[2].slot, Some(Item::Emp));
    let [launch] = items.events.as_slice() else {
        panic!("missing UFO launch")
    };
    assert_eq!(
        (launch.item, launch.outcome, launch.owner, launch.target),
        (Item::Ufo, Outcome::Cast, 1, 0)
    );
    let cast = launch.id;
    let saved = room.checkpoint()?;

    // Drop the target, the launcher or the rescuer immediately after launch.
    // The fourth missing step is still within grace. The fifth retires the
    // driver before the room processes teammates' inputs for that step.
    for (missing, press, reload, rescue, impact) in [
        (1, Some(1214), false, true, None),
        (1, Some(1215), false, false, Some(Outcome::Miss)),
        (1, Some(1215), true, true, None),
        (2, Some(1215), false, true, None),
        (2, None, false, false, Some(Outcome::Hit)),
        (3, None, false, false, Some(Outcome::Hit)),
    ] {
        room.restore(&saved)?;
        let mut controls = prior;
        let mut pulses = vec![];
        let mut rescues = vec![];
        let mut impacts = vec![];
        for t in 1211..=1305 {
            let mut inputs = if missing == 1 {
                vec![]
            } else {
                pilot(&mut room.world, &mut controls, t)?
            };
            for id in 2..=4 {
                if id != missing {
                    inputs.push(if id == 3 && press == Some(t) {
                        tap(t, id)
                    } else {
                        neutral(t, id)
                    });
                }
            }
            let mask = if reload { 1 << (missing - 1) } else { 0 };
            room.advance_reconnecting(RACE, t + 1, &inputs, mask)?;
            assert_eq!(
                room.is_dnf(ParticipantId(missing))?,
                t >= if reload { 1223 } else { 1215 }
            );
            if t == 1215 && !reload {
                assert_eq!(
                    room.advance(RACE, t + 2, &[tap(t + 1, missing)])
                        .unwrap_err(),
                    "Retired participant"
                );
            }
            let items = room.items().unwrap();
            if matches!(t, 1215 | 1303 | 1304) {
                let view = items.presentation();
                let present = view.active.iter().any(|row| row.cast == cast);
                let retained = !rescue && (t < 1304 || impact == Some(Outcome::Hit));
                assert_eq!(present, retained, "missing={missing} press={press:?} t={t}");
            }
            for e in &items.events {
                match (e.item, e.outcome, e.owner, e.target) {
                    (Item::Emp, Outcome::Cast, 2, 2) => pulses.push(t),
                    (Item::Emp, Outcome::Hit, 2, 0) => rescues.push(t),
                    (Item::Ufo, outcome, 1, 0) => {
                        assert_eq!(e.cast, Some(cast));
                        impacts.push((t, outcome));
                    }
                    _ => panic!("unexpected event {e:?} at {t}"),
                }
            }
        }
        assert_eq!(pulses, press.as_slice());
        assert_eq!(rescues, if rescue { vec![press.unwrap()] } else { vec![] });
        assert_eq!(
            impacts,
            impact
                .map(|outcome| (1304, outcome))
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}
