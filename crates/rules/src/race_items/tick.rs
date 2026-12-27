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
        let pickup_usable_at = if ordinary_room {
            item_usable_at(now)
        } else {
            0
        };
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
                    *until = (*until).max(step + 1);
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
        let mut actions = Vec::new();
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
                s.until = s.until.max(step + 1);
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
            pickup_usable_at,
            &mut contacted,
            &mut new_front,
        )?;
        // Resolve magnet gifts after every driver has handled their input. A
        // recipient may spend an old item and free a slot in this same update.
        let mut magnet_rewards = Vec::new();
        let mut first_team_devil = None;
        for (i, car) in field.iter().enumerate() {
            let direct = launch.filter(|l| l.actor == i);
            let previous = [
                std::mem::take(&mut self.cars[i].aim),
                std::mem::take(&mut self.cars[i].secondary_aim),
            ];
            let held = self.cars[i].held_item.take();
            let Some(item) = direct.map(|l| l.item).or(held).or(self.cars[i].slot) else {
                continue;
            };
            if direct.is_none()
                && (!car.active || car.cancel || self.cars[i].blocks_use(step, item))
            {
                continue;
            }
            // Even a zero-delay pickup into an empty queue needs a fresh press.
            let pickup_blocks = match bank.mode {
                ItemMode::Ordinary => new_front[i],
                _ => contacted[i],
            };
            if direct.is_none()
                && held.is_none()
                && (!car.pressed || pickup_blocks || !self.cars[i].front_ready(now))
            {
                continue;
            }
            // Failed booster presses leave the front item and its rewards untouched.
            if direct.is_none() && item.booster() && !car.booster_ready {
                continue;
            }
            // These conversions have resources and an aiming handler, but
            // the ordinary room's front-slot action only consumes them.
            if ordinary_room
                && direct.is_none()
                && held.is_none()
                && matches!(item, Item::CokeRocket | Item::CokeRocketWorldCup)
            {
                self.cars[i].pop();
                self.emit(car, car, item, Outcome::Miss, None);
                continue;
            }
            let bonus = bank.bonuses.get(&bank.karts[i]);
            let mut targets = Vec::new();
            let manual = direct.is_none() && item.aimed();
            if manual {
                let paired = if held.is_some() {
                    !previous[1].idle()
                } else {
                    rocket::double_launch(item, bonus)
                };
                let count = if paired { 2 } else { 1 };
                let mut aims = previous;
                // A tap samples once. Releasing a held item uses the saved locks.
                // Each reticle reserves its candidate even while only tracking it.
                if car.held || held.is_none() {
                    for shot in 0..count {
                        aims[shot] = aim_at(item, car, field, previous[shot], aims[1 - shot]);
                    }
                }
                if held.is_none() {
                    self.cars[i].pop();
                }
                if car.held {
                    if held.is_none() {
                        self.signal(item, "aiming", i, i);
                    }
                    for shot in 0..count {
                        let next = aims[shot].candidate();
                        if next.is_some() && next != previous[shot].candidate() {
                            self.signal(item, "inrange", i, i);
                        }
                    }
                    self.cars[i].held_item = Some(item);
                    [self.cars[i].aim, self.cars[i].secondary_aim] = aims;
                    continue;
                }
                targets.extend(aims[..count].iter().map(|aim| aim.release(field)));
                if targets.contains(&None)
                    && !self
                        .history
                        .events
                        .iter()
                        .any(|c| c.phase == "misfire" && c.owner == i)
                {
                    self.signal(item, "misfire", i, i);
                }
                if targets.iter().any(Option::is_some) {
                    self.signal(item, "ontarget", i, i);
                }
                self.doubles += u32::from(paired && !targets.contains(&None));
            } else if item == Item::Thunderbolt {
                targets.extend(self.lightning_targets(field, i, keys).into_iter().map(Some));
            } else if let Some(j) = direct
                .map(|l| l.target)
                .or_else(|| self.automatic_target(item, i, field, keys))
            {
                targets.push(Some(j));
            }
            // This press commits a use even if automatic targeting failed.
            // Record it once, before target fan-out. Passive conversions never
            // pass through this input path.
            if ordinary_room
                && bank.explicit_fly_actions
                && direct.is_none()
                && DriverAction::covers(item)
            {
                self.history.action_serial += 1;
                if self.history.driver_actions.len() == MAX_DRIVER_ACTIONS {
                    self.history.driver_actions.remove(0);
                }
                self.history.driver_actions.push(DriverAction {
                    serial: self.history.action_serial,
                    time: now,
                    slot: i,
                    item,
                    request: DriverRequest::Throw,
                });
            }
            if targets.is_empty() {
                self.cars[i].pop();
                self.emit(car, car, item, Outcome::Miss, None);
                continue;
            }
            let route = item.destination(
                i,
                field,
                bank.defs.get(item.name()).map_or(0., |d| d.use_size),
            )?;
            let destination = route
                .map(|(owner, ahead)| course.ahead(owner, ahead))
                .transpose()?;
            // Story launches bypass the slot, aim cues and kart rewards.
            if direct.is_none() {
                if !manual {
                    self.cars[i].pop();
                }
                // Keep the existing draw for uses unrelated to paired rockets.
                if !matches!(item, Item::Rocket | Item::GoldRocket | Item::FoxTailRocket)
                    && targets.iter().any(Option::is_some)
                {
                    roll(&mut self.rng, 100);
                }
                let gift = bonus.and_then(|b| b.firing.get(item.name()));
                if item.magnet() {
                    if let Some(entry) = gift {
                        magnet_rewards.push((car.slot, i, entry));
                    }
                } else {
                    self.reward(i, car, gift);
                }
            }
            if item.booster() {
                let id = self.emit(car, car, item, Outcome::Cast, None);
                self.signal_at(item, "use", i, i, now, Some(id));
                actions.push(if item == Item::AnimalBooster {
                    Action::AnimalBoost(i, car.parameters.animal_ms)
                } else {
                    Action::Boost(i, car.parameters.boost_ms)
                });
                continue;
            }
            let d = bank
                .defs
                .get(item.name())
                .ok_or("Missing active item definition")?;
            if !d.radius.is_finite() || !d.blast.is_finite() {
                return Err("Invalid item area size");
            }
            if item == Item::SuperShield {
                actions.push(Action::SuperShieldBoost(i, 3000));
            } else if item.siren() {
                // The boost starts on press. The shield variant's 200 ms
                // launch contributes to contact time only.
                let life = if item == Item::Siren { 3000 } else { 2000 };
                actions.push(Action::SirenBoost(i, life));
            }
            if matches!(item, Item::Devil | Item::NewDevil | Item::SlotLock) {
                if item != Item::SlotLock && car.team.is_some() {
                    first_team_devil.get_or_insert(self.casts.len());
                }
                self.launch_interference(field, i, item, d);
                continue;
            }
            // Each valid trap has an independent lifetime. A failed road
            // projection removes only that site, not the entire spread.
            let sites = if item.placed_mine() || item == Item::WaterMine || item.projected_trap() {
                course.traps(i, car, item)?
            } else {
                None
            };
            if item.allies() {
                targets.clear();
                for (k, recipient) in field.iter().enumerate() {
                    if recipient.active && !car.opponent(recipient) {
                        targets.push(Some(k));
                    }
                }
            } else if let Some(sites) = sites.as_ref() {
                targets.resize(sites.len(), targets[0]);
            }
            // A pulse is one use. Only actual rescues publish recipient hits.
            let pulse = (item == Item::Emp).then(|| self.emit(car, car, item, Outcome::Cast, None));
            for (shot, k) in targets.into_iter().enumerate() {
                let Some(k) = k else {
                    self.emit(car, car, item, Outcome::Miss, None);
                    continue;
                };
                let site = sites.as_ref().map(|sites| sites[shot]);
                let cloud = item.cloud().then(|| course.cloud_frame(i)).transpose()?;
                let dest = if let Some([x, y, z, ..]) = cloud {
                    Some([x, -z, y])
                } else if let Some(site) = site {
                    Some(site.point)
                } else if item.ground() && !item.barrier() {
                    Some(rear(car))
                } else {
                    destination
                };
                let id =
                    pulse.unwrap_or_else(|| self.emit(car, &field[k], item, Outcome::Cast, None));
                let start = now;
                let impact = start
                    .checked_add(d.use_ms)
                    .ok_or("Item phase deadline overflow")?;
                if item.defense() || item == Item::SirenShield || item == Item::SuperMagnet {
                    // Angel and gold shield spawn the recipient's Affect
                    // immediately, in parallel with the caster's Use.
                    let owner = if item.persistent() { k } else { i };
                    let life = if item == Item::SuperMagnet {
                        d.life("shield")
                    } else if item.persistent() {
                        d.affect_ms
                    } else {
                        d.use_ms
                            .checked_add(d.affect_ms.max(d.life("siren")))
                            .ok_or("Item phase deadline overflow")?
                    };
                    let until = step + steps(life);
                    self.shields.push(Protection {
                        item,
                        owner,
                        cast: id,
                        until,
                        end_ms: now
                            .checked_add(life)
                            .ok_or("Item phase deadline overflow")?,
                    });
                    if item == Item::SirenShield {
                        self.cars[i].siren_shield_until =
                            self.cars[i].siren_shield_until.max(Some(until));
                    } else if !item.persistent() {
                        self.cars[i].shield_until = self.cars[i].shield_until.max(until);
                    }
                }
                let flight = item
                    .flight()
                    .map(|kind| {
                        ItemFlightState::new(kind, start.into(), d.use_ms.into(), car.anchor, dest)
                    })
                    .transpose()?;
                let from = dest
                    .filter(|_| item.bomb() || item.ground())
                    .map_or(car.pos, |[x, y, z]| [x, z, -y]);
                let mut cast = Cast {
                    id,
                    owner: i,
                    // Keep the selected racer through Use. Its position can
                    // change before the three barricade sites are sampled.
                    target: route.filter(|_| item.barrier()).map_or(k, |r| r.0),
                    from,
                    cloud: cloud
                        .map(|frame| Cloud::new(frame, field.len()))
                        .transpose()?
                        .map(Box::new),
                    banana_pose: site.and_then(|s| s.fixed).map(Box::new),
                    // Only room sites can be triggered by their owner. Count
                    // the large banana's grace from the authored Set boundary.
                    owner_trigger_at: site
                        .map(|_| {
                            impact
                                .checked_add(if item == Item::BigBanana { 1000 } else { 0 })
                                .ok_or("Item phase deadline overflow")
                        })
                        .transpose()?,
                    mine_up: match site {
                        // Force zones only check distance, even on an inverted surface.
                        Some(_) if item == Item::ForceZone => None,
                        Some(s) if item.placed_mine() || s.fixed.is_some() => Some(s.normal),
                        None if item.placed_mine() => {
                            Some(std::array::from_fn(|a| car.anchor[8 + a]))
                        }
                        _ => None,
                    },
                    mine_launch: site
                        .and_then(|s| s.launch)
                        .map(|launch| Box::new(MineMotion::new(launch, &car.anchor, id))),
                    start,
                    impact,
                    end: impact
                        .checked_add(d.affect_ms)
                        .ok_or("Item phase deadline overflow")?,
                    item,
                    phase: "hit",
                    hit: false,
                    flight,
                    warned: false,
                    headband_pending: false,
                    // An area effect has one launch shared by all targets.
                    launched: shot != 0 && !manual,
                    contacts: 0,
                    siren_guarded: 0,
                    impact_anchor: None,
                };
                if item.persistent()
                    || matches!(item, Item::Thunderbolt | Item::Scanning | Item::Emp)
                {
                    // The caster's Use runs alongside the recipients' effects.
                    // Keep a single launch even when an ally precedes the caster.
                    cast.launched = true;
                    cast.impact = start;
                    if shot == 0 {
                        self.casts.push(Cast {
                            target: i,
                            phase: "use",
                            launched: false,
                            hit: true,
                            end: impact,
                            ..cast.clone()
                        });
                    }
                }
                // The gold magnet's consumable shield is independent of the
                // beam. They share a launch ID but can end at different times.
                let shield_end = start
                    .checked_add(d.life("shield"))
                    .ok_or("Item phase deadline overflow")?;
                let protection =
                    (item == Item::SuperMagnet && d.life("shield") > 0).then(|| Cast {
                        target: i,
                        hit: true,
                        launched: true,
                        phase: "shield",
                        impact: start,
                        end: shield_end,
                        ..cast.clone()
                    });
                self.casts.push(cast);
                if let Some(protection) = protection {
                    self.signal_at(item, "shield", i, i, start, Some(id));
                    self.casts.push(protection);
                }
                if item.magnet() {
                    if let Some(entry) = bank
                        .bonuses
                        .get(&bank.karts[k])
                        .and_then(|b| b.fired.get(item.name()))
                    {
                        magnet_rewards.push((car.slot, k, entry));
                    }
                }
            }
        }
        // Resolve simultaneous launches by stable seat, firing gift before
        // recipient gift. Still before impacts, with no retry for a full slot.
        magnet_rewards.sort_by_key(|&(seat, _, _)| seat);
        for (_, who, entry) in magnet_rewards {
            self.reward(who, &field[who], Some(entry));
        }
        let mut queue = std::mem::take(&mut self.casts);
        if let Some(first) = first_team_devil {
            self.select_devil_recipients(field, &mut queue, first);
        }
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
                        self.advance_cast(bank, field, &mut post, &mut actions, None, false);
                        if post.end > now {
                            self.casts.push(post);
                        }
                    }
                    continue;
                }
            }
            self.advance_cast(
                bank,
                field,
                &mut cast,
                &mut actions,
                sources.as_ref(),
                clear,
            );
            if !cast.hit || cast.end > now {
                self.casts.push(cast);
            }
        }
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
            self.area_ufo_contacts(def, field, &mut actions)?;
        }
        if self.history.deadline_overflow {
            return Err("Item phase deadline overflow");
        }
        if self.history.invalid_area_size {
            return Err("Invalid item area size");
        }
        Ok(actions)
    }
}
