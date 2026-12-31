//! School inventories and local route events shared by the card drills.
//! Only the driver is a grid participant. The other item actor is either
//! the stationary iron target or the course's independent caster.
use super::*;
use crate::{
    assets::{table_attr as attr, Client},
    item_media::{Purpose, RaceItems},
    item_tables::ItemTables,
};
use openkart_rules::race_items::{self as game, Draws};
use serde_json::Value;

pub(super) fn select(key: Id, row: &Value) -> Kind {
    let get = |name| attr(row, name);
    let Id::School(step) = key else {
        return Kind::Unsupported;
    };
    if matches!(step, 2 | 9) {
        let (id, track, time, exercise) = if step == 2 {
            ("1", "village_L01_02", "7000", Exercise::Pickup)
        } else {
            ("7", "village_L02_03", "9000", Exercise::Shield)
        };
        return if get("step") == Some(step.to_string().as_str())
            && get("id") == Some(id)
            && get("track") == Some(track)
            && get("time") == Some(time)
            && get("itemSlotCnt") == Some("1")
            && get("itemslot0") == (step == 9).then_some("shield")
            && get("cubeItem") == (step == 2).then_some("booster")
            && get("showTimeUI") == Some("false")
            && get("wrongWayOff") == Some("true")
            && [
                "speed",
                "lap",
                "nonLimitItem",
                "itemslot1",
                "itemslot2",
                "oneTime",
                "targetName",
                "targetArrow",
                "goalArrow",
                "hideMiniMap",
                "startTutoScene",
            ]
            .iter()
            .all(|k| get(k).is_none())
        {
            Kind::Items(exercise)
        } else {
            Kind::Unsupported
        };
    }
    if get("step") != Some(step.to_string().as_str())
        || ["speed", "cubeItem", "nonLimitItem", "itemslot2"]
            .iter()
            .any(|k| get(k).is_some())
    {
        return Kind::Unsupported;
    }
    match (
        key,
        get("id"),
        get("track"),
        get("time"),
        get("itemSlotCnt"),
    ) {
        (Id::School(8), Some("8"), Some("village_C107"), Some("4600"), None)
        | (Id::School(19), Some("9"), Some("village_C107"), Some("4500"), Some("1"))
            if get("lap") == Some("1")
                && get("itemslot0") == Some("timeBomb")
                && get("itemslot1") == Some("magnet")
                && get("oneTime") == Some("true")
                && get("targetName") == Some("iron") =>
        {
            if key == Id::School(8) {
                Kind::Swap
            } else {
                Kind::ChangeItem
            }
        }
        (Id::School(14), Some("5"), Some("village_L03_02"), Some("15000"), None)
            if get("wrongWayOff") == Some("true")
                && ["lap", "itemslot0", "itemslot1", "targetName", "oneTime"]
                    .iter()
                    .all(|k| get(k).is_none()) =>
        {
            Kind::Devil
        }
        _ => Kind::Unsupported,
    }
}

fn reversal_route<'a>(surfaces: impl Iterator<Item = &'a str>) -> bool {
    let mut expected = [""; 13];
    expected[2] = "event:devil";
    surfaces.eq(expected)
}

struct State {
    items: ItemState,
    reserve: Option<Item>,
    swaps: u8,
    busy_until: Option<u32>,
    replacements: u8,
    goal: bool,
    fly_launched: bool,
    previous: Action,
}

impl State {
    fn new(kind: Kind) -> Self {
        let mut items = ItemState::new(2, 0, 0);
        items.cars[0].slot = match kind {
            Kind::Swap | Kind::ChangeItem => Some(Item::TimeBomb),
            Kind::Items(Exercise::Shield) => Some(Item::Shield),
            _ => None,
        };
        Self {
            items,
            reserve: (kind == Kind::Swap).then_some(Item::Magnet),
            swaps: if kind == Kind::Swap { 5 } else { 0 },
            busy_until: None,
            replacements: u8::from(kind == Kind::ChangeItem),
            goal: false,
            fly_launched: false,
            previous: Action::default(),
        }
    }

