use super::{ask, call, text, Menu};
use std::process::Command;

#[derive(Default, Clone)]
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
        preview.show("actual");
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
        let mut show_selection = true;
        loop {
            if show_selection {
                choice.show("selection");
            }
            show_selection = true;
            let action = ask("race", "")?;
            let result = match action.as_str() {
                "1" | "2" | "3" => {
                    let (kind, target) = match action.as_str() {
                        "1" => ("tracks", &mut choice.track),
                        "2" => ("karts", &mut choice.kart),
                        _ => ("characters", &mut choice.character),
                    };
                    if let Some(id) = self.select(kind)? {
                        *target = Some(id);
                    }
                    continue;
                }
                "4" => {
                    let value = ask("speed", "auto")?;
                    if !matches!(value.as_str(), "q" | "b") {
                        choice.speed = Some(value);
                    }
                    continue;
                }
                "5" => {
                    let value = ask("laps", "")?;
                    match value.as_str() {
                        "b" | "q" => continue,
                        "" => choice.laps = None,
                        _ => match value.parse::<u32>() {
                            Ok(n) if n > 0 => choice.laps = Some(n),
                            _ => eprintln!("{}", text("invalid")),
                        },
                    }
                    continue;
                }
                "0" => {
                    choice = Race::default();
                    continue;
                }
                "b" | "q" => return Ok(()),
                "c" => choice.preview(self).map(|_| show_selection = false),
                "" => match choice.preview(self) {
                    Ok(actual) => {
                        let result: serde_json::Value =
                            call::json(choice.command(self)?.arg("--remember"))?;
                        eprintln!(
                            "{}  {} · {} ms",
                            text("result"),
                            result["outcome"].as_str().unwrap_or("-"),
                            result["elapsed_ms"]
                        );
                        self.last = actual;
                        return Ok(());
                    }
                    Err(e) => Err(e),
                },
                _ => Err(text("invalid").into()),
            };
            if let Err(e) = result {
                eprintln!("openkart: {e}");
            }
        }
    }
}
