//! Offscreen GPU readback with scripted inventory and explicit input edges.
//! The race session owns targeting, AI, impacts and rendering.
#![cfg(feature = "fixture-injection")]
use serde_json::Value;
use std::process::Command;
mod support;
use support::TempDir;

enum Scenario {
    Solo,
    Story(u16, &'static str),
    FlyingPet,
    FlyingPetRestore,
    UfoBonus,
    MirrorOff,
    Team,
}

fn capture(
    grants: &str,
    holds: &[(u8, &str)],
    ticks: u32,
    [boost, forward]: [&str; 2],
    extra: &str,
    [left, right]: [&str; 2],
    scenario: Scenario,
) -> String {
    let temp = TempDir::new("race-items");
    let frame = temp.path().join("frame.png");
    if matches!(scenario, Scenario::MirrorOff) {
        std::fs::write(
            temp.path().join("config.yaml"),
            "video:\n  stress_mirror: false\n",
        )
        .unwrap();
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_openkart"));
    // A caller's capture script must not supply input to the negative controls.
    for key in std::env::vars_os().map(|(key, _)| key) {
        if key.to_string_lossy().starts_with("OPENKART_CAPTURE_") {
            command.env_remove(key);
        }
    }
    let pack = match scenario {
        Scenario::Story(version, _) => version,
        _ => 3563,
    };
    let mission = match scenario {
        Scenario::FlyingPet | Scenario::FlyingPetRestore => {
            if matches!(scenario, Scenario::FlyingPetRestore) {
                command.env("OPENKART_CAPTURE_RESTORE", "620,828");
            }
            let path = temp.path().join("pet.json");
            std::fs::write(&path, r#"{"kartItemId":19,"flyingPetId":1}"#).unwrap();
            command
                .arg("--race-equipment")
                .arg(path)
                .env("OPENKART_SHOW_FLYING_PET", "1");
            "Castle_Episode1:5:0"
        }
        Scenario::Story(_, mission) => mission,
        Scenario::UfoBonus => {
            command.args(["--character", "taki"]);
            "Castle_Episode1:5:0"
        }
        Scenario::Team => {
            command.env("OPENKART_CAPTURE_TEAM_MASK", "4");
            // Fix the Ex routes so the slowed leader is behind us at the cut.
            command.env("OPENKART_CAPTURE_PATHS", "1,2,3,4,5");
            "chapter_olympos:5:0"
        }
        _ => "Castle_Episode1:5:0",
    };
    for &(slot, ranges) in holds {
        command.env(format!("OPENKART_CAPTURE_HOLD_{slot}"), ranges);
    }
    let output = command
        .arg("--config")
        .arg(temp.path().join("config.yaml"))
        .env("OPENKART_GHOST_DIR", temp.path().join("ghosts"))
        .arg("--client")
        .arg(std::env::var_os(format!("OPENKART_TEST_P{pack}_DATA")).unwrap())
        .args([
            "--story",
            mission,
            "--fixture-offscreen",
            "--width",
            "800",
            "--height",
            "600",
            "--fixture-capture",
        ])
        .arg(&frame)
        .env("OPENKART_CAPTURE_TICKS", ticks.to_string())
        .env("OPENKART_CAPTURE_ITEMS", grants)
        .env("OPENKART_CAPTURE_BOOST", boost)
        .env("OPENKART_CAPTURE_FORWARD", forward)
        .env("OPENKART_CAPTURE_DRAW", extra)
        .env("OPENKART_CAPTURE_LEFT", left)
        .env("OPENKART_CAPTURE_RIGHT", right)
        .output()
        .unwrap();
    let log = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{log}");
    assert!(log.contains("capture offscreen backend="));
    #[cfg(target_os = "macos")]
    assert!(log.contains("capture offscreen backend=Metal"));
    let png = std::fs::read(frame).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[16..20], &800u32.to_be_bytes());
    assert_eq!(&png[20..24], &600u32.to_be_bytes());
    log
}

fn order(log: &str, tick: u32) -> Vec<usize> {
    let prefix = format!("capture item distances tick={tick} d=");
    let values = log
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap();
    let distances: Vec<f64> = serde_json::from_str(values).unwrap();
    let mut seats: Vec<_> = (0..distances.len()).collect();
    seats.sort_by(|&a, &b| distances[b].total_cmp(&distances[a]));
    seats
}

fn assert_event(log: &str, tick: u32, owner: usize, target: usize, item: &str, outcome: &str) {
    let event = format!(
        "capture item tick={tick} owner={owner} target={target} item={item} outcome={outcome}"
    );
    assert!(log.lines().any(|line| line == event), "missing {event}");
}

fn assert_fly(log: &str, tick: u32, owner: usize, target: usize, outcome: &str) {
    let ranked = order(log, tick);
    assert!(
        ranked.windows(2).any(|pair| pair == [target, owner]),
        "{ranked:?}"
    );
    assert_event(log, tick, owner, target, "WaterFly", "Cast");
    assert_event(log, tick + 125, owner, target, "WaterFly", outcome);
}

fn submission(log: &str, tick: u32) -> &str {
    let prefix = format!("capture race vehicle tick={tick} ");
    log.lines().find(|line| line.starts_with(&prefix)).unwrap()
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn ufo_coin_expires_before_drag() {
    let run = |holds: &[(u8, &str)]| {
        capture(
            "480:1:Ufo",
            holds,
            650,
            ["", "437"],
            "597:598",
            ["", ""],
            Scenario::UfoBonus,
        )
    };
    let idle = run(&[]);
    assert!(!idle.contains("item=Ufo outcome=Cast"));
    assert!(!submission(&idle, 597).contains("ufo-bonus"));
    let log = run(&[(1, "480:481")]);
    assert_eq!(order(&log, 480), [0, 1]);
    assert_event(&log, 480, 1, 0, "Ufo", "Cast");
    assert_event(&log, 574, 1, 0, "Ufo", "Hit");
    let coin = rendered(submission(&log, 597), "ufo-bonus");
    assert_eq!(coin.len(), 1);
    let later = submission(&log, 650);
    assert!(!later.contains("\"item\":\"ufo-bonus\""));
    rendered(later, "ufo-bonus:1");
}

fn rendered(log: &str, name: &str) -> Vec<Value> {
    let mut result = Vec::new();
    for line in log
        .lines()
        .filter(|l| l.starts_with("capture race vehicle tick="))
    {
        let frame: Value = serde_json::from_str(&line[line.find('{').unwrap()..]).unwrap();
        for model in frame["items"].as_array().unwrap() {
            if model["item"] == name && model["indices"].as_u64().unwrap() > 0 {
                result.push(model.clone());
            }
        }
    }
    assert!(
        !result.is_empty(),
        "{name} missing from offscreen submissions"
    );
    result
}

fn heights(log: &str, racer: usize, from: u32, to: u32) -> Vec<f64> {
    log.lines()
        .filter_map(|line| {
            let (tick, values) = line
                .strip_prefix("capture item heights tick=")?
                .split_once(" y=")?;
            let tick = tick.parse::<u32>().unwrap();
            (from..=to)
                .contains(&tick)
                .then(|| serde_json::from_str::<Vec<f64>>(values).unwrap()[racer])
        })
        .collect()
}

fn assert_water_release(log: &str, last: u32) {
    let y = heights(log, 0, last, last + 3);
    assert_eq!(y.len(), 4);
    assert!(y.windows(2).all(|w| (w[0] - w[1]).abs() < 0.1), "{y:?}");
    assert!(y[3] < y[1], "gravity must resume: {y:?}");
}

fn lift(log: &str, racer: usize, from: u32, to: u32) -> f64 {
    let heights = heights(log, racer, from, to);
    heights.iter().copied().fold(f64::NEG_INFINITY, f64::max) - heights[0]
}

#[test]
#[ignore = "requires offscreen GPU and at least one supported story pack"]
fn cemetery_fly_warning_uses_the_pack_texture_roots() {
    let mut checked = 0;
    for version in [872, 1141, 1243, 1616, 3563] {
        if std::env::var_os(format!("OPENKART_TEST_P{version}_DATA")).is_none() {
            eprintln!("Skipping P{version} fly warning: data directory not configured");
            continue;
        }
        checked += 1;
        if version == 872 {
            // Seat 3 trails seat 2 here. Its hit must leave the local HUD clear.
            let other = capture(
                "438:0:Booster,626:3:WaterFly",
                &[(3, "626:627")],
                751,
                ["438:439", "437"],
                "747:748",
                ["", ""],
                Scenario::Story(version, "chapter2:19"),
            );
            assert_fly(&other, 626, 3, 2, "Hit");
            assert_eq!(presentation(&other, 747)["insets"]["waterFly"], false);
        }
        if version == 1616 {
            assert_six_rider_warning_clearance();
        }
        // P3563 issues its own stage command. Older packs need a press
        // from the driver immediately behind the player before that step.
        let (grants, holds, tick, owner): (_, &[(u8, &str)], _, _) = if version == 3563 {
            ("438:0:Booster", &[], 626, 2)
        } else {
            ("438:0:Booster,625:1:WaterFly", &[(1, "625:626")], 625, 1)
        };
        let log = capture(
            grants,
            holds,
            802,
            ["438:439", "437"],
            "747:748",
            ["", ""],
            Scenario::Story(version, "chapter2:19"),
        );
        assert_fly(&log, tick, owner, 0, "Hit");
        assert!(
            !log.contains("Optional fly warning unavailable"),
            "P{version}"
        );
        assert_eq!(
            presentation(&log, 747)["insets"]["waterFly"],
            true,
            "P{version}"
        );
        assert!(!submission(&log, 747).contains("waterFly:1"));
        assert_eq!(
            presentation(&log, 802)["insets"]["waterFly"],
            false,
            "P{version}"
        );
    }
    assert!(
        checked > 0,
        "Set OPENKART_TEST_P<version>_DATA for a story pack"
    );
}

fn assert_six_rider_warning_clearance() {
    let log = capture(
        "438:0:Booster,578:2:WaterFly",
        &[(2, "578:579")],
        703,
        ["438:439", "437"],
        "694:695",
        ["", ""],
        Scenario::Story(1616, "extra1:2:0"),
    );
    assert_fly(&log, 578, 2, 0, "Hit");
    assert_eq!(order(&log, 703).len(), 6);
    let frame = presentation(&log, 694);
    let rider = &frame["classicRider"];
    let insets = &frame["insets"];
    assert_eq!(insets["waterFly"], true);
    // Reserve the whole six-seat board, even when the portrait is last.
    let portrait = &rider["portrait"];
    let scale = portrait[3].as_f64().unwrap() / 58.;
    let last = (rider["rankList"][1].as_f64().unwrap()
        + 62.
        + 5. * (18. + rider["rowGap"].as_f64().unwrap()))
        * scale;
    assert!(portrait[1].as_f64().unwrap() + portrait[3].as_f64().unwrap() + 2. * scale <= last);
    let screen = insets["viewports"][2][3].as_f64().unwrap();
    let alert = &insets["warningViewport"];
    let bottom = screen - alert[1].as_f64().unwrap();
    let top = bottom - alert[3].as_f64().unwrap();
    assert!(
        last <= top && top < bottom && bottom <= screen * 2. / 3.,
        "last row {last}, warning {top}..{bottom}, screen {screen}"
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and offscreen GPU"]
fn cemetery_personal_angel_protects_only_the_caster() {
    for (slot, boost, outcome, effect) in [
        (1, "438:439", "Hit", "waterFly-hit"),
        (0, "438:439,710:711", "Blocked", "angel-hit"),
    ] {
        let log = capture(
            &format!("438:0:Booster,710:{slot}:Angel"),
            if slot == 1 { &[(1, "710:711")] } else { &[] },
            751,
            [boost, "437"],
            "710:712,745:751",
            ["", ""],
            Scenario::Story(3563, "chapter2:19"),
        );
        assert_event(&log, 710, slot, slot, "Angel", "Cast");
        assert_fly(&log, 626, 2, 0, outcome);
        assert_eq!(presentation(&log, 747)["insets"]["waterFly"], true);
        rendered(submission(&log, 751), effect);
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and offscreen GPU"]
fn cemetery_incoming_fly_tracks_the_rider_and_releases_above_ground() {
    let log = capture(
        "438:0:Booster",
        &[],
        821,
        ["438:439", "437"],
        "744:752,810:820",
        ["", ""],
        Scenario::Story(3563, "chapter2:19"),
    );
    assert_fly(&log, 626, 2, 0, "Hit");
    assert!(!log.contains("item=Angel outcome=Cast"));
    let first = rendered(submission(&log, 744), "waterFly");
    let second = rendered(submission(&log, 747), "waterFly");
    assert_ne!(first[0]["position"], second[0]["position"]);
    assert!(!submission(&log, 747).contains("waterFly:1"));
    assert_eq!(presentation(&log, 747)["insets"]["waterFly"], true);
    assert_eq!(presentation(&log, 813)["insets"]["waterFly"], false);
    rendered(submission(&log, 751), "waterFly-hit");
    assert!(lift(&log, 0, 751, 813) > 2.);
    assert_water_release(&log, 813);
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn race_items_reach_gpu_and_move_both_drivers() {
    // Four seconds of presentation, then three of countdown. Hold the local
    // kart at the start so the opponent enters the original targeting cone.
    let shot = capture(
        "480:0:Rocket",
        &[],
        610,
        ["481:483", ""],
        "581:583",
        ["", ""],
        Scenario::Solo,
    );
    assert_event(&shot, 483, 0, 1, "Rocket", "Cast");
    assert_event(&shot, 577, 0, 1, "Rocket", "Hit");
    assert!(presentation(&shot, 610)["insets"]["lenses"][0]
        .as_str()
        .unwrap()
        .starts_with("Gaze"));
    let missile = rendered(&shot, "rocket");
    assert!(missile
        .windows(2)
        .any(|w| w[0]["position"] != w[1]["position"]));
    rendered(&shot, "rocket-hit");
    assert!(lift(&shot, 1, 570, 600) > 4.);

    // Pull ahead and have the same opponent fire back. Check for an incoming
    // warning before impact and independent draws for the splash and bubble.
    let incoming = capture(
        "480:1:WaterFly",
        &[(1, "480:481")],
        655,
        ["", "437"],
        "580:584,636:638",
        ["607:609,613:615,619:621,625:627", "610:612,616:618,622:624"],
        Scenario::Solo,
    );
    assert_fly(&incoming, 480, 1, 0, "Hit");
    assert_eq!(presentation(&incoming, 580)["insets"]["waterFly"], true);
    assert!(
        incoming.find("waterFly-warn").unwrap()
            < incoming
                .find("owner=1 target=0 item=WaterFly outcome=Hit")
                .unwrap()
    );
    let fly = rendered(&incoming, "waterFly");
    assert!(fly.windows(2).any(|w| w[0]["basis"] != w[1]["basis"]));
    rendered(&incoming, "waterFly-hit");
    // Seven fresh steering presses can pop the bubble at half of the
    // normal one-second hit. At 16 ms per tick this is tick 605 + 32.
    rendered(submission(&incoming, 636), "waterFly-hit:1");
    assert!(!submission(&incoming, 637).contains("waterFly-hit"));
    assert!(lift(&incoming, 0, 600, 630) > 2.);

    // The road turns uphill before the authored 200 m bomb destination.
    // The first opponent enters the blast while the sphere is still active.
    let bomb = capture(
        "664:0:WaterBomb,674:0:WaterBomb,684:0:WaterBomb",
        &[],
        787,
        ["665:667,675:677,685:687", ""],
        "727:730,746:748",
        ["", ""],
        Scenario::Solo,
    );
    // Three simultaneous projectiles on a two-seat grid require two new
    // animated instances after the race world has been sealed.
    let scenes = rendered(submission(&bomb, 685), "waterBomb")
        .into_iter()
        .map(|item| item["scene"].as_u64().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(scenes.len(), 3);
    for tick in [665, 675, 685] {
        assert_event(&bomb, tick, 0, 0, "WaterBomb", "Cast");
    }
    assert_event(&bomb, 728, 0, 1, "WaterBomb", "Hit");
    for name in ["waterBomb", "waterBomb-set", "waterBomb-hit"] {
        rendered(&bomb, name);
    }
    assert!(lift(&bomb, 1, 728, 780) > 2.);
}

fn presentation(log: &str, tick: u32) -> Value {
    let line = submission(log, tick);
    let mut frame: Value = serde_json::from_str(&line[line.find('{').unwrap()..]).unwrap();
    let result = frame["framePresentation"].take();
    let rows = result["portRows"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| matches!(r[0].as_u64(), Some(6 | 21)))
            .count(),
        1
    );
    result
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn rear_siren_enters_loops_and_leaves_without_a_second_world_pass() {
    let run = |scenario| {
        capture(
            "535:1:Siren",
            &[(1, "535:536")],
            694,
            ["", "437"],
            "495:496,535:536,550:551,565:566,575:577,587:588,608:609,637:638,646:647,665:666,684:685",
            ["", ""],
            scenario,
        )
    };
    let enabled = run(Scenario::Solo);
    let disabled = run(Scenario::MirrorOff);
    for log in [&enabled, &disabled] {
        assert_event(log, 535, 1, 1, "Siren", "Cast");
    }
    for (tick, phase) in [
        (495, None),
        (535, Some(0)),
        (565, Some(0)),
        (587, Some(1)),
        (665, Some(2)),
        (694, None),
    ] {
        let frame = presentation(&enabled, tick);
        assert_eq!(frame["insets"]["siren"].as_u64(), phase, "tick {tick}");
        assert!(frame["insetWorldPasses"].as_u64().unwrap() <= 1);
        assert!(presentation(&disabled, tick)["insets"]["siren"].is_null());
    }
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn stress_mirror_refreshes_only_its_projection_and_respects_config() {
    let run = |scenario| {
        capture(
            "480:0:Banana",
            &[],
            531,
            ["481:483", "437"],
            "484:490,500:510",
            ["", ""],
            scenario,
        )
    };
    let enabled = run(Scenario::Solo);
    assert_eq!(presentation(&enabled, 500)["insetWorldPasses"], 1);
    let cached = presentation(&enabled, 501);
    assert_eq!(cached["insetWorldPasses"], 0);
    assert!(cached["insets"]["viewports"][2].is_array());
    assert_eq!(presentation(&enabled, 507)["insetWorldPasses"], 1);
    let disabled = run(Scenario::MirrorOff);
    for log in [&enabled, &disabled] {
        assert_event(log, 481, 0, 0, "Banana", "Cast");
    }
    for tick in [484, 500, 501, 507, 531] {
        let frame = presentation(&disabled, tick);
        assert_eq!(frame["insetWorldPasses"], 0);
        assert!(frame["insets"]["viewports"][2].is_null());
    }
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn banana_replaces_gaze_and_coexists_with_rear_view() {
    let run = capture(
        "480:0:Rocket,664:0:Banana",
        &[],
        765,
        ["481:483,665:667", "497"],
        "698:699,708:710,723:727,745:747",
        ["", ""],
        Scenario::Solo,
    );
    assert_event(&run, 483, 0, 1, "Rocket", "Cast");
    assert_event(&run, 577, 0, 1, "Rocket", "Hit");
    assert_event(&run, 665, 0, 0, "Banana", "Cast");
    assert!(presentation(&run, 698)["insets"]["lenses"][0]
        .as_str()
        .unwrap()
        .starts_with("Gaze"));
    assert_event(&run, 708, 0, 1, "Banana", "Hit");
    let frame = presentation(&run, 708);
    assert_eq!(frame["insets"]["lenses"][0], "Surround");
    assert_eq!(frame["insets"]["subjects"][0], 1);
    assert_eq!(frame["insetWorldPasses"], 2);
    assert_eq!(presentation(&run, 709)["insetWorldPasses"], 0);
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn all_three_panels_sample_one_main_world() {
    // Let the local kart overtake the teammate slowed by the UFO so
    // the rear view has a subject while both cut-ins are still active.
    let overtaken = 700;
    let run = capture(
        "450:2:Ufo,460:0:WaterBomb",
        &[(2, "450:451")],
        overtaken,
        ["461:463", "437"],
        "511:513,523:529",
        ["", ""],
        Scenario::Team,
    );
    let target = order(&run, 450)[0];
    assert_eq!(target, 4);
    assert_event(&run, 450, 2, target, "Ufo", "Cast");
    assert_event(&run, 461, 0, 0, "WaterBomb", "Cast");
    assert_event(&run, 544, 2, target, "Ufo", "Hit");
    let ranked = order(&run, overtaken);
    assert!(
        ranked.iter().position(|&s| s == 0).unwrap()
            < ranked.iter().position(|&s| s == target).unwrap(),
        "{ranked:?}"
    );
    let frame = presentation(&run, overtaken);
    assert_eq!(frame["insetWorldPasses"], 3);
    let insets = &frame["insets"];
    assert_eq!(insets["subjects"][1], target);
    assert!(insets["lenses"][0].as_str().unwrap().starts_with("Spot"));
    let views = &insets["viewports"];
    assert_eq!(views[0][0], 0);
    assert_eq!(views[1][0], views[0][2]);
    assert_eq!(views[2][2].as_u64(), views[0][2].as_u64().map(|w| 2 * w));
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn victim_alert_ends_on_release_before_impact() {
    let aim = |forward| {
        capture(
            "509:1:Rocket",
            &[(1, "509:540")],
            548,
            ["", forward],
            "510:515,538:545",
            ["", ""],
            Scenario::Solo,
        )
    };
    // With the local kart behind, holding the key never acquires a lock.
    let unlocked = aim("");
    assert_eq!(order(&unlocked, 540), [1, 0]);
    assert_event(&unlocked, 540, 1, 1, "Rocket", "Miss");
    assert_eq!(presentation(&unlocked, 538)["incomingRocket"], false);
    assert!(!unlocked.contains("item=Rocket outcome=Cast"));
    let run = aim("437");
    assert_eq!(order(&run, 540), [0, 1]);
    assert_event(&run, 540, 1, 0, "Rocket", "Cast");
    assert_eq!(presentation(&run, 538)["incomingRocket"], true);
    assert_eq!(presentation(&run, 540)["incomingRocket"], false);
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn flying_pet_switches_on_impact_and_returns_after_recovery() {
    let log = capture(
        "508:1:Rocket",
        &[(1, "508:509")],
        838,
        ["", "437"],
        "505:506,540:541,580:581,600:601,603:604,618:619,670:671,696:697,730:731,746:747,790:791,837:838",
        ["", ""],
        Scenario::FlyingPet,
    );
    assert_event(&log, 509, 1, 0, "Rocket", "Cast");
    assert_event(&log, 603, 1, 0, "Rocket", "Hit");
    assert_flying_pet(
        &log,
        &[(600, 1.), (603, 0.), (670, 0.), (746, 1.), (837, 1.)],
    );
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn flying_pet_repeated_impacts_survive_device_replacement() {
    let log = capture(
        "508:1:Rocket,611:1:Rocket",
        &[(1, "508:509,611:612")],
        911,
        ["", "437"],
        "600:601,603:604,620:621,706:707,828:829,846:847,910:911",
        ["860:950", ""],
        Scenario::FlyingPetRestore,
    );
    for tick in [603, 706] {
        assert_event(&log, tick - 94, 1, 0, "Rocket", "Cast");
        assert_event(&log, tick, 1, 0, "Rocket", "Hit");
    }
    for tick in [620, 828] {
        assert!(log.contains(&format!("capture gpu restored tick={tick}")));
    }
    assert_flying_pet(
        &log,
        &[
            (600, 1.),
            (603, 0.),
            (620, 0.),
            (706, 0.),
            (828, 0.),
            (840, 0.),
            (846, 1.),
            (910, 1.),
        ],
    );
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn flying_pet_mixed_impacts_ignore_protected_misses() {
    let log = capture(
        "447:0:Siren,490:0:Booster,610:1:WaterBomb,664:1:Rocket,760:1:Rocket,829:1:Rocket",
        &[(1, "610:611,664:665,760:761,829:830")],
        1021,
        ["448:450,491:493", "437"],
        "705:706,726:728,735:736,759:760,855:856,908:909,924:925,1000:1001,1020:1021",
        ["909:950", ""],
        Scenario::FlyingPet,
    );
    assert_event(&log, 610, 1, 1, "WaterBomb", "Cast");
    assert_event(&log, 727, 1, 0, "WaterBomb", "Hit");
    // The stage also fires a rocket at 814, between the two scripted shots.
    for (tick, outcome) in [(759, "Miss"), (855, "Hit"), (908, "Miss"), (924, "Miss")] {
        assert_event(&log, tick - 94, 1, 0, "Rocket", "Cast");
        assert_event(&log, tick, 1, 0, "Rocket", outcome);
    }
    assert_flying_pet(
        &log,
        &[
            (726, 1.),
            (727, 0.),
            (759, 0.),
            (855, 0.),
            (908, 0.),
            (924, 0.),
            (1000, 1.),
            (1020, 1.),
        ],
    );
}

#[test]
#[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
fn flying_pet_survives_water_bomb_flight_then_switches_inside_the_bubble() {
    // Delay the other kart so its bomb lands on the uphill straight just
    // ahead of us. Turn after release to separate the follower from the rider.
    let log = capture(
        "447:0:Siren,490:0:Booster,610:1:WaterBomb",
        &[(1, "610:611")],
        951,
        ["448:450,491:493", "437"],
        "705:706,726:728,735:736,780:781,850:855,900:901,950:951",
        ["869:950", ""],
        Scenario::FlyingPet,
    );
    assert_event(&log, 610, 1, 1, "WaterBomb", "Cast");
    assert_event(&log, 727, 1, 0, "WaterBomb", "Hit");
    rendered(submission(&log, 705), "waterBomb-set");
    rendered(submission(&log, 735), "waterBomb-hit");
    assert!(lift(&log, 0, 727, 780) > 2.);
    assert_water_release(&log, 851);
    assert_flying_pet(
        &log,
        &[
            (705, 1.),
            (726, 1.),
            (727, 0.),
            (735, 0.),
            (850, 0.),
            (950, 1.),
        ],
    );
}

fn assert_flying_pet(log: &str, samples: &[(u32, f64)]) {
    // The final screenshot has no rider diagnostics. Require a pose from
    // this exact draw, so an earlier frame cannot satisfy the assertion.
    for &(tick, enabled) in samples {
        let before = log.split_once(submission(log, tick)).unwrap().0;
        let poses = before
            .lines()
            .rev()
            .take_while(|s| !s.starts_with("capture race vehicle tick="))
            .find_map(|s| s.strip_prefix("pet poses "))
            .unwrap_or_else(|| panic!("missing pet poses at tick {tick}"));
        let rigs: Vec<f64> = serde_json::from_str(poses).unwrap();
        assert_eq!(rigs[9], enabled, "tick {tick}");
    }
    assert!(log.contains("resident pet release before=2 after=Some(0)"));
}
