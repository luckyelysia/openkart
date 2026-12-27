//! Fixed-tick capture. Only fixture-injection builds accept scripted race changes.
use super::*;
use crate::TICK_MS;
#[cfg(feature = "fixture-injection")]
use crate::{host::TimedInputEdge, session::live::ACTION_SLOTS};
#[cfg(feature = "fixture-injection")]
use openkart_rules::race_items::Item;

impl Race {
    /// Mount the same race and drive the prime and capture frames without
    /// constructing a window, surface or event loop.
    #[doc(hidden)]
    pub fn run_offscreen_fixture(
        mut self,
        options: DesktopOptions,
        path: PathBuf,
    ) -> Result<Summary, String> {
        if !self.fixture {
            return Err("Offscreen capture requires a fixture".into());
        }
        #[cfg(feature = "fixture-injection")]
        if let Ok(script) = std::env::var("OPENKART_CAPTURE_PATHS") {
            let paths = script
                .split(',')
                .map(str::parse::<usize>)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            self.story
                .as_mut()
                .ok_or("Fixture paths require a story race")?
                .set_fixture_paths(&paths)?;
        }
        let client = self.scene_client()?;
        let mut app = Desktop::new(Some(self), options, Some(path), None)?;
        app.send_display(RaceDisplayEvent::BeginEntry {
            previous_owns_simulation: false,
        });
        let gpu = pollster::block_on(BevyRenderer::offscreen(app.physical_size, true))
            .map_err(|e| e.to_string())?;
        eprintln!("capture offscreen backend={}", gpu.backend());
        app.mount_candidate(gpu, client)?;
        app.world.as_mut().unwrap().legacy()?.offscreen = true;
        app.send_display(RaceDisplayEvent::ResourcesReady { attempt: 1 });
        let result = app.draw().and_then(|_| app.draw());
        app.release_candidate();
        let outcome = result?.ok_or("Offscreen fixture did not complete")?;
        Ok(app.build_summary(outcome))
    }
}

fn parse_capture_range(value: &str) -> Option<(u32, u32)> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let (start, end) = value
        .split_once(':')
        .map_or((value, ""), |(start, end)| (start, end));
    let start = start.trim().parse::<u32>().ok()?;
    let end = if end.trim().is_empty() {
        u32::MAX
    } else {
        end.trim().parse::<u32>().ok()?
    };
    Some((start, end))
}

fn ranges(name: &str) -> Vec<(u32, u32)> {
    std::env::var(name)
        .unwrap_or_default()
        .split(',')
        .filter_map(parse_capture_range)
        .collect()
}

fn active(tick: u32, ranges: &[(u32, u32)]) -> bool {
    ranges
        .iter()
        .any(|&(start, end)| tick >= start && tick < end)
}

#[cfg(feature = "fixture-injection")]
struct Script {
    inputs: [Vec<(u32, u32)>; 8],
    state: [bool; 8],
    restore: Vec<(u32, u32)>,
    reset_tick: Option<u32>,
    finish_tick: Option<u32>,
    grants: Vec<(u32, usize, Item)>,
    teams: Option<u8>,
    held: [Vec<(u32, u32)>; 8],
}

