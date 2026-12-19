use super::*;
use anyhow::{Context, ensure};
use std::net::IpAddr;
use tokio::net::TcpListener;

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Host,
    Join,
    Tracker,
}

impl Role {
    fn fields(self) -> &'static [usize] {
        match self {
            Self::Host => &[0, 1, 3, 4, 5],
            Self::Join => &[2, 0, 3, 4, 5],
            Self::Tracker => &[0, 1],
        }
    }
}

const ROLES: [Role; 3] = [Role::Host, Role::Join, Role::Tracker];
const MENU: [(&str, &str); 4] = [
    ("Host a network", "Share files and run discovery here."),
    ("Join a network", "Browse files on an existing network."),
    ("Run a tracker", "List peers without sharing files."),
    ("Quit", "Close Shellshare."),
];

const FIELDS: [(&str, &str); 6] = [
    ("Bind IP", "127.0.0.1 stays local. For LAN use your LAN IP."),
    ("Tracker port", "Peers connect to this TCP port."),
    ("Tracker address", "Enter a host and port, e.g. 192.168.1.10:8080."),
    ("Peer port", "Use 0 to choose an available TCP port."),
    ("Share folder", "All supported files here will be shared."),
    ("Save downloads", "Existing files are never overwritten."),
];

#[derive(Default)]
struct Launcher {
    choice: usize,
    setup: Option<Role>,
    field: usize,
    editing: Option<String>,
    values: [String; 6],
    error: String,
}

impl Launcher {
    fn new(peer: Option<&Peer>) -> Self {
        let values = match peer {
            Some(p) => [
                p.bind.to_string(),
                "8080".into(),
                p.tracker.clone(),
                p.port.to_string(),
                p.share.display().to_string(),
                p.downloads.display().to_string(),
            ],
            None => ["127.0.0.1", "8080", "127.0.0.1:8080", "0", "files", "downloads"].map(String::from),
        };
        Self { choice: usize::from(peer.is_some()), values, ..Self::default() }
    }

