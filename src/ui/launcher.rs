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
    fn title(self) -> &'static str {
        match self {
            Self::Host => "Host a network",
            Self::Join => "Join a network",
            Self::Tracker => "Run a tracker",
        }
    }

    fn fields(self) -> &'static [usize] {
        match self {
            Self::Host => &[0, 1, 3, 4, 5],
            Self::Join => &[2, 0, 3, 4, 5],
            Self::Tracker => &[0, 1],
        }
    }
}
const ROLES: [Role; 3] = [Role::Host, Role::Join, Role::Tracker];
const LABELS: [&str; 6] = [
    "Bind IP",
    "Tracker port",
    "Tracker address",
    "Peer port",
    "Share folder",
    "Save downloads",
];
const HINTS: [&str; 6] = [
    "127.0.0.1 stays local. For LAN use your LAN IP.",
    "Peers connect to this TCP port.",
    "Enter a host and port, e.g. 192.168.1.10:8080.",
    "Use 0 to choose an available TCP port.",
    "All supported files here will be shared.",
    "Existing files are never overwritten.",
];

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
        let mut values = [
            "127.0.0.1",
            "8080",
            "127.0.0.1:8080",
            "0",
            "files",
            "downloads",
        ]
        .map(String::from);
        if let Some(p) = peer {
            values[0] = p.bind.to_string();
            values[2] = p.tracker.clone();
            values[3] = p.port.to_string();
            values[4] = p.share.display().to_string();
            values[5] = p.downloads.display().to_string();
        }
        Self {
            choice: usize::from(peer.is_some()),
            setup: None,
            field: 0,
            editing: None,
            values,
            error: String::new(),
        }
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
            ensure!(
                !bind.is_unspecified() || role == Role::Tracker,
                "Choose a specific local IP to host"
            );
            peer.tracker = SocketAddr::new(bind, port).to_string();
        } else {
            ensure!(
                v[2].rsplit_once(':')
                    .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok_and(|p| p > 0)),
                "Enter tracker host:port"
            );
        }
        if role != Role::Tracker {
            peer.port = v[3].parse().context("Peer port must be 0–65535")?;
            ensure!(
                !v[4].is_empty() && !v[5].is_empty(),
                "Both folders are required"
            );
        }
        Ok((peer, port))
    }

    fn draw(&self, f: &mut Frame) {
        let area = f.area();
        if area.height < 9 || area.width < 34 {
            f.render_widget(
                Paragraph::new("Resize to 34×9 · Ctrl+C quit").fg(WARN),
                area,
            );
            return;
        }
        let compact = area.height < 19 || area.width < 60;
        let panel = center(area, 72, if compact { 14 } else { 19 });
        let [brand, body, notice, keys] = Layout::vertical([
            Constraint::Length(if compact { 1 } else { 3 }),
            Constraint::Min(1),
            Constraint::Length(if compact { 1 } else { 2 }),
            Constraint::Length(1),
        ])
        .areas(panel);
        f.render_widget(
            Line::from(vec![
                "  ⇄  Shellshare  ".bg(ACCENT).fg(INK).bold(),
                "   Peer-to-peer files".fg(MUTED),
            ]),
            brand,
        );
        let title = self.setup.map_or("Start a session", Role::title);
        let block = panel_block(title);
        let inner = block.inner(body);
        f.render_widget(block, body);
        let mut lines = Vec::new();
        if !compact {
            lines.push(Line::default());
        }
        let mut selected = 0;
        if let Some(role) = self.setup {
            lines.push(menu_line("Start session", self.field == 0));
            for (i, &id) in role.fields().iter().enumerate() {
                let focused = self.field == i + 1;
                let editing = focused && self.editing.is_some();
                let value = if editing {
                    self.editing.as_ref().unwrap()
                } else {
                    &self.values[id]
                };
                if focused {
                    selected = lines.len();
                }
                let suffix = if editing { "▏" } else { "" };
                let text = format!(
                    "{:<16} {}{}",
                    LABELS[id],
                    tail(value, inner.width.saturating_sub(23) as usize),
                    suffix
                );
                lines.push(menu_line(&text, focused));
            }
            if !compact {
                lines.push(Line::default());
                let hint = if self.field == 0 {
                    "Choose a field to edit it, or start with these settings."
                } else {
                    HINTS[role.fields()[self.field - 1]]
                };
                lines.push(Line::from(format!("   {hint}")).fg(MUTED));
            }
        } else {
            for (i, (label, desc)) in [
                (
                    "Host a network",
                    "Start a tracker and share files from this machine.",
                ),
                (
                    "Join a network",
                    "Connect to a tracker, browse and share files.",
                ),
                (
                    "Run a tracker",
                    "Provide discovery only, without sharing files.",
                ),
                ("Quit", ""),
            ]
            .iter()
            .enumerate()
            {
                if i == self.choice {
                    selected = lines.len();
                }
                lines.push(menu_line(label, i == self.choice));
                if !compact && !desc.is_empty() {
                    lines.push(Line::from(format!("     {desc}")).fg(MUTED));
                    lines.push(Line::default());
                }
            }
        }
        let offset = (selected + 1).saturating_sub(inner.height as usize);
        f.render_widget(Paragraph::new(lines).scroll((offset as u16, 0)), inner);
        let msg = if self.error.is_empty() {
            if self.setup.is_some() {
                if compact {
                    "Trusted networks only · Plaintext"
                } else {
                    "Trusted networks only · Files are shared without encryption."
                }
            } else {
                "Choose how to connect."
            }
        } else {
            &self.error
        };
        f.render_widget(
            Paragraph::new(msg)
                .fg(if self.error.is_empty() { MUTED } else { WARN })
                .wrap(Wrap { trim: true }),
            notice,
        );
        footer(
            f,
            keys,
            if self.editing.is_some() {
                "Enter save  Esc undo  ^U clear"
            } else if self.setup.is_some() {
                "↑↓ move   Enter select   Esc back"
            } else {
                "↑↓ move   Enter select   q quit"
            },
        );
    }

    fn key(&mut self, key: KeyEvent) -> Option<Choice> {
        use KeyCode::*;
        self.error.clear();
        if key.code == Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(Choice::Quit);
        }
        if let Some(text) = self.editing.as_mut() {
            match key.code {
                Esc => self.editing = None,
                Enter => {
                    let id = self.setup.unwrap().fields()[self.field - 1];
                    self.values[id] = self.editing.take().unwrap();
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
                Down | Tab | Char('j') => self.field = (self.field + 1) % count,
                Up | BackTab | Char('k') => self.field = (self.field + count - 1) % count,
                Home => self.field = 0,
                Esc => self.setup = None,
                Enter if self.field == 0 => return Some(Choice::Start(role)),
                Enter => self.editing = Some(self.values[role.fields()[self.field - 1]].clone()),
                _ => {}
            }
        } else {
            match key.code {
                Down | Tab | Char('j') => self.choice = (self.choice + 1) % 4,
                Up | BackTab | Char('k') => self.choice = (self.choice + 3) % 4,
                Char('q') | Esc => return Some(Choice::Quit),
                Enter if self.choice == 3 => return Some(Choice::Quit),
                Enter => {
                    self.setup = Some(ROLES[self.choice]);
                    self.field = 0;
                }
                _ => {}
            }
        }
        None
    }
}

