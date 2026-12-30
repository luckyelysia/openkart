use super::*;

struct ContactProtection {
    shield: bool,
    immune: bool,
    normal_shield: bool,
}

impl ItemState {
    pub(super) fn contact(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        sources: Option<&[u8; 8]>,
    ) {
        let item = c.item;
        let d = &bank.defs[item.name()];
        let owner = &field[c.owner];
        let pairs = sources.filter(|_| item.siren());
        let center = if item.siren() { owner.pos } else { c.from };
        let radius = if item.siren() {
            2.5
        } else if matches!(c.phase, "active" | "explode") {
            d.blast
        } else {
            d.radius
        };
        let protect_owner =
            item.ground() && c.phase == "set" && c.owner_trigger_at.is_none_or(|at| self.now < at);
        for (k, p) in field.iter().enumerate() {
            let guarded = pairs.is_some()
                && (self.cars[k].special_shield_until > self.step
                    || self.cars[k].shield_until > self.step
                    || self
                        .shields
                        .iter()
                        .any(|s| s.owner == k && s.item.persistent()));
            if !guarded {
                c.siren_guarded &= !(1 << k);
            }
            if !p.active
                || (p.parameters.contact_drag(item)
                    && self.cars[k].contact_until.is_some())
                || (protect_owner && k == c.owner)
                || (c.contacts | c.siren_guarded) & (1 << k) != 0
                || (item.siren() && !owner.opponent(p))
                || match pairs {
                    Some(rows) => rows[k] & (1 << c.owner) == 0 || self.cars[k].hit_until > self.step,
                    None if item.bomb() || item.timer() || item.barrier() || item.projected_trap() => {
                        !geometry::in_item_radius(p.pos, center, radius)
                    }
                    None => diff(p.pos, center) > radius * radius,
                }
                // AE5996 comiss / jbe rejects equality and unordered results.
                || c.mine_up.is_some_and(|up| {
                    let dot = (0..3).map(|a| up[a] as f32 * p.anchor[8 + a] as f32).sum::<f32>();
                    dot.partial_cmp(&0.5) != Some(std::cmp::Ordering::Greater)
                })
            {
                continue;
            }
            if guarded {
                c.siren_guarded |= 1 << k;
            } else {
                c.contacts |= 1 << k;
            }
            let mut hit = c.clone();
            hit.hit = true;
            hit.target = k;
            let secondary = item.lockdown() && k != c.target;
            if secondary && k == c.owner {
                // The launcher gets shield feedback once per pulse, before
                // any defense rolls, shield consumption or impact rewards.
                self.emit(owner, p, item, Outcome::Blocked, Some(c.id));
                self.phase(&mut hit, "empIgnore", d.life("empIgnore"));
            } else if self.resolve_hit(
                bank,
                field,
                &mut hit,
                actions,
                if secondary { "sub" } else { "hit" },
            ) {
                // Spin suppresses pair responses until recovery. A kart
                // resistance retains its independent per-cast latch.
                if pairs.is_some() {
                    c.contacts &= !(1 << k);
                }
            }
            if hit.end > self.now {
                self.casts.push(hit);
            }
            if item.barrier() && c.phase == "active" {
                // Both a shield and a hit retire just this post.
                self.phase(c, "disappear", d.life("disappear"));
                break;
            }
            if item.ground() && c.phase == "set" {
                c.end = self.now;
                break;
            }
        }
    }
    // A successful siren contact can repeat after recovery. A resisted
    // contact stays latched to this cast.
    pub(super) fn resolve_hit(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        phase: &'static str,
    ) -> bool {
        if self.blocked(field, c, bank) {
            return false;
        }
        self.hit(bank, field, c, actions, phase);
        true
    }

    pub(super) fn lockdown_special(
        &mut self,
        field: &[Racer],
        c: &mut Cast,
        d: &Definition,
        emp: bool,
    ) {
        let phase = if emp { "empSpecial" } else { "rocketSpecial" };
        self.emit(
            &field[c.owner],
            &field[c.target],
            c.item,
            Outcome::Blocked,
            Some(c.id),
        );
        self.phase(c, phase, d.life(phase));
    }

    fn pet_guard(&mut self, field: &[Racer], c: &mut Cast, bank: &ItemRules, guard: Item) {
        self.emit(
            &field[c.owner],
            &field[c.target],
            c.item,
            Outcome::Blocked,
            Some(c.id),
        );
        let life = bank.defs.get(guard.name()).map_or(0, |d| d.life("guard"));
        self.phase(c, "guard", life.max(500));
    }