    fn config(&self, role: Role) -> Result<(Peer, u16)> {
        let v = &self.values;
        let bind: IpAddr = v[0].parse().context("Enter a valid bind IP")?;
        let mut peer = Peer {
            bind,
            port: 0,
            tracker: v[2].clone(),
            share: v[4].clone().into(),
            downloads: v[5].clone().into(),
            action: None,
        };
        let mut port = 0;
        if role != Role::Join {
            port = v[1].parse().context("Invalid tracker port")?;
            ensure!(port > 0, "Tracker port must be 1–65535");
            ensure!(!bind.is_unspecified() || role == Role::Tracker, "Choose a specific local IP to host");
            peer.tracker = SocketAddr::new(bind, port).to_string();
        } else {
            ensure!(
                v[2].rsplit_once(':').is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok_and(|p| p > 0)),
                "Enter tracker host:port"
            );
        }
        if role != Role::Tracker {
            peer.port = v[3].parse().context("Peer port must be 0–65535")?;
            ensure!(!v[4].is_empty() && !v[5].is_empty(), "Both folders are required");
        }
        Ok((peer, port))
    }

    fn draw(&self, f: &mut Frame) {
        let Some(area) = screen(f) else { return };
        let w = area.width;
        let h = area.height;
        let compact = h < 20;
        let stamp = if self.setup.is_none() { "FORM  01" } else { "FORM  02" };
        header(f, area, "Session setup", stamp);
        let top = if compact { 2 } else { 4 };
        let bottom = if compact { h - 3 } else { 15 };
        let inner = Rect::new(area.x, area.y + top, area.width, bottom - top);
        let mut lines = Vec::new();
        let selected;
        if let Some(role) = self.setup {
            selected = self.field;
            lines.push(menu_line(&format!("Start session    {}", MENU[self.choice].0), self.field == 0));
            for (i, &id) in role.fields().iter().enumerate() {
                let focused = self.field == i + 1;
                let edit = self.editing.as_ref().filter(|_| focused);
                let value = tail(edit.unwrap_or(&self.values[id]), w.saturating_sub(23) as usize);
                let suffix = if edit.is_some() { "▏" } else { "" };
                lines.push(menu_line(&format!("{:<16} {value}{suffix}", FIELDS[id].0), focused));
            }
            if !compact {
                let hint = if self.field == 0 {
                    "Choose a field to edit it, or start with these settings."
                } else {
                    FIELDS[role.fields()[self.field - 1]].1
                };
                lines.extend([Line::default(), Line::from(format!("    {hint}")).fg(MUTED)]);
            }
        } else {
            if !compact {
                let heading = if w >= 55 { "    NO.   MODE                 PURPOSE" } else { "    NO.   MODE" };
                lines.push(Line::from(heading).fg(MUTED));
                lines.push(Line::from("─".repeat(w as usize)).fg(MUTED));
            }
            selected = if compact { self.choice } else { 3 + self.choice * 2 };
            for (i, (label, desc)) in MENU.iter().enumerate() {
                if !compact {
                    lines.push(Line::default());
                }
                let desc = if w >= 55 { *desc } else { "" };
                let text = format!("{:02}    {label:<21}{desc}", i + 1);
                lines.push(menu_line(&format!("{text:<width$}", width = w as usize - 4), i == self.choice));
            }
        }
        menu_window(f, inner, lines, selected);
        if !compact {
            rule(f, row(area, bottom), '─');
        }
        let notice = row(area, h - 3);
        if !self.error.is_empty() {
            f.render_widget(Line::from(self.error.as_str()).fg(WARN), notice);
        } else if self.setup.is_some() {
            let text = if w >= 60 {
                "Trusted networks only · Files are shared without encryption."
            } else {
                "Trusted networks only · Plaintext"
            };
            f.render_widget(Line::from(text).fg(MUTED), notice);
        }
        if !compact {
            rule(f, row(area, h - 2), '─');
        }
        let help = match (&self.editing, self.setup) {
            (Some(_), _) => "Enter save  Esc undo  ^U clear",
            (_, Some(_)) => "↑↓ move   Enter select   Esc back",
            _ if w >= 41 => "↑↓ move      enter select      q quit",
            _ => "↑↓ move   enter select   q quit",
        };
        f.render_widget(Line::from(help).centered(), row(area, h - 1));
    }

    fn key(&mut self, key: KeyEvent) -> Option<Choice> {
        self.error.clear();
        if interrupt(key) {
            return Some(Choice::Quit);
        }
        if let (Some(role), Some(text)) = (self.setup, self.editing.as_mut()) {
            match key.code {
                Esc => self.editing = None,
                Enter => {
                    self.values[role.fields()[self.field - 1]] = std::mem::take(text);
                    self.editing = None;
                }
                Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
                Char(c) if !c.is_control() && text.len() < 4096 => text.push(c),
                Backspace => {
                    text.pop();
                }
                _ => {}
            }
        } else if let Some(role) = self.setup {
            let count = role.fields().len() + 1;
            match key.code {
                Home => self.field = 0,
                Esc => self.setup = None,
                Enter if self.field == 0 => return Some(Choice::Start(role)),
                Enter => self.editing = Some(self.values[role.fields()[self.field - 1]].clone()),
                code => cycle(&mut self.field, count, code),
            }
        } else {
            match key.code {
                Char('q') | Esc => return Some(Choice::Quit),
                Enter if self.choice == 3 => return Some(Choice::Quit),
                Enter => {
                    self.setup = Some(ROLES[self.choice]);
                    self.field = 0;
                }
                code => cycle(&mut self.choice, MENU.len(), code),
            }
        }
        None
    }
}

enum Choice {
    Quit,
    Start(Role),
}

async fn session(terminal: &mut DefaultTerminal, role: Role, peer: &Peer, port: u16) -> Result<Exit> {
    if role == Role::Join {
        return peer.serve(Some(terminal)).await;
    }
    let listener = TcpListener::bind((peer.bind, port)).await.context("Cannot start tracker")?;
    let addr = listener.local_addr()?;
    let tracker = tracker::Tracker::default();
    tokio::select! {
        r=tracker.clone().run(listener)=>r.map(|_|Exit::Home),
        r=async {
            if role==Role::Host {peer.serve(Some(terminal)).await}
            else {monitor(terminal,addr,tracker).await}
        }=>r,
    }
}

