//! Local progress is separate from time trial records and profile contents.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) fn directory(
    config: &Path,
    profile: Option<&Path>,
    data: &Path,
) -> Result<PathBuf, String> {
    let mut key = Sha256::new();
    key.update([u8::from(profile.is_some())]);
    let rider = std::path::absolute(profile.unwrap_or(config)).map_err(|e| e.to_string())?;
    key.update(rider.as_os_str().as_encoded_bytes());
    let index = data.join("aaa.pk");
    let mut source = fs::File::open(&index).map_err(|e| format!("{}: {e}", index.display()))?;
    let mut pack = Sha256::new();
    io::copy(&mut source, &mut pack).map_err(|e| e.to_string())?;
    key.update(pack.finalize());
    Ok(crate::config::home_dir()
        .ok_or("Missing home directory")?
        .join(".openkart")
        .join("progress")
        .join(format!("{:x}", key.finalize())))
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Story {
    pub last: Option<String>,
    pub passed: BTreeSet<String>,
}

impl Story {
    pub fn read(dir: &Path) -> Result<Self, String> {
        let path = dir.join("story-v1.json");
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if file.metadata().map_err(|e| e.to_string())?.len() > 1024 * 1024 {
            return Err(format!("Oversized story progress in {}", path.display()));
        }
        let story: Self =
            serde_json::from_reader(file).map_err(|e| format!("{}: {e}", path.display()))?;
        if story.last.iter().chain(&story.passed).any(|id| !valid(id)) {
            return Err(format!("Invalid story progress in {}", path.display()));
        }
        Ok(story)
    }

    pub fn record(dir: &Path, mission: &str, passed: bool) -> Result<(), String> {
        if !valid(mission) {
            return Err("Invalid mission selector".into());
        }
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("story.lock"))
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        let mut story = Self::read(dir)?;
        story.last = Some(mission.into());
        if passed {
            story.passed.insert(mission.into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut tmp, &story).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(dir.join("story-v1.json"))
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn valid(id: &str) -> bool {
    matches!(id.split(':').count(), 2 | 3)
        && id.split(':').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub track: String,
    pub kart: Option<String>,
    pub character: Option<String>,
    pub speed: String,
    pub laps: u32,
}

impl From<&crate::Share> for Selection {
    fn from(share: &crate::Share) -> Self {
        Self {
            track: share.track.clone(),
            kart: share.profile.kart.clone(),
            character: share.profile.character.clone(),
            speed: share.speed.clone(),
            laps: share.laps.get(),
        }
    }
}

impl Selection {
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(dir.join("last-selection.json"))?;
        Ok(())
    }
}

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Local Data directory.
    #[arg(long)]
    client: Option<PathBuf>,
    /// Override the rider profile used for progress.
    #[arg(long, conflicts_with = "no_profile")]
    profile: Option<PathBuf>,
    /// Use progress scoped to the configuration instead of a rider.
    #[arg(long)]
    no_profile: bool,
    /// Read only story history, without opening the lesson catalog.
    #[arg(long)]
    story_only: bool,
    /// Read the last remembered local race selection.
    #[arg(long, conflicts_with = "story_only", requires = "json")]
    last_race: bool,
    /// Emit structured data for terminal clients.
    #[arg(long)]
    json: bool,
}

pub(super) fn show(config: Option<&Path>, args: Args) -> Result<(), String> {
    let resolved = crate::ResolvedConfig::load(&crate::active_config_path(config)?)?;
    let data =
        crate::config::required_client(args.client.as_deref().or(resolved.client.as_deref()))?;
    let profile = if args.no_profile {
        None
    } else {
        args.profile.as_deref().or(resolved.profile.as_deref())
    };
    let dir = directory(&resolved.config_path, profile, &data)?;
    if args.last_race {
        let file = std::fs::File::open(dir.join("last-selection.json"))
            .map_err(|e| format!("{} ({e})", crate::player_text("no_race")))?;
        let selection: Selection = serde_json::from_reader(file).map_err(|e| e.to_string())?;
        return crate::write_summary(io::stdout().lock(), &selection);
    }
    let story = Story::read(&dir).map_err(|reason| {
        // Offer a read-only way back into the story. Never replace a
        // damaged save or disable recording silently.
        let retry = crate::play::call::cli(config, &["run", "--story", "play", "--records", "off"])
            .and_then(|mut cmd| {
                cmd.arg("--client").arg(&data);
                if args.no_profile {
                    cmd.arg("--no-profile");
                } else if let Some(path) = &args.profile {
                    cmd.arg("--profile").arg(path);
                }
                crate::play::call::render(&cmd)
            })
            .unwrap_or_else(|_| "openkart run --story play --records off".to_string());
        format!(
            "{reason}\n{}\n{retry}",
            crate::player_text("story_recovery")
        )
    })?;
    if args.story_only && args.json {
        return crate::write_summary(io::stdout().lock(), &story);
    }
    let courses = if args.story_only {
        Vec::new()
    } else {
        crate::lesson::rows(&openkart_runtime::lessons::list(&data)?, &dir)?
    };
    if args.json {
        return crate::write_summary(
            io::stdout().lock(),
            &serde_json::json!({"story":story,"courses":courses}),
        );
    }
    println!(
        "{}  {}",
        crate::player_text("last"),
        story.last.as_deref().unwrap_or("-")
    );
    println!("{}  {}", crate::player_text("missions"), story.passed.len());
    for id in &story.passed {
        println!("  {id}");
    }
    if !args.story_only {
        let passed = courses.iter().filter(|c| c.completed_ms.is_some()).count();
        let count = courses.iter().filter(|c| c.saved && c.supported).count();
        println!("{}  {passed}/{count}", crate::player_text("completed"));
        for row in courses {
            if let Some(ms) = row.completed_ms {
                println!("  {}  {}  {ms} ms", row.id, row.title);
            }
        }
    }
    Ok(())
}
#[test]
fn story_keeps_passes_when_replaying_and_preserves_bad_files() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    Story::record(d, "chapter1:1", true).unwrap();
    Story::record(d, "chapter1:2:0", false).unwrap();
    let loaded = Story::read(d).unwrap();
    assert_eq!(loaded.last.as_deref(), Some("chapter1:2:0"));
    assert!(loaded.passed.contains("chapter1:1"));
    assert_eq!(loaded.passed.len(), 1);
    let file = d.join("story-v1.json");
    fs::write(&file, b"broken").unwrap();
    assert!(Story::record(d, "chapter1:2", true).is_err());
    assert_eq!(fs::read(file).unwrap(), b"broken");
}

#[test]
fn stored_progress_is_scoped_by_pack_and_rider() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    fs::write(d.join("aaa.pk"), b"one").unwrap();
    let config = d.join("config.yaml");
    let account = d.join("rider.json");
    let base = directory(&config, None, d).unwrap();
    assert_ne!(base, directory(&config, Some(&account), d).unwrap());
    fs::write(d.join("aaa.pk"), b"two").unwrap();
    assert_ne!(base, directory(&config, None, d).unwrap());
}
