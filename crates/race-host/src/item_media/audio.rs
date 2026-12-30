//! Bind the sound of the object, its user and its target independently. The
//! desktop drains the keys once per update, after all simultaneous casts.
use super::{attr, definition, label, BTreeMap, Client, Profile, ResourceIssue, Value};
use crate::host::map_items::lookup_sound;

type Sounds = BTreeMap<String, String>;
type CueCandidate<'a> = (&'a str, &'static str, &'a str);

// Only a missing cue followed by a legal alternative is routine. Keep
// read/validation failures visible even when a later bank supplies the cue.
fn choose_sound<'a, T>(
    candidates: impl IntoIterator<Item = CueCandidate<'a>>,
    mut find: impl FnMut(&str) -> Result<Option<T>, String>,
) -> Option<String> {
    let mut failures = Vec::new();
    let selected = candidates.into_iter().find_map(|(root, field, stem)| {
        match lookup_sound(root, stem, &mut find) {
            Ok(path) => Some(path),
            Err(issue) => {
                failures.push((root, field, stem, issue));
                None
            }
        }
    });
    for (root, field, stem, issue) in failures {
        if issue == ResourceIssue::Missing && selected.is_some() {
            continue;
        }
        // Use only the virtual bank and filename, never the archive error.
        let fallback = selected.as_deref().and_then(|path| {
            let (root, file) = path.rsplit_once('/')?;
            let (_, bank) = root.rsplit_once('/')?;
            Some(format!("{}/{}", label(bank), label(file)))
        });
        issue.warn(
            label(root),
            &format!("{field}.{}", label(stem)),
            fallback.as_deref().unwrap_or("silence"),
        );
    }
    selected
}

fn row_candidates<'a>(kind: &'a str, node: &'a Value) -> impl Iterator<Item = CueCandidate<'a>> {
    ["itemFx", "firedFx", "firingFx"]
        .into_iter()
        .filter_map(move |field| Some((kind, field, attr(node, field)?)))
}

pub(super) fn row_sound(client: &mut Client<'_>, kind: &str, node: &Value) -> Option<String> {
    choose_sound(row_candidates(kind, node), |path| client.find_exact(path))
}

// Some tables refer to a cue in another item's bank, e.g. the fly's
// EscapeAffect uses the same "trapped" clip as the water bomb.
fn banks<'a>(root: &'a str, stem: &'a str) -> impl Iterator<Item = CueCandidate<'a>> {
    let family = match (root, stem) {
        (_, "shield") => Some("shield"),
        ("oil", "eat" | "firing") => Some("banana"),
        (_, "trapped") => Some("waterBomb"),
        _ => None,
    };
    std::iter::once(root)
        .chain(family)
        .map(move |bank| (bank, "sound", stem))
}

fn resolve(client: &mut Client<'_>, root: &str, stem: &str) -> Option<String> {
    choose_sound(banks(root, stem), |path| client.find_exact(path))
}

fn key(name: &str, phase: &str) -> String {
    match phase {
        "use" => name.to_owned(),
        "eaten" | "balloon-0" | "balloon-1" => phase.to_owned(),
        _ => format!("{name}-{phase}"),
    }
}

