//! Generic Agent Client Protocol (ACP) v1 JSON-RPC 2.0 over child stdio driver.
//!
//! Implements:
//! - `initialize` handshake (protocolVersion 1, agentCapabilities negotiation)
//! - `session/new`, `session/prompt`, `session/cancel`, `session/set_config_option`, `session/close`
//! - Server -> Client `session/update` streaming (`agent_message_chunk`, `agent_thought_chunk`,
//!   `tool_call`, `tool_call_update`, `plan`, `usage_update`, `config_option_update`,
//!   and compaction updates)
//! - Reverse Server -> Client `session/request_permission` bridged to AmazMe `ApprovalRequest`
//! - Independent stderr drain and reliable child process teardown on Drop/shutdown.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use amazme_core::diff::diff_texts;
use amazme_core::{
    ApprovalDecision, ApprovalKind, ApprovalModePreset, ApprovalOutcome, ApprovalRequest,
    ContextBudget, CoreError, CoreResult, CreateSessionRequest, DiffFile, HarnessCapabilities,
    HarnessDriver, HarnessEvent, HarnessEventKind, HarnessKind, HarnessStatus,
    HistoricalSessionEntry, ModelCatalogEntry, NoticeLevel, PromptAttachment, PromptRequest,
    SandboxAuditInfo, SandboxEnforcement, SessionId, SessionSnapshot, SessionStatus,
    SessionSummary, SessionTree, ThinkingLevel, TimelineEntry, TimelineEntryKind, ToolCallState,
    ToolCallStatus, ToolKind,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::bridge::{BridgeEnv, format_explicit_desktop_context};
use crate::discovery::acp_capabilities;
use crate::git::current_branch;
use crate::pi_rpc::{
    build_tool_title, infer_tool_kind, pi_to_thinking_level, thinking_level_to_pi, truncate_preview,
};
use crate::providers::parse_thinking_level_strict;

const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const EVENT_CHANNEL_CAPACITY: usize = 512;

/// Configuration for launching an ACP-compatible coding agent executable.
#[derive(Debug, Clone)]
pub struct AcpConfig {
    pub name: String,
    pub kind: HarnessKind,
    pub binary_path: PathBuf,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub bridge_env: Option<BridgeEnv>,
    pub capabilities: HarnessCapabilities,
    pub rpc_timeout: Duration,
}

impl AcpConfig {
    /// Construct a standard ACP stdio configuration with honest default capabilities.
    pub fn new(
        name: impl Into<String>,
        binary_path: impl Into<PathBuf>,
        args: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            kind: HarnessKind::Acp,
            binary_path: binary_path.into(),
            args,
            working_dir: None,
            bridge_env: None,
            capabilities: acp_capabilities(),
            rpc_timeout: DEFAULT_RPC_TIMEOUT,
        }
    }
}

#[derive(Debug)]
struct JsonRpcResponse {
    result: Option<Value>,
    error: Option<Value>,
}

#[derive(Debug, Clone)]
struct AcpPermissionOption {
    option_id: String,
    name: String,
    kind: String,
}

#[derive(Debug, Clone)]
struct PendingPermission {
    rpc_id: Value,
    options: Vec<AcpPermissionOption>,
}

#[derive(Debug, Clone)]
struct AcpModeOption {
    id: String,
    name: String,
}

#[derive(Debug, Clone)]
struct AcpSessionRecord {
    summary: SessionSummary,
    timeline: Vec<TimelineEntry>,
    active_tools: HashMap<String, ToolCallState>,
    active_assistant_entry: Option<String>,
    config_options: Vec<Value>,
    available_modes: Vec<AcpModeOption>,
}

struct AcpConnection {
    harness_kind: HarnessKind,
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    pending_rpc: Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>,
    pending_permissions: Mutex<HashMap<String, PendingPermission>>,
    sessions: RwLock<HashMap<SessionId, AcpSessionRecord>>,
    supports_image_prompts: AtomicBool,
    supports_session_close: AtomicBool,
    supports_session_list: AtomicBool,
    supports_session_resume: AtomicBool,
    supports_session_load: AtomicBool,
    agent_version: RwLock<Option<String>>,
    next_req_id: AtomicU64,
    closed: AtomicBool,
    reader_task: Mutex<Option<JoinHandle<()>>>,
    stderr_task: Mutex<Option<JoinHandle<()>>>,
}

impl AcpConnection {
    async fn send_json(&self, value: &Value) -> CoreResult<()> {
        let mut line = serde_json::to_string(value)?;
        line.push('\n');
        let mut guard = self.stdin.lock().await;
        let stdin = guard
            .as_mut()
            .ok_or_else(|| CoreError::Transport("acp stdio connection is closed".to_owned()))?;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| CoreError::Transport(format!("failed writing to acp stdin: {e}")))?;
        stdin
            .flush()
            .await
            .map_err(|e| CoreError::Transport(format!("failed flushing acp stdin: {e}")))?;
        Ok(())
    }

    async fn send_request_raw(
        &self,
        method: &str,
        params: Value,
    ) -> CoreResult<(u64, oneshot::Receiver<JsonRpcResponse>)> {
        let id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending_rpc.lock().insert(id, tx);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        if let Err(err) = self.send_json(&payload).await {
            self.pending_rpc.lock().remove(&id);
            return Err(err);
        }
        Ok((id, rx))
    }

    async fn call_rpc(&self, method: &str, params: Value, timeout: Duration) -> CoreResult<Value> {
        let (id, rx) = self.send_request_raw(method, params).await?;
        let resp = tokio::time::timeout(timeout, rx)
            .await
            .map_err(|_| {
                self.pending_rpc.lock().remove(&id);
                CoreError::Transport(format!(
                    "acp method `{method}` timed out after {}ms",
                    timeout.as_millis()
                ))
            })?
            .map_err(|_| {
                CoreError::Transport(format!("acp agent exited before responding to `{method}`"))
            })?;

        if let Some(err) = resp.error {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown ACP JSON-RPC error");
            return Err(CoreError::Protocol(format!("{method}: {msg}")));
        }

        Ok(resp.result.unwrap_or(Value::Null))
    }

    async fn send_notification(&self, method: &str, params: Value) -> CoreResult<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.send_json(&payload).await
    }

    async fn send_response(&self, id: Value, result: Value) -> CoreResult<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        });
        self.send_json(&payload).await
    }

    async fn send_error_response(&self, id: Value, code: i64, message: &str) -> CoreResult<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message,
            },
        });
        self.send_json(&payload).await
    }

    fn shutdown_sync(&self) {
        self.closed.store(true, Ordering::Relaxed);
        if let Some(task) = self.reader_task.lock().take() {
            task.abort();
        }
        if let Some(task) = self.stderr_task.lock().take() {
            task.abort();
        }
        if let Ok(mut guard) = self.stdin.try_lock() {
            drop(guard.take());
        }
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.start_kill();
            let _ = child.try_wait();
        }
    }
}

impl Drop for AcpConnection {
    fn drop(&mut self) {
        self.shutdown_sync();
    }
}

/// Standard ACP v1 JSON-RPC 2.0 stdio client implementing [`HarnessDriver`].
pub struct AcpDriver {
    config: RwLock<AcpConfig>,
    connection: tokio::sync::Mutex<Option<Arc<AcpConnection>>>,
    events: broadcast::Sender<HarnessEvent>,
}

impl AcpDriver {
    pub fn new(config: AcpConfig) -> Self {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            config: RwLock::new(config),
            connection: tokio::sync::Mutex::new(None),
            events,
        }
    }

    /// Update the loopback bridge environment injected when the ACP child process spawns.
    pub fn set_bridge_env(&self, bridge_env: Option<BridgeEnv>) {
        self.config.write().bridge_env = bridge_env;
    }

    /// Extract available `(provider, model_id, display_name)` choices reported in `configOptions`.
    pub async fn available_models(&self, session_id: &SessionId) -> Vec<(String, String, String)> {
        let Some(conn) = self.connection.lock().await.clone() else {
            return Vec::new();
        };
        let sessions = conn.sessions.read();
        let Some(rec) = sessions.get(session_id) else {
            return Vec::new();
        };
        extract_available_models(&rec.config_options)
    }

    /// Close one session (sending `session/close` if supported) or tear down the connection.
    pub async fn close_session(&self, session_id: &SessionId) -> CoreResult<()> {
        let conn = {
            let guard = self.connection.lock().await;
            guard.clone()
        };
        let Some(conn) = conn else {
            return Err(CoreError::SessionNotFound(session_id.to_string()));
        };

        if conn.supports_session_close.load(Ordering::Relaxed) {
            let timeout = self.config.read().rpc_timeout;
            let _ = conn
                .call_rpc(
                    "session/close",
                    json!({ "sessionId": session_id.as_str() }),
                    timeout,
                )
                .await;
        }
        conn.sessions.write().remove(session_id);
        Ok(())
    }

    /// Gracefully shut down the underlying ACP child process and drain resources.
    pub async fn shutdown(&self) {
        let conn = self.connection.lock().await.take();
        if let Some(conn) = conn {
            {
                let mut stdin_guard = conn.stdin.lock().await;
                drop(stdin_guard.take());
            }
            let child_opt = conn.child.lock().take();
            if let Some(mut child) = child_opt
                && tokio::time::timeout(Duration::from_millis(600), child.wait())
                    .await
                    .is_err()
            {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            conn.shutdown_sync();
        }
    }

    async fn ensure_connection(&self, cwd: Option<&Path>) -> CoreResult<Arc<AcpConnection>> {
        let mut guard = self.connection.lock().await;
        if let Some(existing) = guard.as_ref()
            && !existing.closed.load(Ordering::Relaxed)
        {
            return Ok(Arc::clone(existing));
        }

        let cfg = self.config.read().clone();
        let spawn_dir = cwd
            .map(Path::to_path_buf)
            .or_else(|| cfg.working_dir.clone());

        let mut cmd = Command::new(&cfg.binary_path);
        cmd.args(&cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(dir) = &spawn_dir {
            cmd.current_dir(dir);
        }
        if let Some(bridge_env) = &cfg.bridge_env {
            bridge_env.apply_to_command(&mut cmd);
        }

        let mut child = cmd.spawn().map_err(|err| CoreError::HarnessUnavailable {
            harness: cfg.name.clone(),
            reason: format!("failed to spawn `{}`: {err}", cfg.binary_path.display()),
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::Transport("failed to capture acp stdin".to_owned()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::Transport("failed to capture acp stdout".to_owned()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| CoreError::Transport("failed to capture acp stderr".to_owned()))?;

        let conn = Arc::new(AcpConnection {
            harness_kind: cfg.kind.clone(),
            stdin: tokio::sync::Mutex::new(Some(stdin)),
            child: Mutex::new(Some(child)),
            pending_rpc: Mutex::new(HashMap::new()),
            pending_permissions: Mutex::new(HashMap::new()),
            sessions: RwLock::new(HashMap::new()),
            supports_image_prompts: AtomicBool::new(false),
            supports_session_close: AtomicBool::new(false),
            supports_session_list: AtomicBool::new(false),
            supports_session_resume: AtomicBool::new(false),
            supports_session_load: AtomicBool::new(false),
            agent_version: RwLock::new(None),
            next_req_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            reader_task: Mutex::new(None),
            stderr_task: Mutex::new(None),
        });

        // Independent stderr drain to prevent pipe buffer deadlocks.
        let agent_label = cfg.name.clone();
        let stderr_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                tracing::debug!(agent = %agent_label, "acp stderr: {}", line.trim_end());
                line.clear();
            }
        });
        *conn.stderr_task.lock() = Some(stderr_task);

        // JSON-RPC 2.0 NDJSON stdout reader loop.
        let reader_conn = Arc::clone(&conn);
        let events_tx = self.events.clone();
        let reader_task = tokio::spawn(async move {
            run_acp_stdout_loop(reader_conn, stdout, events_tx).await;
        });
        *conn.reader_task.lock() = Some(reader_task);

        // Perform ACP v1 `initialize` handshake.
        let init_result = match conn
            .call_rpc(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                    "clientInfo": {
                        "name": "amazme",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
                cfg.rpc_timeout,
            )
            .await
        {
            Ok(res) => res,
            Err(err) => {
                conn.shutdown_sync();
                return Err(err);
            }
        };

        if let Some(version) = init_result
            .get("agentInfo")
            .and_then(|info| info.get("version"))
            .and_then(Value::as_str)
        {
            *conn.agent_version.write() = Some(version.to_owned());
        }
        if let Some(caps) = init_result.get("agentCapabilities") {
            let image_ok = caps
                .get("promptCapabilities")
                .and_then(|p| p.get("image"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            conn.supports_image_prompts
                .store(image_ok, Ordering::Relaxed);

            let close_ok = caps
                .get("sessionCapabilities")
                .and_then(|s| s.get("close"))
                .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false));
            conn.supports_session_close
                .store(close_ok, Ordering::Relaxed);

            let list_ok = caps
                .get("sessionCapabilities")
                .and_then(|s| s.get("list"))
                .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false));
            conn.supports_session_list.store(list_ok, Ordering::Relaxed);

            let resume_ok = caps
                .get("sessionCapabilities")
                .and_then(|s| s.get("resume"))
                .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false));
            conn.supports_session_resume
                .store(resume_ok, Ordering::Relaxed);

            let load_ok = caps
                .get("loadSession")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            conn.supports_session_load.store(load_ok, Ordering::Relaxed);
        }

        *guard = Some(Arc::clone(&conn));
        Ok(conn)
    }

    async fn require_connection(&self) -> CoreResult<Arc<AcpConnection>> {
        self.connection
            .lock()
            .await
            .as_ref()
            .filter(|c| !c.closed.load(Ordering::Relaxed))
            .cloned()
            .ok_or_else(|| CoreError::Transport("acp agent is not connected".to_owned()))
    }
}

