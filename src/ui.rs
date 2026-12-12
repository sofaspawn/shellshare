use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

use KeyCode::*;
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Constraint::{Length, Min};
use ratatui::{
    DefaultTerminal,
    prelude::*,
    widgets::{Block, BorderType, Clear, Gauge, Paragraph, Wrap},
};
use std::path::PathBuf;
use tokio::{
    sync::{Notify, watch},
    task::JoinHandle,
    time::{Interval, interval},
};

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

#[derive(Clone, Copy)]
pub enum Exit {
    Home,
    Quit,
}

// Only one foreground interaction can own keyboard input at a time.
#[derive(Default)]
enum Overlay {
    #[default]
    Files,
    Search,
    Actions(usize),
    Details(usize),
    Picker(Picker),
    Confirm(Exit),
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
    filter: String,
    cursor: usize,
    offset: usize,
    rows: Vec<Entry>,
    message: String,
    error: String,
    active: Option<Transfer>,
    overlay: Overlay,
    share: String,
    downloads: String,
    tracker: String,
    peer: String,
}

fn read_key() -> Result<Option<KeyEvent>> {
    Ok(match event::read()? {
        Event::Key(k) if k.kind != KeyEventKind::Release => Some(k),
        _ => None,
    })
}

fn interrupt(k: KeyEvent) -> bool {
    k.code == Char('c') && k.modifiers.contains(KeyModifiers::CONTROL)
}

fn cycle(cursor: &mut usize, len: usize, key: KeyCode) {
    match key {
        Down | Tab | Char('j') => *cursor = (*cursor + 1) % len,
        Up | BackTab | Char('k') => *cursor = (*cursor + len - 1) % len,
        _ => {}
    }
}

fn move_cursor(cursor: &mut usize, len: usize, key: KeyCode) {
    let last = len.saturating_sub(1);
    *cursor = match key {
        Down | Char('j') => (*cursor + 1).min(last),
        Up | Char('k') => cursor.saturating_sub(1),
        Home => 0,
        End => last,
        _ => *cursor,
    };
}

fn bytes(n: u64) -> String {
    let mut size = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if size < 1024.0 {
            return if unit == "B" { format!("{n} B") } else { format!("{size:.1} {unit}") };
        }
        size /= 1024.0;
    }
    format!("{n} B")
}

impl View {
    // Cache filtered entries so progress redraws only format the visible window.
    fn rebuild(&mut self, reset: bool) {
        let matches = |f: &&Entry| self.filter.is_empty() || f.name.to_lowercase().contains(&self.filter);
        let rows: Vec<_> = if self.shared {
            self.local.iter().filter(matches).cloned().collect()
        } else {
            self.catalog.keys().filter(matches).cloned().collect()
        };
        let prev = self.rows.get(self.cursor);
        self.cursor = if reset {
            0
        } else {
            prev.and_then(|f| rows.binary_search(f).ok())
                .unwrap_or(self.cursor)
                .min(rows.len().saturating_sub(1))
        };
        self.rows = rows;
        if self.rows.is_empty() {
            self.offset = 0;
        }
    }

    fn start(&mut self, peer: &Peer, file: Entry, source: Option<PathBuf>) {
        let progress = Progress::default();
        let meter = progress.clone();
        let importing = source.is_some();
        let task = if let Some(path) = source {
            let root = peer.share.clone();
            tokio::spawn(async move { transfer::import(&path, &root, &meter).await })
        } else {
            let dest = peer.downloads.clone();
            let sources = self.catalog[&file].clone();
            let entry = file.clone();
            tokio::spawn(async move { transfer::download(&dest, &entry, &sources, &meter).await })
        };
        self.active = Some(Transfer { importing, task, file, progress, start: Instant::now() });
    }

