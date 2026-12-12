use super::*;

pub(super) const ACCENT: Color = Color::Indexed(80);
pub(super) const MUTED: Color = Color::Indexed(246);
pub(super) const WARN: Color = Color::Indexed(215);
pub(super) const INK: Color = Color::Indexed(16);
const BORDER: Color = Color::Indexed(60);
const BAR: Color = Color::Indexed(236);

pub(super) fn center(area: Rect, width: u16, height: u16) -> Rect {
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width.min(area.width),
        height.min(area.height),
    )
}

pub(super) fn panel_block(title: &str) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .title(format!(" {title} ").fg(ACCENT).bold())
}

pub(super) fn popup(f: &mut Frame, width: u16, height: u16, title: &str) -> Rect {
    let area = center(f.area(), width, height);
    let full = f.area();
    f.buffer_mut().set_style(
        full,
        Style::new()
            .fg(Color::Indexed(240))
            .bg(Color::Reset)
            .remove_modifier(Modifier::all()),
    );
    f.render_widget(Clear, area);
    let block = panel_block(title).border_style(Style::new().fg(ACCENT));
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner.inner(Margin::new(1, 0))
}

pub(super) fn tail(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.into();
    }
    let mut n = 1;
    let mut start = text.len();
    for (i, c) in text.char_indices().rev() {
        n += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if n > width {
            break;
        }
        start = i;
    }
    format!("…{}", &text[start..])
}

pub(super) fn footer(f: &mut Frame, area: Rect, text: &str) {
    let mut spans = vec![];
    for item in text.split("  ").filter(|s| !s.is_empty()) {
        let (key, label) = item.trim().split_once(' ').unwrap_or((item, ""));
        spans.push(format!(" {key}").fg(ACCENT).bold());
        spans.push(format!(" {label} ").fg(Color::White));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).bg(BAR), area);
}

pub(super) fn menu_line(text: &str, selected: bool) -> Line<'static> {
    if selected {
        Line::from(format!("  › {text}  "))
            .bg(ACCENT)
            .fg(INK)
            .bold()
    } else {
        Line::from(format!("    {text}"))
    }
}

impl View {
    pub(super) fn actions(&self) -> Vec<(KeyCode, &'static str, &'static str)> {
        use KeyCode::*;
        let mut items = vec![
            (
                Tab,
                "Tab",
                if self.shared {
                    "Browse network"
                } else {
                    "View shared files"
                },
            ),
            (Char('/'), "/", "Filter by name"),
            (Char('r'), "r", "Refresh files"),
            (Char('u'), "u", "Share a file…"),
            (Enter, "Enter", "Download selected"),
            (Char('x'), "x", "Cancel transfer"),
            (Char('i'), "i", "Session details"),
            (Char('h'), "h", "End session & go home"),
            (Char('q'), "q", "Quit Shellshare"),
        ];
        if !self.filter.is_empty() {
            items.insert(2, (Esc, "Esc", "Clear filter"));
        }
        items
    }

    pub(super) fn disabled(&self, code: KeyCode) -> bool {
        match code {
            KeyCode::Enter => self.shared || self.active.is_some() || self.rows.is_empty(),
            KeyCode::Char('u') => self.active.is_some(),
            KeyCode::Char('x') => self.active.is_none(),
            _ => false,
        }
    }

    fn draw_menu(&self, f: &mut Frame, index: usize) {
        let actions = self.actions();
        let area = popup(f, 48, actions.len() as u16 + 5, "Actions");
        let [list, keys] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
        let offset = (index + 1).saturating_sub(list.height as usize);
        let lines = actions
            .iter()
            .enumerate()
            .skip(offset)
            .map(|(i, (code, key, label))| {
                let text = format!("{key:<5} {label}");
                if self.disabled(*code) {
                    let line = menu_line(&text, false).fg(MUTED);
                    if index == i { line.bg(BAR) } else { line }
                } else {
                    menu_line(&text, index == i)
                }
            })
            .collect::<Vec<_>>();
        f.render_widget(Paragraph::new(lines), list);
        footer(f, keys, "↑↓ move   Enter run   Esc back");
    }

