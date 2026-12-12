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
    widgets::{Block, BorderType, Clear, Gauge, ListState, Paragraph, Wrap},
};
use tokio::{sync::watch, task::JoinHandle, time::interval};

use crate::{
    Peer, Status,
    tracker::{self, Catalog},
    transfer::{self, Progress},
    wire::Entry,
};

mod launcher;
mod picker;
mod render;
use picker::{Pick, Picker};
use render::*;

pub enum Exit {
    Home,
    Quit,
}

struct Transfer {
    importing: bool,
    task: JoinHandle<Result<()>>,
    file: Entry,
    progress: Progress,
    start: Instant,
}

impl Drop for Transfer {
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
    active: Option<Transfer>,
    menu: Option<usize>,
    picker: Option<Picker>,
    share: String,
    downloads: String,
    tracker: String,
    peer: String,
    confirming: Option<Exit>,
    show_details: bool,
    details_scroll: usize,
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
        if self.active.is_some() {
            self.message = "A transfer is in progress".into();
            return;
        }
        if self.shared {
            self.picker = Some(Picker::open());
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
        self.active = Some(Transfer {
            importing: false,
            task,
            file,
            progress,
            start: Instant::now(),
        });
    }

    async fn finish(
        &mut self,
        peer: &Peer,
        cancel: bool,
        rescan: &tokio::sync::Notify,
    ) -> Result<()> {
        let Some(mut d) = self.active.take() else {
            return Ok(());
        };
        if cancel {
            d.task.abort();
        }
        self.message = match (&mut d.task).await {
            Ok(Ok(())) if d.importing => {
                rescan.notify_one();
                format!("Shared {}", d.file.name)
            }
            Ok(Ok(())) => format!("Saved {}", peer.downloads.join(&d.file.name).display()),
            Ok(Err(e)) => format!("Failed · {e:#}"),
            Err(e) if e.is_cancelled() => "Transfer cancelled".into(),
            Err(e) => return Err(e.into()),
        };
        Ok(())
    }

    async fn key(
        &mut self,
        key: KeyEvent,
        peer: &Peer,
        refresh: &mut tokio::time::Interval,
        rescan: &tokio::sync::Notify,
    ) -> Result<Option<Exit>> {
        use KeyCode::*;
        if key.code == Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Ok(Some(Exit::Quit));
        }
        if self.show_details {
            match key.code {
                Esc | Enter | Char('i') => self.show_details = false,
                Down => self.details_scroll = (self.details_scroll + 1).min(12),
                Up => self.details_scroll = self.details_scroll.saturating_sub(1),
                _ => {}
            }
            return Ok(None);
        }
        if self.confirming.is_some() {
            match key.code {
                Enter => return Ok(self.confirming.take()),
                Esc => self.confirming = None,
                _ => {}
            }
            return Ok(None);
        }
        if let Some(picker) = self.picker.as_mut() {
            match picker.key(key.code) {
                Pick::Close => self.picker = None,
                Pick::Share(path, file) => {
                    self.picker = None;
                    let progress = Progress::default();
                    let meter = progress.clone();
                    let root = peer.share.clone();
                    let task =
                        tokio::spawn(async move { transfer::import(&path, &root, &meter).await });
                    self.active = Some(Transfer {
                        task,
                        progress,
                        file,
                        start: Instant::now(),
                        importing: true,
                    });
                }
                Pick::Stay => {}
            }
            return Ok(None);
        }
        let mut code = key.code;
        if let Some(i) = self.menu {
            let actions = self.actions();
            match code {
                Up | BackTab | Char('k') => {
                    self.menu = Some((i + actions.len() - 1) % actions.len())
                }
                Down | Tab | Char('j') => self.menu = Some((i + 1) % actions.len()),
                Esc | Char('m') | Char('?') => self.menu = None,
                Enter => {
                    code = actions[i.min(actions.len() - 1)].0;
                    if self.disabled(code) {
                        return Ok(None);
                    }
                    self.menu = None;
                }
                _ => {}
            }
            if key.code != Enter {
                return Ok(None);
            }
        }
        if self.search {
            match code {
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
                _ => return Ok(None),
            }
            self.rebuild(true);
        } else {
            match code {
                Char('q') | Char('h') => {
                    let exit = if code == Char('q') {
                        Exit::Quit
                    } else {
                        Exit::Home
                    };
                    if self.active.is_some() {
                        self.confirming = Some(exit)
                    } else {
                        return Ok(Some(exit));
                    }
                }
                Char('m') | Char('?') | F(1) => self.menu = Some(0),
                Char('i') => {
                    self.show_details = true;
                    self.details_scroll = 0;
                }
                Char('u') if self.active.is_none() => self.picker = Some(Picker::open()),
                Char('r') => {
                    rescan.notify_one();
                    refresh.reset_immediately();
                    self.message = "Refresh requested".into();
                }
                Char('/') => self.search = true,
                Esc if self.filter.is_empty() => self.menu = Some(0),
                Esc => {
                    self.filter.clear();
                    self.rebuild(false);
                }
                Tab | BackTab | Left | Right => {
                    self.filter.clear();
                    self.shared = !self.shared;
                    self.rebuild(true);
                }
                Down | Char('j') => self.navigate(1),
                Up | Char('k') => self.navigate(-1),
                Home => self.navigate(isize::MIN),
                End => self.navigate(isize::MAX),
                Enter => self.start(peer),
                Char('x') => self.finish(peer, true, rescan).await?,
                _ => {}
            }
        }
        Ok(None)
    }
}

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

