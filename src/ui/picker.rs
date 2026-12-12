use super::*;
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Picker {
    path: PathBuf,
    entries: Vec<(bool, Entry)>,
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
            let mut entries = transfer::entries(&path, true)?;
            if path.parent().is_some() {
                entries.insert(0, (false, Entry { name: "..".into(), size: 0 }));
            }
            Ok(Self { path, entries, ..Self::default() })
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
            Enter | Right => match self.entries.get(self.cursor) {
                Some((false, dir)) => self.load(self.path.join(&dir.name)),
                Some((true, file)) if self.confirm => {
                    return Pick::Share(self.path.join(&file.name), file.clone());
                }
                Some(_) => self.confirm = true,
                None => {}
            },
            _ => move_cursor(&mut self.cursor, self.entries.len(), key),
        }
        Pick::Stay
    }

    pub fn draw(&self, f: &mut Frame, share: &str) {
        let area =
            if self.confirm { popup(f, 64, 12, "Confirm sharing") } else { popup(f, 78, 23, "Share a file") };
        let [dir, body, notice, keys] =
            Layout::vertical([Length(1), Min(1), Length(1), Length(1)]).areas(area);
        f.render_widget(
            Line::from(tail(&self.path.display().to_string(), dir.width as usize)).fg(ACCENT),
            dir,
        );
        let help = if self.confirm {
            let Entry { name, size } = &self.entries[self.cursor].1;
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
                self.entries
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(body.height as usize)
                    .map(|(i, (file, entry))| {
                        let suffix = if *file { "" } else { "/" };
                        menu_line(&format!("{}{suffix}", entry.name), i == self.cursor)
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
