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

// One cursor per screen. Progress labels can change while a game is running,
// so rebuild matches against the refreshed rows on return.
#[derive(Default)]
pub(crate) struct Cursor {
    position: super::ui::Position,
    pub(super) default_row: Option<usize>,
    page: usize,
    filter: Option<String>,
}

impl Cursor {
    // Numbered rows keep their original numbers across pages and filters.
    // Story steps already have numeric IDs. Never reinterpret a step as a row.
    pub(crate) fn pick(
        &mut self,
        rows: &[Row],
        prompt: &str,
        step_ids: bool,
        resume: Option<&str>,
        input: &mut impl BufRead,
        out: &mut impl Write,
    ) -> io::Result<Choice> {
        if super::ui::active() {
            use super::ui::{self, Answer, Page};
            let entries: Vec<_> = rows
                .iter()
                .map(|row| ui::Entry {
                    id: row.id.clone(),
                    name: row.label.clone(),
                    aliases: vec![],
                    tags: vec![],
                    reason: row.blocked.clone(),
                    accent: None,
                    rarities: vec![],
                    subtitle: None,
                })
                .collect();
            return Ok(
                match ui::choose(
                    prompt,
                    "",
                    &entries,
                    Page::Catalog(resume),
                    &mut self.position,
                )? {
                    Answer::Pick(i) => Choice::Pick(i),
                    Answer::Resume => Choice::Resume,
                    Answer::Back => Choice::Back,
                    _ => Choice::Quit,
                },
            );
        }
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
        self.pick_with(rows, prompt, step_ids, resume, (input, out), |term| {
            Ok(crate::search::filter_entries(&entries, Some(term))
                .into_iter()
                .map(|e| e.id.clone())
                .collect())
        })
    }

    pub(crate) fn pick_with(
        &mut self,
        rows: &[Row],
        prompt: &str,
        step_ids: bool,
        resume: Option<&str>,
        (input, out): (&mut impl BufRead, &mut impl Write),
        mut search: impl FnMut(&str) -> io::Result<Vec<String>>,
    ) -> io::Result<Choice> {
        let by_id: HashMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| (row.id.as_str(), i))
            .collect();
        let mut matches = |term: &str| -> io::Result<Vec<usize>> {
            Ok(search(term)?
                .iter()
                .filter_map(|id| by_id.get(id.as_str()).copied())
                .collect())
        };
        let mut hits = match self.filter.as_deref() {
            Some(term) => matches(term)?,
            None => (0..rows.len()).collect(),
        };
        self.page = self.page.min(hits.len().saturating_sub(1) / PAGE);
        if let Some(i) = self.default_row {
            self.page = i / PAGE;
            writeln!(out, "{}  {}", text("garage_default"), rows[i].id)?;
        }
        let mut draw = true;
        loop {
            if draw {
                for &i in hits.iter().skip(self.page * PAGE).take(PAGE) {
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
                if let Some(last) = resume.filter(|_| self.filter.is_none()) {
                    writeln!(out, "r  {} {last}", text("last"))?;
                }
                writeln!(
                    out,
                    "[{}/{}] {}",
                    self.page + 1,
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
            if id.is_empty() && self.filter.is_none() {
                if let Some(i) = self.default_row {
                    return Ok(Choice::Pick(i));
                }
            }
            match id {
                "q" => return Ok(Choice::Quit),
                "b" => return Ok(Choice::Back),
                "r" if resume.is_some() && self.filter.is_none() => return Ok(Choice::Resume),
                "/" => {
                    hits = (0..rows.len()).collect();
                    self.filter = None;
                    self.page = 0;
                    draw = true;
                    continue;
                }
                "n" | "p" => {
                    if id == "n" && (self.page + 1) * PAGE < hits.len() {
                        self.page += 1;
                    }
                    if id == "p" {
                        self.page = self.page.saturating_sub(1);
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
            hits = matches(term)?;
            if hits.is_empty() {
                writeln!(out, "{}", text("no_hits"))?;
            }
            self.filter = Some(term.to_owned());
            self.page = 0;
            draw = true;
        }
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
        let result = Cursor::default()
            .pick(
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
            let result = Cursor::default()
                .pick(&rows, "pick", step, None, &mut input.as_bytes(), &mut log)
                .unwrap();
            assert!(matches!(result, Choice::Pick(1)));
            assert!(String::from_utf8(log)
                .unwrap()
                .contains(text("outside_filter")));
            let input = format!("unknown\n{first}\n/\n{first}\n");
            let mut log = Vec::new();
            let result = Cursor::default()
                .pick(&rows, "pick", step, None, &mut input.as_bytes(), &mut log)
                .unwrap();
            assert!(matches!(result, Choice::Pick(0)));
            let log = String::from_utf8(log).unwrap();
            assert!(log.contains(text("no_hits")) && log.contains(text("outside_filter")));
        }
    }

    #[test]
    fn course_cursor_reuses_filter_and_page_after_a_launch() {
        let rows = (1..=25)
            .map(|n| Row {
                id: format!("school-{n}"),
                label: if n % 2 == 1 {
                    "drift".into()
                } else {
                    "race".into()
                },
                blocked: None,
            })
            .collect::<Vec<_>>();
        let mut cursor = Cursor::default();
        assert!(matches!(
            cursor
                .pick(
                    &rows,
                    "pick",
                    false,
                    None,
                    &mut &b"drift\nn\n21\n"[..],
                    &mut Vec::new()
                )
                .unwrap(),
            Choice::Pick(20)
        ));
        let mut log = Vec::new();
        assert!(matches!(
            cursor
                .pick(&rows, "pick", false, None, &mut &b"22\n23\n"[..], &mut log)
                .unwrap(),
            Choice::Pick(22)
        ));
        let log = String::from_utf8(log).unwrap();
        assert!(
            log.contains("[2/2]")
                && log.contains("school-21")
                && log.contains(text("outside_filter"))
                && !log.contains("school-22"),
            "{log}"
        );
    }
}