impl Drop for AcpDriver {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.connection.try_lock()
            && let Some(conn) = guard.take()
        {
            conn.shutdown_sync();
        }
    }
}

#[async_trait]
impl HarnessDriver for AcpDriver {
    fn kind(&self) -> HarnessKind {
        self.config.read().kind.clone()
    }

    fn capabilities(&self) -> HarnessCapabilities {
        self.config.read().capabilities
    }

    async fn status(&self) -> CoreResult<HarnessStatus> {
        let cfg = self.config.read().clone();
        let resolved = if cfg.binary_path.is_file() {
            Some(cfg.binary_path)
        } else {
            which::which(&cfg.binary_path).ok()
        };
        let version = self
            .connection
            .lock()
            .await
            .as_ref()
            .and_then(|c| c.agent_version.read().clone());

        Ok(HarnessStatus {
            kind: cfg.kind,
            available: resolved.is_some(),
            version,
            binary_path: resolved,
            endpoint: None,
            message: Some(format!("ACP v1 JSON-RPC stdio ({})", cfg.name)),
        })
    }

    async fn list_sessions(&self, workspace: Option<&Path>) -> CoreResult<Vec<SessionSummary>> {
        let Some(conn) = self.connection.lock().await.clone() else {
            return Ok(Vec::new());
        };
        let mut out: Vec<SessionSummary> = conn
            .sessions
            .read()
            .values()
            .map(|r| r.summary.clone())
            .filter(|s| match workspace {
                Some(ws) => s.workspace_path.as_deref() == Some(ws),
                None => true,
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        Ok(out)
    }

    async fn create_session(&self, request: CreateSessionRequest) -> CoreResult<SessionSummary> {
        let cfg = self.config.read().clone();
        let raw_cwd = request
            .workspace_path
            .clone()
            .or_else(|| cfg.working_dir.clone())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir()));
        let abs_cwd = std::fs::canonicalize(&raw_cwd).unwrap_or(raw_cwd);

        let conn = self.ensure_connection(Some(&abs_cwd)).await?;
        let result = conn
            .call_rpc(
                "session/new",
                json!({
                    "cwd": abs_cwd.display().to_string(),
                    "mcpServers": [],
                }),
                cfg.rpc_timeout,
            )
            .await?;

        let raw_session_id = result
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                CoreError::Protocol("acp session/new response missing sessionId".to_owned())
            })?;
        let session_id = SessionId::new(raw_session_id);
        let config_options = result
            .get("configOptions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let (detected_provider, detected_model, detected_thinking) =
            extract_config_option_state(&config_options);
        let supported_thinking_levels = extract_supported_thinking_levels(&config_options);
        let (available_modes, current_mode_id) = extract_acp_modes(&result);
        let detected_approval_mode = extract_approval_mode_from_options(&config_options)
            .or_else(|| {
                current_mode_id
                    .as_deref()
                    .and_then(parse_approval_mode_preset)
            })
            .unwrap_or_default();
        let git_branch = current_branch(&abs_cwd).await.unwrap_or(None);
        let now = Utc::now();
        let summary = SessionSummary {
            id: session_id.clone(),
            harness: cfg.kind.clone(),
            title: request
                .title
                .clone()
                .unwrap_or_else(|| format!("{} Session", cfg.name)),
            workspace_path: Some(abs_cwd),
            git_branch,
            provider: detected_provider,
            model_id: detected_model,
            thinking_level: detected_thinking.unwrap_or(ThinkingLevel::Medium),
            status: SessionStatus::Idle,
            message_count: 0,
            pending_message_count: 0,
            pending_approval_count: 0,
            context_budget: None,
            parent_session_id: request.parent_session_id,
            created_at: now,
            updated_at: now,
            is_pinned: false,
            has_unread: false,
            approval_mode: detected_approval_mode,
            supported_thinking_levels,
        };

        conn.sessions.write().insert(
            session_id.clone(),
            AcpSessionRecord {
                summary: summary.clone(),
                timeline: Vec::new(),
                active_tools: HashMap::new(),
                active_assistant_entry: None,
                config_options,
                available_modes,
            },
        );

        let _ = self.events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: cfg.kind,
            timestamp: now,
            kind: HarnessEventKind::SessionStateChanged(summary.clone()),
        });

        if let (Some(provider), Some(model_id)) = (&request.provider, &request.model_id) {
            let _ = self.set_model(&session_id, provider, model_id).await;
        }
        if let Some(level) = request.thinking_level {
            let _ = self.set_thinking_level(&session_id, level).await;
        }

        Ok(conn
            .sessions
            .read()
            .get(&session_id)
            .map(|r| r.summary.clone())
            .unwrap_or(summary))
    }

    async fn load_session(&self, session_id: &SessionId) -> CoreResult<SessionSnapshot> {
        let conn = self.require_connection().await?;
        let sessions = conn.sessions.read();
        let record = sessions
            .get(session_id)
            .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;
        Ok(SessionSnapshot {
            summary: record.summary.clone(),
            entries: record.timeline.clone(),
            active_leaf_id: None,
        })
    }

    async fn send_prompt(&self, session_id: &SessionId, request: PromptRequest) -> CoreResult<()> {
        let conn = self.require_connection().await?;
        if !conn.sessions.read().contains_key(session_id) {
            return Err(CoreError::SessionNotFound(session_id.to_string()));
        }

        let mut prompt_blocks = Vec::new();
        let mut combined_text = String::new();
        if let Some(ctx) = &request.desktop_context {
            let formatted = format_explicit_desktop_context(ctx);
            if !formatted.is_empty() {
                combined_text.push_str(&formatted);
                combined_text.push_str("\n\n");
            }
        }
        combined_text.push_str(&request.message);
        if !combined_text.is_empty() {
            prompt_blocks.push(json!({
                "type": "text",
                "text": combined_text,
            }));
        }

        let image_supported = conn.supports_image_prompts.load(Ordering::Relaxed);
        for attachment in &request.attachments {
            match attachment {
                PromptAttachment::FilePath { path } => {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                    prompt_blocks.push(json!({
                        "type": "resource_link",
                        "name": name,
                        "uri": path_to_file_uri(path),
                    }));
                }
                PromptAttachment::ImageBase64 { mime_type, data } => {
                    if image_supported {
                        prompt_blocks.push(json!({
                            "type": "image",
                            "mimeType": mime_type,
                            "data": data,
                        }));
                    } else {
                        return Err(CoreError::Unsupported {
                            harness: conn.harness_kind.display_name().to_owned(),
                            operation: "image prompt attachments".to_owned(),
                        });
                    }
                }
            }
        }

        let user_entry = TimelineEntry {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.clone(),
            parent_id: None,
            timestamp: Utc::now(),
            kind: TimelineEntryKind::UserMessage {
                text: request.message,
                attachments: request.attachments,
                mode: request.mode,
            },
        };

        let updated_summary = {
            let mut sessions = conn.sessions.write();
            let rec = sessions
                .get_mut(session_id)
                .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;
            rec.timeline.push(user_entry.clone());
            rec.summary.message_count += 1;
            rec.summary.status = SessionStatus::Streaming;
            rec.summary.updated_at = Utc::now();
            rec.summary.clone()
        };

        let _ = self.events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: conn.harness_kind.clone(),
            timestamp: Utc::now(),
            kind: HarnessEventKind::TimelineAppended(user_entry),
        });
        let _ = self.events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: conn.harness_kind.clone(),
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(updated_summary),
        });

        // Dispatch `session/prompt` and await its terminal StopReason in a background task
        // so reverse `session/request_permission` and `session/cancel` never deadlock.
        let (_req_id, rx) = conn
            .send_request_raw(
                "session/prompt",
                json!({
                    "sessionId": session_id.as_str(),
                    "prompt": prompt_blocks,
                }),
            )
            .await?;

        let watch_conn = Arc::clone(&conn);
        let watch_sid = session_id.clone();
        let watch_events = self.events.clone();
        tokio::spawn(async move {
            match rx.await {
                Ok(resp) => {
                    if let Some(err) = resp.error {
                        finalize_acp_assistant_entry(&watch_conn, &watch_events, &watch_sid);
                        let msg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("ACP prompt failed")
                            .to_owned();
                        set_acp_session_status(
                            &watch_conn,
                            &watch_events,
                            &watch_sid,
                            SessionStatus::Error,
                        );
                        let _ = watch_events.send(HarnessEvent {
                            session_id: watch_sid,
                            harness: watch_conn.harness_kind.clone(),
                            timestamp: Utc::now(),
                            kind: HarnessEventKind::Error {
                                code: "acp_prompt_error".to_owned(),
                                message: msg,
                                recoverable: true,
                            },
                        });
                    } else {
                        finalize_acp_assistant_entry(&watch_conn, &watch_events, &watch_sid);
                        set_acp_session_status(
                            &watch_conn,
                            &watch_events,
                            &watch_sid,
                            SessionStatus::Idle,
                        );
                    }
                }
                Err(_) => {
                    finalize_acp_assistant_entry(&watch_conn, &watch_events, &watch_sid);
                    set_acp_session_status(
                        &watch_conn,
                        &watch_events,
                        &watch_sid,
                        SessionStatus::Disconnected,
                    );
                }
            }
        });

        Ok(())
    }

    async fn abort(&self, session_id: &SessionId) -> CoreResult<()> {
        let conn = self.require_connection().await?;
        if !conn.sessions.read().contains_key(session_id) {
            return Err(CoreError::SessionNotFound(session_id.to_string()));
        }
        conn.send_notification(
            "session/cancel",
            json!({ "sessionId": session_id.as_str() }),
        )
        .await
    }

    async fn respond_approval(
        &self,
        session_id: &SessionId,
        decision: ApprovalDecision,
    ) -> CoreResult<()> {
        let conn = self.require_connection().await?;
        let pending = conn
            .pending_permissions
            .lock()
            .remove(&decision.request_id)
            .ok_or_else(|| {
                CoreError::InvalidArgument(format!(
                    "no pending ACP permission request `{}`",
                    decision.request_id
                ))
            })?;

        let outcome_json = match &decision.outcome {
            ApprovalOutcome::Cancel => json!({ "outcome": "cancelled" }),
            ApprovalOutcome::ApproveOnce => {
                match pick_permission_option(&pending.options, &["allow_once", "allow_always"]) {
                    Some(opt) => json!({ "outcome": "selected", "optionId": opt }),
                    None if pending.options.is_empty() => {
                        json!({ "outcome": "selected", "optionId": "allow-once" })
                    }
                    None => json!({ "outcome": "cancelled" }),
                }
            }
            ApprovalOutcome::ApproveSession => {
                match pick_permission_option(&pending.options, &["allow_always", "allow_once"]) {
                    Some(opt) => json!({ "outcome": "selected", "optionId": opt }),
                    None if pending.options.is_empty() => {
                        json!({ "outcome": "selected", "optionId": "allow-once" })
                    }
                    None => json!({ "outcome": "cancelled" }),
                }
            }
            ApprovalOutcome::Deny { .. } => {
                match pick_permission_option(&pending.options, &["reject_once", "reject_always"]) {
                    Some(opt) => json!({ "outcome": "selected", "optionId": opt }),
                    // SECURITY: never fall back to an allow option when denying!
                    None => json!({ "outcome": "cancelled" }),
                }
            }
            ApprovalOutcome::Select { value } | ApprovalOutcome::Input { value } => {
                let opt = pending
                    .options
                    .iter()
                    .find(|o| o.option_id == *value || o.name == *value)
                    .map(|o| o.option_id.clone())
                    .unwrap_or_else(|| value.clone());
                json!({ "outcome": "selected", "optionId": opt })
            }
        };

        conn.send_response(pending.rpc_id, json!({ "outcome": outcome_json }))
            .await?;

        let updated = {
            let mut sessions = conn.sessions.write();
            sessions.get_mut(session_id).map(|rec| {
                rec.summary.pending_approval_count =
                    rec.summary.pending_approval_count.saturating_sub(1);
                if rec.summary.pending_approval_count == 0
                    && rec.summary.status == SessionStatus::AwaitingApproval
                {
                    rec.summary.status = SessionStatus::Streaming;
                }
                rec.summary.updated_at = Utc::now();
                rec.summary.clone()
            })
        };

        let now = Utc::now();
        let _ = self.events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: conn.harness_kind.clone(),
            timestamp: now,
            kind: HarnessEventKind::ApprovalResolved {
                request_id: decision.request_id,
                outcome: decision.outcome,
            },
        });
        if let Some(summary) = updated {
            let _ = self.events.send(HarnessEvent {
                session_id: session_id.clone(),
                harness: conn.harness_kind.clone(),
                timestamp: now,
                kind: HarnessEventKind::SessionStateChanged(summary),
            });
        }
        Ok(())
    }

    async fn set_model(
        &self,
        session_id: &SessionId,
        provider: &str,
        model_id: &str,
    ) -> CoreResult<()> {
        let conn = self.require_connection().await?;
        let timeout = self.config.read().rpc_timeout;
        let value = {
            let sessions = conn.sessions.read();
            let rec = sessions
                .get(session_id)
                .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;
            resolve_model_config_value(&rec.config_options, provider, model_id)
        };

        let res = conn
            .call_rpc(
                "session/set_config_option",
                json!({
                    "sessionId": session_id.as_str(),
                    "configId": "model",
                    "value": value,
                }),
                timeout,
            )
            .await?;

        let updated = {
            let mut sessions = conn.sessions.write();
            sessions.get_mut(session_id).map(|rec| {
                if let Some(opts) = res.get("configOptions").and_then(Value::as_array) {
                    rec.config_options = opts.clone();
                    rec.summary.supported_thinking_levels =
                        extract_supported_thinking_levels(&rec.config_options);
                }
                rec.summary.provider = Some(provider.to_owned());
                rec.summary.model_id = Some(model_id.to_owned());
                rec.summary.updated_at = Utc::now();
                rec.summary.clone()
            })
        };
        if let Some(summary) = updated {
            let _ = self.events.send(HarnessEvent {
                session_id: session_id.clone(),
                harness: conn.harness_kind.clone(),
                timestamp: Utc::now(),
                kind: HarnessEventKind::SessionStateChanged(summary),
            });
        }
        Ok(())
    }

    async fn set_thinking_level(
        &self,
        session_id: &SessionId,
        level: ThinkingLevel,
    ) -> CoreResult<()> {
        let conn = self.require_connection().await?;
        let timeout = self.config.read().rpc_timeout;
        let config_id = {
            let sessions = conn.sessions.read();
            let rec = sessions
                .get(session_id)
                .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;
            find_reasoning_config_id(&rec.config_options)
                .unwrap_or_else(|| "reasoning_effort".to_owned())
        };
        let value = thinking_level_to_pi(level);

        let res = conn
            .call_rpc(
                "session/set_config_option",
                json!({
                    "sessionId": session_id.as_str(),
                    "configId": config_id,
                    "value": value,
                }),
                timeout,
            )
            .await?;

        let updated = {
            let mut sessions = conn.sessions.write();
            sessions.get_mut(session_id).map(|rec| {
                if let Some(opts) = res.get("configOptions").and_then(Value::as_array) {
                    rec.config_options = opts.clone();
                    rec.summary.supported_thinking_levels =
                        extract_supported_thinking_levels(&rec.config_options);
                }
                rec.summary.thinking_level = level;
                rec.summary.updated_at = Utc::now();
                rec.summary.clone()
            })
        };
        if let Some(summary) = updated {
            let _ = self.events.send(HarnessEvent {
                session_id: session_id.clone(),
                harness: conn.harness_kind.clone(),
                timestamp: Utc::now(),
                kind: HarnessEventKind::SessionStateChanged(summary),
            });
        }
        Ok(())
    }

    async fn get_session_tree(&self, _session_id: &SessionId) -> CoreResult<SessionTree> {
        Err(CoreError::Unsupported {
            harness: self.config.read().name.clone(),
            operation: "get_session_tree".to_owned(),
        })
    }

    async fn fork_session(
        &self,
        _session_id: &SessionId,
        _entry_id: &str,
    ) -> CoreResult<SessionSummary> {
        Err(CoreError::Unsupported {
            harness: self.config.read().name.clone(),
            operation: "fork_session".to_owned(),
        })
    }

    async fn compact_session(
        &self,
        _session_id: &SessionId,
        _instructions: Option<&str>,
    ) -> CoreResult<()> {
        Err(CoreError::Unsupported {
            harness: self.config.read().name.clone(),
            operation: "compact_session".to_owned(),
        })
    }

    async fn list_models(&self) -> CoreResult<Vec<ModelCatalogEntry>> {
        let Some(conn) = self.connection.lock().await.clone() else {
            return Ok(Vec::new());
        };
        let default_supports_thinking = self.config.read().capabilities.supports_thinking_level;
        let sessions = conn.sessions.read();

        let mut catalog = Vec::new();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        for rec in sessions.values() {
            let levels = rec.summary.supported_thinking_levels.clone();
            let supports_thinking = !levels.is_empty() || default_supports_thinking;
            for (provider, model_id, display_name) in extract_available_models(&rec.config_options)
            {
                if seen.insert((provider.clone(), model_id.clone())) {
                    catalog.push(ModelCatalogEntry {
                        provider,
                        model_id,
                        display_name,
                        context_window: None,
                        supports_thinking,
                        thinking_levels: levels.clone(),
                    });
                }
            }
        }
        Ok(catalog)
    }

    async fn list_historical_sessions(
        &self,
        workspace: &Path,
    ) -> CoreResult<Vec<HistoricalSessionEntry>> {
        let Some(conn) = self.connection.lock().await.clone() else {
            return Ok(Vec::new());
        };
        if conn.closed.load(Ordering::Relaxed)
            || !conn.supports_session_list.load(Ordering::Relaxed)
        {
            return Ok(Vec::new());
        }

        let timeout = self.config.read().rpc_timeout;
        let params = if workspace.as_os_str().is_empty() {
            json!({})
        } else {
            let abs = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
            json!({ "cwd": abs.display().to_string() })
        };

        let Ok(result) = conn.call_rpc("session/list", params, timeout).await else {
            return Ok(Vec::new());
        };

        let mut entries: Vec<HistoricalSessionEntry> = result
            .get("sessions")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| parse_acp_historical_session(&conn.harness_kind, item))
                    .collect()
            })
            .unwrap_or_default();

        entries.sort_by_key(|e| std::cmp::Reverse(e.updated_at));
        Ok(entries)
    }

    async fn resume_session(&self, entry: &HistoricalSessionEntry) -> CoreResult<SessionSnapshot> {
        let cfg = self.config.read().clone();
        let raw_cwd = if entry.workspace.as_os_str().is_empty() {
            cfg.working_dir
                .clone()
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir()))
        } else {
            entry.workspace.clone()
        };
        let abs_cwd = std::fs::canonicalize(&raw_cwd).unwrap_or(raw_cwd);
        let conn = self.ensure_connection(Some(&abs_cwd)).await?;

        let can_resume = conn.supports_session_resume.load(Ordering::Relaxed);
        let can_load = conn.supports_session_load.load(Ordering::Relaxed);
        if !can_resume && !can_load {
            return Err(CoreError::Unsupported {
                harness: cfg.name,
                operation: "resume_session".to_owned(),
            });
        }

        let session_id = entry.id.clone();
        let git_branch = current_branch(&abs_cwd).await.unwrap_or(None);
        let now = Utc::now();

        // Pre-insert session record so any `session/update` replay notifications sent during
        // `session/load` or `session/resume` are captured cleanly into `rec.timeline`.
        conn.sessions
            .write()
            .entry(session_id.clone())
            .or_insert_with(|| AcpSessionRecord {
                summary: SessionSummary {
                    id: session_id.clone(),
                    harness: cfg.kind.clone(),
                    title: if entry.title.trim().is_empty() {
                        format!("{} Session", cfg.name)
                    } else {
                        entry.title.clone()
                    },
                    workspace_path: Some(abs_cwd.clone()),
                    git_branch,
                    provider: None,
                    model_id: entry.model_id.clone(),
                    thinking_level: ThinkingLevel::Medium,
                    status: SessionStatus::Idle,
                    message_count: entry.message_count,
                    pending_message_count: 0,
                    pending_approval_count: 0,
                    context_budget: None,
                    parent_session_id: None,
                    created_at: entry.updated_at,
                    updated_at: now,
                    is_pinned: false,
                    has_unread: false,
                    approval_mode: ApprovalModePreset::default(),
                    supported_thinking_levels: Vec::new(),
                },
                timeline: Vec::new(),
                active_tools: HashMap::new(),
                active_assistant_entry: None,
                config_options: Vec::new(),
                available_modes: Vec::new(),
            });

        let method = if can_resume {
            "session/resume"
        } else {
            "session/load"
        };
        let rpc_res = conn
            .call_rpc(
                method,
                json!({
                    "sessionId": session_id.as_str(),
                    "cwd": abs_cwd.display().to_string(),
                    "mcpServers": [],
                }),
                cfg.rpc_timeout,
            )
            .await;

        let result = match rpc_res {
            Ok(res) => res,
            Err(err) => {
                conn.sessions.write().remove(&session_id);
                return Err(err);
            }
        };

        let config_options = result
            .get("configOptions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (detected_provider, detected_model, detected_thinking) =
            extract_config_option_state(&config_options);
        let supported_thinking_levels = extract_supported_thinking_levels(&config_options);
        let (available_modes, current_mode_id) = extract_acp_modes(&result);
        let detected_approval_mode =
            extract_approval_mode_from_options(&config_options).or_else(|| {
                current_mode_id
                    .as_deref()
                    .and_then(parse_approval_mode_preset)
            });

        let snapshot = {
            let mut sessions = conn.sessions.write();
            let rec = sessions
                .get_mut(&session_id)
                .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;
            if !config_options.is_empty() {
                rec.config_options = config_options;
            }
            if !available_modes.is_empty() {
                rec.available_modes = available_modes;
            }
            if detected_provider.is_some() {
                rec.summary.provider = detected_provider;
            }
            if detected_model.is_some() {
                rec.summary.model_id = detected_model;
            }
            if let Some(level) = detected_thinking {
                rec.summary.thinking_level = level;
            }
            if !supported_thinking_levels.is_empty() {
                rec.summary.supported_thinking_levels = supported_thinking_levels;
            }
            if let Some(mode) = detected_approval_mode {
                rec.summary.approval_mode = mode;
            }
            if !rec.timeline.is_empty() {
                rec.summary.message_count = rec.timeline.len();
            }
            rec.summary.updated_at = Utc::now();
            SessionSnapshot {
                summary: rec.summary.clone(),
                entries: rec.timeline.clone(),
                active_leaf_id: None,
            }
        };

        let _ = self.events.send(HarnessEvent {
            session_id,
            harness: conn.harness_kind.clone(),
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(snapshot.summary.clone()),
        });

        Ok(snapshot)
    }

    async fn set_approval_mode(
        &self,
        session_id: &SessionId,
        mode: ApprovalModePreset,
    ) -> CoreResult<()> {
        let conn = self.require_connection().await?;
        let timeout = self.config.read().rpc_timeout;

        let target = {
            let sessions = conn.sessions.read();
            let rec = sessions
                .get(session_id)
                .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;

            if let Some((config_id, value)) = find_approval_config_option(&rec.config_options, mode)
            {
                Some(ApprovalModeDispatch::ConfigOption { config_id, value })
            } else {
                find_matching_acp_mode(&rec.available_modes, mode)
                    .map(|mode_id| ApprovalModeDispatch::SessionMode { mode_id })
            }
        };

        let Some(dispatch) = target else {
            return Err(CoreError::Unsupported {
                harness: self.config.read().name.clone(),
                operation: format!("set_approval_mode ({mode:?})"),
            });
        };

        let updated = match dispatch {
            ApprovalModeDispatch::ConfigOption { config_id, value } => {
                let res = conn
                    .call_rpc(
                        "session/set_config_option",
                        json!({
                            "sessionId": session_id.as_str(),
                            "configId": config_id,
                            "value": value,
                        }),
                        timeout,
                    )
                    .await?;
                let mut sessions = conn.sessions.write();
                sessions.get_mut(session_id).map(|rec| {
                    if let Some(opts) = res.get("configOptions").and_then(Value::as_array) {
                        rec.config_options = opts.clone();
                        rec.summary.supported_thinking_levels =
                            extract_supported_thinking_levels(&rec.config_options);
                    }
                    rec.summary.approval_mode = mode;
                    rec.summary.updated_at = Utc::now();
                    rec.summary.clone()
                })
            }
            ApprovalModeDispatch::SessionMode { mode_id } => {
                conn.call_rpc(
                    "session/set_mode",
                    json!({
                        "sessionId": session_id.as_str(),
                        "modeId": mode_id,
                    }),
                    timeout,
                )
                .await?;
                let mut sessions = conn.sessions.write();
                sessions.get_mut(session_id).map(|rec| {
                    rec.summary.approval_mode = mode;
                    rec.summary.updated_at = Utc::now();
                    rec.summary.clone()
                })
            }
        };

        if let Some(summary) = updated {
            let _ = self.events.send(HarnessEvent {
                session_id: session_id.clone(),
                harness: conn.harness_kind.clone(),
                timestamp: Utc::now(),
                kind: HarnessEventKind::SessionStateChanged(summary),
            });
        }
        Ok(())
    }

    fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
        self.events.subscribe()
    }
}

