//! Decode race and control replies into observations for the session and HUD.
use super::{FrameObservation, FrameRevision};

pub(super) fn decode_control_reply(
    reply: &[f64],
    previous: &FrameObservation,
) -> Result<FrameObservation, String> {
    let mut obs = decode_race_reply_with_feedback(reply, previous)?;
    // A control reply may still expose the previous step's receipt at a new revision.
    obs.gauge_full_revision = previous.gauge_full_revision.filter(|_| obs.gauge_full);
    Ok(obs)
}

pub(super) fn control_has_action(reply: &[f64], action: f64) -> bool {
    let Some(count) = reply
        .get(45)
        .copied()
        .filter(|count| count.is_finite() && *count >= 0.)
    else {
        return false;
    };
    let count = count as usize;
    let Some(actions) = reply.get(46..46usize.saturating_add(count.saturating_mul(5))) else {
        return false;
    };
    let (rows, _) = actions.as_chunks::<5>();
    rows.iter().any(|row| row[0] == action)
}

pub(super) fn decode_race_reply(reply: &[f64]) -> Result<FrameObservation, String> {
    decode_race_reply_with_feedback(reply, &FrameObservation::default())
}

pub(super) fn decode_race_reply_with_feedback(
    reply: &[f64],
    previous: &FrameObservation,
) -> Result<FrameObservation, String> {
    if reply.len() < 46 {
        return Err(format!(
            "truncated race binary reply ({} words)",
            reply.len()
        ));
    }
    let elapsed_ms = reply[5];
    let life = &reply[6..21];
    if !(0.0..=((reply.len() - 46) / 5) as f64).contains(&reply[45]) || reply[45].fract() != 0. {
        return Err("invalid frame action count".into());
    }
    let action_count = reply[45] as usize;
    let base = 46 + action_count * 5;
    if reply.len() < base + 74 {
        return Err(format!(
            "truncated projected frame ({} < {})",
            reply.len(),
            base + 74
        ));
    }
    let p = &reply[base..];
    let phase = life[0] as u32;
    let countdown_step = life[1] as u32;
    let same_race = p[2] as u32 == previous.revision.generation;
    let mut lap_action = previous
        .lap_action
        .filter(|_| same_race && !matches!(phase, 3 | 4));
    let mut wrong_way_since = previous.wrong_way_since.filter(|_| same_race);
    let mut finish_outcome = previous.finish_outcome.filter(|_| same_race);
    let mut reset_kart_action = false;
    for action in reply[46..base].as_chunks::<5>().0 {
        use openkart_race_hud::finish::FinishOutcome;
        match action[0] {
            10. => {
                finish_outcome = Some(if action[1] != 0. {
                    FinishOutcome::BeatTarget
                } else {
                    FinishOutcome::MissedTarget
                })
            }
            11. => lap_action = Some(("finallap", p[5])),
            12. => {
                let name = match action[1] {
                    2. => "2lap",
                    3. => "3lap",
                    4. => "4lap",
                    5. => "5lap",
                    _ => continue,
                };
                lap_action = Some((name, p[5]));
            }
            17. => reset_kart_action = true,
            _ => {}
        }
    }
    let effects = p
        .get(74usize.saturating_add(p[71] as usize)..)
        .and_then(|tail| tail.get(..(p[72] as usize).saturating_mul(6)))
        .ok_or("truncated projected frame effects")?;
    let (effect_rows, _) = effects.as_chunks::<6>();
    for effect in effect_rows.iter().filter(|effect| effect[0] == 11.) {
        wrong_way_since = (effect[2] == 1.).then_some(effect[1]);
    }
    let mut map_audio_cues = Vec::new();
    let map_offset = 74 + p[71] as usize + effects.len();
    let map_words = (p[73] as usize).saturating_mul(6);
    let map_events = p
        .get(map_offset..map_offset.saturating_add(map_words))
        .ok_or("truncated projected map effects")?;
    for event in map_events.as_chunks::<6>().0 {
        match event[0] {
            6. => map_audio_cues.push((event[2] as u32, event[3] as u32)),
            7. if event[3] == 1. => map_audio_cues.push((event[2] as u32, 0)),
            _ => {}
        }
    }
    if reset_kart_action {
        wrong_way_since = None;
    }
    let countdown_seconds = super::countdown_seconds(phase, countdown_step);
    let mask = p[6] as u32;
    let booster_sequence = if mask & (1 << 27) != 0 {
        Some(
            *p.get(map_offset + map_events.len())
                .ok_or("truncated booster HUD event")? as u32,
        )
    } else {
        None
    };
    let finished = phase == 3 || phase == 4 || life[3] > 0.0;
    let route_lap = p[9] as i32;
    let life_lap = life[6] as u32;
    Ok(FrameObservation {
        time_ms: p[5],
        elapsed_ms: elapsed_ms.max(0.0),
        phase,
        countdown_step,
        countdown_start_ms: openkart_race_hud::presentation::CountdownDisplay::scheduled_start(
            phase,
            countdown_step,
            life[2],
        ),
        countdown_seconds,
        best_lap_ms: life[5].max(0.0),
        results: super::results_from_actions(&reply[46..base]),
        results_complete: life[11] != 0.,
        section: p[8] as u32,
        route_lap,
        lap: life_lap.max(route_lap.max(1) as u32),
        local_distance: p[10],
        completed_distance: p[11],
        continuous_distance: p[12],
        position: [p[13], p[14], p[15]],
        velocity: [0.0; 3],
        forward: [p[16], p[17], p[18]],
        right: [p[19], p[20], p[21]],
        up: [p[22], p[23], p[24]],
        booster_state: p[31] as u32,
        item_booster_ready: mask & (1 << 28) != 0,
        dashboard: projected_dashboard(p, mask, booster_sequence),
        speed_kmh: p[40].max(0.0),
        gauge_ratio: p[41].clamp(0.0, 1.0),
        wheel_contact: (mask & 1) != 0,
        slots: [p[47], p[48], p[49]],
        small_boost_ready: Some(mask & (1 << 18) != 0),
        gauge_full: mask & (1 << 22) != 0,
        gauge_full_revision: None,
        slot_reordered: mask & (1 << 20) != 0,
        slot_window_start_ms: p[50],
        slot_count: (p[7] as u32).clamp(1, 3),
        slot_disabled: [
            (mask & (1 << 23)) != 0,
            (mask & (1 << 24)) != 0,
            (mask & (1 << 25)) != 0,
        ],
        finished,
        finish_outcome,
        lap_action,
        wrong_way_since: wrong_way_since.filter(|_| !finished),
        reset_kart_action,
        map_audio_cues,
        revision: FrameRevision {
            generation: p[2] as u32,
            simulation: p[3] as u32,
            presentation: p[4] as u32,
        },
    })
}

