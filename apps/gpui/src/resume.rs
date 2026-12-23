//! Persist drafts, appearance, layout and selection. Transcript rows, results
//! and service credentials are deliberately absent.
use amazme_gpui::workspace::{Book, Split};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub rail: usize,
    pub collapsed: bool,
    pub theme: usize,
    pub size: usize,
    pub terminal: usize,
    pub still: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            rail: 240,
            collapsed: false,
            theme: 0,
            size: 15,
            terminal: 13,
            still: false,
        }
    }
}
impl Preferences {
    pub fn checked(self) -> Self {
        Self {
            rail: self.rail.clamp(192, 420),
            collapsed: self.collapsed,
            theme: self.theme.min(2),
            size: self.size.clamp(12, 21),
            terminal: self.terminal.clamp(10, 24),
            still: self.still,
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    layouts: BTreeMap<String, amazme_gpui::layout::Layout>,
    #[serde(default)]
    preferences: Preferences,
    root: String,
    project: String,
    session: String,
    ratio: f32,
    drafts: BTreeMap<String, (String, (usize, usize))>,
}
pub struct Resume {
    pub layouts: BTreeMap<String, amazme_gpui::layout::Layout>,
    pub preferences: Preferences,
    path: PathBuf,
    root: String,
}
impl Resume {
    pub fn local(root: &str) -> io::Result<Self> {
        let home = std::env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?;
        let dir = PathBuf::from(home).join("Library/Application Support/AmazMe/Desktop");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        Ok(Self {
            layouts: BTreeMap::new(),
            preferences: Preferences::default(),
            path: dir.join("workspace.json"),
            root: root.to_owned(),
        })
    }
    pub fn load(&mut self, book: &mut Book, split: &mut Split) -> Option<(String, String)> {
        let saved: Saved = serde_json::from_slice(&fs::read(&self.path).ok()?).ok()?;
        if saved.root != self.root {
            return None;
        }
        self.layouts = saved
            .layouts
            .into_iter()
            .filter(|(_, v)| v.valid() && v.tabs().iter().all(|tab| !tab.temporary()))
            .collect();
        self.preferences = saved.preferences.checked();
        split.ratio = saved.ratio.clamp(0.15, 0.85);
        for (key, (text, range)) in saved.drafts {
            let page = book.pages.entry(key).or_default();
            page.draft = text;
            page.selection = range;
        }
        Some((saved.project, saved.session))
    }
    pub fn save(&self, book: &Book, split: Split) -> io::Result<()> {
        let saved = Saved {
            layouts: self.layouts.clone(),
            preferences: self.preferences,
            root: self.root.clone(),
            project: book.parent.clone(),
            session: book.active.clone(),
            ratio: split.ratio,
            drafts: book
                .pages
                .iter()
                .filter(|(_, s)| !s.draft.is_empty())
                .map(|(key, s)| (key.clone(), (s.draft.clone(), s.selection)))
                .collect(),
        };
        let bytes = serde_json::to_vec(&saved)?;
        atomic_write(&self.path, &bytes)
    }
}
fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let write = file
        .write_all(bytes)
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&temp, path));
    if write.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn malformed_preferences_cannot_break_layout() {
        let prefs = Preferences {
            rail: 240,
            collapsed: false,
            theme: 100,
            size: 0,
            terminal: usize::MAX,
            still: false,
        }
        .checked();
        assert_eq!((prefs.theme, prefs.size, prefs.terminal), (2, 12, 24));
    }
    #[test]
    fn drafts_are_private_scoped_and_removed_on_send() {
        let path = std::env::temp_dir().join(format!("amazme-draft-{}.json", std::process::id()));
        let mut local = Resume {
            layouts: BTreeMap::new(),
            preferences: Preferences::default(),
            path,
            root: "test".into(),
        };
        let mut old = Book {
            active: "session".into(),
            parent: "project".into(),
            ..Default::default()
        };
        old.edit().draft = "🙂选区".into();
        old.edit().selection = (2, 2);
        old.edit().fragment = "exclude".into();
        local.preferences = Preferences {
            rail: 240,
            collapsed: false,
            theme: 2,
            size: 18,
            terminal: 20,
            still: true,
        };
        let mut layout = amazme_gpui::layout::Layout::default();
        layout.open(amazme_gpui::layout::Tab::Settings, None, 0.4);
        local.layouts.insert(old.key(), layout.clone());
        local.save(&old, Split::default()).unwrap();
        local.layouts.clear();
        local.preferences = Preferences::default();
        assert_eq!(
            fs::metadata(&local.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut book = Book::default();
        let mut split = Split::default();
        let (_, id) = local.load(&mut book, &mut split).unwrap();
        assert!(local.preferences.still);
        assert_eq!(
            (
                local.preferences.size,
                local.preferences.theme,
                local.preferences.terminal
            ),
            (18, 2, 20)
        );
        book.active = id;
        assert_eq!(local.layouts.get(&book.key()), Some(&layout));
        assert_eq!(book.edit().selection, (2, 2));
        assert_eq!(book.edit().draft, "🙂选区");
        assert!(book.edit().fragment.is_empty());
        book.edit().draft.clear();
        local.save(&book, split).unwrap();
        assert!(!fs::read_to_string(&local.path).unwrap().contains("选区"));
        local.root = "another".into();
        assert!(local.load(&mut book, &mut split).is_none());
        fs::remove_file(local.path).unwrap();
    }
}
