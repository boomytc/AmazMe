//! DeepSeek Harness (DSH) driver speaking ACP v1 JSON-RPC 2.0 over stdio
//! (`dsh --profile acp` or `pnpm --dir <repo> run --silent dsh --profile acp`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use amazme_core::{
    ApprovalDecision, ApprovalModePreset, CoreResult, CreateSessionRequest, HarnessCapabilities,
    HarnessDriver, HarnessEvent, HarnessKind, HarnessStatus, HistoricalSessionEntry,
    ModelCatalogEntry, PromptRequest, SessionId, SessionSnapshot, SessionSummary, SessionTree,
    ThinkingLevel,
};
use async_trait::async_trait;
use tokio::sync::broadcast;

use crate::acp::{AcpConfig, AcpDriver};
use crate::bridge::BridgeEnv;
use crate::discovery::dsh_capabilities;

/// Launch configuration for DeepSeek Harness (DSH) in ACP stdio mode.
#[derive(Debug, Clone)]
pub struct DshConfig {
    /// Local executable (`dsh`, `pnpm`, or custom test binary).
    pub binary_path: PathBuf,
    /// Arguments passed to launch DSH in ACP stdio mode (default: `["--profile", "acp"]`).
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub bridge_env: Option<BridgeEnv>,
    pub rpc_timeout: Duration,
}

impl Default for DshConfig {
    fn default() -> Self {
        Self {
            binary_path: PathBuf::from("dsh"),
            args: vec!["--profile".to_owned(), "acp".to_owned()],
            working_dir: None,
            bridge_env: None,
            rpc_timeout: Duration::from_secs(30),
        }
    }
}

/// DeepSeek Harness driver backed by real `dsh --profile acp` JSON-RPC 2.0 over stdio,
/// with honest DSH capability declarations.
pub struct DshDriver {
    acp: AcpDriver,
}

impl DshDriver {
    pub fn new(config: DshConfig) -> Self {
        let mut acp_cfg = AcpConfig::new("DeepSeek Harness", config.binary_path, config.args);
        acp_cfg.kind = HarnessKind::DeepSeekHarness;
        acp_cfg.working_dir = config.working_dir;
        acp_cfg.bridge_env = config.bridge_env;
        acp_cfg.capabilities = dsh_capabilities();
        acp_cfg.rpc_timeout = config.rpc_timeout;

        Self {
            acp: AcpDriver::new(acp_cfg),
        }
    }

    /// Update loopback bridge env injected into spawned DSH processes.
    pub fn set_bridge_env(&self, bridge_env: Option<BridgeEnv>) {
        self.acp.set_bridge_env(bridge_env);
    }

    /// Extract available `(provider, model_id, display_name)` choices reported by DSH `configOptions`.
    pub async fn available_models(&self, session_id: &SessionId) -> Vec<(String, String, String)> {
        self.acp.available_models(session_id).await
    }

    /// Close a DSH session cleanly.
    pub async fn close_session(&self, session_id: &SessionId) -> CoreResult<()> {
        self.acp.close_session(session_id).await
    }

    /// Gracefully stop the DSH child process.
    pub async fn shutdown(&self) {
        self.acp.shutdown().await;
    }
}

#[async_trait]
impl HarnessDriver for DshDriver {
    fn kind(&self) -> HarnessKind {
        HarnessKind::DeepSeekHarness
    }

    fn capabilities(&self) -> HarnessCapabilities {
        dsh_capabilities()
    }

    async fn status(&self) -> CoreResult<HarnessStatus> {
        let mut status = self.acp.status().await?;
        status.kind = HarnessKind::DeepSeekHarness;
        status.message = Some("DeepSeek Harness (dsh --profile acp stdio)".to_owned());
        Ok(status)
    }

    async fn list_sessions(&self, workspace: Option<&Path>) -> CoreResult<Vec<SessionSummary>> {
        self.acp.list_sessions(workspace).await
    }

    async fn create_session(&self, request: CreateSessionRequest) -> CoreResult<SessionSummary> {
        self.acp.create_session(request).await
    }

    async fn load_session(&self, session_id: &SessionId) -> CoreResult<SessionSnapshot> {
        self.acp.load_session(session_id).await
    }

    async fn send_prompt(&self, session_id: &SessionId, request: PromptRequest) -> CoreResult<()> {
        self.acp.send_prompt(session_id, request).await
    }

    async fn abort(&self, session_id: &SessionId) -> CoreResult<()> {
        self.acp.abort(session_id).await
    }

    async fn respond_approval(
        &self,
        session_id: &SessionId,
        decision: ApprovalDecision,
    ) -> CoreResult<()> {
        self.acp.respond_approval(session_id, decision).await
    }

    async fn set_model(
        &self,
        session_id: &SessionId,
        provider: &str,
        model_id: &str,
    ) -> CoreResult<()> {
        self.acp.set_model(session_id, provider, model_id).await
    }

    async fn set_thinking_level(
        &self,
        session_id: &SessionId,
        level: ThinkingLevel,
    ) -> CoreResult<()> {
        self.acp.set_thinking_level(session_id, level).await
    }

    async fn get_session_tree(&self, session_id: &SessionId) -> CoreResult<SessionTree> {
        self.acp.get_session_tree(session_id).await
    }

    async fn fork_session(
        &self,
        session_id: &SessionId,
        entry_id: &str,
    ) -> CoreResult<SessionSummary> {
        self.acp.fork_session(session_id, entry_id).await
    }

    async fn compact_session(
        &self,
        session_id: &SessionId,
        instructions: Option<&str>,
    ) -> CoreResult<()> {
        self.acp.compact_session(session_id, instructions).await
    }

