//! Pi RPC JSONL driver (`pi --mode rpc`) over child stdin/stdout.
//!
//! Strictly implements the real Pi RPC wire protocol from
//! `packages/coding-agent/src/modes/rpc/{rpc-types.ts,rpc-mode.ts,jsonl.ts}`:
//! - LF-only JSONL framing (`\n`, optional trailing `\r` stripped)
//! - Correlated command requests (`prompt`, `steer`, `follow_up`, `abort`, `get_state`,
//!   `get_session_stats`, `compact`, `set_model`, `set_thinking_level`, `fork`,
//!   `get_fork_messages`, `get_tree`, `get_messages`, `set_session_name`)
//! - Streaming events (`message_start`, `message_update` -> `text_delta`/`thinking_delta`,
//!   `message_end`, `tool_execution_start/update/end`, `compaction_*`/`auto_compaction_*`,
//!   `agent_start`, `agent_end`, `agent_settled`)
//! - Bidirectional `extension_ui_request` <-> `extension_ui_response` approval bridge
//! - Independent stderr drain and reliable child process cleanup on Drop/close.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use amazme_core::{
    ApprovalDecision, ApprovalKind, ApprovalModePreset, ApprovalOutcome, ApprovalRequest,
    ContextBudget, CoreError, CoreResult, CreateSessionRequest, HarnessCapabilities, HarnessDriver,
    HarnessEvent, HarnessEventKind, HarnessKind, HarnessStatus, HistoricalSessionEntry,
    ModelCatalogEntry, NoticeLevel, PromptAttachment, PromptMode, PromptRequest, SessionId,
    SessionSnapshot, SessionStatus, SessionSummary, SessionTree, SessionTreeNode, ThinkingLevel,
    TimelineEntry, TimelineEntryKind, ToolCallState, ToolCallStatus, ToolKind,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::bridge::{BridgeEnv, format_explicit_desktop_context};
use crate::discovery::pi_capabilities;
use crate::git::current_branch;
use crate::providers::{default_pi_agent_dir, load_stateless_model_catalog, parse_model_entry};
use amazme_core::diff::parse_unified_diff;

const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const EVENT_CHANNEL_CAPACITY: usize = 512;
const MAX_HISTORICAL_SESSIONS: usize = 100;

/// Launch configuration for a Pi RPC child process.
#[derive(Debug, Clone)]
pub struct PiRpcConfig {
    pub binary_path: PathBuf,
    /// Optional extra arguments inserted before `--mode rpc` (useful for wrapper/mock scripts).
    pub extra_args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub bridge_env: Option<BridgeEnv>,
    pub rpc_timeout: Duration,
    /// Optional override for Pi's agent directory (`~/.pi/agent`), useful for isolated tests.
    pub pi_agent_dir: Option<PathBuf>,
}

impl Default for PiRpcConfig {
    fn default() -> Self {
        Self {
            binary_path: PathBuf::from("pi"),
            extra_args: Vec::new(),
            working_dir: None,
            bridge_env: None,
            rpc_timeout: DEFAULT_RPC_TIMEOUT,
            pi_agent_dir: None,
        }
    }
}

/// Decoded Pi `get_state` response data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PiRpcState {
    pub session_id: String,
    pub session_file: Option<String>,
    pub session_name: Option<String>,
    pub provider: Option<String>,
    pub model_id: Option<String>,
    pub context_window: u64,
    pub thinking_level: ThinkingLevel,
    pub is_streaming: bool,
    pub is_compacting: bool,
    pub message_count: usize,
    pub pending_message_count: usize,
}

/// Entry returned by Pi's `get_fork_messages` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PiForkMessage {
    pub entry_id: String,
    pub text: String,
}

#[derive(Debug)]
struct RpcResponseEnvelope {
    command: String,
    success: bool,
    data: Option<Value>,
    error: Option<String>,
}

impl Drop for RpcResponseEnvelope {
    fn drop(&mut self) {
        if let Some(data) = self.data.take() {
            drop_json_value_iteratively(data);
        }
    }
}

#[derive(Debug, Clone)]
struct PendingApprovalMeta {
    kind: ApprovalKind,
    options: Vec<String>,
}

struct PiSessionHandle {
    session_id: SessionId,
    /// Pi's native `sessionId` reported by `get_state` (may differ from our provisional map key).
    pi_session_id: RwLock<Option<String>>,
    /// Backing JSONL file path reported by `get_state` (`sessionFile`) or `--session`.
    session_file: RwLock<Option<PathBuf>>,
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    pending_rpc: Mutex<HashMap<String, oneshot::Sender<RpcResponseEnvelope>>>,
    pending_approvals: Mutex<HashMap<String, PendingApprovalMeta>>,
    summary: RwLock<SessionSummary>,
    timeline: RwLock<Vec<TimelineEntry>>,
    active_tools: Mutex<HashMap<String, ToolCallState>>,
    active_assistant_entry: Mutex<Option<String>>,
    pending_prompt_modes: Mutex<VecDeque<PromptMode>>,
    saw_compaction_end: AtomicBool,
    context_window_tokens: AtomicU64,
    next_req_id: AtomicU64,
    reader_task: Mutex<Option<JoinHandle<()>>>,
    stderr_task: Mutex<Option<JoinHandle<()>>>,
}

impl PiSessionHandle {
    async fn send_line(&self, value: &Value) -> CoreResult<()> {
        let mut serialized = serde_json::to_string(value)?;
        serialized.push('\n');
        let mut guard = self.stdin.lock().await;
        let stdin = guard.as_mut().ok_or_else(|| {
            CoreError::Transport(format!(
                "pi rpc stdin is closed for session `{}`",
                self.session_id
            ))
        })?;
        stdin
            .write_all(serialized.as_bytes())
            .await
            .map_err(|e| CoreError::Transport(format!("failed writing to pi rpc stdin: {e}")))?;
        stdin
            .flush()
            .await
            .map_err(|e| CoreError::Transport(format!("failed flushing pi rpc stdin: {e}")))?;
        Ok(())
    }

    async fn call_rpc(
        &self,
        mut command: Value,
        timeout: Duration,
    ) -> CoreResult<RpcResponseEnvelope> {
        let req_id = format!("req-{}", self.next_req_id.fetch_add(1, Ordering::Relaxed));
        if let Some(obj) = command.as_object_mut() {
            obj.insert("id".to_owned(), Value::String(req_id.clone()));
        }

        let (tx, rx) = oneshot::channel();
        self.pending_rpc.lock().insert(req_id.clone(), tx);

        if let Err(err) = self.send_line(&command).await {
            self.pending_rpc.lock().remove(&req_id);
            return Err(err);
        }

        let mut response = tokio::time::timeout(timeout, rx)
            .await
            .map_err(|_| {
                self.pending_rpc.lock().remove(&req_id);
                CoreError::Transport(format!(
                    "pi rpc command `{}` timed out after {}ms",
                    command
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown"),
                    timeout.as_millis()
                ))
            })?
            .map_err(|_| {
                CoreError::Transport("pi rpc child exited before responding".to_owned())
            })?;

        if !response.success {
            let msg = response
                .error
                .take()
                .unwrap_or_else(|| format!("pi rpc command `{}` failed", response.command));
            return Err(CoreError::Protocol(msg));
        }

        Ok(response)
    }

    fn shutdown_sync(&self) {
        if let Some(task) = self.reader_task.lock().take() {
            task.abort();
        }
        if let Some(task) = self.stderr_task.lock().take() {
            task.abort();
        }
        if let Ok(mut stdin_guard) = self.stdin.try_lock() {
            drop(stdin_guard.take());
        }
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.start_kill();
            let _ = child.try_wait();
        }
    }
}

impl Drop for PiSessionHandle {
    fn drop(&mut self) {
        self.shutdown_sync();
    }
}

/// Multi-session Pi RPC driver managing one `pi --mode rpc` subprocess per session.
pub struct PiRpcDriver {
    config: RwLock<PiRpcConfig>,
    sessions: RwLock<HashMap<SessionId, Arc<PiSessionHandle>>>,
    events: broadcast::Sender<HarnessEvent>,
}

impl PiRpcDriver {
    pub fn new(config: PiRpcConfig) -> Self {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            config: RwLock::new(config),
            sessions: RwLock::new(HashMap::new()),
            events,
        }
    }

    /// Attach or update the loopback bridge environment injected into newly spawned sessions.
    pub fn set_bridge_env(&self, bridge_env: Option<BridgeEnv>) {
        self.config.write().bridge_env = bridge_env;
    }

    /// Close a session and terminate its `pi --mode rpc` child process cleanly.
    pub async fn close_session(&self, session_id: &SessionId) -> CoreResult<()> {
        let handle = self
            .sessions
            .write()
            .remove(session_id)
            .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;

        Self::terminate_handle(handle).await;
        Ok(())
    }

    /// Gracefully shut down all active Pi RPC sessions, force-killing any child that ignores EOF.
    pub async fn shutdown(&self) {
        let handles: Vec<Arc<PiSessionHandle>> =
            self.sessions.write().drain().map(|(_, h)| h).collect();
        let futs = handles.into_iter().map(Self::terminate_handle);
        futures::future::join_all(futs).await;
    }

    async fn terminate_handle(handle: Arc<PiSessionHandle>) {
        // Close stdin first so Pi can trigger graceful EOF teardown.
        {
            let mut stdin_guard = handle.stdin.lock().await;
            drop(stdin_guard.take());
        }

        // Wait briefly for graceful exit, then force-kill to guarantee zero zombies.
        let child_opt = handle.child.lock().take();
        if let Some(mut child) = child_opt
            && tokio::time::timeout(Duration::from_millis(600), child.wait())
                .await
                .is_err()
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        handle.shutdown_sync();
    }

    /// Query live Pi RPC state (`get_state`) for a running session.
    pub async fn get_state(&self, session_id: &SessionId) -> CoreResult<PiRpcState> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        let resp = handle
            .call_rpc(json!({ "type": "get_state" }), timeout)
            .await?;
        let data = resp
            .data
            .as_ref()
            .ok_or_else(|| CoreError::Protocol("pi get_state returned empty data".to_owned()))?;
        let state = parse_rpc_state(data)?;
        if state.context_window > 0 {
            handle
                .context_window_tokens
                .store(state.context_window, Ordering::Relaxed);
        }
        self.apply_state_to_summary(&handle, &state);
        Ok(state)
    }

    /// Query Pi session statistics (`get_session_stats`) and map them to a real [`ContextBudget`].
    pub async fn get_session_stats(&self, session_id: &SessionId) -> CoreResult<ContextBudget> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        let resp = handle
            .call_rpc(json!({ "type": "get_session_stats" }), timeout)
            .await?;
        let data = resp.data.as_ref().ok_or_else(|| {
            CoreError::Protocol("pi get_session_stats returned empty data".to_owned())
        })?;
        let fallback_window = handle.context_window_tokens.load(Ordering::Relaxed);
        let budget = parse_session_stats_budget(data, fallback_window);

        {
            let mut summary = handle.summary.write();
            summary.context_budget = Some(budget.clone());
            summary.updated_at = Utc::now();
        }
        let _ = self.events.send(HarnessEvent {
            session_id: handle.session_id.clone(),
            harness: HarnessKind::Pi,
            timestamp: Utc::now(),
            kind: HarnessEventKind::ContextBudgetUpdated(budget.clone()),
        });
        Ok(budget)
    }

    /// Query available provider/model options (`get_available_models`) from Pi RPC.
    pub async fn get_available_models(
        &self,
        session_id: &SessionId,
    ) -> CoreResult<Vec<(String, String, String)>> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        let resp = handle
            .call_rpc(json!({ "type": "get_available_models" }), timeout)
            .await?;
        let models = resp
            .data
            .as_ref()
            .and_then(|d| d.get("models").or(Some(d)))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let provider = item
                            .get("provider")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let model_id = item
                            .get("id")
                            .or_else(|| item.get("modelId"))
                            .and_then(Value::as_str)?
                            .to_owned();
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&model_id)
                            .to_owned();
                        Some((provider, model_id, name))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(models)
    }

    /// Query forkable user messages (`get_fork_messages`) for a Pi session.
    pub async fn get_fork_messages(
        &self,
        session_id: &SessionId,
    ) -> CoreResult<Vec<PiForkMessage>> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout.min(Duration::from_secs(2));
        let resp = handle
            .call_rpc(json!({ "type": "get_fork_messages" }), timeout)
            .await?;
        let messages = resp
            .data
            .as_ref()
            .and_then(|d| d.get("messages"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let entry_id = item.get("entryId")?.as_str()?.to_owned();
                        let text = item
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        Some(PiForkMessage { entry_id, text })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(messages)
    }

    async fn get_available_model_entries(
        &self,
        session_id: &SessionId,
    ) -> CoreResult<Vec<ModelCatalogEntry>> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        let resp = handle
            .call_rpc(json!({ "type": "get_available_models" }), timeout)
            .await?;
        let entries = resp
            .data
            .as_ref()
            .and_then(|d| d.get("models").or(Some(d)))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| parse_model_entry("", item))
                    .collect()
            })
            .unwrap_or_default();
        Ok(entries)
    }

    async fn spawn_pi_session(
        &self,
        session_id: SessionId,
        cwd: Option<PathBuf>,
        initial_title: String,
        parent_session_id: Option<SessionId>,
        resume_storage_path: Option<&Path>,
    ) -> CoreResult<(Arc<PiSessionHandle>, PiRpcState)> {
        let cfg = self.config.read().clone();

        let mut cmd = Command::new(&cfg.binary_path);
        for arg in &cfg.extra_args {
            cmd.arg(arg);
        }
        if !cfg.extra_args.iter().any(|a| a == "--mode") {
            cmd.args(["--mode", "rpc"]);
        }
        if let Some(session_path) = resume_storage_path {
            cmd.arg("--session").arg(session_path);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if let Some(dir) = &cwd
            && dir.is_dir()
        {
            cmd.current_dir(dir);
        }
        if let Some(bridge_env) = &cfg.bridge_env {
            bridge_env
                .with_session_id(&session_id)
                .apply_to_command(&mut cmd);
        } else {
            cmd.env(crate::bridge::ENV_SESSION_ID, session_id.as_str());
        }

        let mut child = cmd.spawn().map_err(|err| CoreError::HarnessUnavailable {
            harness: "pi".to_owned(),
            reason: format!("failed to spawn `{}`: {err}", cfg.binary_path.display()),
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::Transport("failed to capture pi rpc stdin".to_owned()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::Transport("failed to capture pi rpc stdout".to_owned()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| CoreError::Transport("failed to capture pi rpc stderr".to_owned()))?;

        let git_branch = match &cwd {
            Some(dir) if dir.is_dir() => current_branch(dir).await.unwrap_or(None),
            _ => None,
        };
        let now = Utc::now();

        let summary = SessionSummary {
            id: session_id.clone(),
            harness: HarnessKind::Pi,
            title: initial_title,
            workspace_path: cwd,
            git_branch,
            provider: None,
            model_id: None,
            thinking_level: ThinkingLevel::Medium,
            status: SessionStatus::Idle,
            message_count: 0,
            pending_message_count: 0,
            pending_approval_count: 0,
            context_budget: None,
            parent_session_id,
            created_at: now,
            updated_at: now,
            is_pinned: false,
            has_unread: false,
            approval_mode: ApprovalModePreset::default(),
            supported_thinking_levels: pi_default_thinking_levels(),
        };

        let handle = Arc::new(PiSessionHandle {
            session_id: session_id.clone(),
            pi_session_id: RwLock::new(None),
            session_file: RwLock::new(resume_storage_path.map(Path::to_path_buf)),
            stdin: tokio::sync::Mutex::new(Some(stdin)),
            child: Mutex::new(Some(child)),
            pending_rpc: Mutex::new(HashMap::new()),
            pending_approvals: Mutex::new(HashMap::new()),
            summary: RwLock::new(summary),
            timeline: RwLock::new(Vec::new()),
            active_tools: Mutex::new(HashMap::new()),
            active_assistant_entry: Mutex::new(None),
            pending_prompt_modes: Mutex::new(VecDeque::new()),
            saw_compaction_end: AtomicBool::new(false),
            context_window_tokens: AtomicU64::new(0),
            next_req_id: AtomicU64::new(1),
            reader_task: Mutex::new(None),
            stderr_task: Mutex::new(None),
        });

        // Drain stderr independently so pipe buffers can never deadlock the child.
        let stderr_session_id = session_id.clone();
        let stderr_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line).await {
                if n == 0 {
                    break;
                }
                tracing::debug!(session = %stderr_session_id, "pi stderr: {}", line.trim_end());
                line.clear();
            }
        });
        *handle.stderr_task.lock() = Some(stderr_task);

        // Spawn strict LF-only JSONL stdout reader.
        let reader_handle = Arc::clone(&handle);
        let events_tx = self.events.clone();
        let reader_task = tokio::spawn(async move {
            run_pi_stdout_loop(reader_handle, stdout, events_tx).await;
        });
        *handle.reader_task.lock() = Some(reader_task);

        // Register before handshake so events emitted during init can resolve cleanly.
        self.sessions
            .write()
            .insert(session_id.clone(), Arc::clone(&handle));

        // Perform real `get_state` handshake.
        let handshake = async {
            let resp = handle
                .call_rpc(json!({ "type": "get_state" }), cfg.rpc_timeout)
                .await?;
            let data = resp.data.as_ref().ok_or_else(|| {
                CoreError::Protocol("pi get_state returned empty data".to_owned())
            })?;
            parse_rpc_state(data)
        }
        .await;
        let state = match handshake {
            Ok(state) => state,
            Err(err) => {
                self.sessions.write().remove(&session_id);
                handle.shutdown_sync();
                return Err(err);
            }
        };

        if state.context_window > 0 {
            handle
                .context_window_tokens
                .store(state.context_window, Ordering::Relaxed);
        }
        self.apply_state_to_summary(&handle, &state);
        Ok((handle, state))
    }

    fn require_session(&self, session_id: &SessionId) -> CoreResult<Arc<PiSessionHandle>> {
        self.sessions
            .read()
            .get(session_id)
            .cloned()
            .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))
    }

    fn apply_state_to_summary(&self, handle: &PiSessionHandle, state: &PiRpcState) {
        if !state.session_id.trim().is_empty() {
            *handle.pi_session_id.write() = Some(state.session_id.clone());
        }
        if let Some(ref file) = state.session_file
            && !file.trim().is_empty()
        {
            *handle.session_file.write() = Some(PathBuf::from(file));
        }

        let updated = {
            let mut summary = handle.summary.write();
            if let Some(name) = &state.session_name
                && !name.trim().is_empty()
            {
                summary.title = name.clone();
            }
            if state.provider.is_some() {
                summary.provider = state.provider.clone();
            }
            if state.model_id.is_some() {
                summary.model_id = state.model_id.clone();
            }
            summary.thinking_level = state.thinking_level;
            summary.message_count = state.message_count;
            summary.pending_message_count = state.pending_message_count;
            summary.status = if state.is_compacting {
                SessionStatus::Compacting
            } else if state.is_streaming {
                SessionStatus::Streaming
            } else if summary.pending_approval_count > 0 {
                SessionStatus::AwaitingApproval
            } else {
                SessionStatus::Idle
            };
            summary.updated_at = Utc::now();
            summary.clone()
        };

        let _ = self.events.send(HarnessEvent {
            session_id: handle.session_id.clone(),
            harness: HarnessKind::Pi,
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(updated),
        });
    }
    fn active_history_exclusions(&self) -> (HashSet<String>, HashSet<PathBuf>) {
        let mut active_ids = HashSet::new();
        let mut active_files = HashSet::new();
        for handle in self.sessions.read().values() {
            active_ids.insert(handle.session_id.as_str().to_owned());
            if let Some(ref pi_id) = *handle.pi_session_id.read()
                && !pi_id.trim().is_empty()
            {
                active_ids.insert(pi_id.clone());
            }
            if let Some(ref file) = *handle.session_file.read() {
                active_files.insert(file.clone());
                if let Ok(canonical) = std::fs::canonicalize(file) {
                    active_files.insert(canonical);
                }
            }
        }
        (active_ids, active_files)
    }

    fn find_active_session_for_history_entry(
        &self,
        entry: &HistoricalSessionEntry,
    ) -> Option<SessionId> {
        let sessions = self.sessions.read();
        if sessions.contains_key(&entry.id) {
            return Some(entry.id.clone());
        }
        let canonical_entry_path = entry
            .storage_path
            .as_deref()
            .and_then(|p| std::fs::canonicalize(p).ok());
        for handle in sessions.values() {
            if handle.pi_session_id.read().as_deref() == Some(entry.id.as_str()) {
                return Some(handle.session_id.clone());
            }
            if let Some(ref entry_path) = entry.storage_path
                && let Some(ref active_path) = *handle.session_file.read()
            {
                if active_path == entry_path {
                    return Some(handle.session_id.clone());
                }
                if let Some(ref canon_entry) = canonical_entry_path
                    && std::fs::canonicalize(active_path)
                        .is_ok_and(|canon_active| &canon_active == canon_entry)
                {
                    return Some(handle.session_id.clone());
                }
            }
        }
        None
    }
}

