use super::*;

pub const ACCENT: Color = Color::Rgb(36, 73, 197);
pub const MUTED: Color = Color::Rgb(111, 113, 107);
pub const WARN: Color = Color::Rgb(162, 49, 27);
const INK: Color = Color::Rgb(39, 42, 54);
const PAPER: Color = Color::Rgb(240, 236, 221);

pub fn center(area: Rect, width: u16, height: u16) -> Rect {
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width.min(area.width),
        height.min(area.height),
    )
}

pub fn screen(f: &mut Frame) -> Option<Rect> {
    let area = f.area();
    f.render_widget(Block::default().fg(INK).bg(PAPER), area);
    if area.width < 34 || area.height < 9 {
        f.render_widget("Resize to 34×9 · Ctrl+C quit".fg(WARN), area);
        return None;
    }
    Some(center(area, 78, 21))
}

trait Indent {
    fn indent(self, cols: u16) -> Self;
}
impl Indent for Rect {
    fn indent(self, cols: u16) -> Self {
        Self::new(self.x + cols, self.y, self.width.saturating_sub(cols), self.height)
    }
}

pub fn row(area: Rect, y: u16) -> Rect {
    Rect::new(area.x, area.y + y, area.width, u16::from(y < area.height))
}

pub fn rule(f: &mut Frame, area: Rect, ch: char) {
    f.render_widget(Line::from(ch.to_string().repeat(area.width as usize)).fg(MUTED), area);
}

pub fn header(f: &mut Frame, area: Rect, title: &str, stamp: &str) {
    let label = Line::from(vec![" SHELLSHARE ".bg(ACCENT).fg(PAPER).bold(), format!("  {title}").bold()]);
    let top = row(area, 0);
    if label.width() + stamp.width() < area.width as usize {
        f.render_widget(Line::from(stamp.fg(ACCENT).bold()).right_aligned(), top);
    }
    f.render_widget(label, top);
    rule(f, row(area, 1), '═');
}

pub fn footer(f: &mut Frame, area: Rect, text: &str) {
    f.render_widget(Line::from(text).bold(), area);
}

pub fn popup(f: &mut Frame, width: u16, height: u16, title: &str) -> Rect {
    let area = center(f.area(), width, height);
    f.render_widget(Clear, area);
    let block = Block::bordered().fg(INK).bg(PAPER).border_style(MUTED).title(format!(" {title} ").fg(ACCENT).bold());
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner.inner(Margin::new(1, 0))
}

pub fn menu_window(f: &mut Frame, area: Rect, lines: Vec<Line>, selected: usize) {
    let offset = (selected + 1).saturating_sub(area.height as usize);
    f.render_widget(Paragraph::new(lines).scroll((offset as u16, 0)), area);
}

pub fn tail(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.into();
    }
    let mut used = 1;
    let mut start = text.len();
    for (i, c) in text.char_indices().rev() {
        used += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used > width {
            break;
        }
        start = i;
    }
    format!("…{}", &text[start..])
}

pub fn menu_line(text: &str, selected: bool) -> Line<'static> {
    if selected {
        Line::from(format!(" ›  {text}")).bg(ACCENT).fg(PAPER).bold()
    } else {
        Line::from(format!("    {text}"))
    }
}

fn gauge(ratio: f64, len: usize) -> String {
    let filled = (ratio * len as f64).round() as usize;
    format!("[{}{}] {:02.0}%", "#".repeat(filled), "·".repeat(len - filled), ratio * 100.)
}

impl Transfer {
    fn stats(&self) -> (f64, String) {
        let n = self.progress.bytes();
        let ratio = (n as f64 / self.file.size.max(1) as f64).min(1.);
        let rate = (n as f64 / self.start.elapsed().as_secs_f64().max(0.1)) as u64;
        (ratio, format!("{}/s", bytes(rate)))
    }
}

