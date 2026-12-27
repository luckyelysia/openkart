//! Route queries and actor progress commands for the track buffer.
#[cfg(any(feature = "app-world", not(feature = "bevy-ecs")))]
use super::DenseRows;
use super::{
    add, crossing, dot, f, nearest, project, relocate_actor, route_io, sample, scale, seed_actor,
    sub, World, ACTORS,
};
use std::ops::DerefMut;

pub(crate) fn track_query_state(mut w: &mut World, operation: u32, owner: u32) -> i32 {
    let id = owner as usize;
    if !w.configured || id >= ACTORS {
        return -1;
    }
    let position = w.io.vector(route_io::POSITION);
    let section = w.io[route_io::SECTION_OR_GATE] as usize;
    match operation {
        0 => {
            if section >= w.geometry.section_count() {
                return -1;
            }
            w.io[route_io::PROJECTED_DISTANCE] = project(&w, section, position);
        }
        1 => return sample(&mut w, id),
        2 => w.io[route_io::NEAREST_SECTION] = nearest(&w, position).map_or(-1.0, |n| n as f64),
        3 => {
            let Some(next) = nearest(&w, position) else {
                return 1;
            };
            let local = project(&w, next, position);
            let distance = f(w.actors.read(id).completed_distance() + local);
            let mut state = w.actors.write(id);
            let state = state.deref_mut();
            state.set_section(next);
            state.set_local_progress(local, distance);
        }
        4 => {
            let sec = w.actors.read(id).section();
            let local = project(&w, sec, position);
            let distance = f(w.actors.read(id).completed_distance() + local);
            w.actors.write(id).set_local_progress(local, distance);
        }
        5 => {
            seed_actor(&mut w, id, position);
        }
        6 => {
            let result = relocate_actor(&mut w, id);
            if result != 0 {
                return result;
            }
        }
        7 => {
            let phase = w.io[route_io::RESET_PHASE];
            let start = w.io[route_io::RESET_START] as u32;
            let time = w.io[route_io::RESET_NOW] as u32;
            let mut next = phase;
            let mut anchor = start;
            let mut actions = [0.0; 4];
            let mut count = 0;
            if phase != 0.0 {
                if start == 0 {
                    anchor = time;
                } else if time < start || phase < 1.0 || phase > 3.0 {
                    next = 0.0;
                    anchor = 0;
                    actions[0] = 0.0;
                    actions[1] = 1.0;
                    count = 2;
                } else {
                    if next == 1.0 && time > start.wrapping_add(500) {
                        actions[count] = 2.0;
                        count += 1;
                        actions[count] = 1.0;
                        count += 1;
                        next = 2.0;
                    }
                    if next == 2.0 && time > start.wrapping_add(1000) {
                        actions[count] = 3.0;
                        count += 1;
                        next = 3.0;
                    }
                    if next != 1.0 && next != 2.0 && time > start.wrapping_add(2000) {
                        actions[count] = 0.0;
                        count += 1;
                        next = 0.0;
                        anchor = 0;
                    }
                }
            }
            w.io[route_io::NEXT_RESET_PHASE] = next;
            w.io[route_io::NEXT_RESET_START] = anchor as f64;
            w.io[route_io::RESET_ACTION_COUNT] = count as f64;
            w.io.write_reset_actions(actions);
        }
        8 => {
            if section >= w.geometry.section_count() {
                return -1;
            }
            let old = *w.actors.read(id);
            let rule = w.io[route_io::TRANSFER_LAP_RULE] as u32;
            let completed = if w.io[route_io::TRANSFER_DISTANCE_RULE] == 2.0 {
                if w.io[route_io::TRANSFER_COMPLETED_DISTANCE] != 0.0 {
                    0.0
                } else {
                    -w.geometry.section(section).length()
                }
            } else if w.io[route_io::TRANSFER_DISTANCE_RULE] != 0.0 {
                w.io[route_io::TRANSFER_COMPLETED_DISTANCE]
            } else {
                f(old.completed_distance() + w.geometry.section(old.section()).length())
            };
            let local = if w.io[route_io::TRANSFER_ZERO_LOCAL] != 0.0 {
                0.0
            } else {
                project(&w, section, w.io.vector(route_io::OTHER_POSITION))
            };
            let lap = if rule == 3 {
                1.0
            } else if (rule == 1 || rule == 2) && section == w.io[route_io::FINISH_SECTION] as usize
                || rule == 2
                    && w.io[route_io::TRANSFER_LAP_GATE] != 0.0
                    && w.io[route_io::ENABLE_FINAL_GATE] != 0.0
                    && old.lap() == w.io[route_io::LAP_TARGET]
            {
                old.lap() + 1.0
            } else {
                old.lap()
            };
            w.actors
                .write(id)
                .set_progress(section, lap, local, completed, f(completed + local));
            if w.io[route_io::TRANSFER_CLEAR_RESET] != 0.0 {
                w.actors.write(id).clear_reset_auxiliaries();
            }
        }
        9 => w.actors.write(id).clear_reset_auxiliaries(),
        10 => {
            if section >= w.geometry.section_count() {
                return -1;
            }
            let distance = f(w.actors.read(id).completed_distance());
            let mut state = w.actors.write(id);
            let state = state.deref_mut();
            state.set_section(section);
            state.set_local_progress(0., distance);
        }
        11 => {
            if section >= w.geometry.gate_count() {
                return -1;
            }
            w.io[route_io::CROSSED_GATE] = crossing(
                w.geometry.gate(section),
                position,
                w.io.vector(route_io::OTHER_POSITION),
            ) as f64;
        }
        12 => {
            w.io[route_io::NEXT_RESET_PHASE] = if w.io[route_io::RESET_PHASE] == 0.0 {
                1.0
            } else {
                w.io[route_io::RESET_PHASE]
            };
            w.io[route_io::NEXT_RESET_START] = if w.io[route_io::RESET_PHASE] == 0.0 {
                0.0
            } else {
                w.io[route_io::RESET_START]
            };
        }
        14 => {
            if section >= w.geometry.section_count() {
                w.io[route_io::SINGLE_EXIT_STATUS] = 1.0;
                return 0;
            }
            let s = w.geometry.section(section);
            if s.encoded_surface() != 0.0 {
                w.io[route_io::SINGLE_EXIT_STATUS] = 2.0;
                return 0;
            }
            if s.raw_outgoing_count() != 1.0 {
                w.io[route_io::SINGLE_EXIT_STATUS] = 3.0;
                return 0;
            }
            let next = w.geometry.edge(s.outgoing_start()).destination();
            if next == section {
                w.io[route_io::SINGLE_EXIT_STATUS] = 1.0;
                return 0;
            }
            let target = w.geometry.section(next);
            if target.encoded_surface() != 0.0 {
                w.io[route_io::SINGLE_EXIT_STATUS] = 2.0;
                return 0;
            }
            if target.raw_incoming_count() != 1.0
                || w.geometry.edge(target.incoming_start()).destination() != section
                || target.raw_outgoing_count() != 1.0
            {
                w.io[route_io::SINGLE_EXIT_STATUS] = 4.0;
                return 0;
            }
            w.io[route_io::SINGLE_EXIT_STATUS] = 0.0;
            w.io[route_io::SINGLE_EXIT_SECTION] = next as f64;
        }
        15 => {
            let a = *w.actors.read(id);
            let s = w.geometry.section(a.section());
            if s.encoded_surface() != 0.0
                || s.raw_outgoing_count() != 1.0
                || w.io[route_io::ENABLE_FINAL_GATE] == 0.0
                || a.lap() > w.io[route_io::LAP_TARGET]
            {
                return 1;
            }
            let edge = s.outgoing_start();
            let next = w.geometry.edge(edge).destination();
            let gate = w.geometry.edge(edge).gate();
            if (next == w.io[route_io::FINISH_SECTION] as usize
                || w.geometry.gate(gate).lap_trigger() != 0.0)
                && a.lap() >= w.io[route_io::LAP_TARGET]
            {
                return 1;
            }
        }
        16 => {
            let a = *w.actors.read(id);
            let s = w.geometry.section(a.section());
            let mut best =
                f(w.io[route_io::RAIL_CAPTURE_RADIUS] * w.io[route_io::RAIL_CAPTURE_RADIUS]);
            let mut selected = -1.0;
            for index in 0..s.outgoing_count() {
                let edge = s.outgoing_start() + index;
                let target = w.geometry.edge(edge).destination();
                let n = w.geometry.section(target);
                if n.encoded_surface() as u32 & 1 == 0 {
                    continue;
                }
                for i in 0..(n.frame_count()).saturating_sub(1) {
                    let from = w.geometry.frame(n.frame_start() + i).position();
                    let to = w.geometry.frame(n.frame_start() + i + 1).position();
                    let direction = sub(to, from);
                    let length = dot(direction, direction);
                    let weight = if length > 0.0 {
                        crate::kart::max(
                            0.0,
                            crate::kart::min(1.0, dot(sub(position, from), direction) / length),
                        )
                    } else {
                        0.0
                    };
                    let offset = sub(position, add(from, scale(direction, weight)));
                    let distance = dot(offset, offset);
                    if distance < best {
                        best = distance;
                        selected = index as f64;
                    }
                }
            }
            w.io[route_io::CAPTURED_RAIL_EXIT] = selected;
        }
        17 => {
            if section >= w.geometry.section_count()
                || w.geometry.section(section).raw_frame_count() == 0.0
            {
                return -5;
            }
            let frame = w.geometry.frame(w.geometry.section(section).frame_start());
            let offset = f(0.20000000298023224);
            let position = frame.position();
            let forward = frame.forward();
            let mut p = sub(position, scale(forward, offset));
            p[2] = f(-f(f(-position[2]) - f(f(-forward[2]) * offset)));
            w.io.write_pose(p, frame);
        }
        18 => {
            let old = *w.actors.read(id);
            let after = w.io[route_io::PATH_DESTINATION] as usize;
            let count = w.io[route_io::PATH_COUNT] as usize;
            if after >= w.geometry.section_count() || count == 0 || count > 2 {
                return -1;
            }
            let mut current = old.section();
            let mut completed = old.completed_distance();
            let mut lap = old.lap();
            for i in 0..count {
                let next = if i == 0 && count == 2 {
                    w.io[route_io::PATH_INTERMEDIATE] as usize
                } else {
                    after
                };
                let s = w.geometry.section(current);
                let mut final_gate = false;
                let mut found = false;
                for edge in s.encoded_outgoing() {
                    if w.geometry.edge(edge).destination() == next {
                        found = true;
                        final_gate =
                            w.geometry.gate(w.geometry.edge(edge).gate()).lap_trigger() != 0.0;
                        break;
                    }
                }
                if !found {
                    return -1;
                }
                completed = f(completed + s.length());
                if next == w.io[route_io::FINISH_SECTION] as usize
                    || final_gate
                        && w.io[route_io::ENABLE_FINAL_GATE] != 0.0
                        && lap == w.io[route_io::LAP_TARGET]
                {
                    lap += 1.0;
                }
                current = next;
            }
            let local = project(&w, after, w.io.vector(route_io::OTHER_POSITION));
            w.actors
                .write(id)
                .set_progress(after, lap, local, completed, f(completed + local));
        }
        _ => return -1,
    }
    0
}
