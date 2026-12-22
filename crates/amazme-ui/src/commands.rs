//! Bidirectional UI <-> App command and event contract for `amazme-ui` and `amazme-app`.

use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    AppState, ApprovalDecision, ApprovalModePreset, BridgeAction, DesktopContext, DiffFile,
    HarnessEvent, HarnessKind, HistoricalSessionEntry, ModelCatalogEntry, Preferences,
    PromptRequest, ProviderSummary, ProviderUpdateRequest, SessionId, SessionTree, ThinkingLevel,
    WorkspaceFileItem,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{App, Window};
use tokio::sync::mpsc::UnboundedSender;

use crate::i18n::LocaleTable;

/// Channel handle through which `CockpitView` dispatches user intents to `amazme-app`.
pub type UiCommandSender = UnboundedSender<UiCommand>;

/// Shared zero-argument GPUI UI callback alias.
pub type UiCallback = Rc<dyn Fn(&mut Window, &mut App)>;
/// Owned zero-argument GPUI UI callback alias.
pub type UiBoxCallback = Box<dyn Fn(&mut Window, &mut App)>;
/// Shared single-argument GPUI UI callback alias.
pub type UiArgCallback<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;
/// Shared two-argument GPUI UI callback alias.
pub type UiArg2Callback<A, B> = Rc<dyn Fn(A, B, &mut Window, &mut App)>;
/// Shared three-argument GPUI UI callback alias.
pub type UiArg3Callback<A, B, C> = Rc<dyn Fn(A, B, C, &mut Window, &mut App)>;

/// Active tab of the 4-in-1 right-side Inspector pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InspectorTab {
    #[default]
    DiffFiles,
    ContextTree,
    Approvals,
    Terminal,
}

impl InspectorTab {
    pub const ALL: &'static [Self] = &[
        Self::DiffFiles,
        Self::ContextTree,
        Self::Approvals,
        Self::Terminal,
    ];

    pub fn label_localized(self, t: &LocaleTable) -> &'static str {
        match self {
            Self::DiffFiles => t.inspector_tab_diff,
            Self::ContextTree => t.inspector_tab_context,
            Self::Approvals => t.inspector_tab_approvals,
            Self::Terminal => t.inspector_tab_terminal,
        }
    }
}

/// Top-level section tabs in the centered 2-column Settings modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsTab {
    #[default]
    General,
    ProvidersModels,
    Harnesses,
    BridgeShortcuts,
}

impl SettingsTab {
    pub const ALL: &'static [Self] = &[
        Self::General,
        Self::ProvidersModels,
        Self::Harnesses,
        Self::BridgeShortcuts,
    ];

    pub fn label(self, t: &LocaleTable) -> &'static str {
        match self {
            Self::General => t.settings_tab_general,
            Self::ProvidersModels => t.settings_tab_providers,
            Self::Harnesses => t.settings_tab_harnesses,
            Self::BridgeShortcuts => t.settings_tab_bridge,
        }
    }
}

/// Selectable provider/model entry exposed in the composer model switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider: String,
    pub model_id: String,
    pub display_name: String,
    pub context_window: Option<u64>,
    pub supports_thinking: bool,
    pub thinking_levels: Vec<ThinkingLevel>,
}

impl ModelOption {
    pub fn new(
        provider: impl Into<String>,
        model_id: impl Into<String>,
        display_name: impl Into<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            model_id: model_id.into(),
            display_name: display_name.into(),
            context_window: None,
            supports_thinking: false,
            thinking_levels: Vec::new(),
        }
    }
}

impl From<&ModelCatalogEntry> for ModelOption {
    fn from(entry: &ModelCatalogEntry) -> Self {
        Self {
            provider: entry.provider.clone(),
            model_id: entry.model_id.clone(),
            display_name: entry.display_name.clone(),
            context_window: entry.context_window,
            supports_thinking: entry.supports_thinking,
            thinking_levels: entry.thinking_levels.clone(),
        }
    }
}

/// Workspace file preview payload rendered in Inspector Tab 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePreview {
    pub path: PathBuf,
    pub content: String,
    pub line: Option<u32>,
    pub language: Option<String>,
    pub truncated: bool,
}

/// Visual severity for transient cockpit notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToastLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Transient notification delivered via GPUI floating notification stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastNotification {
    pub id: String,
    pub level: ToastLevel,
    pub title: String,
    pub body: Option<String>,
}

