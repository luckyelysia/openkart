use super::{ask, call, text, ui, Menu};
use std::process::Command;

#[derive(Default, Clone, PartialEq)]
pub(super) struct Race {
    track: Option<String>,
    kart: Option<String>,
    character: Option<String>,
    speed: Option<String>,
    laps: Option<u32>,
}

impl From<crate::progress::Selection> for Race {
    fn from(row: crate::progress::Selection) -> Self {
        Self {
            track: Some(row.track),
            kart: row.kart,
            character: row.character,
            speed: Some(row.speed),
            laps: Some(row.laps),
        }
    }
}

impl Race {
    fn rows(&self, menu: &Menu) -> Vec<ui::Entry> {
        let catalogs = menu.catalogs.borrow();
        let mut rows = Vec::new();
        let laps = self.laps.map(|n| n.to_string());
        for (key, label, value) in [
            ("1", "tracks", &self.track),
            ("2", "karts", &self.kart),
            ("3", "characters", &self.character),
            ("4", "speed", &self.speed),
            ("5", "laps", &laps),
        ] {
            let mut row = ui::Entry::action(key, label);
            let display = value
                .as_deref()
                .map(|id| {
                    if label == "speed" {
                        ui::translation(id).unwrap_or(id)
                    } else {
                        catalogs.get(label).and_then(|c| c.label(id)).unwrap_or(id)
                    }
                })
                .unwrap_or(text("default"));
            use unicode_width::UnicodeWidthStr;
            row.name
                .push_str(&" ".repeat(14usize.saturating_sub(row.name.width())));
            row.name.push_str(display);
            rows.push(row);
        }
        rows.extend([
            ui::Entry::action("c", "check"),
            ui::Entry::action("0", "reset"),
            ui::Entry::action("", "start"),
        ]);
        rows
    }

    fn command(&self, menu: &Menu) -> Result<Command, String> {
        let mut cmd = menu.command(&["run"])?;
        for (name, value) in [
            ("--track", &self.track),
            ("--kart", &self.kart),
            ("--character", &self.character),
            ("--speed", &self.speed),
        ] {
            if let Some(id) = value {
                cmd.arg(name).arg(id);
            }
        }
        if let Some(n) = self.laps {
            cmd.arg("--laps").arg(n.to_string());
        }
        Ok(cmd)
    }

    fn preview(&self, menu: &Menu) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        struct Preflight {
            race: crate::Share,
        }
        let result: Preflight = call::json(self.command(menu)?.arg("--dry-run"))?;
        let preview = Self::from(crate::progress::Selection::from(&result.race));
        if !ui::active() {
            preview.show("actual");
        }
        Ok(preview)
    }

    fn show(&self, heading: &str) {
        eprintln!("{}", text(heading));
        for (key, value) in [
            ("tracks", &self.track),
            ("karts", &self.kart),
            ("characters", &self.character),
            ("speed", &self.speed),
        ] {
            eprintln!(
                "{}  {}",
                text(key),
                value.as_deref().unwrap_or(text("default"))
            );
        }
        eprintln!(
            "{}  {}",
            text("laps"),
            self.laps
                .map(|n| n.to_string())
                .as_deref()
                .unwrap_or(text("default"))
        );
    }
}

impl Menu<'_> {
    pub(super) fn race(&mut self, resume: bool) -> Result<(), String> {
        let mut choice = self.last.clone();
        if resume {
            let row: crate::progress::Selection =
                call::json(&mut self.command(&["progress", "--last-race", "--json"])?)?;
            choice = row.into();
        }
        // The menu owns a draft. Only the run command can remember a race.
        let mut draft = choice;
        use ui::{Answer, Page};
        let mut pos = ui::Position::default();
        let mut undo = Vec::new();
        let mut status = String::new();
        let mut checked: Option<Race> = None;
        loop {
            let action = if ui::active() {
                let rows = checked.as_ref().unwrap_or(&draft).rows(self);
                match ui::choose(text("race"), &status, &rows, Page::Race, &mut pos)
                    .map_err(|e| e.to_string())?
                {
                    Answer::Pick(i) => rows[i].id.clone(),
                    Answer::Undo => {
                        checked = None;
                        status = if let Some(last) = undo.pop() {
                            draft = last;
                            text("undo")
                        } else {
                            text("no_undo")
                        }
                        .into();
                        continue;
                    }
                    _ => return Ok(()),
                }
            } else {
                if checked.take().is_none() {
                    draft.show("selection");
                }
                let key = ask("race", "")?;
                if matches!(key.as_str(), "q" | "b") {
                    return Ok(());
                }
                key
            };
            let previous = draft.clone();
            let mut apply = || -> Result<String, String> {
                match action.as_str() {
                    "1" | "2" | "3" => {
                        let (kind, target) = match action.as_str() {
                            "1" => ("tracks", &mut draft.track),
                            "2" => ("karts", &mut draft.kart),
                            _ => ("characters", &mut draft.character),
                        };
                        if let Some(id) = self.select(kind)? {
                            *target = Some(id);
                        }
                    }
                    "4" if ui::active() => {
                        if let Some(speed) = ui::speed(draft.speed.as_deref())? {
                            draft.speed = Some(speed);
                        }
                    }
                    "4" => {
                        let value = ask("speed", "auto")?;
                        if !matches!(value.as_str(), "b" | "q") {
                            draft.speed = Some(value);
                        }
                    }
                    "5" => {
                        let value = ask("laps", "")?;
                        match value.as_str() {
                            "q" | "b" => {}
                            "" => draft.laps = None,
                            _ => {
                                draft.laps = Some(
                                    value
                                        .parse()
                                        .ok()
                                        .filter(|n| *n > 0)
                                        .ok_or(text("invalid"))?,
                                )
                            }
                        }
                    }
                    "0" => draft = Race::default(),
                    "c" => {
                        checked = Some(draft.preview(self)?);
                        return Ok(text("actual").into());
                    }
                    "" => {
                        let actual = draft.preview(self)?;
                        let result: serde_json::Value =
                            call::json(draft.command(self)?.arg("--remember"))?;
                        self.last = actual.clone();
                        checked = Some(actual);
                        return Ok(format!(
                            "{}  {} · {} ms",
                            text("result"),
                            result["outcome"].as_str().unwrap_or("-"),
                            result["elapsed_ms"]
                        ));
                    }
                    _ => return Err(text("invalid").into()),
                }
                Ok(String::new())
            };
            status = match apply() {
                Ok(message) => {
                    if !ui::active() && action.is_empty() {
                        eprintln!("{message}");
                        checked = None;
                    }
                    message
                }
                Err(e) => {
                    if !ui::active() {
                        eprintln!("openkart: {e}");
                    }
                    e
                }
            };
            if previous != draft {
                if ui::active() {
                    undo.push(previous);
                }
                checked = None;
            }
        }
    }
}
