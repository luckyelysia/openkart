use super::*;

#[test]
fn result_timer_detonates_once_without_another_racing_step() -> Result<(), String> {
    use test_fixtures::{field, test_rules, NoCourse};
    let rules = test_rules(Item::TimeBomb);
    let mut state = ItemState::new(3, 0, 42);
    let mut cars = field();
    cars[0].pressed = true;
    state.cars[0].slot = Some(Item::TimeBomb);
    state.tick_on_course(&rules, &cars, 0, 0, 0, &mut NoCourse)?;
    let step = state.step;
    let at = state.casts[0].impact;
    let positions = [[42., 1., 2.]; 3];
    assert!(state.advance_result_timers(&rules, &positions, at - 1));
    assert_eq!(state.presentation().active[0].phase, "use");
    assert!(state.advance_result_timers(&rules, &positions, at + 1));
    assert_eq!(state.presentation().active[0].phase, "set");
    assert_eq!(state.casts[0].from, positions[0]);
    assert!(!state.advance_result_timers(&rules, &positions, at + 1));
    let end = state.casts[0].end;
    assert!(state.advance_result_timers(&rules, &positions, end));
    assert!(state.casts.is_empty());
    assert_eq!(step, state.step);
    Ok(())
}

impl ItemState {
    // A settled mission no longer runs contacts, AI or inventory. Keep
    // already armed timers on their original clock without scoring hits.
    pub fn advance_result_timers(
        &mut self,
        bank: &ItemRules,
        positions: &[Point],
        now: u32,
    ) -> bool {
        if now <= self.now || !self.casts.iter().any(|c| c.item.timer()) {
            return false;
        }
        self.now = now;
        let mut casts = std::mem::take(&mut self.casts);
        casts.retain_mut(|c| {
            if !c.item.timer() {
                return true;
            }
            if !c.hit && now >= c.impact {
                let Some(&pos) = positions.get(c.owner) else {
                    return false;
                };
                c.hit = true;
                c.flight = None;
                self.deploy_area(c, pos, bank.defs[c.item.name()].life("set"));
            }
            !c.hit || now < c.end
        });
        self.casts = casts;
        true
    }

    fn deploy_area(&mut self, c: &mut Cast, pos: Point, life: u32) {
        if c.item.timer() {
            c.from = pos;
        }
        self.phase_at(c, "set", c.impact, life);
    }

