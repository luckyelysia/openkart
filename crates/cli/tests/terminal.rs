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
        &format!("{data}\ny\n1\n1\n高速公路\nvillage_R01\nc\nb\n5\n3\n1\n4\nq\nq\n"),
    );
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success() && config.exists(), "{trace}");
    let mut next = trace.as_str();
    for item in [
        "config show",
        "run --dry-run --one-shot",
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
