//! The hidden fixture entry and scripted mutations have separate build gates.
use clap::{error::ErrorKind, Parser};
use openkart_cli::Cli;

#[test]
fn ordinary_screenshot_is_independent_of_fixtures() {
    Cli::try_parse_from(["openkart", "run", "--screenshot", "frame.png"]).unwrap();
    let help = Cli::try_parse_from(["openkart", "run", "--help"]).unwrap_err();
    assert_eq!(help.kind(), ErrorKind::DisplayHelp);
    assert!(!help.to_string().contains("--fixture-"));
}

#[cfg(not(feature = "capture"))]
#[test]
fn fixture_flags_are_unknown_by_default() {
    for args in [
        &["--fixture-capture", "frame.png"][..],
        &["--fixture-offscreen"],
    ] {
        let error = Cli::try_parse_from(["openkart", "run"].iter().chain(args)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::UnknownArgument);
    }
}

#[cfg(feature = "capture")]
mod capture {
    use super::*;
    use openkart_cli::execute;
    use std::{fs, path::Path, process::Command};

    #[test]
    fn fixture_flags_require_a_compatible_capture() {
        let cli = Cli::try_parse_from([
            "openkart",
            "--fixture-capture",
            "frame.png",
            "--fixture-offscreen",
        ])
        .unwrap();
        assert_eq!(
            cli.run.fixture_capture.as_deref(),
            Some(Path::new("frame.png"))
        );
        assert!(cli.run.fixture_offscreen);
        let error = Cli::try_parse_from(["openkart", "run", "--fixture-offscreen"]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
        for extra in [
            &["--headless"][..],
            &["--screenshot", "other.png"],
            &["--fixture-offscreen", "--windowed"],
            &["--fixture-offscreen", "--fullscreen"],
        ] {
            let error = Cli::try_parse_from(
                ["openkart", "run", "--fixture-capture", "frame.png"]
                    .iter()
                    .chain(extra),
            )
            .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
        }
    }

    #[test]
    fn capture_requires_standalone_output_and_disables_local_records() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let reject = |name: &str, extra: &[&str]| {
            let cli = Cli::try_parse_from(
                [
                    "openkart",
                    "--config",
                    root.join("config.yaml").to_str().unwrap(),
                    "run",
                    "--fixture-offscreen",
                    "--fixture-capture",
                    root.join(name).to_str().unwrap(),
                ]
                .iter()
                .chain(extra),
            )
            .unwrap();
            execute(cli).unwrap_err()
        };
        fs::write(root.join("old.png"), b"original").unwrap();
        assert_eq!(reject("old.png", &[]), "--screenshot target already exists");
        assert_eq!(fs::read(root.join("old.png")).unwrap(), b"original");
        assert_eq!(
            reject("missing/new.png", &[]),
            "--screenshot requires an existing parent directory"
        );
        assert_eq!(
            reject("new.png", &["--dry-run"]),
            "capture fixtures require a standalone run"
        );
        assert_eq!(
            reject("new.png", &["--records", "local", "--ghost", "best"]),
            "--ghost best requires --records local"
        );
        assert_eq!(
            reject(
                "new.png",
                &[
                    "--connect",
                    "localhost:1",
                    "--invite",
                    "missing",
                    "--pin",
                    "00",
                    "--track",
                    "track"
                ]
            ),
            "Invitations cannot use capture fixtures"
        );
        let once = Cli::try_parse_from([
            "openkart",
            "run",
            "--one-shot",
            "--client",
            "missing",
            "--fixture-offscreen",
            "--fixture-capture",
            "new.png",
        ])
        .unwrap();
        assert_eq!(
            execute(once).unwrap_err(),
            "--one-shot cannot capture fixtures"
        );
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    // Always run in a child so scripts never leak into concurrent tests.
    fn offscreen(script: &[(&str, &str)]) -> Result<(serde_json::Value, String), String> {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_openkart"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("OPENKART_CAPTURE_") {
                command.env_remove(key);
            }
        }
        for (name, value) in script {
            command.env(format!("OPENKART_CAPTURE_{name}"), value);
        }
        let output = command
            .arg("--config")
            .arg(root.join("config.yaml"))
            .args(["run", "--client"])
            .arg(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap())
            .args([
                "--story",
                "Castle_Episode1:5:0",
                "--width",
                "800",
                "--height",
                "600",
                "--fixture-offscreen",
                "--fixture-capture",
            ])
            .arg(root.join("frame.png"))
            .env("OPENKART_GHOST_DIR", root.join("ghosts"))
            .env("OPENKART_CAPTURE_TICKS", "555")
            .env("OPENKART_CAPTURE_DRAW", "451:452,552:554")
            .output()
            .unwrap();
        let log = String::from_utf8(output.stderr).unwrap();
        if !output.status.success() {
            return Err(log);
        }
        assert!(log.contains("capture offscreen backend="));
        assert!(fs::read(root.join("frame.png"))
            .unwrap()
            .starts_with(b"\x89PNG"));
        let summary: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(summary["new_record"], false);
        assert!(!root.join("ghosts").exists());
        Ok((summary, log))
    }

    const INPUT: &[(&str, &str)] = &[
        ("FORWARD", "437"),
        ("LEFT", "452:456"),
        ("RIGHT", "460:465"),
        ("ITEMS", "480:1:WaterFly"),
        ("TEAM_MASK", "1"),
        ("HOLD_1", "480:481"),
        ("RESTORE", "510"),
        ("RESET", "550"),
    ];
    const FINISH: &[(&str, &str)] = &[("FINISH", "553")];

    #[cfg(not(feature = "fixture-injection"))]
    #[test]
    #[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
    fn capture_ignores_scripts_and_malformed_injection_settings() {
        let neutral = |script: &[(&str, &str)]| {
            let (summary, log) = offscreen(script).unwrap();
            assert_eq!(summary["ticks"], 555);
            assert!(log.contains("capture checkpoint tick=451 "));
            assert!(!log.contains("capture gpu restored"));
            assert!(!log.contains("capture finish fixture"));
            assert!(!log.contains("reset=true"));
            let telemetry: Vec<_> = log
                .lines()
                .filter(|line| {
                    line.starts_with("capture checkpoint ")
                        || line.starts_with("capture telemetry ")
                })
                .map(str::to_owned)
                .collect();
            (summary, telemetry)
        };
        let control = neutral(&[]);
        assert_eq!(neutral(INPUT), control);
        assert_eq!(neutral(FINISH), control);
        assert_eq!(
            neutral(&[("PATHS", "bad"), ("ITEMS", "bad"), ("TEAM_MASK", "256")]),
            control
        );
    }

    #[cfg(feature = "fixture-injection")]
    #[test]
    #[ignore = "requires an offscreen GPU and OPENKART_TEST_P3563_DATA"]
    fn injection_validates_scripts_and_applies_race_changes() {
        for (name, value, message) in [
            ("PATHS", "bad", "invalid digit"),
            (
                "ITEMS",
                "bad",
                "Expected tick:slot:item in OPENKART_CAPTURE_ITEMS",
            ),
            ("TEAM_MASK", "256", "number too large"),
        ] {
            let error = offscreen(&[(name, value)]).unwrap_err();
            assert!(error.contains(message), "{error}");
        }
        let (_, log) = offscreen(INPUT).unwrap();
        for event in [
            "capture checkpoint tick=452 ",
            "capture item tick=480 owner=1 target=0 item=WaterFly outcome=Cast",
            "capture gpu restored tick=510",
            "reset=true",
        ] {
            assert!(log.contains(event), "missing {event}");
        }
        // Injected progress cannot substitute for crossing the actual finish gate.
        let error = offscreen(FINISH).unwrap_err();
        assert!(error.contains("capture finish fixture tick=553"));
        assert!(error.contains("Finish without an accepted gate"));
    }
}