    // Use has already consumed the front on this input frame. Moving a
    // reserve up is independent of the HUD animation and costs no card.
    fn apply_cards(&mut self, now: u32, swap: bool, change: bool) {
        let front = &mut self.items.cars[0].slot;
        if front.is_none() {
            *front = self.reserve.take();
        }
        if swap
            && self.swaps > 0
            && self.busy_until.is_none_or(|end| now > end)
            && self.reserve.is_some()
            && front.is_some()
            && *front != self.reserve
        {
            self.goal = true;
            self.swaps -= 1;
            // Reordering is blocked through the last animation millisecond.
            self.busy_until = Some(now + openkart_race_hud::slots::REORDER_MS);
            std::mem::swap(front, &mut self.reserve);
        }
        if change && front.take().is_some() {
            // The count is a HUD readout. A repeat can replace the same
            // magnet, but cannot refill a consumed slot.
            self.replacements = 0;
            *front = Some(Item::Magnet);
            self.goal = true;
        }
    }

    fn attack(
        &mut self,
        gate: &crate::GateEvent,
        now: u32,
        caster: &Racer,
        def: &game::Definition,
    ) -> Result<bool, &'static str> {
        if self.fly_launched || gate.slot != 0 || gate.pass.gate != 1 {
            return Ok(false);
        }
        let (impact, end) = items::attack_deadlines(now, def.use_ms, def.affect_ms)?;
        let mut flight = openkart_rules::item_presentation::ItemFlightState::new(
            Item::WaterFly.flight().ok_or("Missing school flight")?,
            now.into(),
            def.use_ms.into(),
            caster.anchor,
            None,
        )?;
        flight.fix_source();
        self.items.casts.push(game::Cast {
            id: gate.id | (1 << 31),
            item: Item::WaterFly,
            owner: 1,
            target: 0,
            from: caster.pos,
            start: now,
            impact,
            end,
            phase: "hit",
            launched: false,
            hit: false,
            warned: false,
            contacts: 0,
            siren_guarded: 0,
            flight: Some(flight),
            impact_anchor: None,
            headband_pending: false,
            owner_trigger_at: None,
            mine_up: None,
            mine_launch: None,
            banana_pose: None,
            cloud: None,
        });
        self.fly_launched = true;
        Ok(true)
    }

    fn encounter(
        &mut self,
        gate: &crate::GateEvent,
        now: u32,
        caster: &Racer,
        def: &game::Definition,
    ) {
        if self.goal || gate.slot != 0 || gate.pass.gate != 2 {
            return;
        }
        self.goal = true;
        // The caster's Use and the rider's Preaffect begin together.
        let launch = devil::cast(gate, 1, caster.pos, now, "use", def.use_ms);
        self.items.casts.push(launch.clone());
        self.items.casts.push(game::Cast {
            target: 0,
            end: now + def.life("pre"),
            phase: "pre",
            ..launch
        });
    }
}

pub(super) struct Field {
    pub(super) roster: Roster,
    pub(super) grid: StaticGrid,
    initial: GridCheckpoint,
    actor: Racer,
    parameters: ItemParameters,
    pub(super) bank: RaceItems,
    cubes: Option<school_cubes::Cubes>,
    kind: Kind,
    modern_school: bool,
    limit: u32,
    state: State,
}

