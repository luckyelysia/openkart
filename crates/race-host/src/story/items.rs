use super::*;
use crate::item_media::{kart_pose, matrix, Purpose, RaceItems};
use crate::item_tables::{canonical, override_value, table, ItemTables};
use openkart_rules::item_presentation::{FlightKind, ItemFlightState};
use openkart_rules::race_items::{
    self as game, diff, validation, Action, Cast, Draws, ItemState, Racer,
};
use std::collections::BTreeSet;

mod motion;

type Point = [f64; 3];
#[derive(Default, Clone, Debug, Serialize)]
pub struct Stats {
    #[cfg(test)]
    #[serde(skip)]
    pub(super) input_masks: (u16, u16),
    #[cfg(test)]
    #[serde(skip)]
    pub(super) npc_boost: Option<(usize, u32)>,
    pub cubes: usize,
    pub targets: usize,
    pub destroyed: usize,
    pub ammo: u32,
    pub collected: u32,
    pub used: u32,
    pub blocked: u32,
    pub ai_used: u32,
    pub inventory: Vec<String>,
    pub conversions: usize,
    pub extra_shots: u32,
    pub balloon_pops: u32,
    pub reduced_hits: u32,
    pub hits: u32,
    pub warnings: u32,
    pub rewards: u32,
    pub model_count: usize,
    pub sound_count: usize,
}
// C2BEF9 always loads rockets. Only subsequent cube pickups use +B18.
struct AttackSlot {
    aim: game::Aim,
    id: u32,
    count: u32,
    pickup_id: u32,
}
impl AttackSlot {
    fn new(count: u32, configured: Option<u32>) -> Self {
        Self {
            aim: game::Aim::Idle,
            id: 7,
            count,
            pickup_id: configured.filter(|id| (1..139).contains(id)).unwrap_or(7),
        }
    }
    // The current scenario slot is spent on press. Its independently held
    // reticle remains live even with an empty slot or a new pickup.
    fn rocket(
        &mut self,
        pressed: bool,
        held: bool,
        aim: game::Aim,
        modern: bool,
    ) -> Option<game::Aim> {
        let previous = std::mem::take(&mut self.aim);
        if previous == game::Aim::Idle {
            if !pressed || self.count == 0 {
                return None;
            }
            if modern {
                self.count -= 1;
            }
        }
        if held {
            self.aim = aim;
            return None;
        }
        let released = if modern && previous != game::Aim::Idle {
            previous
        } else {
            aim
        };
        if !modern && matches!(released, game::Aim::Locked(_)) {
            self.count -= 1;
        }
        Some(released)
    }
    fn prepare_pickups(&self, cube_count: usize) -> Result<Vec<u32>, String> {
        if cube_count > 0 && !matches!(self.pickup_id, 6 | 7) {
            return Err(format!(
                "unsupported ItemAttack pickup useItemId={}",
                self.pickup_id
            ));
        }
        Ok(vec![0; cube_count])
    }
    fn pickup(&mut self) {
        self.id = self.pickup_id;
        self.count = self.count.saturating_add(1);
    }
    fn icon(&self) -> f64 {
        if self.count == 0 {
            -1.
        } else {
            f64::from(self.id)
        }
    }
}
#[test]
fn legacy_attack_spends_a_rocket_only_on_a_targeted_release() {
    use game::Aim::*;
    let mut slot = AttackSlot::new(1, Some(7));
    assert_eq!(slot.rocket(true, true, Seeking, false), None);
    assert_eq!(slot.rocket(false, false, Seeking, false), Some(Seeking));
    assert_eq!(slot.count, 1);
    assert_eq!(slot.rocket(true, true, Locked(4), false), None);
    assert_eq!(slot.rocket(false, false, Locked(3), false), Some(Locked(3)));
    assert_eq!(slot.count, 0);
}

#[test]
fn story_attack_slot() {
    for n in [0, 1, 9, 12] {
        for id in [None, Some(0), Some(6), Some(138), Some(139)] {
            let mut slot = AttackSlot::new(n, id);
            assert_eq!(slot.icon(), if n == 0 { -1. } else { 7. });
            slot.pickup();
            assert_eq!(slot.count, n + 1);
            assert_eq!(
                slot.icon(),
                match id {
                    Some(6) => 6.,
                    Some(138) => 138.,
                    _ => 7.,
                }
            );
        }
    }
}

#[test]
fn as07_attack_cubes_reject_unusable_pickups_even_with_initial_rockets() {
    for ammo in [0, 3] {
        for id in [138, 1, 5, 8] {
            let slot = AttackSlot::new(ammo, Some(id));
            let err = slot.prepare_pickups(1).unwrap_err();
            assert!(err.contains(&format!("useItemId={id}")), "{err}");
        }
    }
}

#[test]
fn as07_attack_without_cubes_preserves_unused_mapping() {
    for ammo in [0, 3] {
        let slot = AttackSlot::new(ammo, Some(138));
        assert!(slot.prepare_pickups(0).unwrap().is_empty());
        assert_eq!((slot.id, slot.count, slot.pickup_id), (7, ammo, 138));
    }
}

#[test]
fn as07_attack_cubes_allow_booster_rocket_and_default_fallbacks() {
    for id in [Some(6), Some(7), None, Some(0), Some(139)] {
        let mut slot = AttackSlot::new(0, id);
        assert_eq!(slot.prepare_pickups(2).unwrap(), [0, 0]);
        slot.pickup();
        assert_eq!(slot.id, if id == Some(6) { 6 } else { 7 });
        assert_eq!((slot.icon(), slot.count), (f64::from(slot.id), 1));
    }
}

