use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::harness::{HarnessKind, ThinkingLevel};

pub const DEFAULT_SIDEBAR_WIDTH: f32 = 260.0;
pub const MIN_SIDEBAR_WIDTH: f32 = 180.0;
pub const MAX_SIDEBAR_WIDTH: f32 = 520.0;

pub const DEFAULT_INSPECTOR_WIDTH: f32 = 380.0;
pub const MIN_INSPECTOR_WIDTH: f32 = 260.0;
pub const MAX_INSPECTOR_WIDTH: f32 = 720.0;

pub const MIN_WINDOW_WIDTH: f32 = 640.0;
pub const MAX_WINDOW_WIDTH: f32 = 7680.0;
pub const MIN_WINDOW_HEIGHT: f32 = 480.0;
pub const MAX_WINDOW_HEIGHT: f32 = 4320.0;

pub const MAX_RECENT_MODELS: usize = 12;

/// Explicit desktop appearance preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Concrete UI locale resolved from [`LanguagePreference`] and optional system locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedLocale {
    ZhCn,
    #[default]
    EnUs,
}

impl ResolvedLocale {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }
}

/// Explicit UI language preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguagePreference {
    #[default]
    Auto,
    ZhCn,
    EnUs,
}

impl LanguagePreference {
    /// Resolve into a concrete UI locale using `system_locale` when set to [`Self::Auto`].
    pub fn resolve(self, system_locale: Option<&str>) -> ResolvedLocale {
        match self {
            Self::ZhCn => ResolvedLocale::ZhCn,
            Self::EnUs => ResolvedLocale::EnUs,
            Self::Auto => match system_locale {
                Some(locale) => {
                    let normalized = locale.trim().to_ascii_lowercase();
                    if normalized == "zh"
                        || normalized.starts_with("zh_")
                        || normalized.starts_with("zh-")
                    {
                        ResolvedLocale::ZhCn
                    } else {
                        ResolvedLocale::EnUs
                    }
                }
                None => ResolvedLocale::EnUs,
            },
        }
    }
}

/// Explicit approval policy preset controlling tool/file confirmation ergonomics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalModePreset {
    #[default]
    Ask,
    AutoEdit,
    ReadOnly,
    FullAuto,
}

/// Provider-qualified model selection.
///
/// Uniqueness is defined by `(provider, model_id)` so identical model IDs across distinct
/// providers never collide in MRU history, favorites, or defaults.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelSelection {
    pub provider: String,
    pub model_id: String,
    #[serde(default)]
    pub thinking_level: Option<ThinkingLevel>,
}

impl ModelSelection {
    pub fn new(provider: impl Into<String>, model_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            model_id: model_id.into(),
            thinking_level: None,
        }
    }

    pub fn with_thinking_level(mut self, thinking_level: Option<ThinkingLevel>) -> Self {
        self.thinking_level = thinking_level;
        self
    }

    /// Canonical uniqueness key `(provider, model_id)`.
    pub fn key(&self) -> (&str, &str) {
        (&self.provider, &self.model_id)
    }

    /// Returns `true` when two selections refer to the same `(provider, model_id)` pair.
    pub fn same_model(&self, other: &Self) -> bool {
        self.provider == other.provider && self.model_id == other.model_id
    }
}

/// User-configured executable, arguments, and enablement toggle for a custom harness backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomHarnessConfig {
    pub command: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl CustomHarnessConfig {
    pub fn from_command(command: impl Into<PathBuf>) -> Self {
        Self {
            command: command.into(),
            args: Vec::new(),
            enabled: true,
        }
    }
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
    #[serde(default)]
    pub language: LanguagePreference,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default = "default_true")]
    pub sidebar_visible: bool,
    #[serde(default = "default_inspector_width")]
    pub inspector_width: f32,
    #[serde(default = "default_true")]
    pub inspector_visible: bool,
    #[serde(default = "default_true")]
    pub send_on_enter: bool,
    #[serde(default)]
    pub approval_mode: ApprovalModePreset,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceEntry>,
    #[serde(default)]
    pub default_harness: Option<HarnessKind>,
    #[serde(default)]
    pub default_models: BTreeMap<String, ModelSelection>,
    #[serde(default)]
    pub favorite_models: Vec<ModelSelection>,
    #[serde(default)]
    pub recent_models: Vec<ModelSelection>,
    #[serde(default)]
    pub custom_harness_paths: BTreeMap<String, PathBuf>,
    #[serde(default)]
    pub custom_harnesses: BTreeMap<String, CustomHarnessConfig>,
    #[serde(default)]
    pub window_size: Option<(f32, f32)>,
}

fn default_sidebar_width() -> f32 {
    DEFAULT_SIDEBAR_WIDTH
}

