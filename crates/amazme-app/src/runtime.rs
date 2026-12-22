//! Asynchronous desktop runtime (`AppRuntime`) bridging `CockpitView`, `AppStateStore`,
//! `PreferencesStore`, `DesktopBridgeServer`, Git/workspace helpers, and multi-harness drivers.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use amazme_core::{
    AppState, AppStateStore, ApprovalDecision, BridgeAction, CoreError, CreateSessionRequest,
    DesktopContext, DiffFile, DiscoveredHarness, HarnessDriver, HarnessEvent, HarnessEventKind,
    HarnessKind, HarnessProtocol, Preferences, PreferencesStore, PromptRequest, SessionId,
    SessionStatus, ThemePreference, ThinkingLevel, ToolKind, WorkspaceEntry,
};
use amazme_harness::{
    AcpConfig, AcpDriver, BridgeEnv, DEFAULT_MAX_FILE_BYTES, DesktopBridgeServer, DshConfig,
    DshDriver, HarnessRegistry, PiRpcConfig, PiRpcDriver, current_branch,
    discover_harnesses_async_with_custom, format_explicit_desktop_context, read_workspace_file,
    workspace_git_diff,
};
use amazme_ui::{
    FilePreview, ModelOption, ToastLevel, ToastNotification, UiCommand, UiCommandSender, UiEvent,
};
use anyhow::{Context as _, Result};
use chrono::Utc;
use gpui_kit::component::ThemeMode;
use parking_lot::RwLock;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use uuid::Uuid;

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// Configuration for starting an [`AppRuntime`] instance.
#[derive(Debug, Clone)]
pub struct AppRuntimeConfig {
    pub preferences_store: PreferencesStore,
    /// Optional workspace directory auto-registered only when no persisted workspaces exist.
    pub initial_workspace: Option<PathBuf>,
    /// Whether to run asynchronous local harness binary discovery on startup.
    pub auto_discover: bool,
    /// Whether to start the local loopback [`DesktopBridgeServer`].
    pub start_bridge: bool,
}

impl AppRuntimeConfig {
    /// Production configuration backed by the OS default `preferences.json` location.
    pub fn production() -> Self {
        let preferences_store = PreferencesStore::default_location().unwrap_or_else(|err| {
            tracing::warn!(?err, "falling back to temporary preferences path");
            PreferencesStore::with_path(std::env::temp_dir().join("amazme-preferences.json"))
        });

        // Auto-include current working directory only if it looks like a real workspace/project.
        let initial_workspace = std::env::current_dir().ok().filter(|dir| {
            dir.join(".git").exists()
                || dir.join("Cargo.toml").exists()
                || dir.join("package.json").exists()
                || dir.join("pyproject.toml").exists()
        });

        Self {
            preferences_store,
            initial_workspace,
            auto_discover: true,
            start_bridge: true,
        }
    }
}

/// Live handle returned when [`AppRuntime::start`] finishes bootstrapping.
pub struct AppRuntimeHandle {
    pub initial_state: AppState,
    pub initial_preferences: Preferences,
    pub cmd_tx: UiCommandSender,
    pub ui_event_rx: mpsc::UnboundedReceiver<UiEvent>,
    pub bridge_url: Option<String>,
    pub bridge_token: Option<String>,
    pub state_store: AppStateStore,
    pub desktop_context: Arc<RwLock<DesktopContext>>,
    pub controller: RuntimeController,
}

/// Cloneable control handle for registering custom drivers and triggering graceful shutdown.
#[derive(Clone)]
pub struct RuntimeController {
    internal_tx: mpsc::UnboundedSender<InternalMessage>,
    task_finished: Arc<parking_lot::Mutex<Option<JoinHandle<()>>>>,
}

impl RuntimeController {
    /// Dynamically register a harness driver and wait until the runtime actor activates it.
    pub async fn register_driver(&self, driver: Arc<dyn HarnessDriver>) {
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .internal_tx
            .send(InternalMessage::RegisterDriver {
                driver,
                ack: ack_tx,
            })
            .is_ok()
        {
            let _ = ack_rx.await;
        }
    }

    /// Gracefully stop all active harness sessions, background tasks, and the bridge server.
    pub async fn shutdown(&self) {
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .internal_tx
            .send(InternalMessage::Shutdown(ack_tx))
            .is_ok()
        {
            let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, ack_rx).await;
        }
        let handle = self.task_finished.lock().take();
        if let Some(join) = handle {
            let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, join).await;
        }
    }
}

/// Validated external target permitted for [`UiCommand::OpenExternal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalTarget {
    Url(String),
    LocalPath(PathBuf),
}

enum DriverCloser {
    Pi(Arc<PiRpcDriver>),
    Dsh(Arc<DshDriver>),
    Acp(Arc<AcpDriver>),
    Custom(Arc<dyn HarnessDriver>),
}

impl DriverCloser {
    fn as_trait(&self) -> Arc<dyn HarnessDriver> {
        match self {
            Self::Pi(d) => Arc::clone(d) as Arc<dyn HarnessDriver>,
            Self::Dsh(d) => Arc::clone(d) as Arc<dyn HarnessDriver>,
            Self::Acp(d) => Arc::clone(d) as Arc<dyn HarnessDriver>,
            Self::Custom(d) => Arc::clone(d),
        }
    }

    async fn fetch_available_models(&self, session_id: &SessionId) -> Vec<ModelOption> {
        let raw = match self {
            Self::Pi(d) => d.get_available_models(session_id).await.unwrap_or_default(),
            Self::Dsh(d) => d.available_models(session_id).await,
            Self::Acp(d) => d.available_models(session_id).await,
            Self::Custom(_) => Vec::new(),
        };
        raw.into_iter()
            .map(|(provider, model_id, display_name)| {
                ModelOption::new(provider, model_id, display_name)
            })
            .collect()
    }

    async fn refresh_initial_stats(&self, session_id: &SessionId) {
        if let Self::Pi(d) = self {
            let _ = d.get_session_stats(session_id).await;
        }
    }

