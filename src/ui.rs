use std::{
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

use anyhow::Result;
use crossterm::event::{
    self, Event,
    KeyCode::{self, *},
    KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::layout::Constraint::{Length, Min};
use ratatui::{
    DefaultTerminal,
    prelude::*,
    widgets::{Block, Clear, Paragraph, Wrap},
};
use tokio::{
    sync::Notify,
    task::JoinHandle,
    time::{interval, sleep},
};

use crate::{
    Peer,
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
    local: crate::Status,
    shared: bool,
    filter: String,
    cursor: usize,
    offset: usize,
    rows: Vec<Entry>,
    message: String,
    listing_error: String,
    active: Option<Transfer>,
    overlay: Overlay,
    action_hint: Option<&'static str>,
    rescan: std::sync::Arc<Notify>,
    refresh: std::sync::Arc<Notify>,
    share: String,
    downloads: String,
    tracker: String,
    peer: String,
    local_ip: String,
    peers: usize,
}

fn read_key() -> Result<Option<KeyEvent>> {
    Ok(match event::read()? {
        Event::Key(k) if k.kind != KeyEventKind::Release => Some(k),
        _ => None,
    })
}

async fn next_event(tick: &mut tokio::time::Interval) -> Result<Option<KeyEvent>> {
    while !event::poll(Duration::ZERO)? {
        tick.tick().await;
    }
    read_key()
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
            return format!("{} {unit}", format!("{size:.1}").trim_end_matches(".0"));
        }
        size /= 1024.0;
    }
    format!("{n} B")
}

impl View {
    fn error(&self) -> &str {
        if self.listing_error.is_empty() { &self.local.error } else { &self.listing_error }
    }

