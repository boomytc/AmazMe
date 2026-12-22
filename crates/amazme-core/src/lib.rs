//! Shared domain types, harness traits, events, diff engine, unified client state store, and preferences persistence for AmazMe.

pub mod approval;
pub mod bridge;
pub mod context;
pub mod diff;
pub mod error;
pub mod event;
pub mod harness;
pub mod persistence;
pub mod session;
pub mod store;
pub mod timeline;

pub use approval::{ApprovalDecision, ApprovalKind, ApprovalOutcome, ApprovalRequest};
pub use bridge::{BridgeAction, BridgeRequest, BridgeResponse};
pub use context::{DesktopContext, TextSelectionRange};
pub use diff::{
    DiffFile, DiffFileStatus, DiffHunk, DiffLine, DiffLineKind, diff_texts,
    diff_texts_with_context, parse_unified_diff,
};
pub use error::{CoreError, CoreResult};
pub use event::{HarnessEvent, HarnessEventKind};
pub use harness::{
    CreateSessionRequest, DiscoveredHarness, HarnessCapabilities, HarnessDriver, HarnessKind,
    HarnessProtocol, HarnessStatus, PromptAttachment, PromptMode, PromptRequest, ThinkingLevel,
};
pub use persistence::{
    DEFAULT_INSPECTOR_WIDTH, DEFAULT_SIDEBAR_WIDTH, MAX_INSPECTOR_WIDTH, MAX_SIDEBAR_WIDTH,
    MIN_INSPECTOR_WIDTH, MIN_SIDEBAR_WIDTH, Preferences, PreferencesStore, ThemePreference,
    WorkspaceEntry, default_preferences_path,
};
pub use session::{
    ContextBudget, SessionId, SessionSnapshot, SessionStatus, SessionSummary, SessionTree,
    SessionTreeNode,
};
pub use store::{
    AppState, AppStateStore, ApprovalInbox, ApprovalInboxItem, ResolvedApproval,
    SessionErrorBanner, SessionState,
};
pub use timeline::{
    NoticeLevel, SandboxAuditInfo, SandboxEnforcement, SubagentStatus, TimelineEntry,
    TimelineEntryKind, ToolCallState, ToolCallStatus, ToolKind,
};
