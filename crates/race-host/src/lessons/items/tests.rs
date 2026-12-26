use super::*;

fn field(s: &Session) -> &Field {
    let Simulation::Items(field) = &s.simulation else {
        panic!("missing item lesson")
    };
    field
}

#[test]
fn validate_route_in_authored_order() {
    let mut route = [""; 18];
    route[4] = "event:swaterbomb";
    route[12] = "event:ufo";
    assert!(check_route(Exercise::Team, route.into_iter()).is_ok());
    route.swap(4, 12);
    assert!(check_route(Exercise::Team, route.into_iter()).is_err());
    route.swap(4, 12);
    route.swap(4, 5);
    assert!(check_route(Exercise::Team, route.into_iter()).is_err());
    assert!(check_route(
        Exercise::Escape,
        ["", "", "event:waterfly", "", "event:waterbomb"].into_iter()
    )
    .is_err());
}

#[test]
fn partner_identity_follows_the_roster() -> Result<(), String> {
    let entries = [7, 9, 2, 5]
        .into_iter()
        .enumerate()
        .map(|(i, slot)| Entry {
            slot,
            participant: ParticipantId(i as u64 + 1),
            vehicle: VehicleId(100 + i as u64),
        })
        .collect();
    let roster = Roster::new(RaceId(3), entries)?.with_teams(vec![2, 2, 1, 1])?;
    assert_eq!(rider(&roster, 0)?, Rider::Rival);
    assert_eq!(rider(&roster, 1)?, Rider::Rival);
    assert_eq!(rider(&roster, 2)?, Rider::Local);
    assert_eq!(rider(&roster, 3)?, Rider::Partner);
    assert!(rider(&roster, 4).is_err());
    Ok(())
}

fn retry(s: &mut Session) -> Result<(), String> {
    s.retry()?;
    assert_eq!(s.verdict(), None);
    let f = field(s);
    assert_eq!(f.grid.revision().simulation, 1);
    assert!(f.grid.finishers().is_empty());
    assert!(f.grid.gate_events().is_empty());
    assert_eq!(f.state.previous, [Action::default(); 4]);
    assert_eq!(f.state.serial, 0);
    assert_eq!(f.state.script, Script::new(f.exercise));
    assert_eq!(
        f.state.items,
        State::new(f.exercise, &f.roster, f.bank.rules.cubes.len()).items
    );
    Ok(())
}

// Submit only driving controls. All route events, cast outcomes and ranks
// below come back from the mounted course and its fixed-step grid.
fn drive(s: &mut Session, id: u64, tick: u32, escape: bool) -> Result<Action, String> {
    let o = s.observe(ParticipantId(id))?;
    let x = o.ahead[1].or(o.ahead[0]).unwrap_or_default()[0];
    let mut a = Action {
        forward: tick >= 186,
        left: x > 2.,
        right: x < -2.,
        ..Default::default()
    };
    if escape
        && field(s)
            .state
            .items
            .casts
            .iter()
            .any(|c| c.target == id as usize - 1 && c.is_anchored_hit())
    {
        a.left = tick % 2 == 0;
        a.right = !a.left;
    }
    Ok(a)
}

fn hints(f: &Frame) -> impl Iterator<Item = &'static str> + '_ {
    f.cues.iter().filter_map(|cue| match cue {
        LessonAction::ShowAction { name, at_ms } => {
            assert_eq!(*at_ms, f.driver.time_ms as u32);
            Some(*name)
        }
        _ => None,
    })
}

fn escape(s: &mut Session) -> Result<(), String> {
    for alternate in [false, true] {
        retry(s)?;
        let mut hits = Vec::new();
        let mut wave = false;
        for tick in 1..1300 {
            let a = drive(s, 1, tick, alternate)?;
            let f = s.advance(a, false, false)?;
            let q = field(s);
            if q.grid.gate_events().iter().any(|e| e.pass.gate == 2) {
                assert!(!wave);
                wave = true;
                assert_eq!(q.state.items.casts.len(), 5);
                for (i, c) in q.state.items.casts.iter().enumerate() {
                    assert_eq!(c.item, Item::WaterBomb);
                    assert_eq!(c.start, f.driver.time_ms as u32 - 400 + i as u32 * 100);
                    assert!(!c.hit);
                }
            }
            let current: Vec<_> = q
                .state
                .items
                .events
                .iter()
                .filter(|e| e.outcome == Outcome::Hit)
                .collect();
            assert_eq!(
                hints(&f).collect::<Vec<_>>(),
                vec!["좌우연타"; current.len()]
            );
            hits.extend(current.iter().map(|e| e.item));
            if let Some(v) = f.verdict {
                assert_eq!(v.passed, alternate);
                assert_eq!(f.driver.finish_ms.is_some(), alternate);
                break;
            }
        }
        assert!(wave);
        assert_eq!(hits, [Item::WaterBomb, Item::WaterFly]);
        assert_eq!(s.verdict().map(|v| v.passed), Some(alternate));
        assert_eq!(s.progress().completion_ms(s.course()).is_some(), alternate);
        eprintln!(
            "{:?} escape alternate={alternate} {:?}",
            s.course().legacy_pack,
            s.verdict()
        );
    }
    Ok(())
}

