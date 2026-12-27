use super::*;

impl ItemState {
    // Only the incoming projectile can pop a balloon. EMP contacts never
    // reroll equipment, and a reduced hit never arms the countdown.
    pub(super) fn rocket_impact(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
    ) {
        let j = c.target;
        let item = c.item;
        if item == Item::Rocket && field[j].parameters.reduce_rocket {
            // This is a route speed cap, without a balloon, hit animation
            // or stun lock. Keep the cast alive through the small phase.
            let d = &bank.defs[item.name()];
            self.phase(c, "small", d.small_ms.unwrap_or(d.affect_ms));
            self.emit(&field[c.owner], &field[j], item, Outcome::Hit, Some(c.id));
            actions.push(Action::Impact(self.casts.len()));
            return;
        }
        let lockdown = item.lockdown();
        let balloon = field[j]
            .balloon
            .filter(|(p, _)| *p > 0 && self.cars[j].balloon_ready <= self.step);
        if balloon.is_some() || !lockdown {
            let (_, gear) = impact_rolls(&mut self.rng);
            if let Some((prob, effect)) = balloon {
                let reduced = gear < prob;
                if reduced || effect == 1 {
                    let [pop_ms, cooldown_ms] = bank.balloon_lives.map(u64::from);
                    let deadline = |ms: u64| self.step.checked_add(ms.div_ceil(u64::from(TICK_MS)));
                    let (Some(pop_until), Some(balloon_ready)) =
                        (deadline(pop_ms), deadline(pop_ms + cooldown_ms))
                    else {
                        self.history.deadline_overflow = true;
                        return;
                    };
                    self.cars[j].pop_until = pop_until;
                    self.cars[j].balloon_ready = balloon_ready;
                    actions.push(Action::Balloon(j, reduced));
                }
                if reduced {
                    self.apply_hit(bank, field, c, actions, "small");
                    return;
                }
            }
        }
        if lockdown {
            self.phase(c, "countdown", bank.defs[item.name()].life("countdown"));
        } else {
            self.apply_hit(bank, field, c, actions, "hit");
        }
    }
    pub(super) fn hit(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        mut phase: &'static str,
    ) {
        let item = c.item;
        // Siren contact has already resolved protection and kart
        // resistance. A spin needs no additional accessory rolls.
        if item.skips_defense_rolls() || item.siren() {
            return self.apply_hit(bank, field, c, actions, phase);
        }
        let j = c.target;
        let b = bank.bonuses.get(&bank.karts[j]);
        if item == Item::AreaUfo {
            // Only the primary target rolls for the character bonus.
            if roll(&mut self.rng, 100) < bank.gear[j].lucci_ufo {
                phase = "bonus";
                self.awards += 1;
            }
            return self.apply_hit(bank, field, c, actions, phase);
        }
        if matches!(item, Item::WaterBomb | Item::PrisonBomb) {
            // The ordinary bomb already rolled resistance. Both variants
            // make one Water Angel draw for a nonzero kart, even without gear.
            if bank.karts[j] != 0 {
                let chance = roll(&mut self.rng, 100);
                if b.is_some_and(|b| b.applies("waterAngel", chance)) {
                    phase = "escape";
                }
            }
            return self.apply_hit(bank, field, c, actions, phase);
        }
        let (bonus_roll, gear) = impact_rolls(&mut self.rng);
        if item == Item::Ufo {
            let accessory = &bank.gear[j];
            // Headgear shortens both ordinary and bonus UFO drag. It does
            // not prevent the initial hit or replace the character reward.
            c.headband_pending = gear < accessory.headband;
            if bonus_roll < accessory.lucci_ufo {
                phase = "bonus";
                self.awards += 1;
            }
        }
        if item.allows_water_angel() && b.is_some_and(|b| b.applies("waterAngel", gear)) {
            phase = "escape";
        }
        self.apply_hit(bank, field, c, actions, phase);
    }
    pub(super) fn apply_hit(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        phase: &'static str,
    ) {
        let item = c.item;
        let d = &bank.defs[item.name()];
        let j = c.target;
        let target = &field[j];
        let b = bank.bonuses.get(&bank.karts[j]);
        let life = match phase {
            // The first update strictly past 1700 ms enters HeadBandAffect.
            "hit" | "bonus" if c.headband_pending => 1701,
            "small" => d.small_ms.unwrap_or(d.affect_ms),
            "escape" if matches!(item, Item::WaterBomb | Item::PrisonBomb) => d
                .duration
                .get("escape")
                .copied()
                .unwrap_or_else(|| d.affect_ms.min(600)),
            "escape" => d.affect_ms.min(600),
            "sub" | "bonus" => d.life(phase),
            _ => d.affect_ms,
        };
        if item == Item::TigerGhost {
            self.phase_at(c, phase, c.impact, life);
        } else {
            self.phase(c, phase, life);
        }
        if item.locks_slots() {
            let car = &mut self.cars[j];
            let (art, extra) = match item {
                // 72BDE5 registers Affect + Waiting. Postaffect schedules the
                // normal release, but is not part of the registered deadline.
                Item::Talisman => {
                    car.talisman = Some(Talisman::new(c.id, self.rng));
                    (LockArt::Talisman, d.life("waiting"))
                }
                Item::PumpkinBomb => (LockArt::Pumpkin, d.life("post")),
                _ => (LockArt::Freeze, d.life("post")),
            };
            car.lock_face = Some((art, self.now));
            car.slot_locks
                .enter(item, self.now, life.saturating_add(extra));
        }
        let expired = item == Item::Thunderbolt && c.end <= self.now;
        if target.parameters.contact_drag(item) {
            self.cars[j].contact_until = Some(c.end);
        } else if !expired && matches!(phase_impact(item, phase), Impact::Stun | Impact::Spin) {
            let remaining = c.end.saturating_sub(self.now);
            let Some(until) = self
                .step
                .checked_add(steps(item.hit_motion_ms(phase, remaining)))
            else {
                self.history.deadline_overflow = true;
                return;
            };
            self.cars[j].hit_until = until;
            c.impact_anchor = Some(target.anchor);
        }
        // Both magnets already resolve the recipient's reward on launch.
        if !item.magnet() {
            self.reward(j, target, b.and_then(|v| v.fired.get(item.recipient_key())));
        }
        self.emit(&field[c.owner], target, item, Outcome::Hit, Some(c.id));
        // An expired cast is not retained, so it cannot supply an impact index.
        if !expired {
            actions.push(Action::Impact(self.casts.len()));
        }
    }
}