async fn run_acp_stdout_loop(
    conn: Arc<AcpConnection>,
    stdout: tokio::process::ChildStdout,
    events: broadcast::Sender<HarnessEvent>,
) {
    let mut reader = BufReader::new(stdout);
    let mut line_buf = Vec::with_capacity(4096);

    loop {
        line_buf.clear();
        match reader.read_until(b'\n', &mut line_buf).await {
            Ok(0) => break,
            Ok(_) => {
                while matches!(line_buf.last(), Some(b'\n' | b'\r')) {
                    line_buf.pop();
                }
                if line_buf.is_empty() {
                    continue;
                }
                let Ok(line_str) = std::str::from_utf8(&line_buf) else {
                    continue;
                };
                match serde_json::from_str::<Value>(line_str) {
                    Ok(msg) => dispatch_acp_message(&conn, &events, msg),
                    Err(err) => {
                        tracing::debug!("ignoring non-JSON ACP stdout line ({err}): {line_str}");
                    }
                }
            }
            Err(err) => {
                tracing::warn!("acp stdout read error: {err}");
                break;
            }
        }
    }

    conn.closed.store(true, Ordering::Relaxed);
    let pending: Vec<_> = conn.pending_rpc.lock().drain().collect();
    for (_id, tx) in pending {
        drop(tx);
    }

    let session_ids: Vec<SessionId> = conn.sessions.read().keys().cloned().collect();
    for sid in session_ids {
        set_acp_session_status(&conn, &events, &sid, SessionStatus::Disconnected);
        let _ = events.send(HarnessEvent {
            session_id: sid,
            harness: conn.harness_kind.clone(),
            timestamp: Utc::now(),
            kind: HarnessEventKind::Disconnected {
                reason: "acp agent process exited".to_owned(),
            },
        });
    }
}

