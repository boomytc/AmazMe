use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;

use crate::approval::ApprovalDecision;
use crate::context::DesktopContext;
use crate::error::CoreResult;
use crate::event::HarnessEvent;
use crate::session::{SessionId, SessionSnapshot, SessionSummary, SessionTree};

/// Supported AI coding-agent harness backends.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum HarnessKind {
    Pi,
    DeepSeekHarness,
    Acp,
    ClaudeCode,
    Codex,
    Custom(String),
}

impl HarnessKind {
    pub fn display_name(&self) -> &str {
        match self {
            Self::Pi => "Pi",
            Self::DeepSeekHarness => "DeepSeek Harness",
            Self::Acp => "ACP",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Custom(name) => name.as_str(),
        }
    }
}

impl fmt::Display for HarnessKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Feature matrix declared by each harness driver so the UI adapts without hard-coding harness names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HarnessCapabilities {
    pub supports_fork: bool,
    pub supports_tree: bool,
    pub supports_steer: bool,
    pub supports_follow_up: bool,
    pub supports_thinking_level: bool,
    pub supports_approval: bool,
    pub supports_compaction: bool,
    pub supports_bash: bool,
}

/// Wire protocol used to communicate with a discovered harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessProtocol {
    PiRpc,
    DshAcp,
    Acp,
    #[default]
    Unknown,
}

/// Discovery and liveness report for a harness backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessStatus {
    pub kind: HarnessKind,
    pub available: bool,
    pub version: Option<String>,
    pub binary_path: Option<PathBuf>,
    pub endpoint: Option<String>,
    pub message: Option<String>,
}

/// Rich discovery entry for a local harness executable or endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredHarness {
    pub kind: HarnessKind,
    pub display_name: String,
    pub protocol: HarnessProtocol,
    pub available: bool,
    pub command: Option<PathBuf>,
    #[serde(default)]
    pub args: Vec<String>,
    pub version: Option<String>,
    pub endpoint: Option<String>,
    #[serde(default)]
    pub capabilities: HarnessCapabilities,
    pub note: Option<String>,
}

impl From<&DiscoveredHarness> for HarnessStatus {
    fn from(item: &DiscoveredHarness) -> Self {
        Self {
            kind: item.kind.clone(),
            available: item.available,
            version: item.version.clone(),
            binary_path: item.command.clone(),
            endpoint: item.endpoint.clone(),
            message: item.note.clone(),
        }
    }
}

/// Reasoning effort level mapped to Pi `ThinkingLevel` / DSH / ACP reasoning controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingLevel {
    Off,
    Minimal,
    Low,
    #[default]
    Medium,
    High,
    XHigh,
}

/// Prompt dispatch semantics (mirrors Pi RPC `prompt` / `steer` / `follow_up`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptMode {
    #[default]
    Normal,
    Steer,
    FollowUp,
}

/// Attachment included alongside a prompt message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PromptAttachment {
    FilePath { path: PathBuf },
    ImageBase64 { mime_type: String, data: String },
}

/// Request payload sent to [`HarnessDriver::send_prompt`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PromptRequest {
    pub message: String,
    pub mode: PromptMode,
    pub attachments: Vec<PromptAttachment>,
    pub desktop_context: Option<DesktopContext>,
}

/// Parameters for opening a new harness session.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CreateSessionRequest {
    pub workspace_path: Option<PathBuf>,
    pub parent_session_id: Option<SessionId>,
    pub provider: Option<String>,
    pub model_id: Option<String>,
    pub title: Option<String>,
}

/// Unified asynchronous adapter trait implemented by Pi RPC, DeepSeek Harness, and ACP drivers.
#[async_trait]
pub trait HarnessDriver: Send + Sync {
    fn kind(&self) -> HarnessKind;

    fn capabilities(&self) -> HarnessCapabilities;

    async fn status(&self) -> CoreResult<HarnessStatus>;

    async fn list_sessions(&self, workspace: Option<&Path>) -> CoreResult<Vec<SessionSummary>>;

    async fn create_session(&self, request: CreateSessionRequest) -> CoreResult<SessionSummary>;

    async fn load_session(&self, session_id: &SessionId) -> CoreResult<SessionSnapshot>;

    async fn send_prompt(&self, session_id: &SessionId, request: PromptRequest) -> CoreResult<()>;

    async fn abort(&self, session_id: &SessionId) -> CoreResult<()>;

    async fn respond_approval(
        &self,
        session_id: &SessionId,
        decision: ApprovalDecision,
    ) -> CoreResult<()>;

    async fn set_model(
        &self,
        session_id: &SessionId,
        provider: &str,
        model_id: &str,
    ) -> CoreResult<()>;

    async fn set_thinking_level(
        &self,
        session_id: &SessionId,
        level: ThinkingLevel,
    ) -> CoreResult<()>;

    async fn get_session_tree(&self, session_id: &SessionId) -> CoreResult<SessionTree>;

    async fn fork_session(
        &self,
        session_id: &SessionId,
        entry_id: &str,
    ) -> CoreResult<SessionSummary>;

    async fn compact_session(
        &self,
        session_id: &SessionId,
        instructions: Option<&str>,
    ) -> CoreResult<()>;

    fn subscribe(&self) -> broadcast::Receiver<HarnessEvent>;
}
