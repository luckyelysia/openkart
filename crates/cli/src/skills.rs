//! Install and print the same embedded skill bundle.
use clap::{Subcommand, ValueEnum};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

const STUB: &str = include_str!("../skills/openkart/SKILL.md");
macro_rules! reference {
    ($topic:literal) => {
        (
            $topic,
            include_str!(concat!("../skills/openkart/references/", $topic, ".md")),
        )
    };
}

const REFERENCES: &[(&str, &str)] = &[
    reference!("catalog"),
    reference!("race"),
    reference!("tuning"),
    reference!("profile"),
    reference!("replay"),
    reference!("multiplayer"),
    reference!("advanced"),
    reference!("troubleshooting"),
];

// Use the same visible leaves as schema, including flattened subcommands.
// Group by workflow, leaving the individual command names and summaries to clap.
fn command_index() -> io::Result<String> {
    let (_, commands) = crate::machine::command_tree();
    let mut index = include_str!("../help/skill-index.zh-CN.md").to_owned();
    index.push('\n');
    for command in commands {
        let path = command["path"].as_str().expect("command path");
        let group = path
            .strip_prefix("api.")
            .unwrap_or(path)
            .split('.')
            .next()
            .unwrap();
        let topic = match group {
            "catalog" if path == "api.catalog.tuning" => "tuning",
            "catalog" | "list" => "catalog",
            "run" | "play" | "progress" | "lesson" | "content" | "share" => "race",
            "profile" | "config" => "profile",
            "tune" => "tuning",
            "replay" => "replay",
            "schema" | "session" | "render" | "race" | "skills" | "update" => "advanced",
            _ => return Err(io::Error::other(format!("missing skill topic for {path}"))),
        };
        let summary = command["summary"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| io::Error::other(format!("missing /// help for {path}")))?;
        index.push_str(&format!("- `{path}` · {topic} · {summary}\n"));
    }
    Ok(index)
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Print this build's agent guide as Markdown.
    Get {
        /// Print the exact SKILL.md that install would create instead.
        #[arg(long)]
        stub: bool,
        /// Print one workflow or the generated command index.
        #[arg(long, conflicts_with = "stub", value_parser = clap::builder::PossibleValuesParser::new(REFERENCES.iter().map(|r| r.0).chain(["index"])))]
        topic: Option<String>,
    },
    /// Install openkart/SKILL.md and references without replacing existing files.
    ///
    /// Pass --replace to update bundled files, including local edits.
    /// In a terminal, select one or more agents by number. With redirected
    /// streams or CI set, default to Codex (.agents/skills) only. Pass
    /// --harness or a directory to skip the menu and choose one destination.
    Install {
        /// Use this skills directory directly, e.g. .claude/skills.
        #[arg(conflicts_with_all = ["harness", "project"])]
        skills_dir: Option<PathBuf>,
        /// Select one agent's skills directory.
        #[arg(long, value_enum)]
        harness: Option<Harness>,
        /// Install under the current directory. In Git, run at the repository root for DeepSeek.
        #[arg(long)]
        project: bool,
        /// Overwrite differing bundled files, including local edits. Keep all other files.
        ///
        /// Use a real directory path without symlinks. Each file is replaced
        /// atomically, with SKILL.md published last.
        #[arg(long)]
        replace: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Harness {
    /// Codex (shared .agents/skills).
    Codex,
    /// Claude Code (.claude/skills).
    #[value(alias = "claude-code")]
    Claude,
    /// Pi (~/.pi/agent/skills or .pi/skills in a project).
    Pi,
    /// DeepSeek Harness (.dsh/skills). Run --project at the repository root.
    #[value(alias = "dsh", alias = "deepseek-harness")]
    Deepseek,
    /// WorkBuddy (~/.workbuddy/skills or .codebuddy/skills). Check activation in the app.
    Workbuddy,
}

impl Harness {
    fn skills_dir(self, project: bool) -> Result<PathBuf, String> {
        let (user, local, override_var) = match self {
            Self::Codex => (".agents", ".agents", None),
            Self::Claude => (".claude", ".claude", Some("CLAUDE_CONFIG_DIR")),
            Self::Pi => (".pi/agent", ".pi", Some("PI_CODING_AGENT_DIR")),
            Self::Deepseek => (".dsh", ".dsh", Some("DSH_HOME")),
            Self::Workbuddy => (".workbuddy", ".codebuddy", None),
        };
        let (mut root, subdir) = if project {
            let cwd = env::current_dir().map_err(|e| format!("cannot locate project: {e}"))?;
            if self == Self::Deepseek {
                // DSH only reads the nearest Git root. Never silently write above cwd.
                for parent in cwd.ancestors() {
                    if parent
                        .join(".git")
                        .try_exists()
                        .map_err(|e| format!("{}: {e}", parent.display()))?
                    {
                        if parent != cwd {
                            return Err(format!(
                                "run --project for DeepSeek Harness from {}",
                                parent.display()
                            ));
                        }
                        break;
                    }
                }
            }
            (cwd, local)
        } else if let Some((key, value)) = override_var
            .and_then(|key| env::var_os(key).map(|value| (key, value)))
            .filter(|(_, value)| !value.as_encoded_bytes().trim_ascii().is_empty())
        {
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err(format!(
                    "{key} must be absolute or pass a skills directory explicitly"
                ));
            }
            (path, "")
        } else {
            // On Windows a shell's HOME can differ from the profile used by agents.
            let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            let home = env::var_os(key).map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .ok_or_else(|| format!("set {key} to an absolute user home, use --project or pass a skills directory"))?;
            (home, user)
        };

        // A checkout can contain links redirecting a preset outside the project.
        // Check before create_dir_all can create anything through such a link.
        for part in Path::new(subdir).join("skills").iter() {
            root.push(part);
            match root.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err(format!("{}: expected a real directory", root.display())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", root.display())),
            }
        }
        Ok(root)
    }
}

fn choose(project: bool) -> io::Result<Vec<Harness>> {
    let mut prompt = io::stderr().lock();
    writeln!(prompt, "Choose where to install the OpenKart skill:")?;
    let options = Harness::value_variants();
    for (i, &agent) in options.iter().enumerate() {
        let label = match agent {
            Harness::Codex if project => {
                "Codex, Pi with project trust (in Git, DeepSeek reads only the repository root)"
            }
            Harness::Codex => "Codex (shared with Pi and DeepSeek by default)",
            Harness::Claude => "Claude Code",
            Harness::Pi => "Pi",
            Harness::Deepseek => "DeepSeek Harness",
            Harness::Workbuddy => "WorkBuddy (check activation in the app)",
        };
        let path = match agent.skills_dir(project) {
            Ok(path) => path.display().to_string(),
            Err(e) => format!("unavailable: {e}"),
        };
        writeln!(prompt, "  {}. {label}  {path}", i + 1)?;
    }
    write!(
        prompt,
        "Enter numbers separated by commas (e.g. 1,2), or press Enter to cancel: "
    )?;
    prompt.flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let mut selected = Vec::new();
    if line.trim().is_empty() {
        return Ok(selected);
    }
    for part in line.split(',') {
        let agent = part
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| options.get(i))
            .ok_or_else(|| {
                io::Error::other("invalid selection. Enter menu numbers separated by commas")
            })?;
        if !selected.contains(agent) {
            selected.push(*agent);
        }
    }
    Ok(selected)
}