fn dispatch_acp_message(
    conn: &Arc<AcpConnection>,
    events: &broadcast::Sender<HarnessEvent>,
    msg: Value,
) {
    let has_method = msg.get("method").and_then(Value::as_str).is_some();
    let has_id = msg.get("id").is_some_and(|v| !v.is_null());

    // 1. Response to a client -> agent JSON-RPC request.
    if !has_method && has_id {
        if let Some(id_num) = msg.get("id").and_then(Value::as_u64)
            && let Some(tx) = conn.pending_rpc.lock().remove(&id_num)
        {
            let _ = tx.send(JsonRpcResponse {
                result: msg.get("result").cloned(),
                error: msg.get("error").cloned(),
            });
        }
        return;
    }

    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return;
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);

    // 2. Reverse agent -> client requests.
    if has_id {
        let rpc_id = msg.get("id").cloned().unwrap_or(Value::Null);
        if method == "session/request_permission" {
            handle_acp_request_permission(conn, events, rpc_id, &params);
        } else {
            // Reply with JSON-RPC -32601 Method not found so agents never deadlock
            // waiting on unsupported reverse server->client requests.
            let reply_conn = Arc::clone(conn);
            let err_msg = format!("Method not found: {method}");
            tokio::spawn(async move {
                let _ = reply_conn
                    .send_error_response(rpc_id, -32601, &err_msg)
                    .await;
            });
        }
        return;
    }

    // 3. Notification (`session/update`).
    if method == "session/update" {
        handle_acp_session_update(conn, events, &params);
    }
}

