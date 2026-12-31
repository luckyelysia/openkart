use super::{t, Page, Position, View};
use crossterm::terminal;
use std::io::{self, Write};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// Never let pack strings wrap into another row or control the terminal.
fn fit(raw: &str, width: usize) -> String {
    let mut s = String::new();
    let mut used = 0;
    for c in raw.chars().filter(|c| !c.is_control()) {
        let w = c.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        s.push(c);
        used += w;
    }
    s
}
fn tail(raw: &str, width: usize) -> &str {
    let mut start = raw.len();
    let mut used = 0;
    for (i, c) in raw.char_indices().rev() {
        used += c.width().unwrap_or(0);
        if used > width {
            break;
        }
        start = i;
    }
    &raw[start..]
}
fn paint(s: &str, code: &str, color: bool) -> String {
    if color {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.into()
    }
}
pub(super) fn layout(
    view: &View,
    pos: &mut Position,
    w: usize,
    h: usize,
    color: bool,
) -> (Vec<String>, usize, usize) {
    let mut lines = Vec::new();
    let rules = h >= 11;
    let reserve = if rules { 4 } else { 2 };
    let room = h - reserve;
    let count = if view.rows.is_empty() {
        String::new()
    } else {
        format!(
            "{}/{}",
            pos.row + usize::from(!view.hits.is_empty()),
            view.hits.len()
        )
    };
    let title = fit(
        &format!(" OpenKart  /  {}", view.heading),
        w.saturating_sub(count.width() + 2),
    );
    let gap = " ".repeat(w.saturating_sub(title.width() + count.width() + 1));
    lines.push(paint(&format!("{title}{gap}{count}"), "1;36", color));
    if room >= 6 {
        let info = match view.page {
            Page::Catalog(Some(last)) => format!(" r  {}  {last}", t("last")),
            _ => format!(" {}", view.details),
        };
        lines.push(paint(&fit(&info, w), "2", color));
    }
    let num_axes = view.axes.len().min(room.saturating_sub(lines.len() + 1));
    let first = (pos.group + 1).saturating_sub(num_axes);
    for i in first..first + num_axes {
        let axis = &view.axes[i];
        let active = pos.filters[i].as_ref();
        let mut values = vec![t("all")];
        values.extend(axis.values.iter().map(String::as_str));
        let selected = values
            .iter()
            .position(|v| Some(*v) == active.map(String::as_str))
            .unwrap_or(0);
        let lead = format!(
            " {} {}  ",
            if pos.group == i { "›" } else { " " },
            t(&axis.key)
        );
        let mut tabs = format!("[{}]", values[selected]);
        let mut left = selected;
        let mut right = selected;
        let limit = w.saturating_sub(lead.width() + 3);
        loop {
            let old = (left, right);
            if left > 0 && tabs.width() + values[left - 1].width() + 2 <= limit {
                left -= 1;
                tabs = format!("{}  {tabs}", values[left]);
            }
            if right + 1 < values.len() && tabs.width() + values[right + 1].width() + 2 <= limit {
                right += 1;
                tabs.push_str("  ");
                tabs.push_str(values[right]);
            }
            if old == (left, right) {
                break;
            }
        }
        let line = format!(
            "{lead}{}{tabs}{}",
            if left > 0 { "‹" } else { "" },
            if right + 1 < values.len() { "›" } else { "" }
        );
        lines.push(paint(
            &fit(&line, w),
            if pos.group == i { "36" } else { "2" },
            color,
        ));
    }
    if room > lines.len() + 8 {
        lines.push(String::new());
    }
    let visible = room.saturating_sub(lines.len()).max(1);
    pos.top = pos
        .top
        .min(pos.row)
        .min(view.hits.len().saturating_sub(visible))
        .max((pos.row + 1).saturating_sub(visible));
    if view.hits.is_empty() && !matches!(view.page, Page::Input { .. }) {
        lines.push(fit(&format!("   {}", t("empty")), w));
    }
    for (n, &idx) in view.hits.iter().enumerate().skip(pos.top).take(visible) {
        let row = &view.rows[idx];
        let label = match view.page {
            Page::Catalog(_) if !row.name.is_empty() => row.name.clone(),
            Page::Catalog(_) => row.id.clone(),
            Page::Report => row.name.clone(),
            _ => format!("{:>2}   {}", row.id, row.name),
        };
        let mark = if n == pos.row { " › " } else { "   " };
        let mut s = fit(&format!("{mark}{label}"), w);
        if n == pos.row {
            s.push_str(&" ".repeat(w.saturating_sub(s.width())));
            lines.push(paint(&s, "1;7;36", color));
        } else {
            lines.push(paint(&s, "2", color && row.reason.is_some()));
        }
    }
    lines.resize(room, String::new());
    let rule = paint(&"─".repeat(w), "2", color);
    if rules {
        lines.push(rule.clone());
    }
    let placeholder = match view.page {
        Page::Input { hint, .. } => hint,
        Page::Catalog(_) => t("find"),
        Page::Report => t("report_hint"),
        _ => t("menu_hint"),
    };
    let query = if matches!(view.page, Page::Input { private: true, .. }) && !pos.query.is_empty() {
        "********"
    } else {
        &pos.query
    };
    let value = tail(query, w.saturating_sub(4));
    let field = if value.is_empty() {
        paint(&fit(placeholder, w.saturating_sub(4)), "2", color)
    } else {
        value.to_string()
    };
    lines.push(format!(" ❯ {field}"));
    if rules {
        lines.push(rule);
    }
    let help = if !view.warning.is_empty() {
        view.warning.as_str()
    } else if matches!(view.page, Page::Report) {
        t("report_keys")
    } else if w < 42 {
        t("short")
    } else if matches!(view.page, Page::Race) {
        t("edit_keys")
    } else if matches!(view.page, Page::Input { .. }) {
        t("input_keys")
    } else if !pos.query.is_empty() {
        t("clear")
    } else if !view.axes.is_empty() {
        t("filter_keys")
    } else {
        t("keys")
    };
    lines.push(paint(
        &fit(&format!(" {help}"), w),
        if view.warning.is_empty() { "2" } else { "33" },
        color,
    ));
    (lines, visible, value.width() + 3)
}

