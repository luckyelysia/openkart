use super::{account::CabinPage, ask, ask_path, call, race::Race, text, ui, Menu};
use openkart_direct::room::{code, new_invitation_path};
use std::{
    io::{BufRead, BufReader},
    net::SocketAddr,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) struct Room {
    address: String,
    track: String,
    rules: String,
    mode: Mode,
}

enum Mode {
    Quick(tempfile::TempPath),
    Host {
        count: String,
        rounds: String,
    },
    Join,
    Code {
        id: String,
        files: tempfile::TempDir,
        pin: String,
    },
}

// Ask the OS which local IPv4 address it would route through. UDP connect
// sends no packets. Never suggest a public address or bind all interfaces.
fn host_address() -> String {
    let route = || -> std::io::Result<SocketAddr> {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
        socket.connect("192.0.2.1:9")?;
        socket.local_addr()
    };
    if let Ok(SocketAddr::V4(addr)) = route() {
        if addr.ip().is_private() {
            return format!("{}:4555", addr.ip());
        }
    }
    "127.0.0.1:4555".into()
}

fn field(key: &str, default: &str) -> Result<Option<String>, String> {
    let value = match key {
        "rules" | "folder" | "invite" => ask_path(key)?,
        _ => Some(ask(key, default)?).filter(|s| !matches!(s.as_str(), "q" | "b")),
    };
    let Some(value) = value else {
        return Ok(None);
    };
    if value.starts_with('-') || (!matches!(key, "rules" | "folder") && value.is_empty()) {
        return Err(text("invalid").into());
    }
    Ok(Some(value))
}

impl Menu<'_> {
    pub(super) fn network(&mut self) -> Result<(), String> {
        let mut pos = ui::Position::default();
        loop {
            let player = self.player()?;
            let equipment = serde_json::json!(player.as_ref().map(|p| &p.equipment));
            let mut race = Race::from_player(player, None);
            let action = if ui::active() {
                if self.profile.is_some() {
                    Race::refresh_kart(self)?;
                }
                let [kart, character, gear] = race.cabin_fields(self, ["7", "8", "9"], &equipment);
                let rows = [
                    ui::Entry::action("1", "quick"),
                    ui::Entry::action("2", "quick_items"),
                    ui::Entry::action("3", "join"),
                    ui::Entry::action("4", "repeat"),
                    ui::Entry::action("5", "host"),
                    ui::Entry::action("6", "invite_join"),
                    kart,
                    character,
                    gear,
                ];
                match ui::choose(
                    ui::t("network"),
                    ui::t("trusted"),
                    &rows,
                    ui::Page::Network,
                    &mut pos,
                )
                .map_err(|e| e.to_string())?
                {
                    ui::Answer::Pick(i) => rows[i].id.clone(),
                    _ => return Ok(()),
                }
            } else {
                ask("network", "")?
            };
            if matches!(action.as_str(), "b" | "q") {
                return Ok(());
            }
            let page = match action.as_str() {
                "7" => Some(CabinPage::Kart),
                "8" => Some(CabinPage::Character),
                "9" => Some(CabinPage::Equipment),
                _ => None,
            };
            if let Some(page) = page {
                self.cabin_page(page, &mut race, false)?;
                continue;
            }
            if action == "3"
                || (action == "4"
                    && self
                        .room
                        .as_ref()
                        .is_some_and(|r| matches!(r.mode, Mode::Code { .. })))
            {
                self.join_code()?;
                continue;
            }
            let mut folder = String::new();
            let pending = if action == "4" {
                None
            } else {
                if !matches!(action.as_str(), "1" | "2" | "6" | "5") {
                    return Err(text("invalid").into());
                }
                let default = if action == "6" {
                    "127.0.0.1:4555".into()
                } else {
                    host_address()
                };
                let Some(address) = field("address", &default)? else {
                    return Ok(());
                };
                let Some(track) = self.select("tracks")? else {
                    return Ok(());
                };
                let rules = if matches!(action.as_str(), "1" | "2") {
                    String::new()
                } else if let Some(path) = field("rules", "")? {
                    path
                } else {
                    return Ok(());
                };
                let mode = match action.as_str() {
                    "1" | "2" => Mode::Quick(quick_rules(action == "2")?),
                    "6" => Mode::Join,
                    _ => {
                        let Some(count) = field("seats", "2")? else {
                            return Ok(());
                        };
                        let Some(rounds) = field("rounds", "1")? else {
                            return Ok(());
                        };
                        let Some(path) = field("folder", "")? else {
                            return Ok(());
                        };
                        folder = path;
                        Mode::Host { count, rounds }
                    }
                };
                Some(Room {
                    address,
                    track,
                    rules,
                    mode,
                })
            };
            let room = pending
                .as_ref()
                .or(self.room.as_ref())
                .ok_or(text("no_room"))?;
            if matches!(room.mode, Mode::Join) {
                let Some(invite) = field("invite", "")? else {
                    return Ok(());
                };
                let Some(pin) = field("pin", "")? else {
                    return Ok(());
                };
                room.join(self, &room.address, Path::new(&invite), &pin)?;
            } else {
                room.host(self, folder)?;
            }
            // Only a successful command may replace the previous destination.
            if let Some(room) = pending {
                self.room = Some(room);
            }
        }
    }

    fn join_code(&mut self) -> Result<(), String> {
        loop {
            let input = ask("room_code", "")?;
            if matches!(input.as_str(), "b" | "q") {
                return Ok(());
            }
            // Keep the rotated ticket for a retry in this menu. Never put
            // the room code on a command line or into the saved selection.
            let id = openkart_direct::transport::fingerprint(input.as_bytes());
            if let Some(previous) = &self.room {
                if let Mode::Code {
                    id: saved,
                    files,
                    pin,
                } = &previous.mode
                {
                    if saved == &id {
                        return previous.join(
                            self,
                            &previous.address,
                            &files.path().join("invite.json"),
                            pin,
                        );
                    }
                }
            }
            let mut builder = tempfile::Builder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(std::fs::Permissions::from_mode(0o700));
            }
            let files = builder.tempdir().map_err(|e| e.to_string())?;
            let destination = match code::receive(&input, files.path()) {
                Ok(room) => room,
                Err(e) => {
                    eprintln!("{e}");
                    continue;
                }
            };
            let invite = files.path().join("invite.json");
            let room = Room {
                address: destination.address,
                track: destination.track,
                rules: files
                    .path()
                    .join("rules.json")
                    .to_str()
                    .ok_or("Invalid temporary path")?
                    .to_owned(),
                mode: Mode::Code {
                    id,
                    files,
                    pin: destination.pin.clone(),
                },
            };
            room.join(self, &room.address, &invite, &destination.pin)?;
            self.room = Some(room);
            return Ok(());
        }
    }
}