fn handle_acp_request_permission(
    conn: &AcpConnection,
    events: &broadcast::Sender<HarnessEvent>,
    rpc_id: Value,
    params: &Value,
) {
    let Some(raw_sid) = params.get("sessionId").and_then(Value::as_str) else {
        return;
    };
    let session_id = SessionId::new(raw_sid);
    let tool_call = params.get("toolCall");
    let tool_call_id = tool_call
        .and_then(|tc| tc.get("toolCallId"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    // Real DSH sends `session/request_permission` with only `{ toolCallId }`;
    // hydrate missing title, kind, rawInput, and command_or_path from tracked `active_tools`.
    let cached_tool = tool_call_id.as_deref().and_then(|cid| {
        conn.sessions
            .read()
            .get(&session_id)
            .and_then(|rec| rec.active_tools.get(cid).cloned())
    });

    let title = tool_call
        .and_then(|tc| tc.get("title"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            cached_tool
                .as_ref()
                .and_then(|t| t.title.clone().or_else(|| Some(t.name.clone())))
        })
        .unwrap_or_else(|| "Permission Required".to_owned());

    let raw_input_val = tool_call
        .and_then(|tc| tc.get("rawInput"))
        .filter(|v| !v.is_null())
        .cloned()
        .or_else(|| {
            cached_tool
                .as_ref()
                .map(|t| t.raw_input.clone())
                .filter(|v| !v.is_null())
        });

    let command_or_path = raw_input_val
        .as_ref()
        .and_then(|input| {
            input
                .get("command")
                .or_else(|| input.get("cmd"))
                .or_else(|| input.get("path"))
                .or_else(|| input.get("file_path"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| {
            tool_call
                .and_then(|tc| tc.get("locations"))
                .and_then(Value::as_array)
                .and_then(|locs| locs.first())
                .and_then(|loc| loc.get("path"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        });

    let kind = match tool_call
        .and_then(|tc| tc.get("kind"))
        .and_then(Value::as_str)
    {
        Some("execute") => ApprovalKind::ShellCommand,
        Some("edit") | Some("delete") | Some("move") => ApprovalKind::FileWrite,
        Some(_) => ApprovalKind::ToolExecution,
        None => match cached_tool.as_ref().map(|t| t.kind) {
            Some(ToolKind::Bash) => ApprovalKind::ShellCommand,
            Some(ToolKind::Edit) | Some(ToolKind::Write) => ApprovalKind::FileWrite,
            _ => ApprovalKind::ToolExecution,
        },
    };

    let options: Vec<AcpPermissionOption> = params
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|opt| {
                    let option_id = opt.get("optionId")?.as_str()?.to_owned();
                    let name = opt
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&option_id)
                        .to_owned();
                    let kind = opt
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    Some(AcpPermissionOption {
                        option_id,
                        name,
                        kind,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let request_id = format!("acp-perm-{}", Uuid::new_v4());
    let option_labels: Vec<String> = options.iter().map(|o| o.name.clone()).collect();
    conn.pending_permissions
        .lock()
        .insert(request_id.clone(), PendingPermission { rpc_id, options });

    let description = raw_input_val
        .as_ref()
        .map(|v| truncate_preview(&v.to_string(), 300))
        .unwrap_or_else(|| title.clone());

    let req = ApprovalRequest {
        id: request_id,
        session_id: session_id.clone(),
        tool_call_id,
        kind,
        title,
        description,
        command_or_path,
        diff_preview: None,
        options: option_labels,
        placeholder: None,
        timeout_ms: None,
        created_at: Utc::now(),
        resolution: None,
    };

    let updated = {
        let mut sessions = conn.sessions.write();
        sessions.get_mut(&session_id).map(|rec| {
            rec.summary.pending_approval_count += 1;
            rec.summary.status = SessionStatus::AwaitingApproval;
            rec.summary.updated_at = Utc::now();
            rec.summary.clone()
        })
    };

    let now = Utc::now();
    let _ = events.send(HarnessEvent {
        session_id: session_id.clone(),
        harness: conn.harness_kind.clone(),
        timestamp: now,
        kind: HarnessEventKind::ApprovalRequested(req),
    });
    if let Some(summary) = updated {
        let _ = events.send(HarnessEvent {
            session_id,
            harness: conn.harness_kind.clone(),
            timestamp: now,
            kind: HarnessEventKind::SessionStateChanged(summary),
        });
    }
}

fn handle_acp_session_update(
    conn: &AcpConnection,
    events: &broadcast::Sender<HarnessEvent>,
    params: &Value,
) {
    let Some(raw_sid) = params.get("sessionId").and_then(Value::as_str) else {
        return;
    };
    let session_id = SessionId::new(raw_sid);
    let Some(update) = params.get("update") else {
        return;
    };
    let Some(update_kind) = update.get("sessionUpdate").and_then(Value::as_str) else {
        return;
    };

    match update_kind {
        "agent_message_chunk" => {
            if let Some(text) = extract_acp_content_text(update.get("content"))
                && !text.is_empty()
            {
                let entry_id = ensure_acp_assistant_entry(conn, events, &session_id);
                append_acp_assistant_text(conn, &session_id, &entry_id, &text);
                let _ = events.send(HarnessEvent {
                    session_id,
                    harness: conn.harness_kind.clone(),
                    timestamp: Utc::now(),
                    kind: HarnessEventKind::TextDelta {
                        entry_id,
                        delta: text,
                    },
                });
            }
        }
        "agent_thought_chunk" => {
            if let Some(text) = extract_acp_content_text(update.get("content"))
                && !text.is_empty()
            {
                let entry_id = ensure_acp_assistant_entry(conn, events, &session_id);
                append_acp_assistant_thinking(conn, &session_id, &entry_id, &text);
                let _ = events.send(HarnessEvent {
                    session_id,
                    harness: conn.harness_kind.clone(),
                    timestamp: Utc::now(),
                    kind: HarnessEventKind::ThinkingDelta {
                        entry_id,
                        delta: text,
                    },
                });
            }
        }
        "tool_call" => {
            // Finalize any active assistant bubble before the tool card so post-tool
            // assistant output starts a new bubble after the tool card.
            finalize_acp_assistant_entry(conn, events, &session_id);

            let call_id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("acp-tool")
                .to_owned();
            let title = update
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_owned();
            let raw_input = update.get("rawInput").cloned().unwrap_or(Value::Null);
            let kind = map_acp_tool_kind(update.get("kind").and_then(Value::as_str), &title);
            let status = map_acp_tool_status(update.get("status").and_then(Value::as_str));
            let now = Utc::now();
            let state = ToolCallState {
                call_id: call_id.clone(),
                name: title.clone(),
                kind,
                status,
                title: build_tool_title(&title, &raw_input).or(Some(title)),
                raw_input,
                output_preview: None,
                output_full: None,
                diff: None,
                sandbox: extract_sandbox_audit_info(update),
                is_error: status == ToolCallStatus::Failed,
                started_at: now,
                finished_at: None,
                duration_ms: None,
            };
            if let Some(rec) = conn.sessions.write().get_mut(&session_id) {
                rec.active_tools.insert(call_id, state.clone());
                upsert_acp_tool_timeline(rec, &session_id, state.clone(), now);
            }
            let _ = events.send(HarnessEvent {
                session_id,
                harness: conn.harness_kind.clone(),
                timestamp: now,
                kind: HarnessEventKind::ToolCallStarted(state),
            });
        }
        "tool_call_update" => {
            let call_id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("acp-tool")
                .to_owned();
            let status_str = update.get("status").and_then(Value::as_str);
            let (output_text, diff_file) = extract_acp_tool_update_content(update);

            if let Some(df) = &diff_file {
                let _ = events.send(HarnessEvent {
                    session_id: session_id.clone(),
                    harness: conn.harness_kind.clone(),
                    timestamp: Utc::now(),
                    kind: HarnessEventKind::DiffUpdated(df.clone()),
                });
            }

            let is_terminal = matches!(
                status_str,
                Some("completed") | Some("failed") | Some("cancelled")
            );
            if !is_terminal {
                if !output_text.is_empty() {
                    let now = Utc::now();
                    if let Some(rec) = conn.sessions.write().get_mut(&session_id)
                        && let Some(active) = rec.active_tools.get_mut(&call_id)
                    {
                        let full = active.output_full.get_or_insert_with(String::new);
                        full.push_str(&output_text);
                        active.output_preview = Some(truncate_preview(full, 400));
                        let updated_tc = active.clone();
                        upsert_acp_tool_timeline(rec, &session_id, updated_tc, now);
                    }
                    let _ = events.send(HarnessEvent {
                        session_id,
                        harness: conn.harness_kind.clone(),
                        timestamp: now,
                        kind: HarnessEventKind::ToolCallOutputDelta {
                            call_id,
                            chunk: output_text,
                        },
                    });
                }
                return;
            }

            let now = Utc::now();
            let prev = conn
                .sessions
                .write()
                .get_mut(&session_id)
                .and_then(|rec| rec.active_tools.remove(&call_id));
            let started_at = prev.as_ref().map(|p| p.started_at).unwrap_or(now);
            let status = map_acp_tool_status(status_str);
            let is_error = status == ToolCallStatus::Failed;
            let name = prev
                .as_ref()
                .map(|p| p.name.clone())
                .or_else(|| {
                    update
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| "tool".to_owned());

            let merged_output_full = if !output_text.is_empty() {
                Some(output_text)
            } else {
                prev.as_ref().and_then(|p| p.output_full.clone())
            };
            let merged_output_preview = merged_output_full
                .as_deref()
                .map(|s| truncate_preview(s, 400));

            let finished = ToolCallState {
                call_id,
                kind: prev
                    .as_ref()
                    .map(|p| p.kind)
                    .unwrap_or_else(|| infer_tool_kind(&name)),
                title: prev.as_ref().and_then(|p| p.title.clone()),
                name,
                status,
                raw_input: prev
                    .as_ref()
                    .map(|p| p.raw_input.clone())
                    .unwrap_or(Value::Null),
                output_preview: merged_output_preview,
                output_full: merged_output_full,
                diff: diff_file,
                sandbox: extract_sandbox_audit_info(update)
                    .or_else(|| prev.and_then(|p| p.sandbox)),
                is_error,
                started_at,
                finished_at: Some(now),
                duration_ms: (now - started_at).num_milliseconds().try_into().ok(),
            };

            if let Some(rec) = conn.sessions.write().get_mut(&session_id) {
                upsert_acp_tool_timeline(rec, &session_id, finished.clone(), now);
            }

            let _ = events.send(HarnessEvent {
                session_id,
                harness: conn.harness_kind.clone(),
                timestamp: now,
                kind: HarnessEventKind::ToolCallFinished(finished),
            });
        }
        "plan" => {
            if let Some(entries) = update.get("entries").and_then(Value::as_array) {
                let summary_lines: Vec<String> = entries
                    .iter()
                    .filter_map(|entry| {
                        let content = entry.get("content")?.as_str()?;
                        let status = entry
                            .get("status")
                            .and_then(Value::as_str)
                            .unwrap_or("pending");
                        Some(format!("[{status}] {content}"))
                    })
                    .collect();
                if !summary_lines.is_empty() {
                    let entry = TimelineEntry {
                        id: Uuid::new_v4().to_string(),
                        session_id: session_id.clone(),
                        parent_id: None,
                        timestamp: Utc::now(),
                        kind: TimelineEntryKind::SystemNotice {
                            level: NoticeLevel::Info,
                            message: format!("Plan:\n{}", summary_lines.join("\n")),
                        },
                    };
                    if let Some(rec) = conn.sessions.write().get_mut(&session_id) {
                        rec.timeline.push(entry.clone());
                    }
                    let _ = events.send(HarnessEvent {
                        session_id,
                        harness: conn.harness_kind.clone(),
                        timestamp: Utc::now(),
                        kind: HarnessEventKind::TimelineAppended(entry),
                    });
                }
            }
        }
        "usage_update" => {
            let used = update.get("used").and_then(Value::as_u64).unwrap_or(0);
            let size = update.get("size").and_then(Value::as_u64).unwrap_or(0);
            let cost_usd = update
                .get("cost")
                .and_then(|c| c.get("amount"))
                .and_then(Value::as_f64);
            let budget = ContextBudget {
                used_tokens: used,
                max_tokens: size,
                window_tokens: size,
                system_tokens: 0,
                history_tokens: used,
                tool_output_tokens: 0,
                image_tokens: 0,
                input_tokens: used,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                cost_usd,
            };
            if let Some(rec) = conn.sessions.write().get_mut(&session_id) {
                rec.summary.context_budget = Some(budget.clone());
                rec.summary.updated_at = Utc::now();
            }
            let _ = events.send(HarnessEvent {
                session_id,
                harness: conn.harness_kind.clone(),
                timestamp: Utc::now(),
                kind: HarnessEventKind::ContextBudgetUpdated(budget),
            });
        }
        "config_option_update" => {
            if let Some(opts) = update.get("configOptions").and_then(Value::as_array) {
                let (provider, model_id, thinking) = extract_config_option_state(opts);
                let supported_levels = extract_supported_thinking_levels(opts);
                let approval_mode = extract_approval_mode_from_options(opts);
                let updated = {
                    let mut sessions = conn.sessions.write();
                    sessions.get_mut(&session_id).map(|rec| {
                        rec.config_options = opts.clone();
                        if provider.is_some() {
                            rec.summary.provider = provider;
                        }
                        if model_id.is_some() {
                            rec.summary.model_id = model_id;
                        }
                        if let Some(level) = thinking {
                            rec.summary.thinking_level = level;
                        }
                        rec.summary.supported_thinking_levels = supported_levels;
                        if let Some(mode) = approval_mode {
                            rec.summary.approval_mode = mode;
                        }
                        rec.summary.updated_at = Utc::now();
                        rec.summary.clone()
                    })
                };
                if let Some(summary) = updated {
                    let _ = events.send(HarnessEvent {
                        session_id,
                        harness: conn.harness_kind.clone(),
                        timestamp: Utc::now(),
                        kind: HarnessEventKind::SessionStateChanged(summary),
                    });
                }
            }
        }
        "current_mode_update" => {
            if let Some(mode_id) = update
                .get("currentModeId")
                .or_else(|| update.get("modeId"))
                .and_then(Value::as_str)
                && let Some(preset) = parse_approval_mode_preset(mode_id)
            {
                let updated = {
                    let mut sessions = conn.sessions.write();
                    sessions.get_mut(&session_id).map(|rec| {
                        rec.summary.approval_mode = preset;
                        rec.summary.updated_at = Utc::now();
                        rec.summary.clone()
                    })
                };
                if let Some(summary) = updated {
                    let _ = events.send(HarnessEvent {
                        session_id,
                        harness: conn.harness_kind.clone(),
                        timestamp: Utc::now(),
                        kind: HarnessEventKind::SessionStateChanged(summary),
                    });
                }
            }
        }
        "compaction_start" => {
            set_acp_session_status(conn, events, &session_id, SessionStatus::Compacting);
            let _ = events.send(HarnessEvent {
                session_id,
                harness: conn.harness_kind.clone(),
                timestamp: Utc::now(),
                kind: HarnessEventKind::CompactionStarted,
            });
        }
        "compaction_end" => {
            let summary = update
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("Context compacted")
                .to_owned();
            set_acp_session_status(conn, events, &session_id, SessionStatus::Idle);
            let _ = events.send(HarnessEvent {
                session_id,
                harness: conn.harness_kind.clone(),
                timestamp: Utc::now(),
                kind: HarnessEventKind::CompactionFinished { summary },
            });
        }
        _ => {}
    }
}

fn ensure_acp_assistant_entry(
    conn: &AcpConnection,
    events: &broadcast::Sender<HarnessEvent>,
    session_id: &SessionId,
) -> String {
    let mut sessions = conn.sessions.write();
    if let Some(rec) = sessions.get_mut(session_id) {
        if let Some(existing) = &rec.active_assistant_entry {
            return existing.clone();
        }
        let entry_id = Uuid::new_v4().to_string();
        rec.active_assistant_entry = Some(entry_id.clone());
        let entry = TimelineEntry {
            id: entry_id.clone(),
            session_id: session_id.clone(),
            parent_id: None,
            timestamp: Utc::now(),
            kind: TimelineEntryKind::AssistantMessage {
                text: String::new(),
                thinking: None,
                is_streaming: true,
                model_id: rec.summary.model_id.clone(),
                usage: None,
            },
        };
        rec.timeline.push(entry.clone());
        drop(sessions);
        let _ = events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: conn.harness_kind.clone(),
            timestamp: Utc::now(),
            kind: HarnessEventKind::TimelineAppended(entry),
        });
        return entry_id;
    }
    Uuid::new_v4().to_string()
}

fn append_acp_assistant_text(
    conn: &AcpConnection,
    session_id: &SessionId,
    entry_id: &str,
    delta: &str,
) {
    if let Some(rec) = conn.sessions.write().get_mut(session_id)
        && let Some(entry) = rec.timeline.iter_mut().rev().find(|e| e.id == entry_id)
        && let TimelineEntryKind::AssistantMessage { text, .. } = &mut entry.kind
    {
        text.push_str(delta);
    }
}

fn append_acp_assistant_thinking(
    conn: &AcpConnection,
    session_id: &SessionId,
    entry_id: &str,
    delta: &str,
) {
    if let Some(rec) = conn.sessions.write().get_mut(session_id)
        && let Some(entry) = rec.timeline.iter_mut().rev().find(|e| e.id == entry_id)
        && let TimelineEntryKind::AssistantMessage { thinking, .. } = &mut entry.kind
    {
        thinking.get_or_insert_with(String::new).push_str(delta);
    }
}

fn finalize_acp_assistant_entry(
    conn: &AcpConnection,
    events: &broadcast::Sender<HarnessEvent>,
    session_id: &SessionId,
) {
    let finalized = {
        let mut sessions = conn.sessions.write();
        sessions.get_mut(session_id).and_then(|rec| {
            let entry_id = rec.active_assistant_entry.take()?;
            let entry = rec.timeline.iter_mut().rev().find(|e| e.id == entry_id)?;
            if let TimelineEntryKind::AssistantMessage { is_streaming, .. } = &mut entry.kind {
                *is_streaming = false;
            }
            Some(entry.clone())
        })
    };
    if let Some(entry) = finalized {
        let _ = events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: conn.harness_kind.clone(),
            timestamp: Utc::now(),
            kind: HarnessEventKind::TimelineAppended(entry),
        });
    }
}

fn upsert_acp_tool_timeline(
    rec: &mut AcpSessionRecord,
    session_id: &SessionId,
    state: ToolCallState,
    timestamp: chrono::DateTime<Utc>,
) {
    let entry_id = format!("tool:{}", state.call_id);
    if let Some(existing) = rec.timeline.iter_mut().rev().find(|e| e.id == entry_id) {
        existing.timestamp = timestamp;
        existing.kind = TimelineEntryKind::ToolCall(state);
    } else {
        rec.timeline.push(TimelineEntry {
            id: entry_id,
            session_id: session_id.clone(),
            parent_id: None,
            timestamp,
            kind: TimelineEntryKind::ToolCall(state),
        });
    }
}

fn set_acp_session_status(
    conn: &AcpConnection,
    events: &broadcast::Sender<HarnessEvent>,
    session_id: &SessionId,
    status: SessionStatus,
) {
    let updated = {
        let mut sessions = conn.sessions.write();
        sessions.get_mut(session_id).map(|rec| {
            rec.summary.status = status;
            rec.summary.updated_at = Utc::now();
            rec.summary.clone()
        })
    };
    if let Some(summary) = updated {
        let _ = events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: conn.harness_kind.clone(),
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(summary),
        });
    }
}

fn pick_permission_option(
    options: &[AcpPermissionOption],
    preferred_kinds: &[&str],
) -> Option<String> {
    for target_kind in preferred_kinds {
        if let Some(opt) = options.iter().find(|o| o.kind == *target_kind) {
            return Some(opt.option_id.clone());
        }
    }
    None
}

fn extract_acp_content_text(content: Option<&Value>) -> Option<String> {
    let value = content?;
    if let Some(text) = value.as_str() {
        return Some(text.to_owned());
    }
    if value.get("type").and_then(Value::as_str) == Some("text") {
        return value.get("text").and_then(Value::as_str).map(str::to_owned);
    }
    None
}

fn extract_acp_tool_update_content(update: &Value) -> (String, Option<DiffFile>) {
    let mut text_parts = Vec::new();
    let mut diff_file = None;

    if let Some(items) = update.get("content").and_then(Value::as_array) {
        for item in items {
            match item.get("type").and_then(Value::as_str) {
                Some("content") => {
                    if let Some(text) = extract_acp_content_text(item.get("content")) {
                        text_parts.push(text);
                    }
                }
                Some("diff") => {
                    if let Some(path) = item.get("path").and_then(Value::as_str) {
                        let old_text = item.get("oldText").and_then(Value::as_str).unwrap_or("");
                        let new_text = item.get("newText").and_then(Value::as_str).unwrap_or("");
                        diff_file = Some(diff_texts(path, old_text, new_text));
                    }
                }
                _ => {
                    if let Some(text) = item.get("text").and_then(Value::as_str) {
                        text_parts.push(text.to_owned());
                    }
                }
            }
        }
    }

    if text_parts.is_empty()
        && let Some(raw_out) = update.get("rawOutput")
    {
        if let Some(s) = raw_out.as_str() {
            text_parts.push(s.to_owned());
        } else if !raw_out.is_null() {
            text_parts.push(raw_out.to_string());
        }
    }

    (text_parts.join("\n"), diff_file)
}

/// Extract normalized [`SandboxAuditInfo`] from ACP/DSH tool metadata when present.
pub(crate) fn extract_sandbox_audit_info(value: &Value) -> Option<SandboxAuditInfo> {
    let sb = value
        .get("sandbox")
        .or_else(|| value.get("_meta").and_then(|m| m.get("sandbox")))
        .or_else(|| value.get("audit").and_then(|a| a.get("sandbox")))?;

    let mode_raw = sb
        .get("enforcement")
        .or_else(|| sb.get("mode"))
        .or_else(|| sb.get("profile"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();

    let enforced_flag = sb.get("enforced").and_then(Value::as_bool);
    let enforcement = match mode_raw.as_str() {
        "none" | "disabled" | "off" => SandboxEnforcement::None,
        "read_only" | "readonly" | "read-only" => SandboxEnforcement::ReadOnly,
        "workspace_write" | "workspace-write" | "workspace" => SandboxEnforcement::WorkspaceWrite,
        "full_isolation" | "full-isolation" | "seatbelt" | "darwin-sandbox" | "landlock" => {
            SandboxEnforcement::FullIsolation
        }
        "" => {
            if enforced_flag == Some(false) {
                SandboxEnforcement::None
            } else {
                SandboxEnforcement::WorkspaceWrite
            }
        }
        _ => SandboxEnforcement::Custom,
    };

    let writable_roots: Vec<String> = sb
        .get("writableRoots")
        .or_else(|| sb.get("writable_roots"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    let blocked_paths: Vec<String> = sb
        .get("blockedPaths")
        .or_else(|| sb.get("blocked_paths"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    let summary = sb
        .get("summary")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            if mode_raw.is_empty() && writable_roots.is_empty() && blocked_paths.is_empty() {
                None
            } else if blocked_paths.is_empty() {
                Some(format!(
                    "OS Sandbox ({}): {} writable root(s)",
                    if mode_raw.is_empty() {
                        "enforced"
                    } else {
                        &mode_raw
                    },
                    writable_roots.len()
                ))
            } else {
                Some(format!(
                    "OS Sandbox ({}): blocked {}",
                    if mode_raw.is_empty() {
                        "enforced"
                    } else {
                        &mode_raw
                    },
                    blocked_paths.join(", ")
                ))
            }
        });

    Some(SandboxAuditInfo {
        enforcement,
        writable_roots,
        blocked_paths,
        summary,
    })
}

fn map_acp_tool_kind(kind: Option<&str>, title: &str) -> ToolKind {
    match kind {
        Some("read") => ToolKind::Read,
        Some("edit") | Some("delete") | Some("move") => ToolKind::Edit,
        Some("execute") => ToolKind::Bash,
        Some("search") => ToolKind::Search,
        Some("fetch") => ToolKind::Web,
        _ => infer_tool_kind(title),
    }
}

fn map_acp_tool_status(status: Option<&str>) -> ToolCallStatus {
    match status {
        Some("pending") => ToolCallStatus::Pending,
        Some("in_progress") => ToolCallStatus::Running,
        Some("completed") => ToolCallStatus::Completed,
        Some("failed") => ToolCallStatus::Failed,
        Some("cancelled") => ToolCallStatus::Cancelled,
        _ => ToolCallStatus::Running,
    }
}

fn extract_config_option_state(
    options: &[Value],
) -> (Option<String>, Option<String>, Option<ThinkingLevel>) {
    let mut provider = None;
    let mut model_id = None;
    let mut thinking = None;

    for opt in options {
        let id = opt.get("id").and_then(Value::as_str).unwrap_or("");
        let category = opt.get("category").and_then(Value::as_str).unwrap_or("");
        let current = opt
            .get("currentValue")
            .and_then(Value::as_str)
            .unwrap_or("");

        if (id == "model" || category == "model") && !current.is_empty() {
            // DSH encodes model option values as `JSON.stringify([provider, model])`.
            if let Ok(pair) = serde_json::from_str::<Vec<String>>(current)
                && pair.len() == 2
            {
                provider = Some(pair[0].clone());
                model_id = Some(pair[1].clone());
            } else {
                model_id = Some(current.to_owned());
            }
        } else if (id == "reasoning_effort" || category == "thought_level") && !current.is_empty() {
            thinking = Some(pi_to_thinking_level(current));
        }
    }

    (provider, model_id, thinking)
}

fn resolve_model_config_value(options: &[Value], provider: &str, model_id: &str) -> String {
    let dsh_tuple = serde_json::to_string(&[provider, model_id]).unwrap_or_default();
    let slash_form = format!("{provider}/{model_id}");

    for opt in options {
        let id = opt.get("id").and_then(Value::as_str).unwrap_or("");
        let category = opt.get("category").and_then(Value::as_str).unwrap_or("");
        if id != "model" && category != "model" {
            continue;
        }
        if let Some(entries) = opt.get("options").and_then(Value::as_array) {
            for entry in entries {
                if let Some(val) = entry.get("value").and_then(Value::as_str)
                    && (val == dsh_tuple || val == slash_form || val == model_id)
                {
                    return val.to_owned();
                }
                if let Some(group_opts) = entry.get("options").and_then(Value::as_array) {
                    for item in group_opts {
                        if let Some(val) = item.get("value").and_then(Value::as_str)
                            && (val == dsh_tuple || val == slash_form || val == model_id)
                        {
                            return val.to_owned();
                        }
                    }
                }
            }
        }
    }

    if provider.is_empty() {
        model_id.to_owned()
    } else {
        dsh_tuple
    }
}

fn extract_available_models(options: &[Value]) -> Vec<(String, String, String)> {
    let mut models = Vec::new();
    let parse_entry = |entry: &Value, out: &mut Vec<(String, String, String)>| {
        let Some(raw_val) = entry.get("value").and_then(Value::as_str) else {
            return;
        };
        let label = entry
            .get("name")
            .or_else(|| entry.get("label"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Ok(pair) = serde_json::from_str::<Vec<String>>(raw_val)
            && pair.len() == 2
        {
            let display = label.unwrap_or_else(|| pair[1].clone());
            out.push((pair[0].clone(), pair[1].clone(), display));
        } else if let Some((prov, model)) = raw_val.split_once('/') {
            let display = label.unwrap_or_else(|| model.to_owned());
            out.push((prov.to_owned(), model.to_owned(), display));
        } else {
            let display = label.unwrap_or_else(|| raw_val.to_owned());
            out.push((String::new(), raw_val.to_owned(), display));
        }
    };

    for opt in options {
        let id = opt.get("id").and_then(Value::as_str).unwrap_or("");
        let category = opt.get("category").and_then(Value::as_str).unwrap_or("");
        if id != "model" && category != "model" {
            continue;
        }
        if let Some(entries) = opt.get("options").and_then(Value::as_array) {
            for entry in entries {
                if let Some(group_opts) = entry.get("options").and_then(Value::as_array) {
                    for item in group_opts {
                        parse_entry(item, &mut models);
                    }
                } else {
                    parse_entry(entry, &mut models);
                }
            }
        }
    }
    models
}

fn find_reasoning_config_id(options: &[Value]) -> Option<String> {
    for opt in options {
        let id = opt.get("id").and_then(Value::as_str)?;
        let category = opt.get("category").and_then(Value::as_str).unwrap_or("");
        if id == "reasoning_effort" || id == "thinking_level" || category == "thought_level" {
            return Some(id.to_owned());
        }
    }
    None
}

fn extract_supported_thinking_levels(options: &[Value]) -> Vec<ThinkingLevel> {
    let mut levels = Vec::new();
    let push_entry = |entry: &Value, out: &mut Vec<ThinkingLevel>| {
        if let Some(val) = entry.get("value").and_then(Value::as_str)
            && let Some(level) = parse_thinking_level_strict(val)
            && !out.contains(&level)
        {
            out.push(level);
        }
    };

    for opt in options {
        let id = opt.get("id").and_then(Value::as_str).unwrap_or("");
        let category = opt.get("category").and_then(Value::as_str).unwrap_or("");
        if id != "reasoning_effort" && id != "thinking_level" && category != "thought_level" {
            continue;
        }
        if let Some(entries) = opt.get("options").and_then(Value::as_array) {
            for entry in entries {
                if let Some(group_opts) = entry.get("options").and_then(Value::as_array) {
                    for item in group_opts {
                        push_entry(item, &mut levels);
                    }
                } else {
                    push_entry(entry, &mut levels);
                }
            }
        }
    }
    levels
}

enum ApprovalModeDispatch {
    ConfigOption { config_id: String, value: String },
    SessionMode { mode_id: String },
}

fn extract_acp_modes(result: &Value) -> (Vec<AcpModeOption>, Option<String>) {
    let Some(modes) = result.get("modes") else {
        return (Vec::new(), None);
    };
    let current = modes
        .get("currentModeId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let available = modes
        .get("availableModes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_owned();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&id)
                        .to_owned();
                    Some(AcpModeOption { id, name })
                })
                .collect()
        })
        .unwrap_or_default();
    (available, current)
}

fn is_approval_config_option(opt: &Value) -> bool {
    let id = opt
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let category = opt
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    category == "mode"
        || matches!(
            id.as_str(),
            "mode" | "approval_mode" | "approval" | "permission_mode" | "permissions"
        )
}

fn approval_mode_aliases(preset: ApprovalModePreset) -> &'static [&'static str] {
    match preset {
        ApprovalModePreset::Ask => &[
            "ask",
            "default",
            "prompt",
            "confirm",
            "normal",
            "on-request",
        ],
        ApprovalModePreset::AutoEdit => &[
            "auto_edit",
            "auto-edit",
            "autoedit",
            "acceptedits",
            "accept_edits",
            "accept-edits",
            "edit",
        ],
        ApprovalModePreset::ReadOnly => &["read_only", "read-only", "readonly", "plan"],
        ApprovalModePreset::FullAuto => &[
            "full_auto",
            "full-auto",
            "fullauto",
            "yolo",
            "bypasspermissions",
            "bypass_permissions",
            "bypass",
            "auto",
            "never",
        ],
    }
}

fn parse_approval_mode_preset(raw: &str) -> Option<ApprovalModePreset> {
    let normalized = raw.trim().to_ascii_lowercase();
    [
        ApprovalModePreset::Ask,
        ApprovalModePreset::AutoEdit,
        ApprovalModePreset::ReadOnly,
        ApprovalModePreset::FullAuto,
    ]
    .into_iter()
    .find(|&preset| approval_mode_aliases(preset).contains(&normalized.as_str()))
}

fn extract_approval_mode_from_options(options: &[Value]) -> Option<ApprovalModePreset> {
    for opt in options {
        if !is_approval_config_option(opt) {
            continue;
        }
        if let Some(current) = opt.get("currentValue").and_then(Value::as_str)
            && let Some(preset) = parse_approval_mode_preset(current)
        {
            return Some(preset);
        }
    }
    None
}

fn find_approval_config_option(
    options: &[Value],
    preset: ApprovalModePreset,
) -> Option<(String, String)> {
    let aliases = approval_mode_aliases(preset);
    for opt in options {
        if !is_approval_config_option(opt) {
            continue;
        }
        let config_id = opt.get("id").and_then(Value::as_str)?;
        let Some(entries) = opt.get("options").and_then(Value::as_array) else {
            continue;
        };
        for entry in entries {
            let items: Vec<&Value> =
                if let Some(group) = entry.get("options").and_then(Value::as_array) {
                    group.iter().collect()
                } else {
                    vec![entry]
                };
            for item in items {
                let Some(val) = item.get("value").and_then(Value::as_str) else {
                    continue;
                };
                let val_lower = val.trim().to_ascii_lowercase();
                let name_lower = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if aliases.contains(&val_lower.as_str()) || aliases.contains(&name_lower.as_str()) {
                    return Some((config_id.to_owned(), val.to_owned()));
                }
            }
        }
    }
    None
}

fn find_matching_acp_mode(modes: &[AcpModeOption], preset: ApprovalModePreset) -> Option<String> {
    let aliases = approval_mode_aliases(preset);
    for opt in modes {
        let id_lower = opt.id.trim().to_ascii_lowercase();
        let name_lower = opt.name.trim().to_ascii_lowercase();
        if aliases.contains(&id_lower.as_str()) || aliases.contains(&name_lower.as_str()) {
            return Some(opt.id.clone());
        }
    }
    None
}

fn looks_like_raw_session_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let body = trimmed
        .strip_prefix("session-")
        .or_else(|| trimmed.strip_prefix("sess-"))
        .or_else(|| trimmed.strip_prefix("session_"))
        .unwrap_or(trimmed);
    // UUID-like or opaque hex/alphanumeric token with no whitespace
    !trimmed.chars().any(char::is_whitespace)
        && body.len() >= 16
        && body
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-' || c == '_')
}

fn short_session_id_tag(id: &str) -> String {
    let body = id
        .trim()
        .strip_prefix("session-")
        .or_else(|| id.trim().strip_prefix("sess-"))
        .or_else(|| id.trim().strip_prefix("session_"))
        .unwrap_or(id.trim());
    let compact: String = body
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    if compact.is_empty() {
        id.trim().chars().take(8).collect()
    } else {
        compact
    }
}

fn format_acp_fallback_title(harness: &HarnessKind, id: &str) -> String {
    let prefix = match harness {
        HarnessKind::DeepSeekHarness => "DSH",
        HarnessKind::Pi => "Pi",
        HarnessKind::ClaudeCode => "Claude",
        HarnessKind::Codex => "Codex",
        HarnessKind::Acp => "ACP",
        HarnessKind::Custom(name) => name.as_str(),
    };
    format!("{prefix} · {}", short_session_id_tag(id))
}

fn parse_acp_timestamp(item: &Value) -> Option<DateTime<Utc>> {
    for key in [
        "updatedAt",
        "updated_at",
        "lastModified",
        "createdAt",
        "created_at",
    ] {
        let Some(val) = item.get(key) else {
            continue;
        };
        if let Some(s) = val.as_str()
            && let Ok(dt) = DateTime::parse_from_rfc3339(s.trim())
        {
            return Some(dt.with_timezone(&Utc));
        }
        if let Some(n) = val.as_i64() {
            // Distinguish millisecond vs second Unix timestamps.
            let dt = if n.abs() >= 100_000_000_000 {
                DateTime::<Utc>::from_timestamp_millis(n)
            } else if n > 0 {
                DateTime::<Utc>::from_timestamp(n, 0)
            } else {
                None
            };
            if let Some(dt) = dt {
                return Some(dt);
            }
        }
    }
    None
}

fn parse_acp_historical_session(
    harness: &HarnessKind,
    item: &Value,
) -> Option<HistoricalSessionEntry> {
    let id = item
        .get("sessionId")
        .or_else(|| item.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let workspace = item
        .get("cwd")
        .or_else(|| item.get("workspace"))
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_default();
    let raw_title = item
        .get("title")
        .or_else(|| item.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let title = match raw_title {
        Some(t) if !looks_like_raw_session_id(t) => t.to_owned(),
        _ => format_acp_fallback_title(harness, id),
    };
    // Never fabricate `Utc::now()` when the ACP server omits timestamps (e.g. DSH `session/list`
    // only returns `{ sessionId, cwd }`), otherwise stale sessions jump to the top as "Just now".
    let updated_at = parse_acp_timestamp(item).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    let message_count = item
        .get("messageCount")
        .or_else(|| item.get("message_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let model_id = item
        .get("modelId")
        .or_else(|| item.get("model"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let role_is_subagent = |v: Option<&Value>| {
        v.and_then(Value::as_str).is_some_and(|role| {
            let lower = role.trim().to_ascii_lowercase();
            lower == "subagent" || lower.contains("subagent")
        })
    };
    let meta_subagent = item
        .get("metadata")
        .and_then(Value::as_object)
        .is_some_and(|meta| {
            meta.get("isSubagent")
                .or_else(|| meta.get("is_subagent"))
                .and_then(Value::as_bool)
                == Some(true)
                || role_is_subagent(meta.get("role"))
                || role_is_subagent(meta.get("sessionRole"))
        });
    let is_subagent = item
        .get("isSubagent")
        .or_else(|| item.get("is_subagent"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || role_is_subagent(item.get("role"))
        || role_is_subagent(item.get("sessionRole"))
        || meta_subagent
        || crate::pi_rpc::title_indicates_subagent(&title);

    Some(HistoricalSessionEntry {
        id: SessionId::new(id),
        harness: harness.clone(),
        workspace,
        title,
        updated_at,
        message_count,
        storage_path: None,
        model_id,
        is_subagent,
    })
}

/// Convert a local filesystem path into a properly percent-encoded RFC 8089 `file://` URI.
fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from("file://");
    if !raw.starts_with('/') {
        uri.push('/');
    }
    let bytes = raw.as_bytes();
    let is_windows_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    for (idx, &b) in bytes.iter().enumerate() {
        let keep_unencoded = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/')
            || (is_windows_drive && idx == 1 && b == b':');
        if keep_unencoded {
            uri.push(b as char);
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            uri.push('%');
            uri.push(HEX[(b >> 4) as usize] as char);
            uri.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_mock_acp_script(name: &str) -> PathBuf {
        let script_path = std::env::temp_dir().join(format!("{name}-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

pending_prompt = None

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    # Response to reverse request_permission
    if "method" not in msg and "id" in msg:
        if msg["id"] == 999 and pending_prompt is not None:
            outcome = msg.get("result", {}).get("outcome", {})
            approved = outcome.get("outcome") == "selected" and outcome.get("optionId") == "allow-once"
            send({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "acp-sess-1",
                    "update": {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "call-42",
                        "status": "completed" if approved else "failed",
                        "content": [
                            {"type": "content", "content": {"type": "text", "text": f"approved={approved}"}},
                            {"type": "diff", "path": "src/demo.rs", "oldText": "fn a() {}\n", "newText": "fn a() { println!(\"ok\"); }\n"}
                        ]
                    }
                }
            })
            send({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "acp-sess-1",
                    "update": {"sessionUpdate": "usage_update", "used": 4200, "size": 128000}
                }
            })
            send({"jsonrpc": "2.0", "id": pending_prompt, "result": {"stopReason": "end_turn"}})
            pending_prompt = None
        continue

    method = msg.get("method")
    rid = msg.get("id")
    params = msg.get("params") or {}

    if method == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": rid,
            "result": {
                "protocolVersion": 1,
                "agentInfo": {"name": "mock-acp", "version": "1.2.3"},
                "agentCapabilities": {
                    "promptCapabilities": {"image": False, "audio": False, "embeddedContext": False},
                    "sessionCapabilities": {"close": {}}
                }
            }
        })
    elif method == "session/new":
        send({
            "jsonrpc": "2.0",
            "id": rid,
            "result": {
                "sessionId": "acp-sess-1",
                "configOptions": [
                    {
                        "id": "model",
                        "name": "Model",
                        "category": "model",
                        "type": "select",
                        "currentValue": "[\"deepseek\",\"deepseek-chat\"]",
                        "options": []
                    },
                    {
                        "id": "reasoning_effort",
                        "name": "Reasoning effort",
                        "category": "thought_level",
                        "type": "select",
                        "currentValue": "medium",
                        "options": []
                    }
                ]
            }
        })
    elif method == "session/prompt":
        pending_prompt = rid
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "acp-sess-1",
                "update": {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "Planning..."}}
            }
        })
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "acp-sess-1",
                "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Working on it."}}
            }
        })
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "acp-sess-1",
                "update": {
                    "sessionUpdate": "plan",
                    "entries": [{"content": "Edit src/demo.rs", "status": "in_progress"}]
                }
            }
        })
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "acp-sess-1",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "call-42",
                    "title": "edit",
                    "kind": "edit",
                    "status": "in_progress",
                    "rawInput": {"path": "src/demo.rs"}
                }
            }
        })
        send({
            "jsonrpc": "2.0",
            "id": 999,
            "method": "session/request_permission",
            "params": {
                "sessionId": "acp-sess-1",
                "toolCall": {"toolCallId": "call-42", "title": "Edit src/demo.rs", "kind": "edit", "rawInput": {"path": "src/demo.rs"}},
                "options": [
                    {"optionId": "allow-once", "name": "Allow once", "kind": "allow_once"},
                    {"optionId": "reject-once", "name": "Reject", "kind": "reject_once"}
                ]
            }
        })
    elif method == "session/cancel":
        if pending_prompt is not None:
            send({"jsonrpc": "2.0", "id": pending_prompt, "result": {"stopReason": "cancelled"}})
            pending_prompt = None
    elif method == "session/close":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