impl View {
    // A disabled action has no key to dispatch. Rendering and input use the same list.
    pub fn actions(&self) -> Vec<(Option<KeyCode>, &'static str, &'static str)> {
        let idle = self.active.is_none();
        let download = idle && !self.shared && !self.rows.is_empty();
        let switch = if self.shared { "Browse network" } else { "View shared files" };
        let mut items = vec![
            (Some(Tab), "Tab", switch),
            (Some(Char('/')), "/", "Filter by name"),
            (Some(Char('r')), "r", "Refresh files"),
            (idle.then_some(Char('u')), "u", "Share a file…"),
            (download.then_some(Enter), "Enter", "Download selected"),
            ((!idle).then_some(Char('x')), "x", "Cancel transfer"),
            (Some(Char('i')), "i", "Session details"),
            (Some(Char('h')), "h", "End session & go home"),
            (Some(Char('q')), "q", "Quit Shellshare"),
        ];
        if !self.filter.is_empty() {
            items.insert(2, (Some(Esc), "Esc", "Clear filter"));
        }
        items
    }

    fn draw_menu(&self, f: &mut Frame, area: Rect, index: usize) {
        let actions = self.actions();
        let w = area.width;
        let roomy = area.height >= 20;
        let start = if roomy { 3 } else { 2 };
        let bottom = area.height - 2;
        let left = if w >= 70 { 3 } else { 0 };
        f.render_widget("ACTIONS".fg(ACCENT).bold(), row(area, start).indent(left));
        let mut lines = vec![];
        let mut selected = 0;
        for (i, (code, key, label)) in actions.into_iter().enumerate() {
            if roomy && matches!(i, 4 | 7) {
                lines.push(Line::default())
            }
            if i == index {
                selected = lines.len();
            }
            let text = format!("{key:<8}{label:<23}");
            let line = if i == index {
                Line::from(format!("› {text}")).bg(ACCENT).fg(PAPER).bold()
            } else {
                Line::from(format!("  {text}")).fg(if code.is_none() { MUTED } else { INK })
            };
            lines.push(line);
        }
        let y = start + 1 + u16::from(roomy);
        menu_window(f, Rect::new(area.x + left, area.y + y, 33.min(w), bottom - y), lines, selected);
        if w >= 70 && area.height >= 18 {
            let detail = |y| row(area, y).indent(42);
            f.render_widget("current transfer".fg(MUTED), detail(5));
            if let Some(d) = &self.active {
                let (ratio, rate) = d.stats();
                let arrow = if d.importing { "↑" } else { "↓" };
                f.render_widget(Line::from(format!("{arrow}  {}", d.file.name)).bold(), detail(7));
                let filled = (ratio * 21.).round() as usize;
                f.render_widget(
                    Line::from(format!("{}{}  {:.0}%", "━".repeat(filled), "·".repeat(21 - filled), ratio * 100.))
                        .fg(ACCENT)
                        .bold(),
                    detail(9),
                );
                f.render_widget(Line::from(rate).fg(MUTED), detail(10));
            } else {
                f.render_widget("Idle".bold(), detail(7));
            }
            f.render_widget("selected".fg(MUTED), detail(14));
            if let Some(entry) = self.rows.get(self.cursor) {
                f.render_widget(entry.name.as_str(), detail(15));
            }
        }
        rule(f, row(area, bottom), '─');
        let help = self.action_hint.unwrap_or(if w >= 36 {
            "↑↓ move      enter run      esc back"
        } else {
            "↑↓ move  enter run  esc back"
        });
        f.render_widget(Line::from(help).centered(), row(area, bottom + 1));
    }