    async fn finish(&mut self, peer: &Peer, cancel: bool, rescan: &Notify) -> Result<()> {
        let Some(mut d) = self.active.take() else { return Ok(()) };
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
        refresh: &mut Interval,
        rescan: &Notify,
    ) -> Result<Option<Exit>> {
        if interrupt(key) {
            return Ok(Some(Exit::Quit));
        }
        let mut code = key.code;
        match &mut self.overlay {
            Overlay::Details(scroll) => {
                match code {
                    Esc | Enter | Char('i') => self.overlay = Overlay::Files,
                    Down => *scroll = (*scroll + 1).min(12),
                    Up => *scroll = scroll.saturating_sub(1),
                    _ => {}
                }
                return Ok(None);
            }
            Overlay::Confirm(exit) => {
                match code {
                    Enter => return Ok(Some(*exit)),
                    Esc => self.overlay = Overlay::Files,
                    _ => {}
                }
                return Ok(None);
            }
            Overlay::Picker(picker) => {
                match picker.key(code) {
                    Pick::Stay => return Ok(None),
                    Pick::Share(path, file) => self.start(peer, file, Some(path)),
                    Pick::Close => {}
                }
                self.overlay = Overlay::Files;
                return Ok(None);
            }
            Overlay::Search => {
                match code {
                    Esc => {
                        self.overlay = Overlay::Files;
                        self.filter.clear();
                    }
                    Enter => self.overlay = Overlay::Files,
                    Backspace => {
                        self.filter.pop();
                    }
                    Char(c) if !c.is_control() && self.filter.len() < 255 => {
                        self.filter.extend(c.to_lowercase())
                    }
                    _ => return Ok(None),
                }
                self.rebuild(true);
                return Ok(None);
            }
            Overlay::Actions(index) => {
                let mut i = *index;
                let actions = self.actions();
                match code {
                    Enter => {
                        code = actions[i].0;
                        if self.disabled(code) {
                            return Ok(None);
                        }
                        self.overlay = Overlay::Files;
                    }
                    Esc | Char('m') | Char('?') => {
                        self.overlay = Overlay::Files;
                        return Ok(None);
                    }
                    _ => {
                        cycle(&mut i, actions.len(), code);
                        self.overlay = Overlay::Actions(i);
                        return Ok(None);
                    }
                }
            }
            Overlay::Files => {}
        }
        match code {
            Char('q') | Char('h') => {
                let exit = if code == Char('q') { Exit::Quit } else { Exit::Home };
                if self.active.is_none() {
                    return Ok(Some(exit));
                }
                self.overlay = Overlay::Confirm(exit);
            }
            Char('m') | Char('?') | F(1) => self.overlay = Overlay::Actions(0),
            Char('i') => self.overlay = Overlay::Details(0),
            Enter if self.active.is_some() => self.message = "A transfer is in progress".into(),
            Char('u') if self.active.is_some() => {}
            Char('u') | Enter if self.shared || code == Char('u') => {
                self.overlay = Overlay::Picker(Picker::open())
            }
            Enter => {
                if let Some(file) = self.rows.get(self.cursor) {
                    self.start(peer, file.clone(), None)
                }
            }
            Char('r') => {
                rescan.notify_one();
                refresh.reset_immediately();
                self.message = "Refresh requested".into();
            }
            Char('/') => self.overlay = Overlay::Search,
            Esc if self.filter.is_empty() => self.overlay = Overlay::Actions(0),
            Esc => {
                self.filter.clear();
                self.rebuild(false);
            }
            Tab | BackTab | Left | Right => {
                self.filter.clear();
                self.shared = !self.shared;
                self.rebuild(true);
            }
            Char('x') => self.finish(peer, true, rescan).await?,
            _ => move_cursor(&mut self.cursor, self.rows.len(), code),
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
                if let Overlay::Picker(picker)=&mut app.overlay && picker.update().await? {dirty=true;}
                for _ in 0..32 {
                    if !event::poll(Duration::ZERO)? { break }
                    dirty = true;
                    if let Some(key) = read_key()?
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
        let mut view = View { message: "Saved report".into(), ..View::default() };
        let mut refresh = interval(Duration::from_secs(5));
        let rescan = tokio::sync::Notify::new();
        let mut terminal = Terminal::new(TestBackend::new(40, 12))?;
        for key in [Char('m'), Enter, Char('m'), Down, Enter, Char('q'), Enter] {
            view.key(KeyEvent::new(key, KeyModifiers::NONE), &peer, &mut refresh, &rescan).await?;
            terminal.draw(|f| view.draw(f, 0))?;
        }
        assert!(view.shared);
        assert!(matches!(view.overlay, Overlay::Files));
        assert_eq!(view.filter, "q");
        let buffer = terminal.backend().buffer();
        assert!(
            buffer
                .content()
                .chunks(40)
                .any(|row| { row.iter().map(Cell::symbol).collect::<String>().contains("Saved report") })
        );
        Ok(())
    }

    #[test]
    fn filtering_refresh_and_small_terminals() -> Result<()> {
        let mut view = View::default();
        for size in 0..500 {
            view.catalog.insert(Entry { name: format!("file {size:03} 🐚"), size }, vec![]);
        }
        view.rebuild(false);
        move_cursor(&mut view.cursor, view.rows.len(), End);
        view.catalog.pop_first();
        view.rebuild(false);
        assert_eq!(view.cursor, 498);
        for (w, h) in [(1, 1), (34, 9), (80, 20)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h))?;
            terminal.draw(|f| view.draw(f, 0))?;
            if w >= 34 {
                let buffer = terminal.backend().buffer();
                assert!(
                    buffer
                        .content()
                        .chunks(w as usize)
                        .any(|row| { row.iter().map(Cell::symbol).collect::<String>().contains("499") })
                );
            }
        }
        view.filter = "file 321".into();
        view.rebuild(true);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.cursor, 0);
        Ok(())
    }
}