impl Field {
    pub(super) fn load(
        race: &mut PreparedRace,
        data: &Path,
        course: &Course,
    ) -> Result<Self, String> {
        let mut client = Client::open_with_region(data, Region::Cn)?;
        let card_drill = client.is_p3563()
            && course.p3563_school()
            && matches!(course.kind, Kind::Swap | Kind::ChangeItem);
        let classic =
            client.is_p2626() && course.p2626 && course.speed == Some(crate::SpeedGrade::S2);
        if !(card_drill || classic)
            || course.laps != 1
            || race.0.laps != 1
            || race.0.ids[0] != course.track
        {
            return Err("Unexpected school item pack or race".into());
        }
        let kind = course.kind;
        let session = race.session_for_grid(0, &mut [])?;
        let mut parameters = session.item_parameters?;
        parameters.capacity = if matches!(kind, Kind::ChangeItem | Kind::Items(_)) {
            1
        } else {
            2
        };
        let surfaces = race
            .0
            .legacy()?
            .preparation
            .as_ref()
            .and_then(|p| p.lesson_surfaces())
            .ok_or("Missing school item route")?;
        let graph = openkart_resources::parse_track(&client.read_track(&course.track)?.bytes)?;
        let mut iron = None;
        for id in graph
            .root_course()
            .ok_or("Missing school course")?
            .placement_ids()
        {
            let row = graph.object(id).ok_or("Missing school placement")?;
            if row["kind"] == "ToItemCube" && kind != Kind::Items(Exercise::Pickup) {
                return Err("Unexpected school item cube".into());
            }
            if row["kind"] == "ToDummy"
                && row["name"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("target"))
            {
                if row["name"] != "target0" || iron.is_some() {
                    return Err("Unexpected school target".into());
                }
                iron = Some(targets::Target::read(row)?.racer(0, true));
            }
        }
        let pool = if kind == Kind::Items(Exercise::Pickup) {
            if iron.is_some() || surfaces.ne(["", "", "", "event:booster", "", ""]) {
                return Err("Unexpected pickup route".into());
            }
            vec![Item::Booster.name().to_owned()]
        } else if kind == Kind::Items(Exercise::Shield) {
            if iron.is_some() || surfaces.ne(["", "event:waterfly", "", "", ""]) {
                return Err("Unexpected shield route".into());
            }
            vec![
                Item::WaterFly.name().to_owned(),
                Item::Shield.name().to_owned(),
            ]
        } else if kind == Kind::Devil {
            if !reversal_route(surfaces) || iron.is_some() {
                return Err("Unexpected reversal route".into());
            }
            vec![Item::Devil.name().to_owned()]
        } else {
            if surfaces.ne([""; 5]) || iron.is_none() {
                return Err("Unexpected iron route".into());
            }
            vec![
                Item::TimeBomb.name().to_owned(),
                Item::Magnet.name().to_owned(),
            ]
        };
        let kart = race.0.loadout.kart_item_id.ok_or("Missing school kart")?;
        let tables = ItemTables::load(&mut client, &course.track, "ItemIndi", None)?;
        let (mut bank, _) = RaceItems::from_tables(
            &mut client,
            &course.track,
            vec![kart, 0],
            false,
            Purpose::Grid,
            tables,
            (pool, Draws::list(&[])),
        )?;
        bank.load_gear(&mut client)?;
        bank.equip(race.0.loadout.rider, 1)?;
        let mut cubes = None;
        if kind == Kind::Items(Exercise::Pickup) {
            bank.prepare(&graph)?;
            cubes = Some(school_cubes::Cubes::take(&mut bank, &[Item::Booster; 5])?);
        } else if kind == Kind::Items(Exercise::Shield) {
            for item in [Item::WaterFly, Item::Shield] {
                if bank.rules.defs.get(item.name()).map(|d| d.use_ms) != Some(2000) {
                    return Err("Unexpected shield exercise timing".into());
                }
            }
        } else if kind == Kind::Devil {
            let d = bank
                .rules
                .defs
                .get(Item::Devil.name())
                .ok_or("Missing reversal")?;
            if (d.use_ms, d.life("pre"), d.affect_ms) != (500, 1000, 3000) {
                return Err("Unexpected reversal timing".into());
            }
        } else if bank.rules.defs.get(Item::Magnet.name()).map(|d| d.use_ms) != Some(3000) {
            return Err("Unexpected magnet duration".into());
        }
        let roster = driver_roster()?;
        let (grid, initial) = prime_grid(
            session,
            GridMode::Static,
            course.uses_item_start(),
            &roster,
            &mut bank.motion,
        )?;
        let actor =
            iron.unwrap_or_else(|| targets::Target::at_driver(&grid.frames()[0]).racer(0, true));
        Ok(Self {
            roster,
            grid,
            initial,
            actor,
            parameters,
            bank,
            cubes,
            kind,
            modern_school: card_drill,
            limit: course.limit_ms.ok_or("Missing school deadline")?,
            state: State::new(kind),
        })
    }

