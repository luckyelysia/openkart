//! Isolate both the installation and all skill roots from the developer's machine.
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_openkart"));
    cmd.current_dir(root)
        .env("HOME", root.join("home"))
        .env("USERPROFILE", root.join("home"))
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("PI_CODING_AGENT_DIR")
        .env_remove("DSH_HOME")
        .env("OPENKART_CONFIG", root.join("bad.yaml"));
    cmd
}

#[test]
fn offline_refresh_repairs_existing_copies_and_preserves_local_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("bad.yaml"), "[").unwrap();
    for (args, relative) in [
        (&["--harness", "claude"][..], "home/.claude/skills"),
        (&["--project"][..], ".agents/skills"),
        (&["custom skills"][..], "custom skills"),
        (&["home/.codex/skills"][..], "home/.codex/skills"),
    ] {
        let out = cli(root)
            .args(["skills", "install"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let dir = root.join(relative).join("openkart");
        let receipt = dir.join(".openkart-files.json");
        let mut hashes: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        hashes["index.md"] = format!("{:x}", Sha256::digest(b"old index")).into();
        fs::write(receipt, serde_json::to_vec(&hashes).unwrap()).unwrap();
        fs::write(dir.join("references/index.md"), "old index").unwrap();
        fs::write(dir.join("references/race.md"), "edited").unwrap();
        fs::write(dir.join("notes.md"), "personal").unwrap();
        fs::remove_file(dir.join("references/tuning.md")).unwrap();
    }
    for _ in 0..2 {
        let out = cli(root)
            .args(["update", "--skills-only", "--skills-dir", "custom skills"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("Kept local changes"));
        for folder in [
            "home/.claude/skills",
            ".agents/skills",
            "custom skills",
            "home/.codex/skills",
        ] {
            let dir = root.join(folder).join("openkart");
            assert!(fs::read_to_string(dir.join("references/index.md"))
                .unwrap()
                .contains("`update`"));
            assert_eq!(
                fs::read(dir.join("references/tuning.md")).unwrap(),
                include_bytes!("../skills/openkart/references/tuning.md")
            );
            assert_eq!(fs::read(dir.join("references/race.md")).unwrap(), b"edited");
            assert_eq!(fs::read(dir.join("notes.md")).unwrap(), b"personal");
        }
        assert!(!root.join("home/.agents").exists());
    }
}

#[cfg(all(
    unix,
    any(target_os = "macos", all(target_os = "linux", target_arch = "x86_64"))
))]
#[test]
fn self_update_checks_before_replacing_and_uses_the_new_skill_bundle() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bin = root.join("installation dir");
    fs::create_dir(&bin).unwrap();
    let exe = bin.join("openkart");
    fs::copy(env!("CARGO_BIN_EXE_openkart"), &exe).unwrap();
    let server = bin.join("direct-server");
    fs::write(&server, "old host").unwrap();
    let script = |path: &Path, text: &str| {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    // Replace only HTTP transport. Run the real resolver, SHA check, extraction,
    // executable validation and replacement from a disposable executable.
    script(
        &bin.join("curl"),
        r#"#!/bin/sh
set -eu
case "$*" in
  *api.github.com*) printf '{"tag_name":"%s"}\n' "$MOCK_TAG"; exit 0;;
esac
while [ "$1" != "-o" ]; do url=$1; shift; done
cp "$FIXTURE/${url##*/}" "$2"
"#,
    );
    let target = match std::env::consts::OS {
        "macos" if std::env::consts::ARCH == "aarch64" => "aarch64-apple-darwin",
        "macos" => "x86_64-apple-darwin",
        _ => "x86_64-unknown-linux-gnu",
    };
    let base = format!("openkart-v99.0.0-{target}");
    let archive = format!("{base}.tar.gz");
    fs::create_dir(root.join(&base)).unwrap();
    script(
        &root.join(&base).join("openkart"),
        r#"#!/bin/sh
case "$*" in
  --version) echo "openkart ${MOCK_VERSION:-99.0.0}";;
  "update --skills-only --skills-dir custom skills") echo refreshed > "$FIXTURE/new-skills";;
  *) exit 2;;
esac
"#,
    );
    fs::write(root.join(&base).join("direct-server"), "new host").unwrap();
    assert!(Command::new("tar")
        .current_dir(root)
        .args(["-czf", &archive, &base])
        .status()
        .unwrap()
        .success());
    let run = |tag: &str, version: &str, flags: &[&str]| {
        Command::new(&exe)
            .current_dir(root)
            .arg("update")
            .args(flags)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("PI_CODING_AGENT_DIR")
            .env_remove("DSH_HOME")
            .env("MOCK_TAG", tag)
            .env("MOCK_VERSION", version)
            .env("FIXTURE", root)
            .env("HOME", root)
            .env("TMPDIR", root)
            .env("OPENKART_VERSION", "v1.0.0")
            .env("OPENKART_INSTALL_DIR", root.join("wrong"))
            .env(
                "PATH",
                std::env::join_paths(
                    std::iter::once(bin.clone())
                        .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
                )
                .unwrap(),
            )
            .output()
            .unwrap()
    };
    assert!(run("v99.0.0", "", &["--check"]).status.success());
    assert!(run("v1.0.0", "", &[]).status.success());
    assert!(run(concat!("v", env!("CARGO_PKG_VERSION")), "", &[])
        .status
        .success());
    assert!(!run("v99.0.0-beta.1", "", &["--check"]).status.success());
    let manifest = root.join("SHA256SUMS.txt");
    fs::write(&manifest, format!("{}  {archive}\n", "0".repeat(64))).unwrap();
    let bad = run("v99.0.0", "", &[]);
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("SHA-256 mismatch"),
        "{bad:?}"
    );
    let digest = Sha256::digest(fs::read(root.join(&archive)).unwrap());
    fs::write(manifest, format!("{digest:x}  {archive}\n")).unwrap();
    let wrong = run("v99.0.0", "1.0.0", &[]);
    assert!(
        !wrong.status.success()
            && String::from_utf8_lossy(&wrong.stderr).contains("expected openkart"),
        "{wrong:?}"
    );
    assert_eq!(fs::read(&server).unwrap(), b"old host");
    assert!(!root.join("new-skills").exists());
    let ok = run("v99.0.0", "", &["--skills-dir", "custom skills"]);
    assert!(ok.status.success(), "{ok:?}");
    assert_eq!(fs::read(&server).unwrap(), b"new host");
    assert_eq!(fs::read(root.join("new-skills")).unwrap(), b"refreshed\n");
    assert!(!root.join("wrong").exists());
    assert_eq!(fs::read_dir(&bin).unwrap().count(), 3);
}
