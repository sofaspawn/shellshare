use super::*;

#[derive(Default)]
pub(super) struct Picker {
    path: PathBuf,
    folders: Vec<String>,
    files: Vec<Entry>,
    cursor: usize,
    confirm: bool,
    loading: Option<JoinHandle<Result<Self>>>,
    error: String,
}

impl Picker {
    pub fn open() -> Self {
        let mut picker = Self { path: ".".into(), ..Self::default() };
        picker.load(picker.path.clone());
        picker
    }

    fn load(&mut self, path: PathBuf) {
        self.loading = Some(tokio::task::spawn_blocking(move || {
            let path = path.canonicalize()?;
            let mut folders = Vec::new();
            let files = transfer::entries(&path, Some(&mut folders))?;
            folders.sort();
            if path.parent().is_some() {
                folders.insert(0, "..".into());
            }
            Ok(Self { path, folders, files, ..Self::default() })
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
            return if std::mem::take(&mut self.confirm) { Pick::Stay } else { Pick::Close };
        }
        if self.loading.is_some() || self.confirm && key != Enter {
            return Pick::Stay;
        }
        self.error.clear();
        match key {
            Backspace | Left => self.load(self.path.join("..")),
            Enter | Right if self.cursor < self.folders.len() => self.load(self.path.join(&self.folders[self.cursor])),
            Enter if self.confirm => {
                let file = self.files[self.cursor - self.folders.len()].clone();
                return Pick::Share(self.path.join(&file.name), file);
            }
            Enter | Right => self.confirm = !self.files.is_empty(),
            _ => move_cursor(&mut self.cursor, self.folders.len() + self.files.len(), key),
        }
        Pick::Stay
    }

    pub fn draw(&self, f: &mut Frame, share: &str) {
        let area = if self.confirm { popup(f, 64, 12, "Confirm sharing") } else { popup(f, 78, 23, "Share a file") };
        let [dir, body, notice, keys] = Layout::vertical([Length(1), Min(1), Length(1), Length(1)]).areas(area);
        f.render_widget(Line::from(tail(&self.path.display().to_string(), dir.width as usize)).fg(ACCENT), dir);
        let help = if self.confirm {
            let Entry { name, size } = &self.files[self.cursor - self.folders.len()];
            let text = format!(
                "Share {name} ({})?\n\nA copy in {} will be available to anyone who can reach this peer.",
                bytes(*size),
                share
            );
            f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), body);
            "Enter share   Esc back"
        } else {
            let offset = (self.cursor + 1).saturating_sub(body.height as usize);
            let lines = if self.loading.is_some() {
                vec![Line::from("Reading folder…")]
            } else {
                let dirs = self.folders.iter().map(|s| (s, "/"));
                let files = self.files.iter().map(|e| (&e.name, ""));
                dirs.chain(files)
                    .enumerate()
                    .skip(offset)
                    .take(body.height as usize)
                    .map(|(i, (name, suffix))| menu_line(&format!("{name}{suffix}"), i == self.cursor))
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