async fn monitor(terminal: &mut DefaultTerminal, addr: SocketAddr, tracker: tracker::Tracker) -> Result<Exit> {
    let mut tick = interval(Duration::from_millis(50));
    let mut refresh = interval(Duration::from_secs(2));
    let mut rows = Vec::new();
    let mut offset = 0usize;
    loop {
        tokio::select! {
            _ = refresh.tick() => rows=tracker.summary().await,
            event = next_event(&mut tick) => match event? {
                Some(k) if interrupt(k) || k.code==Char('q')=>return Ok(Exit::Quit),
                Some(k) if k.code==Esc=>return Ok(Exit::Home),
                Some(k) if k.code==Up=>offset=offset.saturating_sub(1),
                Some(k) if k.code==Down=>offset+=1,
                _=>{}
            }
        }
        terminal.draw(|f| {
            let Some(area) = screen(f) else { return };
            header(f, area, "Tracker running", &addr.to_string());
            let [_, top, body, bottom] = Layout::vertical([Length(3), Length(2), Min(1), Length(1)]).areas(area);
            f.render_widget(Line::from(format!("Connected peers · {}", rows.len())).fg(ACCENT).bold(), top);
            offset = offset.min(rows.len().saturating_sub(body.height as usize));
            let mut content: Vec<_> = rows
                .iter()
                .skip(offset)
                .take(body.height as usize)
                .map(|(ip, n)| Line::from(format!("  {:<28} {n} files", ip.to_string())))
                .collect();
            if rows.is_empty() {
                content.push(Line::from("  Waiting for peers…").fg(MUTED));
            }
            f.render_widget(Paragraph::new(content), body);
            footer(f, bottom, "↑↓ scroll   Esc stop & return   q quit");
        })?;
    }
}

pub(super) async fn launch(terminal: &mut DefaultTerminal, mut initial: Option<Peer>) -> Result<()> {
    let mut home = Launcher::new(initial.as_ref());
    let mut tick = interval(Duration::from_millis(40));
    loop {
        let result = if let Some(peer) = initial.take() {
            peer.serve(Some(terminal)).await
        } else {
            terminal.draw(|f| home.draw(f))?;
            let Some(choice) = next_event(&mut tick).await?.and_then(|k| home.key(k)) else { continue };
            let Choice::Start(role) = choice else { return Ok(()) };
            match home.config(role) {
                Ok((peer, port)) => session(terminal, role, &peer, port).await,
                Err(e) => Err(e),
            }
        };
        match result {
            Ok(Exit::Quit) => return Ok(()),
            Ok(Exit::Home) => home.setup = None,
            Err(e) => home.error = format!("{e:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(app: &mut Launcher, code: KeyCode) -> Option<Choice> {
        app.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn edit_validate_and_cancel_session_settings() {
        let mut app = Launcher::new(None);
        for key in [Enter, Down, Down, Enter] {
            press(&mut app, key);
        }
        app.key(KeyEvent::new(Char('u'), KeyModifiers::CONTROL));
        press(&mut app, Char('0'));
        press(&mut app, Enter);
        assert!(app.config(Role::Host).is_err());
        press(&mut app, Enter);
        press(&mut app, Backspace);
        for c in "9090".chars() {
            press(&mut app, Char(c));
        }
        for key in [Enter, Enter, Backspace, Esc, Home] {
            press(&mut app, key);
        }
        assert!(matches!(press(&mut app, Enter), Some(Choice::Start(Role::Host))));
        assert_eq!(app.config(Role::Host).unwrap().0.tracker, "127.0.0.1:9090");
        for key in [Esc, Down, Enter] {
            press(&mut app, key);
        }
        assert!(matches!(press(&mut app, Enter), Some(Choice::Start(Role::Join))));
    }
}
