use super::{error, input, number, Answer};
pub(super) use openkart_replay::scale::{Scale, ScaleEffect};
use serde_json::{json, Value};

pub(super) fn from_wire(event: &Value) -> Result<ScaleEffect, String> {
    match event["kind"].as_str() {
        Some("scale-reset") => Ok(ScaleEffect::Reset),
        Some("flatten") => {
            let mode = number(event, "mode")?;
            if mode.fract() != 0. || !(0. ..=3.).contains(&mode) {
                return Err(error("Invalid remote flatten mode"));
            }
            Ok(ScaleEffect::Flatten(mode as u32))
        }
        _ => {
            let start = super::remote::array(&event["start"])?;
            let percent = number(event, "target")?;
            if !(percent as f32).is_finite() || start.iter().any(|&v| !(v as f32).is_finite()) {
                return Err(error("Invalid remote scale growth"));
            }
            // The 500–600 ms segment uses both peak multipliers (9,7,5)
            // and (5,7,9). Its midpoint exercises both rounded products on
            // every axis, including overflow before adding the start value.
            let target = (percent as f32 / 100.) as f64;
            let peak = openkart_simulation::event_scale(start, [target; 3], 550.);
            if !peak.into_iter().all(f64::is_finite) {
                return Err(error("Invalid remote scale growth"));
            }
            Ok(ScaleEffect::Grow { start, percent })
        }
    }
}

fn vector([x, y, z]: [f64; 3]) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

pub(super) fn command(scale: &mut Scale, op: u32, a: &[f64], text: &str) -> Answer {
    let time = a.first().copied().unwrap_or(0.);
    match op {
        0 => scale.receive(from_wire(&input(text)?)?, time),
        1 => scale.flatten_mode(a.get(1).copied().unwrap_or(0.) as u32, time),
        2 => scale.update(time),
        3 => return Ok(vector(scale.visual())),
        4 => {
            let state = scale.snapshot();
            return Ok(json!({
                "bodyScale": state.body,
                "main": vector(state.main),
                "flatten": vector(state.flatten),
                "growth": state.growth.map(|growth| json!({
                    "atMs": growth.at_ms,
                    "start": vector(growth.start),
                    "target": vector(growth.target),
                })),
                "restoreAt": state.restore,
            }));
        }
        _ => return Err(error("Invalid remote scale operation")),
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at14_flatten_accepts_integer_and_float_modes_on_the_same_axis() {
        let full = 1.2_f32 as f64;
        let flat = 0.2_f32 as f64;
        for (mode, expected) in [
            (1, [full, flat, full]),
            (2, [flat, full, full]),
            (3, [full, full, flat]),
        ] {
            for value in [json!(mode), json!(mode as f64)] {
                let mut scale = Scale::new(1.);
                let flatten = |mode| from_wire(&json!({"kind":"flatten","mode":mode})).unwrap();
                scale.receive(flatten(value), 0.);
                assert_eq!(scale.visual(), expected);
                scale.receive(flatten(json!(0.0)), 10.);
                assert_eq!(scale.snapshot().restore, Some(10.));
                scale.update(610.);
                assert_eq!(scale.snapshot(), Scale::new(1.).snapshot());
            }
        }
    }

    #[test]
    fn at14_flatten_rejects_invalid_modes() {
        for mode in [
            json!(-1),
            json!(1.5),
            json!(4),
            json!(4294967297_u64),
            json!("1"),
            Value::Null,
        ] {
            assert!(
                from_wire(&json!({"kind":"flatten","mode":mode})).is_err(),
                "{mode}"
            );
        }
        assert!(from_wire(&json!({"kind":"flatten"})).is_err());
    }

    #[test]
    fn at14_growth_requires_a_numeric_target() {
        let mut event = json!({"kind":"scale","start":[1,1,1]});
        assert!(from_wire(&event).is_err());
        event["target"] = json!("200");
        assert!(from_wire(&event).is_err());
        event["target"] = json!(0);
        assert!(from_wire(&event).is_ok());
    }

    #[test]
    fn at14_growth_rejects_values_that_overflow_f32() {
        for index in 0..3 {
            let mut event = json!({"kind":"scale","start":[1,1,1],"target":200});
            event["start"][index] = json!(-1e40);
            assert!(from_wire(&event).is_err());
        }
        assert!(from_wire(&json!({"kind":"scale","start":[1,1,1],"target":1e40})).is_err());
    }
}
