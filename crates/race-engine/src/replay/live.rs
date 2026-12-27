use super::{
    error,
    event_wire::EffectPayload,
    events, input,
    scale::{self, Scale, ScaleEffect},
    Answer,
};
use serde::Serialize;
use serde_json::{json, value::RawValue, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PendingEvent {
    event: Box<RawValue>,
    at_ms: f64,
    #[serde(skip)]
    player_id: Option<String>,
    #[serde(skip)]
    effect: PendingEffect,
}

enum PendingEffect {
    Magnet(EffectPayload),
    Map(EffectPayload),
    Scale(Result<ScaleEffect, String>),
}

impl PendingEvent {
    fn from_wire(event: &Value, offset: f64, time: f64) -> Result<Self, String> {
        let effect = &event["effect"];
        let at_ms = events::clock(offset, effect["atMs"].as_f64().unwrap_or(f64::NAN), time)?;
        let effect = match effect["kind"].as_str() {
            Some("magnet") => PendingEffect::Magnet(EffectPayload::from_wire(effect)),
            Some("map-item") => PendingEffect::Map(EffectPayload::from_wire(effect)),
            _ => PendingEffect::Scale(scale::from_wire(effect)),
        };
        Ok(Self {
            event: RawValue::from_string(event.to_string()).expect("serialized replay event"),
            at_ms,
            player_id: event["playerId"].as_str().map(str::to_owned),
            effect,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PresentedEffect {
    player_id: String,
    effect: EffectPayload,
    at_ms: f64,
}

pub(super) struct Live {
    room: String,
    race: String,
    roster: BTreeSet<String>,
    active: BTreeSet<String>,
    offset: f64,
    origin: Option<f64>,
    server_origin: Option<f64>,
    sequences: BTreeMap<String, f64>,
    pending: Vec<PendingEvent>,
    maps: Vec<PresentedEffect>,
    magnets: Vec<PresentedEffect>,
    scales: BTreeMap<String, Scale>,
}
impl Live {
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let v = input(text)?;
        let ids = |key: &str| {
            v[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect()
        };
        Ok(Self {
            room: v["roomId"].as_str().unwrap_or("").to_owned(),
            race: v["raceId"].as_str().unwrap_or("").to_owned(),
            roster: ids("roster"),
            active: ids("active"),
            offset: v["offset"].as_f64().unwrap_or(0.),
            origin: None,
            server_origin: None,
            sequences: BTreeMap::new(),
            pending: Vec::new(),
            maps: Vec::new(),
            magnets: Vec::new(),
            scales: BTreeMap::new(),
        })
    }
    pub(super) fn command(&mut self, op: u32, a: &[f64], text: &str) -> Answer {
        let required = match op {
            1 | 10 | 11 => 2,
            9 => 3,
            13 if self.origin.is_some() => 1,
            15 | 17 => 1,
            _ => 0,
        };
        if a.len() < required || (matches!(op, 1 | 4 | 9..=17) && a.iter().any(|n| !n.is_finite()))
        {
            return Err(error("Invalid live replay clock"));
        }
        match op {
            12 => {
                if self.origin.is_none() {
                    if let Some(start) = a.first() {
                        let server_origin = start - 6000.;
                        let origin = server_origin - self.offset;
                        if !origin.is_finite() {
                            return Err(error("Invalid live replay clock"));
                        }
                        self.server_origin = Some(server_origin);
                        self.origin = Some(origin);
                    }
                }
                Ok(json!({"origin":self.origin,"serverOrigin":self.server_origin}))
            }
            13 => Ok(json!(self
                .origin
                .map(|origin| (a[0] - origin).max(0.))
                .unwrap_or(0.))),
            14 => {
                if let Some(origin) = self.server_origin {
                    let mut out = json!({"startAtMs":6150});
                    if a.first() == Some(&0.) && a.len() > 1 {
                        out["finishDeadlineMs"] = json!(a[1] - origin + 150.);
                    }
                    Ok(out)
                } else {
                    Ok(Value::Null)
                }
            }
            15 => Ok(json!((a[0] - 150.).max(0.))),
            16 => Ok(self
                .server_origin
                .zip(a.first())
                .map(|(origin, at)| json!(at - origin + 150.))
                .unwrap_or(Value::Null)),
            17 => {
                let code = if a[0] != 0. {
                    0
                } else if self.origin.is_none() {
                    1
                } else if a.len() <= 2 {
                    2
                } else {
                    let latest = a[2..].iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    if a[1] - latest > 2000. {
                        3
                    } else {
                        4
                    }
                };
                Ok(json!(code))
            }
            8 => {
                let packet = input(text)?;
                let id = packet["playerId"].as_str().unwrap_or("");
                if packet["roomId"] != self.room
                    || packet["raceId"] != self.race
                    || !self.active.contains(id)
                    || !self.roster.contains(id)
                    || packet["payload"]["kind"] != "kinematic"
                    || !packet["payload"]["presentation"]["animation"].is_object()
                {
                    return Ok(Value::Null);
                }
                Ok(packet["payload"]["tick"].clone())
            }
            9 => {
                let time = events::clock(self.offset, a[0], a[1])? - a[2];
                Ok(json!({"time":time,"nonnegative":time>=0.}))
            }
            10 => Ok(json!(a[0] <= a[1] + 1000.)),
            11 => Ok(json!(a[1] - a[0] <= 2000.)),
            0 => {
                let v = input(text)?;
                let id = v["playerId"].as_str().unwrap_or("");
                if v["roomId"] != self.room
                    || v["raceId"] != self.race
                    || !self.active.contains(id)
                    || !self.roster.contains(id)
                {
                    return Ok(json!(false));
                }
                let sequence = v["sequence"].as_f64().unwrap_or(0.);
                let previous = *self.sequences.get(id).unwrap_or(&0.);
                if sequence <= previous {
                    return Ok(json!(false));
                }
                if sequence != previous + 1. {
                    return Err(error("Spectator effect sequence has a gap"));
                }
                self.sequences.insert(id.to_owned(), sequence);
                self.pending.push(PendingEvent::from_wire(
                    &v,
                    self.offset,
                    a.first().copied().unwrap_or(0.),
                )?);
                Ok(json!(true))
            }
            1 => {
                let time = a[0].max(0.) - 150.;
                let time = time.max(0.);
                let origin = a[1];
                let mut blocked = BTreeSet::new();
                // Dropping the iterator on error retains both blocked rows and the unvisited tail.
                let ready = self.pending.extract_if(.., |row| {
                    let id = row.player_id.as_deref().unwrap_or("");
                    if row.at_ms - origin > time && self.active.contains(id) {
                        blocked.insert(id.to_owned());
                    }
                    !blocked.contains(id)
                });
                for row in ready {
                    let id = row.player_id.as_deref().unwrap_or("");
                    if !self.active.contains(id) {
                        continue;
                    }
                    let at = row.at_ms - origin;
                    match row.effect {
                        PendingEffect::Magnet(effect) => self.magnets.push(PresentedEffect {
                            player_id: id.to_owned(),
                            effect,
                            at_ms: at,
                        }),
                        PendingEffect::Map(effect) => self.maps.push(PresentedEffect {
                            player_id: id.to_owned(),
                            effect,
                            at_ms: at,
                        }),
                        PendingEffect::Scale(effect) => {
                            let effect = effect?;
                            let scale = self
                                .scales
                                .entry(id.to_owned())
                                .or_insert_with(|| Scale::new(1.));
                            scale.update(at);
                            scale.receive(effect, at);
                        }
                    }
                }
                for scale in self.scales.values_mut() {
                    scale.update(time);
                }
                Ok(Value::Null)
            }
            2 => Ok(
                json!({"sequences":self.sequences,"pending":self.pending,"maps":self.maps,"magnets":self.magnets}),
            ),
            3 => {
                let v = input(text)?;
                self.active = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect();
                self.pending.retain(|row| {
                    row.player_id
                        .as_ref()
                        .is_some_and(|id| self.active.contains(id))
                });
                self.maps.retain(|row| self.active.contains(&row.player_id));
                self.scales.retain(|id, _| self.active.contains(id));
                Ok(Value::Null)
            }
            4 => {
                let v = input(text)?;
                if !v.is_object()
                    || v.get("sequences").is_some_and(|s| !s.is_object())
                    || v.get("magnets").is_some_and(|m| !m.is_array())
                {
                    return Err(error("Invalid live replay snapshot"));
                }
                let mut sequences = BTreeMap::new();
                for (id, value) in v["sequences"].as_object().into_iter().flatten() {
                    let sequence = value
                        .as_f64()
                        .filter(|&n| super::safe(n) && n >= 0.)
                        .ok_or_else(|| error("Invalid live replay snapshot"))?;
                    sequences.insert(id.clone(), sequence);
                }
                let mut pending = Vec::new();
                for packet in v["magnets"].as_array().into_iter().flatten() {
                    if !packet.is_object() {
                        return Err(error("Invalid live replay snapshot"));
                    }
                    let &time = a
                        .first()
                        .ok_or_else(|| error("Invalid live replay clock"))?;
                    let mut event = packet.clone();
                    event["roomId"] = json!(self.room);
                    event["raceId"] = json!(self.race);
                    pending.push(PendingEvent::from_wire(&event, self.offset, time)?);
                }
                self.sequences = sequences;
                self.pending.extend(pending);
                Ok(Value::Null)
            }
            5 => Ok(json!(std::mem::take(&mut self.magnets))),
            6 => Ok(json!(std::mem::take(&mut self.maps))),
            7 => Ok(self
                .scales
                .get(text)
                .map(|scale| {
                    let s = scale.visual();
                    json!({"x":s[0],"y":s[1],"z":s[2]})
                })
                .unwrap_or(Value::Null)),
            _ => Err(error("Invalid live replay operation")),
        }
    }
}
// Optimization note (live-replay-events): preserve original per-player blocking/order
// across reliable effects while using the shared resident scale curves. A heap
// scheduler may reduce scans; gains NOT_MEASURED, require out-of-order, wrap,
// snapshot, departure and CPU/full-frame GPU A/B before changing this contract.

#[cfg(test)]
mod tests {
    use super::*;

    fn live() -> Live {
        Live::new(r#"{"roomId":"r","raceId":"s","roster":["a","b"],"active":["a","b"]}"#).unwrap()
    }

    fn send(live: &mut Live, id: &str, sequence: u32, effect: Value) -> Answer {
        let event =
            json!({"roomId":"r","raceId":"s","playerId":id,"sequence":sequence,"effect":effect});
        live.command(0, &[], &event.to_string())
    }

    fn times(rows: &Value) -> Vec<f64> {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| row["atMs"].as_f64().unwrap())
            .collect()
    }

    #[test]
    fn drain_consumes_prefix_and_error_once_and_preserves_blocked_and_tail_order() {
        let mut live = live();
        let magnet = |at| json!({"kind":"magnet","atMs":at,"action":"end","instance":1});
        let map = json!({"kind":"map-item","atMs":100,"action":"end","item":1});
        for (id, seq, effect) in [
            ("a", 1, magnet(800)),
            ("b", 1, map),
            ("b", 2, json!({"kind":"scale","atMs":200,"target":200})),
            ("b", 3, magnet(250)),
            ("a", 2, magnet(300)),
        ] {
            assert_eq!(send(&mut live, id, seq, effect).unwrap(), true);
        }

        assert_eq!(
            live.command(1, &[450., 0.], "").unwrap_err(),
            "Invalid remote motion snapshot"
        );
        let state = live.command(2, &[], "").unwrap();
        assert_eq!(state["sequences"], json!({"a":2.,"b":3.}));
        assert_eq!(times(&state["maps"]), [100.]);
        assert!(times(&state["magnets"]).is_empty());
        assert_eq!(times(&state["pending"]), [800., 250., 300.]);
        assert_eq!(live.command(7, &[], "b").unwrap(), Value::Null);

        live.command(1, &[949., 0.], "").unwrap();
        let retry = live.command(2, &[], "").unwrap();
        assert_eq!(times(&retry["pending"]), [800., 300.]);
        assert_eq!(times(&retry["magnets"]), [250.]);
        live.command(1, &[950., 0.], "").unwrap();
        let done = live.command(2, &[], "").unwrap();
        assert!(times(&done["pending"]).is_empty());
        assert_eq!(times(&done["maps"]), [100.]);
        assert_eq!(times(&done["magnets"]), [250., 800., 300.]);
    }

    #[test]
    fn bad_scale_does_not_advance_existing_growth() {
        let mut live = live();
        send(
            &mut live,
            "a",
            1,
            json!({"kind":"scale","atMs":0,"start":[1,1,1],"target":200}),
        )
        .unwrap();
        live.command(1, &[150., 0.], "").unwrap();
        let before = live.scales["a"].snapshot();
        send(&mut live, "a", 2, json!({"kind":"scale","atMs":1000})).unwrap();
        assert!(live.command(1, &[1150., 0.], "").is_err());
        assert_eq!(live.scales["a"].snapshot(), before);
        live.command(1, &[1150., 0.], "").unwrap();
        assert_eq!(live.scales["a"].visual(), [2.; 3]);
    }

    #[test]
    fn invalid_snapshot_is_atomic_and_bad_wire_clock_still_consumes_sequence() {
        let mut live = live();
        assert!(send(&mut live, "a", 1, json!({})).is_err());
        assert_eq!(send(&mut live, "a", 1, json!({})).unwrap(), false);
        send(&mut live, "a", 2, json!({"kind":"scale-reset","atMs":1})).unwrap();
        let before = live.command(2, &[], "").unwrap();
        let packet = json!({"playerId":"b","effect":{"kind":"magnet","atMs":10}});
        for snapshot in [
            json!(null),
            json!({"sequences":[]}),
            json!({"magnets":{}}),
            json!({"sequences":{"b":7},"magnets":[packet,42]}),
        ] {
            assert!(live.command(4, &[0.], &snapshot.to_string()).is_err());
        }
        let valid = json!({"sequences":{"b":7},"magnets":[packet]}).to_string();
        assert!(live.command(4, &[], &valid).is_err());
        assert!(live.command(2, &[], "").unwrap() == before);
        live.command(4, &[0.], &valid).unwrap();
        let after = live.command(2, &[], "").unwrap();
        assert_eq!(after["sequences"]["b"], 7.);
        assert_eq!(after["pending"][1]["event"]["roomId"], "r");
    }

    #[test]
    fn at13_invalid_snapshot_sequence_preserves_pending_and_next_sequence() {
        let effect = json!({"kind":"scale-reset","atMs":1});
        let packet = json!({"playerId":"b","effect":{"kind":"magnet","atMs":10}});
        for bad in [
            json!("2"),
            Value::Null,
            json!(-1),
            json!(1.5),
            json!(1_u64 << 53),
        ] {
            let mut live = live();
            for sequence in 1..=2 {
                assert_eq!(
                    send(&mut live, "a", sequence, effect.clone()).unwrap(),
                    true
                );
            }
            let before = live.command(2, &[], "").unwrap();
            let snapshot = json!({"sequences":{"a":7,"b":bad},"magnets":[packet]});
            assert_eq!(
                live.command(4, &[0.], &snapshot.to_string()),
                Err(error("Invalid live replay snapshot")),
                "{snapshot}"
            );
            assert_eq!(live.command(2, &[], "").unwrap(), before);
            assert_eq!(send(&mut live, "a", 3, effect.clone()).unwrap(), true);
        }
    }

    #[test]
    fn at13_snapshot_accepts_safe_boundaries_and_missing_fields() {
        let mut live = live();
        let snapshot = json!({"sequences":{"a":0,"b":(1_u64 << 53) - 1}});
        live.command(4, &[], &snapshot.to_string()).unwrap();
        assert_eq!(live.sequences["a"], 0.);
        assert_eq!(live.sequences["b"], 9_007_199_254_740_991.);
        live.command(4, &[], "{}").unwrap();
        assert!(live.sequences.is_empty());
    }

    #[test]
    fn clock_guards_preserve_empty_queries_and_only_latch_finite_origins() {
        let mut live = live();
        for (op, len) in [(1, 2), (9, 3), (10, 2), (11, 2), (15, 1), (17, 1)] {
            for n in 0..len {
                assert!(live.command(op, &[0.; 3][..n], "").is_err());
            }
        }
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(live.command(12, &[bad], "").is_err());
            assert!(live.command(1, &[10., bad], "").is_err());
            assert!(live.command(9, &[0., 0., bad], "").is_err());
        }
        assert_eq!(
            live.command(12, &[], "").unwrap(),
            json!({"origin":null,"serverOrigin":null})
        );
        assert_eq!(live.command(13, &[], "").unwrap(), 0.);
        assert_eq!(live.command(14, &[], "").unwrap(), Value::Null);
        live.command(4, &[], "{}").unwrap();
        assert_eq!(live.command(12, &[6300.], "").unwrap()["origin"], 300.);
        assert!(live.command(13, &[], "").is_err());
        assert_eq!(
            live.command(14, &[], "").unwrap(),
            json!({"startAtMs":6150})
        );
        assert_eq!(live.command(16, &[], "").unwrap(), Value::Null);
        assert_eq!(live.command(17, &[0.], "").unwrap(), 2);

        let mut overflow = Live::new(&json!({"offset":-f64::MAX}).to_string()).unwrap();
        assert!(overflow.command(12, &[f64::MAX], "").is_err());
        assert_eq!((overflow.origin, overflow.server_origin), (None, None));
    }
}
