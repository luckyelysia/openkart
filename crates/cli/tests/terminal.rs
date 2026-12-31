//! Exercise the actual executable and its printed child commands.
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn invoke(home: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("OPENKART_CONFIG", home.join("session.yaml"))
        .env("OPENKART_GHOST_DIR", home.join("ghost"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn missing_data_reports_the_command_first_and_cancel_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let data = home.join("user's pack");
    std::fs::create_dir_all(data.join("Data")).unwrap();
    std::fs::write(data.join("Data/aaa.pk"), b"fixture").unwrap();
    let output = invoke(home, &["play"], &format!("{}\nq\n", data.display()));
    let trace = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{trace}");
    let config = trace.find("config show").unwrap();
    let check = trace.find("run --dry-run --one-shot --client").unwrap();
    let error = trace.find("Missing ").unwrap();
    assert!(
        config < check && check < error && trace.contains("Try "),
        "{trace}"
    );
    assert!(output.stdout.is_empty());
    assert!(!home.join("session.yaml").exists());
    assert!(!home.join(".openkart/progress").exists());
    let direct = invoke(
        home,
        &["lesson", "play", "--client", data.to_str().unwrap()],
        "q\n",
    );
    let trace = String::from_utf8(direct.stderr).unwrap();
    assert!(!direct.status.success());
    assert!(trace.find("lesson --client").unwrap() < trace.find("Missing ").unwrap());
    assert!(trace.contains("--json") && !trace.contains("--content"));
}

#[test]
fn no_terminal_keeps_help_and_new_commands_are_read_only_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(dir.path(), &[], "");
    let help = String::from_utf8(out.stderr).unwrap();
    assert!(help.contains("Usage:") && !help.contains("config show"));
    for bad in ["--dry-run", "--one-shot", "--headless"] {
        let out = invoke(dir.path(), &["run", "--remember", bad, "--client", "x"], "");
        assert!(!out.status.success());
        assert!(String::from_utf8(out.stderr)
            .unwrap()
            .contains("cannot be used"));
    }
    assert!(!dir.path().join(".openkart").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA"]
fn guided_menu_queries_and_launches_are_reproducible() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let data = std::env::var("OPENKART_TEST_P872_DATA").unwrap();
    let config = home.join("driver one.yaml");
    let flags = ["--config", config.to_str().unwrap(), "play"];
    let out = invoke(
        home,
        &flags,
        &format!("“{data}”\nmaybe\nyes\n１\n１\n高速公路\nvillage_R01\nc\nb\n5\n3\n1\n4\nq\nq\n"),
    );
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success() && config.exists(), "{trace}");
    let mut next = trace.as_str();
    for item in [
        "config show",
        "run --dry-run --one-shot",
        "Enter y or n",
        "config init --client",
        "list tracks --json",
        "城镇高速公路",
        "--track village_R01 --dry-run",
        "progress --client",
        "progress --story-only --json",
        "run --story list --client",
        "run --story list:Castle_Episode4",
        "multiplayer history",
    ] {
        next = next
            .split_once(item)
            .unwrap_or_else(|| panic!("Missing {item} in {trace}"))
            .1;
    }
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("Recorded courses passed"));
    let out = invoke(
        home,
        &[
            "--config",
            config.to_str().unwrap(),
            "run",
            "--story=play",
            "--headless",
            "--ticks",
            "1",
        ],
        "1\n1\n",
    );
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{trace}");
    assert!(
        trace.contains("--story=Castle_Episode4:1 --headless --ticks 1"),
        "{trace}"
    );
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("Castle_Episode4:1"));
    assert!(!home.join(".openkart/progress").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn menu_uses_catalog_search_and_keeps_the_resolved_preview_visible() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let inputs=format!("\"{data}\"\nn\n1\n1\n城镇高速公路\nvillage_R01\n2\n棉花糖9\ncotton_9th\n3\n皮蛋\ndao\nc\nb\nq\n");
    let result = invoke(root.path(), &["play"], &inputs);
    let log = String::from_utf8(result.stderr).unwrap();
    assert!(
        result.status.success() && !log.contains("invalid selection"),
        "{log}"
    );
    for (query, item) in [
        ("城镇高速公路", "village_R01"),
        ("棉花糖9", "cotton_9th"),
        ("皮蛋", "dao"),
    ] {
        let (_, tail) = log.split_once(&format!("--search={query}")).unwrap();
        assert!(tail.contains(item));
    }
    assert!(log.contains("--track village_R01 --kart cotton_9th --character dao --dry-run"));
    let (_, tail) = log.split_once("Resolved race settings").unwrap();
    assert!(!tail.contains("沿用默认 / default") && !tail.contains("Current choices"));
    assert!(!root.path().join("session.yaml").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA"]
fn filtered_mission_rejects_hidden_step_and_launches_visible_id() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P872_DATA").unwrap();
    let out = invoke(
        root.path(),
        &[
            "run",
            "--client",
            &data,
            "--story",
            "play",
            "--headless",
            "--ticks",
            "1",
        ],
        "Castle_Episode4\n失踪\n1\n2\n",
    );
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(
        out.status.success() && trace.contains("Outside current results"),
        "{trace}"
    );
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["story"]["mission"], "Castle_Episode4:2");
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn cancelling_or_failing_join_does_not_enable_next_round() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let bad = root.path().join("missing invite.json");
    let input = format!(
        "4\n5\n\nvillage_R01\n\nb\n4\n3\n4\n5\n\nvillage_R01\n\n'{}'\n{}\n4\n3\nq\n",
        bad.display(),
        "0".repeat(64)
    );
    let out = invoke(root.path(), &["play", "--client", &data], &input);
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{trace}");
    assert_eq!(trace.matches("Host or join first").count(), 2, "{trace}");
    assert_eq!(trace.matches("--connect ").count(), 1);
    assert!(
        trace.contains("Check invitation file (--invite)") && trace.contains("missing invite.json")
    );
    assert!(trace.find("--connect ").unwrap() < trace.find("Check invitation file").unwrap());
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn menu_numbers_follow_api_offsets_and_search_keeps_the_original_number() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let home = root.path();
    let catalog = |args: &[&str]| {
        let mut words = vec![
            "api", "catalog", "list", "--client", &data, "--region", "cn",
        ];
        words.extend_from_slice(args);
        let out = invoke(home, &words, "");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let mut input = String::from("1\n");
    let mut expected = String::new();
    let mut characters = Vec::new();
    for (choice, kind, number, flag) in [
        ("1", "tracks", 410, "--track"),
        ("2", "karts", 345, "--kart"),
        ("3", "characters", 81, "--character"),
    ] {
        let page = catalog(&[
            "--kind",
            kind,
            "--limit",
            "1",
            "--offset",
            &(number - 1).to_string(),
        ]);
        let id = page["items"][0]["id"].as_str().unwrap();
        let out = invoke(
            home,
            &["list", kind, "--json", "--region", "cn", "--client", &data],
            "",
        );
        let items: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(items[number - 1]["id"], id);
        if kind == "characters" {
            characters = items;
        }
        input.push_str(&format!("{choice}\n{number}\n"));
        expected.push_str(&format!("{flag} {id} "));
    }
    let page = catalog(&["--kind", "characters", "--search", "皮蛋", "--limit", "10"]);
    input.push_str("c\n3\n皮蛋\nb\nb\nq\n");
    let out = invoke(home, &["play", "--client", &data], &input);
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success() && out.stdout.is_empty(), "{trace}");
    assert!(trace.contains(&format!("{expected}--dry-run")), "{trace}");
    assert!(trace.contains("Resolved race settings"), "{trace}");
    let (_, hits) = trace.split_once("--search=皮蛋").unwrap();
    let mut rows = hits.lines().skip(1);
    assert_eq!(page["items"].as_array().unwrap().len(), 10);
    for item in page["items"].as_array().unwrap() {
        let line = rows.next().unwrap();
        let mut columns = line.split_whitespace();
        let index = columns
            .next()
            .unwrap()
            .trim_end_matches('.')
            .parse::<usize>()
            .unwrap();
        assert_eq!(columns.next(), item["id"].as_str(), "{line}");
        assert_eq!(characters[index - 1]["id"], item["id"], "{line}");
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and Python 3.9+"]
fn developer_example_follows_pages_and_matches_player_preflight() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let out = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args([
            "-B",
            "../../examples/catalog_race.py",
            "--binary",
            env!("CARGO_BIN_EXE_openkart"),
            "--client",
            &data,
            "--region",
            "cn",
            "--track",
            "village_R01",
            "--kart",
            "cotton4",
            "--character",
            "皮蛋",
        ])
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("OPENKART_CONFIG", home.join("missing.yaml"))
        .env("OPENKART_GHOST_DIR", home.join("records"))
        .env("PYTHONUTF8", "1")
        .output()
        .unwrap();
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{trace}");
    assert!(
        trace.contains("--offset 20") || trace.contains("'--offset' '20'"),
        "{trace}"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["result"]["hostCalls"], 300);
    assert_eq!(report["result"]["records"], "off");
    let api = &report["resolved"];
    let out = invoke(
        home,
        &[
            "run",
            "--dry-run",
            "--client",
            &data,
            "--region",
            "cn",
            "--track",
            "village_R01",
            "--kart",
            "cotton4",
            "--character",
            "dao",
        ],
        "",
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let preview: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let race = &preview["race"];
    assert_eq!(api["trackId"], race["track"]);
    assert_eq!(api["kartId"], race["profile"]["kart"]);
    assert_eq!(api["characterId"], race["profile"]["character"]);
    for key in ["region", "mode", "laps", "speed"] {
        assert_eq!(api[key], race[key], "{key}");
    }
    assert!(!home.join("records").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_browsing_follows_the_track_tabs_and_item_dictionary() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    // These include non-monotonic pairs from the localized track list and
    // balloon dictionary. Neither ID sort nor reversing it can reproduce them.
    for (kind, expected) in [
        (
            "tracks",
            &["tomb_F01", "tomb_I01", "tomb_I10", "tomb_I02"][..],
        ),
        ("karts", &["magmaXUN", "rabbit2XUN"][..]),
        ("characters", &["lora", "elizabeth"][..]),
        ("equipment", &["1493", "1492", "1490", "1491"][..]),
    ] {
        for api in [false, true] {
            let mut args = if api {
                vec!["api", "catalog", "list", "--kind", kind]
            } else {
                vec!["list", kind, "--json"]
            };
            args.extend(["--client", &data, "--region", "cn"]);
            if kind == "equipment" {
                args.extend(["--category", "balloon"]);
            }
            let output = invoke(root.path(), &args, "");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let rows = if api { &result["items"] } else { &result };
            let ids: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .take(expected.len())
                .map(|row| row["id"].as_str().unwrap())
                .collect();
            assert_eq!(ids, expected, "{args:?}");
        }
    }
}

#[test]
fn code_join_retries_without_echoing_input_or_requesting_a_track() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("Data");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("aaa.pk"), b"fixture").unwrap();
    let out = invoke(
        home.path(),
        &["play", "--client", data.to_str().unwrap()],
        "4\n2\nOK1-malformed-private-value\nb\nb\nq\n",
    );
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success());
    assert_eq!(log.matches("Paste room code").count(), 2);
    assert!(log.contains("Invalid or expired room code"));
    assert!(!log.contains("malformed-private-value"));
    assert!(!log.contains("list tracks") && !log.contains("--connect "));
    assert!(out.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn bare_terminal_restores_input_and_keeps_setup_optional() {
    let home = tempfile::tempdir().unwrap();
    let mut test = Command::new("python3");
    test.current_dir(home.path()).args([
        "-c",
        include_str!("support/play_menu.py"),
        env!("CARGO_BIN_EXE_openkart"),
    ]);
    if let Some(data) = std::env::var_os("OPENKART_TEST_P3563_DATA") {
        test.arg(std::fs::canonicalize(data).unwrap());
    }
    let output = test.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn default_race_survives_restart_and_failed_preflight() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let menu = |input| {
        let out = invoke(root.path(), &["play", "--client", &data], input);
        let trace = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{trace}");
        trace
    };
    let saved = menu("1\n5\n4\ns\nb\nq\n");
    assert!(saved.contains("Free race defaults saved"), "{saved}");
    let changed = menu("1\n5\n2\nb\n1\n4\ninvalid-speed\ns\nb\nq\n");
    assert!(
        changed.contains("invalid-speed") && !changed.contains("--save-default-race"),
        "{changed}"
    );
    let loaded = menu("1\nc\nb\nq\n");
    assert!(
        loaded.contains("--laps 4 --dry-run") && loaded.contains("Resolved race settings"),
        "{loaded}"
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn equipment_preset_and_profile_are_separate() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    std::fs::write(home.join("session.yaml"), "profile: player.json\n").unwrap();
    let profile = home.join("player.json");
    let initial = r#"{"format":"openkart.profile/1","nickname":"player","kart":"waveX","character":"brodi","equipment":{"balloonId":1}}"#;
    std::fs::write(&profile, initial).unwrap();
    let play = |input| {
        let out = invoke(home, &["play", "--client", &data], input);
        let trace = String::from_utf8(out.stderr).unwrap();
        assert!(
            out.status.success() && !trace.contains("openkart:"),
            "{trace}"
        );
        trace
    };
    let trace = play("1\n6\n1\n黄金沙痕\n1\n2\n1\n9\n1\nb\ns\nb\nq\n");
    assert!(trace.contains("Free race defaults saved"), "{trace}");
    assert_eq!(std::fs::read_to_string(&profile).unwrap(), initial);
    let trace = play("1\n6\n-2\n17\n6\n18\n8\n19\n5\nb\np\nb\nq\n");
    assert!(trace.contains("Equipment saved to profile"), "{trace}");
    let updated: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    assert_eq!(updated["nickname"], "player");
    assert_eq!(
        updated["equipment"],
        serde_json::json!({"skidMarkId":57,"balloonId":1,"petId":200,"ridColorId":6,"specialKitId":8,"rpLucciBonusId":5})
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn garage_saves_one_slot_at_a_time_and_resets_only_vehicle_fields_on_swap() {
    let home = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let run = |input: &str| {
        let out = invoke(home.path(), &["play", "--client", &data], input);
        let log = String::from_utf8(out.stderr).unwrap();
        assert!(
            out.status.success()
                && !log.contains("exit status")
                && !log.contains("invalid selection"),
            "{log}"
        );
        log
    };
    let path = home.path().join("session.player.json");
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    let log = run("1\n7\nGstormXUN\ny\ndao\n1\ntop\n1\nengine\n1\n2\n2\n3\ncolor\n2\nc\nb\nb\nq\n");
    assert!(log.contains("Resolved race settings"), "{log}");
    let saved = read();
    let eq = &saved["equipment"];
    assert_eq!(eq["xunParts"]["wheel"], 30, "{log}");
    assert!(eq["xunParts"]["engine"].is_null());
    assert_eq!(eq["xunProgression"]["level"], 1);
    assert_eq!(eq["colorId"], 1);
    let log = run("1\n7\n\nb\n7\ncotton_9th\nn\nb\nq\n");
    assert!(
        log.contains("Profile kart") && log.contains("Wheels  #30") && log.contains("Paint  #1"),
        "{log}"
    );
    assert_eq!(read(), saved);
    let log = run("1\n7\ncotton_9th\ny\nc\nb\nb\nq\n");
    let swapped = read();
    assert_eq!(swapped["kart"], "cotton_9th", "{log}");
    assert_eq!(swapped["character"], "dao");
    assert!(
        swapped["equipment"]
            .as_object()
            .unwrap()
            .keys()
            .all(|k| k == "kartItemId"),
        "{swapped}"
    );
    assert!(log.contains("Resolved race settings"), "{log}");
}