fn install_selected(
    skills_dir: Option<PathBuf>,
    harness: Option<Harness>,
    project: bool,
    replace: bool,
) -> Result<(), String> {
    if let Some(path) = skills_dir {
        return install_one(path, "", replace);
    }
    let interactive = env::var_os("CI").is_none()
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal();
    let agents = if let Some(agent) = harness {
        vec![agent]
    } else if interactive {
        choose(project).map_err(|e| format!("cannot select agents: {e}"))?
    } else {
        vec![Harness::Codex]
    };
    let mut failures = Vec::new();
    for agent in agents {
        let note = match agent {
            Harness::Workbuddy => "\nCheck WorkBuddy's installed skills. Upload and enable the skill if needed.",
            Harness::Codex if project && !interactive && harness.is_none() => concat!(
                "\nShared directory only. In Git, DeepSeek reads project skills only at the repository root.",
                "\nFor Claude Code or WorkBuddy use --harness claude or --harness workbuddy.",
            ),
            Harness::Codex if !interactive && harness.is_none() =>
                "\nShared directory only. For Claude Code or WorkBuddy use --harness claude or --harness workbuddy.",
            _ => "",
        };
        if let Err(e) = agent
            .skills_dir(project)
            .and_then(|dir| install_one(dir, note, replace))
        {
            failures.push(e);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

fn install_one(skills_dir: PathBuf, note: &str, replace: bool) -> Result<(), String> {
    let dir = skills_dir.join("openkart");
    let path = dir.join("SKILL.md");
    let status = install(&dir, if replace { Mode::Replace } else { Mode::Create })
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(io::stdout(), "{status} {}{note}", path.display())
        .map_err(|e| format!("cannot write stdout: {e}"))
}

pub(super) fn execute(action: Action) -> Result<(), String> {
    match action {
        Action::Get {
            topic: Some(name), ..
        } if name == "index" => {
            command_index().and_then(|page| io::stdout().write_all(page.as_bytes()))
        }
        Action::Get { stub: true, .. } => io::stdout().write_all(STUB.as_bytes()),
        Action::Get {
            topic: Some(name), ..
        } => {
            let (_, page) = REFERENCES
                .iter()
                .find(|r| r.0 == name)
                .expect("validated topic");
            io::stdout().write_all(page.as_bytes())
        }
        Action::Get { .. } => {
            let mut guide = format!("# OpenKart {}\n\n", env!("CARGO_PKG_VERSION"));
            // Keep the legacy guide readable without the skill's YAML front matter.
            let (_, body) = STUB.split_once("\n---").expect("skill front matter");
            guide.push_str(body.trim_start());
            for (_, page) in REFERENCES {
                guide.push('\n');
                guide.push_str(page);
            }
            guide.push('\n');
            guide.push_str(&command_index().map_err(|e| e.to_string())?);
            io::stdout().write_all(guide.as_bytes())
        }
        Action::Install {
            skills_dir,
            harness,
            project,
            replace,
        } => return install_selected(skills_dir, harness, project, replace),
    }
    .map_err(|e| format!("cannot write stdout: {e}"))
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true; // Includes junctions and other reparse points.
        }
    }
    meta.is_symlink()
}

fn check_directory(path: &Path, replace: bool) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() && (!replace || !is_link(&meta)) => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "{}: expected a real directory",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Create,
    Replace,
    Refresh,
}