#[cfg(feature = "fixture-injection")]
impl Script {
    fn load(race: &Race) -> Result<Self, String> {
        let inputs = [
            "LEFT", "RIGHT", "FORWARD", "REVERSE", "DRIFT", "BOOST", "REORDER", "INSTANT",
        ]
        .map(|name| ranges(&format!("OPENKART_CAPTURE_{name}")));
        let restore = ranges("OPENKART_CAPTURE_RESTORE");
        let reset_tick = ranges("OPENKART_CAPTURE_RESET").first().map(|r| r.0);
        let finish_tick = ranges("OPENKART_CAPTURE_FINISH").first().map(|r| r.0);
        // Script inventory only. The normal use key, AI decisions, aiming,
        // impacts and hit reactions still run through the race.
        let mut grants = Vec::new();
        if let Ok(script) = std::env::var("OPENKART_CAPTURE_ITEMS") {
            for row in script.split(',') {
                let fields: Vec<_> = row.split(':').collect();
                let [at, owner, name] = fields[..] else {
                    return Err("Expected tick:slot:item in OPENKART_CAPTURE_ITEMS".into());
                };
                let at = at.parse::<u32>().map_err(|e| e.to_string())?;
                let owner = owner.parse::<usize>().map_err(|e| e.to_string())?;
                let item = serde_json::from_value::<Item>(serde_json::json!(name))
                    .map_err(|e| e.to_string())?;
                grants.push((at, owner, item));
            }
            if race.story.as_ref().and_then(|m| m.items.as_ref()).is_none() {
                return Err("Capture items need an item race".into());
            }
        }
        let teams = std::env::var("OPENKART_CAPTURE_TEAM_MASK")
            .ok()
            .map(|v| v.parse::<u8>())
            .transpose()
            .map_err(|e| e.to_string())?;
        let held: [_; 8] =
            std::array::from_fn(|slot| ranges(&format!("OPENKART_CAPTURE_HOLD_{slot}")));
        Ok(Self {
            inputs,
            restore,
            reset_tick,
            finish_tick,
            grants,
            teams,
            held,
            state: [false; 8],
        })
    }

    fn edges(&mut self, tick: u32, sim_ms: f64) -> Vec<TimedInputEdge> {
        let mut edges = Vec::new();
        for (i, &action) in ACTION_SLOTS.iter().enumerate() {
            let down = active(tick, &self.inputs[i]);
            if self.state[i] != down {
                edges.push(TimedInputEdge {
                    action,
                    down,
                    event_at_ms: sim_ms,
                });
                self.state[i] = down;
            }
        }
        edges
    }

    fn apply_items(&self, mission: &mut crate::story::Mission, tick: u32) -> Result<(), String> {
        for &(at, owner, item) in &self.grants {
            if tick == at {
                let items = mission.items.as_mut().ok_or("Missing capture item bank")?;
                if !item.booster() && !items.bank.rules.defs.contains_key(item.name()) {
                    return Err(format!("Item {item:?} unavailable in this race"));
                }
                items
                    .game
                    .cars
                    .get_mut(owner)
                    .ok_or("Unknown capture racer")?
                    .slot = Some(item);
            }
        }
        if let Some(items) = &mut mission.items {
            items.fixture_teams = self.teams;
            items.bank.media.teams = self.teams.is_some();
            items.fixture_hold = self
                .held
                .iter()
                .enumerate()
                .fold(0, |mask, (i, r)| mask | (u8::from(active(tick, r)) << i));
        }
        Ok(())
    }
}

