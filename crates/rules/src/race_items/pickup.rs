use super::*;

impl ItemState {
    /// Install an authored prize per cube, in placement order.
    pub fn assign_fixed_prizes(&mut self, prizes: &[Item]) -> Result<(), &'static str> {
        if prizes.len() != self.ready.len() {
            return Err("Invalid fixed prize count");
        }
        self.pending_story_cube = None;
        self.story_prizes = prizes.to_vec();
        self.exact_mission_prizes = false;
        Ok(())
    }

    /// Some missions assign one final prize to each cube at stage setup.
    /// It belongs to the cube, regardless of pickup order, rank or cooldown.
    pub fn assign_story_prizes(&mut self, pool: &[Item]) {
        self.pending_story_cube = None;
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
        self.grant_grid_openings(rules, &[]);
    }

    pub fn grant_grid_openings(&mut self, rules: &ItemRules, drivers: &[ItemParameters]) {
        if self.opening_given {
            return;
        }
        for (i, (car, kart)) in self.cars.iter_mut().zip(&rules.karts).enumerate() {
            if let Some(driver) = drivers.get(i) {
                if let Some((item, uid)) = driver.opening {
                    // The grant is attempted once, even if inventory is full.
                    self.opening_given = true;
                    car.insert_instance(item, driver.capacity, 0, uid);
                    continue;
                }
            }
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
        // The player's slot requests the box before it checks NPC contacts.
        let player = self.story_player(field, room_deadline);
        // Only story fleets with a single inventory use staged delivery.
        // AI requests have already run. Confirm the previous claim even if
        // the new observation is in the same physics step, then allow a new one.
        let staged = player.is_some()
            && self.story_ai.is_some()
            && field.len() > 1
            && field[1..].iter().all(|car| car.parameters.capacity == 0);
        if staged {
            if let Some(j) = self.pending_story_cube.take() {
                self.grant_cube(bank, field, 0, j, None, &mut new_front[0])?;
            }
        }
        // Ordinary grids check each available cube independently. A claim
        // takes that cube out of play, not its driver out of the contact pass.
        let independent = room_deadline.is_some() && bank.ordinary_p3563;
        for (j, b) in bank.cubes.iter().enumerate() {
            if self.ready[j] > step {
                continue;
            }
            let winner = field
                .iter()
                .enumerate()
                .filter(|(i, p)| p.active && (independent || !contacted[*i]))
                .map(|(i, p)| (i, diff(p.pos, *b)))
                .filter(|(_, d)| *d <= bank.radius.powi(2))
                .min_by(|(i, a), (k, b)| {
                    (player == Some(*k))
                        .cmp(&(player == Some(*i)))
                        .then_with(|| a.total_cmp(b))
                        .then_with(|| field[*i].slot.cmp(&field[*k].slot))
                });
            if let Some((i, _)) = winner {
                let prize = if staged && player == Some(i) {
                    self.pending_story_cube = Some(j);
                    None
                } else {
                    self.grant_cube(bank, field, i, j, room_deadline, &mut new_front[i])?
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

    fn story_player(&self, field: &[Racer], room_deadline: Option<u32>) -> Option<usize> {
        (room_deadline.is_none()
            && self.exact_mission_prizes
            && field.first().is_some_and(|car| car.slot == 0))
        .then_some(0)
    }

    fn grant_cube(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        i: usize,
        j: usize,
        room_deadline: Option<u32>,
        new_front: &mut bool,
    ) -> Result<Option<Item>, &'static str> {
        // Advance the story stream before checking capacity, including on rejection.
        let contact_draw = (self.story_player(field, room_deadline) == Some(i))
            .then(|| story_ai::story_roll(&mut self.rng, 100));
        let car = &field[i];
        let capacity = car.parameters.capacity;
        let Some(index) = self.cars[i].next_slot(capacity) else {
            return Ok(None);
        };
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
        *new_front |= index == 0;
        self.emit(car, car, item, Outcome::Pickup(j as u32), None);
        Ok(Some(item))
    }
}