impl Drop for PiRpcDriver {
    fn drop(&mut self) {
        let handles: Vec<Arc<PiSessionHandle>> =
            self.sessions.write().drain().map(|(_, h)| h).collect();
        for handle in handles {
            handle.shutdown_sync();
        }
    }
}

#[async_trait]
impl HarnessDriver for PiRpcDriver {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Pi
    }

    fn capabilities(&self) -> HarnessCapabilities {
        pi_capabilities()
    }

    async fn status(&self) -> CoreResult<HarnessStatus> {
        let cfg = self.config.read().clone();
        let resolved = if cfg.binary_path.is_file() {
            Some(cfg.binary_path)
        } else {
            which::which(&cfg.binary_path).ok()
        };

        Ok(HarnessStatus {
            kind: HarnessKind::Pi,
            available: resolved.is_some(),
            version: None,
            binary_path: resolved,
            endpoint: None,
            message: Some("Pi JSONL RPC over stdio".to_owned()),
        })
    }

    async fn list_sessions(&self, workspace: Option<&Path>) -> CoreResult<Vec<SessionSummary>> {
        let mut list: Vec<SessionSummary> = self
            .sessions
            .read()
            .values()
            .map(|h| h.summary.read().clone())
            .filter(|summary| match workspace {
                Some(ws) => summary.workspace_path.as_deref() == Some(ws),
                None => true,
            })
            .collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        Ok(list)
    }

    async fn create_session(&self, request: CreateSessionRequest) -> CoreResult<SessionSummary> {
        let cfg = self.config.read().clone();
        let cwd = request
            .workspace_path
            .clone()
            .or_else(|| cfg.working_dir.clone());
        let provisional_id = SessionId::new(Uuid::new_v4().to_string());
        let initial_title = request
            .title
            .clone()
            .unwrap_or_else(|| "Pi Session".to_owned());

        let (handle, _state) = self
            .spawn_pi_session(
                provisional_id.clone(),
                cwd,
                initial_title,
                request.parent_session_id.clone(),
                None,
            )
            .await?;

        // Apply requested provider/model and thinking level if specified.
        if let (Some(provider), Some(model_id)) = (&request.provider, &request.model_id) {
            let _ = self.set_model(&provisional_id, provider, model_id).await;
        }
        if let Some(level) = request.thinking_level {
            let _ = self.set_thinking_level(&provisional_id, level).await;
        }
        if let Some(title) = &request.title
            && !title.trim().is_empty()
        {
            let _ = handle
                .call_rpc(
                    json!({ "type": "set_session_name", "name": title.trim() }),
                    cfg.rpc_timeout,
                )
                .await;
        }

        let final_summary = handle.summary.read().clone();
        Ok(final_summary)
    }

    async fn load_session(&self, session_id: &SessionId) -> CoreResult<SessionSnapshot> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;

        // Refresh state and prefer authoritative `get_messages` from Pi when available,
        // falling back to our locally accumulated timeline (never returning empty assistant shells).
        let _ = self.get_state(session_id).await;
        let entries = if let Ok(resp) = handle
            .call_rpc(json!({ "type": "get_messages" }), timeout)
            .await
            && let Some(msgs) = resp
                .data
                .as_ref()
                .and_then(|d| d.get("messages"))
                .and_then(Value::as_array)
        {
            let mut hydrated = pi_messages_to_timeline(session_id, msgs);
            if let Ok(fork_msgs) = self.get_fork_messages(session_id).await {
                reconcile_fork_entry_ids(&mut hydrated, &fork_msgs);
            }
            if !hydrated.is_empty() {
                *handle.timeline.write() = hydrated.clone();
                hydrated
            } else {
                handle.timeline.read().clone()
            }
        } else {
            handle.timeline.read().clone()
        };

        Ok(SessionSnapshot {
            summary: handle.summary.read().clone(),
            entries,
            active_leaf_id: None,
        })
    }

    async fn send_prompt(&self, session_id: &SessionId, request: PromptRequest) -> CoreResult<()> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;

        let mut message = String::new();
        if let Some(ctx) = &request.desktop_context {
            let formatted = format_explicit_desktop_context(ctx);
            if !formatted.is_empty() {
                message.push_str(&formatted);
                message.push_str("\n\n");
            }
        }

        let mut images = Vec::new();
        let mut file_refs = Vec::new();
        for attachment in &request.attachments {
            match attachment {
                PromptAttachment::ImageBase64 { mime_type, data } => {
                    images.push(json!({
                        "type": "image",
                        "data": data,
                        "mimeType": mime_type,
                    }));
                }
                PromptAttachment::FilePath { path } => {
                    file_refs.push(path.display().to_string());
                }
            }
        }
        if !file_refs.is_empty() {
            message.push_str("Attached files:\n");
            for path in file_refs {
                message.push_str("- ");
                message.push_str(&path);
                message.push('\n');
            }
            message.push('\n');
        }
        message.push_str(&request.message);

        let command_type = match request.mode {
            PromptMode::Normal => "prompt",
            PromptMode::Steer => "steer",
            PromptMode::FollowUp => "follow_up",
        };

        let mut payload = json!({
            "type": command_type,
            "message": message,
        });
        if !images.is_empty()
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("images".to_owned(), Value::Array(images));
        }

        handle.pending_prompt_modes.lock().push_back(request.mode);
        if let Err(err) = handle.call_rpc(payload, timeout).await {
            handle.pending_prompt_modes.lock().pop_back();
            return Err(err);
        }
        Ok(())
    }

    async fn abort(&self, session_id: &SessionId) -> CoreResult<()> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        handle.call_rpc(json!({ "type": "abort" }), timeout).await?;
        Ok(())
    }

    async fn respond_approval(
        &self,
        session_id: &SessionId,
        decision: ApprovalDecision,
    ) -> CoreResult<()> {
        let handle = self.require_session(session_id)?;
        let meta = handle.pending_approvals.lock().remove(&decision.request_id);

        let response = match &decision.outcome {
            ApprovalOutcome::Cancel => json!({
                "type": "extension_ui_response",
                "id": decision.request_id,
                "cancelled": true,
            }),
            ApprovalOutcome::ApproveOnce | ApprovalOutcome::ApproveSession => {
                if let Some(PendingApprovalMeta {
                    kind: ApprovalKind::ExtensionSelect,
                    options,
                }) = &meta
                    && let Some(first) = options.first()
                {
                    json!({
                        "type": "extension_ui_response",
                        "id": decision.request_id,
                        "value": first,
                    })
                } else {
                    json!({
                        "type": "extension_ui_response",
                        "id": decision.request_id,
                        "confirmed": true,
                    })
                }
            }
            ApprovalOutcome::Deny { .. } => {
                if matches!(
                    meta.as_ref().map(|m| m.kind),
                    Some(ApprovalKind::ExtensionSelect | ApprovalKind::ExtensionInput)
                ) {
                    json!({
                        "type": "extension_ui_response",
                        "id": decision.request_id,
                        "cancelled": true,
                    })
                } else {
                    json!({
                        "type": "extension_ui_response",
                        "id": decision.request_id,
                        "confirmed": false,
                    })
                }
            }
            ApprovalOutcome::Select { value } | ApprovalOutcome::Input { value } => json!({
                "type": "extension_ui_response",
                "id": decision.request_id,
                "value": value,
            }),
        };

        handle.send_line(&response).await?;

        let updated = {
            let mut summary = handle.summary.write();
            summary.pending_approval_count = summary.pending_approval_count.saturating_sub(1);
            if summary.pending_approval_count == 0
                && summary.status == SessionStatus::AwaitingApproval
            {
                summary.status = SessionStatus::Streaming;
            }
            summary.updated_at = Utc::now();
            summary.clone()
        };

        let now = Utc::now();
        let _ = self.events.send(HarnessEvent {
            session_id: handle.session_id.clone(),
            harness: HarnessKind::Pi,
            timestamp: now,
            kind: HarnessEventKind::ApprovalResolved {
                request_id: decision.request_id,
                outcome: decision.outcome,
            },
        });
        let _ = self.events.send(HarnessEvent {
            session_id: handle.session_id.clone(),
            harness: HarnessKind::Pi,
            timestamp: now,
            kind: HarnessEventKind::SessionStateChanged(updated),
        });
        Ok(())
    }

    async fn set_model(
        &self,
        session_id: &SessionId,
        provider: &str,
        model_id: &str,
    ) -> CoreResult<()> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        let resp = handle
            .call_rpc(
                json!({
                    "type": "set_model",
                    "provider": provider,
                    "modelId": model_id,
                }),
                timeout,
            )
            .await?;

        if let Some(cw) = resp
            .data
            .as_ref()
            .and_then(|d| d.get("contextWindow"))
            .and_then(Value::as_u64)
        {
            handle.context_window_tokens.store(cw, Ordering::Relaxed);
        }

        let updated = {
            let mut summary = handle.summary.write();
            summary.provider = Some(provider.to_owned());
            summary.model_id = Some(model_id.to_owned());
            summary.updated_at = Utc::now();
            summary.clone()
        };
        let _ = self.events.send(HarnessEvent {
            session_id: handle.session_id.clone(),
            harness: HarnessKind::Pi,
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(updated),
        });
        Ok(())
    }

    async fn set_thinking_level(
        &self,
        session_id: &SessionId,
        level: ThinkingLevel,
    ) -> CoreResult<()> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        handle
            .call_rpc(
                json!({
                    "type": "set_thinking_level",
                    "level": thinking_level_to_pi(level),
                }),
                timeout,
            )
            .await?;

        let updated = {
            let mut summary = handle.summary.write();
            summary.thinking_level = level;
            summary.updated_at = Utc::now();
            summary.clone()
        };
        let _ = self.events.send(HarnessEvent {
            session_id: handle.session_id.clone(),
            harness: HarnessKind::Pi,
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(updated),
        });
        Ok(())
    }

    async fn get_session_tree(&self, session_id: &SessionId) -> CoreResult<SessionTree> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        let mut resp = handle
            .call_rpc(json!({ "type": "get_tree" }), timeout)
            .await?;
        let data = resp
            .data
            .take()
            .ok_or_else(|| CoreError::Protocol("pi get_tree returned empty data".to_owned()))?;
        let tree = parse_pi_session_tree(&data);
        drop_json_value_iteratively(data);
        Ok(tree)
    }

    async fn fork_session(
        &self,
        session_id: &SessionId,
        entry_id: &str,
    ) -> CoreResult<SessionSummary> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;

        // Resolve local timeline UUIDs or synthetic `msg-N` IDs into real Pi tree `entryId`s
        // via `get_fork_messages` before issuing the `fork` RPC.
        let resolved_entry_id = match self.get_fork_messages(session_id).await {
            Ok(fork_msgs) if !fork_msgs.is_empty() => {
                let timeline_snapshot = handle.timeline.read().clone();
                resolve_fork_entry_id(entry_id, &timeline_snapshot, &fork_msgs)
                    .unwrap_or_else(|| entry_id.to_owned())
            }
            _ => entry_id.to_owned(),
        };

        let resp = handle
            .call_rpc(
                json!({
                    "type": "fork",
                    "entryId": resolved_entry_id,
                }),
                timeout,
            )
            .await?;

        let cancelled = resp
            .data
            .as_ref()
            .and_then(|d| d.get("cancelled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if cancelled {
            return Err(CoreError::Protocol(
                "pi fork operation was cancelled".to_owned(),
            ));
        }

        let _ = self.get_state(session_id).await?;
        // Reload messages after fork so subsequent `load_session` reflects the forked branch.
        if let Ok(msg_resp) = handle
            .call_rpc(json!({ "type": "get_messages" }), timeout)
            .await
            && let Some(msgs) = msg_resp
                .data
                .as_ref()
                .and_then(|d| d.get("messages"))
                .and_then(Value::as_array)
        {
            let mut hydrated = pi_messages_to_timeline(session_id, msgs);
            if let Ok(fork_msgs) = self.get_fork_messages(session_id).await {
                reconcile_fork_entry_ids(&mut hydrated, &fork_msgs);
            }
            *handle.timeline.write() = hydrated;
        }
        Ok(handle.summary.read().clone())
    }

    async fn compact_session(
        &self,
        session_id: &SessionId,
        instructions: Option<&str>,
    ) -> CoreResult<()> {
        let handle = self.require_session(session_id)?;
        let timeout = self.config.read().rpc_timeout;
        let mut payload = json!({ "type": "compact" });
        if let Some(inst) = instructions
            && !inst.trim().is_empty()
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert(
                "customInstructions".to_owned(),
                Value::String(inst.to_owned()),
            );
        }

        handle.saw_compaction_end.store(false, Ordering::SeqCst);
        let resp = handle.call_rpc(payload, timeout).await?;
        // Only emit fallback CompactionFinished if no `compaction_end` streaming event arrived.
        if !handle.saw_compaction_end.swap(false, Ordering::SeqCst)
            && let Some(summary_text) = resp
                .data
                .as_ref()
                .and_then(|d| d.get("summary"))
                .and_then(Value::as_str)
        {
            let _ = self.events.send(HarnessEvent {
                session_id: handle.session_id.clone(),
                harness: HarnessKind::Pi,
                timestamp: Utc::now(),
                kind: HarnessEventKind::CompactionFinished {
                    summary: summary_text.to_owned(),
                },
            });
        }
        Ok(())
    }

    async fn list_models(&self) -> CoreResult<Vec<ModelCatalogEntry>> {
        let pi_agent_dir = self.config.read().pi_agent_dir.clone();
        let latest_session_id = self
            .sessions
            .read()
            .values()
            .max_by_key(|h| h.summary.read().updated_at)
            .map(|h| h.session_id.clone());

        let mut merged = Vec::new();
        let mut seen: HashSet<(String, String)> = HashSet::new();

        if let Some(sid) = latest_session_id
            && let Ok(live_models) = self.get_available_model_entries(&sid).await
        {
            for entry in live_models {
                if seen.insert((entry.provider.clone(), entry.model_id.clone())) {
                    merged.push(entry);
                }
            }
        }

        for entry in load_stateless_model_catalog(pi_agent_dir.as_deref()) {
            if seen.insert((entry.provider.clone(), entry.model_id.clone())) {
                merged.push(entry);
            }
        }

        Ok(merged)
    }

    async fn list_historical_sessions(
        &self,
        workspace: &Path,
    ) -> CoreResult<Vec<HistoricalSessionEntry>> {
        let configured_agent_dir = self.config.read().pi_agent_dir.clone();
        let sessions_dir = resolve_pi_sessions_dir(configured_agent_dir.as_deref());
        let Some(sessions_dir) = sessions_dir else {
            return Ok(Vec::new());
        };
        let workspace_filter = workspace.to_path_buf();
        let (excluded_ids, excluded_files) = self.active_history_exclusions();

        tokio::task::spawn_blocking(move || {
            scan_pi_historical_sessions_excluding(
                &sessions_dir,
                &workspace_filter,
                &excluded_ids,
                &excluded_files,
            )
        })
        .await
        .map_err(|e| CoreError::Transport(format!("pi historical session scan failed: {e}")))?
    }

    async fn resume_session(&self, entry: &HistoricalSessionEntry) -> CoreResult<SessionSnapshot> {
        if let Some(existing_id) = self.find_active_session_for_history_entry(entry) {
            return self.load_session(&existing_id).await;
        }

        let storage_path = entry.storage_path.as_ref().ok_or_else(|| {
            CoreError::InvalidArgument(
                "historical Pi session entry is missing storage_path".to_owned(),
            )
        })?;
        if !storage_path.is_file() {
            return Err(CoreError::InvalidArgument(format!(
                "historical Pi session file does not exist: {}",
                storage_path.display()
            )));
        }

        let cfg = self.config.read().clone();
        let cwd = if entry.workspace.as_os_str().is_empty() {
            cfg.working_dir.clone()
        } else {
            Some(entry.workspace.clone())
        };
        let initial_title = if entry.title.trim().is_empty() {
            "Pi Session".to_owned()
        } else {
            entry.title.clone()
        };

        let (handle, _state) = self
            .spawn_pi_session(
                entry.id.clone(),
                cwd,
                initial_title,
                None,
                Some(storage_path),
            )
            .await?;

        let entries = if let Ok(resp) = handle
            .call_rpc(json!({ "type": "get_messages" }), cfg.rpc_timeout)
            .await
            && let Some(msgs) = resp
                .data
                .as_ref()
                .and_then(|d| d.get("messages"))
                .and_then(Value::as_array)
        {
            let mut hydrated = pi_messages_to_timeline(&entry.id, msgs);
            if let Ok(fork_msgs) = self.get_fork_messages(&entry.id).await {
                reconcile_fork_entry_ids(&mut hydrated, &fork_msgs);
            }
            *handle.timeline.write() = hydrated.clone();
            hydrated
        } else {
            handle.timeline.read().clone()
        };

        // Best-effort stats hydration so resumed sessions reflect context usage immediately.
        let _ = self.get_session_stats(&entry.id).await;

        let summary = {
            let mut summary = handle.summary.write();
            if summary.message_count == 0 && !entries.is_empty() {
                summary.message_count = entries.len();
            }
            if summary.model_id.is_none() {
                summary.model_id = entry.model_id.clone();
            }
            summary.updated_at = Utc::now();
            summary.clone()
        };

        let _ = self.events.send(HarnessEvent {
            session_id: entry.id.clone(),
            harness: HarnessKind::Pi,
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(summary.clone()),
        });

        Ok(SessionSnapshot {
            summary,
            entries,
            active_leaf_id: None,
        })
    }

    async fn rename_session(&self, id: &SessionId, title: &str) -> CoreResult<()> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidArgument(
                "session title cannot be empty".to_owned(),
            ));
        }

        let handle = self.require_session(id)?;
        let timeout = self.config.read().rpc_timeout;
        handle
            .call_rpc(
                json!({
                    "type": "set_session_name",
                    "name": trimmed,
                }),
                timeout,
            )
            .await?;

        let updated = {
            let mut summary = handle.summary.write();
            summary.title = trimmed.to_owned();
            summary.updated_at = Utc::now();
            summary.clone()
        };
        let _ = self.events.send(HarnessEvent {
            session_id: handle.session_id.clone(),
            harness: HarnessKind::Pi,
            timestamp: Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(updated),
        });
        Ok(())
    }

    fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
        self.events.subscribe()
    }
}

