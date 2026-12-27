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

// The original action file rejects unknown fields. Keep it readable by
// clients that only persist throws, even after a sound-only update.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "format", deny_unknown_fields)]
enum SoundCursor {
    #[serde(rename = "openkart.item-sounds/1")]
    V1 { race: u64, serial: u64 },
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

impl Cursor for ActionCursor {
    const NAME: &'static str = "driver action";
}

impl Cursor for SoundCursor {
    const NAME: &'static str = "item sound";
}

trait Cursor: serde::Serialize + serde::de::DeserializeOwned {
    const NAME: &'static str;

    // Tempfile and OS errors can contain local paths.
    fn warning(operation: &str, error: &io::Error) -> String {
        format!(
            "Cannot {operation} {} cursor: {:?}",
            Self::NAME,
            error.kind()
        )
    }

    fn restore(path: &Path) -> Option<Self> {
        Self::load(path).unwrap_or_else(|e| {
            eprintln!("{}", Self::warning("restore", &e));
            None
        })
    }

    fn commit(&self, path: &Path) {
        if let Err(e) = self.save(path) {
            eprintln!("{}", Self::warning("save", &e));
        }
    }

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
        let Some(path) = file else {
            return self.accept_view(view, now);
        };
        // The full local name includes the invitation, verified server and
        // viewing seat. Never substitute an extension on the invitation.
        let sounds = || path.with_added_extension("sounds");
        // Only a validated subscription can restore progress. An in-place
        // display rebuild already inherits the live cursor from resume_from.
        if first && self.explicit_fly_actions {
            if let Some(saved) = ActionCursor::restore(path).filter(|s| s.race == race.0) {
                for (last, serial) in self.last_action.iter_mut().zip(saved.serials) {
                    if serial <= view.driver_action_limit() {
                        *last = serial;
                    }
                }
            }
        }
        if first {
            // Phase serials are global across the field. Only restore an
            // overlap witnessed by this baseline, never a future serial.
            if let Some(SoundCursor::V1 { race: id, serial }) = SoundCursor::restore(&sounds()) {
                if id == race.0 && view.cues.iter().any(|cue| cue.serial == serial) {
                    self.last_sound = Some(serial);
                }
            }
        }
        let before = self.last_action;
        let previous_sound = self.last_sound;
        self.accept_view(view, now);
        // Commit only after the display consumes a view. A network worker
        // may receive many snapshots that never reach the display.
        if before != self.last_action {
            let cursor = ActionCursor {
                format: CursorFormat::V1,
                race: race.0,
                serials: std::array::from_fn(|i| self.last_action[i]),
            };
            cursor.commit(path);
        }
        if previous_sound != self.last_sound {
            // A cloud overlay can disappear on retirement, and later
            // serials can describe older transitions. Anchor the overlap
            // to a fresh cue that survives the whole playback window.
            if let Some(cue) = self.view.cues.iter().rev().find(|cue| {
                cue.phase != "cloudScreen" && now.saturating_sub(cue.time) <= super::SOUND_WINDOW_MS
            }) {
                SoundCursor::V1 {
                    race: race.0,
                    serial: cue.serial,
                }
                .commit(&sounds());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openkart_rules::race_items::{DriverAction, DriverRequest, Item, ItemState};

    fn cursor() -> ActionCursor {
        ActionCursor {
            format: CursorFormat::V1,
            race: 42,
            serials: [1; 8],
        }
    }

    fn pickup(serial: u64, time: u32) -> openkart_rules::race_items::PhaseEvent {
        openkart_rules::race_items::PhaseEvent {
            serial,
            time,
            phase: "eaten".into(),
            owner: 0,
            target: 0,
            item: None,
            cast: None,
            anchor: None,
            cloud_ms: None,
        }
    }

    #[test]
    fn sound_only_room_resumes_at_the_window_edge_and_retry_rearms_it() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("seat.actions");
        let mut view = openkart_rules::race_items::ItemState::new(2, 0, 42).presentation();
        view.now = 16;
        view.cues = vec![pickup(1, 6)];
        // The newest serial is a visual overlay, removed on retirement.
        view.cues.push(openkart_rules::race_items::PhaseEvent {
            item: Some(openkart_rules::race_items::Item::Cloud2),
            phase: "cloudScreen".into(),
            ..pickup(2, 16)
        });
        assert!(view.validate(2, 2, 0));
        let mut first = ItemMedia::default();
        first.accept_room_view(view.clone(), RaceId(42), true, Some(&path));
        assert_eq!(first.cues, ["eaten"]);
        assert!(!path.exists());

        view.now = 256;
        view.cues.pop();
        assert!(view.validate(2, 17, 0));
        let mut resumed = ItemMedia::default();
        resumed.accept_room_view(view.clone(), RaceId(42), true, Some(&path));
        assert!(resumed.cues.is_empty());
        view.cues.push(pickup(3, 256));
        resumed.accept_room_view(view.clone(), RaceId(42), false, Some(&path));
        assert_eq!(resumed.cues, ["eaten"]);

        let mut other = ItemMedia::default();
        let other_path = dir.path().join("other.actions");
        other.accept_room_view(view.clone(), RaceId(42), true, Some(&other_path));
        assert_eq!(other.cues, ["eaten", "eaten"]);
        resumed.positions.push([0.; 3]);
        resumed.reset();
        resumed.accept_view(view, 257);
        assert_eq!(resumed.cues, ["eaten"]);
        Ok(())
    }

    #[test]
    fn future_sound_cursor_cannot_silence_a_baseline_or_clobber_actions() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("seat.actions");
        let sounds = path.with_added_extension("sounds");
        cursor().save(&path)?;
        let original = fs::read(&path)?;
        let mut view = openkart_rules::race_items::ItemState::new(2, 0, 42).presentation();
        view.cues.push(pickup(1, 0));
        for serial in [2, u64::MAX] {
            SoundCursor::V1 { race: 42, serial }.save(&sounds)?;
            let mut media = ItemMedia::default();
            media.accept_room_view(view.clone(), RaceId(42), true, Some(&path));
            assert_eq!(media.cues, ["eaten"]);
            assert!(matches!(
                SoundCursor::load(&sounds)?,
                Some(SoundCursor::V1 { serial: 1, .. })
            ));
        }
        assert_eq!(fs::read(&path)?, original);
        Ok(())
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
            br#"{"format":"openkart.item-sounds/1","race":42,"serial":1,"token":"rotated"}"#.to_vec(),
            br#"{"race":42,"serials":[1,1,1,1,1,1,1,1]}"#.to_vec(),
            br#"{"format":"openkart.driver-actions/1","race":42,"serials":[1,1,1,1,1,1,1,1],"token":"rotated"}"#.to_vec(),
        ] {
            fs::write(&path, &contents)?;
            assert!(ActionCursor::load(&path).is_err());
            assert!(cursor().save(&path).is_err());
            assert!(SoundCursor::load(&path).is_err());
            assert!(SoundCursor::V1 { race: 42, serial: 1 }.save(&path).is_err());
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
            assert!(SoundCursor::load(path).is_err());
            assert!(SoundCursor::V1 {
                race: 42,
                serial: 1
            }
            .save(path)
            .is_err());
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
            ActionCursor::warning("save", &save),
            "Cannot save driver action cursor: NotFound"
        );
        assert_eq!(
            ActionCursor::warning("restore", &restore),
            "Cannot restore driver action cursor: InvalidData"
        );
        assert_eq!(
            SoundCursor::warning("save", &save),
            "Cannot save item sound cursor: NotFound"
        );
        Ok(())
    }

