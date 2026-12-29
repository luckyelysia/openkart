//! Exercise the interactive selector and its actual child process in an isolated home.
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_browser_can_back_out_or_finish_without_writing_headless_progress() {
    let home = tempfile::tempdir().unwrap();
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let command = |verb: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_openkart"));
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env_remove("OPENKART_CONFIG")
            .arg(verb)
            .arg("--client")
            .arg(&data);
        cmd
    };
    let play = |keys: &[u8]| {
        let mut child = command("run")
            .args([
                "--story",
                "play",
                "--headless",
                "--story-idle",
                "--ticks",
                "1000",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(keys).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success(), "{result:?}");
        result.stdout
    };

    assert!(play(b"chapter1\nb\nq\n").is_empty());
    let race: serde_json::Value = serde_json::from_slice(&play(b"chapter1\n8\n")).unwrap();
    assert_eq!(race["story"]["mission"], "chapter1:8");
    assert_eq!(race["story"]["reason"], "lostContact");
    assert_eq!(race["story"]["passed"], false);
    assert_eq!(race["outcome"], "finished");

    let progress = command("progress")
        .args(["--story-only", "--json"])
        .output()
        .unwrap();
    assert!(progress.status.success(), "{progress:?}");
    let saved: serde_json::Value = serde_json::from_slice(&progress.stdout).unwrap();
    assert_eq!(saved, serde_json::json!({"last":null,"passed":[]}));
    assert!(!home.path().join(".openkart/progress").exists());
}