async fn run_pi_stdout_loop(
    handle: Arc<PiSessionHandle>,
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
                    tracing::warn!(session = %handle.session_id, "ignoring non-UTF-8 pi stdout line");
                    continue;
                };
                match parse_pi_stdout_json(line_str) {
                    Ok(mut msg) => {
                        dispatch_pi_message(&handle, &events, &mut msg);
                        drop_json_value_iteratively(msg);
                    }
                    Err(err) => {
                        let preview = prefix_slice(line_str, 200);
                        tracing::warn!(
                            session = %handle.session_id,
                            line_len = line_str.len(),
                            error = %err,
                            preview = %preview,
                            "解析 Pi stdout JSON 失败，已忽略该行"
                        );
                    }
                }
            }
            Err(err) => {
                tracing::warn!(session = %handle.session_id, "pi stdout read error: {err}");
                break;
            }
        }
    }

    // Fail any pending RPC calls cleanly on EOF.
    let pending: Vec<_> = handle.pending_rpc.lock().drain().collect();
    for (_id, tx) in pending {
        drop(tx);
    }

    {
        let mut summary = handle.summary.write();
        summary.status = SessionStatus::Disconnected;
        summary.updated_at = Utc::now();
    }
    let _ = events.send(HarnessEvent {
        session_id: handle.session_id.clone(),
        harness: HarnessKind::Pi,
        timestamp: Utc::now(),
        kind: HarnessEventKind::Disconnected {
            reason: "pi rpc process exited".to_owned(),
        },
    });
}

fn dispatch_pi_message(
    handle: &PiSessionHandle,
    events: &broadcast::Sender<HarnessEvent>,
    msg: &mut Value,
) {
    let Some(msg_type) = msg.get("type").and_then(Value::as_str).map(str::to_owned) else {
        return;
    };

    match msg_type.as_str() {
        "response" => {
            let id = msg.get("id").and_then(Value::as_str).map(str::to_owned);
            let command = msg
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned();
            let success = msg.get("success").and_then(Value::as_bool).unwrap_or(false);
            let error = msg.get("error").and_then(Value::as_str).map(str::to_owned);
            // 直接移出 data 避免对深嵌套树响应执行递归 clone。
            let data = msg.as_object_mut().and_then(|obj| obj.remove("data"));
            let envelope = RpcResponseEnvelope {
                command,
                success,
                data,
                error,
            };
            if let Some(id) = id
                && let Some(tx) = handle.pending_rpc.lock().remove(&id)
            {
                let _ = tx.send(envelope);
            }
        }
        "extension_ui_request" => handle_pi_extension_ui_request(handle, events, msg),
        "agent_start" => {
            update_session_status(handle, events, SessionStatus::Streaming);
        }
        "agent_end" | "agent_settled" => {
            finalize_active_assistant_entry(handle, events, None);
            update_session_status(handle, events, SessionStatus::Idle);
        }
        "message_start" => {
            if let Some(message) = msg.get("message") {
                let role = message.get("role").and_then(Value::as_str).unwrap_or("");
                if role == "assistant" {
                    let entry_id = Uuid::new_v4().to_string();
                    *handle.active_assistant_entry.lock() = Some(entry_id.clone());
                    let entry = TimelineEntry {
                        id: entry_id,
                        session_id: handle.session_id.clone(),
                        parent_id: None,
                        timestamp: Utc::now(),
                        kind: TimelineEntryKind::AssistantMessage {
                            text: String::new(),
                            thinking: None,
                            is_streaming: true,
                            model_id: handle.summary.read().model_id.clone(),
                            usage: None,
                        },
                    };
                    handle.timeline.write().push(entry.clone());
                    emit_event(handle, events, HarnessEventKind::TimelineAppended(entry));
                } else if role == "user" {
                    let text = extract_content_text(message.get("content"));
                    let mode = handle
                        .pending_prompt_modes
                        .lock()
                        .pop_front()
                        .unwrap_or(PromptMode::Normal);
                    let entry = TimelineEntry {
                        id: Uuid::new_v4().to_string(),
                        session_id: handle.session_id.clone(),
                        parent_id: None,
                        timestamp: parse_pi_timestamp(message.get("timestamp")),
                        kind: TimelineEntryKind::UserMessage {
                            text,
                            attachments: Vec::new(),
                            mode,
                        },
                    };
                    handle.timeline.write().push(entry.clone());
                    emit_event(handle, events, HarnessEventKind::TimelineAppended(entry));
                }
            }
        }
        "message_update" => {
            if let Some(usage) = msg.get("usage")
                && let Some(budget) =
                    parse_usage_budget(usage, handle.context_window_tokens.load(Ordering::Relaxed))
            {
                let changed = {
                    let mut summary = handle.summary.write();
                    if summary.context_budget.as_ref() != Some(&budget) {
                        summary.context_budget = Some(budget.clone());
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    emit_event(
                        handle,
                        events,
                        HarnessEventKind::ContextBudgetUpdated(budget),
                    );
                }
            }

            if let Some(ame) = msg.get("assistantMessageEvent") {
                let ame_type = ame.get("type").and_then(Value::as_str).unwrap_or("");
                match ame_type {
                    "text_delta" => {
                        if let Some(delta) = ame.get("delta").and_then(Value::as_str)
                            && !delta.is_empty()
                        {
                            let entry_id = ensure_active_assistant_entry(handle, events);
                            append_pi_assistant_text(handle, &entry_id, delta);
                            emit_event(
                                handle,
                                events,
                                HarnessEventKind::TextDelta {
                                    entry_id,
                                    delta: delta.to_owned(),
                                },
                            );
                        }
                    }
                    "thinking_delta" => {
                        if let Some(delta) = ame.get("delta").and_then(Value::as_str)
                            && !delta.is_empty()
                        {
                            let entry_id = ensure_active_assistant_entry(handle, events);
                            append_pi_assistant_thinking(handle, &entry_id, delta);
                            emit_event(
                                handle,
                                events,
                                HarnessEventKind::ThinkingDelta {
                                    entry_id,
                                    delta: delta.to_owned(),
                                },
                            );
                        }
                    }
                    "error" => {
                        let err_msg = ame
                            .get("error")
                            .and_then(|e| e.get("errorMessage"))
                            .and_then(Value::as_str)
                            .or_else(|| ame.get("reason").and_then(Value::as_str))
                            .unwrap_or("assistant generation error")
                            .to_owned();
                        emit_event(
                            handle,
                            events,
                            HarnessEventKind::Error {
                                code: "pi_assistant_error".to_owned(),
                                message: err_msg,
                                recoverable: true,
                            },
                        );
                    }
                    _ => {}
                }
            }
        }
        "message_end" => {
            if let Some(usage) = msg.get("message").and_then(|m| m.get("usage"))
                && let Some(budget) =
                    parse_usage_budget(usage, handle.context_window_tokens.load(Ordering::Relaxed))
            {
                let changed = {
                    let mut summary = handle.summary.write();
                    if summary.context_budget.as_ref() != Some(&budget) {
                        summary.context_budget = Some(budget.clone());
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    emit_event(
                        handle,
                        events,
                        HarnessEventKind::ContextBudgetUpdated(budget),
                    );
                }
            }
            if let Some(message) = msg.get("message")
                && message.get("role").and_then(Value::as_str) == Some("assistant")
            {
                finalize_active_assistant_entry(handle, events, Some(message));
            }
        }
        "tool_execution_start" => {
            // Finalize any still-streaming assistant bubble before the tool card so it never
            // stays stuck showing "Streaming" while tools run or await approval.
            finalize_active_assistant_entry(handle, events, None);

            let call_id = msg
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("tool-unknown")
                .to_owned();
            let name = msg
                .get("toolName")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_owned();
            let raw_input = msg.get("args").cloned().unwrap_or(Value::Null);
            let now = Utc::now();
            let state = ToolCallState {
                call_id: call_id.clone(),
                kind: infer_tool_kind(&name),
                title: build_tool_title(&name, &raw_input),
                name,
                status: ToolCallStatus::Running,
                raw_input,
                output_preview: None,
                output_full: None,
                diff: None,
                sandbox: None,
                is_error: false,
                started_at: now,
                finished_at: None,
                duration_ms: None,
            };
            handle.active_tools.lock().insert(call_id, state.clone());
            upsert_pi_tool_timeline(handle, state.clone(), now);
            emit_event(handle, events, HarnessEventKind::ToolCallStarted(state));
        }
        "tool_execution_update" => {
            let call_id = msg
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("tool-unknown")
                .to_owned();
            let chunk = extract_tool_result_text(msg.get("partialResult"));
            if !chunk.is_empty() {
                emit_event(
                    handle,
                    events,
                    HarnessEventKind::ToolCallOutputDelta { call_id, chunk },
                );
            }
        }
        "tool_execution_end" => {
            let call_id = msg
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("tool-unknown")
                .to_owned();
            let name = msg
                .get("toolName")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_owned();
            let is_error = msg.get("isError").and_then(Value::as_bool).unwrap_or(false);
            let now = Utc::now();
            let output_text = extract_tool_result_text(msg.get("result"));
            let output_preview = if output_text.is_empty() {
                None
            } else {
                Some(truncate_preview(&output_text, 400))
            };
            let output_full = if output_text.is_empty() {
                None
            } else {
                Some(output_text)
            };

            let diff = msg
                .get("result")
                .and_then(|r| r.get("details"))
                .and_then(|d| d.get("patch").or_else(|| d.get("diff")))
                .and_then(Value::as_str)
                .and_then(|patch| parse_unified_diff(patch).into_iter().next());

            let prev = handle.active_tools.lock().remove(&call_id);
            let started_at = prev.as_ref().map(|p| p.started_at).unwrap_or(now);
            let duration_ms = msg
                .get("durationMs")
                .and_then(Value::as_u64)
                .or_else(|| (now - started_at).num_milliseconds().try_into().ok());

            let finished = ToolCallState {
                call_id,
                kind: prev
                    .as_ref()
                    .map(|p| p.kind)
                    .unwrap_or_else(|| infer_tool_kind(&name)),
                title: prev.as_ref().and_then(|p| p.title.clone()),
                name,
                status: if is_error {
                    ToolCallStatus::Failed
                } else {
                    ToolCallStatus::Completed
                },
                raw_input: prev.map(|p| p.raw_input).unwrap_or(Value::Null),
                output_preview,
                output_full,
                diff: diff.clone(),
                sandbox: None,
                is_error,
                started_at,
                finished_at: Some(now),
                duration_ms,
            };

            upsert_pi_tool_timeline(handle, finished.clone(), now);
            if let Some(diff_file) = diff {
                emit_event(handle, events, HarnessEventKind::DiffUpdated(diff_file));
            }
            emit_event(handle, events, HarnessEventKind::ToolCallFinished(finished));
        }
        "compaction_start" | "auto_compaction_start" => {
            update_session_status(handle, events, SessionStatus::Compacting);
            emit_event(handle, events, HarnessEventKind::CompactionStarted);
        }
        "compaction_end" | "auto_compaction_end" => {
            handle.saw_compaction_end.store(true, Ordering::SeqCst);
            let summary = msg
                .get("result")
                .and_then(|r| r.get("summary"))
                .and_then(Value::as_str)
                .or_else(|| msg.get("errorMessage").and_then(Value::as_str))
                .unwrap_or("Context compacted")
                .to_owned();
            update_session_status(handle, events, SessionStatus::Idle);
            emit_event(
                handle,
                events,
                HarnessEventKind::CompactionFinished { summary },
            );
        }
        "thinking_level_changed" => {
            if let Some(level_str) = msg.get("level").and_then(Value::as_str) {
                let updated = {
                    let mut summary = handle.summary.write();
                    summary.thinking_level = pi_to_thinking_level(level_str);
                    summary.updated_at = Utc::now();
                    summary.clone()
                };
                emit_event(
                    handle,
                    events,
                    HarnessEventKind::SessionStateChanged(updated),
                );
            }
        }
        "session_info_changed" => {
            if let Some(name) = msg.get("name").and_then(Value::as_str)
                && !name.trim().is_empty()
            {
                let updated = {
                    let mut summary = handle.summary.write();
                    summary.title = name.to_owned();
                    summary.updated_at = Utc::now();
                    summary.clone()
                };
                emit_event(
                    handle,
                    events,
                    HarnessEventKind::SessionStateChanged(updated),
                );
            }
        }
        "extension_error" => {
            let message = msg
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("extension error")
                .to_owned();
            emit_event(
                handle,
                events,
                HarnessEventKind::Error {
                    code: "pi_extension_error".to_owned(),
                    message,
                    recoverable: true,
                },
            );
        }
        "auto_retry_start" => {
            let attempt = msg.get("attempt").and_then(Value::as_u64).unwrap_or(1);
            let max_attempts = msg.get("maxAttempts").and_then(Value::as_u64).unwrap_or(1);
            let err_msg = msg
                .get("errorMessage")
                .and_then(Value::as_str)
                .unwrap_or("retrying");
            let entry = TimelineEntry {
                id: Uuid::new_v4().to_string(),
                session_id: handle.session_id.clone(),
                parent_id: None,
                timestamp: Utc::now(),
                kind: TimelineEntryKind::SystemNotice {
                    level: NoticeLevel::Warning,
                    message: format!("Auto-retry {attempt}/{max_attempts}: {err_msg}"),
                },
            };
            handle.timeline.write().push(entry.clone());
            emit_event(handle, events, HarnessEventKind::TimelineAppended(entry));
        }
        _ => {}
    }
}

fn handle_pi_extension_ui_request(
    handle: &PiSessionHandle,
    events: &broadcast::Sender<HarnessEvent>,
    msg: &Value,
) {
    let id = msg
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");

    match method {
        "confirm" | "select" | "input" | "editor" => {
            let kind = match method {
                "confirm" => ApprovalKind::ExtensionConfirm,
                "select" => ApprovalKind::ExtensionSelect,
                _ => ApprovalKind::ExtensionInput,
            };
            let title = msg
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Confirmation Required")
                .to_owned();
            let description = msg
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| msg.get("prefill").and_then(Value::as_str))
                .unwrap_or("")
                .to_owned();
            let options: Vec<String> = msg
                .get("options")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let placeholder = msg
                .get("placeholder")
                .and_then(Value::as_str)
                .or_else(|| msg.get("prefill").and_then(Value::as_str))
                .map(str::to_owned);
            let timeout_ms = msg.get("timeout").and_then(Value::as_u64);

            handle.pending_approvals.lock().insert(
                id.clone(),
                PendingApprovalMeta {
                    kind,
                    options: options.clone(),
                },
            );

            let req = ApprovalRequest {
                id,
                session_id: handle.session_id.clone(),
                tool_call_id: None,
                kind,
                title,
                description,
                command_or_path: None,
                diff_preview: None,
                options,
                placeholder,
                timeout_ms,
                created_at: Utc::now(),
                resolution: None,
            };

            let updated = {
                let mut summary = handle.summary.write();
                summary.pending_approval_count += 1;
                summary.status = SessionStatus::AwaitingApproval;
                summary.updated_at = Utc::now();
                summary.clone()
            };
            emit_event(handle, events, HarnessEventKind::ApprovalRequested(req));
            emit_event(
                handle,
                events,
                HarnessEventKind::SessionStateChanged(updated),
            );
        }
        "notify" => {
            let level = match msg.get("notifyType").and_then(Value::as_str) {
                Some("warning") => NoticeLevel::Warning,
                Some("error") => NoticeLevel::Error,
                _ => NoticeLevel::Info,
            };
            let message = msg
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let entry = TimelineEntry {
                id,
                session_id: handle.session_id.clone(),
                parent_id: None,
                timestamp: Utc::now(),
                kind: TimelineEntryKind::SystemNotice { level, message },
            };
            handle.timeline.write().push(entry.clone());
            emit_event(handle, events, HarnessEventKind::TimelineAppended(entry));
        }
        "setStatus" => {
            if let Some(key) = msg.get("statusKey").and_then(Value::as_str) {
                let text = msg
                    .get("statusText")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                emit_event(
                    handle,
                    events,
                    HarnessEventKind::ExtensionStatus {
                        key: key.to_owned(),
                        text,
                    },
                );
            }
        }
        "setWidget" => {
            if let Some(key) = msg.get("widgetKey").and_then(Value::as_str) {
                let lines = msg.get("widgetLines").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                });
                emit_event(
                    handle,
                    events,
                    HarnessEventKind::ExtensionWidget {
                        key: key.to_owned(),
                        lines,
                    },
                );
            }
        }
        "setTitle" => {
            if let Some(title) = msg.get("title").and_then(Value::as_str) {
                let updated = {
                    let mut summary = handle.summary.write();
                    summary.title = title.to_owned();
                    summary.updated_at = Utc::now();
                    summary.clone()
                };
                emit_event(
                    handle,
                    events,
                    HarnessEventKind::SessionStateChanged(updated),
                );
            }
        }
        _ => {}
    }
}

fn ensure_active_assistant_entry(
    handle: &PiSessionHandle,
    events: &broadcast::Sender<HarnessEvent>,
) -> String {
    let mut guard = handle.active_assistant_entry.lock();
    if let Some(existing) = guard.as_ref() {
        return existing.clone();
    }
    let entry_id = Uuid::new_v4().to_string();
    *guard = Some(entry_id.clone());
    drop(guard);

    let entry = TimelineEntry {
        id: entry_id.clone(),
        session_id: handle.session_id.clone(),
        parent_id: None,
        timestamp: Utc::now(),
        kind: TimelineEntryKind::AssistantMessage {
            text: String::new(),
            thinking: None,
            is_streaming: true,
            model_id: handle.summary.read().model_id.clone(),
            usage: None,
        },
    };
    handle.timeline.write().push(entry.clone());
    emit_event(handle, events, HarnessEventKind::TimelineAppended(entry));
    entry_id
}

fn append_pi_assistant_text(handle: &PiSessionHandle, entry_id: &str, delta: &str) {
    if let Some(entry) = handle
        .timeline
        .write()
        .iter_mut()
        .rev()
        .find(|e| e.id == entry_id)
        && let TimelineEntryKind::AssistantMessage { text, .. } = &mut entry.kind
    {
        text.push_str(delta);
    }
}

fn append_pi_assistant_thinking(handle: &PiSessionHandle, entry_id: &str, delta: &str) {
    if let Some(entry) = handle
        .timeline
        .write()
        .iter_mut()
        .rev()
        .find(|e| e.id == entry_id)
        && let TimelineEntryKind::AssistantMessage { thinking, .. } = &mut entry.kind
    {
        thinking.get_or_insert_with(String::new).push_str(delta);
    }
}