    #[test]
    fn impossible_saved_serial_cannot_suppress_another_throw() -> io::Result<()> {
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

    #[test]
    fn cold_cursor_recovery_is_per_seat_and_only_consumes_live_actions() -> io::Result<()> {
        for count in [2, 8] {
            for spectator in [false, true] {
                let last = count - 1;
                let display = || ItemMedia {
                    explicit_fly_actions: true,
                    spectator,
                    focus: last,
                    ..Default::default()
                };
                let mut view = ItemState::new(count, 0, 42).presentation();
                view.now = 256;
                let throw = |serial, slot, time| DriverAction {
                    serial,
                    slot,
                    time,
                    item: Item::WaterFly,
                    request: DriverRequest::Throw,
                };
                view.driver_actions = vec![throw(1, last, 6), throw(2, 0, 256)];
                assert!(view.validate(count, 17, 0));
                let mut stale = view.clone();
                stale.driver_actions[0].time -= 1;
                assert!(!stale.validate(count, 17, 0));
                // Even outside the network validator a 251 ms action must stay silent.
                let mut bank = display();
                bank.accept_view(stale, view.now);
                assert!(bank.take_released(last).next().is_none());
                assert_eq!(bank.take_released(0).collect::<Vec<_>>(), [15]);

                let dir = tempfile::tempdir()?;
                let path = dir.path().join("actions");
                let accept = |bank: &mut ItemMedia, v: &ItemView, first| {
                    bank.accept_room_view(v.clone(), RaceId(42), first, Some(&path));
                };
                // A missing file cannot prove earlier consumption. Once saved,
                // repeated samples and a cold restart must agree on both seats.
                let mut bank = display();
                accept(&mut bank, &view, true);
                accept(&mut bank, &view, false);
                assert_eq!(bank.take_released(last).collect::<Vec<_>>(), [15]);
                assert_eq!(bank.take_released(0).collect::<Vec<_>>(), [15]);
                let mut saved = ActionCursor::load(&path)?.unwrap();
                assert_eq!((saved.serials[last], saved.serials[0]), (1, 2));
                let mut restart = display();
                accept(&mut restart, &view, true);
                assert!(restart.released.iter().all(Vec::is_empty));
                fs::remove_file(&path)?;
                accept(&mut restart, &view, false);
                assert!(restart.released.iter().all(Vec::is_empty));
                let mut missing = display();
                accept(&mut missing, &view, true);
                accept(&mut missing, &view, false);
                assert_eq!(missing.take_released(last).collect::<Vec<_>>(), [15]);
                assert_eq!(missing.take_released(0).collect::<Vec<_>>(), [15]);
                assert_eq!(ActionCursor::load(&path)?.unwrap().serials, saved.serials);

                // Only the invalid slot loses progress. The other slot keeps
                // its old watermark and can still deliver the next throw.
                saved.serials[0] = view.driver_action_limit() + 1;
                saved.save(&path)?;
                let mut recovered = display();
                accept(&mut recovered, &view, true);
                assert_eq!(recovered.take_released(0).collect::<Vec<_>>(), [15]);
                assert!(recovered.take_released(last).next().is_none());
                assert_eq!(ActionCursor::load(&path)?.unwrap().serials[0], 2);
                view.driver_actions.push(throw(3, last, 256));
                assert!(view.validate(count, 17, 0));
                accept(&mut recovered, &view, false);
                accept(&mut recovered, &view, false);
                assert_eq!(recovered.take_released(last).collect::<Vec<_>>(), [15]);
                assert!(recovered.released.iter().all(Vec::is_empty));
                assert_eq!(ActionCursor::load(&path)?.unwrap().serials[last], 3);
            }
        }
        Ok(())
    }

    #[test]
    fn rank_refresh_after_retirement_keeps_actions_in_starting_order() -> io::Result<()> {
        use crate::{desktop::room::Spectator, RolloutFrame};
        use winit::keyboard::KeyCode;
        for count in [2, 8] {
            let last = count - 1;
            let mut frames = vec![
                RolloutFrame {
                    phase: 2,
                    time_ms: 1000.,
                    ..Default::default()
                };
                count
            ];
            frames[last].continuous_distance = 20.;
            frames[0].continuous_distance = 10.;
            let mut camera = Spectator::default();
            let mut retired = [false; 8];
            camera.sample(&frames, None, retired);
            assert!(camera.key(KeyCode::Digit1));
            assert_eq!(camera.seat(), Some(last));
            let generation = camera.view(false).reset_generation;
            retired[last] = true;
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("actions");
            let mut media = ItemMedia {
                spectator: true,
                explicit_fly_actions: true,
                ..Default::default()
            };
            let mut view = ItemState::new(count, 0, 42).presentation();
            view.now = 1488;
            view.driver_actions.push(DriverAction {
                serial: 1,
                time: 1488,
                slot: last,
                item: Item::WaterFly,
                request: DriverRequest::Throw,
            });
            for (elapsed, focus) in [(499, last), (500, last), (501, 0)] {
                for frame in &mut frames {
                    frame.time_ms = f64::from(1000 + elapsed);
                }
                camera.sample(&frames, None, retired);
                assert_eq!(camera.seat(), Some(focus));
                assert_eq!(camera.view(false).seat, focus);
                assert_eq!(camera.view(false).reset_generation, generation);
                media.focus = focus;
                if elapsed == 501 {
                    view.now += 16;
                    view.driver_actions.push(DriverAction {
                        serial: 2,
                        time: view.now,
                        slot: 0,
                        item: Item::TimeBomb,
                        request: DriverRequest::Throw,
                    });
                }
                assert!(view.validate(count, view.now / 16 + 1, 0));
                media.accept_room_view(view.clone(), RaceId(42), elapsed == 499, Some(&path));
                assert_eq!(
                    media.take_released(last).count(),
                    usize::from(elapsed == 499)
                );
                assert_eq!(media.take_released(0).count(), usize::from(elapsed == 501));
            }
        }
        Ok(())
    }
}
