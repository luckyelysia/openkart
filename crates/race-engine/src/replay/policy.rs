use super::event_wire::{EffectPayload, StampedEffect, WireIdentity};
use super::{error, input, Answer};
use serde::Serialize;
use serde_json::{json, Value};
#[derive(Clone, Copy)]
struct DriverBinding {
    session: u32,
    race: u32,
}

struct TeamPacket {
    team: WireIdentity,
    sequence: Option<f64>,
    target: Option<f64>,
}

impl TeamPacket {
    fn from_wire(wire: &Value) -> Self {
        Self {
            team: WireIdentity::read(&wire["team"]),
            sequence: wire["sequence"].as_f64(),
            target: wire["target"].as_f64(),
        }
    }
}

#[derive(Serialize)]
struct TeamReceipt {
    accepted: bool,
    native: bool,
}

struct EffectFlush {
    in_race: bool,
    reliable: bool,
}

impl EffectFlush {
    fn from_wire(wire: &Value) -> Self {
        Self {
            in_race: wire["phase"] == "countdown" || wire["phase"] == "racing",
            reliable: wire["reliable"] == true,
        }
    }
}

#[derive(Serialize)]
struct SequencedEffect {
    effect: StampedEffect,
    sequence: f64,
}

#[derive(Serialize)]
struct SequencedPacket<'a> {
    packet: &'a Value,
    sequence: f64,
}

struct FinishInput {
    natural: bool,
    giant: bool,
}