    // Cache filtered entries so progress redraws only format the visible window.
    fn rebuild(&mut self, reset: bool) {
        let matches = |f: &&Entry| self.filter.is_empty() || f.name.to_lowercase().contains(&self.filter);
        let rows: Vec<_> = if self.shared {
            self.local.files.iter().filter(matches).cloned().collect()
        } else {
            self.catalog.keys().filter(matches).cloned().collect()
        };
        let prev = self.rows.get(self.cursor);
        self.cursor = if reset {
            0
        } else {
            prev.and_then(|f| rows.binary_search(f).ok()).unwrap_or(self.cursor).min(rows.len().saturating_sub(1))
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

    async fn finish(&mut self, peer: &Peer, cancel: bool) -> Result<()> {
        let Some(mut d) = self.active.take() else { return Ok(()) };
        if cancel {
            d.task.abort();
        }
        self.message = match (&mut d.task).await {
            Ok(Ok(())) if d.importing => {
                self.rescan.notify_one();
                format!("Shared {}", d.file.name)
            }
            Ok(Ok(())) => format!("Saved {}", peer.downloads.join(&d.file.name).display()),
            Ok(Err(e)) => format!("Failed · {e:#}"),
            Err(e) if e.is_cancelled() => "Transfer cancelled".into(),
            Err(e) => return Err(e.into()),
        };
        Ok(())
    }

    async fn key(&mut self, key: KeyEvent, peer: &Peer) -> Result<Option<Exit>> {
        use Overlay::*;
        if interrupt(key) {
            return Ok(Some(Exit::Quit));
        }
        let mut code = key.code;
        self.action_hint = None;
        if let Actions(i) = self.overlay {
            let actions = self.actions();
            if code != Enter {
                let mut next = i;
                cycle(&mut next, actions.len(), code);
                self.overlay = match code {
                    Esc | Char('m') | Char('?') => Files,
                    _ => Actions(next),
                };
                return Ok(None);
            }
            let Some(action) = actions[i].0 else {
                self.action_hint = Some(match actions[i].1 {
                    "x" => "No active transfer · Esc back",
                    _ if self.active.is_some() => "Transfer in progress · Esc back",
                    _ if self.shared => "Switch to Network · Esc back",
                    _ => "No file selected · Esc back",
                });
                return Ok(None);
            };
            code = action;
            self.overlay = Files;
        }
        match (&mut self.overlay, code) {
            (Confirm(exit), Enter) => return Ok(Some(*exit)),
            (Details(_), Esc | Enter | Char('i')) | (Confirm(_), Esc) => self.overlay = Files,
            (Details(n), Down) => {
                *n = (*n + 1)
                    .min(13 + self.rows.get(self.cursor).and_then(|file| self.catalog.get(file)).map_or(0, Vec::len))
            }
            (Details(n), Up) => *n = n.saturating_sub(1),
            (Picker(picker), key) => {
                match picker.key(key) {
                    Pick::Stay => return Ok(None),
                    Pick::Share(path, file) => self.start(peer, file, Some(path)),
                    Pick::Close => {}
                }
                self.overlay = Files;
            }
            (Search, key) => {
                match key {
                    Esc => {
                        self.overlay = Files;
                        self.filter.clear();
                    }
                    Enter => self.overlay = Files,
                    Backspace => {
                        self.filter.pop();
                    }
                    Char(c) if !c.is_control() && self.filter.len() < 255 => self.filter.extend(c.to_lowercase()),
                    _ => return Ok(None),
                }
                self.rebuild(true);
            }
            (Files, Char('q') | Char('h')) => {
                let exit = if code == Char('q') { Exit::Quit } else { Exit::Home };
                if self.active.is_none() {
                    return Ok(Some(exit));
                }
                self.overlay = Confirm(exit);
            }
            (Files, Char('m') | Char('?') | F(1)) => self.overlay = Actions(0),
            (Files, Char('i')) => self.overlay = Details(0),
            (Files, Enter) if self.active.is_some() => self.message = "A transfer is in progress".into(),
            (Files, Enter) if !self.shared => {
                if let Some(file) = self.rows.get(self.cursor) {
                    self.start(peer, file.clone(), None)
                }
            }
            (Files, Char('u') | Enter) if self.active.is_none() => self.overlay = Picker(picker::Picker::open()),
            (Files, Char('r')) => {
                self.rescan.notify_one();
                self.refresh.notify_one();
                self.message = "Refresh requested".into();
            }
            (Files, Char('/')) => self.overlay = Search,
            (Files, Esc) if self.filter.is_empty() => self.overlay = Actions(0),
            (Files, Esc | Tab | BackTab | Left | Right) => {
                let switch = code != Esc;
                if switch {
                    self.shared = !self.shared;
                }
                self.filter.clear();
                self.rebuild(switch);
            }
            (Files, Char('x')) => self.finish(peer, true).await?,
            (Files, key) => move_cursor(&mut self.cursor, self.rows.len(), key),
            _ => {}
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

pub async fn interact(terminal: &mut DefaultTerminal, peer: &Peer, addr: SocketAddr, sent: Progress) -> Result<Exit> {
    let mut app = View {
        message: "Ready".into(),
        share: peer.share.display().to_string(),
        downloads: peer.downloads.display().to_string(),
        tracker: peer.tracker.clone(),
        peer: addr.to_string(),
        local_ip: addr.ip().to_string(),
        ..View::default()
    };
    let mut ticker = interval(Duration::from_millis(50));
    app.local.error = "Connecting…".into();
    let refresh = app.refresh.clone();
    let rescan = app.rescan.clone();
    // A pending refresh survives an in-flight request. Only one of each can run.
    let list = async |mut list_timer: tokio::time::Interval| {
        tokio::select! {
            _ = refresh.notified() => list_timer.reset(),
            _ = list_timer.tick() => {}
        }
        (list_timer, tracker::list(&peer.tracker).await)
    };
    let register = async || {
        tokio::select! { _ = rescan.notified() => {}, _ = sleep(tracker::RENEW) => {} }
        peer.register(addr).await
    };
    rescan.notify_one();
    let mut list_next = std::pin::pin!(list(interval(Duration::from_secs(5))));
    let mut register_next = std::pin::pin!(register());
    let mut last_sent = 0;
    let mut dirty = true;
    loop {
        tokio::select! {
            (timer,result) = &mut list_next => {
                list_next.set(list(timer));
                match result {
                    Ok(entries) => {
                        app.listing_error.clear();
                        if app.catalog != entries {
                            app.peers=entries.values().flatten().collect::<std::collections::HashSet<_>>().len();
                            app.catalog = entries;
                            if !app.shared { app.rebuild(false); }
                        }
                    }
                    Err(e) => app.listing_error = format!("Catalog stale · {e:#}"),
                }
                dirty = true;
            }
            next = &mut register_next => {
                register_next.set(register());
                if app.local != next {
                    app.local = next;
                    if app.shared { app.rebuild(false); }
                    refresh.notify_one();
                    dirty = true;
                }
            }
            _ = ticker.tick() => {
                if app.active.as_ref().is_some_and(|d| d.task.is_finished()) {
                    app.finish(peer,false).await?;
                    dirty = true;
                }
                if let Overlay::Picker(picker)=&mut app.overlay && picker.update().await? {dirty=true;}
                for _ in 0..32 {
                    if !event::poll(Duration::ZERO)? { break }
                    dirty = true;
                    if let Some(key) = read_key()?
                        && let Some(exit)=app.key(key,peer).await? {
                        return Ok(exit)
                    }
                }
                if dirty || app.active.is_some() || last_sent != sent.bytes() {
                    last_sent = sent.bytes();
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

    fn contains(terminal: &Terminal<TestBackend>, text: &str) -> bool {
        let buf = terminal.backend().buffer();
        buf.content()
            .chunks(buf.area.width as usize)
            .any(|row| row.iter().map(Cell::symbol).collect::<String>().contains(text))
    }

    #[tokio::test]
    async fn menu_keyboard_and_compact_status() -> Result<()> {
        use clap::Parser;
        let Some(crate::Command::Peer(peer)) = crate::Cli::try_parse_from(["shellshare", "peer"])?.command else {
            unreachable!()
        };
        let mut view = View { message: "Saved report".into(), ..View::default() };
        let mut terminal = Terminal::new(TestBackend::new(40, 12))?;
        for key in [Char('m'), Enter, Char('m'), Down, Enter, Char('q'), Enter] {
            view.key(KeyEvent::new(key, KeyModifiers::NONE), &peer).await?;
            terminal.draw(|f| view.draw(f, 0))?;
        }
        assert!(view.shared);
        assert!(matches!(view.overlay, Overlay::Files));
        assert_eq!(view.filter, "q");
        assert!(contains(&terminal, "Saved report"));
        Ok(())
    }

    #[test]
    fn manifest_ledger_adapts_to_width() -> Result<()> {
        let mut view = View { downloads: "downloads".into(), peers: 2, ..View::default() };
        let file = Entry { name: "north-ridge.jpg".into(), size: 42 * 1024 * 1024 };
        view.catalog.insert(file, vec!["192.168.1.24:9001".parse()?, "192.168.1.31:9002".parse()?]);
        view.rebuild(true);
        for (width, height) in [(80, 23), (74, 21), (54, 17), (40, 12), (34, 9)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            terminal.draw(|f| view.draw(f, 0))?;
            assert_eq!(contains(&terminal, "SOURCES"), width >= 54);
            assert_eq!(contains(&terminal, "192.168.1.24"), width >= 74);
            assert!(contains(&terminal, "42 MiB"));
            if width == 80 {
                assert!(contains(&terminal, "downloads/north-ridge.jpg"));
                let buffer = terminal.backend().buffer();
                assert_eq!(buffer[(0, 0)].bg, Color::Rgb(240, 236, 221));
                for x in 1..79 {
                    assert_eq!(buffer[(x, 8)].bg, Color::Rgb(36, 73, 197));
                }
            }
        }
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
                assert!(contains(&terminal, "499"));
            }
        }
        view.filter = "file 321".into();
        view.rebuild(true);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.cursor, 0);
        Ok(())
    }
}
