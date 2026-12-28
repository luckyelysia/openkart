use crate::play::picker::{pick, Choice, Row};
use crate::progress::Story;
use serde_json::Value;
use std::io::{self, BufRead, Write};

pub(crate) fn choose(
    saved: &Story,
    mut list: impl FnMut(Option<&str>) -> Result<Vec<Value>, String>,
) -> Result<Option<String>, String> {
    let chapters = list(None)?;
    let mut input = io::stdin().lock();
    let mut output = io::stderr().lock();
    loop {
        let Some(chapter) =
            select(&chapters, None, saved, &mut input, &mut output).map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        if chapter.contains(':') {
            return Ok(Some(chapter));
        }
        let steps = list(Some(&chapter))?;
        match select(&steps, Some(&chapter), saved, &mut input, &mut output)
            .map_err(|e| e.to_string())?
        {
            Some(back) if back == "b" => continue,
            result => return Ok(result),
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
    let i = match pick(&choices, prompt, chapter.is_some(), resume, input, out)? {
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