    async fn close_session(&self, session_id: &SessionId) {
        match self {
            Self::Pi(d) => {
                if let Err(err) = d.close_session(session_id).await {
                    tracing::debug!(?err, %session_id, "pi close_session returned error");
                }
            }
            Self::Dsh(d) => {
                if let Err(err) = d.close_session(session_id).await {
                    tracing::debug!(?err, %session_id, "dsh close_session returned error");
                }
            }
            Self::Acp(d) => {
                if let Err(err) = d.close_session(session_id).await {
                    tracing::debug!(?err, %session_id, "acp close_session returned error");
                }
            }
            Self::Custom(d) => {
                let _ = d.abort(session_id).await;
            }
        }
    }

    async fn shutdown(&self, active_sessions: &[SessionId]) {
        match self {
            Self::Pi(d) => {
                for sid in active_sessions {
                    let _ = d.close_session(sid).await;
                }
            }
            Self::Dsh(d) => {
                for sid in active_sessions {
                    let _ = d.close_session(sid).await;
                }
                d.shutdown().await;
            }
            Self::Acp(d) => {
                for sid in active_sessions {
                    let _ = d.close_session(sid).await;
                }
                d.shutdown().await;
            }
            Self::Custom(d) => {
                for sid in active_sessions {
                    let _ = d.abort(sid).await;
                }
            }
        }
    }
}

enum InternalMessage {
    HarnessesDiscovered {
        discovered: Vec<DiscoveredHarness>,
        notify_toast: bool,
    },
    GitDiffReady {
        workspace_path: PathBuf,
        branch: Option<String>,
        files: Vec<DiffFile>,
    },
    RegisterDriver {
        driver: Arc<dyn HarnessDriver>,
        ack: oneshot::Sender<()>,
    },
    Shutdown(oneshot::Sender<()>),
}

struct RegisteredDriver {
    id: u64,
    closer: DriverCloser,
}

/// Asynchronous application runtime coordinator.
pub struct AppRuntime {
    prefs_store: PreferencesStore,
    prefs: Preferences,
    state_store: AppStateStore,
    desktop_context: Arc<RwLock<DesktopContext>>,
    bridge_server: Option<DesktopBridgeServer>,
    registry: HarnessRegistry,
    typed_drivers: HashMap<HarnessKind, RegisteredDriver>,
    subscribed_driver_ids: HashSet<u64>,
    next_driver_id: u64,
    session_drivers: HashMap<SessionId, (HarnessKind, Arc<dyn HarnessDriver>)>,
    ui_event_tx: mpsc::UnboundedSender<UiEvent>,
    harness_event_tx: mpsc::UnboundedSender<HarnessEvent>,
    internal_tx: mpsc::UnboundedSender<InternalMessage>,
    forwarder_tasks: Vec<JoinHandle<()>>,
    background_tasks: Vec<JoinHandle<()>>,
}

impl AppRuntime {
    /// Start the asynchronous runtime on the current Tokio runtime.
    pub async fn start(config: AppRuntimeConfig) -> Result<AppRuntimeHandle> {
        let mut prefs = config.preferences_store.load_or_default().sanitized();

        // Only register `initial_workspace` when the user has no persisted workspaces yet.
        // Never persist implicit personal memory or hidden prompt history.
        if prefs.workspaces.is_empty()
            && let Some(dir) = config.initial_workspace.as_ref().filter(|p| p.is_dir())
        {
            let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
            prefs.workspaces.push(WorkspaceEntry::from_path(canonical));
        }

        let state_store = AppStateStore::from_preferences(&prefs);
        let initial_desktop_context = state_store.read(|s| s.desktop_context.clone());
        let desktop_context = Arc::new(RwLock::new(initial_desktop_context));

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (ui_event_tx, ui_event_rx) = mpsc::unbounded_channel();
        let (harness_event_tx, harness_event_rx) = mpsc::unbounded_channel();
        let (bridge_action_tx, bridge_action_rx) = mpsc::unbounded_channel();
        let (internal_tx, internal_rx) = mpsc::unbounded_channel();

        let (bridge_server, bridge_url, bridge_token) = if config.start_bridge {
            let server = DesktopBridgeServer::start(
                Arc::clone(&desktop_context),
                state_store.clone(),
                bridge_action_tx,
            )
            .await
            .context("failed to start local desktop bridge server")?;
            let url = server.url().to_owned();
            let token = server.token().to_owned();
            tracing::info!(url = %url, "started local AmazMe desktop bridge");
            (Some(server), Some(url), Some(token))
        } else {
            (None, None, None)
        };

        let initial_state = state_store.snapshot();
        let initial_preferences = prefs.clone();
        let active_workspace_on_boot = initial_state.active_workspace().map(|w| w.path.clone());

        let mut runtime = Self {
            prefs_store: config.preferences_store,
            prefs,
            state_store: state_store.clone(),
            desktop_context: Arc::clone(&desktop_context),
            bridge_server,
            registry: HarnessRegistry::new(),
            typed_drivers: HashMap::new(),
            subscribed_driver_ids: HashSet::new(),
            next_driver_id: 1,
            session_drivers: HashMap::new(),
            ui_event_tx,
            harness_event_tx,
            internal_tx: internal_tx.clone(),
            forwarder_tasks: Vec::new(),
            background_tasks: Vec::new(),
        };

        if config.auto_discover {
            runtime.spawn_harness_discovery(false);
        }
        if let Some(ws_path) = active_workspace_on_boot {
            runtime.spawn_git_diff_refresh(ws_path);
        }

        let join_handle = tokio::spawn(async move {
            runtime
                .run_loop(cmd_rx, harness_event_rx, bridge_action_rx, internal_rx)
                .await;
        });

        let controller = RuntimeController {
            internal_tx,
            task_finished: Arc::new(parking_lot::Mutex::new(Some(join_handle))),
        };

        Ok(AppRuntimeHandle {
            initial_state,
            initial_preferences,
            cmd_tx,
            ui_event_rx,
            bridge_url,
            bridge_token,
            state_store,
            desktop_context,
            controller,
        })
    }