pub(super) fn bind(
    client: &mut Client<'_>,
    sounds: &mut Sounds,
    name: &str,
    profile: &Profile<'_>,
    ordinary_p3563_room_display: bool,
) {
    let root = profile.root;
    for &(state, row) in &profile.states {
        if state == "Aim" {
            for (i, phase) in ["aiming", "inrange", "ontarget", "misfire"]
                .iter()
                .enumerate()
            {
                if let Some(path) =
                    attr(row, &format!("auxFx{i}")).and_then(|stem| resolve(client, root, stem))
                {
                    sounds.insert(key(name, phase), path);
                }
            }
        }
        // Audio also names cues for states with no rule duration or model.
        // The numbered coke rocket state retains its literal sound key.
        let raw = state.strip_prefix("State").unwrap_or(state);
        let phase = match raw {
            "Alert" => "warn",
            "EscapeTerm" => "escape",
            "5" => "5",
            _ => match definition::phase(name, root, state) {
                Some(phase) => phase,
                None => &raw.to_ascii_lowercase(),
            },
        };
        // The receiving kart carries the payload. Its timer and blast
        // belong to that listener, even though the fly retains its owner.
        let (phase, item_role) = match (root, phase) {
            ("timeFlyBomb", "use") => ("countdown", ":target"),
            ("timeFlyBomb", "set") => ("set", ":target"),
            ("timeFlyBomb", _) if phase != "hit" => continue,
            _ => (phase, ""),
        };
        let base = key(name, phase);
        // For Eat, the firing kart is the one consuming the obstacle.
        let firing = if matches!(phase, "eat" | "eatBonus") {
            ":target"
        } else {
            ":owner"
        };
        for (field, role) in [
            ("itemFx", item_role),
            ("firingFx", firing),
            ("firedFx", ":target"),
        ] {
            let Some(stem) = attr(row, field).filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(path) = resolve(client, root, stem) {
                sounds.insert(format!("{base}{role}"), path);
            }
        }
    }
    // The accompanying shield profile supplies its own guard sound.
    if name == "superMagnet" && root == "magnet" {
        return;
    }
    let rocket = root == "rocket" || root.ends_with("Rocket");
    if rocket {
        // Some transformed rockets have empty Affect and AffectSmall rows
        // but still supply their own explosion in the sound bank.
        for phase in ["hit", "small"] {
            if !has_phase(sounds, name, phase) {
                if let Some(path) = resolve(client, root, "exploding") {
                    sounds.insert(key(name, phase), path);
                }
            }
        }
    }
    // Empty states may still have a distinct victim clip in the item bank.
    let hit_stem = match root {
        "ufo" => Some("normalAffecting"),
        "honeyBee" => Some("rocketuse"),
        _ => None,
    };
    if !has_phase(sounds, name, "hit") {
        if let Some(path) = hit_stem.and_then(|stem| resolve(client, root, stem)) {
            sounds.insert(key(name, "hit") + ":target", path);
        }
    }
    if root == "ufo" && !has_phase(sounds, name, "headband") {
        if let Some(path) = resolve(client, root, "headBandAffecting") {
            sounds.insert(key(name, "headband") + ":target", path);
        }
    }
    if !has_phase(sounds, name, "guard") {
        for role in ["", ":owner", ":target"] {
            if let Some(path) = sounds.get(&(key(name, "special") + role)).cloned() {
                sounds.insert(key(name, "guard") + role, path);
            }
        }
    }
    if !has_phase(sounds, name, "guard") {
        if let Some(path) = resolve(client, "shield", "shield") {
            sounds.insert(key(name, "guard") + ":target", path);
        }
    }
    // These P3563 projectiles play at launch for both drivers. Keep
    // the approach event for the HUD without aliasing the launch sound.
    if (rocket || root.ends_with("Fly") || matches!(root, "honeyBee" | "snowman"))
        && root != "lionMaskRocket"
        && !(ordinary_p3563_room_display
            && matches!(
                name,
                "waterFly"
                    | "rocket"
                    | "goldRocket"
                    | "candyRocket"
                    | "dinoEggRocket"
                    | "foxTailRocket"
                    | "snowWaterFly"
                    | "infectedWaterFly"
                    | "waterbombFly"
                    | "honeyBee"
            ))
        && !has_phase(sounds, name, "warn")
    {
        if let Some(path) = sounds.get(name).cloned() {
            sounds.insert(key(name, "warn"), path);
        }
    }
}

fn has_phase(sounds: &Sounds, name: &str, phase: &str) -> bool {
    let base = key(name, phase);
    ["", ":owner", ":target"]
        .iter()
        .any(|role| sounds.contains_key(&format!("{base}{role}")))
}

