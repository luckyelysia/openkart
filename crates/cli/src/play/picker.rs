use crate::player_text as text;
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
    let mut hits = (0..rows.len()).collect::<Vec<_>>();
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
            if let Some(last) = resume {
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
        let id = line.trim();
        match id {
            "q" => return Ok(Choice::Quit),
            "b" => return Ok(Choice::Back),
            "r" if resume.is_some() => return Ok(Choice::Resume),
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
            number.checked_sub(1).filter(|i| hits.contains(i))
        } else {
            rows.iter()
                .position(|r| r.id == id)
                .or_else(|| rows.iter().position(|r| r.id.eq_ignore_ascii_case(id)))
        };
        if let Some(i) = index {
            if let Some(reason) = &rows[i].blocked {
                writeln!(out, "{reason} {}", text("retry"))?;
                continue;
            }
            return Ok(Choice::Pick(i));
        }
        let term = id.trim_start_matches('/').to_lowercase();
        let filtered = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                (r.label.to_lowercase().contains(&term) || r.id.to_lowercase().contains(&term))
                    .then_some(i)
            })
            .collect::<Vec<_>>();
        if filtered.is_empty() || id.is_empty() || id.bytes().all(|c| c.is_ascii_digit()) {
            writeln!(out, "{}", text("invalid"))?;
        } else {
            hits = filtered;
            page = 0;
            draw = true;
        }
    }
}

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
        &mut &b"n\np\ntrack 21\n1\n21\n"[..],
        &mut out,
    )
    .unwrap();
    assert!(matches!(result, Choice::Pick(20)));
    let log = String::from_utf8(out).unwrap();
    assert!(log.contains("[2/3]") && log.contains("invalid selection"));
}
