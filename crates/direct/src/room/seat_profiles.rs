//! Host-only nickname selection. Profile paths never enter a room or recording.
use super::Rules;
use serde::Deserialize;
use serde_json::error::Category;
use std::{fs::File, io::BufReader};

// Ignore loadouts and all other fields, including future private additions.
#[derive(Deserialize)]
struct ProfileName {
    format: String,
    nickname: Option<String>,
}

fn profile_error(seat: usize, error: serde_json::Error) -> String {
    // Serde's diagnostic can quote private values from the profile.
    let reason = match error.classify() {
        Category::Io => return format!("Cannot read seat {seat} profile"),
        Category::Syntax => "invalid JSON syntax",
        Category::Eof => "incomplete JSON",
        Category::Data => "invalid format or nickname field",
    };
    format!(
        "Invalid profile for seat {seat}: {reason} at line {} column {}",
        error.line(),
        error.column()
    )
}

impl Rules {
    pub(super) fn load_seat_profiles(&mut self, args: &mut &[String]) -> Result<(), String> {
        while args.first().is_some_and(|s| s == "--seat-profile") {
            let [_, number, path, rest @ ..] = *args else {
                return Err("Expected --seat-profile SEAT FILE".into());
            };
            let seat = number
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=8).contains(n))
                .ok_or("Expected a seat number from 1 to 8")?;
            if self.profile_names.len() < seat {
                self.profile_names.resize(seat, None);
            }
            let target = &mut self.profile_names[seat - 1];
            if target.is_some() {
                return Err(format!("Duplicate profile for seat {seat}"));
            }
            let file =
                File::open(path).map_err(|e| format!("Cannot open seat {seat} profile: {e}"))?;
            let label: ProfileName = serde_json::from_reader(BufReader::new(file))
                .map_err(|e| profile_error(seat, e))?;
            if label.format != "openkart.profile/1" {
                return Err(format!("Expected openkart.profile/1 for seat {seat}"));
            }
            *target = Some(label.nickname.unwrap_or_default());
            *args = rest;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport;
    use std::fs;

    fn load(document: Option<&str>) -> Result<Rules, String> {
        let dir = std::env::temp_dir().join(transport::fingerprint(&transport::random().unwrap()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("private.json");
        if let Some(raw) = document {
            fs::write(&path, raw).unwrap();
        }
        let flags = ["--seat-profile", "2", path.to_str().unwrap()].map(String::from);
        let mut rules = Rules::default();
        let result = rules.load_seat_profiles(&mut flags.as_slice());
        fs::remove_dir_all(dir).unwrap();
        result.map(|()| rules)
    }

    #[test]
    fn seat_profiles_use_only_the_name_and_validate_it_at_admission() {
        let named = |name: Option<&str>| {
            let doc = serde_json::json!({
                "format":"openkart.profile/1", "nickname":name,
                "kart":"private", "equipment":{"futureField":true}, "futureField":42
            });
            load(Some(&doc.to_string())).unwrap()
        };
        let limit = "🏁".repeat(32);
        for (raw, expected) in [
            (None, "Player 2"),
            (Some(""), "Player 2"),
            (Some(" \t\u{3000}\n"), "Player 2"),
            (Some("\u{3000}雪  Racer\t"), "雪  Racer"),
            (Some(format!(" {limit} ").as_str()), limit.as_str()),
        ] {
            let rules = named(raw);
            assert_eq!(rules.nicknames(2).unwrap(), ["Player 1", expected]);
            assert_eq!(
                serde_json::to_value(rules).unwrap(),
                serde_json::to_value(Rules::default()).unwrap()
            );
        }
        for bad in ["A\nB", "A\tB", "A\0B", &format!("{limit}a")] {
            let error = named(Some(bad)).nicknames(2).unwrap_err();
            assert_eq!(error.selection, Some(1));
            assert!(error.message.contains("128 UTF-8 bytes"));
        }
    }

    #[test]
    fn seat_profiles_report_the_seat_and_json_location_without_private_data() {
        let missing = load(None).err().unwrap();
        assert!(missing.starts_with("Cannot open seat 2 profile"));
        assert!(!missing.contains("private.json"));
        let wrong = load(Some(r#"{"format":"openkart.profile/2"}"#))
            .err()
            .unwrap();
        assert_eq!(wrong, "Expected openkart.profile/1 for seat 2");
        let field = "invalid format or nickname field";
        for (raw, reason, line) in [
            (r#"{"nickname":"secret"}"#, field, 1),
            (
                r#"{"format":"openkart.profile/1","nickname":123456}"#,
                field,
                1,
            ),
            (
                r#"{"format":"openkart.profile/1","format":"openkart.profile/1"}"#,
                field,
                1,
            ),
            (
                r#"{"format":"openkart.profile/1","nickname":"A","nickname":"B"}"#,
                field,
                1,
            ),
            (
                r#"{"format":"openkart.profile/1","nickname":"#,
                "incomplete JSON",
                1,
            ),
            ("{\n  !", "invalid JSON syntax", 2),
        ] {
            let error = load(Some(raw)).err().unwrap();
            let prefix = format!("Invalid profile for seat 2: {reason} at line {line} column ");
            let column = error
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<usize>().ok());
            assert!(column.is_some_and(|n| n > 0), "{error}");
        }
    }
}
