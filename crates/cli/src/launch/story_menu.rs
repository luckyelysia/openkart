use crate::play::picker::{Choice, Cursor, Row};
use crate::progress::Story;
use serde_json::Value;
use std::io::{self, BufRead, Write};

#[derive(Default)]
pub(crate) struct Browser {
    chapters: Option<Vec<Value>>,
    chapter_cursor: Cursor,
    active: Option<(String, Vec<Value>, Cursor)>,
}

impl Browser {
    pub(crate) fn choose(
        &mut self,
        saved: &Story,
        list: impl FnMut(Option<&str>) -> Result<Vec<Value>, String>,
    ) -> Result<Option<String>, String> {
        self.choose_with(
            saved,
            list,
            &mut io::stdin().lock(),
            &mut io::stderr().lock(),
        )
    }

    fn choose_with(
        &mut self,
        saved: &Story,
        mut list: impl FnMut(Option<&str>) -> Result<Vec<Value>, String>,
        input: &mut impl BufRead,
        output: &mut impl Write,
    ) -> Result<Option<String>, String> {
        if self.chapters.is_none() {
            self.chapters = Some(list(None)?);
        }
        loop {
            if let Some((chapter, steps, cursor)) = &mut self.active {
                let chosen = select(cursor, steps, Some(chapter), saved, input, output)
                    .map_err(|e| e.to_string())?;
                if chosen.as_deref() != Some("b") {
                    return Ok(chosen);
                }
                self.active = None;
            }
            let Some(chapter) = select(
                &mut self.chapter_cursor,
                self.chapters.as_deref().unwrap(),
                None,
                saved,
                input,
                output,
            )
            .map_err(|e| e.to_string())?
            else {
                return Ok(None);
            };
            if chapter.contains(':') {
                return Ok(Some(chapter));
            }
            let steps = list(Some(&chapter))?;
            self.active = Some((chapter, steps, Cursor::default()));
        }
    }
}

fn blocked(row: &Value) -> Option<&str> {
    match row["status"].as_str() {
        Some("defined") => None,
        Some("requires_multiplayer") => Some(crate::player_text("multiplayer")),
        _ => Some(
            row["error"]
                .as_str()
                .unwrap_or(crate::player_text("missing")),
        ),
    }
}

fn select(
    cursor: &mut Cursor,
    rows: &[Value],
    chapter: Option<&str>,
    saved: &Story,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> io::Result<Option<String>> {
    let choices: Vec<_> = rows
        .iter()
        .map(|row| {
            let id = row["id"].as_str().unwrap_or_default();
            let mut label = row["title"].as_str().unwrap_or_default().to_string();
            let blocked = chapter.and_then(|_| blocked(row)).map(str::to_string);
            if let Some(ch) = chapter {
                let key = format!("{ch}:{id}");
                if saved.passed.iter().any(|p| {
                    p == &key
                        || p.strip_prefix(&key)
                            .is_some_and(|rest| rest.starts_with(':'))
                }) {
                    label.push_str(&format!("  [{}]", crate::player_text("passed")));
                }
            }
            Row {
                id: id.into(),
                label,
                blocked,
            }
        })
        .collect();
    let resume = if chapter.is_none() {
        saved.last.as_deref()
    } else {
        None
    };
    let prompt = crate::player_text(if chapter.is_some() {
        "steps"
    } else {
        "chapters"
    });
    let i = match cursor.pick(&choices, prompt, chapter.is_some(), resume, input, out)? {
        Choice::Pick(i) => i,
        Choice::Resume => return Ok(saved.last.clone()),
        Choice::Quit => return Ok(None),
        Choice::Back => return Ok(chapter.map(|_| "b".into())),
    };
    let id = &choices[i].id;
    let Some(ch) = chapter else {
        return Ok(Some(id.clone()));
    };
    let row = &rows[i];
    // A pack may provide a resolved nonzero level but no level zero.
    let levels = row["levels"]
        .as_array()
        .ok_or_else(|| io::Error::other("Missing story levels"))?;
    let level = levels
        .iter()
        .find(|r| r["level"] == "0")
        .or_else(|| levels.first())
        .ok_or_else(|| io::Error::other("No playable levels"))?;
    if level["level"] == "0" {
        return Ok(Some(format!("{ch}:{id}")));
    }
    Ok(Some(
        level["launchSelector"]
            .as_str()
            .ok_or_else(|| io::Error::other("Missing launch selector"))?
            .to_owned(),
    ))
}

#[test]
fn blocked_and_unknown_steps_allow_retry_and_back() {
    use serde_json::json;
    let rows = [
        json!({"id":"4","status":"requires_multiplayer"}),
        json!({"id":"1","status":"defined","levels":[{"level":"2","launchSelector":"chapter:1:2"}]}),
    ];
    let mut out = Vec::new();
    let saved = Story::default();
    assert_eq!(
        select(
            &mut Cursor::default(),
            &rows,
            Some("chapter"),
            &saved,
            &mut &b"4\n99\n1\n"[..],
            &mut out
        )
        .unwrap()
        .as_deref(),
        Some("chapter:1:2")
    );
    let log = String::from_utf8(out).unwrap();
    assert!(log.find("multiplayer history").unwrap() < log.find("Select step").unwrap());
    for (input, expected) in [("b\n", Some("b")), ("q\n", None), ("", None)] {
        assert_eq!(
            select(
                &mut Cursor::default(),
                &rows,
                Some("chapter"),
                &saved,
                &mut input.as_bytes(),
                &mut Vec::new()
            )
            .unwrap()
            .as_deref(),
            expected
        );
    }
}

#[test]
fn returning_from_a_mission_refreshes_progress_and_preserves_both_pages() {
    use serde_json::json;
    let mut browser = Browser::default();
    let mut saved = Story::default();
    let list = |chapter: Option<&str>| {
        Ok(match chapter {
            None => (1..=15).map(|i| json!({"id": format!("ch{i}")})).collect(),
            Some("ch12") => (1..=23)
                .map(|i| {
                    json!({
                        "id": i.to_string(), "title": if i%2==0 {"other"} else {"race"},
                        "status":"defined","levels":[{"level":"0"}]
                    })
                })
                .collect(),
            _ => panic!("unexpected chapter"),
        })
    };
    let id = browser
        .choose_with(
            &saved,
            list,
            &mut &b"n\n12\nrace\nn\n21\n"[..],
            &mut Vec::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(id, "ch12:21");
    saved.passed.insert(id);
    let mut log = Vec::new();
    let next = browser
        .choose_with(
            &saved,
            |_| panic!("reloaded catalog"),
            &mut &b"23\n"[..],
            &mut log,
        )
        .unwrap();
    assert_eq!(next.as_deref(), Some("ch12:23"));
    let log = String::from_utf8(log).unwrap();
    assert!(
        log.contains("[2/2]")
            && log.contains(&format!("21  race  [{}]", crate::player_text("passed")))
            && !log.contains("other"),
        "{log}"
    );
    let mut log = Vec::new();
    assert!(browser
        .choose_with(
            &saved,
            |_| panic!("reloaded catalog"),
            &mut &b"b\nq\n"[..],
            &mut log
        )
        .unwrap()
        .is_none());
    let log = String::from_utf8(log).unwrap();
    assert!(log.contains("ch12") && !log.contains("ch1  "), "{log}");
}

#[cfg(test)]
mod progress_tests;