enum Choice {
    Quit,
    Start(Role),
}

async fn session(
    terminal: &mut DefaultTerminal,
    role: Role,
    peer: &Peer,
    port: u16,
) -> Result<Exit> {
    if role == Role::Join {
        return peer.serve(Some(terminal)).await;
    }
    let listener = TcpListener::bind((peer.bind, port))
        .await
        .context("Cannot start tracker")?;
    let addr = listener.local_addr()?;
    tokio::select! {
        r=tracker::run(listener)=>r.map(|_|Exit::Home),
        r=async {
            if role==Role::Host {peer.serve(Some(terminal)).await}
            else {monitor(terminal,addr).await}
        }=>r,
    }
}

async fn monitor(terminal: &mut DefaultTerminal, addr: SocketAddr) -> Result<Exit> {
    let mut tick = interval(Duration::from_millis(50));
    let mut refresh = interval(Duration::from_secs(2));
    let mut rows = Vec::new();
    let mut offset = 0usize;
    let endpoint = if addr.ip().is_unspecified() {
        SocketAddr::new(
            if addr.is_ipv4() {
                std::net::Ipv4Addr::LOCALHOST.into()
            } else {
                std::net::Ipv6Addr::LOCALHOST.into()
            },
            addr.port(),
        )
    } else {
        addr
    }
    .to_string();
    let mut query = None;
    let mut dirty = true;
    loop {
        tokio::select! {
            _=refresh.tick(),if query.is_none()=>query=Some(Box::pin(tracker::peers(&endpoint))),
            r=async {query.as_mut().unwrap().await},if query.is_some()=>{
                query=None;
                rows=r?.into_iter().map(|p|Line::from(format!("  {:<28} {} files",p.addr.to_string(),p.files.len()))).collect();
                dirty=true;
            }
            _=tick.tick()=>{
                if event::poll(Duration::ZERO)? {
                    dirty=true;
                    if let Event::Key(k)=event::read()? && k.kind!=KeyEventKind::Release {
                        match k.code {
                            KeyCode::Esc=>return Ok(Exit::Home),
                            KeyCode::Char('q')=>return Ok(Exit::Quit),
                            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL)=>return Ok(Exit::Quit),
                            KeyCode::Up=>offset=offset.saturating_sub(1),
                            KeyCode::Down=>offset+=1,
                            _=>{}
                        }
                    }
                }
                if dirty {
                    terminal.draw(|f|{
                        let [top,body,bottom]=Layout::vertical([Constraint::Length(1),Constraint::Min(1),Constraint::Length(1)]).areas(f.area());
                        f.render_widget(Line::from(format!(" ● Tracker running   {addr}")).fg(ACCENT).bold(),top);
                        offset=offset.min(rows.len().saturating_sub(body.height.saturating_sub(2) as usize));
                        let content=if rows.is_empty(){vec![Line::from("  Waiting for peers…").fg(MUTED)]}else{rows.iter().skip(offset).take(body.height as usize).cloned().collect()};
                        f.render_widget(Paragraph::new(content).block(panel_block(&format!("Connected peers · {}",rows.len()))),body);
                        footer(f,bottom,"↑↓ scroll   Esc stop & return   q quit");
                    })?;
                    dirty=false;
                }
            }
        }
    }
}