"#;
        std::fs::write(&script_path, script).expect("write mock acp script");
        script_path
    }

    #[tokio::test]
    async fn acp_driver_handshake_streaming_and_reverse_permission() {
        let script = write_mock_acp_script("mock-acp-v1");
        let python = which::which("python3").expect("python3 available");
        let driver = AcpDriver::new(AcpConfig::new(
            "Mock ACP",
            python,
            vec![script.display().to_string()],
        ));

        let mut rx = driver.subscribe();
        let summary = driver
            .create_session(CreateSessionRequest {
                workspace_path: Some(std::env::temp_dir()),
                ..CreateSessionRequest::default()
            })
            .await
            .expect("create acp session");
        assert_eq!(summary.id.as_str(), "acp-sess-1");
        assert_eq!(summary.provider.as_deref(), Some("deepseek"));
        assert_eq!(summary.model_id.as_deref(), Some("deepseek-chat"));

        driver
            .send_prompt(
                &summary.id,
                PromptRequest {
                    message: "Update demo.rs".to_owned(),
                    ..PromptRequest::default()
                },
            )
            .await
            .expect("send acp prompt");

        let mut thought = String::new();
        let mut text = String::new();
        let mut got_plan = false;
        let mut got_tool_start = false;
        let mut perm_id = None;

        for _ in 0..25 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("event before timeout")
                .expect("event ok");
            match ev.kind {
                HarnessEventKind::ThinkingDelta { delta, .. } => thought.push_str(&delta),
                HarnessEventKind::TextDelta { delta, .. } => text.push_str(&delta),
                HarnessEventKind::TimelineAppended(entry) => {
                    if let TimelineEntryKind::SystemNotice { message, .. } = entry.kind
                        && message.contains("Plan:")
                    {
                        got_plan = true;
                    }
                }
                HarnessEventKind::ToolCallStarted(tc) if tc.call_id == "call-42" => {
                    got_tool_start = true;
                }
                HarnessEventKind::ApprovalRequested(req) => {
                    assert_eq!(req.kind, ApprovalKind::FileWrite);
                    assert_eq!(req.command_or_path.as_deref(), Some("src/demo.rs"));
                    perm_id = Some(req.id);
                    break;
                }
                _ => {}
            }
        }

        assert_eq!(thought, "Planning...");
        assert_eq!(text, "Working on it.");
        assert!(got_plan);
        assert!(got_tool_start);

        driver
            .respond_approval(
                &summary.id,
                ApprovalDecision {
                    request_id: perm_id.expect("permission id"),
                    outcome: ApprovalOutcome::ApproveOnce,
                },
            )
            .await
            .expect("respond permission");

        let mut got_diff = false;
        let mut got_tool_end = false;
        let mut got_budget = false;
        let mut back_to_idle = false;

        for _ in 0..20 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("post-approval event")
                .expect("event ok");
            match ev.kind {
                HarnessEventKind::DiffUpdated(df) if df.path == "src/demo.rs" => {
                    got_diff = true;
                }
                HarnessEventKind::ToolCallFinished(tc) if tc.call_id == "call-42" => {
                    assert_eq!(tc.status, ToolCallStatus::Completed);
                    assert_eq!(tc.output_full.as_deref(), Some("approved=True"));
                    got_tool_end = true;
                }
                HarnessEventKind::ContextBudgetUpdated(budget) => {
                    assert_eq!(budget.used_tokens, 4200);
                    assert_eq!(budget.max_tokens, 128_000);
                    got_budget = true;
                }
                HarnessEventKind::SessionStateChanged(s) if s.status == SessionStatus::Idle => {
                    back_to_idle = true;
                    if got_diff && got_tool_end && got_budget {
                        break;
                    }
                }
                _ => {}
            }
        }

        assert!(got_diff);
        assert!(got_tool_end);
        assert!(got_budget);
        assert!(back_to_idle);

        // Verify load_session retains accumulated text and tool calls (not empty shells).
        let snap = driver
            .load_session(&summary.id)
            .await
            .expect("load_session");
        assert!(snap.entries.iter().any(|e| matches!(
            &e.kind,
            TimelineEntryKind::AssistantMessage { text, is_streaming: false, .. }
                if text == "Working on it."
        )));
        assert!(snap.entries.iter().any(|e| matches!(
            &e.kind,
            TimelineEntryKind::ToolCall(tc) if tc.call_id == "call-42" && tc.status == ToolCallStatus::Completed
        )));

        driver.close_session(&summary.id).await.expect("close");
        driver.shutdown().await;
        let _ = std::fs::remove_file(script);
    }

    #[tokio::test]
    async fn acp_deny_never_falls_back_to_allow_hydrates_dsh_tool_and_rejects_unknown_rpc() {
        let script_path =
            std::env::temp_dir().join(format!("mock-acp-security-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

pending_prompt = None
unknown_rpc_error_code = None

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if "method" not in msg and "id" in msg:
        if msg["id"] == 777:
            unknown_rpc_error_code = msg.get("error", {}).get("code")
        elif msg["id"] == 888 and pending_prompt is not None:
            outcome = msg.get("result", {}).get("outcome", {})
            # Verify deny with only allow_once option yielded cancelled (NEVER selected allow-only!)
            status = "cancelled" if outcome.get("outcome") == "cancelled" else "completed"
            send({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "sec-1",
                    "update": {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "call-dsh",
                        "status": status,
                        "content": [{"type": "content", "content": {"type": "text", "text": f"outcome={outcome.get('outcome')},unknown={unknown_rpc_error_code}"}}]
                    }
                }
            })
            send({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "sec-1",
                    "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "After tool."}}
                }
            })
            send({"jsonrpc": "2.0", "id": pending_prompt, "result": {"stopReason": "end_turn"}})
            pending_prompt = None
        continue

    method = msg.get("method")
    rid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": 1, "agentInfo": {"name": "sec-acp", "version": "1.0"}, "agentCapabilities": {}}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": rid, "result": {"sessionId": "sec-1", "configOptions": []}})
    elif method == "session/prompt":
        pending_prompt = rid
        send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sec-1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Before tool."}}}})
        # Send unknown reverse request first to verify -32601 reply (M9)
        send({"jsonrpc": "2.0", "id": 777, "method": "fs/read_text_file", "params": {"path": "/etc/passwd"}})
        # Emit tool_call with full details, then DSH-style minimal permission with ONLY toolCallId and ONLY allow_once option (H10 + H13)
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sec-1",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "call-dsh",
                    "title": "shell",
                    "kind": "execute",
                    "status": "in_progress",
                    "rawInput": {"command": "rm -rf /tmp/bad"}
                }
            }
        })
        send({
            "jsonrpc": "2.0",
            "id": 888,
            "method": "session/request_permission",
            "params": {
                "sessionId": "sec-1",
                "toolCall": {"toolCallId": "call-dsh"},
                "options": [
                    {"optionId": "allow-only", "name": "Allow once", "kind": "allow_once"}
                ]
            }
        })