    async fn run_loop(
        &mut self,
        mut cmd_rx: mpsc::UnboundedReceiver<UiCommand>,
        mut harness_event_rx: mpsc::UnboundedReceiver<HarnessEvent>,
        mut bridge_action_rx: mpsc::UnboundedReceiver<BridgeAction>,
        mut internal_rx: mpsc::UnboundedReceiver<InternalMessage>,
    ) {
        let mut shutdown_ack: Option<oneshot::Sender<()>> = None;

        loop {
            tokio::select! {
                maybe_cmd = cmd_rx.recv() => {
                    match maybe_cmd {
                        Some(cmd) => self.handle_ui_command(cmd).await,
                        None => {
                            // UI dropped its command sender; tear down cleanly.
                            break;
                        }
                    }
                }
                maybe_ev = harness_event_rx.recv() => {
                    if let Some(ev) = maybe_ev {
                        self.handle_harness_event(ev);
                    }
                }
                maybe_action = bridge_action_rx.recv() => {
                    if let Some(action) = maybe_action {
                        self.handle_bridge_action(action);
                    }
                }
                maybe_internal = internal_rx.recv() => {
                    match maybe_internal {
                        Some(InternalMessage::HarnessesDiscovered { discovered, notify_toast }) => {
                            self.apply_discovered_harnesses(discovered, notify_toast);
                        }
                        Some(InternalMessage::GitDiffReady { workspace_path, branch, files }) => {
                            self.apply_git_diff_result(workspace_path, branch, files);
                        }
                        Some(InternalMessage::RegisterDriver { driver, ack }) => {
                            self.register_custom_driver(driver);
                            let _ = ack.send(());
                        }
                        Some(InternalMessage::Shutdown(ack)) => {
                            shutdown_ack = Some(ack);
                            break;
                        }
                        None => break,
                    }
                }
            }
        }

        self.shutdown_all().await;
        if let Some(ack) = shutdown_ack {
            let _ = ack.send(());
        }
    }

    fn emit_ui(&self, event: UiEvent) {
        let _ = self.ui_event_tx.send(event);
    }

    fn emit_state_snapshot(&self) {
        self.emit_ui(UiEvent::StateUpdated(Box::new(self.state_store.snapshot())));
    }

    fn emit_toast(&self, level: ToastLevel, title: impl Into<String>, body: Option<String>) {
        self.emit_ui(UiEvent::ToastNotification(ToastNotification {
            id: Uuid::new_v4().to_string(),
            level,
            title: title.into(),
            body,
        }));
    }

    fn sync_bridge_context(&self) {
        let latest = self.state_store.read(|s| s.desktop_context.clone());
        *self.desktop_context.write() = latest;
    }

    fn save_preferences(&self) {
        if let Err(err) = self.prefs_store.save(&self.prefs) {
            tracing::warn!(?err, "failed to persist preferences");
        }
    }

    fn bridge_env(&self) -> Option<BridgeEnv> {
        self.bridge_server.as_ref().map(|b| b.bridge_env(None))
    }

    fn push_background_task(&mut self, handle: JoinHandle<()>) {
        // M1: Prune finished background task handles so the Vec stays bounded.
        self.background_tasks.retain(|h| !h.is_finished());
        self.background_tasks.push(handle);
    }

    fn alloc_driver_id(&mut self) -> u64 {
        let id = self.next_driver_id;
        self.next_driver_id = self.next_driver_id.saturating_add(1);
        id
    }