fn finalize_active_assistant_entry(
    handle: &PiSessionHandle,
    events: &broadcast::Sender<HarnessEvent>,
    message: Option<&Value>,
) {
    let Some(entry_id) = handle.active_assistant_entry.lock().take() else {
        return;
    };
    let finalized = {
        let mut timeline = handle.timeline.write();
        timeline
            .iter_mut()
            .rev()
            .find(|e| e.id == entry_id)
            .map(|entry| {
                if let TimelineEntryKind::AssistantMessage {
                    text,
                    thinking,
                    is_streaming,
                    ..
                } = &mut entry.kind
                {
                    *is_streaming = false;
                    if let Some(msg) = message {
                        let full_text = extract_content_text(msg.get("content"));
                        if !full_text.is_empty() && text.is_empty() {
                            *text = full_text;
                        }
                        if thinking.is_none()
                            && let Some(full_thought) = extract_thinking_text(msg.get("content"))
                        {
                            *thinking = Some(full_thought);
                        }
                    }
                }
                entry.clone()
            })
    };
    if let Some(entry) = finalized {
        emit_event(handle, events, HarnessEventKind::TimelineAppended(entry));
    }
}

fn upsert_pi_tool_timeline(
    handle: &PiSessionHandle,
    state: ToolCallState,
    timestamp: DateTime<Utc>,
) {
    let entry_id = format!("tool:{}", state.call_id);
    let mut timeline = handle.timeline.write();
    if let Some(existing) = timeline.iter_mut().rev().find(|e| e.id == entry_id) {
        existing.timestamp = timestamp;
        existing.kind = TimelineEntryKind::ToolCall(state);
    } else {
        timeline.push(TimelineEntry {
            id: entry_id,
            session_id: handle.session_id.clone(),
            parent_id: None,
            timestamp,
            kind: TimelineEntryKind::ToolCall(state),
        });
    }
}

fn update_session_status(
    handle: &PiSessionHandle,
    events: &broadcast::Sender<HarnessEvent>,
    status: SessionStatus,
) {
    let updated = {
        let mut summary = handle.summary.write();
        summary.status = status;
        summary.updated_at = Utc::now();
        summary.clone()
    };
    emit_event(
        handle,
        events,
        HarnessEventKind::SessionStateChanged(updated),
    );
}

fn emit_event(
    handle: &PiSessionHandle,
    events: &broadcast::Sender<HarnessEvent>,
    kind: HarnessEventKind,
) {
    let _ = events.send(HarnessEvent {
        session_id: handle.session_id.clone(),
        harness: HarnessKind::Pi,
        timestamp: Utc::now(),
        kind,
    });
}