fn npc_parameters(actor: &ScenarioObservation) -> game::ItemParameters {
    game::ItemParameters::story_npc(actor.ex)
}

// Only exact mission keys contribute a prize. In particular, "Shild" has
// no entry here even though the general resource loader accepts that alias.
fn mission_prize(key: &str, p3563: bool) -> Option<String> {
    use game::Item::*;
    let item = match key {
        "Cloud" if !p3563 => Cloud,
        "Cloud2" if p3563 => Cloud,
        "Devil" => Devil,
        "Ufo" => Ufo,
        "WaterFly" => WaterFly,
        "Magnet" => Magnet,
        "Booster" => Booster,
        "Rocket" => Rocket,
        "Banana" => Banana,
        "WaterBomb" => WaterBomb,
        "Shield" => Shield,
        "Angel" => Angel,
        _ => return None,
    };
    Some(item.name().to_owned())
}

#[test]
fn mission_keys_are_exact_and_both_cloud_keys_award_zero() {
    for (p3563, key, other) in [(false, "Cloud", "Cloud2"), (true, "Cloud2", "Cloud")] {
        assert_eq!(mission_prize(key, p3563).as_deref(), Some("cloud"));
        assert_eq!(mission_prize(other, p3563), None);
        assert_eq!(mission_prize("Shield", p3563).as_deref(), Some("shield"));
        assert_eq!(mission_prize("Shild", p3563), None);
    }
}

/// Only a mission drives its own local item clock.
pub(crate) struct StoryItems {
    pub bank: RaceItems,
    pub game: ItemState,
    pub(crate) school: bool,
    initial_ai: Option<game::StoryAi>,
    cube_pool: Vec<game::Item>,
    pub attack: bool,
    p3563_attack: bool,
    p3563_ai_items: bool,
    #[cfg(feature = "fixture-injection")]
    pub fixture_teams: Option<u8>,
    #[cfg(feature = "fixture-injection")]
    pub fixture_hold: u8,
    initial_ammo: u32,
    attack_slot: AttackSlot,
    target_radius: f64,
    target_points: Vec<Point>,
    live_targets: Vec<bool>,
    pickup_ms: Vec<u32>,
}

pub(super) struct Source<'a> {
    level: &'a Value,
    game_type: &'a str,
    attack: bool,
}

pub(super) fn source<'a>(kind: &str, mode: &Value, level: &'a Value) -> Option<Source<'a>> {
    let attack = kind.starts_with("ItemAttack");
    if !attack && kind != "AiKart" {
        return None;
    }
    let game_type = attr(level, "gameType");
    // Only AI admission inherits the mode. Reward rows use the exact level
    // key (even an empty string), defaulting to ItemIndi when absent.
    if !attack && game_type.or_else(|| attr(mode, "gameType")) != Some("item") {
        return None;
    }
    Some(Source {
        level,
        game_type: game_type.unwrap_or("ItemIndi"),
        attack,
    })
}

#[test]
fn item_admission_and_reward_scope_preserve_their_own_defaults() {
    fn resolve<'a>(kind: &str, mode: &Value, level: &'a Value) -> Option<(bool, &'a str)> {
        source(kind, mode, level).map(|s| (s.attack, s.game_type))
    }
    let row = |key| json!({"attributes":[{"name":"gameType","value":key}]});
    let item = row("item");
    let team = row("ItemTeam");
    let absent = Value::Null;
    assert_eq!(resolve("AiKart", &absent, &absent), None);
    assert_eq!(resolve("AiKart", &item, &absent), Some((false, "ItemIndi")));
    assert_eq!(resolve("AiKart", &team, &item), Some((false, "item")));
    for level in [&team, &row(""), &row("Item")] {
        assert_eq!(resolve("AiKart", &item, level), None);
    }
    assert_eq!(resolve("TimeAttack", &item, &item), None);
    assert_eq!(
        resolve("ItemAttack", &team, &absent),
        Some((true, "ItemIndi"))
    );
    for key in ["", "72", "0x48", "CrossoverIndi", "DeathMatchTeam"] {
        assert_eq!(
            resolve("ItemAttackCheckPoint", &team, &row(key)),
            Some((true, key))
        );
    }
}

impl StoryItems {
    pub(super) fn bind_inputs<E: RaceEngine>(&self, s: &mut NativeSession<E>) {
        s.story_items_active = true;
        s.story_separate_swap = self.p3563_attack || self.p3563_ai_items;
    }