pub(super) async fn launch(
    terminal: &mut DefaultTerminal,
    mut initial: Option<Peer>,
) -> Result<()> {
    let mut home = Launcher::new(initial.as_ref());
    let mut tick = interval(Duration::from_millis(40));
    loop {
        let result = if let Some(p) = initial.take() {
            p.serve(Some(terminal)).await
        } else {
            terminal.draw(|f| home.draw(f))?;
            let role = loop {
                tick.tick().await;
                if !event::poll(Duration::ZERO)? {
                    continue;
                }
                let ev = event::read()?;
                if let Event::Key(k) = ev
                    && k.kind != KeyEventKind::Release
                    && let Some(choice) = home.key(k)
                {
                    match choice {
                        Choice::Quit => return Ok(()),
                        Choice::Start(role) => break role,
                    }
                }
                terminal.draw(|f| home.draw(f))?;
            };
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
    use KeyCode::*;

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
        assert!(matches!(
            press(&mut app, Enter),
            Some(Choice::Start(Role::Host))
        ));
        assert_eq!(app.config(Role::Host).unwrap().0.tracker, "127.0.0.1:9090");
        for key in [Esc, Down, Enter] {
            press(&mut app, key);
        }
        assert!(matches!(
            press(&mut app, Enter),
            Some(Choice::Start(Role::Join))
        ));
    }
}