fn default_inspector_width() -> f32 {
    DEFAULT_INSPECTOR_WIDTH
}

fn default_true() -> bool {
    true
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme_mode: ThemePreference::System,
            language: LanguagePreference::Auto,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_visible: true,
            inspector_width: DEFAULT_INSPECTOR_WIDTH,
            inspector_visible: true,
            send_on_enter: true,
            approval_mode: ApprovalModePreset::Ask,
            workspaces: Vec::new(),
            default_harness: None,
            default_models: BTreeMap::new(),
            favorite_models: Vec::new(),
            recent_models: Vec::new(),
            custom_harness_paths: BTreeMap::new(),
            custom_harnesses: BTreeMap::new(),
            window_size: None,
        }
    }
}

impl Preferences {
    /// Clamp numeric layout preferences, deduplicate model lists, and merge legacy
    /// `custom_harness_paths` entries into `custom_harnesses` without overwriting newer configs.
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
        self.window_size = self.window_size.and_then(|(w, h)| {
            if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
                Some((
                    w.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH),
                    h.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT),
                ))
            } else {
                None
            }
        });

        dedupe_model_selections(&mut self.favorite_models);
        dedupe_model_selections(&mut self.recent_models);
        self.recent_models.truncate(MAX_RECENT_MODELS);

        for (slug, path) in &self.custom_harness_paths {
            self.custom_harnesses
                .entry(slug.clone())
                .or_insert_with(|| CustomHarnessConfig::from_command(path.clone()));
        }

        self
    }

    /// Record a model selection in MRU order (deduplicated by `(provider, model_id)`, capped at [`MAX_RECENT_MODELS`]).
    pub fn record_recent_model(&mut self, sel: ModelSelection) {
        if sel.model_id.trim().is_empty() {
            return;
        }
        self.recent_models.retain(|item| !item.same_model(&sel));
        self.recent_models.insert(0, sel);
        self.recent_models.truncate(MAX_RECENT_MODELS);
    }

    /// Toggle a model selection in [`Self::favorite_models`] keyed by `(provider, model_id)`.
    ///
    /// Returns `true` if the model is now favorited, or `false` if it was removed.
    pub fn toggle_favorite_model(&mut self, sel: ModelSelection) -> bool {
        if sel.model_id.trim().is_empty() {
            return false;
        }
        if let Some(pos) = self
            .favorite_models
            .iter()
            .position(|item| item.same_model(&sel))
        {
            self.favorite_models.remove(pos);
            false
        } else {
            self.favorite_models.push(sel);
            true
        }
    }

    /// Check whether `(provider, model_id)` is currently starred as a favorite.
    pub fn is_favorite_model(&self, provider: &str, model_id: &str) -> bool {
        self.favorite_models
            .iter()
            .any(|item| item.provider == provider && item.model_id == model_id)
    }

    /// Look up the configured default model for a given harness kind.
    pub fn default_model_for(&self, harness: &HarnessKind) -> Option<&ModelSelection> {
        self.default_models.get(harness.slug())
    }

    /// Set or clear the configured default model for a given harness kind.
    pub fn set_default_model(&mut self, harness: &HarnessKind, sel: Option<ModelSelection>) {
        match sel {
            Some(selection) => {
                self.default_models
                    .insert(harness.slug().to_owned(), selection);
            }
            None => {
                self.default_models.remove(harness.slug());
            }
        }
    }

    /// Return merged custom harness configurations combining `custom_harnesses` with any legacy
    /// `custom_harness_paths` entries not yet represented in `custom_harnesses`.
    pub fn effective_custom_harnesses(&self) -> BTreeMap<String, CustomHarnessConfig> {
        let mut merged = self.custom_harnesses.clone();
        for (slug, path) in &self.custom_harness_paths {
            merged
                .entry(slug.clone())
                .or_insert_with(|| CustomHarnessConfig::from_command(path.clone()));
        }
        merged
    }
}

