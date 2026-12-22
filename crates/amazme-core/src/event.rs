use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::approval::{ApprovalOutcome, ApprovalRequest};
use crate::diff::DiffFile;
use crate::harness::HarnessKind;
use crate::session::{ContextBudget, SessionId, SessionSummary};
use crate::timeline::{TimelineEntry, ToolCallState};

/// Normalized event payload pushed from any harness driver into the cockpit state store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HarnessEventKind {
    SessionStateChanged(SessionSummary),
    TimelineAppended(TimelineEntry),
    TextDelta {
        entry_id: String,
        delta: String,
    },
    ThinkingDelta {
        entry_id: String,
        delta: String,
    },
    ToolCallStarted(ToolCallState),
    ToolCallOutputDelta {
        call_id: String,
        chunk: String,
    },
    ToolCallFinished(ToolCallState),
    DiffUpdated(DiffFile),
    ApprovalRequested(ApprovalRequest),
    ApprovalResolved {
        request_id: String,
        outcome: ApprovalOutcome,
    },
    ContextBudgetUpdated(ContextBudget),
    CompactionStarted,
    CompactionFinished {
        summary: String,
    },
    ExtensionStatus {
        key: String,
        text: Option<String>,
    },
    ExtensionWidget {
        key: String,
        lines: Option<Vec<String>>,
    },
    Error {
        code: String,
        message: String,
        recoverable: bool,
    },
    Disconnected {
        reason: String,
    },
}

/// Timestamped, harness-tagged event emitted over a driver's broadcast channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessEvent {
    pub session_id: SessionId,
    pub harness: HarnessKind,
    pub timestamp: DateTime<Utc>,
    pub kind: HarnessEventKind,
}
