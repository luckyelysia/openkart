use crate::{player_text as text, AssetEntry};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};

const PAGE: usize = 10;

pub(crate) struct Row {
    pub id: String,
    pub label: String,
    pub blocked: Option<String>,
}

pub(crate) enum Choice {
    Pick(usize),
    Back,
    Quit,
    Resume,
}

// Numbered rows keep their original numbers across pages and filters.
// Story steps already have numeric IDs. Never reinterpret a step as a row.
pub(crate) fn pick(
    rows: &[Row],
    prompt: &str,
    step_ids: bool,
    resume: Option<&str>,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> io::Result<Choice> {
    // Story and lesson catalogs already include their titles. Reuse the
    // list command's ranking without another pack read.
    let entries: Vec<_> = rows
        .iter()
        .map(|row| AssetEntry {
            id: row.id.clone(),
            name: Some(row.label.clone()),
            aliases: Vec::new(),
        })
        .collect();
    pick_with(rows, prompt, step_ids, resume, input, out, |term| {
        Ok(crate::search::filter_entries(&entries, Some(term))
            .into_iter()
            .map(|e| e.id.clone())
            .collect())
    })
}

pub(crate) fn pick_with(
    rows: &[Row],
    prompt: &str,
    step_ids: bool,
    resume: Option<&str>,
    input: &mut impl BufRead,
    out: &mut impl Write,
    mut search: impl FnMut(&str) -> io::Result<Vec<String>>,
) -> io::Result<Choice> {
    let by_id: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.as_str(), i))
        .collect();
    let mut hits = (0..rows.len()).collect::<Vec<_>>();
    let mut filtering = false;
    let mut page = 0;
    let mut draw = true;
    loop {
        if draw {
            for &i in hits.iter().skip(page * PAGE).take(PAGE) {
                let row = &rows[i];
                if !step_ids {
                    write!(out, "{:>2}.  ", i + 1)?;
                }
                write!(out, "{}  {}", row.id, row.label)?;
                if let Some(reason) = &row.blocked {
                    write!(out, "  [{reason}]")?;
                }
                writeln!(out)?;
            }
            if let Some(last) = resume.filter(|_| !filtering) {
                writeln!(out, "r  {} {last}", text("last"))?;
            }
            writeln!(
                out,
                "[{}/{}] {}",
                page + 1,
                hits.len().div_ceil(PAGE).max(1),
                text("search")
            )?;
            draw = false;
        }
        writeln!(out, "{prompt}")?;
        out.flush()?;
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(Choice::Quit);
        }
        let normalized: String = line.trim().chars().map(crate::search::half_width).collect();
        let id = normalized.as_str();
        match id {
            "q" => return Ok(Choice::Quit),
            "b" => return Ok(Choice::Back),
            "r" if resume.is_some() && !filtering => return Ok(Choice::Resume),
            "/" => {
                hits = (0..rows.len()).collect();
                filtering = false;
                page = 0;
                draw = true;
                continue;
            }
            "n" | "p" => {
                if id == "n" && (page + 1) * PAGE < hits.len() {
                    page += 1;
                }
                if id == "p" {
                    page = page.saturating_sub(1);
                }
                draw = true;
                continue;
            }
            _ => {}
        }
        let index = if let (false, Ok(number)) = (step_ids, id.parse::<usize>()) {
            number.checked_sub(1)
        } else {
            by_id
                .get(id)
                .copied()
                .or_else(|| rows.iter().position(|r| r.id.eq_ignore_ascii_case(id)))
        };
        if let Some(i) = index {
            if i >= rows.len() {
                writeln!(out, "{}", text("invalid"))?;
                continue;
            }
            if !hits.contains(&i) {
                writeln!(out, "{} {}", text("invalid"), text("outside_filter"))?;
                continue;
            }
            if let Some(reason) = &rows[i].blocked {
                writeln!(out, "{reason} {}", text("retry"))?;
                continue;
            }
            return Ok(Choice::Pick(i));
        }
        if id.is_empty() || id.bytes().all(|c| c.is_ascii_digit()) {
            writeln!(out, "{}", text("invalid"))?;
            continue;
        }
        let term = id.strip_prefix('/').unwrap_or(id);
        hits = search(term)?
            .iter()
            .filter_map(|id| by_id.get(id.as_str()).copied())
            .collect();
        if hits.is_empty() {
            writeln!(out, "{}", text("no_hits"))?;
        }
        filtering = true;
        page = 0;
        draw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_and_page_keep_original_numbers() {
        let rows: Vec<_> = (1..=24)
            .map(|n| Row {
                id: format!("id-{n}"),
                label: format!("track {n}"),
                blocked: None,
            })
            .collect();
        let mut out = Vec::new();
        let result = pick(
            &rows,
            "pick",
            false,
            None,
            &mut &"n\np\ntrack 21\n1\n２１\n".as_bytes()[..],
            &mut out,
        )
        .unwrap();
        assert!(matches!(result, Choice::Pick(20)));
        let log = String::from_utf8(out).unwrap();
        assert!(log.contains("[2/3]") && log.contains("invalid selection"));
    }

    #[test]
    fn filtered_steps_and_course_ids_cannot_select_hidden_entries() {
        for (step, first, second) in [(true, "1", "2"), (false, "exam-01", "exam-02")] {
            let rows = [
                Row {
                    id: first.into(),
                    label: "castle".into(),
                    blocked: None,
                },
                Row {
                    id: second.into(),
                    label: "missing rider".into(),
                    blocked: None,
                },
            ];
            let mut log = Vec::new();
            let input = format!("missingrider\n{first}\n{second}\n");
            let result = pick(&rows, "pick", step, None, &mut input.as_bytes(), &mut log).unwrap();
            assert!(matches!(result, Choice::Pick(1)));
            assert!(String::from_utf8(log)
                .unwrap()
                .contains(text("outside_filter")));
            let input = format!("unknown\n{first}\n/\n{first}\n");
            let mut log = Vec::new();
            let result = pick(&rows, "pick", step, None, &mut input.as_bytes(), &mut log).unwrap();
            assert!(matches!(result, Choice::Pick(0)));
            let log = String::from_utf8(log).unwrap();
            assert!(log.contains(text("no_hits")) && log.contains(text("outside_filter")));
        }
    }
}