fn dedupe_model_selections(list: &mut Vec<ModelSelection>) {
    let mut seen: Vec<(String, String)> = Vec::with_capacity(list.len());
    list.retain(|item| {
        if item.model_id.trim().is_empty() {
            return false;
        }
        let already_seen = seen
            .iter()
            .any(|(p, m)| p == &item.provider && m == &item.model_id);
        if already_seen {
            false
        } else {
            seen.push((item.provider.clone(), item.model_id.clone()));
            true
        }
    });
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
            language: LanguagePreference::ZhCn,
            sidebar_width: 300.0,
            sidebar_visible: false,
            inspector_width: 420.0,
            inspector_visible: false,
            send_on_enter: false,
            approval_mode: ApprovalModePreset::AutoEdit,
            workspaces: vec![WorkspaceEntry::from_path("/tmp/demo-repo")],
            default_harness: Some(HarnessKind::Pi),
            default_models: BTreeMap::from([(
                "pi".to_owned(),
                ModelSelection::new("anthropic", "claude-sonnet-4")
                    .with_thinking_level(Some(ThinkingLevel::High)),
            )]),
            favorite_models: vec![ModelSelection::new("openai", "gpt-5")],
            recent_models: vec![ModelSelection::new("anthropic", "claude-sonnet-4")],
            custom_harness_paths: BTreeMap::from([(
                "pi".to_owned(),
                PathBuf::from("/usr/local/bin/pi"),
            )]),
            custom_harnesses: BTreeMap::from([(
                "pi".to_owned(),
                CustomHarnessConfig {
                    command: PathBuf::from("/usr/local/bin/pi"),
                    args: vec!["--mode".to_owned(), "rpc".to_owned()],
                    enabled: true,
                },
            )]),
            window_size: Some((1440.0, 900.0)),
        };

        store.save(&prefs).expect("atomic save succeeds");
        let reloaded = store.load().expect("reload succeeds");
        assert_eq!(reloaded, prefs);

        // Overwrite atomically and verify no leftover temp files.
        prefs.theme_mode = ThemePreference::Light;
        prefs.sidebar_width = 9999.0; // Should clamp to MAX_SIDEBAR_WIDTH.
        prefs.window_size = Some((200.0, 99999.0)); // Should clamp into desktop bounds.
        store.save(&prefs).expect("second save succeeds");

        let reloaded2 = store.load().expect("second reload succeeds");
        assert_eq!(reloaded2.theme_mode, ThemePreference::Light);
        assert_eq!(reloaded2.sidebar_width, MAX_SIDEBAR_WIDTH);
        assert_eq!(
            reloaded2.window_size,
            Some((MIN_WINDOW_WIDTH, MAX_WINDOW_HEIGHT))
        );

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
    fn language_preference_resolves_explicit_and_auto_locales() {
        assert_eq!(
            LanguagePreference::ZhCn.resolve(Some("en_US.UTF-8")),
            ResolvedLocale::ZhCn
        );
        assert_eq!(
            LanguagePreference::EnUs.resolve(Some("zh_CN.UTF-8")),
            ResolvedLocale::EnUs
        );
        assert_eq!(
            LanguagePreference::Auto.resolve(Some("zh_CN.UTF-8")),
            ResolvedLocale::ZhCn
        );
        assert_eq!(
            LanguagePreference::Auto.resolve(Some("zh-Hans-CN")),
            ResolvedLocale::ZhCn
        );
        assert_eq!(
            LanguagePreference::Auto.resolve(Some("ZH")),
            ResolvedLocale::ZhCn
        );
        assert_eq!(
            LanguagePreference::Auto.resolve(Some("en_US.UTF-8")),
            ResolvedLocale::EnUs
        );
        assert_eq!(
            LanguagePreference::Auto.resolve(Some("ja_JP")),
            ResolvedLocale::EnUs
        );
        assert_eq!(LanguagePreference::Auto.resolve(None), ResolvedLocale::EnUs);
        assert_eq!(ResolvedLocale::ZhCn.as_code(), "zh-CN");
        assert_eq!(ResolvedLocale::EnUs.as_code(), "en-US");
    }

    #[test]
    fn legacy_preferences_json_migrates_defaults_and_merges_custom_harness_paths() {
        let (dir, file) = temp_prefs_path("legacy-migration");
        fs::create_dir_all(&dir).expect("create temp dir");

        let legacy_json = serde_json::json!({
            "theme_mode": "dark",
            "sidebar_width": 270.0,
            "inspector_width": 400.0,
            "inspector_visible": true,
            "workspaces": [],
            "default_harness": { "kind": "pi" },
            "custom_harness_paths": {
                "pi": "/opt/bin/pi",
                "acp": "/opt/bin/custom-acp"
            }
        });
        fs::write(
            &file,
            serde_json::to_vec_pretty(&legacy_json).expect("serialize legacy"),
        )
        .expect("write legacy json");

        let store = PreferencesStore::with_path(&file);
        let loaded = store.load().expect("legacy json loads cleanly");
        assert_eq!(loaded.theme_mode, ThemePreference::Dark);
        assert_eq!(loaded.language, LanguagePreference::Auto);
        assert!(loaded.sidebar_visible);
        assert!(loaded.send_on_enter);
        assert_eq!(loaded.approval_mode, ApprovalModePreset::Ask);
        assert!(loaded.default_models.is_empty());
        assert!(loaded.favorite_models.is_empty());
        assert!(loaded.recent_models.is_empty());
        assert_eq!(loaded.window_size, None);

        // Legacy custom_harness_paths are preserved AND auto-merged into custom_harnesses.
        assert_eq!(
            loaded.custom_harness_paths.get("pi"),
            Some(&PathBuf::from("/opt/bin/pi"))
        );
        assert_eq!(
            loaded.custom_harnesses.get("pi"),
            Some(&CustomHarnessConfig {
                command: PathBuf::from("/opt/bin/pi"),
                args: Vec::new(),
                enabled: true,
            })
        );
        assert_eq!(
            loaded.custom_harnesses.get("acp"),
            Some(&CustomHarnessConfig {
                command: PathBuf::from("/opt/bin/custom-acp"),
                args: Vec::new(),
                enabled: true,
            })
        );

        // Explicit custom_harnesses entry takes precedence over legacy custom_harness_paths.
        let mut with_override = loaded;
        with_override.custom_harnesses.insert(
            "pi".to_owned(),
            CustomHarnessConfig {
                command: PathBuf::from("/usr/local/bin/pi-next"),
                args: vec!["--verbose".to_owned()],
                enabled: false,
            },
        );
        let sanitized = with_override.sanitized();
        let pi_cfg = sanitized.custom_harnesses.get("pi").expect("pi config");
        assert_eq!(pi_cfg.command, PathBuf::from("/usr/local/bin/pi-next"));
        assert_eq!(pi_cfg.args, vec!["--verbose".to_owned()]);
        assert!(!pi_cfg.enabled);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_and_favorite_models_key_by_provider_and_model_id_with_mru_cap() {
        let mut prefs = Preferences::default();

        // Same model_id across two providers must remain distinct.
        let openai_gpt = ModelSelection::new("openai", "gpt-4o");
        let openrouter_gpt = ModelSelection::new("openrouter", "gpt-4o");
        prefs.record_recent_model(openai_gpt.clone());
        prefs.record_recent_model(openrouter_gpt.clone());
        assert_eq!(prefs.recent_models.len(), 2);
        assert_eq!(prefs.recent_models[0].key(), ("openrouter", "gpt-4o"));
        assert_eq!(prefs.recent_models[1].key(), ("openai", "gpt-4o"));

        // Recording same (provider, model_id) with updated thinking level moves it to front without duplicating.
        prefs.record_recent_model(
            ModelSelection::new("openai", "gpt-4o").with_thinking_level(Some(ThinkingLevel::High)),
        );
        assert_eq!(prefs.recent_models.len(), 2);
        assert_eq!(prefs.recent_models[0].key(), ("openai", "gpt-4o"));
        assert_eq!(
            prefs.recent_models[0].thinking_level,
            Some(ThinkingLevel::High)
        );

        // Enforce MAX_RECENT_MODELS (12) cap.
        for i in 0..20 {
            prefs.record_recent_model(ModelSelection::new("anthropic", format!("model-{i}")));
        }
        assert_eq!(prefs.recent_models.len(), MAX_RECENT_MODELS);
        assert_eq!(prefs.recent_models[0].model_id, "model-19");
        assert_eq!(
            prefs.recent_models[MAX_RECENT_MODELS - 1].model_id,
            "model-8"
        );

        // Favorites toggle independently per (provider, model_id).
        assert!(prefs.toggle_favorite_model(openai_gpt));
        assert!(prefs.toggle_favorite_model(openrouter_gpt.clone()));
        assert!(prefs.is_favorite_model("openai", "gpt-4o"));
        assert!(prefs.is_favorite_model("openrouter", "gpt-4o"));
        assert_eq!(prefs.favorite_models.len(), 2);

        // Toggling with different thinking_level still matches the same (provider, model_id).
        assert!(!prefs.toggle_favorite_model(
            ModelSelection::new("openai", "gpt-4o").with_thinking_level(Some(ThinkingLevel::Low))
        ));
        assert!(!prefs.is_favorite_model("openai", "gpt-4o"));
        assert!(prefs.is_favorite_model("openrouter", "gpt-4o"));

        // Default model lookup/update by harness slug.
        prefs.set_default_model(&HarnessKind::DeepSeekHarness, Some(openrouter_gpt.clone()));
        assert_eq!(
            prefs.default_model_for(&HarnessKind::DeepSeekHarness),
            Some(&openrouter_gpt)
        );
        assert_eq!(
            prefs.default_models.get("deepseek-harness"),
            Some(&openrouter_gpt)
        );
        prefs.set_default_model(&HarnessKind::DeepSeekHarness, None);
        assert!(
            prefs
                .default_model_for(&HarnessKind::DeepSeekHarness)
                .is_none()
        );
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