pub async fn run(initial: Option<Peer>) -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    let _restore = Restore;
    tokio::select! {
        r=launcher::launch(&mut terminal,initial)=>r,
        r=crate::shutdown()=>Ok(r?),
    }
}

pub async fn interact(
    terminal: &mut DefaultTerminal,
    peer: &Peer,
    addr: SocketAddr,
    mut rx: watch::Receiver<Status>,
    sent: Progress,
    rescan: &tokio::sync::Notify,
) -> Result<Exit> {
    let mut app = View {
        message: "Ready".into(),
        share: peer.share.display().to_string(),
        downloads: peer.downloads.display().to_string(),
        tracker: peer.tracker.clone(),
        peer: addr.to_string(),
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
                refresh.reset_immediately();
                dirty = true;
            }
            _ = ticker.tick() => {
                if app.active.as_ref().is_some_and(|d| d.task.is_finished()) {
                    app.finish(peer, false,rescan).await?;
                    dirty = true;
                }
                if let Some(picker)=app.picker.as_mut() && picker.update().await? {dirty=true;}
                for _ in 0..32 {
                    if !event::poll(Duration::ZERO)? { break }
                    dirty = true;
                    if let Event::Key(key) = event::read()?
                        && key.kind != KeyEventKind::Release
                        && let Some(exit)=app.key(key, peer, &mut refresh,rescan).await? {
                        return Ok(exit)
                    }
                }
                if dirty || app.active.is_some() || last_sent != sent.bytes() {
                    last_sent = sent.bytes();
                    app.error.clone_from(if listing_error.is_empty() {&registration_error} else {&listing_error});
                    terminal.draw(|f|app.draw(f,last_sent))?;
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

    #[tokio::test]
    async fn menu_keyboard_and_compact_status() -> Result<()> {
        use KeyCode::*;
        let peer = Peer {
            port: 0,
            bind: "127.0.0.1".parse()?,
            tracker: "127.0.0.1:8080".into(),
            share: "files".into(),
            downloads: "downloads".into(),
            action: None,
        };
        let mut view = View {
            message: "Saved report".into(),
            ..View::default()
        };
        let mut refresh = interval(Duration::from_secs(5));
        let rescan = tokio::sync::Notify::new();
        let mut terminal = Terminal::new(TestBackend::new(40, 12))?;
        for key in [Char('m'), Enter, Char('m'), Down, Enter, Char('q'), Enter] {
            view.key(
                KeyEvent::new(key, KeyModifiers::NONE),
                &peer,
                &mut refresh,
                &rescan,
            )
            .await?;
            terminal.draw(|f| view.draw(f, 0))?;
        }
        assert!(view.shared);
        assert!(!view.search);
        assert_eq!(view.filter, "q");
        let buffer = terminal.backend().buffer();
        assert!(buffer.content().chunks(40).any(|row| {
            row.iter()
                .map(Cell::symbol)
                .collect::<String>()
                .contains("Saved report")
        }));
        Ok(())
    }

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
            terminal.draw(|f| view.draw(f, 0))?;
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