    fn file_list(&mut self, f: &mut Frame, head: Rect, list: Rect) {
        let w = list.width as usize;
        let sources = !self.shared && w >= 54;
        let from = sources && w >= 74;
        let size_end = w - if from {
            35
        } else if sources {
            13
        } else {
            1
        };
        let digits = self.rows.len().max(99).to_string().len();
        let start = 8 + digits;
        let name_width = size_end - start - 11;
        let mut labels = format!("    {:<width$}FILE", "NO.", width = start - 4);
        labels.push_str(&format!("{:>width$}", "SIZE", width = size_end - start - 4));
        if sources {
            labels.push_str("     SOURCES");
        }
        if from {
            labels.push_str("     FROM");
        }
        f.render_widget(Line::from(labels).fg(MUTED), head);
        if self.rows.is_empty() {
            let hint = if !self.filter.is_empty() {
                "No matches · Esc clears filter"
            } else if !self.shared && !self.error().is_empty() {
                "Waiting for tracker…"
            } else {
                "No files yet · u to share"
            };
            f.render_widget(Line::from(hint).centered().fg(MUTED), center(list, list.width, 1));
            return;
        }
        let height = list.height as usize;
        self.offset = self
            .offset
            .min(self.cursor)
            .max((self.cursor + 1).saturating_sub(height))
            .min(self.rows.len().saturating_sub(height));
        for (area, (i, file)) in list.rows().zip(self.rows.iter().enumerate().skip(self.offset)) {
            let mut name = file.name.as_str();
            let clipped = name.width() > name_width;
            if clipped {
                while name.width() >= name_width
                    && let Some((end, _)) = name.char_indices().next_back()
                {
                    name = &name[..end];
                }
            }
            let suffix = if clipped { "…" } else { "" };
            let pad = name_width - name.width() - usize::from(clipped);
            let mut text = format!("{:0digits$}    {name}{suffix}{:pad$}{:>11}", i + 1, "", bytes(file.size));
            if sources {
                let peers = &self.catalog[file];
                text.push_str(&format!("        {}", peers.len()));
                if from && let Some(addr) = peers.first() {
                    let ip = addr.ip().to_string();
                    text.push_str(&format!("        {}", tail(&ip, w - size_end - 17)));
                }
            }
            f.render_widget(menu_line(&text, i == self.cursor), area);
        }
    }

    fn transfer_line(&self, f: &mut Frame, area: Rect) {
        let w = area.width;
        if let Some(d) = &self.active {
            let (ratio, rate) = d.stats();
            let verb = if d.importing { "COPY" } else { "IN" };
            let bar_len = if w >= 73 { 25 } else { w.saturating_sub(42).clamp(5, 25) as usize };
            let bar = gauge(ratio, bar_len);
            let start = w.saturating_sub((bar.width() + rate.width() + 2) as u16).clamp(8, 24);
            let label = format!("{verb:<5}{}", tail(&d.file.name, start as usize - 6));
            f.render_widget(Line::from(label).bold(), area);
            f.render_widget(Line::from(bar).fg(ACCENT).bold(), area.indent(start));
            f.render_widget(Line::from(rate.fg(MUTED).not_bold()).right_aligned(), area);
        } else {
            let (text, color) =
                if !self.error().is_empty() { (self.error(), WARN) } else { (self.message.as_str(), ACCENT) };
            f.render_widget(Line::from(text).fg(color), area);
        }
    }