// Both local processes read the same file. Keep it with the menu selection
// for repeat races. Guests receive the rules through their room code.
fn quick_rules(items: bool) -> Result<tempfile::TempPath, String> {
    let mut rules = serde_json::json!({"contact": true});
    if items {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();
        rules["items"] = serde_json::json!({"seed": seed});
    }
    let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut file, &rules).map_err(|e| e.to_string())?;
    Ok(file.into_temp_path())
}

impl Room {
    fn rules(&self, cmd: &mut Command) {
        if let Mode::Quick(path) = &self.mode {
            cmd.arg("--rules").arg(path.as_os_str());
        } else if !self.rules.is_empty() {
            cmd.arg("--rules").arg(&self.rules);
        }
    }

    fn join(&self, menu: &Menu, address: &str, invite: &Path, pin: &str) -> Result<(), String> {
        if pin.len() != 64 || !pin.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(text("bad_pin").into());
        }
        let mut cmd = menu.command(&["run"])?;
        self.rules(&mut cmd);
        cmd.args(["--track", &self.track, "--connect", address, "--invite"])
            .arg(invite)
            .args(["--pin", pin]);
        call::run(&mut cmd)
    }

    fn host(&self, menu: &Menu, mut folder: String) -> Result<(), String> {
        let server = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(format!("direct-server{}", std::env::consts::EXE_SUFFIX));
        if !server.is_file() {
            return Err(text("no_server").into());
        }
        if folder.is_empty() {
            folder = new_invitation_path().map_err(|e| e.to_string())?;
        }
        let mut cmd = Command::new(server);
        self.rules(&mut cmd);
        cmd.arg("--player-defaults");
        let count = match &self.mode {
            Mode::Host { count, rounds } => {
                cmd.arg("--room-codes");
                if rounds != "1" {
                    cmd.arg("--rounds").arg(rounds);
                }
                count.as_str()
            }
            Mode::Quick(_) => {
                cmd.arg("--guest-code");
                "2"
            }
            Mode::Join | Mode::Code { .. } => unreachable!(),
        };
        cmd.args([&self.address, count, &self.track])
            .arg(&menu.data)
            .arg(&folder);
        if matches!(self.mode, Mode::Quick(_)) {
            let dir = Path::new(&folder);
            quick_host(&mut cmd, |address, pin| {
                eprintln!("{}  {}  {}", text("tracks"), self.track, address);
                self.join(menu, address, &dir.join("1.json"), pin)
            })
        } else {
            eprintln!("{}", text("server"));
            call::run(&mut cmd)
        }
    }
}

