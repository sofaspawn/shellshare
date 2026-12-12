use super::*;
use std::path::PathBuf;

pub(super) struct Picker {
    path: PathBuf,
    entries: Vec<(bool, String, u64)>,
    cursor: usize,
    confirm: bool,
    loading: Option<JoinHandle<Result<Self>>>,
    error: String,
}

impl Picker {
    pub fn open() -> Self {
        let mut picker = Self::empty(PathBuf::from("."));
        picker.load(PathBuf::from("."));
        picker
    }

    fn empty(path: PathBuf) -> Self {
        Self {
            path,
            entries: vec![],
            cursor: 0,
            confirm: false,
            loading: None,
            error: String::new(),
        }
    }

    fn load(&mut self, path: PathBuf) {
        self.loading = Some(tokio::task::spawn_blocking(move || {
            let path = path.canonicalize()?;
            let mut picker = Self::empty(path.clone());
            for item in std::fs::read_dir(&path)? {
                let item = item?;
                let Some(name) = item.file_name().into_string().ok() else {
                    continue;
                };
                if name.chars().any(char::is_control) {
                    continue;
                }
                let Ok(meta) = item.metadata() else { continue };
                if meta.is_dir() || (meta.is_file() && crate::wire::valid(&name)) {
                    picker.entries.push((!meta.is_dir(), name, meta.len()));
                }
            }
            picker.entries.sort();
            if path.parent().is_some() {
                picker.entries.insert(0, (false, "..".into(), 0));
            }
            Ok(picker)
        }));
    }

    pub async fn update(&mut self) -> Result<bool> {
        if self.loading.as_ref().is_some_and(|t| t.is_finished()) {
            match self.loading.take().unwrap().await? {
                Ok(next) => *self = next,
                Err(e) => self.error = format!("Cannot read folder · {e}"),
            }
            return Ok(true);
        }
        Ok(false)
    }

    pub fn key(&mut self, key: KeyCode) -> Pick {
        use KeyCode::*;
        if key == Esc {
            if self.confirm {
                self.confirm = false;
                return Pick::Stay;
            }
            return Pick::Close;
        }
        if self.loading.is_some() {
            return Pick::Stay;
        }
        if self.confirm && key != Enter {
            return Pick::Stay;
        }
        self.error.clear();
        match key {
            Up | Char('k') => self.cursor = self.cursor.saturating_sub(1),
            Down | Char('j') => {
                self.cursor = (self.cursor + 1).min(self.entries.len().saturating_sub(1))
            }
            Home => self.cursor = 0,
            End => self.cursor = self.entries.len().saturating_sub(1),
            Backspace | Left => self.load(self.path.join("..")),
            Enter | Right => {
                if let Some((file, name, size)) = self.entries.get(self.cursor) {
                    if !file {
                        self.load(self.path.join(name))
                    } else if self.confirm {
                        return Pick::Share(
                            self.path.join(name),
                            Entry {
                                name: name.clone(),
                                size: *size,
                            },
                        );
                    } else {
                        self.confirm = true;
                    }
                }
            }
            _ => {}
        }
        Pick::Stay
    }

    pub fn draw(&self, f: &mut Frame, share: &std::path::Path) {
        let area = if self.confirm {
            popup(f, 64, 12, "Confirm sharing")
        } else {
            popup(f, 78, 23, "Share a file")
        };
        let [dir, body, notice, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        f.render_widget(
            Line::from(tail(&self.path.display().to_string(), dir.width as usize)).fg(ACCENT),
            dir,
        );
        let help = if self.confirm {
            let (_, name, size) = &self.entries[self.cursor];
            let text = format!(
                "Share {name} ({})?\n\nA copy in {} will be available to anyone who can reach this peer.",
                bytes(*size),
                share.display()
            );
            f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), body);
            "Enter share   Esc back"
        } else {
            let offset = (self.cursor + 1).saturating_sub(body.height as usize);
            let lines = if self.loading.is_some() {
                vec![Line::from("Reading folder…")]
            } else {
                self.entries
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(body.height as usize)
                    .map(|(i, (file, name, _))| {
                        let label = if *file {
                            name.clone()
                        } else {
                            format!("{name}/")
                        };
                        menu_line(&label, i == self.cursor)
                    })
                    .collect()
            };
            f.render_widget(Paragraph::new(lines), body);
            if area.width < 46 {
                "↑↓ move  Enter open  Esc back"
            } else {
                "↑↓ move   Enter select   ← parent   Esc close"
            }
        };
        f.render_widget(Line::from(self.error.as_str()).fg(WARN), notice);
        footer(f, keys, help);
    }
}

pub(super) enum Pick {
    Stay,
    Close,
    Share(PathBuf, Entry),
}