    fn file_list(&mut self, f: &mut Frame, area: Rect) {
        let count = self.rows.len();
        let index = self.selected.selected().unwrap_or(0);
        let title = if self.shared {
            "Shared files"
        } else {
            "Network files"
        };
        let block = panel_block(&format!("{title}  ·  {count}")).title_bottom(
            Line::from(format!(
                " {} / {count} ",
                if count == 0 { 0 } else { index + 1 }
            ))
            .right_aligned()
            .fg(MUTED),
        );
        let inner = block.inner(area);
        f.render_widget(block, area);
        let [head, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);
        let sources = !self.shared && inner.width >= 42;
        let width = inner.width.saturating_sub(if sources { 25 } else { 15 }) as usize;
        let row = |label: &str, size: &str, num: &str, active: bool| {
            let mut name = label.to_string();
            if name.width() > width {
                while !name.is_empty() && name.width() >= width {
                    name.pop();
                }
                name.push('…');
            }
            let fill = " ".repeat(width.saturating_sub(name.width()));
            let end = if sources {
                format!("{num:>9} ")
            } else {
                String::new()
            };
            let marker = if active { " › " } else { "   " };
            let line = Line::from(format!("{marker}{name}{fill}{size:>11} {end}"));
            if active {
                line.bg(ACCENT).fg(INK).bold()
            } else {
                line
            }
        };
        f.render_widget(row("NAME", "SIZE", "SOURCES", false).fg(MUTED).bold(), head);
        if count == 0 {
            let hint = if !self.filter.is_empty() {
                "No matches · Esc clears filter"
            } else if self.shared {
                "Press u to share a file"
            } else if !self.error.is_empty() {
                "Waiting for tracker…"
            } else {
                "No files yet · u to share"
            };
            f.render_widget(
                Line::from(hint).centered().fg(MUTED),
                center(list, list.width, 1),
            );
            return;
        }
        let height = list.height as usize;
        let offset = self
            .selected
            .offset()
            .min(index)
            .max((index + 1).saturating_sub(height))
            .min(count.saturating_sub(height));
        *self.selected.offset_mut() = offset;
        let lines = self
            .rows
            .iter()
            .enumerate()
            .skip(offset)
            .take(height)
            .map(|(i, file)| {
                let number = if sources {
                    self.catalog[file].len().to_string()
                } else {
                    String::new()
                };
                row(&file.name, &bytes(file.size), &number, i == index)
            })
            .collect::<Vec<_>>();
        f.render_widget(Paragraph::new(lines), list);
    }

    fn details(&self, f: &mut Frame, area: Rect) {
        let mut lines = vec![];
        for (title, value) in [
            ("Tracker", &self.tracker),
            ("Listening", &self.peer),
            ("Sharing", &self.share),
            ("Downloads", &self.downloads),
        ] {
            lines.push(Line::from(format!(" {title}")).fg(MUTED));
            lines.push(Line::from(format!(
                " {}",
                tail(value, area.width.saturating_sub(4) as usize)
            )));
        }

        if let Some(file) = self.selected.selected().and_then(|i| self.rows.get(i)) {
            lines.push(Line::default());
            lines.push(Line::from(" Selected").fg(MUTED));
            lines.push(Line::from(format!(" {}", file.name)).bold());
            lines.push(Line::from(format!(" {} bytes", file.size)));
            if !self.shared {
                for addr in self.catalog[file].iter().take(5) {
                    lines.push(Line::from(format!(" {addr}")).fg(MUTED));
                }
            }
        }
        f.render_widget(Paragraph::new(lines).block(panel_block("Session")), area);
    }