fn shield(s: &mut Session) -> Result<(), String> {
    for press in [None, Some(395), Some(260)] {
        retry(s)?;
        assert_eq!(field(s).state.items.cars[0].slot, Some(Item::Shield));
        let mut prompts = Vec::new();
        let mut results = Vec::new();
        let mut guards = 0;
        for tick in 1..1000 {
            let mut a = drive(s, 1, tick, true)?;
            a.boost = press == Some(tick);
            let f = s.advance(a, false, false)?;
            prompts.extend(hints(&f));
            let q = field(s);
            results.extend(q.state.items.events.iter().map(|e| (e.item, e.outcome)));
            guards += q
                .state
                .items
                .history
                .events
                .iter()
                .filter(|p| {
                    p.time == f.driver.time_ms as u32
                        && p.item == Some(Item::Shield)
                        && p.phase == "guard"
                })
                .count();
            if let Some(v) = f.verdict {
                assert_eq!(v.passed, press == Some(395));
                assert!(f.driver.finish_ms.is_some() && v.elapsed_ms <= 10000);
                break;
            }
        }
        assert_eq!(prompts, ["아이템_실드"]);
        let success = press == Some(395);
        let mut expected = Vec::new();
        if press.is_some() {
            expected.push((Item::Shield, Outcome::Cast));
        }
        expected.push((
            Item::WaterFly,
            if success {
                Outcome::Blocked
            } else {
                Outcome::Hit
            },
        ));
        assert_eq!(results, expected);
        assert_eq!(guards, usize::from(success));
        assert_eq!(s.verdict().map(|v| v.passed), Some(success));
        eprintln!(
            "{:?} shield press={press:?} {:?}",
            s.course().legacy_pack,
            s.verdict()
        );
    }
    Ok(())
}

fn team(s: &mut Session) -> Result<(), String> {
    for who in [1, 3, 4, 2] {
        retry(s)?;
        let mut prompts = Vec::new();
        let mut emp = false;
        for tick in 1..1700 {
            let mut drivers = [Action::default(); 4];
            let mut a = drive(s, who, tick, true)?;
            a.boost = field(s)
                .state
                .items
                .casts
                .iter()
                .any(|c| c.item == Item::Ufo);
            drivers[who as usize - 1] = a;
            if who == 2 && tick > 435 {
                for i in [0, 2, 3] {
                    drivers[i] = drive(s, i as u64 + 1, tick, true)?;
                }
            }
            let f = s.advance_team(drivers[0], drivers[1], [drivers[2], drivers[3]])?;
            let q = field(s);
            emp |= q
                .state
                .items
                .events
                .iter()
                .any(|e| e.item == Item::Emp && e.outcome == Outcome::Hit);
            for name in hints(&f) {
                assert!(f.verdict.is_none());
                let gate = q.grid.gate_events().iter().find(|e| e.slot == 1).unwrap();
                let cast = q.state.items.casts.last().unwrap();
                assert_eq!(cast.target, 1);
                prompts.push((gate.pass.gate, name, cast.item));
            }
            if let Some(v) = f.verdict {
                assert_eq!(v.passed, who == 2);
                assert_eq!(f.driver.finish_ms.is_some(), who == 1);
                if who == 2 {
                    assert!(q.grid.frames().iter().all(|d| d.continuous_distance > 0.));
                }
                let winner = q.grid.finishers().first().unwrap();
                assert_eq!(winner.slot as u64, who - 1);
                assert_eq!(winner.rank, Some(1));
                break;
            }
        }
        assert_eq!(emp, who == 2);
        if who == 2 {
            assert_eq!(
                prompts,
                [
                    (4, "아이템_날개", Item::TimeBomb),
                    (12, "아이템_우주선날림", Item::Ufo)
                ]
            );
        } else {
            assert!(prompts.is_empty());
        }
        assert_eq!(s.verdict().map(|v| v.passed), Some(who == 2));
        assert_eq!(s.progress().completion_ms(s.course()).is_some(), who == 2);
        eprintln!(
            "{:?} team winner={who} {:?}",
            s.course().legacy_pack,
            s.verdict()
        );
    }
    retry(s)
}

#[test]
#[ignore = "requires three classic CN school packs"]
fn classic_driving() -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    for version in [1141, 1243, 1616] {
        let data = std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap();
        for id in [6, 7, 11] {
            let mut s =
                Session::enter(data.as_ref(), dir.path(), Id::School(id), "solid5", "bazzi")?;
            assert_eq!(s.progress().completion_ms(s.course()), None);
            match id {
                6 => escape(&mut s)?,
                7 => shield(&mut s)?,
                11 => team(&mut s)?,
                _ => unreachable!(),
            }
            assert!(Progress::read(dir.path())
                .unwrap()
                .completion_ms(s.course())
                .is_some());
        }
    }
    Ok(())
}