    fn take_use<E: RaceEngine>(&self, s: &mut NativeSession<E>) -> Result<bool, String> {
        let pressed = std::mem::take(&mut s.story_use);
        // The same edge checks for a dual burst before inspecting the slot.
        // Physics owns the vehicle, speed and timing requirements.
        if pressed
            && (self.p3563_attack || self.p3563_ai_items)
            && !s.story_cancel
            && !s.last.reset_kart_action
            && s.last.phase == 2
            && (3..=11).contains(&s.last.booster_state)
        {
            s.engine
                .story_item_reaction(
                    s.session,
                    s.race,
                    openkart_simulation::race_driver::ItemReaction::ArmDualBoost,
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(pressed)
    }

    pub(super) fn load(
        c: &mut Client<'_>,
        source: Source<'_>,
        track: &str,
    ) -> Result<Self, String> {
        let Source {
            level,
            game_type,
            attack,
        } = source;
        let mut karts = vec![0];
        for actor in rows(level, "AiKart") {
            karts.push(
                required(actor, "kartId")?
                    .parse()
                    .map_err(|_| "invalid AI kart")?,
            );
        }
        let tables = ItemTables::load(c, track, game_type, None)?;
        let count = |key| {
            override_value(attr(level, key), format_args!("story {key}"), |s| {
                s.parse().ok()
            })
        };
        let ammo = count("RocketCount").unwrap_or_default();
        let attack_slot = AttackSlot::new(ammo, count("useItemId"));
        let list = if attack {
            if attack_slot.pickup_id == 7 || ammo > 0 {
                "Rocket"
            } else {
                "Booster"
            }
        } else {
            attr(level, "item").ok_or("missing item pool")?
        };
        let known_pack = c.is_p872() || c.is_p1141_to_p1616() || c.is_p3563();
        let pool: Vec<_> = if known_pack {
            list.split(';')
                .filter_map(|s| mission_prize(s, c.is_p3563()))
                .collect()
        } else {
            list.split(';')
                .filter(|s| !s.is_empty())
                .map(canonical)
                .collect()
        };
        if pool.is_empty() {
            return Err("empty story item pool".into());
        }
        let draws = Draws::list(&pool);
        let (mut bank, accessories) = RaceItems::from_tables(
            c,
            track,
            karts,
            false,
            Purpose::Story,
            tables,
            (pool, draws),
        )?;
        let mut target_radius = 0.;
        if attack {
            if let Some(key) = attr(level, "targetBlockName") {
                let doc = table(c, key)?;
                let stay = rows(&doc, "state")
                    .find(|x| attr(x, "name") == Some("Stay"))
                    .ok_or("missing target state")?;
                target_radius = required(stay, "size")?
                    .parse::<f64>()
                    .map_err(|_| "invalid target radius")?;
                validation::radius(key, target_radius)?;
                let path = format!(
                    "item/{key}/{}.1s",
                    if key.starts_with("targetBlock") {
                        "targetBlock"
                    } else {
                        key
                    }
                );
                c.find_exact(&path)?.ok_or("target model missing")?;
                bank.media.models.insert("target".into(), path);
            }
        }
        for (i, actor) in rows(level, "AiKart").enumerate() {
            bank.rules.gear[i + 1] = accessories.opponent(actor);
        }
        bank.load_gear(c)?;

        let mut story = Self::new(bank);
        if !attack && story.bank.rules.karts.len() > 1 {
            let ai_level = attr(level, "aiItemLevel")
                .unwrap_or("0")
                .parse()
                .map_err(|_| "invalid aiItemLevel")?;
            let free = attr(level, "isAiItemFree")
                .unwrap_or("true")
                .parse()
                .map_err(|_| "invalid isAiItemFree")?;
            let ai = if known_pack {
                game::StoryAi::for_pack(ai_level, free, list, c.is_p3563())
            } else {
                game::StoryAi::with_basic_cloud(ai_level, free, list)
            };
            // Stage-only definitions must not change the player's box draw list.
            story
                .bank
                .load_items(c, ai.items().map(|item| item.name().to_owned()).collect())?;
            story.initial_ai = Some(ai);
            story.game.story_ai = Some(ai);
        }
        story.p3563_ai_items = !attack && c.is_p3563();
        if story.p3563_ai_items {
            // Use only the player list, in authored order including repetitions.
            story.cube_pool = story.bank.rules.draws.tiers[0]
                .iter()
                .map(|s| game::Item::parse(s).ok_or_else(|| format!("Unknown mission prize {s}")))
                .collect::<Result<_, _>>()?;
        }
        story.attack = attack;
        story.p3563_attack = attack && c.is_p3563();
        if story.p3563_attack {
            // Missing and unrecognized tokens both keep the enabled default.
            story.bank.media.story_single_use_cubes =
                attr(level, "isItemCubeOneTime").is_none_or(|value| {
                    let token = value.trim();
                    token != "0"
                        && !token.eq_ignore_ascii_case("false")
                        && !token.eq_ignore_ascii_case("off")
                });
        }
        story.target_radius = target_radius;
        story.initial_ammo = ammo;
        story.attack_slot = attack_slot;
        Ok(story)
    }
    pub(crate) fn new(bank: RaceItems) -> Self {
        Self {
            school: false,
            initial_ai: None,
            cube_pool: Vec::new(),
            game: ItemState::new(bank.rules.karts.len(), bank.rules.cubes.len(), 1),
            bank,
            attack: false,
            p3563_attack: false,
            p3563_ai_items: false,
            #[cfg(feature = "fixture-injection")]
            fixture_teams: None,
            #[cfg(feature = "fixture-injection")]
            fixture_hold: 0,
            initial_ammo: 0,
            attack_slot: AttackSlot::new(0, None),
            target_radius: 0.,
            target_points: vec![],
            live_targets: vec![],
            pickup_ms: vec![],
        }
    }
    pub fn prepare(&mut self, g: &openkart_resources::AssetGraph) -> Result<(), String> {
        self.bank.prepare(g)?;
        if self.attack {
            self.pickup_ms = self
                .attack_slot
                .prepare_pickups(self.bank.rules.cubes.len())?;
        }
        if self.target_radius > 0. {
            let points = openkart_resources::track_admission::story_targets(g)?;
            if points.is_empty() {
                return Err("missing authored target markers".into());
            }
            self.live_targets = vec![true; points.len()];
            self.bank.media.targets.clone_from(&self.live_targets);
            // Attack markers replace the field after the player. They can
            // receive shots, but never occupy a rear camera seat.
            #[cfg(feature = "desktop")]
            {
                self.bank.media.inset_driver_count = Some(1);
            }
            self.bank.media.positions.truncate(1);
            self.bank.media.positions.extend_from_slice(&points);
            self.target_points = points;
            self.bank.media.poses = self
                .bank
                .media
                .positions
                .iter()
                .copied()
                .map(matrix)
                .collect();
        }

        self.reset_game();
        Ok(())
    }
}
impl StoryItems {
    fn reset_game(&mut self) {
        self.game = ItemState::new(self.bank.rules.karts.len(), self.bank.rules.cubes.len(), 1);
        self.game.story_ai = self.initial_ai;
        self.game.assign_story_prizes(&self.cube_pool);
        self.game.ordered_rocket_targets = self.p3563_ai_items;
    }
    pub fn reset(&mut self) {
        self.bank.media.reset();
        self.live_targets.fill(true);
        self.pickup_ms.fill(0);
        self.attack_slot = AttackSlot::new(self.initial_ammo, Some(self.attack_slot.pickup_id));
        self.reset_game();
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA, OPENKART_TEST_P1141_DATA, OPENKART_TEST_P1243_DATA and OPENKART_TEST_P1616_DATA"]
fn story_item_identity_does_not_require_an_engine_grade() -> Result<(), String> {
    for (v, level) in [
        (872, "Castle_Episode1:5:0"),
        (1141, "chapter4:3:0"),
        (1243, "chapter4:3:0"),
        (1616, "chapter_flowerBazzi:6:0"),
    ] {
        let dir = std::env::var_os(format!("OPENKART_TEST_P{v}_DATA")).ok_or("missing fixture")?;
        let (mut pack, catalog) = RacePack::discover(Path::new(&dir), Region::Cn, &mut |_| {})?;
        let mut mission = pack.story_mission(level)?;
        let id = mission.kart.ok_or("expected fixed kart")?;
        let model = catalog.resolve_item(crate::AssetKind::Kart, &crate::EquipmentItem::Id(id))?;
        assert_eq!(pack.registered_kart(&model)?, None);
        pack.prepare_story_kart(&mut mission, &model)?;
        let bank = &mission.items.as_ref().ok_or("expected item mission")?.bank;
        assert_eq!(bank.rules.karts[0], id);
        assert_eq!(
            bank.rules.bonuses[&388].fired["banana"],
            ("booster".into(), 100)
        );
        assert!(!bank.rules.bonuses[&113].fired.contains_key("banana"));
        assert!(pack
            .prepare_story_kart(&mut mission, "missing-story-model")
            .is_err());
    }
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_P3563_DATA pointing at the CN client"]
fn story_p3563_pack() -> Result<(), String> {
    let path = std::env::var("OPENKART_P3563_DATA").map_err(|e| e.to_string())?;
    let (mut pack, _) = RacePack::discover(Path::new(&path), Region::Cn, &mut |_| {})?;
    let no_bonus = pack.story_mission("chapter_fengshen2:12")?;
    assert!(no_bonus.checkpoint.is_none());
    let slot = &no_bonus.items.as_ref().unwrap().attack_slot;
    assert_eq!((slot.count, slot.pickup_id), (0, 6));
    let mut m = pack.story_mission("Castle_Episode1:5")?;
    assert_eq!(m.report.opponents, 1);
    pack.prepare_story_kart(&mut m, "DolphintubeXUN")?;
    let bank = &m.items.as_ref().unwrap().bank;
    assert_eq!(bank.rules.karts[0], 1555);
    assert!(bank.rules.bonuses.values().all(|b| b.opening.is_empty()));
    pack.prepare_story_kart(&mut m, "solid4")?;
    let story = m.items.as_mut().unwrap();
    let items = &mut story.bank;
    assert_eq!(items.rules.karts, [19, 24]);
    assert_eq!(
        items
            .rules
            .bonuses
            .values()
            .filter(|b| !b.transforms.is_empty())
            .count(),
        246
    );
    assert_eq!(
        items
            .rules
            .bonuses
            .values()
            .map(|b| b.transforms.len())
            .sum::<usize>(),
        609
    );
    let kart = &items.rules.bonuses[&773];
    assert_eq!(kart.convert("waterBomb", 19), "infectedBomb");
    assert_eq!(kart.convert("waterBomb", 20), "waterBomb");
    assert_eq!(kart.convert("banana", 99), "waterMine");
    assert_eq!(items.rules.bonuses[&1030].convert("banana", 99), "mine");
    assert_eq!(
        items.rules.bonuses[&1410].convert("rocket", 99),
        "tigerRocket"
    );
    assert_eq!(
        items.rules.bonuses[&1453].convert("magnet", 99),
        "superMagnet"
    );
    assert!(items.rules.bonuses[&1380].applies("useTwoRocket", 99));
    assert_eq!(
        items.rules.bonuses[&1380].convert("waterFly", 99),
        "snowWaterFly"
    );
    let names: std::collections::BTreeSet<_> = items
        .rules
        .bonuses
        .values()
        .flat_map(|b| b.transforms.iter())
        .filter(|(src, _)| {
            matches!(
                src.as_str(),
                "booster"
                    | "shield"
                    | "rocket"
                    | "ufo"
                    | "waterFly"
                    | "waterBomb"
                    | "magnet"
                    | "angel"
            )
        })
        .map(|(_, v)| v.0.clone())
        .collect();
    items.load_items(
        pack.prepared.as_mut().unwrap(),
        names.iter().cloned().collect(),
    )?;
    let missing = names
        .iter()
        .filter(|n| n.as_str() != "booster" && !items.rules.defs.contains_key(*n))
        .collect::<Vec<_>>();
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(items.rules.defs["protectShield"].affect_ms, 4000);
    assert_eq!(items.rules.defs["superShield"].use_ms, 2000);
    let magnet = &items.rules.defs["superMagnet"];
    assert_eq!((magnet.use_ms, magnet.life("shield")), (3000, 3000));
    assert_eq!((magnet.life("set"), magnet.affect_ms), (0, 0));
    assert_eq!(items.rules.balloon_lives, [1000, 1000]);
    assert_eq!(items.rules.defs["rocket"].small_ms, Some(1000));
    assert!(items.media.models.contains_key("cube") && items.media.models.contains_key("eaten"));
    assert!(items.media.sounds.contains_key("eaten"));
    assert!(items
        .pool()
        .iter()
        .all(|s| s == "booster" || items.rules.defs.contains_key(s)));
    story.game.cars[0].slot = Some(game::Item::Rocket);
    story.reset();
    assert!(story.game.cars[0].slot.is_none());
    assert_eq!(pack.story_mission("chapter_olympos:5")?.report.opponents, 5);
    assert_eq!(
        pack.story_mission("chapter_northeu:1")?
            .pursuit
            .unwrap()
            .rules
            .start_offset_ms(),
        -1500
    );
    assert!(
        pack.story_mission("Castle_Episode1:1")?
            .pursuit
            .unwrap()
            .rules
            .start_offset_ms()
            > 0
    );
    assert_eq!(
        pack.story_mission("Castle_Episode1:2")?.report.limit_ms,
        Some(112000)
    );
    Ok(())
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_story_npc_schedule_keeps_players_pool_separate() -> Result<(), String> {
    let path = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("missing P3563 package")?;
    let (mut pack, _) = RacePack::discover(path.as_ref(), Region::Cn, &mut |_| {})?;
    // Neither mission list matches the misspelled shield token.
    let items = pack.story_mission("chapter_nymph:17:0")?.items.unwrap();
    assert!(!items.bank.rules.draws.names().any(|name| name == "shield"));
    let ai = items.game.story_ai.unwrap();
    assert_eq!(
        ai.items().collect::<Vec<_>>(),
        [
            game::Item::Ufo,
            game::Item::WaterFly,
            game::Item::Rocket,
            game::Item::WaterBomb
        ]
    );
    // Omitted isAiItemFree defaults to true, even for a shorter player list.
    let free = pack.story_mission("mecha_3:9:0")?.items.unwrap();
    assert_eq!(free.game.story_ai, Some(game::StoryAi::new(4, true, "")));
    assert!(!free.bank.rules.draws.names().any(|name| name == "mine"));
    // A disabled schedule still selects the zero-capacity NPC path.
    let disabled = pack.story_mission("chapter3:5:0")?.items.unwrap();
    assert_eq!(disabled.game.story_ai.unwrap().items().count(), 0);
    Ok(())
}

impl StoryItems {
    fn advance_attack_flights(&mut self, now: u32, p: Point) {
        for shot in &mut self.game.casts {
            if shot.hit {
                continue;
            }
            if let Some(f) = &mut shot.flight {
                f.update(
                    now.into(),
                    &matrix(p),
                    Some(&matrix(self.target_points[shot.target - 1])),
                );
            }
            if now >= shot.impact {
                shot.hit = true;
                self.live_targets[shot.target - 1] = false;
                self.bank.media.cues.push("rocket-hit".into());
            }
        }
        self.game.casts.retain(|c| c.end > now);
    }

    fn publish_attack_view(&mut self, now: u32) {
        self.bank.media.targets.clone_from(&self.live_targets);
        self.game.now = now;
        self.bank.media.view = self.game.presentation();
        self.bank.media.view.aims[self.bank.media.focus] = self.attack_slot.aim;
    }

    // Existing projectiles keep moving during the result hold. Do not
    // accept input, collect cubes or revise the already decided report.
    pub(crate) fn present_result(&mut self, now: u32, p: Point) {
        if self.p3563_attack && !self.game.casts.is_empty() && now > self.game.now {
            self.advance_attack_flights(now, p);
            self.publish_attack_view(now);
        } else if self.p3563_ai_items && !self.school {
            let media = &mut self.bank.media;
            media.positions[0] = p;
            if self
                .game
                .advance_result_timers(&self.bank.rules, &media.positions, now)
            {
                media.accept_view(self.game.presentation(), now);
            }
        }
    }

    pub fn attack_step<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        stats: &mut Stats,
    ) -> Result<(), String> {
        let now = s.last.elapsed_ms as u32;
        let p = s.last.position;
        self.bank.media.positions[0] = p;
        self.bank.media.cues.clear();

        for (index, &pos) in self.bank.rules.cubes.iter().enumerate() {
            if self.bank.media.story_single_use_cubes && self.pickup_ms[index] != 0 {
                continue;
            }
            if self.pickup_ms[index] <= now && diff(p, pos) <= self.bank.rules.radius.powi(2) {
                self.pickup_ms[index] = now + self.bank.rules.cube_ms;
                self.bank.media.cubes[index].ready = self.pickup_ms[index];
                self.attack_slot.pickup();
                stats.collected += 1;
                self.bank.media.cues.push("eaten".into());
            }
        }
        self.advance_attack_flights(now, p);
        let pressed = self.take_use(s)?;
        let slot = &mut self.attack_slot;
        if s.story_cancel || s.last.reset_kart_action || s.last.finished {
            slot.aim = game::Aim::Idle;
        } else if slot.id == 7 && (slot.aim != game::Aim::Idle || (pressed && slot.count > 0)) {
            let mut body = [0.; 15];
            body[..3].copy_from_slice(&p);
            body[9..12].copy_from_slice(&s.last.right);
            body[12..].copy_from_slice(&s.last.forward);
            let sight = openkart_rules::magnet::MagnetBody::from_words(&body);
            let targets = self
                .target_points
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, _)| {
                    self.live_targets[*i] && !self.game.casts.iter().any(|c| c.target == *i + 1)
                })
                .map(|(i, q)| (i + 1, q));
            let aim = if self.p3563_attack {
                slot.aim.acquire(sight, p, targets, true)
            } else {
                match game::Aim::Idle.acquire(sight, p, targets, false) {
                    game::Aim::Tracking(i, _) => game::Aim::Locked(i),
                    aim => aim,
                }
            };
            let released = slot.rocket(pressed, s.story_held != 0, aim, self.p3563_attack);
            if let Some(i) = released
                .and_then(game::Aim::locked)
                .filter(|&i| self.live_targets[i - 1])
            {
                let q = self.target_points[i - 1];
                let d = self
                    .bank
                    .rules
                    .defs
                    .get("rocket")
                    .ok_or("missing rocket definition")?;
                let flight = ItemFlightState::new(
                    FlightKind::parse("rocket")?,
                    now.into(),
                    d.use_ms.into(),
                    matrix(p),
                    Some([q[0], -q[2], q[1]]),
                )?;
                self.game.casts.push(Cast {
                    id: now as u64,
                    warned: false,
                    headband_pending: false,
                    launched: true,
                    impact_anchor: None,
                    owner_trigger_at: None,
                    mine_up: None,
                    mine_launch: None,
                    banana_pose: None,
                    cloud: None,
                    contacts: 0,
                    siren_guarded: 0,
                    phase: "hit",
                    flight: Some(flight),
                    owner: 0,
                    item: game::Item::Rocket,
                    start: now,
                    from: p,
                    target: i,
                    impact: now + d.use_ms,
                    end: now + d.use_ms + d.affect_ms,
                    hit: false,
                });
                stats.used += 1;
                self.bank.media.cues.push("rocket".into());
                self.bank.media.release(0);
            } else if self.p3563_attack && released.is_some() {
                self.bank.media.cues.push("rocket-misfire".into());
                self.bank.media.release(0);
            }
        } else if slot.id == 6
            && pressed
            && slot.count > 0
            && (!self.p3563_attack || s.last.item_booster_ready)
        {
            s.engine
                .story_local_item(
                    s.session,
                    s.race,
                    "booster",
                    [0.; 3],
                    f64::from(s.item_parameters?.boost_ms),
                )
                .map_err(|e| e.to_string())?;
            slot.count -= 1;
            stats.used += 1;
        }
        if self
            .live_targets
            .iter()
            .zip(&self.target_points)
            .any(|(&live, &q)| live && diff(p, q) < self.target_radius.powi(2))
        {
            s.engine
                .story_local_item(s.session, s.race, "stop", [0.; 3], 0.)
                .map_err(|e| e.to_string())?;
        }
        stats.targets = self.live_targets.len();
        stats.destroyed = self.live_targets.iter().filter(|&&live| !live).count();

        stats.model_count = self.bank.media.models.len();
        stats.sound_count = self.bank.media.sounds.len();
        stats.cubes = self.bank.rules.cubes.len();
        self.publish_attack_view(now);
        self.bank.media.poses = self
            .bank
            .media
            .positions
            .iter()
            .copied()
            .map(matrix)
            .collect();
        self.publish_slot(s, stats);
        Ok(())
    }

    pub(super) fn publish_slot<E: RaceEngine>(&self, s: &mut NativeSession<E>, stats: &mut Stats) {
        // The countdown displays the slot but does not queue use for the first pickup.
        if self.p3563_attack && s.last.elapsed_ms <= 0. {
            s.story_use = false;
            s.story_held = 0;
        }
        let slot = &self.attack_slot;
        s.last.slot_count = 1;
        s.last.slots = [slot.icon(), -1., -1.];
        stats.ammo = slot.count;
        stats.inventory.clear();
        if slot.count > 0 {
            stats.inventory.push(match slot.id {
                6 => "booster".into(),
                7 => "rocket".into(),
                id => id.to_string(),
            });
        }
    }
}

struct StoryCourse<'a, E: RaceEngine> {
    session: &'a mut NativeSession<E>,
    routes: [u32; game::STORY_SEATS],
}

impl<E: RaceEngine> StoryCourse<'_, E> {
    fn frame(&mut self, owner: usize, ahead: f64) -> Result<[f64; 9], &'static str> {
        let s = &mut self.session;
        s.engine
            .story_item_frame(s.session, s.race, self.routes[owner], ahead)
            .map_err(|_| "Missing story item route sample")
    }
}

