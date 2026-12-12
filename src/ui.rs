use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    DefaultTerminal,
    prelude::*,
    widgets::{Block, Gauge, List, ListItem, ListState, Paragraph},
};
use tokio::{sync::watch, task::JoinHandle, time::interval};

use crate::{
    Peer, Status,
    tracker::{self, Catalog},
    transfer::{self, Progress},
    wire::Entry,
};

struct Download {
    task: JoinHandle<Result<()>>,
    file: Entry,
    progress: Progress,
    start: Instant,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
struct View {
    catalog: Catalog,
    local: Vec<Entry>,
    shared: bool,
    search: bool,
    filter: String,
    selected: ListState,
    rows: Vec<Entry>,
    message: String,
    error: String,
    active: Option<Download>,
}

fn bytes(n: u64) -> String {
    let mut size = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if size < 1024.0 {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{size:.1} {unit}")
            };
        }
        size /= 1024.0;
    }
    format!("{n} B")
}

impl View {
    // Cache filtered entries so progress redraws only format the visible window.
    fn rebuild(&mut self, reset: bool) {
        let matches =
            |f: &&Entry| self.filter.is_empty() || f.name.to_lowercase().contains(&self.filter);
        let rows: Vec<_> = if self.shared {
            self.local.iter().filter(matches).cloned().collect()
        } else {
            self.catalog.keys().filter(matches).cloned().collect()
        };
        let prev = self.selected.selected().and_then(|i| self.rows.get(i));
        let next = if reset {
            None
        } else {
            prev.and_then(|e| rows.binary_search(e).ok())
                .or(self.selected.selected())
        };
        self.rows = rows;
        self.selected.select(next);
        self.navigate(0);
    }

    fn navigate(&mut self, delta: isize) {
        let count = self.rows.len();
        let next = self
            .selected
            .selected()
            .unwrap_or(0)
            .saturating_add_signed(delta);
        self.selected
            .select((count > 0).then_some(next.min(count.saturating_sub(1))));
    }

    fn start(&mut self, peer: &Peer) {
        if self.shared || self.active.is_some() {
            return;
        }
        let Some(file) = self
            .selected
            .selected()
            .and_then(|i| self.rows.get(i))
            .cloned()
        else {
            return;
        };
        let dest = peer.downloads.clone();
        let sources = self.catalog[&file].clone();
        let progress = Progress::default();
        let (entry, meter) = (file.clone(), progress.clone());
        let task =
            tokio::spawn(async move { transfer::download(&dest, &entry, &sources, &meter).await });
        self.active = Some(Download {
            task,
            file,
            progress,
            start: Instant::now(),
        });
    }

    async fn finish(&mut self, peer: &Peer, cancel: bool) -> Result<()> {
        let Some(mut d) = self.active.take() else {
            return Ok(());
        };
        if cancel {
            d.task.abort();
        }
        self.message = match (&mut d.task).await {
            Ok(Ok(())) => format!("Saved {}", peer.downloads.join(&d.file.name).display()),
            Ok(Err(e)) => format!("Failed · {e:#}"),
            Err(e) if e.is_cancelled() => "Download cancelled".into(),
            Err(e) => return Err(e.into()),
        };
        Ok(())
    }