pub(super) fn ufo_impact(
    view: &super::ItemView,
    cue: &openkart_rules::race_items::PhaseEvent,
) -> &'static str {
    // apply_hit projects a shortened drag through the first millisecond
    // past 1700. The history alone carries no headgear roll.
    let shortened = view.active.iter().any(|row| {
        Some(row.item) == cue.item
            && row.phase == cue.phase
            && row.owner == cue.owner
            && row.target == cue.target
            && row.at == cue.time
            && row.until.checked_sub(row.at) == Some(1701)
    });
    if shortened {
        "headband"
    } else {
        "hit"
    }
}

#[derive(Clone, Copy)]
pub(super) enum Listener {
    Driver(usize),
    Observer(usize),
}

pub(super) fn emit(
    sounds: &Sounds,
    cues: &mut Vec<String>,
    name: &str,
    phase: &str,
    owner: usize,
    target: usize,
    listener: Listener,
) {
    let focus = match listener {
        Listener::Driver(slot) => slot,
        Listener::Observer(slot) => {
            // Observer cars hear shared cast/hit tracks. Local aiming and the
            // driver's delayed approach prompt must not play over the launch.
            if matches!(
                phase,
                "aiming" | "inrange" | "ontarget" | "misfire" | "warn"
            ) {
                return;
            }
            slot
        }
    };
    if owner != focus && target != focus || phase == "warn" && (owner == focus || target != focus) {
        return;
    }
    let phase = if phase == "special" && !has_phase(sounds, name, phase) {
        "guard"
    } else {
        phase
    };
    let base = key(name, phase);
    for (role, audible) in [
        ("", true),
        (":owner", owner == focus),
        (":target", target == focus),
    ] {
        if !audible {
            continue;
        }
        let id = format!("{base}{role}");
        let Some(path) = sounds.get(&id) else {
            continue;
        };
        // The live lock snapshot owns this sample. Replaying cue history
        // after a skipped frame must never resurrect an expired cast.
        if path.eq_ignore_ascii_case("sound_/fx/item/magnet/using.ogg") {
            continue;
        }
        if phase == "use"
            && matches!(listener, Listener::Driver(_))
            && owner != focus
            && (name == "lionMaskRocket"
                || sounds.get(&key(name, "warn")) == Some(path)
                || sounds.get(&(key(name, "warn") + ":target")) == Some(path))
        {
            continue;
        }
        // Multiple roles in one launch may reference the same sample.
        if !cues.iter().any(|queued| sounds.get(queued) == Some(path)) {
            cues.push(id);
        }
    }
}

