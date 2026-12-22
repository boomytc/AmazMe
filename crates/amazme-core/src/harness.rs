use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;

use crate::approval::ApprovalDecision;
use crate::context::DesktopContext;
use crate::error::{CoreError, CoreResult};
use crate::event::HarnessEvent;
use crate::persistence::{ApprovalModePreset, ModelSelection};
use crate::session::{
    HistoricalSessionEntry, SessionId, SessionSnapshot, SessionSummary, SessionTree,
};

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

    /// Stable lowercase harness identifier used as map keys in preferences and catalogs.
    pub fn slug(&self) -> &str {
        match self {
            Self::Pi => "pi",
            Self::DeepSeekHarness => "deepseek-harness",
            Self::Acp => "acp",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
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
    #[serde(default)]
    pub thinking_level: Option<ThinkingLevel>,
    pub title: Option<String>,
}

/// Authentication mechanism backing a model provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAuthKind {
    #[default]
    None,
    ApiKey,
    OAuth,
    EnvVar,
}

/// Non-sensitive summary of a model provider discovered or configured by a harness.
///
/// Intentionally never stores or transmits plaintext secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSummary {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub auth_kind: ProviderAuthKind,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub masked_secret: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub model_count: usize,
    #[serde(default)]
    pub source: String,
}

/// Explicit request to update provider credentials or custom endpoint settings.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProviderUpdateRequest {
    pub provider_id: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
    #[serde(default)]
    pub base_url: Option<String>,
}

impl fmt::Debug for ProviderUpdateRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderUpdateRequest")
            .field("provider_id", &self.provider_id)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("clear_api_key", &self.clear_api_key)
            .field("base_url", &self.base_url)
            .finish()
    }
}

/// Catalog metadata for a selectable model offered by a harness driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    pub provider: String,
    pub model_id: String,
    pub display_name: String,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub supports_thinking: bool,
    #[serde(default)]
    pub thinking_levels: Vec<ThinkingLevel>,
}

impl ModelCatalogEntry {
    /// Convert this catalog entry into a [`ModelSelection`] keyed by `(provider, model_id)`.
    pub fn to_selection(&self, thinking_level: Option<ThinkingLevel>) -> ModelSelection {
        ModelSelection {
            provider: self.provider.clone(),
            model_id: self.model_id.clone(),
            thinking_level,
        }
    }
}