pub(super) fn advance(
    session: &mut NativeSession<BevyRenderer>,
    clock: &mut SimulationClock,
    world: &mut WorldScene,
    client: &mut Client<'_>,
    race: &mut Race,
    metrics: ViewportMetrics,
    #[cfg(feature = "fixture-injection")] replacement: impl Fn() -> Result<BevyGpuReplacement, String>,
) -> Result<u32, String> {
    let ticks = std::env::var("OPENKART_CAPTURE_TICKS")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| *n > 0)
        .ok_or("Missing fixture tick count")?;
    let draw = ranges("OPENKART_CAPTURE_DRAW");
    #[cfg(feature = "fixture-injection")]
    let mut script = Script::load(race)?;
    for tick in 1..=ticks {
        let sim_ms = clock.step_fixed(f64::from(TICK_MS));
        #[cfg(feature = "fixture-injection")]
        let edges = script.edges(tick, sim_ms);
        #[cfg(not(feature = "fixture-injection"))]
        let edges = [];
        let previous_slots = session.last.slots;
        let was_finished = session.last.finished;
        #[cfg(feature = "fixture-injection")]
        if script.finish_tick == Some(tick) {
            // Start the capture immediately after the last route gate.
            // The real lifecycle still owns the result and rider motion.
            session
                .engine
                .simulation_write(session.session, 3, 6, 0, 1, &[f64::from(race.laps) + 1.])
                .map_err(|err| err.to_string())?;
            eprintln!("capture finish fixture tick={tick} injects final route progress");
        }
        session.advance_timed(sim_ms, &edges)?;
        if let Some(m) = &mut race.story {
            #[cfg(feature = "fixture-injection")]
            script.apply_items(m, tick)?;
            let ended = m.update(session)?;
            #[cfg(feature = "fixture-injection")]
            if let Some(items) = m.items.as_ref().filter(|_| !script.grants.is_empty()) {
                if !items.game.events.is_empty() || tick == ticks {
                    let distances = std::iter::once(session.last.continuous_distance)
                        .chain(m.hud_drivers.iter().map(|driver| driver.distance))
                        .collect::<Vec<_>>();
                    eprintln!("capture item distances tick={tick} d={distances:?}");
                }
                for e in &items.game.events {
                    eprintln!(
                        "capture item tick={tick} owner={} target={} item={:?} outcome={:?}",
                        e.owner, e.target, e.item, e.outcome
                    );
                }
                if tick % 10 == 0 || active(tick, &draw) {
                    eprintln!(
                        "capture item aims tick={tick} aims={:?}",
                        items.bank.media.view.aims
                    );
                    eprintln!(
                        "capture item positions tick={tick} p={:?}",
                        items.bank.media.positions
                    );
                    eprintln!(
                        "capture item heights tick={tick} y={:?}",
                        items
                            .bank
                            .media
                            .positions
                            .iter()
                            .map(|p| p[1])
                            .collect::<Vec<_>>()
                    );
                }
                if !items.bank.media.cues.is_empty() {
                    eprintln!("capture item cues tick={tick} {:?}", items.bank.media.cues);
                }
            }
            world.update_story(
                &mut session.engine,
                session.story_fleet,
                m,
                session.last.elapsed_ms as u32,
                &session.last,
            )?;
            if ended {
                return Ok(tick);
            }
        }
        #[cfg(feature = "fixture-injection")]
        if script.restore.iter().any(|r| r.0 == tick) {
            session
                .engine
                .force_device_loss()
                .map_err(|e| e.to_string())?;
            session
                .engine
                .gpu_retire_lost()
                .map_err(|e| e.to_string())?;
            let gpu = replacement()?;
            session.engine.restore_gpu(gpu).map_err(|e| e.to_string())?;
            eprintln!("capture gpu restored tick={tick}");
        }
        let impact = session.audio_frame(race.laps, false, false);
        #[cfg(not(feature = "fixture-injection"))]
        let reset = false;
        #[cfg(feature = "fixture-injection")]
        let reset = script.reset_tick == Some(tick);
        #[cfg(feature = "fixture-injection")]
        if reset {
            session.request_reset(sim_ms)?;
        }
        if tick < ticks
            && (tick % 30 == 0
                || active(tick, &draw)
                || previous_slots != session.last.slots
                || !edges.is_empty()
                || impact.collision > 15.
                || impact.steering_collision > 15.
                || (!was_finished && session.last.finished)
                || reset)
        {
            world
                .draw(
                    &mut session.engine,
                    client,
                    &session.last,
                    0.,
                    race.laps,
                    metrics,
                    (false, None),
                )
                .map_err(|e| e.to_string())?;
            let (motion, face) = world.rider_motion(&mut session.engine)?;
            eprintln!(
                        "capture checkpoint tick={tick} phase={} boost={} speed={:.1} section={} slots={:?} reset={reset} rider_motion={motion} rider_face={face} finished={} raw_ms={sim_ms} race_ms={}",
                        session.last.phase,
                        session.last.booster_state,
                        session.last.speed_kmh,
                        session.last.section,
                        session.last.slots,
                        session.last.finished,
                        session.last.time_ms
                    );
            eprintln!(
                "capture race vehicle tick={tick} boost={} {}",
                session.last.booster_state,
                world.race_vehicle_evidence(&session.engine)?
            );
        }
    }
    Ok(ticks)
}
