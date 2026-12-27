//! Explicit KSV destinations and the encoder shared with optional PB playback.

use super::{
    build_ksv_info_with_metadata, encode_ksv_bytes, ksv_track_id, BestRecorder, ExportOutcome,
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn export_parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn export_new(path: &Path, bytes: &[u8]) -> ExportOutcome {
    let write = || -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(export_parent(path))?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    };
    match write() {
        Ok(()) => ExportOutcome::Saved,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => ExportOutcome::Exists,
        Err(e) => ExportOutcome::WriteFailed(e.kind()),
    }
}

pub(super) fn export_recording_new(
    recorder: &BestRecorder,
    path: &Path,
    best_time_ms: i64,
    stamps: &[f64],
    reserved: bool,
) -> Result<ExportOutcome, String> {
    let bytes = recorder.encoded(best_time_ms, stamps)?;
    if reserved {
        return Ok(if path.symlink_metadata().is_ok() {
            ExportOutcome::Exists
        } else {
            ExportOutcome::WriteFailed(io::ErrorKind::InvalidInput)
        });
    }
    Ok(export_new(path, &bytes))
}

// Keep both the link entry (which recovery may replace) and its destination
// (which PB reads and locking may follow). The final leaf need not exist yet.
fn export_aliases(path: &Path) -> Vec<PathBuf> {
    const MAX_LINKS: usize = 64;
    let mut entries = Vec::new();
    let mut path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    for hop in 0..=MAX_LINKS {
        // PB settlement can create missing directories below an aliased root.
        let entry = path
            .ancestors()
            .skip(1)
            .find_map(|dir| Some(dir.canonicalize().ok()?.join(path.strip_prefix(dir).ok()?)))
            .unwrap_or_else(|| path.clone());
        if entries.contains(&entry) {
            break;
        }
        entries.push(entry);
        if hop == MAX_LINKS {
            break;
        }
        let Ok(link) = fs::read_link(&path) else {
            break;
        };
        path = export_parent(&path).join(link);
    }
    entries
}

fn same_export_dir(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (a.metadata(), b.metadata()) {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
    }
    false
}

fn folds_export_case(dir: &Path) -> bool {
    cfg!(any(target_os = "macos", windows)) || probe_export_case(dir).unwrap_or(true)
}

// The export directory may be a mount point with different rules from its
// parent. Only a confirmed miss for a live probe permits distinct spellings.
fn probe_export_case(dir: &Path) -> io::Result<bool> {
    let probe = tempfile::Builder::new().prefix(".case-").tempfile_in(dir)?;
    let name = probe.path().file_name().expect("named temporary file");
    let folded = dir.join(name.to_ascii_uppercase()).try_exists();
    probe.close()?;
    folded
}

fn same_export_entry(a: &Path, b: &Path) -> bool {
    let (Some(left), Some(right)) = (a.file_name(), b.file_name()) else {
        return a == b;
    };
    left.eq_ignore_ascii_case(right)
        && same_export_dir(export_parent(a), export_parent(b))
        && (left == right || folds_export_case(export_parent(a)))
}

// PB recovery can move or replace existing files. Never let it bypass
// exclusive export creation, even if the parent directory is aliased.
pub(super) fn conflicts_with_best(target: &Path, best: &Path) -> bool {
    let targets = export_aliases(target);
    [
        best,
        &best.with_extension("json"),
        &best.with_extension("lock"),
    ]
    .into_iter()
    .flat_map(export_aliases)
    .any(|entry| {
        targets
            .iter()
            .any(|target| same_export_entry(target, &entry))
    })
}

fn validate_export_timestamps(stamps: &[f64]) -> Result<(), String> {
    let (frames, remainder) = stamps.as_chunks::<9>();
    if !remainder.is_empty() {
        return Err("KSV export has an incomplete stamp".into());
    }
    let mut previous = None;
    for (index, stamp) in frames.iter().enumerate() {
        let time = stamp[0];
        if !time.is_finite() || time.fract() != 0. || !(0. ..=i16::MAX as f64).contains(&time) {
            return Err(format!(
                "KSV export timestamp at frame {index} is outside the non-negative i16 range"
            ));
        }
        if previous.is_some_and(|previous| time < previous) {
            return Err("KSV export timestamps are not in playback order".into());
        }
        previous = Some(time);
    }
    Ok(())
}

impl BestRecorder {
    pub(super) fn encoded(&self, best_time_ms: i64, stamps: &[f64]) -> Result<Vec<u8>, String> {
        validate_export_timestamps(stamps)?;
        let mut info = build_ksv_info_with_metadata(
            &ksv_track_id(&self.track),
            self.competition.speed.speed_type(),
            best_time_ms,
            stamps,
            self.competition.record_metadata.as_ref(),
            self.start_slot,
        )?;
        self.competition.encode(&mut info)?;
        encode_ksv_bytes(&info, self.ceiling)
    }
}

#[test]
fn export_checks_frame_boundaries_before_timestamps() {
    let build = |stamps: &[f64]| super::build_ksv_info("track", 0, 100, stamps);
    assert!(validate_export_timestamps(&[]).is_ok());
    assert!(build(&[]).is_err());

    let mut stamps = [1.; 27];
    assert!(validate_export_timestamps(&stamps).is_ok());
    stamps[9] = 1.5;
    stamps[18] = -1.;
    let error = validate_export_timestamps(&stamps).unwrap_err();
    assert!(error.contains("frame 1 "), "{error}");
    let truncated = &stamps[..26];
    let error = validate_export_timestamps(truncated).unwrap_err();
    assert_eq!(error, "KSV export has an incomplete stamp");
    assert!(build(truncated).is_err());
}

#[cfg(test)]
mod tests;
