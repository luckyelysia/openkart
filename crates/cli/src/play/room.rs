use super::{ask, ask_path, call, text, Menu};
use std::process::Command;

pub(super) struct Room {
    address: String,
    track: String,
    rules: String,
}
fn field(key: &str, default: &str) -> Result<Option<String>, String> {
    let value = match key {
        "rules" | "folder" | "invite" => ask_path(key)?,
        _ => Some(ask(key, default)?).filter(|s| !matches!(s.as_str(), "q" | "b")),
    };
    let Some(value) = value else {
        return Ok(None);
    };
    if value.starts_with('-') || (key != "rules" && value.is_empty()) {
        return Err(text("invalid").into());
    }
    Ok(Some(value))
}

impl Menu<'_> {
    pub(super) fn network(&mut self) -> Result<(), String> {
        loop {
            let action = ask("network", "")?;
            if matches!(action.as_str(), "b" | "q") {
                return Ok(());
            }
            let host = action == "1";
            let pending = if action != "3" {
                if !matches!(action.as_str(), "1" | "2") {
                    return Err(text("invalid").into());
                }
                let Some(address) = field("address", "127.0.0.1:4555")? else {
                    return Ok(());
                };
                let Some(track) = self.select("tracks")? else {
                    return Ok(());
                };
                let Some(rules) = field("rules", "")? else {
                    return Ok(());
                };
                Some(Room {
                    address,
                    track,
                    rules,
                })
            } else {
                None
            };
            let room = pending
                .as_ref()
                .or(self.room.as_ref())
                .ok_or(text("no_room"))?;
            let mut cmd = if host {
                let server = std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .with_file_name(format!("direct-server{}", std::env::consts::EXE_SUFFIX));
                if !server.is_file() {
                    return Err(text("no_server").into());
                }
                Command::new(server)
            } else {
                self.command(&["run"])?
            };
            if !room.rules.is_empty() {
                cmd.arg("--rules").arg(&room.rules);
            }
            if host {
                let Some(count) = field("seats", "2")? else {
                    return Ok(());
                };
                let Some(rounds) = field("rounds", "1")? else {
                    return Ok(());
                };
                let Some(folder) = field("folder", "")? else {
                    return Ok(());
                };
                if rounds != "1" {
                    cmd.arg("--rounds").arg(rounds);
                }
                cmd.args([&room.address, &count, &room.track])
                    .arg(&self.data)
                    .arg(folder);
                eprintln!("{}", text("server"));
            } else {
                let Some(invite) = field("invite", "")? else {
                    return Ok(());
                };
                let Some(pin) = field("pin", "")? else {
                    return Ok(());
                };
                if pin.len() != 64 || !pin.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(text("bad_pin").into());
                }
                cmd.arg("--track")
                    .arg(&room.track)
                    .arg("--connect")
                    .arg(&room.address)
                    .arg("--invite")
                    .arg(invite)
                    .arg("--pin")
                    .arg(pin);
            }
            call::run(&mut cmd)?;
            // Only a successful command may replace the previous destination.
            if let Some(room) = pending {
                self.room = Some(room);
            }
        }
    }
}
