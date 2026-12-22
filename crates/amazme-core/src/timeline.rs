use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::approval::ApprovalRequest;
use crate::diff::DiffFile;
use crate::harness::{HarnessKind, PromptAttachment, PromptMode};
use crate::session::{ContextBudget, SessionId};

/// Broad tool category used for icon, color, and collapse defaults in the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Read,
    Edit,
    Write,
    Bash,
    Search,
    Web,
    Mcp,
    #[default]
    Other,
}

/// Execution lifecycle state of a tool invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    #[default]
    Pending,
    Running,
    AwaitingApproval,
    Completed,
    Failed,
    Cancelled,
}

/// OS-level sandbox enforcement posture reported for a tool invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxEnforcement {
    /// No OS sandbox active or harness did not report enforcement.
    #[default]
    None,
    /// Read-only filesystem sandbox (writes blocked).
    ReadOnly,
    /// Writes constrained to `writable_roots` (e.g. Seatbelt / Landlock workspace-write).
    WorkspaceWrite,
    /// Full OS-enforced isolation (filesystem and network restricted).
    FullIsolation,
    /// Custom or policy-specific sandbox enforcement described in `summary`.
    Custom,
}

/// Transparent OS sandbox audit metadata attached to a [`ToolCallState`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SandboxAuditInfo {
    pub enforcement: SandboxEnforcement,
    #[serde(default)]
    pub writable_roots: Vec<String>,
    #[serde(default)]
    pub blocked_paths: Vec<String>,
    #[serde(default)]
    pub summary: Option<String>,
}

/// Normalized representation of one tool call across Pi, DSH, and ACP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCallState {
    pub call_id: String,
    pub name: String,
    pub kind: ToolKind,
    pub status: ToolCallStatus,
    pub title: Option<String>,
    pub raw_input: serde_json::Value,
    pub output_preview: Option<String>,
    pub output_full: Option<String>,
    pub diff: Option<DiffFile>,
    #[serde(default)]
    pub sandbox: Option<SandboxAuditInfo>,
    pub is_error: bool,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<u64>,
}

/// Severity of system notices and bridge notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    #[default]
    Info,
    Warning,
    Error,
}

/// Status of a spawned subagent card in the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    #[default]
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// Discriminated timeline payload rendered in the cockpit conversation stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "entry_kind", rename_all = "snake_case")]
pub enum TimelineEntryKind {
    UserMessage {
        text: String,
        attachments: Vec<PromptAttachment>,
        mode: PromptMode,
    },
    AssistantMessage {
        text: String,
        thinking: Option<String>,
        is_streaming: bool,
        model_id: Option<String>,
        usage: Option<ContextBudget>,
    },
    ToolCall(ToolCallState),
    DiffPreview(DiffFile),
    Approval(ApprovalRequest),
    SystemNotice {
        level: NoticeLevel,
        message: String,
    },
    Compaction {
        summary: String,
        tokens_before: Option<u64>,
        tokens_after: Option<u64>,
    },
    SubagentSpawn {
        agent_id: String,
        name: String,
        harness: HarnessKind,
        status: SubagentStatus,
    },
}

/// Single ordered entry in a session timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub id: String,
    pub session_id: SessionId,
    pub parent_id: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub kind: TimelineEntryKind,
}
