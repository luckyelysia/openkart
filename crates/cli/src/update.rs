//! Use the installers shipped in this build, never a script fetched at runtime.
use semver::Version;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[arg(long = "config", global = true, hide = true)]
    config_path: Option<PathBuf>,
    /// Report the installed and latest stable versions without installing anything.
    #[arg(long, conflicts_with_all = ["skills_only", "skills_dir"])]
    check: bool,
    /// Refresh installed skills from this binary without contacting GitHub.
    #[arg(long)]
    skills_only: bool,
    /// Also refresh an existing OpenKart skill under this custom skills directory. Repeatable.
    #[arg(long, value_name = "DIR")]
    skills_dir: Vec<PathBuf>,
}

#[cfg(not(windows))]
fn installer(stage: Option<(&str, &Path)>) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", include_str!("../../../install.sh"), "install.sh"]);
    if let Some((tag, dir)) = stage {
        cmd.args(["--version", tag, "--install-dir"]).arg(dir);
    } else {
        cmd.arg("--print-latest");
    }
    cmd
}

#[cfg(windows)]
fn installer(stage: Option<(&str, &Path)>) -> Command {
    let mut cmd = Command::new("powershell.exe");
    // Keep paths and tag values out of the PowerShell source.
    let flags = if let Some((tag, dir)) = stage {
        cmd.env("OPENKART_STAGE", dir).env("OPENKART_TAG", tag);
        "-NoPath -Version $env:OPENKART_TAG -InstallDir $env:OPENKART_STAGE"
    } else {
        "-PrintLatest"
    };
    cmd.args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "& {{\n{}\n}} {flags}",
            include_str!("../../../install.ps1")
        ));
    cmd
}

fn output(cmd: &mut Command) -> Result<String, String> {
    let result = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run {}: {e}", cmd.get_program().to_string_lossy()))?;
    if !result.status.success() {
        return Err(format!(
            "{} failed ({}): {}",
            cmd.get_program().to_string_lossy(),
            result.status,
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn release(stage: Option<(&str, &Path)>) -> Result<String, String> {
    output(
        installer(stage)
            .env_remove("OPENKART_VERSION")
            .env_remove("OPENKART_INSTALL_DIR"),
    )
}

fn stable(tag: &str) -> Result<Version, String> {
    let version = tag
        .strip_prefix('v')
        .and_then(|v| Version::parse(v).ok())
        .filter(|v| v.pre.is_empty() && v.build.is_empty());
    version.ok_or_else(|| format!("unexpected stable release tag: {tag:?}"))
}

// Both programs have already passed the release checksum check. Keep a copy
// of the previous server until the player has been replaced successfully.
fn publish(exe: &Path, stage: &Path) -> io::Result<()> {
    let player = stage.join(format!("openkart{}", env::consts::EXE_SUFFIX));
    let server_name = format!("direct-server{}", env::consts::EXE_SUFFIX);
    let server = exe.with_file_name(&server_name);
    let backup = stage.join("previous-server");
    let had_server = match server.symlink_metadata() {
        Ok(meta) if meta.is_file() => {
            fs::copy(&server, &backup)?;
            true
        }
        Ok(_) => {
            return Err(io::Error::other(format!(
                "expected a regular file: {}",
                server.display()
            )))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    #[cfg(windows)]
    let old = stage.join("previous.exe");
    #[cfg(windows)]
    fs::copy(exe, &old)?;
    fs::rename(stage.join(server_name), &server)?;
    #[cfg(not(windows))]
    let result = fs::rename(player, exe);
    #[cfg(windows)]
    let result = self_replace::self_replace(player);
    if let Err(error) = result {
        let rollback = if had_server {
            fs::rename(backup, &server)
        } else {
            fs::remove_file(&server)
        };
        #[cfg(windows)]
        if !exe.try_exists()? {
            fs::rename(old, exe)?;
        }
        rollback?;
        return Err(error);
    }
    Ok(())
}

pub(super) fn run(args: Args) -> Result<(), String> {
    if args.skills_only {
        return crate::skills::refresh(args.skills_dir);
    }
    let tag = release(None)?;
    let latest = stable(&tag)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|e| e.to_string())?;
    let upgrade = latest.cmp_precedence(&current).is_gt();
    println!("OpenKart {current} · latest stable {tag}");
    if upgrade {
        println!("Update available: {tag}");
    } else {
        println!("No upgrade needed.");
    }
    if args.check {
        return Ok(());
    }
    if !upgrade {
        return crate::skills::refresh(args.skills_dir);
    }

    let exe = env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("cannot determine install directory")?;
    let stage = tempfile::Builder::new()
        .prefix(".openkart-update-")
        .tempdir_in(dir)
        .map_err(|e| format!("cannot stage update in {}: {e}", dir.display()))?;
    eprintln!("Downloading and verifying {tag} from GitHub Releases…");
    release(Some((&tag, stage.path())))?;
    let candidate = stage
        .path()
        .join(format!("openkart{}", env::consts::EXE_SUFFIX));
    let version = output(Command::new(&candidate).arg("--version"))?;
    if version != format!("openkart {latest}") {
        return Err(format!("expected openkart {latest}, got {version:?}"));
    }
    publish(&exe, stage.path()).map_err(|e| format!("cannot update {}: {e}", exe.display()))?;
    println!("Updated {} to {tag}", exe.display());

    // Only the new executable knows the new guide, topics and command index.
    let mut cmd = Command::new(&exe);
    cmd.args(["update", "--skills-only"]);
    for dir in args.skills_dir {
        cmd.arg("--skills-dir").arg(dir);
    }
    let status = cmd
        .stdin(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("CLI updated. Retry skill refresh with openkart update --skills-only".into());
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn failed_player_swap_restores_the_server() {
    let root = tempfile::tempdir().unwrap();
    let stage = tempfile::tempdir_in(root.path()).unwrap();
    let exe = root.path().join("openkart");
    let server = root.path().join("direct-server");
    fs::write(&exe, b"old player").unwrap();
    for installed in [false, true] {
        if installed {
            fs::write(&server, b"old host").unwrap();
        }
        fs::write(stage.path().join("direct-server"), b"new host").unwrap();
        // Missing staged player forces a failure after the server was moved.
        assert!(publish(&exe, stage.path()).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old player");
        assert_eq!(server.exists(), installed);
        if installed {
            assert_eq!(fs::read(&server).unwrap(), b"old host");
        }
    }
}
