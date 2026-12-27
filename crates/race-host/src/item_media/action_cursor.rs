//! Local delivery state only. The room still sends its full recent history.
use super::{ItemMedia, ItemView};
use crate::host::inputs::RaceId;
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};

const LIMIT: u64 = 512;

#[derive(serde::Serialize, serde::Deserialize)]
enum CursorFormat {
    #[serde(rename = "openkart.driver-actions/1")]
    V1,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionCursor {
    format: CursorFormat,
    race: u64,
    serials: [u64; 8],
}

fn check_file(md: &fs::Metadata) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    if !md.is_file() || md.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

// Display only the category. Tempfile and OS errors can contain local paths.
fn warning(operation: &str, error: &io::Error) -> String {
    format!(
        "Cannot {operation} driver action cursor: {:?}",
        error.kind()
    )
}

impl ActionCursor {
    fn load(path: &Path) -> io::Result<Option<Self>> {
        match fs::symlink_metadata(path) {
            Ok(md) => check_file(&md)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        let mut options = OpenOptions::new();
        options.read(true);
        // A link or FIFO could replace the file between inspection and open.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(path)?;
        check_file(&file.metadata()?)?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Some(serde_json::from_slice(&bytes)?))
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        file.write_all(&serde_json::to_vec(self)?)?;
        // Replace only an existing, bounded cursor. Never clobber a file
        // that appeared while creating the first cursor.
        if Self::load(path)?.is_some() {
            file.persist(path)?;
        } else {
            file.persist_noclobber(path)?;
        }
        Ok(())
    }
}

impl ItemMedia {
    pub(crate) fn accept_room_view(
        &mut self,
        view: ItemView,
        race: RaceId,
        first: bool,
        file: Option<&Path>,
    ) {
        let now = view.now;
        let Some(path) = file.filter(|_| self.explicit_fly_actions) else {
            return self.accept_view(view, now);
        };
        // Only a validated subscription can restore progress. An in-place
        // display rebuild already inherits the live cursor from resume_from.
        if first {
            match ActionCursor::load(path) {
                Ok(Some(saved)) if saved.race == race.0 => {
                    for (last, serial) in self.last_action.iter_mut().zip(saved.serials) {
                        if serial <= view.driver_action_limit() {
                            *last = serial;
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("{}", warning("restore", &e)),
            }
        }
        let before = self.last_action;
        self.accept_view(view, now);
        // Commit only after the display consumes an action. A network worker
        // may receive many snapshots that never reach the display.
        if before != self.last_action {
            let cursor = ActionCursor {
                format: CursorFormat::V1,
                race: race.0,
                serials: std::array::from_fn(|i| self.last_action[i]),
            };
            if let Err(e) = cursor.save(path) {
                eprintln!("{}", warning("save", &e));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor() -> ActionCursor {
        ActionCursor {
            format: CursorFormat::V1,
            race: 42,
            serials: [1; 8],
        }
    }

    #[test]
    fn rejects_oversized_and_unrelated_files_without_replacing_them() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("actions");
        let mut bytes = serde_json::to_vec(&cursor())?;
        bytes.resize(LIMIT as usize, b' ');
        fs::write(&path, &bytes)?;
        assert!(ActionCursor::load(&path)?.is_some());
        // Valid JSON in the first 512 bytes must not conceal a longer file.
        bytes.push(b' ');
        for contents in [
            bytes,
            br#"{"race":42,"serials":[1,1,1,1,1,1,1,1]}"#.to_vec(),
            br#"{"format":"openkart.driver-actions/1","race":42,"serials":[1,1,1,1,1,1,1,1],"token":"rotated"}"#.to_vec(),
        ] {
            fs::write(&path, &contents)?;
            assert!(ActionCursor::load(&path).is_err());
            assert!(cursor().save(&path).is_err());
            assert_eq!(fs::read(&path)?, contents);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_and_fifos_on_read_and_write() -> io::Result<()> {
        use std::os::unix::fs::{symlink, FileTypeExt};
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("target");
        cursor().save(&target)?;
        let link = dir.path().join("link");
        symlink(&target, &link)?;
        let fifo = dir.path().join("fifo");
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()?
            .success());
        for path in [&link, &fifo] {
            assert!(ActionCursor::load(path).is_err());
            assert!(cursor().save(path).is_err());
        }
        assert!(fs::symlink_metadata(&link)?.is_symlink());
        assert!(fs::symlink_metadata(&fifo)?.file_type().is_fifo());
        assert_eq!(ActionCursor::load(&target)?.unwrap().race, 42);
        Ok(())
    }

    #[test]
    fn warnings_omit_tempfile_paths_and_error_details() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("private-directory").join("actions");
        let save = cursor().save(&path).unwrap_err();
        let restore = io::Error::new(io::ErrorKind::InvalidData, path.display().to_string());
        assert_eq!(
            warning("save", &save),
            "Cannot save driver action cursor: NotFound"
        );
        assert_eq!(
            warning("restore", &restore),
            "Cannot restore driver action cursor: InvalidData"
        );
        Ok(())
    }

    #[test]
    fn impossible_saved_serial_cannot_suppress_another_throw() -> io::Result<()> {
        use openkart_rules::race_items::{DriverAction, DriverRequest, Item, ItemState};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("actions");
        let mut saved = cursor();
        saved.serials[1] = u64::MAX;
        saved.save(&path)?;
        let mut view = ItemState::new(2, 0, 42).presentation();
        for slot in 0..2 {
            view.driver_actions.push(DriverAction {
                serial: slot as u64 + 1,
                time: 0,
                slot,
                item: Item::WaterFly,
                request: DriverRequest::Throw,
            });
        }
        assert!(view.validate(2, 1, 0));
        let mut bank = ItemMedia {
            explicit_fly_actions: true,
            ..Default::default()
        };
        bank.accept_room_view(view, RaceId(42), true, Some(&path));
        assert!(bank.take_released(0).next().is_none());
        assert_eq!(bank.take_released(1).collect::<Vec<_>>(), [15]);
        assert_eq!(ActionCursor::load(&path)?.unwrap().serials[1], 2);
        Ok(())
    }
}
