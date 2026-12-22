use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::diff::DiffFile;
use crate::session::SessionId;

/// Category of user confirmation or interactive prompt requested by a harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    ToolExecution,
    FileWrite,
    ShellCommand,
    ExtensionConfirm,
    ExtensionSelect,
    ExtensionInput,
}

/// Pending approval or extension UI request awaiting a user decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    pub session_id: SessionId,
    pub tool_call_id: Option<String>,
    pub kind: ApprovalKind,
    pub title: String,
    pub description: String,
    pub command_or_path: Option<String>,
    pub diff_preview: Option<DiffFile>,
    pub options: Vec<String>,
    pub placeholder: Option<String>,
    pub timeout_ms: Option<u64>,
    pub created_at: DateTime<Utc>,
}

/// User decision returned to a harness for an [`ApprovalRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ApprovalOutcome {
    ApproveOnce,
    ApproveSession,
    Deny { reason: Option<String> },
    Select { value: String },
    Input { value: String },
    Cancel,
}

/// Correlated approval decision payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalDecision {
    pub request_id: String,
    pub outcome: ApprovalOutcome,
}
