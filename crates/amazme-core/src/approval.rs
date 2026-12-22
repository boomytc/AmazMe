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
    #[serde(default)]
    pub resolution: Option<ApprovalOutcome>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_approval_request_json_defaults_resolution_to_none() {
        let legacy_json = serde_json::json!({
            "id": "appr-1",
            "session_id": "sess-1",
            "tool_call_id": null,
            "kind": "shell_command",
            "title": "Run tests",
            "description": "cargo test",
            "command_or_path": "cargo test",
            "diff_preview": null,
            "options": [],
            "placeholder": null,
            "timeout_ms": null,
            "created_at": "2026-01-01T00:00:00Z"
        });
        let req: ApprovalRequest =
            serde_json::from_value(legacy_json).expect("legacy approval deserializes");
        assert_eq!(req.resolution, None);
    }
}