    pub(super) fn advance_cast(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        sources: Option<&[u8; 8]>,
        dispel: bool,
    ) {
        let now = self.now;
        let item = c.item;
        let d = &bank.defs[item.name()];
        let (i, j) = (c.owner, c.target);
        if now < c.start {
            return;
        }
        if matches!(item, Item::Devil | Item::NewDevil) {
            if c.phase == "pre" && now >= c.end {
                self.resolve_devil(bank, field, c, actions);
            }
            return;
        }
        if !c.launched {
            self.signal_at(item, "use", i, j, c.start, Some(c.id));
            c.launched = true;
        }
        // The ordinary EMP selects ordinary UFOs in flight or in a drag
        // phase. An area field and its contacts are independent effects.
        if dispel && c.can_dispel(now) {
            c.hit = true;
            c.end = now;
            return;
        }
        if !c.hit {
            if should_warn(c, now) {
                c.warned = true;
                self.signal(item, "warn", i, j);
            }
            if let Some(f) = &mut c.flight {
                f.update_with_launch(
                    now.into(),
                    &field[i].anchor,
                    Some(&field[j].anchor),
                    item == Item::WaterFly,
                );
            }
            if item.magnet() && now < c.impact {
                if !field[i].active || !field[j].active {
                    c.hit = true;
                    c.end = now;
                    return;
                }
                actions.push(Action::Pull(
                    i,
                    openkart_simulation::app_runtime::magnet_force(field[i].pos, field[j].pos),
                ));
            }
            // Both sirens can strike during launch. On the transition
            // tick the shield variant uses its armed phase below.
            if item.siren() && now < c.impact {
                self.contact(bank, field, c, actions, sources);
            }
            if now < c.impact {
                if let Some(cloud) = &mut c.cloud {
                    cloud.observe(field);
                }
                if let Some(mine) = &mut c.mine_launch {
                    mine.advance(now - c.start, c.impact - c.start);
                }
                return;
            }
            self.last_resolved = Some(self.last_resolved.map_or(c.id, |v| v.max(c.id)));
            c.hit = true;
            c.flight = None;
            if item == Item::Emp || item == Item::Scanning || item == Item::TigerGhost {
                let Some(affect_end) = c.impact.checked_add(d.affect_ms) else {
                    self.history.deadline_overflow = true;
                    return;
                };
                let remaining = affect_end.saturating_sub(now);
                if remaining == 0 {
                    c.end = now;
                    return;
                }
                match item {
                    Item::Scanning => self.cars[j].scan_until_ms = affect_end,
                    Item::TigerGhost => {
                        let Some(until) = self.step.checked_add(steps(remaining)) else {
                            self.history.deadline_overflow = true;
                            return;
                        };
                        self.cars[j].invisible_until = until;
                    }
                    Item::Emp => (),
                    _ => unreachable!(),
                }
                self.hit(bank, field, c, actions, "hit");
                return;
            }
            if item == Item::SlotLock {
                // Padlocks register directly on the opponent's inventory.
                self.apply_hit(bank, field, c, actions, "hit");
                return;
            }
            if matches!(item, Item::Shield | Item::SuperShield) {
                self.phase_at(c, "disappear", c.impact, d.life("disappear"));
                return;
            }
            if item.defense() {
                self.phase(c, "hit", d.affect_ms);
                return;
            }
            if item.magnet() || item == Item::Siren {
                c.end = now;
                return;
            }
            if item == Item::SirenShield {
                self.phase_at(c, "siren", c.impact, d.life("siren"));
            } else if item == Item::Thunderbolt {
                // Only the team dispatch checks Angel before Warning. Later
                // defenses are still resolved independently at impact.
                if !field[j].active || (field[i].team.is_some() && self.angel_active(j)) {
                    c.end = now;
                    return;
                }
                self.phase_at(c, "warn", c.start, d.life("warn"));
            } else if item == Item::Snowman {
                // Shrink is a direct effect. Keep target eligibility, but do
                // not consume protection or roll defenses on this contact.
                if field[j].active && self.cars[j].hit_until <= self.step {
                    self.apply_hit(bank, field, c, actions, "hit");
                } else {
                    self.emit(&field[i], &field[j], item, Outcome::Miss, Some(c.id));
                    c.end = now;
                }
            } else if item.balloon_rocket() {
                if !self.blocked(field, c, bank) {
                    self.rocket_impact(bank, field, c, actions);
                }
                return;
            } else if item.fly() {
                if self.blocked(field, c, bank) {
                    return;
                }
                let timer = bank
                    .bonuses
                    .get(&bank.karts[j])
                    .and_then(|b| b.fly_timer(item))
                    .filter(|(_, chance)| roll(&mut self.rng, 100) < *chance);
                if let Some((bomb, _)) = timer {
                    // Replace the incoming fly with a fresh self-cast. No
                    // slot use, launch bonus or immediate fly hit.
                    let timer = &bank.defs[bomb.name()];
                    if !timer.radius.is_finite() || !timer.blast.is_finite() {
                        self.history.invalid_area_size = true;
                        return;
                    }
                    c.id = self.emit(&field[j], &field[j], bomb, Outcome::Cast, None);
                    c.owner = j;
                    c.item = bomb;
                    c.from = field[j].pos;
                    c.start = now;
                    let Some(impact) = now.checked_add(timer.use_ms) else {
                        self.history.deadline_overflow = true;
                        return;
                    };
                    let Some(end) = impact.checked_add(timer.affect_ms) else {
                        self.history.deadline_overflow = true;
                        return;
                    };
                    c.impact = impact;
                    c.end = end;
                    c.hit = false;
                    c.warned = false;
                    self.signal_at(bomb, "use", j, j, now, Some(c.id));
                    return;
                }
                if item != Item::WaterbombFly {
                    self.hit(bank, field, c, actions, "hit");
                    return;
                }
                self.phase(c, "countdown", d.life("countdown"));
            } else if item.bomb()
                || item.timer()
                || item.cloud()
                || item.barrier()
                || item.projected_trap()
            {
                self.deploy_area(c, field[i].pos, d.life("set"));
            } else if item.ground() {
                self.phase(c, "set", d.life("set"));
            } else {
                self.resolve_hit(bank, field, c, actions, "hit");
                return;
            }
        }
        if item == Item::Talisman && c.phase == "hit" {
            self.advance_talisman(c, d, actions);
        }
        if c.phase == "warn" && now >= c.end {
            // The warning may expire between two fixed steps.
            self.phase_at(c, "pre", c.end, d.life("pre"));
        }
        if c.phase == "pre" && now >= c.end {
            self.resolve_hit(bank, field, c, actions, "hit");
            return;
        }
        // Special protection can interrupt an armed rocket or an active
        // secondary slowdown. The deployed area remains independent.
        if item.lockdown()
            && matches!(c.phase, "countdown" | "sub")
            && self.cars[j].special_shield_until > self.step
            && (now < c.end || c.phase == "countdown")
        {
            let secondary = c.phase == "sub";
            self.lockdown_special(field, c, d, secondary);
            if secondary {
                actions.push(Action::Impact(self.casts.len()));
            }
            return;
        }
        if c.phase == "countdown" && now >= c.end {
            c.from = field[j].pos;
            self.phase(c, "set", d.life("set"));
        }
        if c.phase == "set" && item.barrier() && now >= c.end {
            self.phase_at(c, "active", c.end, d.life("active"));
        }
        if c.phase == "set"
            && item == Item::WaterMine
            && now < c.end
            && field.iter().enumerate().any(|(k, p)| {
                (k != i || c.owner_trigger_at.is_some_and(|at| now >= at))
                    && p.active
                    && diff(p.pos, c.from) <= d.radius * d.radius
            })
        {
            self.phase(c, "explode", d.life("explode"));
        }
        if c.phase == "set" && now < c.end && item.cloud() {
            if let Some(cloud) = &mut c.cloud {
                for (slot, car) in field.iter().enumerate() {
                    if !cloud.crosses(slot, car, c.from) {
                        continue;
                    }
                    if item.cloud_profile().is_none() {
                        // Legacy curtains are removed by the first crossing.
                        c.end = now;
                        break;
                    }
                    if !self.history.events.iter().any(|cue| {
                        cue.item == Some(item) && cue.target == slot && cue.phase == "cloudScreen"
                    }) {
                        self.signal_at(item, "cloudScreen", i, slot, now, Some(c.id));
                        self.history.events.last_mut().unwrap().cloud_ms =
                            item.screen_override(bank.mode, bank.gear[slot]);
                    }
                }
            }
        }
        let armed = match c.phase {
            "set" => !item.cloud() && !item.barrier() && item != Item::WaterMine,
            "active" | "explode" | "siren" => true,
            _ => false,
        };
        if armed && now < c.end {
            self.contact(bank, field, c, actions, sources);
            // On contact these traps are replaced by their result, or
            // removed outright. Only an untouched Set times out naturally.
            if matches!(item, Item::Banana | Item::ForceZone) && c.end == now {
                return;
            }
        }
        if now >= c.end {
            self.expire_phase(c, d);
        }
    }