impl<E: RaceEngine> game::ItemCourse for StoryCourse<'_, E> {
    fn ahead(&mut self, owner: usize, ahead: f64) -> Result<Point, &'static str> {
        let [x, y, z, ..] = self.frame(owner, ahead)?;
        Ok([x, -z, y])
    }

    fn cloud_frame(&mut self, owner: usize) -> Result<[f64; 9], &'static str> {
        self.frame(owner, 0.)
    }

    fn barriers(
        &mut self,
        leader: usize,
        ahead: f64,
        spread: f64,
    ) -> Result<Option<Vec<[f64; 16]>>, &'static str> {
        let s = &mut self.session;
        s.engine
            .story_item_barriers(s.session, s.race, self.routes[leader], ahead, spread)
            .map(Some)
            .map_err(|_| "Missing story barricade route sample")
    }

    fn traps(
        &mut self,
        owner: usize,
        car: &Racer,
        item: game::Item,
    ) -> Result<Option<Vec<game::TrapSite>>, &'static str> {
        if !item.projected_trap() {
            return Ok(None);
        }
        let s = &mut self.session;
        s.engine
            .story_projected_traps(s.session, s.race, self.routes[owner], car, item)
            .map(Some)
            .map_err(|_| "Story trap projection failed")
    }
}

