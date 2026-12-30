//! Track event and map item commands for the track buffer.
use super::{
    event_consume, event_distance, event_io, event_overlap, event_radius, event_rearm,
    event_unknown, map_io, EventField, MapField, MapItemKind, World, EVENT_TRIANGLE_WORDS,
    MAP_CONTACT_PHASE,
};
use std::ops::DerefMut;

pub(super) fn track_event_state(w: &mut World, operation: u32, id: u32) -> i32 {
    let World { io, events, .. } = w;
    let Some(mut guard) = events.get_mut(id as usize) else {
        return -1;
    };
    let e = guard.deref_mut();
    let tick = crate::kart::uint(io[event_io::TICK]);
    match operation {
        0 => {
            if io[event_io::SKIP_REARM] != 0.0 {
                5
            } else if e.state[EventField::HasRearmAnchor] == 0.0 {
                event_unknown(e, tick as f64)
            } else {
                event_rearm(e, tick as f64, e.state[EventField::RearmAnchor])
            }
        }
        1 => {
            if e.state[EventField::Armed] == 0.0 || e.state[EventField::HasRearmAnchor] == 0.0 {
                return 0;
            }
            e.state[EventField::Armed] = 0.0;
            1
        }
        2 => event_consume(e, tick, crate::kart::uint(io[event_io::EFFECT_DURATION])),
        3 => {
            let count = e.state[EventField::EffectCount] as usize;
            let mut kept = 0;
            for i in 0..count {
                let start = e.state.effect_time(i);
                if tick <= crate::kart::uint(start + io[event_io::EFFECT_DURATION]) {
                    e.state.set_effect_time(kept, start);
                    kept += 1;
                }
            }
            e.state[EventField::EffectCount] = kept as f64;
            (count - kept) as i32
        }
        4 => {
            let count = e.state[EventField::EffectCount] as usize;
            let mut kept = 0;
            for i in 0..count {
                let start = e.state.effect_time(i);
                if tick <= crate::kart::uint(start + io[event_io::EFFECT_DURATION]) {
                    e.output[kept] = tick.wrapping_sub(start as u32) as f64;
                    kept += 1;
                }
            }
            kept as i32
        }
        5 => {
            if e.geometry
                .as_chunks::<EVENT_TRIANGLE_WORDS>()
                .0
                .iter()
                .take(e.active)
                .any(|t| event_overlap(t, io))
            {
                1
            } else {
                0
            }
        }
        6 => {
            if e.state[EventField::HasRearmAnchor] == 0.0
                || !e
                    .geometry
                    .as_chunks::<EVENT_TRIANGLE_WORDS>()
                    .0
                    .iter()
                    .take(e.active)
                    .any(|t| event_overlap(t, io))
                || e.state[EventField::Armed] == 0.0
            {
                return 0;
            }
            e.state[EventField::Armed] = 0.0;
            let consumed = if io[event_io::HAS_CONTACT_EFFECT] != 0.0 {
                event_consume(
                    e,
                    crate::kart::uint(io[event_io::CONTACT_TICK]),
                    crate::kart::uint(io[event_io::CONTACT_EFFECT_DURATION]),
                )
            } else {
                0
            };
            if consumed < 0 {
                return consumed;
            }
            1 | if consumed != 0 { 2 } else { 0 }
        }
        7 => {
            if io[event_io::HAS_CACHED_POSITION] == 0.0
                || tick.wrapping_sub(crate::kart::uint(io[event_io::GEOMETRY_TICK])) >= 333
            {
                return 0;
            }
            if event_distance(
                io.vector(event_io::CENTER),
                io.vector(event_io::CACHED_POSITION),
            ) > event_radius(io[event_io::RADIUS], 10.0)
            {
                1
            } else {
                0
            }
        }
        8 => {
            if event_distance(
                io.vector(event_io::CENTER),
                io.vector(event_io::CACHED_POSITION),
            ) < event_radius(io[event_io::RADIUS], 0.0)
            {
                1
            } else {
                0
            }
        }
        11 => {
            let throttled = io[event_io::HAS_CACHED_POSITION] != 0.0
                && tick.wrapping_sub(crate::kart::uint(io[event_io::GEOMETRY_TICK])) < 333
                && event_distance(
                    io.vector(event_io::CENTER),
                    io.vector(event_io::CACHED_POSITION),
                ) > event_radius(io[event_io::RADIUS], 10.0);
            if throttled {
                13
            } else if e.state[EventField::HasRearmAnchor] == 0.0 {
                event_unknown(e, tick as f64)
            } else {
                event_rearm(e, tick as f64, e.state[EventField::RearmAnchor])
            }
        }
        9 => event_unknown(e, io[event_io::TICK]),
        10 => event_rearm(e, io[event_io::TICK], io[event_io::REARM_ANCHOR]),
        _ => -1,
    }
}

pub(super) fn track_event_geometry_count_state(w: &mut World, id: u32, count: u32) -> i32 {
    let Some(mut event_guard) = w.events.get_mut(id as usize) else {
        return -1;
    };
    let e = event_guard.deref_mut();
    if count as usize > e.geometry.len() / EVENT_TRIANGLE_WORDS {
        return -1;
    }
    e.active = count as usize;
    0
}