fn parse_rpc_state(data: &Value) -> CoreResult<PiRpcState> {
    let session_id = data
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("pi-session")
        .to_owned();
    let model = data.get("model");
    let provider = model
        .and_then(|m| m.get("provider"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let model_id = model
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let context_window = model
        .and_then(|m| m.get("contextWindow"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let thinking_level = data
        .get("thinkingLevel")
        .and_then(Value::as_str)
        .map(pi_to_thinking_level)
        .unwrap_or(ThinkingLevel::Medium);

    Ok(PiRpcState {
        session_id,
        session_file: data
            .get("sessionFile")
            .and_then(Value::as_str)
            .map(str::to_owned),
        session_name: data
            .get("sessionName")
            .and_then(Value::as_str)
            .map(str::to_owned),
        provider,
        model_id,
        context_window,
        thinking_level,
        is_streaming: data
            .get("isStreaming")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        is_compacting: data
            .get("isCompacting")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        message_count: data
            .get("messageCount")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        pending_message_count: data
            .get("pendingMessageCount")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
    })
}

fn parse_session_stats_budget(data: &Value, fallback_window: u64) -> ContextBudget {
    let tokens = data.get("tokens");
    let input_tokens = tokens
        .and_then(|t| t.get("input"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = tokens
        .and_then(|t| t.get("output"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read_tokens = tokens
        .and_then(|t| t.get("cacheRead"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_write_tokens = tokens
        .and_then(|t| t.get("cacheWrite"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_tokens = tokens
        .and_then(|t| t.get("total"))
        .and_then(Value::as_u64)
        .unwrap_or(input_tokens + output_tokens + cache_read_tokens + cache_write_tokens);

    let ctx_usage = data.get("contextUsage");
    let used_tokens = ctx_usage
        .and_then(|c| c.get("tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(total_tokens);
    let max_tokens = ctx_usage
        .and_then(|c| c.get("contextWindow"))
        .and_then(Value::as_u64)
        .unwrap_or(fallback_window);
    let cost_usd = data.get("cost").and_then(Value::as_f64);

    ContextBudget {
        used_tokens,
        max_tokens,
        window_tokens: max_tokens,
        system_tokens: 0,
        history_tokens: input_tokens,
        tool_output_tokens: 0,
        image_tokens: 0,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        cost_usd,
    }
}

fn parse_usage_budget(usage: &Value, fallback_window: u64) -> Option<ContextBudget> {
    let input_tokens = usage.get("input").and_then(Value::as_u64).unwrap_or(0);
    let output_tokens = usage.get("output").and_then(Value::as_u64).unwrap_or(0);
    let cache_read_tokens = usage.get("cacheRead").and_then(Value::as_u64).unwrap_or(0);
    let cache_write_tokens = usage.get("cacheWrite").and_then(Value::as_u64).unwrap_or(0);
    let total = usage
        .get("totalTokens")
        .or_else(|| usage.get("total"))
        .and_then(Value::as_u64)
        .unwrap_or(input_tokens + output_tokens + cache_read_tokens + cache_write_tokens);

    if total == 0 && input_tokens == 0 && output_tokens == 0 {
        return None;
    }

    let cost_usd = usage.get("cost").and_then(|c| {
        c.get("total")
            .and_then(Value::as_f64)
            .or_else(|| c.as_f64())
    });

    Some(ContextBudget {
        used_tokens: total,
        max_tokens: fallback_window,
        window_tokens: fallback_window,
        system_tokens: 0,
        history_tokens: input_tokens,
        tool_output_tokens: 0,
        image_tokens: 0,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        cost_usd,
    })
}

/// 迭代释放任意深度的 `serde_json::Value`，避免默认递归 `Drop` 在深嵌套树上爆栈。
fn drop_json_value_iteratively(root: Value) {
    let mut stack = vec![root];
    while let Some(val) = stack.pop() {
        match val {
            Value::Array(arr) => stack.extend(arr),
            Value::Object(map) => stack.extend(map.into_values()),
            _ => {}
        }
    }
}

/// 解析 Pi stdout 单行 JSON。
///
/// 常规行直接走 `serde_json::from_str` 保持高性能；当触发 `serde_json` 默认 128 层递归上限
/// （如长会话 `get_tree` 深嵌套树响应）时，回退至显式堆栈迭代解析器，既解除 128 层限制，
/// 又避免递归反序列化在深树上导致栈溢出。
fn parse_pi_stdout_json(line_str: &str) -> Result<Value, String> {
    match serde_json::from_str::<Value>(line_str) {
        Ok(value) => Ok(value),
        Err(err) => {
            let err_msg = err.to_string();
            if err_msg.contains("recursion limit") {
                parse_json_value_iterative(line_str)
            } else {
                Err(err_msg)
            }
        }
    }
}

fn parse_json_value_iterative(input: &str) -> Result<Value, String> {
    enum JsonFrame {
        Array(Vec<Value>),
        Object {
            map: serde_json::Map<String, Value>,
            key: Option<String>,
        },
    }

    struct FrameStack(Vec<JsonFrame>);

    impl Drop for FrameStack {
        fn drop(&mut self) {
            if self.0.is_empty() {
                return;
            }
            let mut drop_stack = Vec::new();
            for frame in self.0.drain(..) {
                match frame {
                    JsonFrame::Array(arr) => drop_stack.extend(arr),
                    JsonFrame::Object { map, .. } => drop_stack.extend(map.into_values()),
                }
            }
            while let Some(val) = drop_stack.pop() {
                match val {
                    Value::Array(arr) => drop_stack.extend(arr),
                    Value::Object(map) => drop_stack.extend(map.into_values()),
                    _ => {}
                }
            }
        }
    }

    struct RootSlot(Option<Value>);

    impl Drop for RootSlot {
        fn drop(&mut self) {
            if let Some(val) = self.0.take() {
                drop_json_value_iteratively(val);
            }
        }
    }

    enum JsonExpect {
        Value,
        ArrayValueOrEnd,
        ObjectKeyOrEnd,
        ObjectKey,
        ObjectColon,
        AfterValue,
    }

    fn skip_ws(bytes: &[u8], pos: &mut usize) {
        while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\r' | b'\n') {
            *pos += 1;
        }
    }

    fn scan_json_string(input: &str, pos: &mut usize) -> Result<String, String> {
        let bytes = input.as_bytes();
        if bytes.get(*pos) != Some(&b'"') {
            return Err(format!("位置 {} 处期望 JSON 字符串起始引号", *pos));
        }
        let start = *pos;
        *pos += 1;
        while *pos < bytes.len() {
            match bytes[*pos] {
                b'\\' => {
                    *pos += 2;
                    if *pos > bytes.len() {
                        return Err("JSON 字符串转义序列未闭合".to_owned());
                    }
                }
                b'"' => {
                    *pos += 1;
                    return serde_json::from_str::<String>(&input[start..*pos])
                        .map_err(|e| format!("无效的 JSON 字符串: {e}"));
                }
                _ => {
                    *pos += 1;
                }
            }
        }
        Err("JSON 字符串缺少结束引号".to_owned())
    }

    fn scan_json_number(input: &str, pos: &mut usize) -> Result<Value, String> {
        let bytes = input.as_bytes();
        let start = *pos;
        while *pos < bytes.len()
            && matches!(bytes[*pos], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
        {
            *pos += 1;
        }
        serde_json::from_str::<serde_json::Number>(&input[start..*pos])
            .map(Value::Number)
            .map_err(|e| format!("无效的 JSON 数字: {e}"))
    }

    fn attach_value(
        frames: &mut FrameStack,
        root: &mut RootSlot,
        value: Value,
    ) -> Result<(), String> {
        match frames.0.last_mut() {
            Some(JsonFrame::Array(arr)) => {
                arr.push(value);
                Ok(())
            }
            Some(JsonFrame::Object { map, key }) => {
                let Some(field_key) = key.take() else {
                    drop_json_value_iteratively(value);
                    return Err("JSON 对象值缺少对应的键名".to_owned());
                };
                map.insert(field_key, value);
                Ok(())
            }
            None => {
                if let Some(prev) = root.0.replace(value) {
                    drop_json_value_iteratively(prev);
                }
                Ok(())
            }
        }
    }

    let bytes = input.as_bytes();
    let mut pos = 0usize;
    let mut frames = FrameStack(Vec::new());
    let mut root = RootSlot(None);
    let mut expect = JsonExpect::Value;

    loop {
        skip_ws(bytes, &mut pos);
        match expect {
            JsonExpect::AfterValue => {
                if frames.0.is_empty() {
                    if pos == bytes.len() {
                        return root.0.take().ok_or_else(|| "JSON 输入为空".to_owned());
                    }
                    return Err(format!("位置 {pos} 处存在多余尾部字符"));
                }
                let Some(&byte) = bytes.get(pos) else {
                    return Err("JSON 容器未闭合即到达输入末尾".to_owned());
                };
                match frames.0.last() {
                    Some(JsonFrame::Array(_)) => match byte {
                        b',' => {
                            pos += 1;
                            expect = JsonExpect::Value;
                        }
                        b']' => {
                            pos += 1;
                            if let Some(JsonFrame::Array(arr)) = frames.0.pop() {
                                attach_value(&mut frames, &mut root, Value::Array(arr))?;
                            }
                            expect = JsonExpect::AfterValue;
                        }
                        _ => return Err(format!("位置 {pos} 处期望 `,` 或 `]`")),
                    },
                    Some(JsonFrame::Object { .. }) => match byte {
                        b',' => {
                            pos += 1;
                            expect = JsonExpect::ObjectKey;
                        }
                        b'}' => {
                            pos += 1;
                            if let Some(JsonFrame::Object { map, .. }) = frames.0.pop() {
                                attach_value(&mut frames, &mut root, Value::Object(map))?;
                            }
                            expect = JsonExpect::AfterValue;
                        }
                        _ => return Err(format!("位置 {pos} 处期望 `,` 或 `}}`")),
                    },
                    None => unreachable!(),
                }
            }
            JsonExpect::ArrayValueOrEnd => {
                if bytes.get(pos) == Some(&b']') {
                    pos += 1;
                    if let Some(JsonFrame::Array(arr)) = frames.0.pop() {
                        attach_value(&mut frames, &mut root, Value::Array(arr))?;
                    }
                    expect = JsonExpect::AfterValue;
                } else {
                    expect = JsonExpect::Value;
                }
            }
            JsonExpect::ObjectKeyOrEnd => {
                if bytes.get(pos) == Some(&b'}') {
                    pos += 1;
                    if let Some(JsonFrame::Object { map, .. }) = frames.0.pop() {
                        attach_value(&mut frames, &mut root, Value::Object(map))?;
                    }
                    expect = JsonExpect::AfterValue;
                } else {
                    expect = JsonExpect::ObjectKey;
                }
            }
            JsonExpect::ObjectKey => {
                let parsed_key = scan_json_string(input, &mut pos)?;
                let Some(JsonFrame::Object { key, .. }) = frames.0.last_mut() else {
                    return Err("JSON 解析栈状态异常：期望对象帧".to_owned());
                };
                *key = Some(parsed_key);
                expect = JsonExpect::ObjectColon;
            }
            JsonExpect::ObjectColon => {
                if bytes.get(pos) == Some(&b':') {
                    pos += 1;
                    expect = JsonExpect::Value;
                } else {
                    return Err(format!("位置 {pos} 处期望 `:`"));
                }
            }
            JsonExpect::Value => match bytes.get(pos) {
                Some(b'{') => {
                    pos += 1;
                    frames.0.push(JsonFrame::Object {
                        map: serde_json::Map::new(),
                        key: None,
                    });
                    expect = JsonExpect::ObjectKeyOrEnd;
                }
                Some(b'[') => {
                    pos += 1;
                    frames.0.push(JsonFrame::Array(Vec::new()));
                    expect = JsonExpect::ArrayValueOrEnd;
                }
                Some(b'"') => {
                    let text = scan_json_string(input, &mut pos)?;
                    attach_value(&mut frames, &mut root, Value::String(text))?;
                    expect = JsonExpect::AfterValue;
                }
                Some(b't') if input[pos..].starts_with("true") => {
                    pos += 4;
                    attach_value(&mut frames, &mut root, Value::Bool(true))?;
                    expect = JsonExpect::AfterValue;
                }
                Some(b'f') if input[pos..].starts_with("false") => {
                    pos += 5;
                    attach_value(&mut frames, &mut root, Value::Bool(false))?;
                    expect = JsonExpect::AfterValue;
                }
                Some(b'n') if input[pos..].starts_with("null") => {
                    pos += 4;
                    attach_value(&mut frames, &mut root, Value::Null)?;
                    expect = JsonExpect::AfterValue;
                }
                Some(b'-' | b'0'..=b'9') => {
                    let num = scan_json_number(input, &mut pos)?;
                    attach_value(&mut frames, &mut root, num)?;
                    expect = JsonExpect::AfterValue;
                }
                Some(_) => return Err(format!("位置 {pos} 处遇到非法 JSON 字符")),
                None => return Err("期望 JSON 值时意外到达输入末尾".to_owned()),
            },
        }
    }
}

fn parse_pi_session_tree(data: &Value) -> SessionTree {
    let active_leaf_id = data
        .get("leafId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let raw_roots: &[Value] = data
        .get("tree")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let active_branch_ids = match active_leaf_id.as_deref() {
        Some(leaf) => collect_active_branch_ids_iterative(raw_roots, leaf),
        None => HashSet::new(),
    };

    let roots = raw_roots
        .iter()
        .filter_map(|node| {
            convert_pi_tree_node_iterative(node, &active_branch_ids, active_leaf_id.as_deref())
        })
        .collect();

    SessionTree {
        roots,
        active_leaf_id,
    }
}

fn collect_active_branch_ids_iterative(raw_roots: &[Value], leaf_id: &str) -> HashSet<String> {
    struct PathFrame<'a> {
        id: &'a str,
        children: &'a [Value],
        next_child: usize,
    }

    let mut active = HashSet::new();
    for root in raw_roots {
        let root_id = root
            .get("entry")
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let root_children = root
            .get("children")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let mut stack = vec![PathFrame {
            id: root_id,
            children: root_children,
            next_child: 0,
        }];

        while let Some(top) = stack.last_mut() {
            if top.next_child == 0 && top.id == leaf_id {
                for frame in &stack {
                    if !frame.id.is_empty() {
                        active.insert(frame.id.to_owned());
                    }
                }
                return active;
            }
            if top.next_child < top.children.len() {
                let child = &top.children[top.next_child];
                top.next_child += 1;
                let child_id = child
                    .get("entry")
                    .and_then(|e| e.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let child_children = child
                    .get("children")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                stack.push(PathFrame {
                    id: child_id,
                    children: child_children,
                    next_child: 0,
                });
            } else {
                stack.pop();
            }
        }
    }
    active
}

fn build_pi_tree_node_shell(
    node: &Value,
    active_branch_ids: &HashSet<String>,
) -> Option<SessionTreeNode> {
    let entry = node.get("entry")?;
    let entry_id = entry.get("id")?.as_str()?.to_owned();
    let parent_id = entry
        .get("parentId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let timestamp = parse_pi_timestamp(entry.get("timestamp"));
    let entry_type = entry.get("type").and_then(Value::as_str).unwrap_or("entry");
    let role = if entry_type == "message" {
        entry
            .get("message")
            .and_then(|m| m.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("message")
            .to_owned()
    } else {
        entry_type.to_owned()
    };
    let preview = if entry_type == "message" {
        truncate_preview(
            &extract_content_text(entry.get("message").and_then(|m| m.get("content"))),
            120,
        )
    } else if entry_type == "compaction" {
        truncate_preview(
            entry
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("Compaction"),
            120,
        )
    } else {
        entry_type.to_owned()
    };
    let label = node.get("label").and_then(Value::as_str).map(str::to_owned);
    let is_active_branch = active_branch_ids.contains(&entry_id);

    Some(SessionTreeNode {
        entry_id,
        parent_id,
        role,
        label,
        preview,
        timestamp,
        is_active_branch,
        is_leaf: false,
        children: Vec::new(),
    })
}

fn convert_pi_tree_node_iterative(
    root: &Value,
    active_branch_ids: &HashSet<String>,
    active_leaf_id: Option<&str>,
) -> Option<SessionTreeNode> {
    struct BuildFrame<'a> {
        node: SessionTreeNode,
        raw_children: &'a [Value],
        next_child: usize,
    }

    let root_shell = build_pi_tree_node_shell(root, active_branch_ids)?;
    let root_children = root
        .get("children")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut stack = vec![BuildFrame {
        node: root_shell,
        raw_children: root_children,
        next_child: 0,
    }];

    while let Some(top) = stack.last_mut() {
        if top.next_child < top.raw_children.len() {
            let raw_child = &top.raw_children[top.next_child];
            top.next_child += 1;
            if let Some(child_shell) = build_pi_tree_node_shell(raw_child, active_branch_ids) {
                let child_children = raw_child
                    .get("children")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                stack.push(BuildFrame {
                    node: child_shell,
                    raw_children: child_children,
                    next_child: 0,
                });
            }
        } else {
            let mut finished = stack.pop().expect("build stack is non-empty");
            finished.node.is_leaf = finished.node.children.is_empty()
                || active_leaf_id == Some(finished.node.entry_id.as_str());
            if let Some(parent) = stack.last_mut() {
                parent.node.children.push(finished.node);
            } else {
                return Some(finished.node);
            }
        }
    }

    None
}

fn parse_pi_timestamp(val: Option<&Value>) -> DateTime<Utc> {
    let Some(v) = val else {
        return Utc::now();
    };
    if let Some(ms) = v.as_i64() {
        if ms.abs() >= 1_000_000_000_000 {
            if let Some(dt) = DateTime::from_timestamp_millis(ms) {
                return dt;
            }
        } else if let Some(dt) = DateTime::from_timestamp(ms, 0) {
            return dt;
        }
    } else if let Some(ms_f) = v.as_f64()
        && ms_f.is_finite()
    {
        let ms = ms_f as i64;
        if ms.abs() >= 1_000_000_000_000 {
            if let Some(dt) = DateTime::from_timestamp_millis(ms) {
                return dt;
            }
        } else if let Some(dt) = DateTime::from_timestamp(ms, 0) {
            return dt;
        }
    } else if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
            return dt.with_timezone(&Utc);
        }
        if let Ok(num) = trimmed.parse::<i64>() {
            if num.abs() >= 1_000_000_000_000 {
                if let Some(dt) = DateTime::from_timestamp_millis(num) {
                    return dt;
                }
            } else if let Some(dt) = DateTime::from_timestamp(num, 0) {
                return dt;
            }
        }
    }
    Utc::now()
}

/// Reconcile real Pi tree `entryId`s returned by `get_fork_messages` onto hydrated `UserMessage`
/// timeline entries so inline Fork buttons submit valid Pi entry IDs.
fn reconcile_fork_entry_ids(entries: &mut [TimelineEntry], fork_messages: &[PiForkMessage]) {
    if fork_messages.is_empty() {
        return;
    }
    let user_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| matches!(e.kind, TimelineEntryKind::UserMessage { .. }).then_some(i))
        .collect();
    if user_indices.is_empty() {
        return;
    }
    // Primary match: positional alignment when counts match or fork_messages is a suffix/prefix.
    if user_indices.len() == fork_messages.len() {
        for (&entry_idx, fm) in user_indices.iter().zip(fork_messages.iter()) {
            entries[entry_idx].id = fm.entry_id.clone();
        }
        return;
    }
    // Secondary match: match each user entry sequentially by normalized text.
    let mut fm_cursor = 0usize;
    for entry_idx in user_indices {
        let TimelineEntryKind::UserMessage { ref text, .. } = entries[entry_idx].kind else {
            continue;
        };
        let norm = text.trim();
        if let Some(rel) = fork_messages[fm_cursor..].iter().position(|fm| {
            let fm_norm = fm.text.trim();
            fm_norm == norm || (!norm.is_empty() && fm_norm.ends_with(norm))
        }) {
            let matched_idx = fm_cursor + rel;
            entries[entry_idx].id = fork_messages[matched_idx].entry_id.clone();
            fm_cursor = matched_idx + 1;
        }
    }
}

/// Resolve a requested `entry_id` (which may be a real Pi `entryId`, a local UUID from live
/// streaming, or a synthetic `msg-N` ID) to a real Pi `entryId` from `get_fork_messages`.
fn resolve_fork_entry_id(
    requested_id: &str,
    timeline: &[TimelineEntry],
    fork_messages: &[PiForkMessage],
) -> Option<String> {
    if fork_messages.iter().any(|fm| fm.entry_id == requested_id) {
        return Some(requested_id.to_owned());
    }

    let mut user_ordinal: Option<(usize, &str)> = None;
    let mut count = 0usize;
    for entry in timeline {
        if let TimelineEntryKind::UserMessage { ref text, .. } = entry.kind {
            if entry.id == requested_id {
                user_ordinal = Some((count, text.as_str()));
                break;
            }
            count += 1;
        }
    }
    let (ordinal, text) = user_ordinal?;
    let norm = text.trim();

    if let Some(fm) = fork_messages.get(ordinal) {
        let fm_norm = fm.text.trim();
        if fm_norm == norm || norm.is_empty() || fm_norm.ends_with(norm) || norm.ends_with(fm_norm)
        {
            return Some(fm.entry_id.clone());
        }
    }

    // Fallback: exact or suffix text match across fork_messages.
    if !norm.is_empty()
        && let Some(fm) = fork_messages.iter().find(|fm| {
            let fm_norm = fm.text.trim();
            fm_norm == norm || fm_norm.ends_with(norm) || norm.ends_with(fm_norm)
        })
    {
        return Some(fm.entry_id.clone());
    }

    fork_messages.get(ordinal).map(|fm| fm.entry_id.clone())
}

fn pi_messages_to_timeline(session_id: &SessionId, msgs: &[Value]) -> Vec<TimelineEntry> {
    let mut entries: Vec<TimelineEntry> = Vec::new();
    let mut tool_index: HashMap<String, usize> = HashMap::new();

    for (index, msg) in msgs.iter().enumerate() {
        let Some(role) = msg.get("role").and_then(Value::as_str) else {
            continue;
        };
        let msg_ts = parse_pi_timestamp(msg.get("timestamp"));
        let id = msg
            .get("entryId")
            .or_else(|| msg.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("msg-{index}"));

        match role {
            "user" => {
                let text = extract_content_text(msg.get("content"));
                entries.push(TimelineEntry {
                    id,
                    session_id: session_id.clone(),
                    parent_id: None,
                    timestamp: msg_ts,
                    kind: TimelineEntryKind::UserMessage {
                        text,
                        attachments: Vec::new(),
                        mode: PromptMode::Normal,
                    },
                });
            }
            "assistant" => {
                let text = extract_content_text(msg.get("content"));
                let thinking = extract_thinking_text(msg.get("content"));
                if !text.is_empty() || thinking.is_some() {
                    entries.push(TimelineEntry {
                        id,
                        session_id: session_id.clone(),
                        parent_id: None,
                        timestamp: msg_ts,
                        kind: TimelineEntryKind::AssistantMessage {
                            text,
                            thinking,
                            is_streaming: false,
                            model_id: msg.get("model").and_then(Value::as_str).map(str::to_owned),
                            usage: msg.get("usage").and_then(|u| parse_usage_budget(u, 0)),
                        },
                    });
                }
                if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                    for (tc_idx, block) in arr.iter().enumerate() {
                        if block.get("type").and_then(Value::as_str) != Some("toolCall") {
                            continue;
                        }
                        let call_id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("tc-{index}-{tc_idx}"));
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool")
                            .to_owned();
                        let raw_input = block.get("arguments").cloned().unwrap_or(Value::Null);
                        let tc_state = ToolCallState {
                            call_id: call_id.clone(),
                            kind: infer_tool_kind(&name),
                            title: build_tool_title(&name, &raw_input),
                            name,
                            status: ToolCallStatus::Completed,
                            raw_input,
                            output_preview: None,
                            output_full: None,
                            diff: None,
                            sandbox: None,
                            is_error: false,
                            started_at: msg_ts,
                            finished_at: Some(msg_ts),
                            duration_ms: None,
                        };
                        let pos = entries.len();
                        tool_index.insert(call_id.clone(), pos);
                        entries.push(TimelineEntry {
                            id: format!("tool:{call_id}"),
                            session_id: session_id.clone(),
                            parent_id: None,
                            timestamp: msg_ts,
                            kind: TimelineEntryKind::ToolCall(tc_state),
                        });
                    }
                }
            }
            "toolResult" => {
                let call_id = msg
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let is_error = msg.get("isError").and_then(Value::as_bool).unwrap_or(false);
                let output_text = extract_tool_result_text(Some(msg));
                let output_preview =
                    (!output_text.is_empty()).then(|| truncate_preview(&output_text, 400));
                let output_full = (!output_text.is_empty()).then_some(output_text);
                let diff = msg
                    .get("details")
                    .and_then(|d| d.get("patch").or_else(|| d.get("diff")))
                    .and_then(Value::as_str)
                    .and_then(|patch| parse_unified_diff(patch).into_iter().next());

                if let Some(&pos) = tool_index.get(&call_id)
                    && let Some(TimelineEntry {
                        kind: TimelineEntryKind::ToolCall(tc),
                        ..
                    }) = entries.get_mut(pos)
                {
                    tc.is_error = is_error;
                    tc.status = if is_error {
                        ToolCallStatus::Failed
                    } else {
                        ToolCallStatus::Completed
                    };
                    tc.output_preview = output_preview;
                    tc.output_full = output_full;
                    tc.diff = diff;
                    tc.finished_at = Some(msg_ts);
                } else if !call_id.is_empty() {
                    let name = msg
                        .get("toolName")
                        .and_then(Value::as_str)
                        .unwrap_or("tool")
                        .to_owned();
                    let pos = entries.len();
                    tool_index.insert(call_id.clone(), pos);
                    entries.push(TimelineEntry {
                        id: format!("tool:{call_id}"),
                        session_id: session_id.clone(),
                        parent_id: None,
                        timestamp: msg_ts,
                        kind: TimelineEntryKind::ToolCall(ToolCallState {
                            call_id,
                            kind: infer_tool_kind(&name),
                            title: None,
                            name,
                            status: if is_error {
                                ToolCallStatus::Failed
                            } else {
                                ToolCallStatus::Completed
                            },
                            raw_input: Value::Null,
                            output_preview,
                            output_full,
                            diff,
                            sandbox: None,
                            is_error,
                            started_at: msg_ts,
                            finished_at: Some(msg_ts),
                            duration_ms: None,
                        }),
                    });
                }
            }
            _ => {}
        }
    }

    entries
}

pub(crate) fn thinking_level_to_pi(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "off",
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::XHigh => "xhigh",
    }
}

fn pi_default_thinking_levels() -> Vec<ThinkingLevel> {
    vec![
        ThinkingLevel::Off,
        ThinkingLevel::Minimal,
        ThinkingLevel::Low,
        ThinkingLevel::Medium,
        ThinkingLevel::High,
        ThinkingLevel::XHigh,
    ]
}

fn resolve_pi_sessions_dir(configured_agent_dir: Option<&Path>) -> Option<PathBuf> {
    if configured_agent_dir.is_none()
        && let Ok(env_dir) = std::env::var("PI_CODING_AGENT_SESSION_DIR")
        && !env_dir.trim().is_empty()
    {
        return Some(PathBuf::from(env_dir.trim()));
    }
    let agent_dir = configured_agent_dir
        .map(Path::to_path_buf)
        .or_else(default_pi_agent_dir)?;

    // Check optional `sessionDir` override in `<agent_dir>/settings.json`.
    if let Ok(raw) = std::fs::read_to_string(agent_dir.join("settings.json"))
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(dir_str) = val.get("sessionDir").and_then(Value::as_str)
        && !dir_str.trim().is_empty()
    {
        return Some(PathBuf::from(dir_str.trim()));
    }

    Some(agent_dir.join("sessions"))
}

#[cfg(test)]
fn scan_pi_historical_sessions(
    sessions_dir: &Path,
    workspace_filter: &Path,
) -> CoreResult<Vec<HistoricalSessionEntry>> {
    scan_pi_historical_sessions_excluding(
        sessions_dir,
        workspace_filter,
        &HashSet::new(),
        &HashSet::new(),
    )
}

fn scan_pi_historical_sessions_excluding(
    sessions_dir: &Path,
    workspace_filter: &Path,
    excluded_ids: &HashSet<String>,
    excluded_files: &HashSet<PathBuf>,
) -> CoreResult<Vec<HistoricalSessionEntry>> {
    if !sessions_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut jsonl_files = Vec::new();
    collect_jsonl_files(sessions_dir, 0, 4, &mut jsonl_files);

    let canonical_filter = if workspace_filter.as_os_str().is_empty() {
        None
    } else {
        Some(
            std::fs::canonicalize(workspace_filter)
                .unwrap_or_else(|_| workspace_filter.to_path_buf()),
        )
    };

    let mut entries = Vec::new();
    for path in jsonl_files {
        if !excluded_files.is_empty() {
            let file_is_active = excluded_files.contains(&path)
                || std::fs::canonicalize(&path).is_ok_and(|canon| excluded_files.contains(&canon));
            if file_is_active {
                continue;
            }
        }
        let Some(entry) =
            parse_pi_historical_session_file(sessions_dir, &path, canonical_filter.as_deref())
        else {
            continue;
        };
        if excluded_ids.contains(entry.id.as_str()) {
            continue;
        }
        entries.push(entry);
    }

    entries.sort_by_key(|e| std::cmp::Reverse(e.updated_at));
    entries.truncate(MAX_HISTORICAL_SESSIONS);
    Ok(entries)
}

fn collect_jsonl_files(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for item in read_dir.flatten() {
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = item.path();
        if file_type.is_dir() {
            collect_jsonl_files(&path, depth + 1, max_depth, out);
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
        {
            out.push(path);
        }
    }
}

fn paths_refer_to_same_workspace(candidate: &Path, canonical_target: &Path) -> bool {
    if candidate.as_os_str().is_empty() {
        return false;
    }
    if candidate == canonical_target {
        return true;
    }
    if let Ok(canon_cand) = std::fs::canonicalize(candidate) {
        return canon_cand == canonical_target;
    }
    false
}

fn prefix_slice(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn suffix_slice(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len().saturating_sub(max_bytes);
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

/// Fast, zero-allocation extraction of a simple unescaped JSON string field (`"key": "value"`).
fn extract_json_str_field<'a>(haystack: &'a str, key: &str) -> Option<&'a str> {
    let pattern = format!("\"{key}\"");
    let mut search_from = 0usize;
    while let Some(rel) = haystack[search_from..].find(&pattern) {
        let after_key = search_from + rel + pattern.len();
        let rest = haystack[after_key..].trim_start();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let val_rest = after_colon.trim_start();
            if let Some(inner) = val_rest.strip_prefix('"') {
                let bytes = inner.as_bytes();
                let mut i = 0usize;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        // Bail out on escaped sequences so callers can fall back to full JSON parse if needed.
                        return None;
                    }
                    if bytes[i] == b'"' {
                        return Some(&inner[..i]);
                    }
                    i += 1;
                }
                return None;
            }
        }
        search_from = after_key;
    }
    None
}

fn update_latest_ts(latest_ts: &mut Option<DateTime<Utc>>, ts_str: &str) {
    if let Ok(parsed_ts) = DateTime::parse_from_rfc3339(ts_str) {
        let utc = parsed_ts.with_timezone(&Utc);
        if latest_ts.is_none_or(|prev| utc > prev) {
            *latest_ts = Some(utc);
        }
    }
}

fn header_indicates_subagent(obj: &Value) -> bool {
    if obj
        .get("isSubagent")
        .or_else(|| obj.get("is_subagent"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    let role_is_subagent = |v: Option<&Value>| {
        v.and_then(Value::as_str).is_some_and(|role| {
            let lower = role.trim().to_ascii_lowercase();
            lower == "subagent" || lower.contains("subagent")
        })
    };
    if role_is_subagent(obj.get("role")) || role_is_subagent(obj.get("sessionRole")) {
        return true;
    }
    if let Some(meta) = obj.get("metadata").and_then(Value::as_object) {
        if meta
            .get("isSubagent")
            .or_else(|| meta.get("is_subagent"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            return true;
        }
        if role_is_subagent(meta.get("role")) || role_is_subagent(meta.get("sessionRole")) {
            return true;
        }
    }
    false
}

fn path_indicates_subagent(sessions_root: &Path, path: &Path) -> bool {
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        && stem.to_ascii_lowercase().contains("subagent")
    {
        return true;
    }
    // 仅检查 sessions_root 之下的相对祖先目录名（跳过 Pi 编码工作区目录 `--...--`），
    // 避免用户主目录、临时目录或工作区自身目录名含 `subagent` 导致误判。
    let rel = path.strip_prefix(sessions_root).unwrap_or(path);
    if let Some(parent) = rel.parent() {
        for component in parent.components() {
            if let std::path::Component::Normal(os_name) = component
                && let Some(name) = os_name.to_str()
                && !(name.starts_with("--") && name.ends_with("--"))
                && name.to_ascii_lowercase().contains("subagent")
            {
                return true;
            }
        }
    }
    // Pi 子代理落盘目录常见形态：`.../<parent>/<subagent-id>/run-<N>/session.jsonl`
    if path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("session.jsonl"))
        && let Some(parent_name) = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
        && let Some(run_suffix) = parent_name.strip_prefix("run-")
        && !run_suffix.is_empty()
        && run_suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    false
}

pub(crate) fn title_indicates_subagent(title: &str) -> bool {
    let lower = title.trim().to_ascii_lowercase();
    lower.starts_with("subagent-")
        || lower.starts_with("subagent_")
        || lower.starts_with("subagent:")
        || lower.starts_with("subagent ")
        || lower.starts_with("[subagent]")
        || lower.starts_with("[subagent:")
        || lower.starts_with("<subagent")
        || lower == "subagent"
}

fn prompt_indicates_subagent(prompt: &str) -> bool {
    let trimmed = prompt.trim_start();
    let lower = prefix_slice(trimmed, 200).to_ascii_lowercase();
    lower.starts_with("[subagent")
        || lower.starts_with("<subagent")
        || lower.starts_with("subagent:")
        || lower.starts_with("subagent task:")
        || lower.starts_with("subagent-delegate")
        || lower.starts_with("subagent-reviewer")
        || lower.starts_with("you are a subagent")
        || lower.starts_with("you are an isolated subagent")
        || lower.starts_with("you are a delegated subagent")
        || lower.starts_with("task: read-only review.")
        || trimmed.starts_with("你是一个子代理")
        || trimmed.starts_with("你是子代理")
        || trimmed.starts_with("作为子代理")
}

fn parse_pi_historical_session_file(
    sessions_root: &Path,
    path: &Path,
    canonical_filter: Option<&Path>,
) -> Option<HistoricalSessionEntry> {
    let file = std::fs::File::open(path).ok()?;
    let fallback_updated = file
        .metadata()
        .and_then(|m| m.modified())
        .map(DateTime::<Utc>::from)
        .unwrap_or_else(|_| Utc::now());

    let mut reader = std::io::BufReader::with_capacity(16 * 1024, file);
    let mut session_id: Option<String> = None;
    let mut workspace: Option<PathBuf> = None;
    let mut explicit_title: Option<String> = None;
    let mut first_user_preview: Option<String> = None;
    let mut latest_ts: Option<DateTime<Utc>> = None;
    let mut model_id: Option<String> = None;
    let mut message_count: usize = 0;
    let mut is_subagent = path_indicates_subagent(sessions_root, path);
    let mut saw_valid_json = false;
    let mut line_buf = String::with_capacity(4096);

    loop {
        line_buf.clear();
        let Ok(bytes_read) = reader.read_line(&mut line_buf) else {
            break;
        };
        if bytes_read == 0 {
            break;
        }
        let trimmed = line_buf.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            if line_buf.capacity() > 64 * 1024 {
                line_buf = String::with_capacity(4096);
            }
            continue;
        }

        // Small lines (including line 0 `"type":"session"`, `"session_info"`, `"model_change"`,
        // and ordinary user/assistant turns) are parsed cleanly with serde_json.
        // Giant lines (> 8 KiB, typically `toolResult` or huge `assistant` outputs / base64 images)
        // are inspected via O(1) head/tail scans without allocating a full JSON DOM.
        const FAST_SKIP_THRESHOLD_BYTES: usize = 8 * 1024;
        if trimmed.len() <= FAST_SKIP_THRESHOLD_BYTES {
            let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            saw_valid_json = true;

            if let Some(ts_str) = obj.get("timestamp").and_then(Value::as_str) {
                update_latest_ts(&mut latest_ts, ts_str);
            }

            match obj.get("type").and_then(Value::as_str).unwrap_or("") {
                "session" => {
                    if let Some(id) = obj
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        session_id = Some(id.to_owned());
                    }
                    if let Some(cwd) = obj
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        workspace = Some(PathBuf::from(cwd));
                    }
                    // Immediately abort before reading the rest of the file when workspace doesn't match.
                    if let Some(target) = canonical_filter
                        && !workspace
                            .as_deref()
                            .is_some_and(|w| paths_refer_to_same_workspace(w, target))
                    {
                        return None;
                    }
                    if !is_subagent && header_indicates_subagent(&obj) {
                        is_subagent = true;
                    }
                }
                "session_info" => {
                    if let Some(name) = obj
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if !is_subagent && title_indicates_subagent(name) {
                            is_subagent = true;
                        }
                        explicit_title = Some(name.to_owned());
                    }
                }
                "model_change" => {
                    if let Some(mid) = obj
                        .get("modelId")
                        .or_else(|| obj.get("model"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        model_id = Some(mid.to_owned());
                    }
                }
                "message" => {
                    if let Some(msg) = obj.get("message") {
                        let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
                        if matches!(role, "user" | "assistant") {
                            message_count += 1;
                        }
                        if role == "user" && first_user_preview.is_none() {
                            let raw_text = extract_content_text(msg.get("content"));
                            if !is_subagent && prompt_indicates_subagent(&raw_text) {
                                is_subagent = true;
                            }
                            let collapsed: String =
                                raw_text.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !collapsed.is_empty() {
                                first_user_preview = Some(truncate_preview(&collapsed, 60));
                            }
                        }
                        if role == "assistant"
                            && let Some(mid) = msg
                                .get("model")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        {
                            model_id = Some(mid.to_owned());
                        }
                    }
                }
                _ => {}
            }
        } else if trimmed.ends_with('}') {
            let head = prefix_slice(trimmed, 1024);
            let tail = suffix_slice(trimmed, 2048);
            saw_valid_json = true;

            if let Some(ts_str) = extract_json_str_field(head, "timestamp")
                .or_else(|| extract_json_str_field(tail, "timestamp"))
            {
                update_latest_ts(&mut latest_ts, ts_str);
            }

            let role = extract_json_str_field(head, "role")
                .or_else(|| extract_json_str_field(tail, "role"));
            match role {
                Some("assistant") => {
                    message_count += 1;
                    if let Some(mid) = extract_json_str_field(head, "model")
                        .or_else(|| extract_json_str_field(tail, "model"))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        model_id = Some(mid.to_owned());
                    }
                }
                Some("user") => {
                    message_count += 1;
                    if first_user_preview.is_none()
                        && let Some(text) = extract_json_str_field(head, "text")
                            .or_else(|| extract_json_str_field(head, "content"))
                    {
                        if !is_subagent && prompt_indicates_subagent(text) {
                            is_subagent = true;
                        }
                        let collapsed: String =
                            text.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !collapsed.is_empty() {
                            first_user_preview = Some(truncate_preview(&collapsed, 60));
                        }
                    }
                }
                _ => {}
            }
        }

        if line_buf.capacity() > 64 * 1024 {
            line_buf = String::with_capacity(4096);
        }
    }

    if !saw_valid_json {
        return None;
    }

    if let Some(target) = canonical_filter
        && !workspace
            .as_deref()
            .is_some_and(|w| paths_refer_to_same_workspace(w, target))
    {
        return None;
    }

    let file_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("pi-session")
        .to_owned();
    let id = SessionId::new(session_id.unwrap_or_else(|| file_stem.clone()));
    let title = explicit_title.or(first_user_preview).unwrap_or(file_stem);
    if !is_subagent && title_indicates_subagent(&title) {
        is_subagent = true;
    }

    Some(HistoricalSessionEntry {
        id,
        harness: HarnessKind::Pi,
        workspace: workspace.unwrap_or_default(),
        title,
        updated_at: latest_ts.unwrap_or(fallback_updated),
        message_count,
        storage_path: Some(path.to_path_buf()),
        model_id,
        is_subagent,
    })
}

pub(crate) fn pi_to_thinking_level(raw: &str) -> ThinkingLevel {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => ThinkingLevel::Off,
        "minimal" => ThinkingLevel::Minimal,
        "low" => ThinkingLevel::Low,
        "medium" => ThinkingLevel::Medium,
        "high" => ThinkingLevel::High,
        "xhigh" | "max" => ThinkingLevel::XHigh,
        _ => ThinkingLevel::Medium,
    }
}

pub(crate) fn infer_tool_kind(name: &str) -> ToolKind {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("mcp__") || lower.contains("mcp") {
        ToolKind::Mcp
    } else if lower.contains("bash")
        || lower.contains("shell")
        || lower.contains("exec")
        || lower.contains("terminal")
    {
        ToolKind::Bash
    } else if lower.contains("edit") || lower.contains("patch") || lower.contains("replace") {
        ToolKind::Edit
    } else if lower.contains("write") || lower.contains("create") {
        ToolKind::Write
    } else if lower.contains("read") || lower.contains("cat") || lower.contains("view") {
        ToolKind::Read
    } else if lower.contains("grep")
        || lower.contains("find")
        || lower.contains("glob")
        || lower.contains("search")
    {
        ToolKind::Search
    } else if lower.contains("web") || lower.contains("fetch") || lower.contains("http") {
        ToolKind::Web
    } else {
        ToolKind::Other
    }
}

pub(crate) fn build_tool_title(name: &str, args: &Value) -> Option<String> {
    if let Some(cmd) = args.get("command").and_then(Value::as_str) {
        return Some(format!("{name}: {}", truncate_preview(cmd, 80)));
    }
    if let Some(path) = args
        .get("path")
        .or_else(|| args.get("file_path"))
        .and_then(Value::as_str)
    {
        return Some(format!("{name}: {path}"));
    }
    None
}

fn extract_content_text(content: Option<&Value>) -> String {
    let Some(value) = content else {
        return String::new();
    };
    if let Some(s) = value.as_str() {
        return s.to_owned();
    }
    if let Some(arr) = value.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if item.get("type").and_then(Value::as_str) == Some("text")
                && let Some(text) = item.get("text").and_then(Value::as_str)
            {
                parts.push(text);
            }
        }
        return parts.join("");
    }
    String::new()
}

fn extract_thinking_text(content: Option<&Value>) -> Option<String> {
    let arr = content?.as_array()?;
    let mut parts = Vec::new();
    for item in arr {
        let ty = item.get("type").and_then(Value::as_str).unwrap_or("");
        if (ty == "thinking" || ty == "reasoning")
            && let Some(text) = item
                .get("thinking")
                .or_else(|| item.get("text"))
                .and_then(Value::as_str)
        {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

fn extract_tool_result_text(result: Option<&Value>) -> String {
    let Some(value) = result else {
        return String::new();
    };
    if let Some(s) = value.as_str() {
        return s.to_owned();
    }
    if let Some(content) = value.get("content") {
        let text = extract_content_text(Some(content));
        if !text.is_empty() {
            return text;
        }
    }
    if let Some(output) = value.get("output").and_then(Value::as_str) {
        return output.to_owned();
    }
    String::new()
}

pub(crate) fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_mock_pi_script(name: &str) -> PathBuf {
        let script_path = std::env::temp_dir().join(format!("{name}-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys, os

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

model = {"provider": "anthropic", "id": "claude-sonnet-4", "contextWindow": 200000}
thinking = "medium"
session_id = os.environ.get("AMAZME_SESSION_ID", "pi-mock-session")
bridge_url = os.environ.get("AMAZME_BRIDGE_URL", "")
bridge_token = os.environ.get("AMAZME_BRIDGE_TOKEN", "")

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    t = msg.get("type")
    rid = msg.get("id")
    if t == "get_state":
        send({
            "id": rid,
            "type": "response",
            "command": "get_state",
            "success": True,
            "data": {
                "model": model,
                "thinkingLevel": thinking,
                "isStreaming": False,
                "isCompacting": False,
                "steeringMode": "all",
                "followUpMode": "all",
                "sessionId": session_id,
                "sessionName": f"Mock Pi ({bool(bridge_url)}/{bool(bridge_token)})",
                "autoCompactionEnabled": True,
                "messageCount": 2,
                "pendingMessageCount": 0,
            }
        })
    elif t == "get_session_stats":
        send({
            "id": rid,
            "type": "response",
            "command": "get_session_stats",
            "success": True,
            "data": {
                "sessionId": session_id,
                "tokens": {"input": 1200, "output": 350, "cacheRead": 800, "cacheWrite": 100, "total": 2450},
                "cost": 0.0123,
                "contextUsage": {"tokens": 2450, "contextWindow": 200000, "percent": 1.225}
            }
        })
    elif t == "prompt":
        send({"id": rid, "type": "response", "command": "prompt", "success": True, "data": {"disposition": "started"}})
        send({"type": "agent_start"})
        send({"type": "message_start", "message": {"role": "assistant", "content": []}})
        send({"type": "message_update", "usage": {"input": 100, "output": 10, "cacheRead": 50, "cacheWrite": 0, "totalTokens": 160}, "assistantMessageEvent": {"type": "thinking_delta", "contentIndex": 0, "delta": "Checking..."}})
        send({"type": "message_update", "usage": {"input": 100, "output": 20, "cacheRead": 50, "cacheWrite": 0, "totalTokens": 170}, "assistantMessageEvent": {"type": "text_delta", "contentIndex": 1, "delta": "Hello "}})
        send({"type": "message_update", "usage": {"input": 100, "output": 30, "cacheRead": 50, "cacheWrite": 0, "totalTokens": 180}, "assistantMessageEvent": {"type": "text_delta", "contentIndex": 1, "delta": "from Pi!"}})
        send({"type": "tool_execution_start", "toolCallId": "tc-1", "toolName": "bash", "args": {"command": "echo hi"}})
        send({"type": "tool_execution_update", "toolCallId": "tc-1", "toolName": "bash", "args": {"command": "echo hi"}, "partialResult": {"content": [{"type": "text", "text": "hi\n"}]}})
        send({"type": "extension_ui_request", "id": "ui-confirm-1", "method": "confirm", "title": "Approve bash?", "message": "Run echo hi"})
    elif t == "extension_ui_response":
        confirmed = msg.get("confirmed", False)
        send({"type": "tool_execution_end", "toolCallId": "tc-1", "toolName": "bash", "result": {"content": [{"type": "text", "text": f"confirmed={confirmed}"}]}, "isError": not confirmed, "durationMs": 15})
        send({"type": "agent_end", "messages": [], "willRetry": False})
    elif t == "steer":
        send({"id": rid, "type": "response", "command": "steer", "success": True, "data": {"disposition": "queued"}})
    elif t == "follow_up":
        send({"id": rid, "type": "response", "command": "follow_up", "success": True, "data": {"disposition": "queued"}})
    elif t == "abort":
        send({"id": rid, "type": "response", "command": "abort", "success": True})
    elif t == "compact":
        send({"type": "compaction_start", "reason": "manual"})
        send({"type": "compaction_end", "reason": "manual", "result": {"summary": "Compacted 12 messages"}, "aborted": False, "willRetry": False})
        send({"id": rid, "type": "response", "command": "compact", "success": True, "data": {"summary": "Compacted 12 messages"}})
    elif t == "set_model":
        model = {"provider": msg["provider"], "id": msg["modelId"], "contextWindow": 128000}
        send({"id": rid, "type": "response", "command": "set_model", "success": True, "data": model})
    elif t == "set_thinking_level":
        thinking = msg["level"]
        send({"id": rid, "type": "response", "command": "set_thinking_level", "success": True})
    elif t == "get_tree":
        send({
            "id": rid,
            "type": "response",
            "command": "get_tree",
            "success": True,
            "data": {
                "leafId": "e2",
                "tree": [{
                    "entry": {"type": "message", "id": "e1", "parentId": None, "timestamp": "2026-01-01T00:00:00Z", "message": {"role": "user", "content": "hi"}},
                    "children": [{
                        "entry": {"type": "message", "id": "e2", "parentId": "e1", "timestamp": "2026-01-01T00:00:01Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "hello"}]}},
                        "children": []
                    }]
                }]
            }
        })
    elif t == "get_fork_messages":
        send({"id": rid, "type": "response", "command": "get_fork_messages", "success": True, "data": {"messages": [{"entryId": "e1", "text": "hi"}]}})
    elif t == "fork":
        send({"id": rid, "type": "response", "command": "fork", "success": True, "data": {"text": "hi", "cancelled": False}})
"#;
        std::fs::write(&script_path, script).expect("write mock pi script");
        script_path
    }

    #[tokio::test]
    async fn pi_rpc_driver_full_protocol_lifecycle() {
        let script = write_mock_pi_script("mock-pi-rpc");
        let python = which::which("python3").expect("python3 available");
        let driver = PiRpcDriver::new(PiRpcConfig {
            binary_path: python,
            extra_args: vec![script.display().to_string()],
            working_dir: None,
            bridge_env: Some(BridgeEnv {
                url: "http://127.0.0.1:19999".to_owned(),
                token: "test-token".to_owned(),
                session_id: None,
            }),
            rpc_timeout: Duration::from_secs(5),
            pi_agent_dir: None,
        });

        let mut rx = driver.subscribe();
        let summary = driver
            .create_session(CreateSessionRequest::default())
            .await
            .expect("create pi session");
        assert!(summary.title.contains("True/True"));
        assert_eq!(summary.model_id.as_deref(), Some("claude-sonnet-4"));

        // Stats -> ContextBudget
        let budget = driver
            .get_session_stats(&summary.id)
            .await
            .expect("get_session_stats");
        assert_eq!(budget.used_tokens, 2450);
        assert_eq!(budget.max_tokens, 200_000);
        assert_eq!(budget.cache_read_tokens, 800);

        // Prompt -> thinking + text deltas + tool call + approval roundtrip
        driver
            .send_prompt(
                &summary.id,
                PromptRequest {
                    message: "Run echo hi".to_owned(),
                    mode: PromptMode::Normal,
                    attachments: Vec::new(),
                    desktop_context: None,
                },
            )
            .await
            .expect("send prompt");

        let mut got_thinking = String::new();
        let mut got_text = String::new();
        let mut got_tool_start = false;
        let mut got_tool_delta = false;
        let mut approval_id = None;

        for _ in 0..25 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("event before timeout")
                .expect("event ok");
            match ev.kind {
                HarnessEventKind::ThinkingDelta { delta, .. } => got_thinking.push_str(&delta),
                HarnessEventKind::TextDelta { delta, .. } => got_text.push_str(&delta),
                HarnessEventKind::ToolCallStarted(tc) if tc.call_id == "tc-1" => {
                    got_tool_start = true;
                }
                HarnessEventKind::ToolCallOutputDelta { call_id, .. } if call_id == "tc-1" => {
                    got_tool_delta = true;
                }
                HarnessEventKind::ApprovalRequested(req) => {
                    approval_id = Some(req.id);
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(got_thinking, "Checking...");
        assert_eq!(got_text, "Hello from Pi!");
        assert!(got_tool_start);
        assert!(got_tool_delta);
        let req_id = approval_id.expect("received approval request");

        // Respond to extension_ui_request -> tool_execution_end arrives.
        driver
            .respond_approval(
                &summary.id,
                ApprovalDecision {
                    request_id: req_id,
                    outcome: ApprovalOutcome::ApproveOnce,
                },
            )
            .await
            .expect("respond approval");

        let mut tool_finished = false;
        for _ in 0..10 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("finish event")
                .expect("event ok");
            if let HarnessEventKind::ToolCallFinished(tc) = ev.kind
                && tc.call_id == "tc-1"
            {
                assert_eq!(tc.status, ToolCallStatus::Completed);
                assert_eq!(tc.output_full.as_deref(), Some("confirmed=True"));
                tool_finished = true;
                break;
            }
        }
        assert!(tool_finished);

        // Steer, follow-up, abort, compact, set_model, set_thinking_level, tree & fork
        driver
            .send_prompt(
                &summary.id,
                PromptRequest {
                    message: "steer now".to_owned(),
                    mode: PromptMode::Steer,
                    ..PromptRequest::default()
                },
            )
            .await
            .expect("steer");
        driver
            .send_prompt(
                &summary.id,
                PromptRequest {
                    message: "follow up".to_owned(),
                    mode: PromptMode::FollowUp,
                    ..PromptRequest::default()
                },
            )
            .await
            .expect("follow_up");
        driver.abort(&summary.id).await.expect("abort");
        driver
            .compact_session(&summary.id, Some("keep code"))
            .await
            .expect("compact");
        driver
            .set_model(&summary.id, "openai", "gpt-5")
            .await
            .expect("set_model");
        driver
            .set_thinking_level(&summary.id, ThinkingLevel::High)
            .await
            .expect("set_thinking_level");

        let tree = driver
            .get_session_tree(&summary.id)
            .await
            .expect("get_tree");
        assert_eq!(tree.active_leaf_id.as_deref(), Some("e2"));
        assert_eq!(tree.roots.len(), 1);
        assert!(tree.roots[0].is_active_branch);

        let fork_msgs = driver
            .get_fork_messages(&summary.id)
            .await
            .expect("get_fork_messages");
        assert_eq!(fork_msgs.len(), 1);
        assert_eq!(fork_msgs[0].entry_id, "e1");

        let forked = driver
            .fork_session(&summary.id, "e1")
            .await
            .expect("fork_session");
        assert_eq!(forked.thinking_level, ThinkingLevel::High);

        driver
            .close_session(&summary.id)
            .await
            .expect("close session");
        let _ = std::fs::remove_file(script);
    }

    #[tokio::test]
    async fn real_pi_binary_get_state_handshake_if_installed() {
        let Some(pi_path) = dirs::home_dir()
            .map(|h| h.join(".local/bin/pi"))
            .filter(|p| p.is_file())
            .or_else(|| which::which("pi").ok())
        else {
            return;
        };

        let driver = PiRpcDriver::new(PiRpcConfig {
            binary_path: pi_path,
            extra_args: vec!["--no-session".to_owned()],
            working_dir: Some(std::env::temp_dir()),
            bridge_env: None,
            rpc_timeout: Duration::from_secs(15),
            pi_agent_dir: None,
        });

        let summary = driver
            .create_session(CreateSessionRequest {
                workspace_path: Some(std::env::temp_dir()),
                ..CreateSessionRequest::default()
            })
            .await
            .expect("real pi --mode rpc get_state handshake should succeed");
        assert!(!summary.id.as_str().is_empty());

        let state = driver
            .get_state(&summary.id)
            .await
            .expect("real pi get_state succeeds");
        assert!(!state.session_id.is_empty());

        driver
            .close_session(&summary.id)
            .await
            .expect("real pi child process shuts down cleanly");
    }

    #[tokio::test]
    async fn pi_rpc_handles_details_patch_message_end_dedup_compact_and_select_cancel() {
        let script_path =
            std::env::temp_dir().join(format!("mock-pi-regression-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    t = msg.get("type")
    rid = msg.get("id")
    if t == "get_state":
        send({"id": rid, "type": "response", "command": "get_state", "success": True, "data": {
            "model": {"provider": "anthropic", "id": "claude-sonnet-4", "contextWindow": 200000},
            "thinkingLevel": "medium", "isStreaming": False, "isCompacting": False,
            "sessionId": "pi-reg-1", "sessionName": "Regression", "messageCount": 1, "pendingMessageCount": 0
        }})
    elif t == "get_available_models":
        send({"id": rid, "type": "response", "command": "get_available_models", "success": True, "data": {
            "models": [
                {"provider": "anthropic", "id": "claude-sonnet-4", "name": "Claude Sonnet 4"},
                {"provider": "deepseek", "id": "deepseek-reasoner", "name": "DeepSeek Reasoner"}
            ]
        }})
    elif t == "prompt":
        send({"id": rid, "type": "response", "command": "prompt", "success": True})
        send({"type": "agent_start"})
        send({"type": "message_start", "message": {"role": "assistant", "content": []}})
        send({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": "Editing file..."}})
        send({"type": "message_end", "message": {"role": "assistant", "content": [{"type": "text", "text": "Editing file..."}]}})
        send({"type": "message_update", "assistantMessageEvent": {"type": "done"}})
        send({"type": "tool_execution_start", "toolCallId": "tc-edit", "toolName": "edit", "args": {"path": "src/app.rs"}})
        send({"type": "extension_ui_request", "id": "sel-1", "method": "select", "title": "Choose mode", "options": ["Fast", "Safe"]})
    elif t == "extension_ui_response":
        was_cancelled = bool(msg.get("cancelled"))
        patch = "diff --git a/src/app.rs b/src/app.rs\n--- a/src/app.rs\n+++ b/src/app.rs\n@@ -1,1 +1,2 @@\n fn main() {}\n+fn extra() {}\n"
        send({
            "type": "tool_execution_end",
            "toolCallId": "tc-edit",
            "toolName": "edit",
            "isError": False,
            "result": {
                "content": [{"type": "text", "text": f"cancelled={was_cancelled}"}],
                "details": {
                    "diff": "1   fn main() {}\n2 + fn extra() {}",
                    "patch": patch
                }
            }
        })
        send({"type": "agent_end", "messages": []})
    elif t == "compact":
        send({"type": "compaction_start", "reason": "manual"})
        send({"type": "compaction_end", "reason": "manual", "result": {"summary": "Trimmed once"}})
        send({"id": rid, "type": "response", "command": "compact", "success": True, "data": {"summary": "Trimmed once"}})
    elif t == "get_messages":
        send({"id": rid, "type": "response", "command": "get_messages", "success": True, "data": {"messages": [
            {"role": "user", "content": "Edit app.rs"},
            {"role": "assistant", "content": [
                {"type": "text", "text": "Editing file..."},
                {"type": "toolCall", "id": "tc-edit", "name": "edit", "arguments": {"path": "src/app.rs"}}
            ]},
            {"role": "toolResult", "toolCallId": "tc-edit", "toolName": "edit", "isError": False, "content": [{"type": "text", "text": "ok"}]}
        ]}})
"#;
        std::fs::write(&script_path, script).expect("write regression mock pi");
        let python = which::which("python3").expect("python3 available");
        let driver = PiRpcDriver::new(PiRpcConfig {
            binary_path: python,
            extra_args: vec![script_path.display().to_string()],
            working_dir: None,
            bridge_env: None,
            rpc_timeout: Duration::from_secs(5),
            pi_agent_dir: None,
        });

        let mut rx = driver.subscribe();
        let summary = driver
            .create_session(CreateSessionRequest::default())
            .await
            .expect("create session");

        // H8: get_available_models
        let models = driver
            .get_available_models(&summary.id)
            .await
            .expect("get_available_models");
        assert_eq!(models.len(), 2);
        assert_eq!(models[1].1, "deepseek-reasoner");

        // Send prompt
        driver
            .send_prompt(
                &summary.id,
                PromptRequest {
                    message: "Edit app.rs".to_owned(),
                    ..PromptRequest::default()
                },
            )
            .await
            .expect("send prompt");

        // H14: verify message_end emitted finalized AssistantMessage (is_streaming = false) BEFORE approval!
        let mut saw_finalized_assistant = false;
        let mut select_req_id = None;
        for _ in 0..20 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("event")
                .expect("ok");
            match ev.kind {
                HarnessEventKind::TimelineAppended(entry) => {
                    if let TimelineEntryKind::AssistantMessage {
                        text,
                        is_streaming: false,
                        ..
                    } = entry.kind
                        && text == "Editing file..."
                    {
                        saw_finalized_assistant = true;
                    }
                }
                HarnessEventKind::ApprovalRequested(req) => {
                    assert_eq!(req.kind, ApprovalKind::ExtensionSelect);
                    select_req_id = Some(req.id);
                    break;
                }
                _ => {}
            }
        }
        assert!(
            saw_finalized_assistant,
            "message_end must finalize assistant message before tool/approval"
        );

        // M11: Deny on ExtensionSelect must send cancelled: true
        driver
            .respond_approval(
                &summary.id,
                ApprovalDecision {
                    request_id: select_req_id.expect("select req id"),
                    outcome: ApprovalOutcome::Deny { reason: None },
                },
            )
            .await
            .expect("deny select");

        // H12: verify result.details.patch was parsed into DiffUpdated & ToolCallFinished.diff
        let mut saw_patch_diff = false;
        let mut saw_cancelled_reply = false;
        for _ in 0..15 {
            let ev = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("event")
                .expect("ok");
            match ev.kind {
                HarnessEventKind::DiffUpdated(df) if df.path == "src/app.rs" => {
                    assert_eq!(df.additions, 1);
                    saw_patch_diff = true;
                }
                HarnessEventKind::ToolCallFinished(tc) if tc.call_id == "tc-edit" => {
                    assert_eq!(tc.output_full.as_deref(), Some("cancelled=True"));
                    assert!(tc.diff.is_some());
                    saw_cancelled_reply = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_patch_diff, "details.patch must be parsed");
        assert!(
            saw_cancelled_reply,
            "ExtensionSelect Deny must send cancelled: true"
        );

        // H7: compact_session must emit CompactionFinished ONCE (not twice!)
        driver
            .compact_session(&summary.id, None)
            .await
            .expect("compact");
        tokio::time::sleep(Duration::from_millis(80)).await;
        let mut compaction_finished_count = 0usize;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev.kind, HarnessEventKind::CompactionFinished { .. }) {
                compaction_finished_count += 1;
            }
        }
        assert_eq!(
            compaction_finished_count, 1,
            "CompactionFinished must be emitted exactly once"
        );

        // H14: load_session returns populated user, assistant, AND tool call entries without phantom bubbles
        let snap = driver
            .load_session(&summary.id)
            .await
            .expect("load_session");
        assert_eq!(snap.entries.len(), 3);
        assert!(snap.entries.iter().any(|e| matches!(
            &e.kind,
            TimelineEntryKind::ToolCall(tc)
                if tc.call_id == "tc-edit" && tc.output_full.as_deref() == Some("ok")
        )));
        assert!(!snap.entries.iter().any(|e| matches!(
            &e.kind,
            TimelineEntryKind::AssistantMessage { text, is_streaming: true, .. } if text.is_empty()
        )));

        driver.close_session(&summary.id).await.expect("close");
        let _ = std::fs::remove_file(script_path);
    }

    #[tokio::test]
    async fn pi_driver_lists_resumes_renames_historical_sessions_and_merges_models() {
        let base_dir = std::env::temp_dir().join(format!("amazme-pi-hist-{}", Uuid::new_v4()));
        let ws_a = base_dir.join("workspace-a");
        let ws_b = base_dir.join("workspace-b");
        let sessions_dir = base_dir.join("sessions").join("--ws--");
        std::fs::create_dir_all(&ws_a).unwrap();
        std::fs::create_dir_all(&ws_b).unwrap();
        std::fs::create_dir_all(&sessions_dir).unwrap();

        // Configure one provider in auth.json so stateless model catalog is populated.
        std::fs::write(
            base_dir.join("auth.json"),
            serde_json::to_string_pretty(&json!({
                "deepseek": { "type": "api_key", "key": "sk-deepseek-test-1234" }
            }))
            .unwrap(),
        )
        .unwrap();

        let hist_a_old = sessions_dir.join("2026-01-01_old.jsonl");
        std::fs::write(
            &hist_a_old,
            format!(
                "{}\n{}\n{{\"not valid json\n{}\n",
                json!({"type": "session", "id": "sess-a-old", "timestamp": "2026-01-01T10:00:00Z", "cwd": ws_a}),
                json!({"type": "model_change", "timestamp": "2026-01-01T10:00:01Z", "provider": "anthropic", "modelId": "claude-sonnet-4"}),
                json!({"type": "message", "timestamp": "2026-01-01T10:05:00Z", "message": {"role": "user", "content": "Fix parser bug"}}),
            ),
        )
        .unwrap();

        let hist_a_new = sessions_dir.join("2026-01-02_new.jsonl");
        std::fs::write(
            &hist_a_new,
            format!(
                "{}\n{}\n{}\n{}\n",
                json!({"type": "session", "id": "sess-a-new", "timestamp": "2026-01-02T10:00:00Z", "cwd": ws_a}),
                json!({"type": "session_info", "timestamp": "2026-01-02T10:01:00Z", "name": "Refactor UI"}),
                json!({"type": "message", "timestamp": "2026-01-02T10:02:00Z", "message": {"role": "user", "content": "Hello"}}),
                json!({"type": "message", "timestamp": "2026-01-02T10:03:00Z", "message": {"role": "assistant", "model": "claude-opus-4-5", "content": [{"type": "text", "text": "Hi!"}]}}),
            ),
        )
        .unwrap();

        let hist_b = sessions_dir.join("2026-01-03_other.jsonl");
        std::fs::write(
            &hist_b,
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "sess-b", "timestamp": "2026-01-03T10:00:00Z", "cwd": ws_b}),
                json!({"type": "message", "timestamp": "2026-01-03T10:05:00Z", "message": {"role": "user", "content": "Other repo"}}),
            ),
        )
        .unwrap();

        // Mock Pi script supporting `--session`, `get_state`, `get_messages`, `set_session_name`, `get_available_models`.
        let script_path = base_dir.join("mock_pi_resume.py");
        let script = r#"import json, sys

session_arg = None
if "--session" in sys.argv:
    idx = sys.argv.index("--session")
    if idx + 1 < len(sys.argv):
        session_arg = sys.argv[idx + 1]

session_name = "Refactor UI"

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    cmd = json.loads(line)
    t = cmd.get("type")
    rid = cmd.get("id")
    if t == "get_state":
        send({
            "type": "response", "id": rid, "command": "get_state", "success": True,
            "data": {
                "sessionId": "sess-a-new",
                "sessionFile": session_arg,
                "sessionName": session_name,
                "model": {"provider": "anthropic", "id": "claude-opus-4-5", "contextWindow": 200000},
                "thinkingLevel": "high",
                "isStreaming": False,
                "isCompacting": False,
                "messageCount": 2,
                "pendingMessageCount": 0
            }
        })
    elif t == "get_messages":
        send({
            "type": "response", "id": rid, "command": "get_messages", "success": True,
            "data": {
                "messages": [
                    {"id": "m1", "role": "user", "content": "Hello"},
                    {"id": "m2", "role": "assistant", "model": "claude-opus-4-5", "content": [{"type": "text", "text": f"Resumed from {session_arg}"}]}
                ]
            }
        })
    elif t == "get_session_stats":
        send({
            "type": "response", "id": rid, "command": "get_session_stats", "success": True,
            "data": {"tokens": {"input": 100, "output": 50, "total": 150}, "contextUsage": {"tokens": 150, "contextWindow": 200000}}
        })
    elif t == "set_session_name":
        session_name = cmd.get("name", session_name)
        send({"type": "response", "id": rid, "command": "set_session_name", "success": True, "data": {}})
    elif t == "get_available_models":
        send({
            "type": "response", "id": rid, "command": "get_available_models", "success": True,
            "data": {
                "models": [
                    {"provider": "anthropic", "id": "claude-opus-4-5", "name": "Claude Opus 4.5 Live", "contextWindow": 200000, "reasoning": True}
                ]
            }
        })
    elif t == "get_fork_messages":
        send({
            "type": "response", "id": rid, "command": "get_fork_messages", "success": True,
            "data": {"messages": [{"entryId": "entry-hello-1", "text": "Hello"}]}
        })
"#;
        std::fs::write(&script_path, script).unwrap();
        let python = which::which("python3").expect("python3 available");

        let driver = PiRpcDriver::new(PiRpcConfig {
            binary_path: python,
            extra_args: vec![script_path.display().to_string()],
            pi_agent_dir: Some(base_dir.clone()),
            ..PiRpcConfig::default()
        });

        // 1. Stateless model catalog works even before any session is created.
        let pre_models = driver.list_models().await.expect("stateless list_models");
        assert!(
            pre_models
                .iter()
                .any(|m| m.provider == "deepseek" && m.model_id == "deepseek-reasoner")
        );

        // 2. Historical scan filters by workspace, tolerates corrupt lines, and sorts desc by updated_at.
        let hist_a = driver
            .list_historical_sessions(&ws_a)
            .await
            .expect("list historical sessions for ws_a");
        assert_eq!(hist_a.len(), 2);
        assert_eq!(hist_a[0].id.as_str(), "sess-a-new");
        assert_eq!(hist_a[0].title, "Refactor UI");
        assert_eq!(hist_a[0].message_count, 2);
        assert_eq!(hist_a[0].model_id.as_deref(), Some("claude-opus-4-5"));
        assert_eq!(hist_a[1].id.as_str(), "sess-a-old");
        assert_eq!(hist_a[1].title, "Fix parser bug");
        assert_eq!(hist_a[1].message_count, 1);

        // Empty workspace filter lists all recent sessions across workspaces.
        let hist_all = driver
            .list_historical_sessions(Path::new(""))
            .await
            .expect("list all historical sessions");
        assert_eq!(hist_all.len(), 3);
        assert_eq!(hist_all[0].id.as_str(), "sess-b");

        // 3. Resume historical session passes `--session <storage_path>` and loads full timeline.
        let snap = driver
            .resume_session(&hist_a[0])
            .await
            .expect("resume session");
        assert_eq!(snap.summary.id.as_str(), "sess-a-new");
        assert_eq!(snap.summary.title, "Refactor UI");
        assert_eq!(snap.summary.thinking_level, ThinkingLevel::High);
        assert!(!snap.summary.supported_thinking_levels.is_empty());
        assert_eq!(snap.entries.len(), 2);
        assert_eq!(snap.entries[0].id, "entry-hello-1");
        assert!(snap.entries.iter().any(|e| matches!(
            &e.kind,
            TimelineEntryKind::AssistantMessage { text, .. }
                if text.contains("2026-01-02_new.jsonl")
        )));

        // 4. Rename session updates summary via `set_session_name`.
        driver
            .rename_session(&snap.summary.id, "UI Polish Done")
            .await
            .expect("rename session");
        let sessions = driver.list_sessions(None).await.expect("list sessions");
        assert_eq!(sessions[0].title, "UI Polish Done");

        // 5. list_models merges live `get_available_models` with stateless catalog.
        let live_merged = driver.list_models().await.expect("merged list_models");
        assert!(
            live_merged
                .iter()
                .any(|m| m.provider == "anthropic" && m.model_id == "claude-opus-4-5")
        );
        assert!(
            live_merged
                .iter()
                .any(|m| m.provider == "deepseek" && m.model_id == "deepseek-reasoner")
        );

        driver
            .close_session(&snap.summary.id)
            .await
            .expect("close resumed session");
        let _ = std::fs::remove_dir_all(base_dir);
    }

    #[test]
    fn pi_timestamps_and_fork_entry_reconciliation_work() {
        let sid = SessionId::new("s-ts");
        let msgs = vec![
            json!({
                "role": "user",
                "timestamp": 1_735_689_600_000i64,
                "content": "First question"
            }),
            json!({
                "role": "assistant",
                "timestamp": "2025-01-01T00:05:00Z",
                "model": "claude-sonnet-4",
                "content": [{"type": "text", "text": "First answer"}]
            }),
            json!({
                "role": "user",
                "timestamp": 1_735_690_200i64,
                "content": "Second question"
            }),
        ];
        let mut entries = pi_messages_to_timeline(&sid, &msgs);
        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries[0].timestamp.to_rfc3339(),
            "2025-01-01T00:00:00+00:00"
        );
        assert_eq!(
            entries[1].timestamp.to_rfc3339(),
            "2025-01-01T00:05:00+00:00"
        );
        assert_eq!(
            entries[2].timestamp.to_rfc3339(),
            "2025-01-01T00:10:00+00:00"
        );

        let fork_msgs = vec![
            PiForkMessage {
                entry_id: "real-entry-1".to_owned(),
                text: "First question".to_owned(),
            },
            PiForkMessage {
                entry_id: "real-entry-2".to_owned(),
                text: "Second question".to_owned(),
            },
        ];
        // Before reconciliation, synthetic msg-2 resolves to real-entry-2.
        assert_eq!(
            resolve_fork_entry_id("msg-2", &entries, &fork_msgs).as_deref(),
            Some("real-entry-2")
        );
        // After reconciliation, user entries directly hold real Pi entryIds.
        reconcile_fork_entry_ids(&mut entries, &fork_msgs);
        assert_eq!(entries[0].id, "real-entry-1");
        assert_eq!(entries[2].id, "real-entry-2");
    }

    #[test]
    fn pi_historical_scan_skips_unrelated_workspaces_early_and_avoids_parsing_tool_results() {
        let base_dir = std::env::temp_dir().join(format!("amazme-pi-fast-{}", Uuid::new_v4()));
        let ws_target = base_dir.join("target-ws");
        let ws_other = base_dir.join("other-ws");
        std::fs::create_dir_all(&ws_target).unwrap();
        std::fs::create_dir_all(&ws_other).unwrap();

        // Unrelated workspace file with an intentionally huge corrupted trailing body.
        let other_file = base_dir.join("other.jsonl");
        let giant_garbage = "x".repeat(512 * 1024);
        std::fs::write(
            &other_file,
            format!(
                "{}\n{{\"type\":\"message\",\"message\":{{\"role\":\"toolResult\",\"content\":\"{}\"}}}}\n",
                json!({"type": "session", "id": "other-1", "timestamp": "2026-01-05T00:00:00Z", "cwd": ws_other}),
                giant_garbage
            ),
        )
        .unwrap();

        // Target workspace file with a large toolResult line and an assistant line with model at the end.
        let target_file = base_dir.join("target.jsonl");
        let big_output = "y".repeat(256 * 1024);
        std::fs::write(
            &target_file,
            format!(
                "{}\n{}\n{{\"type\":\"message\",\"timestamp\":\"2026-01-05T00:02:00Z\",\"message\":{{\"role\":\"toolResult\",\"content\":\"{}\"}}}}\n{{\"type\":\"message\",\"timestamp\":\"2026-01-05T00:03:00Z\",\"message\":{{\"role\":\"assistant\",\"content\":\"{}\",\"model\":\"gpt-5\"}}}}\n",
                json!({"type": "session", "id": "target-1", "timestamp": "2026-01-05T00:00:00Z", "cwd": ws_target}),
                json!({"type": "message", "timestamp": "2026-01-05T00:01:00Z", "message": {"role": "user", "content": "Optimize scanner"}}),
                big_output,
                big_output
            ),
        )
        .unwrap();

        let results = scan_pi_historical_sessions(&base_dir, &ws_target).expect("scan");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id.as_str(), "target-1");
        assert_eq!(results[0].title, "Optimize scanner");
        assert_eq!(results[0].message_count, 2);
        assert_eq!(results[0].model_id.as_deref(), Some("gpt-5"));
        assert_eq!(
            results[0].updated_at.to_rfc3339(),
            "2026-01-05T00:03:00+00:00"
        );

        let _ = std::fs::remove_dir_all(base_dir);
    }

    #[test]
    fn real_pi_historical_sessions_scan_is_fast_if_present() {
        let Some(sessions_dir) = resolve_pi_sessions_dir(None) else {
            return;
        };
        if !sessions_dir.is_dir() {
            return;
        }
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let started = std::time::Instant::now();
        let results = scan_pi_historical_sessions(&sessions_dir, &cwd).expect("scan real pi dir");
        let elapsed = started.elapsed();
        eprintln!(
            "H8 real Pi sessions scan ({} matching entries): {:?}",
            results.len(),
            elapsed
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "workspace-filtered Pi historical scan took too long: {elapsed:?}"
        );
    }

    fn build_deep_get_tree_response_json(depth: usize) -> String {
        assert!(depth >= 20, "depth must be >= 20 for branch test");
        let leaf_id = format!("e-{}", depth - 1);
        let mut out = String::with_capacity(depth * 220);
        out.push_str(r#"{"id":"req-deep","type":"response","command":"get_tree","success":true,"data":{"leafId":""#);
        out.push_str(&leaf_id);
        out.push_str(r#"","tree":["#);

        for idx in 0..depth {
            let role = if idx % 2 == 0 { "user" } else { "assistant" };
            let parent_json = if idx == 0 {
                "null".to_owned()
            } else {
                format!(r#""e-{}""#, idx - 1)
            };
            out.push_str(&format!(
                r#"{{"entry":{{"type":"message","id":"e-{idx}","parentId":{parent_json},"timestamp":"2026-01-01T00:00:00Z","message":{{"role":"{role}","content":"turn {idx} with \"quotes\" and \\\\ slash"}}}},"children":["#
            ));
        }

        // 闭合内层 children 与节点；在第 10 层附带一条非激活侧分支以验证 is_active_branch 判定。
        for idx in (0..depth).rev() {
            if idx == 10 {
                out.push_str(
                    r#",{"entry":{"type":"message","id":"side-branch-leaf","parentId":"e-10","timestamp":"2026-01-01T00:00:01Z","message":{"role":"assistant","content":"side"}},"children":[]}"#,
                );
            }
            out.push_str("]}");
        }

        out.push_str("]}}");
        out
    }

    #[test]
    fn pi_stdout_and_tree_parser_handles_300_level_deep_tree_without_overflow() {
        let depth = 300usize;
        let raw_line = build_deep_get_tree_response_json(depth);

        // 先证实默认 serde_json::from_str 确实会触发 128 层递归上限。
        let default_err = serde_json::from_str::<Value>(&raw_line)
            .expect_err("default serde_json must reject 300-level deep tree");
        assert!(
            default_err.to_string().contains("recursion limit"),
            "unexpected error: {default_err}"
        );

        // 使用 parse_pi_stdout_json 成功解析，不触发递归限制也不爆栈。
        let mut parsed =
            parse_pi_stdout_json(&raw_line).expect("parse_pi_stdout_json parses 300-level tree");
        assert_eq!(parsed.get("type").and_then(Value::as_str), Some("response"));
        assert_eq!(
            parsed.get("command").and_then(Value::as_str),
            Some("get_tree")
        );
        let data = parsed
            .as_object_mut()
            .and_then(|o| o.remove("data"))
            .expect("data object exists");
        drop_json_value_iteratively(parsed);

        let tree = parse_pi_session_tree(&data);
        drop_json_value_iteratively(data);

        assert_eq!(tree.active_leaf_id.as_deref(), Some("e-299"));
        assert_eq!(tree.roots.len(), 1);

        let mut cursor = &tree.roots[0];
        let mut saw_side_branch = false;
        for idx in 0..depth {
            assert_eq!(cursor.entry_id, format!("e-{idx}"));
            assert!(cursor.is_active_branch, "node e-{idx} should be active");
            assert_eq!(cursor.is_leaf, idx + 1 == depth);

            if idx == 10 {
                assert_eq!(cursor.children.len(), 2);
                let side = &cursor.children[1];
                assert_eq!(side.entry_id, "side-branch-leaf");
                assert!(!side.is_active_branch);
                assert!(side.is_leaf);
                saw_side_branch = true;
            }
            if idx + 1 < depth {
                cursor = &cursor.children[0];
            }
        }
        assert!(saw_side_branch);
        drop(tree);
    }

    #[tokio::test]
    async fn pi_rpc_driver_get_session_tree_succeeds_for_300_level_deep_response() {
        let script_path =
            std::env::temp_dir().join(format!("mock-pi-deep-tree-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def build_deep_tree_json(rid, depth):
    parts = [f'{{"id":"{rid}","type":"response","command":"get_tree","success":true,"data":{{"leafId":"e-{depth - 1}","tree":[']
    for i in range(depth):
        role = "user" if i % 2 == 0 else "assistant"
        parent = "null" if i == 0 else f'"e-{i - 1}"'
        parts.append(f'{{"entry":{{"type":"message","id":"e-{i}","parentId":{parent},"timestamp":"2026-01-01T00:00:00Z","message":{{"role":"{role}","content":"turn {i}"}}}},"children":[')
    parts.append("]}" * depth)
    parts.append("]}}")
    return "".join(parts)

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    t = msg.get("type")
    rid = msg.get("id")
    if t == "get_state":
        send({
            "id": rid, "type": "response", "command": "get_state", "success": True,
            "data": {
                "model": {"provider": "anthropic", "id": "claude-sonnet-4", "contextWindow": 200000},
                "thinkingLevel": "medium", "isStreaming": False, "isCompacting": False,
                "sessionId": "pi-deep-1", "sessionName": "Deep Tree", "messageCount": 300, "pendingMessageCount": 0
            }
        })
    elif t == "get_tree":
        sys.stdout.write(build_deep_tree_json(rid, 300) + "\n")
        sys.stdout.flush()
"#;
        std::fs::write(&script_path, script).expect("write deep tree mock pi script");
        let python = which::which("python3").expect("python3 available");
        let driver = PiRpcDriver::new(PiRpcConfig {
            binary_path: python,
            extra_args: vec![script_path.display().to_string()],
            working_dir: None,
            bridge_env: None,
            rpc_timeout: Duration::from_secs(5),
            pi_agent_dir: None,
        });

        let summary = driver
            .create_session(CreateSessionRequest::default())
            .await
            .expect("create deep tree session");
        let tree = driver
            .get_session_tree(&summary.id)
            .await
            .expect("300-level deep get_tree must resolve without timeout");
        assert_eq!(tree.active_leaf_id.as_deref(), Some("e-299"));
        assert_eq!(tree.roots.len(), 1);
        assert_eq!(tree.roots[0].entry_id, "e-0");
        assert!(tree.roots[0].is_active_branch);

        let mut depth_count = 0usize;
        let mut cursor = &tree.roots[0];
        loop {
            depth_count += 1;
            if cursor.children.is_empty() {
                assert_eq!(cursor.entry_id, "e-299");
                assert!(cursor.is_leaf);
                break;
            }
            cursor = &cursor.children[0];
        }
        assert_eq!(depth_count, 300);

        driver
            .close_session(&summary.id)
            .await
            .expect("close deep tree session");
        let _ = std::fs::remove_file(script_path);
    }

    #[test]
    fn pi_historical_scan_identifies_main_vs_subagent_sessions() {
        let base_dir = std::env::temp_dir().join(format!("amazme-pi-subagent-{}", Uuid::new_v4()));
        let ws_target = base_dir.join("target-ws");
        let ws_other = base_dir.join("other-ws");
        let sessions_dir = base_dir.join("sessions").join("--target-ws--");
        let nested_run_dir = sessions_dir
            .join("parent-dir")
            .join("child-uuid")
            .join("run-0");
        let ancestor_subagent_dir = sessions_dir.join("subagents").join("worker-1");
        std::fs::create_dir_all(&ws_target).unwrap();
        std::fs::create_dir_all(&ws_other).unwrap();
        std::fs::create_dir_all(&nested_run_dir).unwrap();
        std::fs::create_dir_all(&ancestor_subagent_dir).unwrap();

        // 1. 普通主会话
        std::fs::write(
            sessions_dir.join("2026-01-01_main.jsonl"),
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "main-1", "timestamp": "2026-01-01T10:00:00Z", "cwd": ws_target}),
                json!({"type": "message", "timestamp": "2026-01-01T10:01:00Z", "message": {"role": "user", "content": "帮我重构 diff 引擎"}}),
            ),
        )
        .unwrap();

        // 2. /fork 或 /clone 产生的主会话（仅包含 parentSession / parentSessionId，不应误判为子代理）
        std::fs::write(
            sessions_dir.join("2026-01-01_fork_parent_session.jsonl"),
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "fork-parent-session", "timestamp": "2026-01-01T10:02:00Z", "cwd": ws_target, "parentSession": "/tmp/parent.jsonl"}),
                json!({"type": "message", "timestamp": "2026-01-01T10:02:01Z", "message": {"role": "user", "content": "Continue refactoring from branch"}}),
            ),
        )
        .unwrap();
        std::fs::write(
            sessions_dir.join("2026-01-01_fork_parent_id.jsonl"),
            format!(
                "{}\n",
                json!({"type": "session", "id": "fork-parent-id", "timestamp": "2026-01-01T10:03:00Z", "cwd": ws_target, "parentSessionId": "main-1", "metadata": {"parentSession": "/tmp/parent.jsonl"}}),
            ),
        )
        .unwrap();

        // 3. 显式 isSubagent / metadata.role: subagent
        std::fs::write(
            sessions_dir.join("2026-01-01_flag.jsonl"),
            format!(
                "{}\n",
                json!({"type": "session", "id": "sub-flag", "timestamp": "2026-01-01T10:04:00Z", "cwd": ws_target, "isSubagent": true}),
            ),
        )
        .unwrap();
        std::fs::write(
            sessions_dir.join("2026-01-01_meta_role.jsonl"),
            format!(
                "{}\n",
                json!({"type": "session", "id": "sub-meta-role", "timestamp": "2026-01-01T10:05:00Z", "cwd": ws_target, "metadata": {"role": "subagent"}}),
            ),
        )
        .unwrap();

        // 4. 文件名含 subagent 前缀 & 祖先目录含 subagent
        std::fs::write(
            sessions_dir.join("subagent-delegate-123.jsonl"),
            format!(
                "{}\n",
                json!({"type": "session", "id": "sub-filename", "timestamp": "2026-01-01T10:06:00Z", "cwd": ws_target}),
            ),
        )
        .unwrap();
        std::fs::write(
            ancestor_subagent_dir.join("2026-01-01_nested.jsonl"),
            format!(
                "{}\n",
                json!({"type": "session", "id": "sub-ancestor-dir", "timestamp": "2026-01-01T10:06:30Z", "cwd": ws_target}),
            ),
        )
        .unwrap();

        // 5. 标题（session_info.name 及首条消息兜底标题）为泛化 subagent- / subagent / subagent:
        std::fs::write(
            sessions_dir.join("2026-01-01_title.jsonl"),
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "sub-title", "timestamp": "2026-01-01T10:07:00Z", "cwd": ws_target}),
                json!({"type": "session_info", "timestamp": "2026-01-01T10:07:01Z", "name": "subagent-auditor-42"}),
            ),
        )
        .unwrap();
        std::fs::write(
            sessions_dir.join("2026-01-01_fallback_title.jsonl"),
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "sub-fallback-title", "timestamp": "2026-01-01T10:07:30Z", "cwd": ws_target}),
                json!({"type": "message", "timestamp": "2026-01-01T10:07:31Z", "message": {"role": "user", "content": "subagent worker check lint"}}),
            ),
        )
        .unwrap();

        // 6. 首条用户消息为子代理提示模板
        std::fs::write(
            sessions_dir.join("2026-01-01_prompt.jsonl"),
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "sub-prompt", "timestamp": "2026-01-01T10:08:00Z", "cwd": ws_target}),
                json!({"type": "message", "timestamp": "2026-01-01T10:08:01Z", "message": {"role": "user", "content": [{"type": "text", "text": "Task: Read-only review. Do not edit or write any file."}]}}),
            ),
        )
        .unwrap();

        // 7. 嵌套 run-0/session.jsonl 形态
        std::fs::write(
            nested_run_dir.join("session.jsonl"),
            format!(
                "{}\n",
                json!({"type": "session", "id": "sub-run-dir", "timestamp": "2026-01-01T10:09:00Z", "cwd": ws_target}),
            ),
        )
        .unwrap();

        // 8. 其他工作区的子代理会话应因 cwd 早退被排除
        std::fs::write(
            sessions_dir.join("2026-01-01_other_ws.jsonl"),
            format!(
                "{}\n",
                json!({"type": "session", "id": "other-sub", "timestamp": "2026-01-01T10:10:00Z", "cwd": ws_other, "isSubagent": true}),
            ),
        )
        .unwrap();

        let results =
            scan_pi_historical_sessions(&base_dir.join("sessions"), &ws_target).expect("scan");
        let by_id: HashMap<&str, bool> = results
            .iter()
            .map(|e| (e.id.as_str(), e.is_subagent))
            .collect();

        assert_eq!(by_id.len(), 11);
        assert_eq!(by_id.get("main-1"), Some(&false));
        assert_eq!(by_id.get("fork-parent-session"), Some(&false));
        assert_eq!(by_id.get("fork-parent-id"), Some(&false));
        assert_eq!(by_id.get("sub-flag"), Some(&true));
        assert_eq!(by_id.get("sub-meta-role"), Some(&true));
        assert_eq!(by_id.get("sub-filename"), Some(&true));
        assert_eq!(by_id.get("sub-ancestor-dir"), Some(&true));
        assert_eq!(by_id.get("sub-title"), Some(&true));
        assert_eq!(by_id.get("sub-fallback-title"), Some(&true));
        assert_eq!(by_id.get("sub-prompt"), Some(&true));
        assert_eq!(by_id.get("sub-run-dir"), Some(&true));
        assert!(!by_id.contains_key("other-sub"));

        let _ = std::fs::remove_dir_all(base_dir);
    }

    #[tokio::test]
    async fn pi_rpc_driver_shutdown_terminates_all_active_sessions() {
        let script_path =
            std::env::temp_dir().join(format!("mock-pi-shutdown-{}.py", Uuid::new_v4()));
        let script = r#"import json, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if msg.get("type") == "get_state":
        send({
            "id": msg.get("id"), "type": "response", "command": "get_state", "success": True,
            "data": {
                "model": {"provider": "anthropic", "id": "claude-sonnet-4", "contextWindow": 200000},
                "thinkingLevel": "medium", "isStreaming": False, "isCompacting": False,
                "sessionId": f"pi-shutdown-{msg.get('id')}", "sessionName": "Shutdown Test",
                "messageCount": 0, "pendingMessageCount": 0
            }
        })
"#;
        std::fs::write(&script_path, script).expect("write mock pi shutdown script");
        let python = which::which("python3").expect("python3 available");
        let driver = PiRpcDriver::new(PiRpcConfig {
            binary_path: python,
            extra_args: vec![script_path.display().to_string()],
            working_dir: None,
            bridge_env: None,
            rpc_timeout: Duration::from_secs(5),
            pi_agent_dir: None,
        });

        let s1 = driver
            .create_session(CreateSessionRequest::default())
            .await
            .expect("create session 1");
        let s2 = driver
            .create_session(CreateSessionRequest::default())
            .await
            .expect("create session 2");
        assert_eq!(driver.sessions.read().len(), 2);

        driver.shutdown().await;
        assert!(driver.sessions.read().is_empty());
        assert!(driver.get_state(&s1.id).await.is_err());
        assert!(driver.get_state(&s2.id).await.is_err());

        let _ = std::fs::remove_file(script_path);
    }

    #[tokio::test]
    async fn pi_rpc_driver_excludes_active_session_file_and_id_from_historical_sessions() {
        let base_dir = std::env::temp_dir().join(format!("amazme-pi-dedup-{}", Uuid::new_v4()));
        let ws = base_dir.join("workspace");
        let agent_dir = base_dir.join("pi-agent");
        let sessions_dir = agent_dir.join("sessions").join("--workspace--");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&sessions_dir).unwrap();

        let active_file = sessions_dir.join("2026-01-02_active.jsonl");
        let older_file = sessions_dir.join("2026-01-01_older.jsonl");
        std::fs::write(
            &active_file,
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "pi-real-active-id", "timestamp": "2026-01-02T10:00:00Z", "cwd": ws}),
                json!({"type": "message", "timestamp": "2026-01-02T10:01:00Z", "message": {"role": "user", "content": "Active session turn"}}),
            ),
        )
        .unwrap();
        std::fs::write(
            &older_file,
            format!(
                "{}\n{}\n",
                json!({"type": "session", "id": "pi-older-id", "timestamp": "2026-01-01T10:00:00Z", "cwd": ws}),
                json!({"type": "message", "timestamp": "2026-01-01T10:01:00Z", "message": {"role": "user", "content": "Older session turn"}}),
            ),
        )
        .unwrap();

        let script_path = base_dir.join("mock-pi-dedup.py");
        let script = format!(
            r#"import json, sys

SESSION_FILE = {session_file:?}

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if msg.get("type") == "get_state":
        send({{
            "id": msg.get("id"), "type": "response", "command": "get_state", "success": True,
            "data": {{
                "model": {{"provider": "anthropic", "id": "claude-sonnet-4", "contextWindow": 200000}},
                "thinkingLevel": "medium", "isStreaming": False, "isCompacting": False,
                "sessionId": "pi-real-active-id", "sessionFile": SESSION_FILE,
                "sessionName": "Active Pi", "messageCount": 1, "pendingMessageCount": 0
            }}
        }})
"#,
            session_file = active_file.display().to_string(),
        );
        std::fs::write(&script_path, script).unwrap();

        let python = which::which("python3").expect("python3 available");
        let driver = PiRpcDriver::new(PiRpcConfig {
            binary_path: python,
            extra_args: vec![script_path.display().to_string()],
            working_dir: Some(ws.clone()),
            bridge_env: None,
            rpc_timeout: Duration::from_secs(5),
            pi_agent_dir: Some(agent_dir),
        });

        // Create active Pi session (driver assigns a local provisional UUID distinct from pi-real-active-id).
        let summary = driver
            .create_session(CreateSessionRequest {
                workspace_path: Some(ws.clone()),
                ..CreateSessionRequest::default()
            })
            .await
            .expect("create active pi session");
        assert_ne!(summary.id.as_str(), "pi-real-active-id");

        // Active session's JSONL file & native sessionId must be excluded from historical list.
        let during_active = driver
            .list_historical_sessions(&ws)
            .await
            .expect("list historical during active");
        let ids_during: Vec<&str> = during_active.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids_during, vec!["pi-older-id"]);

        // Closing the active session restores it to the resumable historical list.
        driver
            .close_session(&summary.id)
            .await
            .expect("close active pi session");
        let after_close = driver
            .list_historical_sessions(&ws)
            .await
            .expect("list historical after close");
        let ids_after: Vec<&str> = after_close.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids_after, vec!["pi-real-active-id", "pi-older-id"]);

        let _ = std::fs::remove_dir_all(base_dir);
    }
}