    async fn key(
        &mut self,
        key: KeyEvent,
        peer: &Peer,
        refresh: &mut tokio::time::Interval,
    ) -> Result<bool> {
        use KeyCode::*;
        if key.code == Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Ok(true);
        }
        if self.search {
            match key.code {
                Esc => {
                    self.search = false;
                    self.filter.clear();
                }
                Enter => self.search = false,
                Backspace => {
                    self.filter.pop();
                }
                Char(c) if !c.is_control() && self.filter.len() < 255 => {
                    self.filter.extend(c.to_lowercase())
                }
                _ => return Ok(false),
            }
            self.rebuild(true);
        } else {
            match key.code {
                Char('q') => return Ok(true),
                Char('r') => refresh.reset_immediately(),
                Char('/') => self.search = true,
                Esc => {
                    self.filter.clear();
                    self.rebuild(false);
                }
                Tab | BackTab => {
                    self.shared = !self.shared;
                    self.rebuild(true);
                }
                Down | Char('j') => self.navigate(1),
                Up | Char('k') => self.navigate(-1),
                Home => self.navigate(isize::MIN),
                End => self.navigate(isize::MAX),
                Enter => self.start(peer),
                Char('x') => self.finish(peer, true).await?,
                _ => {}
            }
        }
        Ok(false)
    }

    fn draw(&mut self, f: &mut Frame, endpoint: &str, sent: u64) {
        let area = f.area();
        if area.width < 34 || area.height < 9 {
            f.render_widget(
                Paragraph::new("Resize to 34×9 or larger • q quit").yellow(),
                area,
            );
            return;
        }
        let [title, tabs, body, progress, status, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        f.render_widget(
            Line::from(vec![
                " Shellshare ".black().on_cyan().bold(),
                format!("  {endpoint}  ↑ {}", bytes(sent)).dark_gray(),
            ]),
            title,
        );
        let accent = Style::new().cyan().bold();
        let muted = Style::new().dark_gray();
        f.render_widget(
            Line::from(vec![
                Span::styled(" Network ", if self.shared { muted } else { accent }),
                Span::styled(" Shared ", if self.shared { accent } else { muted }),
                format!("  / {}{}", self.filter, if self.search { "▏" } else { "" }).yellow(),
            ]),
            tabs,
        );
        let rows = &self.rows;
        let heading = if self.shared {
            "Local files"
        } else {
            "Files · size · sources"
        };
        let block = Block::bordered()
            .border_style(muted)
            .title(format!(" {heading} ({}) ", rows.len()).white());
        if rows.is_empty() {
            let empty = if !self.filter.is_empty() {
                "No matches"
            } else if self.shared {
                "Add files to the share directory"
            } else {
                "No files advertised"
            };
            f.render_widget(Paragraph::new(empty).centered().block(block), body);
        } else {
            let width = body.width.saturating_sub(4) as usize;
            let height = body.height.saturating_sub(2) as usize;
            let index = self.selected.selected().unwrap_or_default();
            let offset = self
                .selected
                .offset()
                .min(index)
                .max((index + 1).saturating_sub(height))
                .min(rows.len().saturating_sub(height));
            *self.selected.offset_mut() = offset;
            let mut window = ListState::default().with_selected(Some(index - offset));
            let items = rows[offset..]
                .iter()
                .take(height)
                .map(|entry| {
                    let suffix = if self.shared {
                        bytes(entry.size)
                    } else {
                        format!("{}  ×{}", bytes(entry.size), self.catalog[entry].len())
                    };
                    let available = width.saturating_sub(suffix.width() + 1);
                    let mut name = entry.name.clone();
                    if name.width() > available {
                        while name.width() >= available && !name.is_empty() {
                            name.pop();
                        }
                        name.push('…');
                    }
                    let pad = width.saturating_sub(name.width() + suffix.width());
                    ListItem::new(format!("{name}{}{suffix}", " ".repeat(pad)))
                })
                .collect::<Vec<_>>();
            f.render_stateful_widget(
                List::new(items)
                    .block(block)
                    .highlight_symbol("› ")
                    .highlight_style(Style::new().black().on_cyan().bold()),
                body,
                &mut window,
            );
        }
        if let Some(d) = &self.active {
            let n = d.progress.bytes();
            let ratio = n as f64 / d.file.size.max(1) as f64;
            let rate = (n as f64 / d.start.elapsed().as_secs_f64().max(0.1)) as u64;
            let label = format!(
                "{:.0}%  {} / {}  {}/s  {}",
                ratio * 100.,
                bytes(n),
                bytes(d.file.size),
                bytes(rate),
                d.file.name
            );
            f.render_widget(
                Gauge::default()
                    .ratio(ratio.min(1.))
                    .label(label)
                    .gauge_style(Style::new().black().on_green()),
                progress,
            );
        } else {
            f.render_widget(Paragraph::new(self.message.as_str()).white(), progress);
        }
        let info = if self.error.is_empty() {
            self.selected
                .selected()
                .and_then(|i| self.rows.get(i).map(|e| e.name.as_str()))
                .unwrap_or("")
                .cyan()
        } else {
            self.error.as_str().yellow()
        };
        f.render_widget(info, status);
        let help = if self.search {
            " Enter apply  Esc clear"
        } else if self.active.is_some() {
            " x cancel  Tab switch  q quit"
        } else if self.shared {
            " Tab network  / filter  q quit"
        } else if area.width < 70 {
            " Enter get  / find  Tab  q quit"
        } else {
            " ↑↓ move   Enter download   / filter   Tab shared   r refresh   q quit"
        };
        f.render_widget(Paragraph::new(help).black().on_gray(), keys);
    }
}

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