    pub(super) fn draw(&mut self, f: &mut Frame, sent: u64) {
        let area = f.area();
        if area.width < 34 || area.height < 9 {
            f.render_widget(
                Paragraph::new("Resize to 34×9 · Ctrl+C quit").fg(WARN),
                area,
            );
            return;
        }
        let wide = area.width >= 84 && area.height >= 17;
        let status_height = if area.height >= 15 { 3 } else { 1 };
        let [header, tabs, body, status, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(status_height),
            Constraint::Length(1),
        ])
        .areas(area);
        let online = self.error.is_empty();
        let mut brand = vec![
            " ⇄ Shellshare ".bg(ACCENT).fg(INK).bold(),
            if online {
                "  ● Online".fg(ACCENT)
            } else {
                "  ● Offline".fg(WARN)
            },
        ];
        if wide {
            brand.push(format!("   ↑ {} sent", bytes(sent)).fg(MUTED));
        } else if area.width >= 52 {
            brand.push(format!("   {}", self.tracker).fg(MUTED));
        }
        f.render_widget(Line::from(brand), header);
        let tab = |name: &'static str, active: bool| {
            if active {
                name.fg(ACCENT).bold().underlined()
            } else {
                name.fg(MUTED)
            }
        };
        let tabs_line = if self.search || !self.filter.is_empty() {
            Line::from(format!(
                " Filter  {}{}",
                tail(&self.filter, tabs.width.saturating_sub(11) as usize),
                if self.search { "▏" } else { "" }
            ))
            .fg(WARN)
        } else {
            Line::from(vec![
                tab(" Network ", !self.shared),
                "   ".into(),
                tab(" Shared ", self.shared),
            ])
        };
        f.render_widget(tabs_line, tabs);
        if wide {
            let [files, details] =
                Layout::horizontal([Constraint::Min(1), Constraint::Length(30)]).areas(body);
            self.file_list(f, files);
            self.details(f, details);
        } else {
            self.file_list(f, body);
        }
        let extra = u16::from(status_height > 1);
        let [message, bar, info] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(extra),
            Constraint::Length(extra),
        ])
        .areas(status);
        if let Some(d) = &self.active {
            let n = d.progress.bytes();
            let ratio = (n as f64 / d.file.size.max(1) as f64).min(1.);
            let rate = (n as f64 / d.start.elapsed().as_secs_f64().max(0.1)) as u64;
            let verb = if d.importing {
                "Sharing"
            } else {
                "Downloading"
            };
            f.render_widget(
                Line::from(format!(" {verb}  {:.0}%  {}", ratio * 100., d.file.name)).fg(ACCENT),
                message,
            );
            f.render_widget(
                Gauge::default()
                    .ratio(ratio)
                    .label(format!(
                        "{} / {}   {}/s",
                        bytes(n),
                        bytes(d.file.size),
                        bytes(rate)
                    ))
                    .gauge_style(Style::new().fg(ACCENT).bg(BAR)),
                bar,
            );
        } else {
            let msg = if online || (extra == 0 && self.message != "Ready") {
                self.message.as_str()
            } else {
                self.error.as_str()
            };
            f.render_widget(
                Line::from(format!(" {msg}")).fg(if online { ACCENT } else { WARN }),
                message,
            );
            if !online {
                f.render_widget(Line::from(format!(" {}", self.message)), bar);
            } else if !wide {
                f.render_widget(
                    Line::from(format!(
                        " Share: {}    Save: {}",
                        self.share, self.downloads
                    ))
                    .fg(MUTED),
                    bar,
                );
            }
        }
        let detail = if self.search {
            " Type a name to narrow the list".to_string()
        } else if !wide {
            self.selected
                .selected()
                .and_then(|i| self.rows.get(i))
                .map_or(String::new(), |e| format!(" {} · {} bytes", e.name, e.size))
        } else {
            " Tab switch view    r refresh    i session details    h home".into()
        };
        f.render_widget(Line::from(detail).fg(MUTED), info);
        let help = if self.search {
            "Enter apply   Esc clear"
        } else if area.width < 50 {
            "m Actions  ↑↓ move  Tab view"
        } else if self.active.is_some() {
            "m Actions   x cancel   Tab view   q quit"
        } else if self.shared {
            "m Actions   u share file   Tab network   q quit"
        } else if area.width < 72 {
            "m Actions  ↑↓ move  Enter download  u share"
        } else {
            "m Actions   ↑↓ move   Enter download   u share file   / filter   q quit"
        };
        footer(f, keys, help);
        if self.show_details {
            let inner = popup(f, 68, 18, "Session details");
            let [body, help] =
                Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
            let lines = [
                ("Tracker", self.tracker.clone()),
                ("Listening", self.peer.clone()),
                ("Shared folder", self.share.clone()),
                ("Downloads", self.downloads.clone()),
                ("Sent", bytes(sent)),
                (
                    "Status",
                    if online {
                        "Online".into()
                    } else {
                        self.error.clone()
                    },
                ),
            ];
            let mut rows = Vec::new();
            for (label, value) in lines {
                rows.push(Line::from(label).fg(MUTED));
                rows.push(Line::from(value));
            }
            let offset = self
                .details_scroll
                .min(rows.len().saturating_sub(body.height as usize));
            f.render_widget(Paragraph::new(rows).scroll((offset as u16, 0)), body);
            footer(f, help, "↑↓ scroll   Esc back");
        }
        if let Some(index) = self.menu {
            self.draw_menu(f, index);
        }
        if let Some(picker) = &self.picker {
            picker.draw(f, std::path::Path::new(&self.share));
        }
        if self.confirming.is_some() {
            let inner = popup(f, 46, 6, "Transfer in progress");
            f.render_widget(
                Paragraph::new("Stop the transfer and leave?\n\nEnter leave   Esc stay"),
                inner,
            );
        }
    }
}