    fn contact_protection(&self, c: &Cast) -> ContactProtection {
        let item = c.item;
        let inv = &self.cars[c.target];
        let shield_until = if item.siren() {
            inv.shield_until
        } else {
            inv.shield_expiry()
        };
        // UFOs bypass the ordinary protection list.
        // Other contacts visit the receiver's protections in registration order.
        let first = self
            .shields
            .iter()
            .find(|s| s.owner == c.target && !(item.siren() && s.item == Item::SirenShield));
        let persistent = first.is_some_and(|s| s.item.persistent());
        let ufo = matches!(item, Item::Ufo | Item::AreaUfo);
        let shield = shield_blocks(shield_until, self.step) && !ufo && !persistent;
        let immune = if ufo {
            inv.special_shield_until > self.step
        } else {
            persistent
                || ((item.siren() || item.placed_mine()) && inv.special_shield_until > self.step)
        };
        ContactProtection {
            shield,
            immune,
            normal_shield: shield && first.is_some_and(|s| s.item == Item::Shield),
        }
    }

    pub(super) fn blocked(&mut self, field: &[Racer], c: &mut Cast, bank: &ItemRules) -> bool {
        let item = c.item;
        let target = &field[c.target];
        if item.lockdown() && target.active && self.cars[c.target].special_shield_until > self.step
        {
            self.lockdown_special(field, c, &bank.defs[item.name()], c.phase == "set");
            return true;
        }
        let inv = self.cars[c.target];
        let kart = bank.karts[c.target];
        let bonus = bank.bonuses.get(&kart);
        let ContactProtection {
            shield,
            immune,
            normal_shield,
        } = self.contact_protection(c);
        let protected = shield || immune;
        let gear = bank.gear[c.target];
        let defense = match item {
            // The area stays live. The recipient gets a separate shield contact.
            Item::WaterBomb => Some((gear.pet_water_bomb, Item::Shield)),
            Item::SnowBomb => Some((gear.pet_snow_bomb, Item::Shield)),
            Item::WaterFly => Some((gear.pet_water_fly, item)),
            _ => None,
        };
        // Enabled contact checks draw for any nonzero kart ID,
        // including those without a matching equipment row.
        let trap_roll = |rng: &mut u32, key: &str| {
            kart != 0 && {
                let value = roll(rng, 100);
                bonus.is_some_and(|b| b.applies(key, value))
            }
        };
        let kart_resists =
            |rng: &mut u32| bonus.is_some_and(|b| b.resists(item.name(), roll(rng, 100)));
        // Prison bombs bypass ordinary water bomb resistance, but still
        // check water angel on a hit. Protected water attacks skip draws.
        let resist = if matches!(
            item,
            Item::Rocket | Item::CokeRocket | Item::CokeRocketWorldCup
        ) {
            let pet = gear.pet_rocket.filter(|_| target.active);
            match rocket::block(bonus, pet, protected, &mut self.rng) {
                Some(rocket::Block::Kart) => true,
                Some(rocket::Block::Pet) => {
                    self.pet_guard(field, c, bank, item);
                    return true;
                }
                None => false,
            }
        } else if item.skips_defense_rolls()
            || matches!(item, Item::PrisonBomb | Item::AreaUfo)
            || (protected && item.allows_water_angel())
        {
            false
        } else if let Some((chance, guard)) = defense {
            if target.active && chance.is_some_and(|p| roll(&mut self.rng, 100) < p) {
                // Resolve the original shield first. The pet supplies the
                // contact phase, without adding another block or another roll.
                let after_shield =
                    item == Item::SnowBomb && normal_shield && gear.snow_pet_after_shield;
                if after_shield {
                    self.consume_shield(c.target);
                }
                if !protected || after_shield {
                    self.pet_guard(field, c, bank, guard);
                    return true;
                }
                false
            } else {
                if item == Item::WaterBomb {
                    trap_roll(&mut self.rng, "onlyWaterBomb")
                } else {
                    kart_resists(&mut self.rng) && !protected
                }
            }
        } else if item.siren() {
            // Existing protection bypasses the kart roll and isn't consumed.
            !protected
                && bank.mode != ItemMode::DeathMatchTeam
                && (item == Item::SirenShield || bank.siren_kart_roll)
                && trap_roll(&mut self.rng, "siren")
        } else if item == Item::Banana {
            trap_roll(&mut self.rng, "banana")
        } else if item == Item::ForceZone {
            // The kart first qualifies for a character bonus. Without a
            // bonus, ordinary resistance is a separate kart roll.
            let award = trap_roll(&mut self.rng, "eatForceZone")
                && !gear.zero_character_id
                && roll(&mut self.rng, 100) < gear.lucci_force_zone;
            let eats = award || trap_roll(&mut self.rng, "forceZone");
            self.awards += u32::from(award);
            if eats {
                self.emit(&field[c.owner], target, item, Outcome::Blocked, Some(c.id));
                if protected {
                    if shield && !immune {
                        self.consume_shield(c.target);
                    }
                    // Only the shield object shows its success. The thrown
                    // zone retires without a second guard or eating effect.
                    c.end = self.now;
                } else {
                    let phase = if award { "eatBonus" } else { "eat" };
                    self.phase(c, phase, bank.defs[item.name()].life(phase));
                }
                return true;
            }
            false
        } else if item.placed_mine() {
            if shield && !immune {
                self.consume_shield(c.target);
            }
            if let Some(phase) =
                bonus.and_then(|b| b.eat_mine(item, bank.gear[c.target], &mut self.rng))
            {
                self.emit(&field[c.owner], target, item, Outcome::Blocked, Some(c.id));
                // Protection retires the mine without showing the eating
                // effect. The character reward still counts on this contact.
                self.awards += u32::from(phase == "eatBonus");
                if protected {
                    c.end = self.now;
                } else {
                    self.phase(c, phase, bank.defs[item.name()].life(phase));
                }
                return true;
            }
            false
        } else {
            kart_resists(&mut self.rng)
        };
        let outcome = if !target.active {
            Outcome::Miss
        } else if immune || shield || resist {
            Outcome::Blocked
        } else if inv.hit_until > self.step || (item == Item::Talisman && inv.talisman.is_some()) {
            // 72C549 checks the attached talisman independently of hit motion.
            Outcome::Miss
        } else {
            return false;
        };
        self.emit(&field[c.owner], target, item, outcome, Some(c.id));
        if outcome == Outcome::Blocked {
            // A banana checks protection before kart resistance. Both can
            // succeed, but only an unprotected eater gets the eating effect.
            if item == Item::Banana && resist {
                self.reward(
                    c.target,
                    target,
                    bonus.and_then(|b| b.fired.get(item.name())),
                );
                if protected {
                    if shield && !immune {
                        self.consume_shield(c.target);
                    }
                    c.end = self.now;
                } else {
                    self.phase(c, "eat", bank.defs[item.name()].life("eat"));
                }
                return true;
            }
            if shield && !immune && !resist && !item.siren() && !item.placed_mine() {
                self.consume_shield(c.target);
            }
            let d = &bank.defs[item.name()];
            let phase = if item.lockdown() && c.phase == "set" {
                if shield {
                    "empShield"
                } else {
                    "empIgnore"
                }
            } else if d.life("special") > 0 && (immune || resist || d.life("guard") == 0) {
                "special"
            } else {
                "guard"
            };
            let life = d.life(phase);
            self.phase(
                c,
                phase,
                if item == Item::AreaUfo {
                    life
                } else {
                    life.max(500)
                },
            );
        } else {
            c.end = self.now;
        }
        true
    }
}

#[test]
fn placed_mine_requires_strict_up_alignment_after_nan() -> Result<(), String> {
    use super::test_fixtures::{field, fixed_destination, racer, test_rules};

    let rules = test_rules(Item::Mine);
    let mut cars = field();
    let mut game = ItemState::new(3, 0, 42);
    game.cars[1].slot = Some(Item::Mine);
    cars[1].pressed = true;
    game.tick(&rules, &cars, 0, 0, 0, fixed_destination)?;
    cars[1].pressed = false;
    cars[0] = racer(0, -2.);
    for (step, dot) in [(94, f64::NAN), (95, 0.5_f64.next_up())] {
        cars[0].anchor[10] = dot;
        let now = step * TICK_MS;
        let actions = game.tick(&rules, &cars, now, step.into(), 0, fixed_destination)?;
        assert!(actions.is_empty());
    }
    cars[0].anchor[10] = f64::from(0.5_f32.next_up());
    let actions = game.tick(&rules, &cars, 1536, 96, 0, fixed_destination)?;
    assert!(matches!(actions.as_slice(), [Action::Impact(_)]));
    Ok(())
}
