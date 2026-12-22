use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::harness::HarnessKind;

pub const DEFAULT_SIDEBAR_WIDTH: f32 = 260.0;
pub const MIN_SIDEBAR_WIDTH: f32 = 180.0;
pub const MAX_SIDEBAR_WIDTH: f32 = 520.0;

pub const DEFAULT_INSPECTOR_WIDTH: f32 = 380.0;
pub const MIN_INSPECTOR_WIDTH: f32 = 260.0;
pub const MAX_INSPECTOR_WIDTH: f32 = 720.0;

/// Explicit desktop appearance preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Explicitly registered local workspace directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceEntry {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub default_harness: Option<HarnessKind>,
    #[serde(default)]
    pub last_opened_at: Option<DateTime<Utc>>,
}

impl WorkspaceEntry {
    /// Create a workspace entry with an auto-generated UUID and derived display name.
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| path.display().to_string());
        Self {
            id: Uuid::new_v4().to_string(),
            name,
            path,
            default_harness: None,
            last_opened_at: Some(Utc::now()),
        }
    }
}

/// Explicit UI and workspace preferences persisted on disk.
///
/// Intentionally stores zero personal memory, prompt history, or hidden context.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub theme_mode: ThemePreference,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default = "default_inspector_width")]
    pub inspector_width: f32,
    #[serde(default = "default_inspector_visible")]
    pub inspector_visible: bool,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceEntry>,
    #[serde(default)]
    pub default_harness: Option<HarnessKind>,
    #[serde(default)]
    pub custom_harness_paths: BTreeMap<String, PathBuf>,
}

fn default_sidebar_width() -> f32 {
    DEFAULT_SIDEBAR_WIDTH
}

fn default_inspector_width() -> f32 {
    DEFAULT_INSPECTOR_WIDTH
}

fn default_inspector_visible() -> bool {
    true
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme_mode: ThemePreference::System,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            inspector_width: DEFAULT_INSPECTOR_WIDTH,
            inspector_visible: true,
            workspaces: Vec::new(),
            default_harness: None,
            custom_harness_paths: BTreeMap::new(),
        }
    }
}

impl Preferences {
    /// Clamp numeric layout preferences into safe desktop bounds.
    pub fn sanitized(mut self) -> Self {
        self.sidebar_width = if self.sidebar_width.is_finite() {
            self.sidebar_width
                .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
        } else {
            DEFAULT_SIDEBAR_WIDTH
        };
        self.inspector_width = if self.inspector_width.is_finite() {
            self.inspector_width
                .clamp(MIN_INSPECTOR_WIDTH, MAX_INSPECTOR_WIDTH)
        } else {
            DEFAULT_INSPECTOR_WIDTH
        };
        self
    }
}

/// Resolve the default OS config path (`<config_dir>/amazme/preferences.json`).
pub fn default_preferences_path() -> CoreResult<PathBuf> {
    let base = dirs::config_dir().ok_or_else(|| {
        CoreError::InvalidArgument("unable to resolve platform configuration directory".to_owned())
    })?;
    Ok(base.join("amazme").join("preferences.json"))
}

/// Atomic file-backed persistence for [`Preferences`].
#[derive(Debug, Clone)]
pub struct PreferencesStore {
    path: PathBuf,
}

impl PreferencesStore {
    /// Open a store backed by the platform default configuration path.
    pub fn default_location() -> CoreResult<Self> {
        Ok(Self {
            path: default_preferences_path()?,
        })
    }