    pub fn draw(&mut self, f: &mut Frame, sent: u64) {
        let Some(area) = screen(f) else { return };
        let w = area.width;
        let h = area.height;
        header(f, area, "File exchange", &format!("LOCAL   {}", self.local_ip));
        if let Overlay::Actions(index) = self.overlay {
            return self.draw_menu(f, area, index);
        }
        let search = matches!(self.overlay, Overlay::Search);
        let tab_y = if h >= 17 { 3 } else { 2 };
        let head_y = if h >= 17 { 5 } else { 3 };
        let first = head_y + 1 + u16::from(h >= 13);
        let last = h - if h >= 17 {
            7
        } else if h >= 13 {
            5
        } else {
            4
        };
        let tabs = row(area, tab_y);
        if search || !self.filter.is_empty() {
            let value = tail(&self.filter, w as usize - 11);
            let cursor = if search { "▏" } else { "" };
            f.render_widget(Line::from(format!(" FILTER   {value}{cursor}")).fg(ACCENT).bold(), tabs);
        } else {
            let inactive = Style::new().fg(MUTED);
            let active = Style::new().fg(ACCENT).bold();
            f.render_widget(Span::styled("01  NETWORK", if self.shared { inactive } else { active }), tabs);
            f.render_widget(
                Span::styled("02  SHARED", if self.shared { active } else { inactive }),
                tabs.indent(if w >= 50 { 18 } else { 14 }),
            );
            if w >= 54 {
                let n = self.rows.len();
                let peers = self.peers;
                let label = format!(
                    "{n} listing{}     {peers} peer{}",
                    if n == 1 { "" } else { "s" },
                    if peers == 1 { "" } else { "s" }
                );
                f.render_widget(Line::from(label.fg(MUTED)).right_aligned(), tabs);
            }
        }
        if h >= 13 {
            rule(f, row(area, first - 1), '─');
        }
        self.file_list(f, row(area, head_y), Rect::new(area.x, area.y + first, w, last - first));
        if h >= 13 {
            rule(f, row(area, last), '─');
        }
        let path = row(area, last + u16::from(h >= 13));
        if let Some(entry) = self.rows.get(self.cursor) {
            let root = if self.shared { &self.share } else { &self.downloads };
            let action = if self.shared { "[enter] share" } else { "[enter] get" };
            let prefix = if w >= 54 { "    ↳  " } else { "↳ " };
            let available = w as usize - prefix.width() - action.len() - 1;
            let name = tail(&std::path::Path::new(root).join(&entry.name).display().to_string(), available);
            f.render_widget(Line::from(format!("{prefix}{name}")).fg(ACCENT).bold(), path);
            f.render_widget(Line::from(action.fg(MUTED)).right_aligned(), path);
        }
        if h >= 17 {
            rule(f, row(area, h - 4), '┄');
        }
        self.transfer_line(f, row(area, h - 3));
        rule(f, row(area, h - 2), '═');
        let help = match w {
            _ if search => " Enter Apply   Esc Clear",
            0..48 => " ↑↓ Move  m Actions  Tab Switch",
            48..73 => " ↑↓ Move   / Filter   u Share   m Actions",
            _ => " ↑↓ Move   / Filter   Tab Switch   u Share   x Cancel   m Actions   q Quit",
        };
        footer(f, row(area, h - 1), help);
        match &self.overlay {
            Overlay::Details(scroll) => {
                let inner = popup(f, 68, 20, "Session details");
                let [body, help] = Layout::vertical([Min(1), Length(1)]).areas(inner);
                let sent = bytes(sent);
                let status = if self.error().is_empty() { "Online" } else { self.error() };
                let fields = [
                    ("Tracker", &*self.tracker),
                    ("Listening", &self.peer),
                    ("Shared folder", &self.share),
                    ("Downloads", &self.downloads),
                    ("Sent", &sent),
                    ("Status", status),
                ];
                let mut rows: Vec<_> =
                    fields.into_iter().flat_map(|(k, v)| [Line::from(k).fg(MUTED), Line::from(v)]).collect();
                if let Some(file) = self.rows.get(self.cursor) {
                    rows.push(Line::from(format!("{} · {} bytes", file.name, file.size)).bold());
                    if !self.shared {
                        rows.extend(self.catalog[file].iter().map(|a| Line::from(a.to_string())));
                    }
                }
                let offset = (*scroll).min(rows.len().saturating_sub(body.height as usize));
                f.render_widget(Paragraph::new(rows).scroll((offset as u16, 0)), body);
                footer(f, help, "↑↓ scroll   Esc back");
            }
            Overlay::Picker(picker) => picker.draw(f, &self.share),
            Overlay::Confirm(_) => {
                let inner = popup(f, 46, 6, "Transfer in progress");
                f.render_widget(Paragraph::new("Stop the transfer and leave?\n\nEnter leave   Esc stay"), inner);
            }
            _ => {}
        }
    }
}