    fn expire_phase(&mut self, c: &mut Cast, d: &Definition) {
        let item = c.item;
        if c.headband_pending {
            c.headband_pending = false;
            self.phase(c, "headband", d.life("headband"));
            return;
        }
        let after = match c.phase {
            "shield" if item == Item::SuperMagnet => Some("disappear"),
            "escape" if item == Item::Talisman => None,
            // Only an active post owns End. The victim expires independently.
            "hit" if item.barrier() => None,
            "hit" | "small" | "escape" | "bonus" if d.life("post") > 0 => Some("post"),
            "hit" | "set" | "active" | "explode" if d.life("disappear") > 0 => Some("disappear"),
            _ => None,
        };
        if let Some(phase) = after {
            // Lock expiry is measured from the actual end of the hit, including
            // steering escapes. Do not add a tick of rounding at the transition.
            if (item == Item::SuperMagnet || item.cloud() || item.barrier()) && phase == "disappear"
            {
                self.phase_at(c, phase, c.end, d.life(phase));
            } else if item.locks_slots() && phase == "post" {
                self.phase_at(c, phase, c.end, c.lock_post_ms(d));
            } else {
                self.phase(c, phase, d.life(phase));
            }
            c.impact_anchor = None;
        }
    }

    pub(super) fn phase(&mut self, c: &mut Cast, phase: &'static str, life: u32) {
        // Both lightning outcomes inherit the pre-impact deadline, even
        // when the update also crossed the end of the warning.
        let at = if c.item == Item::Thunderbolt && c.phase == "pre" {
            c.end
        } else {
            self.now
        };
        self.phase_at(c, phase, at, life);
    }
    pub(super) fn phase_at(
        &mut self,
        c: &mut Cast,
        phase: &'static str,
        at: u32,
        life: u32,
    ) -> bool {
        let Some(end) = at.checked_add(life) else {
            self.history.deadline_overflow = true;
            return false;
        };
        c.phase = phase;
        c.impact = at;
        c.end = end;
        if life > 0 {
            // Two bombs can reach Set on the same tick at different locations.
            let item = c.item;
            let cast = (phase == "set" && item.bomb()).then_some(c.id);
            self.signal_at(item, phase, c.owner, c.target, at, cast);
            if cast.is_some() {
                self.history.events.last_mut().unwrap().anchor = Some(c.from);
            }
        }
        true
    }
}