    pub(super) fn retry(&mut self) -> Result<(), String> {
        self.grid.restore(&self.initial)?;
        self.state = State::new(self.kind);
        if let Some(cubes) = &mut self.cubes {
            cubes.reset();
        }
        Ok(())
    }

    #[cfg(feature = "desktop")]
    pub(super) fn reorder_start_ms(&self) -> Option<u32> {
        self.state
            .busy_until
            .map(|end| end - openkart_race_hud::slots::REORDER_MS)
    }

    pub(super) fn cards(&self) -> Option<u8> {
        (self.kind == Kind::Swap).then_some(self.state.swaps)
    }

    pub(super) fn inventory(&self) -> Option<(&'static str, u8)> {
        if self.kind != Kind::ChangeItem {
            return None;
        }
        Some((
            self.state.items.cars[0].slot?.name(),
            self.state.replacements,
        ))
    }

    #[cfg(feature = "desktop")]
    pub(super) fn item_view(&self) -> game::ItemView {
        self.state.items.presentation()
    }

    #[cfg(feature = "desktop")]
    pub(super) fn changer_count(&self) -> Option<u8> {
        match self.kind {
            Kind::Swap => Some(self.state.swaps),
            Kind::ChangeItem => Some(self.state.replacements),
            _ => None,
        }
    }

    fn driver(&self) -> crate::RolloutFrame {
        item_driver(
            self.grid.frames()[0],
            self.parameters.capacity,
            &self.state.items,
            self.state.reserve,
        )
    }

    pub(super) fn observe(&mut self, participant: ParticipantId) -> Result<Observation, String> {
        observe_driver(&self.roster, participant, self.driver(), &mut self.grid)
    }

    #[cfg(feature = "desktop")]
    pub(super) fn advance_finish(&mut self) -> Result<crate::RolloutFrame, String> {
        self.step_driver(Action::default(), false, false, &[], true)?;
        Ok(self.driver())
    }

    fn step_driver(
        &mut self,
        action: Action,
        change: bool,
        left: bool,
        timed: &[TimedInputEdge],
        finishing: bool,
    ) -> Result<(), String> {
        let step = u64::from(self.grid.revision().simulation);
        let state = &mut self.state;
        let mut edges = [InputEdge::default(); 8];
        let changes = action.edges(state.previous, &mut edges);
        let pressed = |key| changes.iter().any(|e| e.action == key && e.down);
        let swap = pressed(crate::action::SWAP_SLOT);
        let use_item = pressed(crate::action::BOOST);
        let input = driving_input(self.roster.race(), DRIVER, step, action, changes, timed)?;
        let mut frame = input.frame().clone();
        frame
            .edges
            .retain(|e| !crate::action::uses_item(e.action as u32));
        self.grid.advance_with_item_routes(
            std::iter::once(&frame),
            [true; 8],
            |frames, eligible, offset, stunned, route| {
                let f = frames[0];
                let now = f.time_ms as u32;
                let active = !finishing
                    && eligible[0]
                    && f.phase == 2
                    && f.lap <= 1
                    && (f.elapsed_ms as u32) <= self.limit
                    && !f.reset_kart_action
                    && !f.left_course
                    && !left;
                let driver = Racer {
                    active,
                    pressed: use_item,
                    held: action.boost,
                    cancel: frame.cancel,
                    ..driver_racer(&f, self.parameters)
                };
                let actors = [driver, Racer { ..self.actor }];
                // The school spends a ready booster even if the kart cannot
                // start boosting. The motion gate remains independent.
                if self.kind == Kind::Items(Exercise::Pickup)
                    && active
                    && use_item
                    && !f.item_booster_ready
                {
                    state.items.cars[0].slot = None;
                }
                let actions = state.items.tick_story_course(
                    &self.bank.rules,
                    &actors,
                    now,
                    step,
                    offset,
                    route,
                )?;
                // Existing casts keep their clock and anchors during the result.
                // No pickups, new objectives or impacts on the locked driver.
                if finishing {
                    return Ok(Vec::new());
                }
                if let Some(cubes) = &mut self.cubes {
                    state.goal |= cubes.update(
                        now,
                        active.then_some(f.position),
                        &mut state.items.cars[0].slot,
                    );
                }
                // A blocked fly alone cannot identify the defending item.
                if self.kind == Kind::Items(Exercise::Shield) && state.fly_launched && !state.goal {
                    state.goal |= state.items.history.events.iter().any(|p| {
                        p.time == now
                            && p.owner == 0
                            && p.item == Some(Item::Shield)
                            && p.phase == "guard"
                    });
                }
                if matches!(self.kind, Kind::Swap | Kind::ChangeItem)
                    && active
                    && !stunned[0]
                    && state.items.cars[0].hit_until <= step
                {
                    state.apply_cards(now, swap, self.kind == Kind::ChangeItem && change);
                }
                driver_reactions(
                    actions,
                    &state.items,
                    &self.bank.motion,
                    now,
                    "Missing school impact",
                    |action| match action {
                        ItemAction::Pull(0, force) => Ok(ItemReaction::Pull { force }),
                        ItemAction::Boost(0, life_ms) => Ok(ItemReaction::Boost { life_ms }),
                        _ => Err("Unexpected school reaction"),
                    },
                )
            },
        )?;
        state.previous = action;
        Ok(())
    }