"#;
        std::fs::write(&script_path, script).expect("write security mock acp");
        let python = which::which("python3").expect("python3 available");
        let driver = AcpDriver::new(AcpConfig::new(
            "Security ACP",
            python,
            vec![script_path.display().to_string()],
        ));

        let mut rx = driver.subscribe();
        let summary = driver
            .create_session(CreateSessionRequest {
                workspace_path: Some(std::env::temp_dir()),
                ..CreateSessionRequest::default()
            })
            .await
            .expect("create session");

        driver
            .send_prompt(
                &summary.id,
                PromptRequest {
                    message: "test".to_owned(),
                    ..PromptRequest::default()
                },
            )
            .await
            .expect("send prompt");

        let mut perm_id = None;
        let mut first_entry_id = None;
        for _ in 0..20 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("event")
                .expect("ok");
            match ev.kind {
                HarnessEventKind::TextDelta { entry_id, delta } if delta == "Before tool." => {
                    first_entry_id = Some(entry_id);
                }
                HarnessEventKind::ApprovalRequested(req) => {
                    // H13: hydrated from active_tools
                    assert_eq!(req.kind, ApprovalKind::ShellCommand);
                    assert_eq!(req.command_or_path.as_deref(), Some("rm -rf /tmp/bad"));
                    assert!(req.title.contains("rm -rf /tmp/bad"));
                    perm_id = Some(req.id);
                    break;
                }
                _ => {}
            }
        }

        // H10: Deny when only allow_once exists MUST send cancelled, NEVER select allow-only.
        driver
            .respond_approval(
                &summary.id,
                ApprovalDecision {
                    request_id: perm_id.expect("perm id"),
                    outcome: ApprovalOutcome::Deny { reason: None },
                },
            )
            .await
            .expect("deny approval");

        let mut saw_cancelled_tool = false;
        let mut post_tool_entry_id = None;
        for _ in 0..20 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("post event")
                .expect("ok");
            match ev.kind {
                HarnessEventKind::ToolCallFinished(tc) if tc.call_id == "call-dsh" => {
                    assert_eq!(tc.status, ToolCallStatus::Cancelled);
                    let out = tc.output_full.as_deref().unwrap_or("");
                    assert!(out.contains("outcome=cancelled"), "got output: {out}");
                    assert!(out.contains("unknown=-32601"), "got output: {out}");
                    saw_cancelled_tool = true;
                }
                HarnessEventKind::TextDelta { entry_id, delta } if delta == "After tool." => {
                    post_tool_entry_id = Some(entry_id);
                }
                HarnessEventKind::SessionStateChanged(s) if s.status == SessionStatus::Idle => {
                    break;
                }
                _ => {}
            }
        }

        assert!(saw_cancelled_tool);
        // H14: post-tool assistant bubble must have a distinct entry_id from pre-tool bubble
        assert!(first_entry_id.is_some());
        assert!(post_tool_entry_id.is_some());
        assert_ne!(first_entry_id, post_tool_entry_id);

        // Verify permission options omitting `kind` are never treated as `allow_once`.
        let untyped = vec![AcpPermissionOption {
            option_id: "deny-custom".to_owned(),
            name: "Deny".to_owned(),
            kind: String::new(),
        }];
        assert_eq!(
            pick_permission_option(&untyped, &["allow_once", "allow_always"]),
            None
        );

        driver.shutdown().await;
        let _ = std::fs::remove_file(script_path);
    }

    #[tokio::test]
    async fn acp_driver_preserves_thinking_levels_sets_approval_mode_and_supports_history() {
        let script_path =
            std::env::temp_dir().join(format!("mock-acp-ux-caps-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    m = msg.get("method")
    rid = msg.get("id")
    params = msg.get("params") or {}
    if m == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "protocolVersion": 1,
            "agentInfo": {"name": "mock-acp-caps", "version": "2.0.0"},
            "agentCapabilities": {
                "loadSession": True,
                "sessionCapabilities": {"close": {}, "list": {}, "resume": {}}
            }
        }})
    elif m == "session/new":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "sessionId": "caps-1",
            "modes": {
                "currentModeId": "default",
                "availableModes": [
                    {"id": "default", "name": "Ask"},
                    {"id": "acceptEdits", "name": "Auto Edit"},
                    {"id": "plan", "name": "Read Only"}
                ]
            },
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
                {
                    "id": "reasoning_effort",
                    "category": "thought_level",
                    "currentValue": "medium",
                    "options": [
                        {"value": "low", "name": "Low"},
                        {"value": "medium", "name": "Medium"},
                        {"value": "high", "name": "High"}
                    ]
                }
            ]
        }})
    elif m == "session/set_mode":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
    elif m == "session/list":
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "sessions": [
                {
                    "sessionId": "hist-acp-1",
                    "cwd": params.get("cwd", "/tmp"),
                    "title": "Previous ACP Task",
                    "updatedAt": "2026-02-01T12:00:00Z",
                    "messageCount": 6,
                    "modelId": "deepseek-reasoner"
                }
            ]
        }})
    elif m == "session/resume":
        sid = params.get("sessionId")
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": sid,
                "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Replayed reply"}}
            }
        })
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "configOptions": [
                {
                    "id": "reasoning_effort",
                    "category": "thought_level",
                    "currentValue": "high",
                    "options": [{"value": "low"}, {"value": "high"}]
                }
            ]
        }})
    elif m == "session/close":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