pub(super) fn track_map_state(w: &mut World, op: u32, id: u32) -> i32 {
    // The single-driver wire format uses bit zero.
    track_map_state_for(w, op, id, 1)
}

pub(super) fn track_map_state_for(w: &mut World, op: u32, id: u32, recipient: u8) -> i32 {
    let World { maps, io, .. } = w;
    let Some(mut guard) = maps.get_mut(id as usize) else {
        return -1;
    };
    let m = guard.deref_mut();
    let now = crate::kart::uint(io[map_io::TICK]);
    let phase = m.state[MapField::Phase];
    let Some(kind) = MapItemKind::from_word(m.state[MapField::Kind]) else {
        return -1;
    };
    let water = kind == MapItemKind::WaterMine;
    let banana = kind == MapItemKind::Banana;
    let force_zone = kind == MapItemKind::ForceZone;
    match op {
        0 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::Tick] = now as f64;
            if m.state[MapField::HasPhaseStart] == 0.0 {
                m.state[MapField::HasPhaseStart] = 1.0;
                m.state[MapField::PhaseStart] = now as f64;
                return 2;
            }
            1
        }
        1 => {
            if phase < 0.0 || phase >= 32.0 || phase.trunc() != phase {
                return -1;
            }
            let life = m.life[phase as usize];
            let end = crate::kart::uint(m.state[MapField::PhaseStart] + life);
            io[map_io::PHASE_END] = end as f64;
            if life > 0.0 && end <= m.state[MapField::Tick] as u32 {
                1
            } else {
                0
            }
        }
        2 => {
            if phase == 1.0 {
                m.state[MapField::HasPhaseStart] = 1.0;
                m.state[MapField::PhaseStart] = now as f64;
                0
            } else if water && phase == 2.0 {
                5
            } else if kind == MapItemKind::HiddenMine && phase == 2.0 {
                // Only hidden mines enter AfterBoost. Ordinary placed mines rearm immediately.
                3
            } else if force_zone && phase == 2.0 {
                4
            } else {
                1
            }
        }
        3 => {
            if !water && phase == 2.0 {
                1
            } else {
                0
            }
        }
        4 => {
            m.state[MapField::Phase] = io[map_io::NEXT_PHASE];
            m.state[MapField::HasPhaseStart] = 1.0;
            m.state[MapField::PhaseStart] = now as f64;
            if io[map_io::NEXT_PHASE] == 1.0 {
                m.state[MapField::WaterRecipients] = 0.0;
            }
            0
        }
        5 => {
            if m.state[MapField::EffectActive] == 0.0 {
                return 0;
            }
            let end = crate::kart::uint(
                m.state[MapField::EffectStart] + m.life[if water { 3 } else { MAP_CONTACT_PHASE }],
            );
            io[map_io::EFFECT_SAMPLE_TIME] = crate::kart::min(io[map_io::TICK], end as f64);
            io[map_io::EFFECT_END] = end as f64;
            if end as f64 <= io[map_io::TICK] {
                2
            } else {
                1
            }
        }
        6 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::Tick] = now as f64;
            if water && phase == 2.0 {
                if m.state[MapField::WaterRecipients] as u8 & recipient == 0 {
                    1
                } else {
                    0
                }
            } else if phase == 1.0 {
                2 | if banana { 4 } else { 0 }
                    | if !water && !force_zone { 8 } else { 0 }
                    | if !water { 16 } else { 0 }
            } else {
                0
            }
        }
        7 => {
            // One explosion can affect multiple karts, each at most once.
            m.state[MapField::WaterRecipients] =
                f64::from(m.state[MapField::WaterRecipients] as u8 | recipient);
            0
        }
        8 => {
            if io[map_io::CAN_AFFECT] == 0.0 {
                if banana {
                    5
                } else if force_zone {
                    4
                } else {
                    7
                }
            } else {
                2
            }
        }
        9 => {
            m.state[MapField::EffectActive] = 1.0;
            m.state[MapField::EffectStart] = now as f64;
            0
        }
        10 => {
            if m.state[MapField::EffectActive] == 0.0 {
                return 0;
            }
            m.state[MapField::EffectActive] = 0.0;
            1
        }
        11 => {
            m.state[MapField::Tick] = now as f64;
            0
        }
        12 => {
            m.state[MapField::ContactReserved] = 0.0;
            m.state[MapField::WaterRecipients] = 0.0;
            0
        }
        13 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::ContactReserved] = 1.0;
            1
        }
        14 => {
            if m.state[MapField::ContactReserved] != 0.0 {
                return 0;
            }
            m.state[MapField::Tick] = now as f64;
            if m.state[MapField::HasPhaseStart] == 0.0 {
                m.state[MapField::HasPhaseStart] = 1.0;
                m.state[MapField::PhaseStart] = now as f64;
                return 2;
            }
            if phase < 0.0 || phase >= 32.0 || phase.trunc() != phase {
                return -1;
            }
            let life = m.life[phase as usize];
            let due = life > 0.0 && crate::kart::uint(m.state[MapField::PhaseStart] + life) <= now;
            if !due && m.state[MapField::EffectActive] == 0.0 {
                3
            } else {
                1
            }
        }
        _ => -1,
    }
}
