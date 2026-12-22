//! Bidirectional UI <-> App command and event contract for `amazme-ui` and `amazme-app`.

use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    AppState, ApprovalDecision, BridgeAction, DesktopContext, DiffFile, HarnessEvent, HarnessKind,
    PromptRequest, SessionId, SessionTree, ThinkingLevel,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{App, Window};
use tokio::sync::mpsc::UnboundedSender;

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

    pub fn label(self) -> &'static str {
        match self {
            Self::DiffFiles => "Diff & Files",
            Self::ContextTree => "Context",
            Self::Approvals => "Approvals",
            Self::Terminal => "Terminal",
        }
    }
}

/// Selectable provider/model entry exposed in the composer model switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider: String,
    pub model_id: String,
    pub display_name: String,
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

/// Visual severity for transient cockpit toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToastLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Transient toast notification displayed in the cockpit status bar.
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
    },
    SelectSession {
        session_id: SessionId,
    },
    CloseSession {
        session_id: SessionId,
    },
    SendPrompt {
        session_id: SessionId,
        request: PromptRequest,
    },
    AbortSession {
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
    SelectWorkspace {
        path: PathBuf,
    },
    RefreshGitDiff {
        workspace_path: Option<PathBuf>,
    },
    ReadWorkspaceFile {
        path: PathBuf,
        line: Option<u32>,
    },
    ToggleTheme {
        mode: ThemeMode,
    },
    UpdateLayout {
        sidebar_width: f32,
        inspector_width: f32,
        inspector_visible: bool,
    },
    UpdateDesktopContext(DesktopContext),
    OpenExternal {
        target: String,
    },
    RefreshHarnesses,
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
    FilePreviewLoaded(FilePreview),
    /// Branching session history tree loaded for Inspector Tab 2.
    SessionTreeLoaded {
        session_id: SessionId,
        tree: SessionTree,
    },
    /// Model options available for the active session or default harness.
    AvailableModelsLoaded {
        session_id: Option<SessionId>,
        models: Vec<ModelOption>,
    },
    /// Session creation failed (allows UI to restore queued "Start & Send" drafts safely).
    SessionCreationFailed {
        harness: HarnessKind,
        message: String,
    },
    /// Transient user-facing status toast.
    ToastNotification(ToastNotification),
    /// Synchronize theme mode from persisted preferences or external trigger.
    ThemeChanged(ThemeMode),
}