impl FinishInput {
    fn from_wire(wire: &Value) -> Self {
        Self {
            natural: wire["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|action| action["kind"] == "natural-finish"),
            giant: wire["giant"] == true,
        }
    }
}

#[derive(Serialize)]
struct FinishFence {
    fence: u8,
}

#[derive(Serialize)]
struct TeamCharge {
    amount: f64,
    sequence: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PolicySnapshot<'a> {
    team_enabled: bool,
    team_sequence: f64,
    team_sent_sequence: f64,
    team_charge: f64,
    team_sent_at: Option<f64>,
    effect_sequence: f64,
    giant_sequence: f64,
    finish_reported: bool,
    giant_cleared: bool,
    pending_effects: &'a [PendingEffect],
}

#[derive(Serialize)]
#[serde(transparent)]
struct PendingEffect {
    wire: EffectPayload,
    #[serde(skip)]
    at: Option<f64>,
}

impl PendingEffect {
    fn read(value: &Value) -> Self {
        Self {
            wire: EffectPayload::from_wire(value),
            at: value["atMs"].as_f64(),
        }
    }
}

pub(super) struct Policy {
    team_enabled: bool,
    team: WireIdentity,
    team_sequence: f64,
    team_sent_sequence: f64,
    team_charge: f64,
    team_sent_at: f64,
    effect_sequence: f64,
    giant_sequence: f64,
    finish_reported: bool,
    giant_cleared: bool,
    pending: Vec<PendingEffect>,
    driver: Option<DriverBinding>,
    clock: Option<u32>,
}
impl Policy {
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let v = input(text)?;
        Ok(Self {
            team_enabled: v["mode"] == "team"
                && v["gameType"] != 4
                && v["infinite"] != true
                && v["drivingMode"] != "grip",
            team: WireIdentity::read(&v["team"]),
            team_sequence: 0.,
            team_sent_sequence: 0.,
            team_charge: 0.,
            team_sent_at: f64::NEG_INFINITY,
            effect_sequence: 0.,
            giant_sequence: 0.,
            finish_reported: false,
            giant_cleared: false,
            pending: Vec::new(),
            driver: None,
            clock: None,
        })
    }
    fn state(&self) -> PolicySnapshot<'_> {
        PolicySnapshot {
            team_enabled: self.team_enabled,
            team_sequence: self.team_sequence,
            team_sent_sequence: self.team_sent_sequence,
            team_charge: self.team_charge,
            team_sent_at: self.team_sent_at.is_finite().then_some(self.team_sent_at),
            effect_sequence: self.effect_sequence,
            giant_sequence: self.giant_sequence,
            finish_reported: self.finish_reported,
            giant_cleared: self.giant_cleared,
            pending_effects: &self.pending,
        }
    }

    fn flush_effects(
        &mut self,
        access: &impl super::io::Access,
        request: EffectFlush,
    ) -> Result<Vec<SequencedEffect>, String> {
        let pending = std::mem::take(&mut self.pending);
        if !request.in_race {
            return Ok(Vec::new());
        }
        if !pending.is_empty() && (!request.reliable || self.clock.is_none()) {
            return Err(error("Missing reliable race effect channel"));
        }
        let mut out = Vec::new();
        for effect in pending {
            let at = effect.at.ok_or_else(|| error("Invalid motion clock"))?;
            let tick = access.motion_tick(self.clock.unwrap(), at)?;
            self.effect_sequence += 1.;
            out.push(SequencedEffect {
                effect: effect.wire.stamped(tick),
                sequence: self.effect_sequence,
            });
        }
        Ok(out)
    }

    fn receive_team(
        &mut self,
        access: &mut impl super::io::Access,
        packet: TeamPacket,
        allowed: bool,
    ) -> Result<TeamReceipt, String> {
        if self.team != packet.team
            || !allowed
            || packet.sequence.is_some_and(|s| s <= self.team_sequence)
        {
            return Ok(TeamReceipt {
                accepted: false,
                native: false,
            });
        }
        let sequence = packet
            .sequence
            .filter(|&s| super::safe(s))
            .ok_or_else(|| error("Invalid team sequence"))?;
        let target = packet
            .target
            .filter(|t| (0. ..=1.).contains(t))
            .ok_or_else(|| error("Invalid team target"))?;
        if let Some(binding) = self.driver {
            access.enqueue_team_target(binding.session, binding.race, target)?;
        }
        self.team_sequence = sequence;
        Ok(TeamReceipt {
            accepted: true,
            native: self.driver.is_some(),
        })
    }

    fn merged_team_charge(&self, charge: f64) -> Option<f64> {
        let amount = crate::actor_math::f(self.team_charge + charge);
        (charge >= 0. && (charge as f32).is_finite() && amount.is_finite()).then_some(amount)
    }

    fn claim_finish(&mut self, input: FinishInput) -> Option<FinishFence> {
        if !input.natural || self.finish_reported {
            return None;
        }
        self.finish_reported = true;
        let fence =
            (if self.effect_sequence > 0. { 1 } else { 0 }) + (if input.giant { 2 } else { 0 });
        Some(FinishFence { fence })
    }

    pub(super) fn command(
        &mut self,
        access: &mut impl super::io::Access,
        op: u32,
        a: &[f64],
        text: &str,
    ) -> Answer {
        match op {
            0 => {
                if a.len() != 2 {
                    return Err(error("Invalid network Driver binding"));
                }
                let session = a[0] as u32;
                let race = a[1] as u32;
                access.validate_driver(session, race)?;
                self.driver = Some(DriverBinding { session, race });
                Ok(Value::Null)
            }
            1 => {
                let id = a
                    .first()
                    .copied()
                    .ok_or_else(|| error("Missing network effect clock"))?
                    as u32;
                if !access.is_motion_clock(id) {
                    return Err(error("Foreign network effect clock"));
                }
                self.clock = Some(id);
                Ok(Value::Null)
            }
            2 => {
                self.pending.push(PendingEffect::read(&input(text)?));
                Ok(Value::Null)
            }
            3 => Ok(json!(
                self.flush_effects(access, EffectFlush::from_wire(&input(text)?))?
            )),
            4 => {
                let packets = input(text)?;
                let packets = packets
                    .as_array()
                    .ok_or_else(|| error("Invalid giant packet queue"))?;
                let mut out = Vec::new();
                for packet in packets {
                    self.giant_sequence += 1.;
                    out.push(SequencedPacket {
                        packet,
                        sequence: self.giant_sequence,
                    });
                }
                Ok(json!(out))
            }
            5 => Ok(json!(self.receive_team(
                access,
                TeamPacket::from_wire(&input(text)?),
                a.first() == Some(&1.)
            )?)),
            6 => Ok(json!(
                self.claim_finish(FinishInput::from_wire(&input(text)?))
            )),
            7 => {
                let v = input(text)?;
                let clear =
                    !self.giant_cleared && (a.first() == Some(&5.) || v["phase"] == "finished");
                if clear {
                    self.giant_cleared = true;
                }
                Ok(json!(clear))
            }
            8 => {
                self.finish_reported = true;
                Ok(Value::Null)
            }
            9 => {
                if !self.team_enabled {
                    return Ok(Value::Null);
                }
                let &[time, phase, ..] = a else {
                    return Err(error("Missing team charge clock or phase"));
                };
                if !time.is_finite()
                    || time < 0.
                    || !super::safe(phase)
                    || !(0. ..=5.).contains(&phase)
                {
                    return Err(error("Invalid team charge clock or phase"));
                }
                let amount = if let Some(binding) = self.driver {
                    access.consume_team_charge_if(binding.session, binding.race, |charge| {
                        self.merged_team_charge(charge)
                    })?
                } else {
                    self.merged_team_charge(a.get(2).copied().unwrap_or(0.))
                }
                .ok_or_else(|| error("Invalid team charge"))?;
                if phase != 2. || amount <= 0. || time - self.team_sent_at < 100. {
                    self.team_charge = amount;
                    return Ok(Value::Null);
                }
                self.team_charge = 0.;
                self.team_sent_at = time;
                self.team_sent_sequence += 1.;
                Ok(json!(TeamCharge {
                    amount,
                    sequence: self.team_sent_sequence
                }))
            }
            10 => Ok(json!(self.state())),
            11 => {
                self.team_charge = 0.;
                self.pending.clear();
                Ok(Value::Null)
            }
            _ => Err(error("Invalid race network policy operation")),
        }
    }
}
// Optimization note (race-network-io-plan): f32 coalescing, monotonic reliable sequence
// counters and finish fences remain resident; transport promises stay at host
// I/O. A typed shared outbound ring may remove snapshots. Gains NOT_MEASURED;
// require reordered receipts, 100ms edges, authority/finish/error and CPU A/B.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::{cadence::CadencePositions, io::Access, local::MotionSource, ItemPoseRow};

    #[derive(Default)]
    struct Driver {
        reject: bool,
        targets: Vec<f64>,
        reads: usize,
        charge: f64,
    }

    impl Access for Driver {
        fn validate_driver(&mut self, _: u32, _: u32) -> Result<(), String> {
            Ok(())
        }
        fn enqueue_team_target(&mut self, _: u32, _: u32, target: f64) -> Result<(), String> {
            self.targets.push(target);
            if self.reject {
                return Err(error("Queue unavailable"));
            }
            Ok(())
        }
        fn consume_team_charge_if(
            &mut self,
            _: u32,
            _: u32,
            validate: impl FnOnce(f64) -> Option<f64>,
        ) -> Result<Option<f64>, String> {
            self.reads += 1;
            let amount = validate(self.charge);
            if amount.is_some() {
                self.charge = 0.;
            }
            Ok(amount)
        }
        fn is_motion_clock(&self, _: u32) -> bool {
            unreachable!()
        }
        fn recipient_mask(
            &mut self,
            _: u32,
            _: &[f64; 3],
            _: &CadencePositions<'_>,
            _: impl FnOnce() -> String,
        ) -> Result<u32, String> {
            unreachable!()
        }
        fn sender_observation(&mut self, _: u32, _: u32) -> Result<(f64, [f64; 3]), String> {
            unreachable!()
        }
        fn motion_tick(&self, _: u32, _: f64) -> Result<u32, String> {
            unreachable!()
        }
        fn source(&mut self, _: u32, _: u32, _: u32, _: bool) -> Result<MotionSource, String> {
            unreachable!()
        }
        fn fleet_item_poses(&self, _: u32) -> Vec<ItemPoseRow> {
            unreachable!()
        }
    }

    fn team() -> Policy {
        Policy::new(r#"{"mode":"team","team":1}"#).unwrap()
    }

    #[test]
    fn team_sequence_advances_only_after_successful_enqueue() -> Result<(), String> {
        let mut policy = team();
        let mut driver = Driver::default();
        policy.command(&mut driver, 0, &[1., 1.], "")?;
        let ignored = json!({"accepted":false,"native":false});
        for (allowed, wire) in [(1., r#"{"team":2}"#), (0., r#"{"team":1}"#)] {
            assert_eq!(policy.command(&mut driver, 5, &[allowed], wire)?, ignored);
        }
        for wire in [
            r#"{"team":1,"target":0}"#,
            r#"{"team":1,"sequence":1.5,"target":0}"#,
            r#"{"team":1,"sequence":9007199254740992,"target":0}"#,
            r#"{"team":1,"sequence":2}"#,
            r#"{"team":1,"sequence":2,"target":-0.1}"#,
            r#"{"team":1,"sequence":2,"target":1.1}"#,
        ] {
            assert!(policy.command(&mut driver, 5, &[1.], wire).is_err());
        }
        assert!(driver.targets.is_empty());
        let packet = r#"{"team":1,"sequence":2,"target":1}"#;
        driver.reject = true;
        assert!(policy.command(&mut driver, 5, &[1.], packet).is_err());
        let state = policy.command(&mut driver, 10, &[], "")?;
        assert_eq!(state["teamSequence"], 0.);
        driver.reject = false;
        let receipt = policy.command(&mut driver, 5, &[1.], packet)?;
        assert_eq!(receipt, json!({"accepted":true,"native":true}));
        for wire in [packet, r#"{"team":1,"sequence":1}"#] {
            assert_eq!(policy.command(&mut driver, 5, &[1.], wire)?, ignored);
        }
        assert_eq!(driver.targets, [1., 1.]);
        let state = policy.command(&mut driver, 10, &[], "")?;
        assert_eq!(state["teamSequence"], 2.);
        Ok(())
    }

    #[test]
    fn invalid_clock_or_phase_preserves_driver_charge_and_send_window() -> Result<(), String> {
        let mut policy = team();
        let mut driver = Driver::default();
        policy.command(&mut driver, 0, &[1., 1.], "")?;
        driver.charge = 3.;
        assert!(policy.command(&mut driver, 9, &[], "").is_err());
        assert!(policy.command(&mut driver, 9, &[0.], "").is_err());
        for time in [-1., f64::NAN, f64::INFINITY] {
            assert!(policy.command(&mut driver, 9, &[time, 2.], "").is_err());
        }
        for phase in [-1., 1.5, 6., f64::NAN, f64::INFINITY] {
            assert!(policy.command(&mut driver, 9, &[0., phase], "").is_err());
        }
        assert_eq!(driver.reads, 0);
        let first = policy.command(&mut driver, 9, &[0., 2.], "")?;
        assert_eq!(first, json!({"amount":3.,"sequence":1.}));
        driver.charge = 1.;
        assert!(policy.command(&mut driver, 9, &[99., 2.], "")?.is_null());
        assert_eq!(driver.charge.to_bits(), 0);
        assert_eq!(policy.team_charge, 1.);
        driver.charge = 2.;
        let second = policy.command(&mut driver, 9, &[100., 2.], "")?;
        assert_eq!(second, json!({"amount":3.,"sequence":2.}));
        assert!(policy.command(&mut driver, 9, &[200., 2.], "")?.is_null());
        assert_eq!(driver.reads, 4);
        let state = policy.command(&mut driver, 10, &[], "")?;
        assert_eq!(state["teamSentAt"], 100.);
        assert_eq!(state["teamSentSequence"], 2.);
        assert_eq!(state["teamCharge"], 0.);
        Ok(())
    }

    #[test]
    fn invalid_bound_team_charge_preserves_pending_bits_and_window() -> Result<(), String> {
        let mut policy = team();
        let mut driver = Driver::default();
        policy.command(&mut driver, 0, &[1., 1.], "")?;
        driver.charge = 1.;
        policy.command(&mut driver, 9, &[10., 2.], "")?;
        let nan = f64::from_bits(0x7ff8_0000_0000_0012);
        for charge in [-1., nan, f64::INFINITY, f64::MAX] {
            driver.charge = charge;
            let err = policy.command(&mut driver, 9, &[110., 2.], "").unwrap_err();
            assert_eq!(err, "Invalid team charge");
            assert_eq!(driver.charge.to_bits(), charge.to_bits());
            assert_eq!(policy.team_charge, 0.);
            assert_eq!(policy.team_sent_at, 10.);
            assert_eq!(policy.team_sent_sequence, 1.);
        }
        Ok(())
    }

    #[test]
    fn bound_team_charge_overflow_retries_after_policy_clear() -> Result<(), String> {
        let mut policy = team();
        let mut driver = Driver::default();
        policy.command(&mut driver, 0, &[1., 1.], "")?;
        let max = f64::from(f32::MAX);
        driver.charge = max;
        assert!(policy.command(&mut driver, 9, &[0., 1.], "")?.is_null());
        assert_eq!(driver.charge.to_bits(), 0);
        assert_eq!(policy.team_charge, max);
        driver.charge = max;
        for _ in 0..2 {
            let err = policy.command(&mut driver, 9, &[1., 2.], "").unwrap_err();
            assert_eq!(err, "Invalid team charge");
            assert_eq!(driver.charge.to_bits(), max.to_bits());
            assert_eq!(policy.team_charge, max);
            assert_eq!(policy.team_sent_at, f64::NEG_INFINITY);
            assert_eq!(policy.team_sent_sequence, 0.);
        }
        policy.command(&mut driver, 11, &[], "")?;
        let sent = policy.command(&mut driver, 9, &[1., 2.], "")?;
        assert_eq!(sent, json!({"amount":max,"sequence":1.}));
        assert_eq!(driver.charge.to_bits(), 0);
        assert!(policy.command(&mut driver, 9, &[101., 2.], "")?.is_null());
        Ok(())
    }

    #[test]
    fn external_charge_rounds_after_addition_and_rejects_overflow() -> Result<(), String> {
        let mut policy = team();
        let mut driver = Driver::default();
        let max = f64::from(f32::MAX);
        assert!(policy
            .command(&mut driver, 9, &[0., 1., max], "")?
            .is_null());
        for charge in [-1., f64::NAN, f64::INFINITY, f64::MAX, max] {
            let args = [1., 2., charge];
            assert!(policy.command(&mut driver, 9, &args, "").is_err());
        }
        let state = policy.command(&mut driver, 10, &[], "")?;
        assert_eq!(state["teamCharge"], max);
        assert_eq!(state["teamSentSequence"], 0.);
        assert_eq!(state["teamSentAt"], Value::Null);
        let sent = policy.command(&mut driver, 9, &[1., 2.], "")?;
        assert_eq!(sent["amount"], max);
        policy.command(&mut driver, 9, &[100., 2., 1.], "")?;
        let epsilon = f64::from(f32::EPSILON);
        let above_half = epsilon / 2. + f64::EPSILON;
        let sent = policy.command(&mut driver, 9, &[101., 2., above_half], "")?;
        assert_eq!(sent["amount"], 1. + epsilon);
        Ok(())
    }
}