    fn ensure_driver_subscribed(&mut self, driver_id: u64, driver: &Arc<dyn HarnessDriver>) {
        if !self.subscribed_driver_ids.insert(driver_id) {
            return;
        }
        self.forwarder_tasks.retain(|h| !h.is_finished());
        let mut rx = driver.subscribe();
        let tx = self.harness_event_tx.clone();
        let handle = tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if tx.send(ev).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "harness event broadcast lagged");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        self.forwarder_tasks.push(handle);
    }

    fn register_custom_driver(&mut self, driver: Arc<dyn HarnessDriver>) {
        let kind = driver.kind();
        let driver_id = self.alloc_driver_id();
        self.ensure_driver_subscribed(driver_id, &driver);
        self.registry.register(Arc::clone(&driver));
        self.typed_drivers.insert(
            kind,
            RegisteredDriver {
                id: driver_id,
                closer: DriverCloser::Custom(driver),
            },
        );
    }

    fn spawn_harness_discovery(&mut self, notify_toast: bool) {
        let tx = self.internal_tx.clone();
        let custom_paths = self.prefs.custom_harness_paths.clone();
        let task = tokio::spawn(async move {
            let discovered = discover_harnesses_async_with_custom(&custom_paths).await;
            let _ = tx.send(InternalMessage::HarnessesDiscovered {
                discovered,
                notify_toast,
            });
        });
        self.push_background_task(task);
    }

    fn apply_discovered_harnesses(
        &mut self,
        discovered: Vec<DiscoveredHarness>,
        notify_toast: bool,
    ) {
        let bridge_env = self.bridge_env();
        let active_kinds: HashSet<HarnessKind> = self
            .session_drivers
            .values()
            .map(|(kind, _)| kind.clone())
            .collect();

        let available_count = discovered.iter().filter(|h| h.available).count();

        // M1: Instantiate each discovered driver ONCE (no duplicate HarnessRegistry::from_discovered),
        // preserving drivers hosting live sessions or registered custom drivers.
        for item in &discovered {
            if !item.available || item.protocol == HarnessProtocol::Unknown {
                continue;
            }
            if active_kinds.contains(&item.kind) {
                continue;
            }
            if matches!(
                self.typed_drivers.get(&item.kind).map(|r| &r.closer),
                Some(DriverCloser::Custom(_))
            ) {
                continue;
            }

            let Some(command) = item.command.clone() else {
                continue;
            };

            let closer = match item.protocol {
                HarnessProtocol::PiRpc => {
                    DriverCloser::Pi(Arc::new(PiRpcDriver::new(PiRpcConfig {
                        binary_path: command,
                        bridge_env: bridge_env.clone(),
                        ..PiRpcConfig::default()
                    })))
                }
                HarnessProtocol::DshAcp => DriverCloser::Dsh(Arc::new(DshDriver::new(DshConfig {
                    binary_path: command,
                    args: item.args.clone(),
                    bridge_env: bridge_env.clone(),
                    ..DshConfig::default()
                }))),
                HarnessProtocol::Acp => {
                    let mut cfg =
                        AcpConfig::new(item.display_name.clone(), command, item.args.clone());
                    cfg.kind = item.kind.clone();
                    cfg.capabilities = item.capabilities;
                    cfg.bridge_env = bridge_env.clone();
                    DriverCloser::Acp(Arc::new(AcpDriver::new(cfg)))
                }
                HarnessProtocol::Unknown => continue,
            };

            let driver_arc = closer.as_trait();
            let driver_id = self.alloc_driver_id();
            self.ensure_driver_subscribed(driver_id, &driver_arc);
            self.registry.register(driver_arc);
            self.typed_drivers.insert(
                item.kind.clone(),
                RegisteredDriver {
                    id: driver_id,
                    closer,
                },
            );
        }

        self.state_store.set_discovered_harnesses(discovered);
        self.emit_state_snapshot();

        if notify_toast {
            self.emit_toast(
                ToastLevel::Info,
                format!("Discovered {available_count} available harness(es)"),
                None,
            );
        }
    }

    fn spawn_git_diff_refresh(&mut self, workspace_path: PathBuf) {
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            let (branch_res, diff_res) = tokio::join!(
                current_branch(&workspace_path),
                workspace_git_diff(&workspace_path)
            );
            let branch = branch_res.ok().flatten();
            let files = diff_res.unwrap_or_default();
            let _ = tx.send(InternalMessage::GitDiffReady {
                workspace_path,
                branch,
                files,
            });
        });
        self.push_background_task(task);
    }

    fn apply_git_diff_result(
        &mut self,
        workspace_path: PathBuf,
        branch: Option<String>,
        files: Vec<DiffFile>,
    ) {
        let dirty_count = files.len();
        self.state_store.write(|state| {
            let is_active = state
                .active_workspace()
                .is_some_and(|w| w.path == workspace_path)
                || state.desktop_context.active_workspace.as_ref() == Some(&workspace_path);
            if is_active {
                state.desktop_context.git_branch = branch;
                state.desktop_context.git_dirty_count = dirty_count;
            }
        });
        self.sync_bridge_context();
        self.emit_ui(UiEvent::GitDiffLoaded {
            workspace_path,
            files,
        });
        self.emit_state_snapshot();
    }

    fn handle_harness_event(&mut self, event: HarnessEvent) {
        let prev_status = self
            .state_store
            .read(|s| s.session(&event.session_id).map(|st| st.summary.status));
        let should_refresh_git = match &event.kind {
            HarnessEventKind::ToolCallFinished(tc) => {
                tc.diff.is_some()
                    || matches!(tc.kind, ToolKind::Edit | ToolKind::Write | ToolKind::Bash)
            }
            HarnessEventKind::SessionStateChanged(summary) => {
                prev_status == Some(SessionStatus::Streaming)
                    && summary.status == SessionStatus::Idle
            }
            _ => false,
        };

        let session_workspace = if should_refresh_git {
            self.state_store.read(|s| {
                s.session(&event.session_id)
                    .and_then(|st| st.summary.workspace_path.clone())
                    .or_else(|| s.active_workspace().map(|w| w.path.clone()))
            })
        } else {
            None
        };

        self.state_store.apply_harness_event(event.clone());
        self.sync_bridge_context();
        self.emit_ui(UiEvent::HarnessEventReceived(Box::new(event)));

        // M10: Automatically refresh Git diff after file-mutating tools or turn completion.
        if let Some(ws) = session_workspace
            && ws.is_dir()
        {
            self.spawn_git_diff_refresh(ws);
        }
    }

    fn handle_bridge_action(&mut self, action: BridgeAction) {
        // Security: never store unvalidated `BridgeAction::OpenFile` paths into `active_file`;
        // `handle_read_workspace_file` updates `active_file` and `open_files` only after canonical
        // workspace-containment verification succeeds.
        self.emit_ui(UiEvent::BridgeActionReceived(action));
    }

    async fn handle_ui_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::CreateSession {
                harness,
                workspace_path,
                title,
                provider,
                model_id,
            } => {
                self.handle_create_session(harness, workspace_path, title, provider, model_id)
                    .await;
            }
            UiCommand::SelectSession { session_id } => {
                self.state_store.select_session(&session_id);
                self.sync_bridge_context();
                self.emit_state_snapshot();
            }
            UiCommand::CloseSession { session_id } => {
                self.handle_close_session(&session_id).await;
            }
            UiCommand::SendPrompt {
                session_id,
                request,
            } => {
                self.handle_send_prompt(session_id, request);
            }
            UiCommand::AbortSession { session_id } => {
                self.handle_abort_session(&session_id).await;
            }
            UiCommand::ResolveApproval {
                session_id,
                decision,
            } => {
                self.handle_resolve_approval(session_id, decision).await;
            }
            UiCommand::SetModel {
                session_id,
                provider,
                model_id,
            } => {
                self.handle_set_model(session_id, provider, model_id).await;
            }
            UiCommand::SetThinkingLevel { session_id, level } => {
                self.handle_set_thinking_level(session_id, level).await;
            }
            UiCommand::CompactSession {
                session_id,
                instructions,
            } => {
                self.handle_compact_session(session_id, instructions);
            }
            UiCommand::ForkSession {
                session_id,
                entry_id,
            } => {
                self.handle_fork_session(session_id, entry_id).await;
            }
            UiCommand::LoadSessionTree { session_id } => {
                self.handle_load_session_tree(session_id).await;
            }
            UiCommand::AddWorkspace { path } => {
                self.handle_add_workspace(path);
            }
            UiCommand::SelectWorkspace { path } => {
                self.handle_select_workspace(path);
            }
            UiCommand::RefreshGitDiff { workspace_path } => {
                let target = workspace_path.or_else(|| {
                    self.state_store
                        .read(|s| s.active_workspace().map(|w| w.path.clone()))
                });
                if let Some(dir) = target
                    && dir.is_dir()
                {
                    self.spawn_git_diff_refresh(dir);
                } else {
                    self.emit_toast(
                        ToastLevel::Warning,
                        "No active workspace to inspect Git diff",
                        None,
                    );
                }
            }
            UiCommand::ReadWorkspaceFile { path, line } => {
                self.handle_read_workspace_file(path, line).await;
            }
            UiCommand::ToggleTheme { mode } => {
                self.prefs.theme_mode = theme_mode_to_preference(mode);
                self.save_preferences();
                self.emit_ui(UiEvent::ThemeChanged(mode));
            }
            UiCommand::UpdateLayout {
                sidebar_width,
                inspector_width,
                inspector_visible,
            } => {
                self.prefs.sidebar_width = sidebar_width;
                self.prefs.inspector_width = inspector_width;
                self.prefs.inspector_visible = inspector_visible;
                self.prefs = self.prefs.clone().sanitized();
                self.save_preferences();
            }
            UiCommand::UpdateDesktopContext(mut ctx) => {
                // H4: Preserve/merge tracked `open_files` so incremental UI updates never clobber it.
                self.state_store.write(|state| {
                    let mut merged = state.desktop_context.open_files.clone();
                    for path in ctx.open_files {
                        if !merged.contains(&path) {
                            merged.push(path);
                        }
                    }
                    ctx.open_files = merged;
                    state.set_desktop_context(ctx);
                });
                self.sync_bridge_context();
            }
            UiCommand::OpenExternal { target } => {
                self.handle_open_external(&target);
            }
            UiCommand::RefreshHarnesses => {
                self.spawn_harness_discovery(true);
            }
        }
    }

    fn resolve_driver_for_kind(
        &self,
        requested: &HarnessKind,
    ) -> Option<(HarnessKind, Arc<dyn HarnessDriver>)> {
        if let Some(driver) = self.registry.get(requested) {
            return Some((requested.clone(), driver));
        }
        // H11: If generic `HarnessKind::Acp` is requested, resolve to the first available ACP-protocol harness.
        if *requested == HarnessKind::Acp {
            let discovered = self.state_store.read(|s| s.discovered_harnesses.clone());
            for item in discovered {
                if item.available
                    && item.protocol == HarnessProtocol::Acp
                    && let Some(driver) = self.registry.get(&item.kind)
                {
                    return Some((item.kind, driver));
                }
            }
        }
        None
    }

    async fn handle_create_session(
        &mut self,
        harness: HarnessKind,
        workspace_path: Option<PathBuf>,
        title: Option<String>,
        provider: Option<String>,
        model_id: Option<String>,
    ) {
        let Some((resolved_kind, driver)) = self.resolve_driver_for_kind(&harness) else {
            let hint = if harness == HarnessKind::Acp {
                "Install an ACP agent (e.g., gemini, opencode, claude-agent-acp, codex-acp) or set `custom_harness_paths.acp` in preferences.json."
            } else {
                "Install the CLI binary and click Refresh in the sidebar."
            };
            self.emit_ui(UiEvent::SessionCreationFailed {
                harness: harness.clone(),
                message: hint.to_owned(),
            });
            self.emit_toast(
                ToastLevel::Warning,
                format!("{} is not installed or unavailable", harness.display_name()),
                Some(hint.to_owned()),
            );
            return;
        };

        if let Some(reg) = self.typed_drivers.get(&resolved_kind) {
            let id = reg.id;
            self.ensure_driver_subscribed(id, &driver);
        }

        let resolved_workspace = workspace_path.or_else(|| {
            self.state_store
                .read(|s| s.active_workspace().map(|w| w.path.clone()))
        });

        let request = CreateSessionRequest {
            workspace_path: resolved_workspace.clone(),
            parent_session_id: None,
            provider,
            model_id,
            title,
        };

        match driver.create_session(request).await {
            Ok(mut summary) => {
                if summary.workspace_path.is_none() {
                    summary.workspace_path = resolved_workspace;
                }
                if summary.git_branch.is_none() {
                    summary.git_branch = self
                        .state_store
                        .read(|s| s.desktop_context.git_branch.clone());
                }
                let session_id = summary.id.clone();
                let caps = driver.capabilities();
                self.session_drivers.insert(
                    session_id.clone(),
                    (resolved_kind.clone(), Arc::clone(&driver)),
                );
                self.state_store.upsert_session(summary);
                self.state_store.select_session(&session_id);
                self.sync_bridge_context();

                let mut prefs_dirty = false;
                if self.prefs.default_harness.as_ref() != Some(&resolved_kind) {
                    self.prefs.default_harness = Some(resolved_kind.clone());
                    prefs_dirty = true;
                }
                let mut ws_updated = false;
                self.state_store.write(|state| {
                    if let Some(active_id) = state.active_workspace_id.clone()
                        && let Some(ws) = state.workspaces.iter_mut().find(|w| w.id == active_id)
                        && ws.default_harness.as_ref() != Some(&resolved_kind)
                    {
                        ws.default_harness = Some(resolved_kind.clone());
                        ws_updated = true;
                    }
                });
                if ws_updated {
                    self.prefs.workspaces = self.state_store.read(|s| s.workspaces.clone());
                    prefs_dirty = true;
                }
                if prefs_dirty {
                    self.save_preferences();
                }

                self.emit_state_snapshot();

                // H8 & M10 & L2: Hydrate available models, session tree, and initial Pi stats.
                if let Some(reg) = self.typed_drivers.get(&resolved_kind) {
                    let models = reg.closer.fetch_available_models(&session_id).await;
                    if !models.is_empty() {
                        self.emit_ui(UiEvent::AvailableModelsLoaded {
                            session_id: Some(session_id.clone()),
                            models,
                        });
                    }
                    reg.closer.refresh_initial_stats(&session_id).await;
                }
                if caps.supports_tree
                    && let Ok(tree) = driver.get_session_tree(&session_id).await
                {
                    self.state_store.set_session_tree(&session_id, tree.clone());
                    self.emit_ui(UiEvent::SessionTreeLoaded { session_id, tree });
                }
            }
            Err(err) => {
                tracing::warn!(?err, %resolved_kind, "failed to create harness session");
                let err_msg = err.to_string();
                self.emit_ui(UiEvent::SessionCreationFailed {
                    harness: resolved_kind.clone(),
                    message: err_msg.clone(),
                });
                self.emit_toast(
                    ToastLevel::Error,
                    format!("Failed to start {} session", resolved_kind.display_name()),
                    Some(err_msg),
                );
            }
        }
    }

    async fn handle_close_session(&mut self, session_id: &SessionId) {
        if let Some((kind, driver)) = self.session_drivers.remove(session_id) {
            if let Some(reg) = self.typed_drivers.get(&kind) {
                reg.closer.close_session(session_id).await;
            } else {
                let _ = driver.abort(session_id).await;
            }
        }
        self.state_store.remove_session(session_id);
        self.sync_bridge_context();
        self.emit_state_snapshot();
    }

    fn handle_send_prompt(&mut self, session_id: SessionId, request: PromptRequest) {
        let Some((_, driver)) = self.session_drivers.get(&session_id).cloned() else {
            self.emit_toast(
                ToastLevel::Error,
                "Session is not connected to an active harness",
                Some(session_id.to_string()),
            );
            return;
        };

        let prepared = prepare_prompt_request(request);
        let ui_tx = self.ui_event_tx.clone();
        let task = tokio::spawn(async move {
            if let Err(err) = driver.send_prompt(&session_id, prepared).await {
                tracing::warn!(?err, %session_id, "send_prompt failed");
                let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                    id: Uuid::new_v4().to_string(),
                    level: ToastLevel::Error,
                    title: "Prompt dispatch failed".to_owned(),
                    body: Some(err.to_string()),
                }));
            }
        });
        self.push_background_task(task);
    }

    async fn handle_abort_session(&mut self, session_id: &SessionId) {
        let Some((_, driver)) = self.session_drivers.get(session_id).cloned() else {
            return;
        };
        if let Err(err) = driver.abort(session_id).await {
            tracing::warn!(?err, %session_id, "abort_session failed");
            self.emit_toast(
                ToastLevel::Warning,
                "Failed to abort active turn",
                Some(err.to_string()),
            );
        }
    }

    async fn handle_resolve_approval(
        &mut self,
        fallback_session_id: SessionId,
        decision: ApprovalDecision,
    ) {
        // Resolve by `approval_id` in the authoritative `ApprovalInbox` so cross-session
        // approvals always route back to their true source session driver.
        let (target_session_id, resolved_decision) = self
            .state_store
            .resolve_approval(&decision.request_id, decision.outcome.clone())
            .unwrap_or((fallback_session_id, decision));

        let Some((_, driver)) = self.session_drivers.get(&target_session_id).cloned() else {
            self.emit_state_snapshot();
            self.emit_toast(
                ToastLevel::Warning,
                "Source session for approval is no longer active",
                Some(target_session_id.to_string()),
            );
            return;
        };

        if let Err(err) = driver
            .respond_approval(&target_session_id, resolved_decision)
            .await
        {
            tracing::warn!(?err, %target_session_id, "respond_approval failed");
            self.emit_toast(
                ToastLevel::Error,
                "Failed to deliver approval decision",
                Some(err.to_string()),
            );
        }
        self.emit_state_snapshot();
    }

    async fn handle_set_model(
        &mut self,
        session_id: SessionId,
        provider: String,
        model_id: String,
    ) {
        let Some((_, driver)) = self.session_drivers.get(&session_id).cloned() else {
            return;
        };
        match driver.set_model(&session_id, &provider, &model_id).await {
            Ok(()) => {
                self.state_store.write(|state| {
                    if let Some(session) = state.session_mut(&session_id) {
                        session.summary.provider = Some(provider.clone());
                        session.summary.model_id = Some(model_id.clone());
                    }
                });
                self.emit_state_snapshot();
            }
            Err(err) => {
                tracing::debug!(?err, %session_id, "set_model unsupported or failed");
                self.emit_toast(
                    ToastLevel::Warning,
                    "Model switch rejected by harness",
                    Some(err.to_string()),
                );
                self.emit_state_snapshot();
            }
        }
    }

    async fn handle_set_thinking_level(&mut self, session_id: SessionId, level: ThinkingLevel) {
        let Some((_, driver)) = self.session_drivers.get(&session_id).cloned() else {
            return;
        };
        match driver.set_thinking_level(&session_id, level).await {
            Ok(()) => {
                self.state_store.write(|state| {
                    if let Some(session) = state.session_mut(&session_id) {
                        session.summary.thinking_level = level;
                    }
                });
                self.emit_state_snapshot();
            }
            Err(err) => {
                tracing::debug!(?err, %session_id, "set_thinking_level unsupported or failed");
                self.emit_toast(
                    ToastLevel::Warning,
                    "Thinking level change unsupported by harness",
                    Some(err.to_string()),
                );
                self.emit_state_snapshot();
            }
        }
    }

    fn handle_compact_session(&mut self, session_id: SessionId, instructions: Option<String>) {
        let Some((_, driver)) = self.session_drivers.get(&session_id).cloned() else {
            return;
        };
        let ui_tx = self.ui_event_tx.clone();
        let task = tokio::spawn(async move {
            if let Err(err) = driver
                .compact_session(&session_id, instructions.as_deref())
                .await
            {
                let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                    id: Uuid::new_v4().to_string(),
                    level: ToastLevel::Warning,
                    title: "Context compaction failed".to_owned(),
                    body: Some(err.to_string()),
                }));
            }
        });
        self.push_background_task(task);
    }

    async fn handle_fork_session(&mut self, session_id: SessionId, entry_id: String) {
        let Some((kind, driver)) = self.session_drivers.get(&session_id).cloned() else {
            return;
        };
        match driver.fork_session(&session_id, &entry_id).await {
            Ok(forked_summary) => {
                let forked_id = forked_summary.id.clone();
                self.session_drivers
                    .insert(forked_id.clone(), (kind, Arc::clone(&driver)));
                self.state_store.upsert_session(forked_summary);
                self.state_store.select_session(&forked_id);

                // H7: Reload messages & session tree after fork so UI hydrates the forked branch cleanly.
                if let Ok(snapshot) = driver.load_session(&forked_id).await {
                    self.state_store.hydrate_session(snapshot);
                }
                if driver.capabilities().supports_tree
                    && let Ok(tree) = driver.get_session_tree(&forked_id).await
                {
                    self.state_store.set_session_tree(&forked_id, tree.clone());
                    self.emit_ui(UiEvent::SessionTreeLoaded {
                        session_id: forked_id,
                        tree,
                    });
                }

                self.sync_bridge_context();
                self.emit_state_snapshot();
                self.emit_toast(ToastLevel::Success, "Forked session branch", None);
            }
            Err(err) => {
                self.emit_toast(
                    ToastLevel::Warning,
                    "Session fork unavailable",
                    Some(err.to_string()),
                );
            }
        }
    }

    async fn handle_load_session_tree(&mut self, session_id: SessionId) {
        let Some((_, driver)) = self.session_drivers.get(&session_id).cloned() else {
            return;
        };
        match driver.get_session_tree(&session_id).await {
            Ok(tree) => {
                self.state_store.set_session_tree(&session_id, tree.clone());
                self.emit_ui(UiEvent::SessionTreeLoaded { session_id, tree });
            }
            Err(CoreError::Unsupported { .. }) => {
                tracing::debug!(%session_id, "session tree unsupported by driver");
            }
            Err(err) => {
                tracing::debug!(?err, %session_id, "failed to load session tree");
                self.emit_toast(
                    ToastLevel::Warning,
                    "Failed to load session tree",
                    Some(err.to_string()),
                );
            }
        }
    }

    fn handle_add_workspace(&mut self, raw_path: PathBuf) {
        let expanded = expand_tilde(&raw_path);
        if !expanded.is_dir() {
            self.emit_toast(
                ToastLevel::Warning,
                "Workspace directory does not exist",
                Some(expanded.display().to_string()),
            );
            // Push authoritative state to revert any optimistic UI insertion.
            self.emit_state_snapshot();
            return;
        }
        let canonical = std::fs::canonicalize(&expanded).unwrap_or(expanded);
        let entry = WorkspaceEntry::from_path(&canonical);
        let entry_id = entry.id.clone();
        self.state_store.write(|state| {
            state.add_workspace(entry);
            let target_id = state
                .workspaces
                .iter()
                .find(|w| w.path == canonical)
                .map(|w| w.id.clone())
                .unwrap_or(entry_id);
            state.select_workspace(&target_id);
            state.desktop_context.terminal_cwd = Some(canonical.clone());
        });

        self.prefs.workspaces = self.state_store.read(|s| s.workspaces.clone());
        self.save_preferences();
        self.sync_bridge_context();
        self.emit_state_snapshot();
        self.spawn_git_diff_refresh(canonical);
    }

    fn handle_select_workspace(&mut self, path: PathBuf) {
        let expanded = expand_tilde(&path);
        let canonical = std::fs::canonicalize(&expanded).unwrap_or(expanded);
        let mut selected_path = None;
        self.state_store.write(|state| {
            if let Some(ws) = state
                .workspaces
                .iter_mut()
                .find(|w| w.path == path || w.path == canonical)
            {
                ws.last_opened_at = Some(Utc::now());
                let id = ws.id.clone();
                let ws_path = ws.path.clone();
                state.select_workspace(&id);
                state.desktop_context.terminal_cwd = Some(ws_path.clone());
                selected_path = Some(ws_path);
            } else if canonical.is_dir() {
                let entry = WorkspaceEntry::from_path(&canonical);
                let id = entry.id.clone();
                state.add_workspace(entry);
                state.select_workspace(&id);
                state.desktop_context.terminal_cwd = Some(canonical.clone());
                selected_path = Some(canonical.clone());
            }
        });

        if let Some(ws_path) = selected_path {
            self.prefs.workspaces = self.state_store.read(|s| s.workspaces.clone());
            self.save_preferences();
            self.sync_bridge_context();
            self.emit_state_snapshot();
            self.spawn_git_diff_refresh(ws_path);
        }
    }

    async fn handle_read_workspace_file(&mut self, path: PathBuf, line: Option<u32>) {
        let workspace_root = self.resolve_workspace_root_for_path(&path);
        let Some(root) = workspace_root else {
            self.emit_toast(
                ToastLevel::Warning,
                "Cannot open file without an active workspace",
                Some(path.display().to_string()),
            );
            return;
        };

        match read_workspace_file(&root, &path, DEFAULT_MAX_FILE_BYTES).await {
            Ok(file) => {
                let language = infer_language(&file.path);
                let preview = FilePreview {
                    path: file.path.clone(),
                    content: file.content,
                    line,
                    language,
                    truncated: file.truncated,
                };
                self.state_store.write(|state| {
                    state.desktop_context.active_file = Some(file.path.clone());
                    if !state.desktop_context.open_files.contains(&file.path) {
                        state.desktop_context.open_files.push(file.path);
                    }
                });
                self.sync_bridge_context();
                self.emit_ui(UiEvent::FilePreviewLoaded(preview));
            }
            Err(err) => {
                self.emit_toast(
                    ToastLevel::Warning,
                    "Unable to preview file",
                    Some(err.to_string()),
                );
            }
        }
    }

    fn resolve_workspace_root_for_path(&self, path: &Path) -> Option<PathBuf> {
        self.state_store.read(|state| {
            if path.is_absolute() {
                let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                for ws in &state.workspaces {
                    let ws_canonical =
                        std::fs::canonicalize(&ws.path).unwrap_or_else(|_| ws.path.clone());
                    if canonical.starts_with(&ws_canonical) {
                        return Some(ws.path.clone());
                    }
                }
            }
            state
                .active_workspace()
                .map(|w| w.path.clone())
                .or_else(|| state.desktop_context.active_workspace.clone())
        })
    }

    fn handle_open_external(&self, target: &str) {
        let (active_ws, workspaces) = self.state_store.read(|s| {
            (
                s.active_workspace().map(|w| w.path.clone()),
                s.workspaces.clone(),
            )
        });
        match validate_external_target_in_workspace(target, active_ws.as_deref(), &workspaces) {
            Ok(validated) => {
                if let Err(err) = spawn_os_open(&validated) {
                    self.emit_toast(
                        ToastLevel::Error,
                        "Failed to open external target",
                        Some(err.to_string()),
                    );
                }
            }
            Err(reason) => {
                self.emit_toast(
                    ToastLevel::Warning,
                    "Blocked unsafe external target",
                    Some(reason),
                );
            }
        }
    }

    async fn shutdown_all(&mut self) {
        for task in self.background_tasks.drain(..) {
            task.abort();
        }
        for task in self.forwarder_tasks.drain(..) {
            task.abort();
        }
        if let Some(mut bridge) = self.bridge_server.take() {
            bridge.shutdown();
        }

        // Group active sessions by harness kind and shut down all drivers CONCURRENTLY
        // within SHUTDOWN_TIMEOUT (M1).
        let mut sessions_by_kind: HashMap<HarnessKind, Vec<SessionId>> = HashMap::new();
        for (sid, (kind, _)) in self.session_drivers.drain() {
            sessions_by_kind.entry(kind).or_default().push(sid);
        }

        let shutdown_futs: Vec<_> = self
            .typed_drivers
            .drain()
            .map(|(kind, reg)| {
                let sids = sessions_by_kind.remove(&kind).unwrap_or_default();
                async move {
                    reg.closer.shutdown(&sids).await;
                }
            })
            .collect();
        let _ =
            tokio::time::timeout(SHUTDOWN_TIMEOUT, futures::future::join_all(shutdown_futs)).await;
        self.registry = HarnessRegistry::new();
    }
}