/// Commands emitted from GPUI views to the asynchronous application runtime (`amazme-app`).
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    CreateSession {
        harness: HarnessKind,
        workspace_path: Option<PathBuf>,
        title: Option<String>,
        provider: Option<String>,
        model_id: Option<String>,
        thinking_level: Option<ThinkingLevel>,
    },
    SelectSession {
        session_id: SessionId,
    },
    CloseSession {
        session_id: SessionId,
    },
    RenameSession {
        session_id: SessionId,
        title: String,
    },
    TogglePinSession {
        session_id: SessionId,
    },
    ResumeHistoricalSession {
        entry: HistoricalSessionEntry,
    },
    ListHistoricalSessions {
        workspace_path: Option<PathBuf>,
    },
    SendPrompt {
        session_id: SessionId,
        request: PromptRequest,
    },
    AbortSession {
        session_id: SessionId,
    },
    DismissSessionError {
        session_id: SessionId,
    },
    ResolveApproval {
        session_id: SessionId,
        decision: ApprovalDecision,
    },
    SetModel {
        session_id: SessionId,
        provider: String,
        model_id: String,
    },
    SetThinkingLevel {
        session_id: SessionId,
        level: ThinkingLevel,
    },
    SetApprovalMode {
        session_id: SessionId,
        mode: ApprovalModePreset,
    },
    CompactSession {
        session_id: SessionId,
        instructions: Option<String>,
    },
    ForkSession {
        session_id: SessionId,
        entry_id: String,
    },
    LoadSessionTree {
        session_id: SessionId,
    },
    AddWorkspace {
        path: PathBuf,
    },
    RemoveWorkspace {
        workspace_id: String,
    },
    SelectWorkspace {
        path: PathBuf,
    },
    ListWorkspaceFiles {
        workspace_path: Option<PathBuf>,
    },
    RefreshGitDiff {
        workspace_path: Option<PathBuf>,
    },
    ReadWorkspaceFile {
        request_id: u64,
        path: PathBuf,
        line: Option<u32>,
    },
    ClearActiveFilePreview,
    ToggleTheme {
        mode: ThemeMode,
    },
    UpdateLayout {
        sidebar_width: f32,
        inspector_width: f32,
        sidebar_visible: bool,
        inspector_visible: bool,
    },
    UpdatePreferences(Box<Preferences>),
    UpdateDesktopContext(DesktopContext),
    OpenExternal {
        target: String,
    },
    RefreshHarnesses,
    RefreshProviders,
    UpdateProviderConfig(ProviderUpdateRequest),
    TestHarnessCommand {
        harness_slug: String,
        command: PathBuf,
        args: Vec<String>,
    },
    ListAvailableModels {
        harness: Option<HarnessKind>,
    },
}

/// Events pushed from `amazme-app` into `CockpitView::apply_ui_event`.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    /// Full authoritative client state snapshot produced by `AppStateStore`.
    StateUpdated(Box<AppState>),
    /// Incremental harness event applied directly onto the view's local `AppState`.
    HarnessEventReceived(Box<HarnessEvent>),
    /// Action arrived from `amazme-ctl` over the local Desktop Bridge.
    BridgeActionReceived(BridgeAction),
    /// Workspace Git diff scan completed.
    GitDiffLoaded {
        workspace_path: PathBuf,
        files: Vec<DiffFile>,
    },
    /// Workspace file content loaded for Inspector preview.
    FilePreviewLoaded {
        request_id: u64,
        preview: FilePreview,
    },
    /// Workspace file preview read failed.
    FilePreviewFailed {
        request_id: u64,
        path: PathBuf,
        message: String,
    },
    /// Branching session history tree loaded for Inspector Tab 2.
    SessionTreeLoaded {
        session_id: SessionId,
        tree: SessionTree,
    },
    /// Branching session history tree failed to load for Inspector Tab 2.
    SessionTreeFailed {
        session_id: SessionId,
        message: String,
    },
    /// Sending a prompt failed (returns the original unformatted request so UI can restore draft).
    PromptSendFailed {
        session_id: SessionId,
        request: PromptRequest,
        message: String,
    },
    /// Resuming a persisted historical session succeeded (carries both requested and effective IDs).
    SessionResumed {
        requested_id: SessionId,
        session_id: SessionId,
    },
    /// Resuming a persisted historical session failed.
    SessionResumeFailed {
        entry_id: SessionId,
        title: String,
        message: String,
    },
    /// Model options available for the active session or default harness.
    AvailableModelsLoaded {
        session_id: Option<SessionId>,
        models: Vec<ModelOption>,
    },
    /// Stateless global model catalog loaded prior to or alongside sessions.
    ModelCatalogLoaded(Vec<ModelCatalogEntry>),
    /// Sanitized provider summaries loaded for Settings > Providers & Models.
    ProvidersLoaded(Vec<ProviderSummary>),
    /// Persisted local historical sessions loaded for sidebar resumption.
    HistoricalSessionsLoaded {
        workspace_path: Option<PathBuf>,
        entries: Vec<HistoricalSessionEntry>,
    },
    /// Indexed workspace file list loaded for Inspector Files tab and `@file` mentions.
    WorkspaceFilesLoaded {
        workspace_path: PathBuf,
        files: Vec<WorkspaceFileItem>,
    },
    /// Authoritative preferences synchronized back from runtime.
    PreferencesUpdated(Box<Preferences>),
    /// Result of testing a custom harness executable from Settings > Harnesses.
    HarnessTestCompleted {
        harness_slug: String,
        ok: bool,
        message: String,
    },
    /// Session creation succeeded (explicitly clears UI starting state even when early harness
    /// events already inserted the session into local state).
    SessionCreated {
        harness: HarnessKind,
        session_id: SessionId,
    },
    /// Session creation failed (allows UI to restore queued "Start & Send" drafts safely).
    SessionCreationFailed {
        harness: HarnessKind,
        message: String,
    },
    /// Transient user-facing floating notification.
    ToastNotification(ToastNotification),
    /// Synchronize theme mode from persisted preferences or external trigger.
    ThemeChanged(ThemeMode),
}