/// Single file or directory item exposed for workspace file browsing and `@` mentions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileItem {
    pub rel_path: String,
    #[serde(default)]
    pub is_dir: bool,
    #[serde(default)]
    pub size_bytes: u64,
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

    async fn list_models(&self) -> CoreResult<Vec<ModelCatalogEntry>> {
        Ok(Vec::new())
    }

    async fn list_historical_sessions(
        &self,
        _workspace: &Path,
    ) -> CoreResult<Vec<HistoricalSessionEntry>> {
        Ok(Vec::new())
    }

    async fn resume_session(&self, _entry: &HistoricalSessionEntry) -> CoreResult<SessionSnapshot> {
        Err(CoreError::Unsupported {
            harness: self.kind().display_name().to_owned(),
            operation: "resume_session".to_owned(),
        })
    }

    async fn rename_session(&self, _id: &SessionId, _title: &str) -> CoreResult<()> {
        Err(CoreError::Unsupported {
            harness: self.kind().display_name().to_owned(),
            operation: "rename_session".to_owned(),
        })
    }

    async fn set_approval_mode(
        &self,
        _id: &SessionId,
        _mode: ApprovalModePreset,
    ) -> CoreResult<()> {
        Err(CoreError::Unsupported {
            harness: self.kind().display_name().to_owned(),
            operation: "set_approval_mode".to_owned(),
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<HarnessEvent>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    struct MinimalDriver {
        tx: broadcast::Sender<HarnessEvent>,
    }

    #[async_trait]
    impl HarnessDriver for MinimalDriver {
        fn kind(&self) -> HarnessKind {
            HarnessKind::Pi
        }

        fn capabilities(&self) -> HarnessCapabilities {
            HarnessCapabilities::default()
        }

        async fn status(&self) -> CoreResult<HarnessStatus> {
            Ok(HarnessStatus {
                kind: HarnessKind::Pi,
                available: true,
                version: None,
                binary_path: None,
                endpoint: None,
                message: None,
            })
        }

        async fn list_sessions(
            &self,
            _workspace: Option<&Path>,
        ) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }

        async fn create_session(
            &self,
            _request: CreateSessionRequest,
        ) -> CoreResult<SessionSummary> {
            Err(CoreError::Unsupported {
                harness: "Pi".to_owned(),
                operation: "create_session".to_owned(),
            })
        }

        async fn load_session(&self, _session_id: &SessionId) -> CoreResult<SessionSnapshot> {
            Err(CoreError::SessionNotFound("none".to_owned()))
        }

        async fn send_prompt(
            &self,
            _session_id: &SessionId,
            _request: PromptRequest,
        ) -> CoreResult<()> {
            Ok(())
        }

        async fn abort(&self, _session_id: &SessionId) -> CoreResult<()> {
            Ok(())
        }

        async fn respond_approval(
            &self,
            _session_id: &SessionId,
            _decision: ApprovalDecision,
        ) -> CoreResult<()> {
            Ok(())
        }

        async fn set_model(
            &self,
            _session_id: &SessionId,
            _provider: &str,
            _model_id: &str,
        ) -> CoreResult<()> {
            Ok(())
        }

        async fn set_thinking_level(
            &self,
            _session_id: &SessionId,
            _level: ThinkingLevel,
        ) -> CoreResult<()> {
            Ok(())
        }

        async fn get_session_tree(&self, _session_id: &SessionId) -> CoreResult<SessionTree> {
            Ok(SessionTree::default())
        }

        async fn fork_session(
            &self,
            _session_id: &SessionId,
            _entry_id: &str,
        ) -> CoreResult<SessionSummary> {
            Err(CoreError::Unsupported {
                harness: "Pi".to_owned(),
                operation: "fork_session".to_owned(),
            })
        }

        async fn compact_session(
            &self,
            _session_id: &SessionId,
            _instructions: Option<&str>,
        ) -> CoreResult<()> {
            Ok(())
        }

        fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
            self.tx.subscribe()
        }
    }

    #[test]
    fn provider_update_request_redacts_api_key_in_debug_output() {
        let req = ProviderUpdateRequest {
            provider_id: "anthropic".to_owned(),
            api_key: Some("sk-ant-super-secret-value".to_owned()),
            clear_api_key: false,
            base_url: Some("https://api.anthropic.com".to_owned()),
        };
        let debug_text = format!("{req:?}");
        assert!(!debug_text.contains("sk-ant-super-secret-value"));
        assert!(debug_text.contains("[REDACTED]"));
    }

    #[test]
    fn provider_model_and_workspace_file_types_roundtrip_json() {
        let provider = ProviderSummary {
            id: "deepseek".to_owned(),
            display_name: "DeepSeek".to_owned(),
            auth_kind: ProviderAuthKind::ApiKey,
            configured: true,
            masked_secret: Some("sk-****89ab".to_owned()),
            base_url: Some("https://api.deepseek.com".to_owned()),
            model_count: 2,
            source: "pi-auth".to_owned(),
        };
        let encoded = serde_json::to_string(&provider).expect("serialize provider");
        let decoded: ProviderSummary = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, provider);

        let catalog = ModelCatalogEntry {
            provider: "deepseek".to_owned(),
            model_id: "deepseek-reasoner".to_owned(),
            display_name: "DeepSeek Reasoner".to_owned(),
            context_window: Some(128_000),
            supports_thinking: true,
            thinking_levels: vec![ThinkingLevel::Low, ThinkingLevel::High],
        };
        assert_eq!(
            catalog.to_selection(Some(ThinkingLevel::High)),
            ModelSelection {
                provider: "deepseek".to_owned(),
                model_id: "deepseek-reasoner".to_owned(),
                thinking_level: Some(ThinkingLevel::High),
            }
        );

        let file_item = WorkspaceFileItem {
            rel_path: "crates/amazme-core/src/lib.rs".to_owned(),
            is_dir: false,
            size_bytes: 1024,
        };
        let file_json = serde_json::to_string(&file_item).expect("serialize file");
        let file_decoded: WorkspaceFileItem =
            serde_json::from_str(&file_json).expect("deserialize file");
        assert_eq!(file_decoded, file_item);
    }

    #[tokio::test]
    async fn harness_driver_default_methods_are_safe_and_non_breaking() {
        let (tx, _rx) = broadcast::channel(4);
        let driver = MinimalDriver { tx };

        assert!(driver.list_models().await.expect("list_models").is_empty());
        assert!(
            driver
                .list_historical_sessions(Path::new("/tmp"))
                .await
                .expect("list_historical_sessions")
                .is_empty()
        );

        let hist = HistoricalSessionEntry {
            id: SessionId::new("hist-1"),
            harness: HarnessKind::Pi,
            workspace: PathBuf::from("/tmp/repo"),
            title: "Previous chat".to_owned(),
            updated_at: Utc::now(),
            message_count: 4,
            storage_path: None,
            model_id: Some("claude-sonnet".to_owned()),
            is_subagent: false,
        };
        assert!(matches!(
            driver.resume_session(&hist).await,
            Err(CoreError::Unsupported { .. })
        ));
        assert!(matches!(
            driver.rename_session(&hist.id, "Renamed").await,
            Err(CoreError::Unsupported { .. })
        ));
        assert!(matches!(
            driver
                .set_approval_mode(&hist.id, ApprovalModePreset::AutoEdit)
                .await,
            Err(CoreError::Unsupported { .. })
        ));
    }
}
