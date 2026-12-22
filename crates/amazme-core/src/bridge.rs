use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::context::DesktopContext;
use crate::harness::PromptMode;
use crate::session::{SessionId, SessionSummary};
use crate::timeline::NoticeLevel;

/// Action sent from `amazme-ctl` (or external tools) to the running desktop cockpit over local IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BridgeAction {
    Status,
    GetContext,
    ListSessions,
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    ShowDiff {
        path: Option<PathBuf>,
        patch: Option<String>,
    },
    FocusSession {
        session_id: SessionId,
    },
    SendPrompt {
        session_id: Option<SessionId>,
        message: String,
        mode: PromptMode,
    },
    Notify {
        level: NoticeLevel,
        title: String,
        body: String,
    },
}

/// Framed local IPC request envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeRequest {
    pub id: String,
    pub action: BridgeAction,
}

/// Framed local IPC response envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BridgeResponse {
    Ok {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<DesktopContext>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sessions: Option<Vec<SessionSummary>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Error {
        id: String,
        code: String,
        message: String,
    },
}
