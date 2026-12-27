//! Local gate encounters. The objective is independent of immunity.
use crate::assets::table_attr as attr;
use openkart_rules::race_items::{Cast, Cloud, Definition, Item};
use serde_json::Value;

pub(super) fn matches(step: u8, row: &Value) -> bool {
    let get = |field| attr(row, field);
    get("id") == Some("5")
        && get("lap").unwrap_or("1") == "1"
        && get("wrongWayOff") == Some("TRUE")
        && get("itemslot1").is_none()
        && get("itemslot2").is_none()
        && get("cubeItem").is_none()
        && get("nonLimitItem").is_none()
        && get("speed").is_none()
        && matches!(
            (
                step,
                get("track"),
                get("time"),
                get("itemSlotCnt"),
                get("itemslot0")
            ),
            (14, Some("village_L03_02"), Some("12000"), None, None)
                | (
                    25,
                    Some("village_C114"),
                    Some("39500"),
                    Some("1"),
                    Some("booster")
                )
        )
}

pub(super) fn classic(row: &Value) -> bool {
    attr(row, "id") == Some("10")
        && attr(row, "type") == Some("1")
        && attr(row, "track") == Some("village_L03_02")
        && attr(row, "time") == Some("15000")
        && attr(row, "wrongWayOff") == Some("true")
        && [
            "step",
            "speed",
            "lap",
            "itemSlotCnt",
            "itemslot0",
            "itemslot1",
            "itemslot2",
            "cubeItem",
            "oneTime",
            "nonLimitItem",
            "targetName",
            "goalArrow",
            "targetArrow",
            "startTutoScene",
        ]
        .iter()
        .all(|k| attr(row, k).is_none())
}

pub(super) fn tag(surface: &str) -> Option<&'static str> {
    match surface {
        "event:devil" => Some("devil"),
        "event:devil0" => Some("devil0"),
        "event:devil1" => Some("devil1"),
        "event:devil2" => Some("devil2"),
        _ => None,
    }
}

const SINGLE: &[(u32, &str)] = &[(2, "devil")];
const SERIES: &[(u32, &str)] = &[(6, "devil0"), (10, "devil1"), (16, "devil2")];

// Gate order and completion are independent of the pack's effect clock.
#[derive(Clone)]
struct Encounters {
    gates: &'static [(u32, &'static str)],
    next: usize,
}

impl Encounters {
    fn accept(&mut self, gate: &crate::GateEvent) -> bool {
        // The single-seat grid binds the local participant to slot zero.
        if gate.slot != 0 || self.gates.get(self.next).map(|g| g.0) != Some(gate.pass.gate) {
            return false;
        }
        self.next += 1;
        true
    }
}

#[derive(Clone)]
pub(super) struct Script {
    route: Route,
    delay: u32,
    classic: bool,
}

#[derive(Clone)]
enum Route {
    Ordered(Encounters),
    L1 { reversals: [bool; 2], cloud: bool },
}