// Only trust the PIN from the server we just spawned. It publishes the
// bound address and PIN after writing every invitation, including seat 1.
fn quick_host(
    cmd: &mut Command,
    join: impl FnOnce(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    call::announce(cmd)?;
    let mut server = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let started = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let result = (|| {
            let line = lines
                .next()
                .transpose()
                .map_err(|e| e.to_string())?
                .ok_or(text("host_failed"))?;
            println!("{line}");
            let (address, pin) = line
                .strip_prefix("listen=")
                .and_then(|s| s.split_once(" pin="))
                .ok_or(text("host_failed"))?;
            let mut address: SocketAddr = address.parse().map_err(|_| text("host_failed"))?;
            if address.ip().is_unspecified() {
                address.set_ip(if address.is_ipv4() {
                    std::net::Ipv4Addr::LOCALHOST.into()
                } else {
                    std::net::Ipv6Addr::LOCALHOST.into()
                });
            }
            scope.spawn(|| {
                for line in lines.map_while(Result::ok) {
                    if line.starts_with("start first=") {
                        started.store(true, Ordering::Release);
                    }
                    println!("{line}");
                }
            });
            join(&address.to_string(), pin)
        })();
        // Closing the window in the lobby cancels hosting. Once racing,
        // allow the other driver to finish and the server to save the replay.
        if !started.load(Ordering::Acquire) {
            let _ = server.kill();
        }
        let status = server.wait().map_err(|e| e.to_string())?;
        result?;
        if !status.success() {
            return Err(text("host_failed").into());
        }
        Ok(())
    })
}

#[test]
fn quick_room_shares_contact_rules_with_host_and_driver() -> Result<(), String> {
    for items in [false, true] {
        let room = Room {
            address: String::new(),
            track: String::new(),
            rules: String::new(),
            mode: Mode::Quick(quick_rules(items)?),
        };
        let mut server = Command::new("direct-server");
        let mut driver = Command::new("openkart");
        room.rules(&mut server);
        room.rules(&mut driver);
        assert!(server.get_args().eq(driver.get_args()));
        let mut args = server.get_args();
        assert_eq!(args.next().unwrap(), "--rules");
        let path = Path::new(args.next().unwrap());
        let rules = openkart_direct::room::Rules::load(Some(path)).map_err(|e| e.to_string())?;
        let spec = serde_json::to_value(rules).unwrap();
        assert_eq!(spec["contact"], true);
        assert_eq!(spec["items"]["seed"].is_u64(), items);
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn quick_host_uses_bound_port_and_server_pin_and_reaps_failed_lobby() {
        let pin = "a".repeat(64);
        let mut server = Command::new("sh");
        server.args([
            "-c",
            "echo \"listen=0.0.0.0:4567 pin=$1\"; exec sleep 10",
            "server",
            &pin,
        ]);
        let start = std::time::Instant::now();
        let result = quick_host(&mut server, |address, actual| {
            assert_eq!(address, "127.0.0.1:4567");
            assert_eq!(actual, pin);
            Err("client failed".into())
        });
        assert_eq!(result.unwrap_err(), "client failed");
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn failed_server_never_starts_a_driver() {
        let mut server = Command::new("sh");
        server.args(["-c", "exit 1"]);
        assert!(quick_host(&mut server, |_, _| panic!("unexpected join")).is_err());
    }
}