    async fn list_models(&self) -> CoreResult<Vec<ModelCatalogEntry>> {
        self.acp.list_models().await
    }

    async fn list_historical_sessions(
        &self,
        workspace: &Path,
    ) -> CoreResult<Vec<HistoricalSessionEntry>> {
        self.acp.list_historical_sessions(workspace).await
    }

    async fn resume_session(&self, entry: &HistoricalSessionEntry) -> CoreResult<SessionSnapshot> {
        self.acp.resume_session(entry).await
    }

    async fn rename_session(&self, id: &SessionId, title: &str) -> CoreResult<()> {
        self.acp.rename_session(id, title).await
    }

    async fn set_approval_mode(&self, id: &SessionId, mode: ApprovalModePreset) -> CoreResult<()> {
        self.acp.set_approval_mode(id, mode).await
    }

    fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
        self.acp.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::discover_harnesses;
    use amazme_core::{HarnessEventKind, SessionStatus};
    use uuid::Uuid;

    #[tokio::test]
    async fn dsh_driver_executes_acp_protocol_and_honest_capabilities() {
        let script_path = std::env::temp_dir().join(format!("mock-dsh-acp-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if "method" not in msg:
        continue
    m = msg["method"]
    rid = msg.get("id")
    if m == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "protocolVersion": 1,
            "agentInfo": {"name": "deepseek-harness-acp", "version": "0.0.1"},
            "agentCapabilities": {"promptCapabilities": {"image": False}, "sessionCapabilities": {"close": {}}}
        }})
    elif m == "session/new":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "sessionId": "dsh-acp-1",
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "currentValue": "[\"deepseek\",\"deepseek-reasoner\"]",
                    "options": [
                        {"value": "[\"deepseek\",\"deepseek-reasoner\"]", "name": "DeepSeek Reasoner"},
                        {"value": "[\"deepseek\",\"deepseek-chat\"]", "name": "DeepSeek Chat"}
                    ]
                },
                {"id": "reasoning_effort", "category": "thought_level", "currentValue": "high", "options": []}
            ]
        }})
    elif m == "session/set_config_option":
        send({"jsonrpc": "2.0", "id": rid, "result": {"configOptions": []}})
    elif m == "session/prompt":
        send({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": "dsh-acp-1",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "DSH ready"}}
        }})
        send({"jsonrpc": "2.0", "id": rid, "result": {"stopReason": "end_turn"}})
    elif m == "session/close":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
"#;
        std::fs::write(&script_path, script).expect("write mock dsh script");
        let python = which::which("python3").expect("python3 available");

        let driver = DshDriver::new(DshConfig {
            binary_path: python,
            args: vec![script_path.display().to_string()],
            ..DshConfig::default()
        });

        assert_eq!(driver.kind(), HarnessKind::DeepSeekHarness);
        let caps = driver.capabilities();
        assert!(!caps.supports_fork);
        assert!(caps.supports_approval);
        assert!(caps.supports_thinking_level);

        let mut rx = driver.subscribe();
        let summary = driver
            .create_session(CreateSessionRequest {
                workspace_path: Some(std::env::temp_dir()),
                ..CreateSessionRequest::default()
            })
            .await
            .expect("dsh create_session");
        assert_eq!(summary.harness, HarnessKind::DeepSeekHarness);
        assert_eq!(summary.model_id.as_deref(), Some("deepseek-reasoner"));
        assert_eq!(summary.thinking_level, ThinkingLevel::High);

        let models = driver.available_models(&summary.id).await;
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].1, "deepseek-reasoner");

        driver
            .set_thinking_level(&summary.id, ThinkingLevel::Low)
            .await
            .expect("dsh set_thinking_level");
        driver
            .send_prompt(
                &summary.id,
                PromptRequest {
                    message: "Hello DSH".to_owned(),
                    ..PromptRequest::default()
                },
            )
            .await
            .expect("dsh send_prompt");

        let mut saw_text = false;
        let mut saw_idle = false;
        for _ in 0..10 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("dsh event")
                .expect("event ok");
            match ev.kind {
                HarnessEventKind::TextDelta { delta, .. } if delta == "DSH ready" => {
                    saw_text = true;
                }
                HarnessEventKind::SessionStateChanged(s) if s.status == SessionStatus::Idle => {
                    saw_idle = true;
                    if saw_text {
                        break;
                    }
                }
                _ => {}
            }
        }
        assert!(saw_text);
        assert!(saw_idle);

        driver.close_session(&summary.id).await.expect("close dsh");
        driver.shutdown().await;
        let _ = std::fs::remove_file(script_path);
    }

    #[tokio::test]
    async fn real_dsh_acp_handshake_if_installed() {
        let discovered = discover_harnesses();
        let Some(dsh) = discovered
            .into_iter()
            .find(|h| h.kind == HarnessKind::DeepSeekHarness && h.available)
        else {
            return;
        };
        let Some(binary_path) = dsh.command else {
            return;
        };

        let driver = DshDriver::new(DshConfig {
            binary_path,
            args: dsh.args,
            working_dir: Some(std::env::temp_dir()),
            bridge_env: None,
            rpc_timeout: Duration::from_secs(20),
        });

        let summary = driver
            .create_session(CreateSessionRequest {
                workspace_path: Some(std::env::temp_dir()),
                ..CreateSessionRequest::default()
            })
            .await
            .expect("real DSH `--profile acp` initialize + session/new handshake should succeed");
        assert!(!summary.id.as_str().is_empty());

        let status = driver.status().await.expect("real DSH status");
        assert!(status.available);
        assert!(
            status.version.is_some(),
            "DSH ACP initialize should report real agentInfo.version"
        );

        let _ = driver.close_session(&summary.id).await;
        driver.shutdown().await;
    }
}
