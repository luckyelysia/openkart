//! JSON adapters for the typed race equipment and pet operations.
use super::{
    bounded, compose_race_equipment, numeric, race_equipment::RaceLoadout,
    race_pet::checked_flying_pet_follow, race_pet_presentation, FlyingPetMotion, RacePetClock,
    RacePetCountdown, FLYING_PET_OFFSET,
};
use crate::Result;
use serde_json::{json, Value};

pub(super) fn prepare_loadout(input: &Value) -> Result<Value> {
    serde_json::from_value::<RaceLoadout>(input.clone())
        .map_err(|err| format!("invalid race loadout: {err}"))?
        .prepare()
}

pub(super) fn step_pet_countdown(input: &Value) -> Result<Value> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Frame {
        #[serde(default)]
        state: RacePetCountdown,
        item_id: u16,
        clock: RacePetClock,
    }
    let mut frame: Frame = serde_json::from_value(input.clone())
        .map_err(|err| format!("invalid pet countdown frame: {err}"))?;
    if frame.item_id == 0 {
        return Err("missing ordinary-pet item ID".into());
    }
    let commands = frame.state.step(frame.item_id, frame.clock)?;
    Ok(json!({"state": frame.state, "commands": commands}))
}

pub(super) fn step_flying_pet(input: &Value) -> Result<Value> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Frame {
        #[serde(default)]
        state: FlyingPetMotion,
        anchor: [f64; 16],
        time_ms: u32,
        paused: bool,
        generation: u32,
        pose_revision: u32,
    }
    let mut frame: Frame = serde_json::from_value(input.clone())
        .map_err(|err| format!("invalid flying-pet frame: {err}"))?;
    frame
        .state
        .accept_revision(frame.generation, frame.pose_revision)?;
    let pose = frame
        .state
        .step(frame.anchor, frame.time_ms, frame.paused)?;
    Ok(json!({"state": frame.state, "pose": pose}))
}

pub(super) fn pet_presentation(input: &Value) -> Result<Value> {
    let field = |name| {
        input[name]
            .as_bool()
            .ok_or_else(|| format!("missing boolean {name}"))
    };
    Ok(json!(race_pet_presentation(
        field("ordinaryAdmitted")?,
        field("flyingAdmitted")?,
        field("localDriver")?,
        field("visible")?,
    )))
}

pub(super) fn flying_pet_follow(input: &Value) -> Result<Value> {
    let vector = |name: &str| -> Result<[f32; 3]> {
        let value = serde_json::from_value::<[f32; 3]>(input[name].clone())
            .map_err(|err| format!("invalid pet {name}: {err}"))?;
        if value.iter().any(|v| !v.is_finite()) {
            return Err(format!("non-finite pet {name}"));
        }
        Ok(value)
    };
    let delta = numeric(input, "deltaMs")?;
    if !bounded(delta, 0., u32::MAX as f64) {
        return Err("invalid pet follow delta".into());
    }
    let (position, velocity) = checked_flying_pet_follow(
        vector("position")?,
        vector("velocity")?,
        vector("target")?,
        delta as u32,
    )?;
    Ok(json!({"position": position, "velocity": velocity, "offset": FLYING_PET_OFFSET}))
}

pub(super) fn equipment(input: &Value) -> Result<Value> {
    let equipment = serde_json::from_value(input["equipment"].clone())
        .map_err(|err| format!("invalid race equipment: {err}"))?;
    compose_race_equipment(&input["spec"], &input["bodyAttributes"], &equipment)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_finite(value: &Value) {
        match value {
            Value::Object(fields) => fields.values().for_each(assert_finite),
            Value::Array(items) => items.iter().for_each(assert_finite),
            _ => assert!(value.as_f64().is_some_and(f64::is_finite)),
        }
    }

    #[test]
    fn flying_pet_json_rejects_overflow_in_both_operations() {
        let mut frame = json!({
            "anchor": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1],
            "timeMs": 100, "paused": false, "generation": 2, "poseRevision": 1,
        });
        let start = step_flying_pet(&frame).unwrap();
        assert_finite(&start);
        frame["state"] = start["state"].clone();
        frame["timeMs"] = json!(200);
        frame["anchor"][12] = json!(1e30);
        let mut follow = json!({
            "position": start["state"]["position"], "velocity": start["state"]["velocity"],
            "target": [1e30, 0.75, 0.5], "deltaMs": 50,
        });
        assert!(step_flying_pet(&frame).is_err());
        assert!(flying_pet_follow(&follow).is_err());

        frame["anchor"][12] = json!(10);
        follow["target"][0] = json!(10.59);
        let next = step_flying_pet(&frame).unwrap();
        let capped = flying_pet_follow(&follow).unwrap();
        assert_finite(&next);
        assert_finite(&capped);
        assert_eq!(next["pose"]["position"], capped["position"]);
        assert_eq!(next["state"]["velocity"], capped["velocity"]);
        frame["generation"] = json!(1);
        assert!(step_flying_pet(&frame).is_err());
    }
}