    pub(super) fn advance(
        &mut self,
        action: Action,
        change: bool,
        left: bool,
        timed: &[TimedInputEdge],
    ) -> Result<Frame, String> {
        // The stage checks the previous objective before dispatching this tick's events.
        let prior = self.state.goal;
        self.step_driver(action, change, left, timed, false)?;
        let state = &mut self.state;
        let f = self.grid.frames()[0];
        let verdict = judge(
            &f,
            self.limit,
            prior,
            left || super::course_retirement(&f, self.modern_school),
        )?;
        let mut cues = Vec::new();
        if self.kind == Kind::Items(Exercise::Shield) && verdict.is_none() && f.phase == 2 {
            let now = f.time_ms as u32;
            for gate in self.grid.gate_events() {
                if state.attack(
                    gate,
                    now,
                    &self.actor,
                    &self.bank.rules.defs[Item::WaterFly.name()],
                )? {
                    if let Some(name) =
                        openkart_rules::lesson::items::Attack::Fly.prompt(Exercise::Shield)
                    {
                        cues.push(LessonAction::ShowAction { name, at_ms: now });
                    }
                }
            }
        }
        if self.kind == Kind::Devil && verdict.is_none() && f.phase == 2 {
            for gate in self.grid.gate_events() {
                state.encounter(
                    gate,
                    f.time_ms as u32,
                    &self.actor,
                    &self.bank.rules.defs[Item::Devil.name()],
                );
            }
        }
        Ok(Frame {
            driver: self.driver(),
            cues,
            verdict,
        })
    }
}

fn judge(
    f: &crate::RolloutFrame,
    limit: u32,
    prior: bool,
    left: bool,
) -> Result<Option<Verdict>, &'static str> {
    let frame = CourseFrame {
        left_course: left,
        now_ms: f.elapsed_ms as u32,
        limit_ms: limit.into(),
        checkpoint_complete: f.lap > 1,
        checkpoint_failed: f.lap > 1 && !prior,
        ..Default::default()
    };
    match frame.decide(None, Default::default())? {
        CourseDecision::Continue => Ok(None),
        CourseDecision::Finish { passed, elapsed_ms } => Ok(Some(Verdict { passed, elapsed_ms })),
        CourseDecision::AdvanceLesson { .. } => Err("Unexpected driving lesson"),
    }
}

#[cfg(test)]
mod tests;
