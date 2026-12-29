use super::*;

impl ItemState {
    /// Resolve simultaneous pickup claims before consuming any queued item.
    pub fn tick(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        mut sample: impl FnMut(usize, f64) -> Result<Point, &'static str>,
    ) -> Result<Vec<Action>, &'static str> {
        // Point-only fixtures use a straight course through the launch position.
        self.tick_story(bank, field, now, step, offset, |i, distance| {
            let [x, y, z] = if distance == 0. {
                field[i].pos
            } else {
                let [x, y, z] = sample(i, distance)?;
                [x, z, -y]
            };
            Ok([x, y, z, 0., 0., 1., 0., 1., 0.])
        })
    }

    pub fn tick_story(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        sample: impl FnMut(usize, f64) -> Result<[f64; 9], &'static str>,
    ) -> Result<Vec<Action>, &'static str> {
        self.tick_story_course(bank, field, now, step, offset, &mut Routes(sample))
    }

    pub fn tick_story_course(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        course: &mut dyn ItemCourse,
    ) -> Result<Vec<Action>, &'static str> {
        self.tick_items(bank, field, now, step, offset, course, false)
    }

    pub fn tick_on_course(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        course: &mut dyn ItemCourse,
    ) -> Result<Vec<Action>, &'static str> {
        self.tick_items(bank, field, now, step, offset, course, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_items(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        course: &mut dyn ItemCourse,
        room: bool,
    ) -> Result<Vec<Action>, &'static str> {
        let limit = if room { GRID_SEATS } else { STORY_SEATS };
        if field.len() != self.cars.len() || field.len() > limit {
            return Err("Invalid item field size");
        }
        let before_tick = self.clone();
        match self.tick_items_inner(bank, field, now, step, offset, course, room) {
            Ok(actions) => Ok(actions),
            Err(error) => {
                *self = before_tick;
                Err(error)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_items_inner(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        course: &mut dyn ItemCourse,
        room: bool,
    ) -> Result<Vec<Action>, &'static str> {
        let ordinary_room = room && bank.mode == ItemMode::Ordinary;
        // Special rooms also have an immediate deadline. Keep them distinct
        // from the story entry even when both make a prize usable at once.
        let room_deadline = room.then_some(if ordinary_room {
            item_usable_at(now)
        } else {
            0
        });
        if step < self.step {
            return Err("Item clock moved backwards");
        }
        self.history.deadline_overflow = false;
        self.history.invalid_area_size = false;
        let progress = course.progress_keys();
        // Grid comparison keys and pair responses have only eight entries.
        // Story races compare distances and use proximity contacts.
        if field.len() > GRID_SEATS && progress.is_some() {
            return Err("Grid progress supplied for a story fleet");
        }
        let keys = progress.as_ref().map(|rows| rows.as_slice());
        let (inputs, mut actions) =
            self.expire_and_pickup(bank, field, now, step, offset, room_deadline)?;
        let deferred = self.claim_and_launch(
            bank,
            field,
            course,
            ordinary_room,
            keys,
            inputs,
            &mut actions,
        )?;
        let queue = self.gift_distribution(field, deferred);
        self.emp_and_advance(bank, field, course, queue, &mut actions)?;
        self.guard_backfill(bank, field, &mut actions)?;
        Ok(actions)
    }

    fn expire_and_pickup(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        room_deadline: Option<u32>,
    ) -> Result<(LaunchInputs, Vec<Action>), &'static str> {
        // A driver may have escaped early, or the millisecond deadline may
        // fall inside this step. Release before processing input or new hits.
        for cast in &mut self.casts {
            if cast.is_anchored_hit() && (cast.phase == "escape" || cast.item == Item::Thunderbolt)
            {
                let life = cast.end.saturating_sub(cast.impact);
                let motion = cast.item.hit_motion_ms(cast.phase, life);
                if motion < life && cast.impact.checked_add(motion).is_some_and(|at| now >= at) {
                    self.cars[cast.target].hit_until = 0;
                    // Retiring the visual later must not release a newer hit.
                    cast.impact_anchor = None;
                } else if motion < life || (cast.item == Item::Thunderbolt && now < cast.end) {
                    // The last partial step can start before the motion deadline.
                    let until = &mut self.cars[cast.target].hit_until;
                    *until =
                        (*until).max(step.checked_add(1).ok_or("Item phase deadline overflow")?);
                }
            }
            if !cast.hit || cast.end > now {
                continue;
            }
            let car = &mut self.cars[cast.target];
            if cast.is_anchored_hit() {
                car.hit_until = 0;
            }
            // Detach before any new impacts, even if the next talisman was
            // launched earlier and is processed first in the cast queue.
            if car.talisman.is_some_and(|t| t.cast == cast.id) {
                car.talisman = None;
            }
            if !car.slot_locks.empty() {
                car.slot_locks.finish_cast(cast, bank, now);
            }
        }
        // Several desktop revisions can fall in one 16 ms interval. Continue its
        // sequence, reserving the grid's existing gate and contact prefix.
        self.offset = if self.step == step {
            offset.max(self.offset + self.events.len())
        } else {
            offset
        };
        self.now = now;
        self.step = step;
        self.events.clear();
        self.history
            .driver_actions
            .retain(|action| action.recent(now));
        self.history.events.retain(|cue| {
            cue.recent(now) && (cue.phase != "cloudScreen" || field[cue.target].active)
        });
        let launch = self
            .story_ai
            .as_mut()
            .and_then(|ai| ai.decide(now, field, &mut self.rng));
        let actions = Vec::new();
        // Item time can lead or lag the fixed step grid. Retire protections
        // on the item clock, clearing only the step deadlines they supplied.
        for s in &self.shields {
            if now >= s.end_ms && !s.item.persistent() {
                let car = &mut self.cars[s.owner];
                if s.item == Item::SirenShield {
                    if car.siren_shield_until == Some(s.until) {
                        car.siren_shield_until = None;
                    }
                } else if car.shield_until == s.until {
                    car.shield_until = 0;
                }
            }
        }
        self.shields.retain(|s| now < s.end_ms);
        // Rebuild overlapping windows, including a final partial step.
        // A step-only shield supplied independently keeps its own deadline.
        for s in &mut self.shields {
            if !s.item.persistent() {
                s.until = s
                    .until
                    .max(step.checked_add(1).ok_or("Item phase deadline overflow")?);
                let car = &mut self.cars[s.owner];
                if s.item == Item::SirenShield {
                    car.siren_shield_until = car.siren_shield_until.max(Some(s.until));
                } else {
                    car.shield_until = car.shield_until.max(s.until);
                }
            }
        }
        let mut contacted = [false; STORY_SEATS];
        let mut new_front = [false; STORY_SEATS];
        for (i, c) in self.cars.iter_mut().enumerate() {
            c.slot_locks.expire_deferred(now);
            self.capacity[i] = field[i].parameters.capacity.min(3) as u8;
            self.allies[i] = field.iter().enumerate().fold(0, |mask, (j, p)| {
                let allied = i == j || (p.team.is_some() && p.team == field[i].team);
                mask | (u16::from(allied) << j)
            });
            // Escape releases the slot immediately but still displays the blink.
            if !c.slot_locks.active() && c.hit_until <= step {
                c.lock_face = None;
            }
            if c.contact_until.is_some_and(|end| now >= end) {
                c.contact_until = None;
            }
            if c.hit_until <= step || !field[i].active {
                c.hit_until = 0;
            }
            if c.shield_until <= step {
                c.shield_until = 0;
            }
            if c.siren_shield_until.is_some_and(|until| until <= step) {
                c.siren_shield_until = None;
            }
        }
        self.resolve_pickups(
            bank,
            field,
            now,
            step,
            room_deadline,
            &mut contacted,
            &mut new_front,
        )?;
        Ok((
            LaunchInputs {
                launch,
                contacted,
                new_front,
            },
            actions,
        ))
    }

    fn emp_and_advance(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        course: &mut dyn ItemCourse,
        mut queue: Vec<Cast>,
        actions: &mut Vec<Action>,
    ) -> Result<(), &'static str> {
        let now = self.now;
        let sources = course.contact_sources();
        if field.len() > GRID_SEATS && sources.is_some() {
            return Err("Grid contacts supplied for a story fleet");
        }
        // Check the entire batch before advancing any projectile. The order of
        // the launchers in the grid must not change which UFO gets dispelled.
        let mut dispel = [false; STORY_SEATS];
        let mut affected = [false; STORY_SEATS];
        for cast in &queue {
            if cast.item == Item::Emp && !cast.hit && cast.impact <= now {
                dispel[cast.target] = queue
                    .iter()
                    .any(|ufo| ufo.target == cast.target && ufo.can_dispel(now));
            }
        }
        for mut cast in queue.drain(..) {
            let clear = dispel[cast.target];
            if cast.item == Item::Emp && !cast.hit && cast.impact <= now {
                // Only the first pulse that actually clears a UFO produces
                // an effect for this recipient. It grants no immunity.
                if !clear || affected[cast.target] {
                    continue;
                }
                affected[cast.target] = true;
            }
            if cast.item.barrier() && !cast.hit && now >= cast.impact {
                let d = &bank.defs[cast.item.name()];
                if let Some(sites) = course.barriers(cast.target, d.use_size, d.radius)? {
                    // One launch branches into independent posts. A failed
                    // road projection leaves no collision volume behind.
                    for pose in sites {
                        let mut post = cast.clone();
                        post.from = [pose[12], pose[14], -pose[13]];
                        post.banana_pose = Some(Box::new(pose));
                        self.advance_cast(bank, field, &mut post, actions, None, false);
                        if post.end > now {
                            self.casts.push(post);
                        }
                    }
                    continue;
                }
            }
            self.advance_cast(bank, field, &mut cast, actions, sources.as_ref(), clear);
            if !cast.hit || cast.end > now {
                self.casts.push(cast);
            }
        }
        Ok(())
    }

    fn guard_backfill(
        &mut self,
        bank: &ItemRules,
        field: &[Racer],
        actions: &mut Vec<Action>,
    ) -> Result<(), &'static str> {
        let now = self.now;
        // A shield may follow its attacker in the same update. Change the
        // display in place so earlier impact indices keep their meaning.
        let mut guards = Vec::new();
        for c in &mut self.casts {
            let protecting = (!c.hit && matches!(c.item, Item::Shield | Item::SuperShield))
                || (c.item == Item::SuperMagnet && c.phase == "shield");
            if protecting && !self.shields.iter().any(|s| s.cast == c.id) {
                c.hit = true;
                c.phase = "guard";
                c.impact = now;
                let Some(end) = now.checked_add(bank.defs[c.item.name()].life("guard")) else {
                    self.history.deadline_overflow = true;
                    return Err("Item phase deadline overflow");
                };
                c.end = end;
                if c.end > now {
                    guards.push((c.item, c.owner, c.id));
                }
            }
        }
        for (item, owner, id) in guards {
            self.signal_at(item, "guard", owner, owner, now, Some(id));
        }
        if let Some(def) = bank.defs.get("areaUfo") {
            self.area_ufo_contacts(def, field, actions)?;
        }
        // Only near the step limit can a pending flight outlive the clock.
        if self.history.deadline_overflow
            || (self.step > u64::MAX - steps(u32::MAX)
                && self
                    .casts
                    .iter()
                    .any(|c| !c.hit && self.flight_deadline(c).is_none()))
        {
            return Err("Item phase deadline overflow");
        }
        if self.history.invalid_area_size {
            return Err("Invalid item area size");
        }
        Ok(())
    }
}

mod launch;

struct LaunchInputs {
    launch: Option<story_ai::Launch>,
    contacted: [bool; STORY_SEATS],
    new_front: [bool; STORY_SEATS],
}