    /// Open a store backed by a caller-supplied path (useful for isolated tests).
    pub fn with_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Strictly load preferences; returns `Ok(Preferences::default())` when the file does not exist yet.
    pub fn load(&self) -> CoreResult<Preferences> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Preferences::default());
            }
            Err(err) => return Err(CoreError::Io(err)),
        };

        let prefs: Preferences = serde_json::from_slice(&bytes)?;
        Ok(prefs.sanitized())
    }

    /// Load preferences, logging a warning and returning [`Preferences::default`] if the file is corrupted or unreadable.
    pub fn load_or_default(&self) -> Preferences {
        match self.load() {
            Ok(prefs) => prefs,
            Err(err) => {
                tracing::warn!(
                    path = %self.path.display(),
                    error = %err,
                    "failed to load preferences; falling back to defaults"
                );
                Preferences::default()
            }
        }
    }

    /// Atomically persist preferences via same-directory temp file + `sync_all` + `rename` (`0600` on Unix).
    pub fn save(&self, prefs: &Preferences) -> CoreResult<()> {
        let parent = self.path.parent().ok_or_else(|| {
            CoreError::InvalidArgument(format!(
                "preferences path has no parent directory: {}",
                self.path.display()
            ))
        })?;
        fs::create_dir_all(parent)?;

        let sanitized = prefs.clone().sanitized();
        let payload = serde_json::to_vec_pretty(&sanitized)?;

        let file_name = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("preferences.json");
        let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

        let write_result = write_temp_file(&tmp_path, &payload);
        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        if let Err(err) = fs::rename(&tmp_path, &self.path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(CoreError::Io(err));
        }

        // Best-effort directory metadata durability on POSIX filesystems.
        #[cfg(unix)]
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }

        Ok(())
    }
}

fn write_temp_file(tmp_path: &Path, payload: &[u8]) -> CoreResult<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }

    let mut file = options.open(tmp_path)?;
    file.write_all(payload)?;
    file.sync_all()?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_prefs_path(label: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("amazme-core-prefs-{label}-{}", Uuid::new_v4()));
        let file = dir.join("preferences.json");
        (dir, file)
    }

    #[test]
    fn missing_file_loads_defaults() {
        let (dir, file) = temp_prefs_path("missing");
        let store = PreferencesStore::with_path(&file);

        let loaded = store.load().expect("missing file should yield defaults");
        assert_eq!(loaded, Preferences::default());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_save_and_reload_roundtrips_with_unix_permissions() {
        let (dir, file) = temp_prefs_path("roundtrip");
        let store = PreferencesStore::with_path(&file);

        let mut prefs = Preferences {
            theme_mode: ThemePreference::Dark,
            sidebar_width: 300.0,
            inspector_width: 420.0,
            inspector_visible: false,
            workspaces: vec![WorkspaceEntry::from_path("/tmp/demo-repo")],
            default_harness: Some(HarnessKind::Pi),
            custom_harness_paths: BTreeMap::from([(
                "pi".to_owned(),
                PathBuf::from("/usr/local/bin/pi"),
            )]),
        };

        store.save(&prefs).expect("atomic save succeeds");
        let reloaded = store.load().expect("reload succeeds");
        assert_eq!(reloaded, prefs);

        // Overwrite atomically and verify no leftover temp files.
        prefs.theme_mode = ThemePreference::Light;
        prefs.sidebar_width = 9999.0; // Should clamp to MAX_SIDEBAR_WIDTH.
        store.save(&prefs).expect("second save succeeds");

        let reloaded2 = store.load().expect("second reload succeeds");
        assert_eq!(reloaded2.theme_mode, ThemePreference::Light);
        assert_eq!(reloaded2.sidebar_width, MAX_SIDEBAR_WIDTH);

        let entries: Vec<_> = fs::read_dir(&dir)
            .expect("read temp dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&file).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_file_errors_on_strict_load_and_falls_back_on_load_or_default() {
        let (dir, file) = temp_prefs_path("corrupt");
        fs::create_dir_all(&dir).expect("create temp dir");
        fs::write(&file, b"{ not valid json !!!").expect("write corrupt json");

        let store = PreferencesStore::with_path(&file);
        assert!(matches!(store.load(), Err(CoreError::Serde(_))));
        assert_eq!(store.load_or_default(), Preferences::default());

        let _ = fs::remove_dir_all(&dir);
    }
}