pub(in crate::host) fn results_from_actions(
    actions: &[f64],
) -> Option<openkart_race_hud::orchestrator::RaceResults> {
    actions
        .as_chunks::<5>()
        .0
        .iter()
        .find(|action| action[0] == 13.)
        .map(|action| openkart_race_hud::orchestrator::RaceResults {
            finish_ms: action[1],
            whole_race_best_ms: action[3],
        })
}

// Fixed projected-frame prefix, validated by decode_race_reply.
fn projected_dashboard(
    p: &[f64],
    mask: u32,
    booster_sequence: Option<u32>,
) -> openkart_race_hud::tachometer::Input {
    use openkart_race_hud::tachometer::{BoosterHudEvent, Collision, Exceed, Input};
    let flag = |n: u32| mask & (1u32 << n) != 0;
    Input {
        frame_tick_ms: p[5] as u32,
        // Play1S subtracts this offset. The panel clock already excludes pauses.
        source_tick_ms: 0,
        state_code: p[31] as u32,
        display_speed: p[40].max(0.),
        main_ratio: p[41],
        instant_ratio: p[42],
        wall_compensation_event_id: p[43] as u32,
        instant_interpolation_ms: p[44],
        team_ratio: p[45],
        team_booster: flag(7),
        auto_charge_low_speed: p[51],
        inc_gauge: flag(9),
        draft_on: flag(10),
        animation_state: p[52] as u32,
        dual_booster_mode: p[53] as u32,
        dual_booster_state: Some(p[54] as u32),
        booster_unlimited: p[55] as f32 == 1.,
        team_settled_at_ms: p[56] as u32,
        collision: Collision {
            crash: flag(11),
            charging: flag(12),
            timer_enabled: flag(13),
            collision_anchor_ms: p[57] as u32,
            refill_anchor_ms: p[58] as u32,
            cooldown_ms: p[59] as u32,
        },
        exceed: Exceed {
            active: flag(1),
            usable: flag(14),
            full: flag(15),
            usable_threshold_ratio: Some(p[60]),
        },
        wall_clock_ms: p[5] as u32,
        charger: openkart_race_hud::tachometer::ChargeInput {
            count: p[61] as u32,
            capacity: p[62] as u32,
            active: flag(16),
            duration_ms: p[63] as u32,
        },
        normal_booster: flag(17).then_some((p[64] as u32, p[65] as u32)),
        booster_hud_event: booster_sequence.map(|sequence| BoosterHudEvent {
            sequence,
            at_ms: p[64] as u32,
            duration_ms: flag(17).then_some(p[65] as u32),
        }),
        ..Input::default()
    }
}