impl StoryItems {
    pub(super) fn publish_standings<E: RaceEngine>(
        &mut self,
        s: &NativeSession<E>,
        others: &[ScenarioObservation],
    ) -> Result<(), String> {
        if !self.p3563_ai_items || self.school {
            return Ok(());
        }
        let Some(ai) = self.game.story_ai.as_mut() else {
            return Ok(());
        };
        // step has already validated the field size. A finished opponent
        // ends the mission, so only running standings feed another request.
        let mut keys = [(0, 0, 0.); game::STORY_SEATS];
        let local = &s.last;
        keys[0] = ranking_keys(
            s,
            local.route_lap,
            local.section as usize,
            local.local_distance,
        )?;
        for (key, other) in keys[1..].iter_mut().zip(others) {
            let route = &other.route;
            *key = ranking_keys(
                s,
                route.lap as i32,
                route.section() as usize,
                route.local_distance,
            )?;
        }
        ai.publish_standings(&keys[..=others.len()]);
        Ok(())
    }

    pub fn step<E: RaceEngine>(
        &mut self,
        s: &mut NativeSession<E>,
        id: u32,
        others: &[ScenarioObservation],
        eligible: bool,
        stats: &mut Stats,
    ) -> Result<(), String> {
        // A school partner can cross a scripted gate before GO. Keep
        // the same absolute clock for the fleet, item effects and releases.
        let school = self.school;
        let now = if school {
            s.last.time_ms
        } else {
            s.last.elapsed_ms
        } as u32;
        let mut parameters = s.item_parameters?;
        if self.p3563_ai_items && !school {
            // The mission sets the inventory size. Boost durations still come from the kart.
            parameters.capacity = 2;
        }
        self.bank.media.cues.clear();
        motion::update(s, &mut self.game.casts, now)?;
        if others.len() >= game::STORY_SEATS || others.len() + 1 != self.bank.rules.karts.len() {
            return Err("story opponent count changed".into());
        }
        let mut field = Vec::with_capacity(self.bank.rules.karts.len());
        let mut routes = [0; game::STORY_SEATS];
        let local_press = self.take_use(s)?;
        for i in 0..self.bank.rules.karts.len() {
            let (pos, anchor, distance, pressed, route) = if i == 0 {
                let f = &s.last;
                (
                    f.position,
                    kart_pose(f.position, f.right, f.forward, f.up),
                    f.continuous_distance,
                    local_press,
                    0,
                )
            } else {
                let o = &others[i - 1];
                let [x, y, z] = o.position.values();
                (
                    [x, z, -y],
                    o.kart_anchor(false),
                    o.route.distance,
                    false,
                    o.route_actor,
                )
            };
            routes[i] = route;
            self.bank.media.positions[i] = pos;
            self.bank.media.poses[i] = anchor;
            field.push(Racer {
                pos,
                anchor,
                distance,
                pressed,
                booster_ready: i != 0 || s.last.item_booster_ready,
                held: i == 0 && s.story_held != 0,
                cancel: i == 0 && s.story_cancel,
                slot: i as u8,
                finish_ms: None,
                active: now > 0 && (i != 0 || eligible),
                team: (school && self.bank.media.teams).then_some(if i < 2 { 1 } else { 2 }),
                parameters: if school && self.bank.media.teams && i > 1 {
                    game::ItemParameters::SCHOOL_RIVAL
                } else if i != 0 && (school || self.initial_ai.is_some()) {
                    npc_parameters(&others[i - 1])
                } else {
                    parameters
                },
                balloon: if i == 0 {
                    self.bank.rules.balloon
                } else {
                    None
                },
            });
        }
        // Fixtures can supply the other players' button state and teams.
        // Target selection, launches and effects still belong to the solver.
        #[cfg(feature = "fixture-injection")]
        for (i, car) in field.iter_mut().enumerate() {
            if !school {
                car.team = self
                    .fixture_teams
                    .map(|mask| ((u16::from(mask) >> i) & 1) as u8);
            }
            if i > 0 && u16::from(self.fixture_hold) & (1 << i) != 0 {
                car.held = true;
                car.pressed = true;
            }
        }
        #[cfg(test)]
        {
            stats.input_masks = field.iter().fold((0, 0), |(press, hold), car| {
                (
                    press | (u16::from(car.pressed) << car.slot),
                    hold | (u16::from(car.held) << car.slot),
                )
            });
            stats.npc_boost = None;
        }
        for key in s.story_directions.drain(..) {
            self.game.talisman_press(0, key, now);
        }
        let actions = self.game.tick_story_course(
            &self.bank.rules,
            &field,
            now,
            u64::from(now / crate::TICK_MS),
            0,
            &mut StoryCourse { session: s, routes },
        )?;
        for action in actions {
            match action {
                Action::AnimalBoost(0, life_ms) => {
                    s.engine
                        .story_item_reaction(
                            s.session,
                            s.race,
                            openkart_simulation::race_driver::ItemReaction::AnimalBoost { life_ms },
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::Boost(0, life_ms) => {
                    s.engine
                        .story_item_reaction(
                            s.session,
                            s.race,
                            openkart_simulation::race_driver::ItemReaction::Boost { life_ms },
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::SirenBoost(0, life_ms) => {
                    s.engine
                        .story_item_reaction(
                            s.session,
                            s.race,
                            openkart_simulation::race_driver::ItemReaction::SirenBoost { life_ms },
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::SuperShieldBoost(0, life_ms) => {
                    s.engine
                        .story_item_reaction(
                            s.session,
                            s.race,
                            openkart_simulation::race_driver::ItemReaction::SuperShieldBoost {
                                life_ms,
                            },
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::Pull(0, force) => {
                    s.engine
                        .story_item_reaction(
                            s.session,
                            s.race,
                            openkart_simulation::race_driver::ItemReaction::Pull { force },
                        )
                        .map_err(|e| e.to_string())?;
                }
                Action::Pull(i, force) => {
                    s.engine
                        .story_fleet_command(id, ScenarioRequest::pull(i - 1, force))
                        .map_err(|e| e.to_string())?;
                }
                // Route-driven NPCs use their own timed boost without pedal input.
                Action::Boost(i, life)
                | Action::AnimalBoost(i, life)
                | Action::SuperShieldBoost(i, life)
                | Action::SirenBoost(i, life) => {
                    #[cfg(test)]
                    {
                        stats.npc_boost = Some((i, life));
                    }
                    s.engine
                        .story_fleet_command(id, ScenarioRequest::boost(i - 1, now, life))
                        .map_err(|e| e.to_string())?;
                }
                Action::Impact(index) => {
                    let c = &mut self.game.casts[index];
                    if school && c.target > 1 && c.item == game::Item::Rocket && c.phase == "small"
                    {
                        let op = ScenarioRequest::item(
                            c.target - 1,
                            u32::from(c.item.slot_id()),
                            now,
                            c.end,
                            false,
                            c.id,
                        );
                        s.engine
                            .story_fleet_command(id, op)
                            .map_err(|e| e.to_string())?;
                        stats.reduced_hits += 1;
                        continue;
                    }
                    self.bank
                        .motion
                        .0
                        .get_mut(c.item.name())
                        .ok_or("Missing item impact definition")?
                        .hit(s, id, c, now, others)?;
                }
                Action::Balloon(0, reduced) => {
                    stats.balloon_pops += 1;
                    stats.reduced_hits += u32::from(reduced);
                }
                Action::Balloon(..) => (),
            }
        }
        stats.model_count = self.bank.media.models.len();
        stats.sound_count = self.bank.media.sounds.len();
        stats.cubes = self.bank.rules.cubes.len();
        stats.extra_shots = self.game.doubles;
        stats.rewards = self.game.awards;
        stats.conversions = self
            .bank
            .rules
            .bonuses
            .get(&self.bank.rules.karts[0])
            .map_or(0, |v| v.transforms.len());
        let mut used = BTreeSet::new();
        for e in &self.game.events {
            match e.outcome {
                game::Outcome::Pickup(_) if e.owner == 0 => stats.collected += 1,
                game::Outcome::Cast if used.insert(e.owner) => {
                    if e.owner == 0 {
                        stats.used += 1;
                    } else {
                        stats.ai_used += 1;
                    }
                }
                game::Outcome::Blocked => stats.blocked += 1,
                game::Outcome::Hit => stats.hits += 1,
                _ => (),
            }
        }
        self.bank.media.accept_view(self.game.presentation(), now);
        stats.warnings += self
            .bank
            .media
            .cues
            .iter()
            .filter(|k| k.contains("-warn"))
            .count() as u32;
        s.last.slot_count = parameters.capacity as u32;
        (s.last.slots, s.last.slot_disabled) = self.bank.media.view.slots[0];
        stats.inventory = self.game.cars[0].names().map(str::to_owned).collect();
        Ok(())
    }
}

#[cfg(test)]
mod stage_tests;