pub(super) fn refresh(extra: Vec<PathBuf>) -> Result<(), String> {
    let mut dirs = BTreeSet::new();
    for &agent in Harness::value_variants() {
        for project in [false, true] {
            if let Ok(dir) = agent.skills_dir(project) {
                dirs.insert(dir);
            }
        }
    }
    // Earlier Codex instructions used this location explicitly.
    if let Some(home) = crate::config::home_dir().filter(|home| home.is_absolute()) {
        dirs.insert(home.join(".codex/skills"));
    }
    dirs.extend(extra);
    let mut errors = Vec::new();
    let mut found = false;
    for root in dirs {
        let dir = root.join("openkart");
        let entry = dir.join("SKILL.md");
        match entry.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => errors.push(format!("{}: {e}", entry.display())),
            Ok(_) => {
                found = true;
                match install(&dir, Mode::Refresh) {
                    Ok(status) => println!("{status} {}", entry.display()),
                    Err(e) => errors.push(format!("{}: {e}", entry.display())),
                }
            }
        }
    }
    if errors.is_empty() {
        if !found {
            println!("No installed OpenKart skills found.");
        }
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

// Hash only the bundled pages. Never take a destination filename from the
// receipt. A manually edited file remains protected across repeated updates.
fn fingerprint(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn install(dir: &Path, mode: Mode) -> io::Result<&'static str> {
    let replace = mode != Mode::Create;
    let refs = dir.join("references");
    // Explicit paths and agent home overrides can also redirect writes.
    if replace {
        let absolute = std::path::absolute(dir)?;
        let parents: Vec<_> = absolute.ancestors().skip(1).collect();
        for parent in parents.into_iter().rev() {
            // Match the fixed system aliases accepted by machine::files.
            #[cfg(target_os = "macos")]
            if matches!(parent.to_str(), Some("/tmp" | "/var" | "/etc")) {
                continue;
            }
            check_directory(parent, true)?;
        }
    }
    check_directory(dir, replace)?;
    check_directory(&refs, replace)?;

    let receipt = dir.join(".openkart-files.json");
    let (before, permissions) = match receipt.symlink_metadata() {
        Ok(meta) if meta.is_file() && !is_link(&meta) && meta.len() < 64 * 1024 => {
            (Some(fs::read(&receipt)?), Some(meta.permissions()))
        }
        Ok(_) => {
            return Err(io::Error::other(format!(
                "{}: invalid skill receipt",
                receipt.display()
            )))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (None, None),
        Err(e) => return Err(e),
    };
    // 5.3.0 predates receipts. Recognize only its exact shipped files.
    let previous: BTreeMap<String, String> = serde_json::from_slice(
        before
            .as_deref()
            .unwrap_or(include_bytes!("../skills/legacy-5.3.0.json")),
    )?;
    if mode == Mode::Refresh && before.is_none() {
        let entry = dir.join("SKILL.md");
        let meta = entry.symlink_metadata()?;
        if is_link(&meta) || !meta.is_file() {
            return Err(io::Error::other("expected a regular skill entry"));
        }
        if meta.len() > 1024 * 1024 {
            return Ok("Skipped unrecognized");
        }
        let stub = fs::read(entry)?;
        if stub != STUB.as_bytes() && previous.get("SKILL.md") != Some(&fingerprint(&stub)) {
            return Ok("Skipped unrecognized");
        }
    }
    let mut hashes = BTreeMap::new();
    // Check every conflict before changing any files. Publish the entry last.
    let index = command_index()?;
    let files = REFERENCES
        .iter()
        .copied()
        .chain([("index", index.as_str())])
        .map(|(name, page)| {
            (
                refs.join(format!("{name}.md")),
                page,
                format!("--topic {name}"),
            )
        })
        .chain(std::iter::once((
            dir.join("SKILL.md"),
            STUB,
            "--stub".to_owned(),
        )));
    let mut changes = Vec::new();
    for (path, content, option) in files {
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        hashes.insert(name.clone(), fingerprint(content.as_bytes()));
        match path.symlink_metadata() {
            Ok(meta) if replace && (!meta.is_file() || is_link(&meta)) => {
                return Err(io::Error::other(format!(
                    "{}: expected a regular file", path.display()
                )));
            }
            Ok(meta) if meta.is_file() && meta.len() == content.len() as u64
                && fs::read(&path)? == content.as_bytes() => {}
            Ok(meta) if mode == Mode::Refresh && (meta.len() > 1024 * 1024 ||
                previous.get(&name) != Some(&fingerprint(&fs::read(&path)?))) => {
                eprintln!("Kept local changes: {}", path.display());
            }
            Ok(meta) if replace => changes.push((path, content, Some(meta.permissions()))),
            Ok(_) => return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists. Compare with `openkart skills get {option}` and merge manually", path.display()),
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => changes.push((path, content, None)),
            Err(e) => return Err(e),
        }
    }
    let after = serde_json::to_vec_pretty(&hashes)?;
    let write_receipt = before.as_deref() != Some(&after);
    if !replace && before.is_some() && write_receipt {
        return Err(io::Error::other(
            "skill receipt differs. Use openkart update --skills-only",
        ));
    }
    let status = if changes.is_empty() {
        "Unchanged"
    } else {
        "Installed"
    };
    fs::create_dir_all(&refs)?;
    for (path, content, permissions) in changes {
        // None selects persist_noclobber, including when installers race.
        crate::machine::persist(&path, content.as_bytes(), permissions)?;
    }
    if write_receipt {
        crate::machine::persist(&receipt, &after, permissions)?;
    }
    Ok(status)
}
