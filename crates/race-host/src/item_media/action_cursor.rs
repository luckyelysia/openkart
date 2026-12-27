//! Local delivery state only. The room still sends its full recent history.
use super::{ItemMedia, ItemView};
use crate::host::inputs::RaceId;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

#[derive(serde::Serialize, serde::Deserialize)]
struct ActionCursor {
    race: u64,
    serials: [u64; 8],
}

impl ActionCursor {
    fn load(path: &Path) -> io::Result<Option<Self>> {
        match File::open(path) {
            Ok(file) => Ok(Some(serde_json::from_reader(io::BufReader::new(
                file.take(512),
            ))?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        file.write_all(&serde_json::to_vec(self)?)?;
        file.persist(path)?;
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
                    self.last_action[..8].copy_from_slice(&saved.serials);
                }
                Ok(_) => {}
                Err(e) => eprintln!("Cannot restore driver action cursor: {e}"),
            }
        }
        let before = self.last_action;
        self.accept_view(view, now);
        // Commit only after the display consumes an action. A network worker
        // may receive many snapshots that never reach the display.
        if before != self.last_action {
            let cursor = ActionCursor {
                race: race.0,
                serials: std::array::from_fn(|i| self.last_action[i]),
            };
            if let Err(e) = cursor.save(path) {
                eprintln!("Cannot save driver action cursor: {e}");
            }
        }
    }
}