impl Script {
    pub(super) fn load<'a>(
        step: u8,
        surfaces: impl Iterator<Item = &'a str>,
        definition: &Definition,
    ) -> Result<Self, &'static str> {
        let (length, gates) = match step {
            10 | 14 => (13, SINGLE),
            25 => (34, SERIES),
            _ => return Err("Unknown devil lesson"),
        };
        let mut count = 0;
        let mut events = gates.iter();
        for (index, surface) in surfaces.enumerate() {
            count += 1;
            if surface.is_empty() || (step == 25 && index == 25 && surface == "cloud70") {
                continue;
            }
            if events.next() != Some(&(index as u32, tag(surface).ok_or("Unknown devil surface")?))
            {
                return Err("Unexpected devil gate");
            }
        }
        if count != length || events.next().is_some() {
            return Err("Incomplete devil route");
        }
        let delay = definition.life("pre");
        let affect = if step == 10 { 5000 } else { 3000 };
        if (delay, definition.affect_ms) != (1000, affect) {
            return Err("Unexpected devil timing");
        }
        Ok(Self {
            route: Route::Ordered(Encounters { gates, next: 0 }),
            delay,
            classic: step == 10,
        })
    }

    pub(super) fn l1<'a>(
        surfaces: impl Iterator<Item = &'a str>,
        definition: &Definition,
    ) -> Result<Self, &'static str> {
        let mut expected = [""; 34];
        expected[6] = "devil0";
        expected[16] = "devil1";
        expected[25] = "cloud70";
        if surfaces.ne(expected) || (definition.life("pre"), definition.affect_ms) != (1000, 5000) {
            return Err("Unexpected L1 route or reversal clock");
        }
        Ok(Self {
            route: Route::L1 {
                reversals: [false; 2],
                cloud: false,
            },
            delay: definition.life("pre"),
            classic: true,
        })
    }

    pub(super) fn timed(&self) -> bool {
        matches!(self.route, Route::L1 { .. })
    }

    pub(super) fn cloud_pending(&self) -> bool {
        matches!(self.route, Route::L1 { cloud: false, .. })
    }

    pub(super) fn cloud(
        &mut self,
        gate: &crate::GateEvent,
        start: u32,
        frame: [f64; 9],
        definition: &Definition,
    ) -> Result<Option<Cast>, &'static str> {
        let Route::L1 { cloud: seen, .. } = &mut self.route else {
            return Ok(None);
        };
        if gate.slot != 0 || gate.pass.gate != 25 || *seen {
            return Ok(None);
        }
        let (cloud, from) = Cloud::challenge(frame, 70.)?;
        let (impact, end) =
            super::items::attack_deadlines(start, definition.use_ms, definition.affect_ms)?;
        *seen = true;
        Ok(Some(Cast {
            id: gate.id | (1 << 31),
            item: Item::Cloud,
            owner: 0,
            target: 0,
            from,
            start,
            impact,
            end,
            phase: "hit",
            launched: false,
            hit: false,
            warned: false,
            contacts: 0,
            siren_guarded: 0,
            flight: None,
            impact_anchor: None,
            headband_pending: false,
            owner_trigger_at: None,
            mine_up: None,
            mine_launch: None,
            banana_pose: None,
            cloud: Some(Box::new(cloud)),
        }))
    }

    pub(super) fn classic_clock(&self) -> bool {
        self.classic
    }

    pub(super) fn encountered(&self) -> bool {
        match &self.route {
            Route::Ordered(e) => e.next != 0,
            Route::L1 { reversals, .. } => reversals.contains(&true),
        }
    }

    pub(super) fn enter(
        &mut self,
        gate: &crate::GateEvent,
        driver: &crate::RolloutFrame,
    ) -> Option<Cast> {
        match &mut self.route {
            Route::L1 {
                reversals: seen, ..
            } => {
                // These flags are independent. Neither one gates the finish.
                let index = match (gate.slot, gate.pass.gate) {
                    (0, 6) => 0,
                    (0, 16) => 1,
                    _ => return None,
                };
                if std::mem::replace(&mut seen[index], true) {
                    return None;
                }
            }
            Route::Ordered(e) => {
                if !e.accept(gate) {
                    return None;
                }
            }
        }
        let start = driver.time_ms as u32;
        // The recipient's pre-effect starts immediately, in parallel with Use.
        // The ordinary item resolver owns resistance, reversal and expiry.
        Some(cast(gate, 0, driver.position, start, "pre", self.delay))
    }
}

