use super::*;

impl ItemState {
    /// Install an authored prize per cube, in placement order.
    pub fn assign_fixed_prizes(&mut self, prizes: &[Item]) -> Result<(), &'static str> {
        if prizes.len() != self.ready.len() {
            return Err("Invalid fixed prize count");
        }
        self.story_prizes = prizes.to_vec();
        self.exact_mission_prizes = false;
        Ok(())
    }

    /// Some missions assign one final prize to each cube at stage setup.
    /// It belongs to the cube, regardless of pickup order, rank or cooldown.
    pub fn assign_story_prizes(&mut self, pool: &[Item]) {
        self.story_prizes.clear();
        self.exact_mission_prizes = !pool.is_empty();
        if !pool.is_empty() {
            for _ in &self.ready {
                let index = story_ai::story_roll(&mut self.rng, pool.len() as u32);
                self.story_prizes.push(pool[index as usize]);
            }
        }
    }

    /// The first countdown number grants one item per eligible driver.
    /// Keep the latch in checkpoint state, including after a slot is used.
    pub fn grant_opening_items(&mut self, rules: &ItemRules) {
        if self.opening_given {
            return;
        }
        for (car, kart) in self.cars.iter_mut().zip(&rules.karts) {
            let Some(bonus) = rules.bonuses.get(kart) else {
                continue;
            };
            if !bonus.opening.is_empty() && car.count() == 0 {
                let index = roll(&mut self.rng, bonus.opening.len() as u32);
                car.insert(bonus.opening[index as usize], 1, 0);
                self.opening_given = true;
            }
        }
    }

    pub(super) fn resolve_pickups(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        room_deadline: Option<u32>,
        contacted: &mut [bool; STORY_SEATS],
        new_front: &mut [bool; STORY_SEATS],
    ) -> Result<(), &'static str> {
        // Story registers the player first. Once in range, that claim survives
        // later NPC contacts. Keep the normal distance tie-break among NPCs.
        let player_first = room_deadline.is_none() && self.exact_mission_prizes;
        let player_claim = |i: usize| player_first && i == 0 && field[i].slot == 0;
        for (j, b) in bank.cubes.iter().enumerate() {
            if self.ready[j] > step {
                continue;
            }
            let winner = field
                .iter()
                .enumerate()
                .filter(|(i, p)| !contacted[*i] && p.active)
                .map(|(i, p)| (i, diff(p.pos, *b)))
                .filter(|(_, d)| *d <= bank.radius.powi(2))
                .min_by(|(i, a), (k, b)| {
                    player_claim(*k)
                        .cmp(&player_claim(*i))
                        .then_with(|| a.total_cmp(b))
                        .then_with(|| field[*i].slot.cmp(&field[*k].slot))
                });
            if let Some((i, _)) = winner {
                // A queued story contact advances the stage stream before the
                // slot check. The assigned prize itself needs no conversion.
                let contact_draw =
                    player_claim(i).then(|| story_ai::story_roll(&mut self.rng, 100));
                let car = &field[i];
                let capacity = car.parameters.capacity;
                let prize = if let Some(index) = self.cars[i].next_slot(capacity) {
                    // Mission boxes carry the final item. Keep the contact draw,
                    // but only apply kart conversions to ordinary and lesson prizes.
                    let fixed = self.story_prizes.get(j);
                    let (name, chance) = match fixed {
                        Some(prize) => (
                            prize.name(),
                            contact_draw.unwrap_or_else(|| roll(&mut self.rng, 100)),
                        ),
                        None => bank.draws.choose(&mut self.rng, field, car),
                    };
                    let selected = bank
                        .bonuses
                        .get(&bank.karts[i])
                        .filter(|_| !self.exact_mission_prizes || fixed.is_none())
                        .map_or_else(|| name.to_owned(), |b| b.convert(name, chance));
                    let item = Item::parse(&selected).ok_or("Unknown drawn item")?;
                    self.cars[i].insert(item, capacity, room_deadline.unwrap_or_default());
                    new_front[i] = index == 0;
                    self.emit(car, car, item, Outcome::Pickup(j as u32), None);
                    Some(item)
                } else {
                    None
                };
                contacted[i] = true;
                self.ready[j] = step
                    .checked_add(steps(bank.cube_ms))
                    .ok_or("Item phase deadline overflow")?;
                self.signal_at(prize, "eaten", i, i, now, None);
            }
        }
        Ok(())
    }
}