/// Transparently prepend explicit user-attached desktop context onto [`PromptRequest::message`]
/// and clear `desktop_context` so downstream drivers never double-format it.
///
/// Enforces the "Zero Hidden Context" invariant: when `request.desktop_context` is `None`,
/// `request.message` is returned verbatim.
pub fn prepare_prompt_request(mut request: PromptRequest) -> PromptRequest {
    if let Some(ctx) = request.desktop_context.take() {
        let formatted = format_explicit_desktop_context(&ctx);
        if !formatted.is_empty() {
            if request.message.is_empty() {
                request.message = formatted;
            } else {
                request.message = format!("{formatted}\n\n{}", request.message);
            }
        }
    }
    request
}

/// Convert [`ThemeMode`] (GPUI Kit) to persisted [`ThemePreference`].
pub fn theme_mode_to_preference(mode: ThemeMode) -> ThemePreference {
    match mode {
        ThemeMode::Light => ThemePreference::Light,
        ThemeMode::Dark => ThemePreference::Dark,
    }
}

/// Convert persisted [`ThemePreference`] to an explicit GPUI [`ThemeMode`] when pinned.
pub fn preference_to_theme_mode(pref: ThemePreference) -> Option<ThemeMode> {
    match pref {
        ThemePreference::System => None,
        ThemePreference::Light => Some(ThemeMode::Light),
        ThemePreference::Dark => Some(ThemeMode::Dark),
    }
}