pub(super) fn cast(
    gate: &crate::GateEvent,
    owner: usize,
    from: [f64; 3],
    start: u32,
    phase: &'static str,
    duration: u32,
) -> Cast {
    Cast {
        id: gate.id | (1 << 31),
        item: Item::Devil,
        owner,
        target: owner,
        from,
        start,
        impact: start,
        end: start + duration,
        phase,
        launched: true,
        hit: true,
        warned: false,
        contacts: 0,
        siren_guarded: 0,
        flight: None,
        impact_anchor: None,
        headband_pending: false,
        owner_trigger_at: None,
        mine_up: None,
        mine_launch: None,
        banana_pose: None,
        cloud: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::{document, rows, Client};
    use crate::lessons::{list, Id, Kind, PathBuf, Region};
    use openkart_simulation::race_driver::GatePass;

    fn gate(slot: u8, index: u32) -> crate::GateEvent {
        crate::GateEvent {
            id: index.into(),
            step: 0,
            slot,
            rank: None,
            pass: GatePass {
                gate: index,
                lap: 0,
                fraction: 0.,
                t0: 0.,
                t1: 0.,
                finish: false,
            },
        }
    }

    fn definition() -> Definition {
        Definition {
            affect_ms: 3000,
            duration: [("pre", 1000)].into(),
            ..Default::default()
        }
    }

    #[test]
    fn only_the_next_local_event_is_accepted() {
        let mut route = [""; 34];
        route[6] = "event:devil0";
        route[10] = "event:devil1";
        route[16] = "event:devil2";
        route[25] = "cloud70";
        let mut script = Script::load(25, route.into_iter(), &definition()).unwrap();
        let driver = crate::RolloutFrame {
            time_ms: 100.,
            ..Default::default()
        };
        for (slot, index, accepted) in [
            (1, 6, false),
            (0, 10, false),
            (0, 16, false),
            (0, 6, true),
            (0, 6, false),
            (0, 16, false),
            (0, 10, true),
            (0, 10, false),
            (0, 16, true),
            (0, 16, false),
        ] {
            let cast = script.enter(&gate(slot, index), &driver);
            assert_eq!(cast.is_some(), accepted);
            if let Some(cast) = cast {
                assert!(script.encountered());
                assert_eq!((cast.start, cast.end, cast.phase), (100, 1100, "pre"));
            }
        }
        for bad in [
            "event:devil00",
            "event:devil",
            "event:devil3",
            "event:devil1",
            "devil0",
            "",
        ] {
            route[6] = bad;
            assert!(Script::load(25, route.into_iter(), &definition()).is_err());
        }
    }

    #[test]
    fn l1_gates_are_independent_local_and_single_use() {
        let mut route = [""; 34];
        route[6] = "devil0";
        route[16] = "devil1";
        route[25] = "cloud70";
        let d = Definition {
            affect_ms: 5000,
            ..definition()
        };
        let mut script = Script::l1(route.into_iter(), &d).unwrap();
        let driver = crate::RolloutFrame::default();
        for i in [16, 6] {
            assert!(script.enter(&gate(1, i), &driver).is_none());
            assert!(script.enter(&gate(0, i), &driver).is_some());
            assert!(script.enter(&gate(0, i), &driver).is_none());
        }
        let frame = [10., 3., 4., 0., 1., -2., 0., 0., 0.];
        assert!(script.cloud(&gate(1, 25), 0, frame, &d).unwrap().is_none());
        let cast = script.cloud(&gate(0, 25), 0, frame, &d).unwrap().unwrap();
        assert_eq!(cast.from, [10., 3., -66.]);
        assert!(script.cloud(&gate(0, 25), 1, frame, &d).unwrap().is_none());
        route[10] = "devil2";
        assert!(Script::l1(route.into_iter(), &d).is_err());
    }

    #[test]
    fn single_gate_has_no_suffix_and_never_rearms() {
        let mut route = [""; 13];
        route[2] = "event:devil";
        let mut script = Script::load(14, route.into_iter(), &definition()).unwrap();
        let driver = crate::RolloutFrame::default();
        for (slot, index, accepted) in [(1, 2, false), (0, 1, false), (0, 2, true), (0, 2, false)] {
            assert_eq!(
                script.enter(&gate(slot, index), &driver).is_some(),
                accepted
            );
        }
        assert!(script.encountered());
        let longer = Definition {
            affect_ms: 5000,
            ..definition()
        };
        assert!(Script::load(14, route.into_iter(), &longer).is_err());
        assert!(Script::load(10, route.into_iter(), &definition()).is_err());
        assert!(Script::load(10, route.into_iter(), &longer).is_ok());
    }

    #[test]
    #[ignore = "requires three classic CN school packs"]
    fn classic_devil_route_and_definition() -> Result<(), String> {
        for version in [1141, 1243, 1616] {
            let data =
                PathBuf::from(std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).unwrap());
            let course = list(&data)?
                .into_iter()
                .find(|c| c.key == Id::School(10))
                .unwrap();
            assert_eq!(course.kind, Kind::Devil);
            assert_eq!(course.track, "village_L03_02");
            assert_eq!(course.limit_ms, Some(15000));
            let mut client = Client::open_with_region(&data, Region::Cn)?;
            let graph = openkart_resources::parse_track(&client.read_track(&course.track)?.bytes)?;
            let route = openkart_resources::track_summary::run(
                &graph,
                "runtimeSummary",
                None,
                false,
                true,
            )?;
            let sections = route["route"]["sections"].as_array().unwrap();
            assert_eq!(sections.len(), 13);
            let markers: Vec<_> = sections
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    let surface = s["surface"].as_str()?;
                    (!surface.is_empty()).then_some((i as u32, tag(surface).unwrap_or("unknown")))
                })
                .collect();
            assert_eq!(markers, SINGLE);
            let mut encounters = Encounters {
                gates: SINGLE,
                next: 0,
            };
            assert!(!encounters.accept(&gate(1, 2)));
            assert!(!encounters.accept(&gate(0, 1)));
            assert_eq!(encounters.next, 0);
            assert!(encounters.accept(&gate(0, 2)));
            assert!(!encounters.accept(&gate(0, 2)));
            assert_eq!(encounters.next, 1);
            let doc = document(&mut client, "item/devil/item.bml")?;
            for (name, life) in [("Preaffect", "1000"), ("Affect", "5000")] {
                let values: Vec<_> = rows(&doc, "state")
                    .filter(|r| attr(r, "name") == Some(name))
                    .map(|r| attr(r, "life"))
                    .collect();
                assert_eq!(values, [Some(life); 3], "P{version} {name}");
            }
            let rules = document(&mut client, "etc/riderSchool/riderSchool@cn.bml")?;
            let row = rows(&rules, "item")
                .find(|r| attr(r, "id") == Some("10"))
                .unwrap();
            assert!(classic(row));
            assert!(!matches(14, row));
            for key in [
                "time",
                "track",
                "itemSlotCnt",
                "itemslot0",
                "cubeItem",
                "step",
                "startTutoScene",
            ] {
                let mut altered = row.clone();
                altered["attributes"]
                    .as_array_mut()
                    .unwrap()
                    .insert(0, serde_json::json!({"name":key,"value":"unexpected"}));
                assert!(!classic(&altered));
            }
        }
        Ok(())
    }
}