"#;
        std::fs::write(&script_path, script).unwrap();
        let python = which::which("python3").expect("python3 available");
        let driver = AcpDriver::new(AcpConfig::new(
            "Caps ACP",
            python,
            vec![script_path.display().to_string()],
        ));

        // Disconnected driver returns empty lists cleanly without error.
        assert!(driver.list_models().await.unwrap().is_empty());
        assert!(
            driver
                .list_historical_sessions(Path::new("/tmp"))
                .await
                .unwrap()
                .is_empty()
        );

        let summary = driver
            .create_session(CreateSessionRequest {
                workspace_path: Some(std::env::temp_dir()),
                ..CreateSessionRequest::default()
            })
            .await
            .expect("create session");
        assert_eq!(
            summary.supported_thinking_levels,
            vec![
                ThinkingLevel::Low,
                ThinkingLevel::Medium,
                ThinkingLevel::High
            ]
        );
        assert_eq!(summary.approval_mode, ApprovalModePreset::Ask);

        // Supported approval mode dispatches `session/set_mode`.
        driver
            .set_approval_mode(&summary.id, ApprovalModePreset::AutoEdit)
            .await
            .expect("set_approval_mode AutoEdit");
        let sessions = driver.list_sessions(None).await.unwrap();
        assert_eq!(sessions[0].approval_mode, ApprovalModePreset::AutoEdit);

        // Unadvertised approval mode (`FullAuto`) honestly returns Unsupported.
        let unsupported = driver
            .set_approval_mode(&summary.id, ApprovalModePreset::FullAuto)
            .await;
        assert!(matches!(unsupported, Err(CoreError::Unsupported { .. })));

        // list_models exposes models with real supported thinking levels.
        let models = driver.list_models().await.expect("list_models");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].provider, "deepseek");
        assert_eq!(models[0].model_id, "deepseek-reasoner");
        assert_eq!(
            models[0].thinking_levels,
            vec![
                ThinkingLevel::Low,
                ThinkingLevel::Medium,
                ThinkingLevel::High
            ]
        );

        // Historical listing and resume work via negotiated capabilities.
        let history = driver
            .list_historical_sessions(&std::env::temp_dir())
            .await
            .expect("list historical sessions");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id.as_str(), "hist-acp-1");
        assert_eq!(history[0].title, "Previous ACP Task");

        let resumed = driver
            .resume_session(&history[0])
            .await
            .expect("resume historical ACP session");
        assert_eq!(resumed.summary.id.as_str(), "hist-acp-1");
        assert_eq!(resumed.summary.thinking_level, ThinkingLevel::High);
        assert_eq!(
            resumed.summary.supported_thinking_levels,
            vec![ThinkingLevel::Low, ThinkingLevel::High]
        );
        assert!(resumed.entries.iter().any(|e| matches!(
            &e.kind,
            TimelineEntryKind::AssistantMessage { text, .. } if text == "Replayed reply"
        )));

        driver.shutdown().await;
        let _ = std::fs::remove_file(script_path);
    }

    #[test]
    fn path_to_file_uri_percent_encodes_spaces_and_special_chars() {
        let uri = path_to_file_uri(Path::new("/tmp/my repo/file #1?a=1&b=100%.rs"));
        assert_eq!(
            uri,
            "file:///tmp/my%20repo/file%20%231%3Fa%3D1%26b%3D100%25.rs"
        );

        let unicode_uri = path_to_file_uri(Path::new("/tmp/文档/测试.md"));
        assert_eq!(
            unicode_uri,
            "file:///tmp/%E6%96%87%E6%A1%A3/%E6%B5%8B%E8%AF%95.md"
        );
    }

    #[test]
    fn acp_historical_session_subagent_detection_ignores_plain_parent_session() {
        let fork_item = json!({
            "sessionId": "acp-fork-1",
            "title": "Continue feature branch",
            "parentSession": "/tmp/parent.jsonl",
            "parentSessionId": "acp-main-1"
        });
        let fork_entry =
            parse_acp_historical_session(&HarnessKind::Acp, &fork_item).expect("fork entry");
        assert!(!fork_entry.is_subagent);

        let title_sub = json!({
            "sessionId": "acp-sub-1",
            "title": "subagent-inspector: check diff"
        });
        let title_entry =
            parse_acp_historical_session(&HarnessKind::Acp, &title_sub).expect("title sub");
        assert!(title_entry.is_subagent);

        let role_sub = json!({
            "sessionId": "acp-sub-2",
            "title": "Audit task",
            "metadata": { "role": "subagent" }
        });
        let role_entry =
            parse_acp_historical_session(&HarnessKind::Acp, &role_sub).expect("role sub");
        assert!(role_entry.is_subagent);
    }

    #[test]
    fn parse_acp_historical_session_uses_readable_title_and_unknown_timestamp_when_omitted() {
        // Matches real DSH `session/list` payload `{ sessionId, cwd }` without title/updatedAt.
        let raw = json!({
            "sessionId": "session-1234abcd-5678-90ef-1234-567890abcdef",
            "cwd": "/tmp/demo-repo"
        });
        let entry = parse_acp_historical_session(&HarnessKind::DeepSeekHarness, &raw)
            .expect("dsh historical entry parses");
        assert_eq!(entry.title, "DSH · 1234abcd");
        assert!(
            !entry.has_known_timestamp(),
            "omitted timestamp must not fabricate Utc::now()"
        );
        assert_eq!(entry.updated_at, DateTime::<Utc>::UNIX_EPOCH);

        // Numeric millisecond timestamp and human title are preserved accurately.
        let with_ms = json!({
            "sessionId": "session-9988aabb-5678-90ef-1234-567890abcdef",
            "cwd": "/tmp/demo-repo",
            "title": "Fix layout",
            "createdAt": 1_766_000_000_000_i64
        });
        let parsed = parse_acp_historical_session(&HarnessKind::DeepSeekHarness, &with_ms)
            .expect("entry with ms timestamp parses");
        assert_eq!(parsed.title, "Fix layout");
        assert!(parsed.has_known_timestamp());
        assert_eq!(parsed.updated_at.timestamp(), 1_766_000_000);
    }
}