/// Validate an external open target (`http://`, `https://`, or an existing path inside a registered workspace).
pub fn validate_external_target(
    raw: &str,
    workspaces: &[WorkspaceEntry],
) -> std::result::Result<ExternalTarget, String> {
    validate_external_target_in_workspace(
        raw,
        workspaces.first().map(|w| w.path.as_path()),
        workspaces,
    )
}

/// Validate an external open target resolving relative paths against `active_workspace` first.
pub fn validate_external_target_in_workspace(
    raw: &str,
    active_workspace: Option<&Path>,
    workspaces: &[WorkspaceEntry],
) -> std::result::Result<ExternalTarget, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("target is empty".to_owned());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("target contains control characters".to_owned());
    }

    if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        if rest.is_empty()
            || rest
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '"' | '<' | '>' | '\\' | '`'))
        {
            return Err("invalid HTTP(S) URL".to_owned());
        }
        return Ok(ExternalTarget::Url(trimmed.to_owned()));
    }

    // Reject arbitrary non-http(s) URI schemes (javascript:, file:, ssh:, data:, etc.).
    if let Some((scheme, _)) = trimmed.split_once("://")
        && !scheme.is_empty()
    {
        return Err(format!("unsupported URI scheme `{scheme}`"));
    }
    if let Some((prefix, _)) = trimmed.split_once(':')
        && prefix.len() > 1
        && prefix
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '+' || c == '-' || c == '.')
    {
        return Err(format!("unsupported URI scheme `{prefix}`"));
    }

    let expanded = expand_tilde(Path::new(trimmed));
    let candidate = if expanded.is_absolute() {
        expanded
    } else if let Some(active_ws) = active_workspace {
        active_ws.join(expanded)
    } else if let Some(first_ws) = workspaces.first() {
        first_ws.path.join(expanded)
    } else {
        return Err("relative paths require a registered workspace".to_owned());
    };

    let canonical = std::fs::canonicalize(&candidate)
        .map_err(|_| format!("path does not exist: {}", candidate.display()))?;

    let inside_workspace = workspaces.iter().any(|ws| {
        let ws_root = std::fs::canonicalize(&ws.path).unwrap_or_else(|_| ws.path.clone());
        canonical.starts_with(&ws_root)
    });

    if !inside_workspace {
        return Err("local path must reside inside a registered workspace".to_owned());
    }

    Ok(ExternalTarget::LocalPath(canonical))
}

