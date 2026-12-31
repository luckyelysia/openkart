use super::*;

pub(super) struct DeferredLaunches<'a> {
    magnet_rewards: Vec<(u8, usize, &'a (String, u32))>,
    first_team_devil: Option<usize>,
}

fn gold_rocket(item: Item) -> bool {
    use Item::*;
    matches!(
        item,
        GoldRocket | CandyRocket | DinoEggRocket | FoxTailRocket
    )
}

// The ordinary and gold rocket families request different failure clips.
// Keep the existing shared gate for unclassified and legacy samples.
fn distinct_miss_samples(previous: Option<Item>, current: Item) -> bool {
    previous.is_some_and(|last| {
        (last == Item::Rocket && gold_rocket(current))
            || (gold_rocket(last) && current == Item::Rocket)
    })
}

impl ItemState {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn claim_and_launch<'a>(
        &mut self,
        bank: &'a ItemRules,
        field: &[Racer],
        course: &mut dyn ItemCourse,
        ordinary_room: bool,
        keys: Option<&[ProgressKeys]>,
        inputs: LaunchInputs,
        actions: &mut Vec<Action>,
    ) -> Result<DeferredLaunches<'a>, &'static str> {
        let now = self.now;
        let step = self.step;
        let LaunchInputs {
            launch,
            contacted,
            new_front,
        } = inputs;
        // Resolve magnet gifts after every driver has handled their input. A
        // recipient may spend an old item and free a slot in this same update.
        let mut magnet_rewards = Vec::new();
        let mut first_team_devil = None;
        let ordinary_p3563 = ordinary_room && bank.ordinary_p3563;
        let mut seats = field.iter().enumerate();
        let mut next_press = None;
        while let Some((i, car)) = next_press.take().or_else(|| seats.next()) {
            let direct = launch.filter(|l| l.actor == i);
            let previous = [
                std::mem::take(&mut self.cars[i].aim),
                std::mem::take(&mut self.cars[i].secondary_aim),
            ];
            let held = self.cars[i].held_item.take();
            let held_uid = self.cars[i].held_uid.take();
            let Some(item) = direct.map(|l| l.item).or(held).or(self.cars[i].slot) else {
                continue;
            };
            // Aiming already spent the slot. A subsequent lock prevents a
            // new use, but does not cancel the shot. A new down edge releases
            // that shot first, then checks the front slot on the same step.
            let aiming = ordinary_p3563 && direct.is_none() && held.is_some();
            if direct.is_none()
                && (!car.active || car.cancel || (!aiming && self.cars[i].blocks_use(step, item)))
            {
                continue;
            }
            let release_first = aiming && car.pressed;
            if release_first {
                next_press = Some((i, car));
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
            let mut uid = if direct.is_some() {
                None
            } else if held.is_some() {
                held_uid
            } else {
                self.cars[i].front_uid()
            };
            // These conversions have resources and an aiming handler, but
            // the ordinary room's front-slot action only consumes them.
            if ordinary_room
                && direct.is_none()
                && held.is_none()
                && matches!(item, Item::CokeRocket | Item::CokeRocketWorldCup)
            {
                self.cars[i].pop();
                self.record_event(car, car, item, Outcome::Miss, None, uid.take());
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
                // Room reticles break ties by registration order. Keep the
                // gold and magnet sights scoring immediately. The standard
                // rocket sight starts at zero, keeping its first candidate.
                if ordinary_p3563 && held.is_none() && (item.magnet() || gold_rocket(item)) {
                    aims[..count].fill(Aim::Seeking);
                }
                // A tap samples once. Releasing a held item uses the saved locks.
                // Each reticle reserves its candidate even while only tracking it.
                let keep_aiming = car.held && !release_first;
                if keep_aiming || held.is_none() {
                    for shot in 0..count {
                        aims[shot] = aim_at(
                            item,
                            car,
                            field,
                            aims[shot],
                            aims[1 - shot],
                            ordinary_p3563 || (self.ordered_rocket_targets && item == Item::Rocket),
                        );
                    }
                }
                if held.is_none() {
                    self.cars[i].pop();
                }
                if keep_aiming {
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
                    self.cars[i].held_uid = uid;
                    [self.cars[i].aim, self.cars[i].secondary_aim] = aims;
                    continue;
                }
                targets.extend(aims[..count].iter().map(|aim| aim.release(field)));
                if targets.contains(&None)
                    && !self.history.events.iter().any(|c| {
                        c.phase == "misfire"
                            && c.owner == i
                            && !(ordinary_p3563 && distinct_miss_samples(c.item, item))
                    })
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
            if ordinary_p3563 && direct.is_none() && DriverAction::covers(item) {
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
                self.record_event(car, car, item, Outcome::Miss, None, uid.take());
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
                let id = self.record_event(car, car, item, Outcome::Cast, None, uid.take());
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
                self.launch_interference(field, i, item, d, uid);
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
            // Consume the instance once, including when a single shot fans out.
            // A pulse is one use. Only actual rescues publish recipient hits.
            let pulse = (item == Item::Emp)
                .then(|| self.record_event(car, car, item, Outcome::Cast, None, uid.take()));
            for (shot, k) in targets.into_iter().enumerate() {
                let Some(k) = k else {
                    self.record_event(car, car, item, Outcome::Miss, None, uid.take());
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
                let id = pulse.unwrap_or_else(|| {
                    self.record_event(car, &field[k], item, Outcome::Cast, None, uid.take())
                });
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
                    let until = step
                        .checked_add(steps(life))
                        .ok_or("Item phase deadline overflow")?;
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
        Ok(DeferredLaunches {
            magnet_rewards,
            first_team_devil,
        })
    }

    pub(super) fn gift_distribution(
        &mut self,
        field: &[Racer],
        deferred: DeferredLaunches<'_>,
    ) -> Vec<Cast> {
        let DeferredLaunches {
            mut magnet_rewards,
            first_team_devil,
        } = deferred;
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
        queue
    }
}