#[cfg(test)]
use super::game::{should_warn, Cast};
#[cfg(all(test, feature = "desktop"))]
impl super::RaceItems {
    pub(crate) fn all_item_cues(client: &mut Client<'_>) -> Result<Self, String> {
        let mut bank = Self::for_field(
            client,
            "desert_I01",
            vec![0],
            false,
            super::Purpose::Story,
            &[],
        )?;
        bank.load_all_gear(client)?;
        // Boosters play via the kart's propulsion audio. All other pickups,
        // kart conversions and chained rewards should have their own cue.
        for name in bank.rules.defs.keys() {
            let phase = match name.as_str() {
                "shield" | "superShield" => "guard",
                "sirenShield" => "siren",
                "scanning" => "hit",
                _ => "use",
            };
            assert!(
                has_phase(&bank.media.sounds, name, phase),
                "no {phase} sound for {name}"
            );
        }
        Ok(bank)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_stems_missing_sounds_and_read_errors_are_distinct() {
        let invalid =
            lookup_sound::<()>("oil", "/private/pack", |_| panic!("invalid stem queried"));
        assert_eq!(invalid, Err(ResourceIssue::Incompatible("invalid-stem")));
        assert_eq!(
            lookup_sound("oil", "eat", |_| Ok(None::<()>)),
            Err(ResourceIssue::Missing)
        );
        let mut reads = 0;
        let result = lookup_sound::<()>("oil", "eat", |_| {
            reads += 1;
            Err("/private/pack".into())
        });
        assert_eq!(result, Err(ResourceIssue::ReadError));
        assert_eq!(reads, 1);
    }

    #[test]
    fn authored_then_shared_then_family_preserve_exact_cue_paths() {
        let order = [
            "sound_/fx/item/oil/eat.ogg",
            "sound_/fx/item/oil/eat.flac",
            "sound_/fx/item/eat.ogg",
            "sound_/fx/item/eat.flac",
            "sound_/fx/item/banana/eat.ogg",
            "sound_/fx/item/banana/eat.flac",
        ];
        for index in 0..order.len() {
            let selected = choose_sound(banks("oil", "eat"), |path| {
                Ok(order[index..].contains(&path).then_some(()))
            });
            assert_eq!(selected.as_deref(), Some(order[index]));
        }
        for (root, cue, family) in [
            ("oil", "firing", "banana"),
            ("fly", "trapped", "waterBomb"),
            ("rocket", "shield", "shield"),
        ] {
            let expected = format!("sound_/fx/item/{family}/{cue}.ogg");
            let selected = choose_sound(banks(root, cue), |path| {
                if path == expected {
                    Ok(Some(()))
                } else {
                    Err("archive read".into())
                }
            });
            assert_eq!(selected, Some(expected));
            assert!(ResourceIssue::ReadError
                .new_warning(
                    root,
                    &format!("sound.{cue}"),
                    &format!("{family}/{cue}.ogg")
                )
                .is_none());
        }
    }

    #[test]
    fn cube_and_balloon_try_the_next_authored_column_after_failure() {
        let row = crate::assets::read_pack_document(
            br#"<?xml version="1.0" encoding="UTF-16"?><state itemFx="../bad" firedFx="hit" firingFx="launch"/>"#,
        ).unwrap();
        let chosen = choose_sound(row_candidates("itemCube", &row), |_| Ok(Some(())));
        assert_eq!(chosen.as_deref(), Some("sound_/fx/item/itemCube/hit.ogg"));
        let chosen = choose_sound(row_candidates("balloon", &row), |path| {
            if path.ends_with("hit.ogg") {
                Err("read failed".into())
            } else {
                Ok(Some(()))
            }
        });
        assert_eq!(chosen.as_deref(), Some("sound_/fx/item/balloon/launch.ogg"));
    }

    #[test]
    fn magnet_history_preserves_aim_but_cannot_restart_a_lock() {
        let sounds = Sounds::from([
            ("magnet".into(), "sound_/fx/item/magnet/using.ogg".into()),
            (
                "magnet-aiming".into(),
                "sound_/fx/item/magnet/aiming.ogg".into(),
            ),
        ]);
        let mut cues = vec![];
        emit(
            &sounds,
            &mut cues,
            "magnet",
            "aiming",
            0,
            1,
            Listener::Driver(0),
        );
        emit(
            &sounds,
            &mut cues,
            "magnet",
            "use",
            0,
            1,
            Listener::Driver(0),
        );
        emit(
            &sounds,
            &mut cues,
            "magnet",
            "use",
            1,
            0,
            Listener::Driver(0),
        );
        assert_eq!(cues, ["magnet-aiming"]);
    }

    #[test]
    fn incoming_clip_is_timed_once_for_the_victim_and_immediate_for_the_owner() {
        let sounds = Sounds::from([
            ("waterFly".into(), "flight".into()),
            ("waterFly-warn".into(), "flight".into()),
            ("waterFly-hit:target".into(), "bubble".into()),
        ]);
        let mut cues = vec![];
        emit(
            &sounds,
            &mut cues,
            "waterFly",
            "use",
            0,
            1,
            Listener::Driver(0),
        );
        emit(
            &sounds,
            &mut cues,
            "waterFly",
            "warn",
            0,
            1,
            Listener::Driver(0),
        );
        assert_eq!(cues, ["waterFly"]);
        cues.clear();
        emit(
            &sounds,
            &mut cues,
            "waterFly",
            "use",
            1,
            0,
            Listener::Driver(0),
        );
        assert!(cues.is_empty());
        let mut cast = Cast {
            id: 1,
            start: 350,
            impact: 2350,
            end: 3350,
            owner: 1,
            target: 0,
            hit: false,
            warned: false,
            headband_pending: false,
            launched: true,
            contacts: 0,
            siren_guarded: 0,
            impact_anchor: None,
            owner_trigger_at: None,
            mine_up: None,
            mine_launch: None,
            banana_pose: None,
            cloud: None,
            phase: "hit",
            flight: Some(
                super::super::ItemFlightState::new(
                    super::super::FlightKind::WaterFly,
                    350.,
                    2000.,
                    super::super::identity_mat4(),
                    None,
                )
                .unwrap(),
            ),
            item: openkart_rules::race_items::Item::WaterFly,
            from: [0.; 3],
        };
        assert!(!should_warn(&cast, 1349));
        assert!(!should_warn(&cast, 2350));
        assert!(should_warn(&cast, 1412));
        emit(
            &sounds,
            &mut cues,
            cast.item.name(),
            "warn",
            1,
            0,
            Listener::Driver(0),
        );
        cast.warned = true;
        assert!(!should_warn(&cast, 1800));
        assert_eq!(cues, ["waterFly-warn"]);
        cues.clear();
        emit(
            &sounds,
            &mut cues,
            cast.item.name(),
            "hit",
            1,
            0,
            Listener::Driver(0),
        );
        assert_eq!(cues, ["waterFly-hit:target"]);
    }

    #[test]
    fn immunity_prefers_the_special_clip_but_can_use_regular_defense() {
        let sounds = Sounds::from([
            ("waterBomb-guard:target".into(), "shield".into()),
            ("devil-guard:target".into(), "shield".into()),
            ("devil-special:target".into(), "trapped".into()),
        ]);
        let mut cues = vec![];
        emit(
            &sounds,
            &mut cues,
            "waterBomb",
            "special",
            1,
            0,
            Listener::Driver(0),
        );
        emit(
            &sounds,
            &mut cues,
            "devil",
            "special",
            1,
            0,
            Listener::Driver(0),
        );
        assert_eq!(cues, ["waterBomb-guard:target", "devil-special:target"]);
    }

    #[test]
    fn caster_and_victim_receive_different_cues_and_double_shots_do_not_clip() {
        let sounds = Sounds::from([
            ("ufo:owner".into(), "using".into()),
            ("ufo:target".into(), "affecting".into()),
            ("rocket-hit".into(), "explosion".into()),
            ("rocket-small".into(), "explosion".into()),
            ("lionMaskRocket".into(), "flight".into()),
        ]);
        let mut cues = vec![];
        emit(&sounds, &mut cues, "ufo", "use", 2, 1, Listener::Driver(0));
        emit(
            &sounds,
            &mut cues,
            "lionMaskRocket",
            "use",
            1,
            0,
            Listener::Driver(0),
        );
        assert!(cues.is_empty());
        emit(&sounds, &mut cues, "ufo", "use", 0, 1, Listener::Driver(0));
        assert_eq!(cues, ["ufo:owner"]);
        cues.clear();
        emit(&sounds, &mut cues, "ufo", "use", 1, 0, Listener::Driver(0));
        emit(
            &sounds,
            &mut cues,
            "rocket",
            "hit",
            1,
            0,
            Listener::Driver(0),
        );
        emit(
            &sounds,
            &mut cues,
            "rocket",
            "small",
            1,
            0,
            Listener::Driver(0),
        );
        assert_eq!(cues, ["ufo:target", "rocket-hit"]);
    }
}