fn spawn_os_open(target: &ExternalTarget) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let arg = match target {
            ExternalTarget::Url(url) => url.clone(),
            ExternalTarget::LocalPath(path) => path.display().to_string(),
        };
        let mut c = std::process::Command::new("open");
        c.arg(&arg);
        c
    };

    #[cfg(target_os = "linux")]
    let mut cmd = {
        let arg = match target {
            ExternalTarget::Url(url) => url.clone(),
            ExternalTarget::LocalPath(path) => path.display().to_string(),
        };
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&arg);
        c
    };

    #[cfg(target_os = "windows")]
    let mut cmd = {
        // M8: Never invoke `cmd /C start` (shell metacharacter injection risk).
        match target {
            ExternalTarget::Url(url) => {
                let mut c = std::process::Command::new("rundll32.exe");
                c.args(["url.dll,FileProtocolHandler", url]);
                c
            }
            ExternalTarget::LocalPath(path) => {
                let mut c = std::process::Command::new("explorer.exe");
                c.arg(path);
                c
            }
        }
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

fn expand_tilde(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_path_buf();
    };
    if s == "~" {
        return dirs::home_dir().unwrap_or_else(|| path.to_path_buf());
    }
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    path.to_path_buf()
}

fn infer_language(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let lang = match ext.as_str() {
        "rs" => "rust",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" => "python",
        "go" => "go",
        "md" | "markdown" => "markdown",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "html" | "htm" => "html",
        "css" => "css",
        "sql" => "sql",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" => "cpp",
        "swift" => "swift",
        _ => return None,
    };
    Some(lang.to_owned())
}