pub async fn run(
    peer: &Peer,
    addr: SocketAddr,
    rx: watch::Receiver<Status>,
    sent: Progress,
) -> Result<()> {
    let terminal = ratatui::try_init()?;
    let _restore = Restore;
    interact(terminal, peer, addr, rx, sent).await
}

async fn interact(
    mut terminal: DefaultTerminal,
    peer: &Peer,
    addr: SocketAddr,
    mut rx: watch::Receiver<Status>,
    sent: Progress,
) -> Result<()> {
    let endpoint = format!("{addr}  →  {}", peer.tracker);
    let mut app = View {
        message: format!("Sharing {}", peer.share.display()),
        ..View::default()
    };
    let mut ticker = interval(Duration::from_millis(50));
    let mut refresh = interval(Duration::from_secs(5));
    let mut query = None;
    let mut listing_error = String::new();
    let mut registration_error = "Connecting…".to_owned();
    let mut last_sent = 0;
    let mut dirty = true;
    loop {
        tokio::select! {
            _ = refresh.tick(), if query.is_none() => {
                query = Some(Box::pin(tracker::list(&peer.tracker)));
            }
            result = async {query.as_mut().unwrap().await}, if query.is_some() => {
                query = None;
                match result {
                    Ok(entries) => {
                        listing_error.clear();
                        app.catalog = entries;
                        if !app.shared { app.rebuild(false); }
                    }
                    Err(e) => listing_error = format!("Catalog stale · {e:#}"),
                }
                dirty = true;
            }
            Ok(()) = rx.changed() => {
                let status = rx.borrow_and_update();
                app.local.clone_from(&status.files);
                registration_error.clone_from(&status.error);
                if app.shared { app.rebuild(false); }
                dirty = true;
            }
            _ = ticker.tick() => {
                if app.active.as_ref().is_some_and(|d| d.task.is_finished()) {
                    app.finish(peer, false).await?;
                    dirty = true;
                }
                for _ in 0..32 {
                    if !event::poll(Duration::ZERO)? { break }
                    dirty = true;
                    if let Event::Key(key) = event::read()?
                        && key.kind != KeyEventKind::Release
                        && app.key(key, peer, &mut refresh).await? {
                        return Ok(())
                    }
                }
                if dirty || app.active.is_some() || last_sent != sent.bytes() {
                    last_sent = sent.bytes();
                    app.error.clone_from(if listing_error.is_empty() {&registration_error} else {&listing_error});
                    terminal.draw(|f|app.draw(f,&endpoint,last_sent))?;
                    dirty = false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, buffer::Cell};

    #[test]
    fn filtering_refresh_and_small_terminals() -> Result<()> {
        let mut view = View::default();
        for size in 0..500 {
            view.catalog.insert(
                Entry {
                    name: format!("file {size:03} 🐚"),
                    size,
                },
                vec![],
            );
        }
        view.rebuild(false);
        view.navigate(isize::MAX);
        view.catalog.pop_first();
        view.rebuild(false);
        assert_eq!(view.selected.selected(), Some(498));
        for (w, h) in [(1, 1), (34, 9), (80, 20)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h))?;
            terminal.draw(|f| view.draw(f, "localhost", 0))?;
            if w >= 34 {
                let buffer = terminal.backend().buffer();
                assert!(buffer.content().chunks(w as usize).any(|row| {
                    row.iter()
                        .map(Cell::symbol)
                        .collect::<String>()
                        .contains("499")
                }));
            }
        }
        view.filter = "file 321".into();
        view.rebuild(true);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.selected.selected(), Some(0));
        Ok(())
    }
}