pub(super) struct Frame {
    up: usize,
    restore: bool,
    color: bool,
}
impl Frame {
    pub(super) fn open() -> io::Result<Self> {
        let restore = !terminal::is_raw_mode_enabled()?;
        if restore {
            terminal::enable_raw_mode()?;
        }
        let frame = Self {
            up: 0,
            restore,
            color: std::env::var_os("NO_COLOR").is_none(),
        };
        crossterm::execute!(io::stderr(), crossterm::event::EnableBracketedPaste)?;
        Ok(frame)
    }
    fn rewind(&self) -> String {
        if self.up == 0 {
            "\r".into()
        } else {
            format!("\r\x1b[{}A", self.up)
        }
    }
    pub(super) fn draw(&mut self, view: &View, pos: &mut Position) -> io::Result<usize> {
        let (cols, rows) = terminal::size()?;
        if cols < 12 || rows < 7 {
            return Err(io::Error::other("Terminal too small"));
        }
        let height = usize::from(rows - 1).min(20);
        let width = usize::from(cols - 1).min(100);
        let (lines, visible, col) = layout(view, pos, width, height, self.color);
        let bottom = if height >= 11 { 2 } else { 1 };
        let mut buf = self.rewind();
        buf.push_str(&lines.join("\x1b[K\r\n"));
        buf.push_str(&format!("\x1b[J\x1b[{bottom}A\r\x1b[{col}C"));
        io::stderr().write_all(buf.as_bytes())?;
        self.up = height - bottom - 1;
        Ok(visible)
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        let _ = write!(io::stderr(), "{}\x1b[J", self.rewind());
        let _ = crossterm::execute!(io::stderr(), crossterm::event::DisableBracketedPaste);
        if self.restore {
            let _ = terminal::disable_raw_mode();
        }
    }
}

// Display the exact query while it runs, then return to the same anchor.
// Leave normal terminal input and signal handling enabled during the child.
pub(crate) fn loading(command: &str) -> io::Result<()> {
    let (cols, rows) = terminal::size()?;
    let width = usize::from(cols.saturating_sub(1)).clamp(2, 100);
    let mut lines = vec![fit(&format!(" OpenKart  /  {}", t("loading")), width)];
    let mut rest = command;
    while !rest.is_empty() && lines.len() < usize::from(rows.saturating_sub(1)) {
        let line = fit(rest, width);
        rest = &rest[line.len()..];
        lines.push(line);
    }
    write!(
        io::stderr(),
        "{}\r\x1b[{}A",
        lines.join("\r\n"),
        lines.len() - 1
    )
}
