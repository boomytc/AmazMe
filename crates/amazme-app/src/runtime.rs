//! Asynchronous desktop runtime (`AppRuntime`) bridging `CockpitView`, `AppStateStore`,
//! `PreferencesStore`, `DesktopBridgeServer`, Git/workspace helpers, provider catalog, and
//! multi-harness drivers.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use amazme_core::{
    AppState, AppStateStore, ApprovalDecision, ApprovalModePreset, BridgeAction, CoreError,
    CreateSessionRequest, DesktopContext, DiffFile, DiscoveredHarness, HarnessDriver, HarnessEvent,
    HarnessEventKind, HarnessKind, HarnessProtocol, HistoricalSessionEntry, ModelCatalogEntry,
    ModelSelection, Preferences, PreferencesStore, PromptRequest, ProviderSummary,
    ProviderUpdateRequest, ResolvedLocale, SessionId, SessionSnapshot, SessionStatus,
    SessionSummary, SessionTree, ThemePreference, ThinkingLevel, ToolKind, WorkspaceEntry,
    WorkspaceFileItem,
};
use amazme_harness::{
    AcpConfig, AcpDriver, BridgeEnv, DEFAULT_MAX_FILE_BYTES, DesktopBridgeServer, DshConfig,
    DshDriver, HarnessRegistry, PiRpcConfig, PiRpcDriver, current_branch,
    discover_harnesses_async_with_configs, format_explicit_desktop_context, list_workspace_files,
    load_provider_summaries, load_stateless_model_catalog, read_workspace_file,
    test_harness_command, update_provider_config, workspace_git_diff,
};
use amazme_ui::{
    FilePreview, ModelOption, ToastLevel, ToastNotification, UiCommand, UiCommandSender, UiEvent,
    format_discovered_harnesses, format_harness_resume_unavailable, format_harness_unavailable,
    format_provider_saved, format_session_start_failed, resolve_locale, strings,
};
use anyhow::{Context as _, Result};
use chrono::Utc;
use gpui_kit::component::ThemeMode;
use parking_lot::RwLock;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use uuid::Uuid;

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_WORKSPACE_FILES: usize = 4_000;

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
    /// Optional override for Pi's agent configuration directory (defaults to `~/.pi/agent`).
    pub pi_agent_dir: Option<PathBuf>,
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
            pi_agent_dir: None,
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

/// Cloneable control handle for registering custom drivers, persisting window size, and shutdown.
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

    /// Record the latest desktop window size in memory without blocking the UI thread.
    pub fn update_window_size(&self, width: f32, height: f32) {
        let _ = self.internal_tx.send(InternalMessage::UpdateWindowSize {
            width,
            height,
            persist_ack: None,
        });
    }

    /// Atomically persist the desktop window size into `PreferencesStore` and wait for completion.
    pub async fn persist_window_size(&self, width: f32, height: f32) {
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .internal_tx
            .send(InternalMessage::UpdateWindowSize {
                width,
                height,
                persist_ack: Some(ack_tx),
            })
            .is_ok()
        {
            let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, ack_rx).await;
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

#[derive(Clone)]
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
        let rich = self.as_trait().list_models().await.unwrap_or_default();
        if !rich.is_empty() {
            return rich.iter().map(ModelOption::from).collect();
        }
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

    fn ptr_id(&self) -> usize {
        match self {
            Self::Pi(d) => Arc::as_ptr(d) as usize,
            Self::Dsh(d) => Arc::as_ptr(d) as usize,
            Self::Acp(d) => Arc::as_ptr(d) as usize,
            Self::Custom(d) => Arc::as_ptr(d) as *const () as usize,
        }
    }

    async fn shutdown(&self, active_sessions: &[SessionId]) {
        match self {
            Self::Pi(d) => {
                d.shutdown().await;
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
    WorkspaceFilesReady {
        workspace_path: PathBuf,
        files: Vec<WorkspaceFileItem>,
    },
    HistoricalSessionsReady {
        workspace_path: Option<PathBuf>,
        entries: Vec<HistoricalSessionEntry>,
    },
    ProvidersAndCatalogReady {
        providers: Vec<ProviderSummary>,
        catalog: Vec<ModelCatalogEntry>,
        toast: Option<(ToastLevel, String, Option<String>)>,
    },
    ModelsReady {
        harness_slug: String,
        session_id: Option<SessionId>,
        catalog: Vec<ModelCatalogEntry>,
    },
    SessionCreated {
        resolved_kind: HarnessKind,
        driver: Arc<dyn HarnessDriver>,
        closer: Option<DriverCloser>,
        summary: Box<SessionSummary>,
    },
    SessionCreateFailed {
        resolved_kind: HarnessKind,
        message: String,
    },
    SessionResumed {
        requested_id: SessionId,
        resolved_kind: HarnessKind,
        driver: Arc<dyn HarnessDriver>,
        closer: Option<DriverCloser>,
        snapshot: Box<SessionSnapshot>,
    },
    SessionResumeFailed {
        resolved_kind: HarnessKind,
        entry_id: SessionId,
        title: String,
        message: String,
    },
    SessionForked {
        kind: HarnessKind,
        driver: Arc<dyn HarnessDriver>,
        closer: Option<DriverCloser>,
        forked_summary: Box<SessionSummary>,
        snapshot: Option<Box<SessionSnapshot>>,
    },
    SessionForkFailed {
        kind: HarnessKind,
        message: String,
    },
    SessionTreeReady {
        session_id: SessionId,
        tree: SessionTree,
    },
    SessionTreeFailed {
        session_id: SessionId,
        message: String,
    },
    FilePreviewReady {
        generation: u64,
        request_id: u64,
        preview: FilePreview,
    },
    FilePreviewFailed {
        generation: u64,
        request_id: u64,
        path: PathBuf,
        message: String,
    },
    ModelSetResult {
        session_id: SessionId,
        provider: String,
        model_id: String,
        result: std::result::Result<(), String>,
    },
    ThinkingLevelSetResult {
        session_id: SessionId,
        level: ThinkingLevel,
        result: std::result::Result<(), String>,
    },
    ApprovalModeSetResult {
        session_id: SessionId,
        mode: ApprovalModePreset,
        result: std::result::Result<(), CoreError>,
    },
    RegisterDriver {
        driver: Arc<dyn HarnessDriver>,
        ack: oneshot::Sender<()>,
    },
    UpdateWindowSize {
        width: f32,
        height: f32,
        persist_ack: Option<oneshot::Sender<()>>,
    },
    Shutdown(oneshot::Sender<()>),
}

struct RegisteredDriver {
    id: u64,
    closer: DriverCloser,
}

#[derive(Clone)]
struct SessionDriverBinding {
    kind: HarnessKind,
    driver: Arc<dyn HarnessDriver>,
    closer: Option<DriverCloser>,
}

/// Asynchronous application runtime coordinator.
pub struct AppRuntime {
    prefs_store: PreferencesStore,
    prefs: Preferences,
    pi_agent_dir: Option<PathBuf>,
    runtime_window_size: Option<(f32, f32)>,
    state_store: AppStateStore,
    desktop_context: Arc<RwLock<DesktopContext>>,
    bridge_server: Option<DesktopBridgeServer>,
    registry: HarnessRegistry,
    typed_drivers: HashMap<HarnessKind, RegisteredDriver>,
    subscribed_driver_ids: HashSet<u64>,
    next_driver_id: u64,
    session_drivers: HashMap<SessionId, SessionDriverBinding>,
    in_flight_driver_kinds: HashMap<HarnessKind, usize>,
    latest_file_preview_req_id: u64,
    ui_event_tx: mpsc::UnboundedSender<UiEvent>,
    harness_event_tx: mpsc::UnboundedSender<HarnessEvent>,
    internal_tx: mpsc::UnboundedSender<InternalMessage>,
    forwarder_tasks: Vec<JoinHandle<()>>,
    background_tasks: Vec<JoinHandle<()>>,
    closing_tasks: Vec<JoinHandle<()>>,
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

        // Immediately hydrate sanitized provider summaries and stateless model catalog
        // so the composer model selector works even before any session is created.
        let pi_dir_for_boot = config.pi_agent_dir.clone();
        let (providers, catalog) = tokio::task::spawn_blocking(move || {
            let providers = load_provider_summaries(pi_dir_for_boot.as_deref());
            let catalog = load_stateless_model_catalog(pi_dir_for_boot.as_deref());
            (providers, catalog)
        })
        .await
        .unwrap_or_else(|_| (Vec::new(), Vec::new()));

        state_store.set_providers(providers.clone());
        state_store.set_harness_models("default", catalog.clone());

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

        // Emit authoritative boot preferences, sanitized providers, and stateless model catalog.
        let _ = ui_event_tx.send(UiEvent::PreferencesUpdated(Box::new(prefs.clone())));
        let _ = ui_event_tx.send(UiEvent::ProvidersLoaded(providers));
        let _ = ui_event_tx.send(UiEvent::ModelCatalogLoaded(catalog));

        let mut runtime = Self {
            prefs_store: config.preferences_store,
            prefs,
            pi_agent_dir: config.pi_agent_dir,
            runtime_window_size: None,
            state_store: state_store.clone(),
            desktop_context: Arc::clone(&desktop_context),
            bridge_server,
            registry: HarnessRegistry::new(),
            typed_drivers: HashMap::new(),
            subscribed_driver_ids: HashSet::new(),
            next_driver_id: 1,
            session_drivers: HashMap::new(),
            in_flight_driver_kinds: HashMap::new(),
            latest_file_preview_req_id: 0,
            ui_event_tx,
            harness_event_tx,
            internal_tx: internal_tx.clone(),
            forwarder_tasks: Vec::new(),
            background_tasks: Vec::new(),
            closing_tasks: Vec::new(),
        };

        if config.auto_discover {
            runtime.spawn_harness_discovery(false);
        }
        if let Some(ws_path) = active_workspace_on_boot {
            runtime.spawn_git_diff_refresh(ws_path.clone());
            runtime.spawn_workspace_files_refresh(ws_path.clone());
            runtime.spawn_historical_sessions_refresh(Some(ws_path));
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
                        Some(cmd) => self.handle_ui_command(cmd),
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
                        Some(InternalMessage::WorkspaceFilesReady { workspace_path, files }) => {
                            self.apply_workspace_files_result(workspace_path, files);
                        }
                        Some(InternalMessage::HistoricalSessionsReady { workspace_path, entries }) => {
                            if self.workspace_matches_active(workspace_path.as_deref()) {
                                self.state_store.set_historical_sessions(entries.clone());
                            }
                            self.emit_ui(UiEvent::HistoricalSessionsLoaded {
                                workspace_path,
                                entries,
                            });
                        }
                        Some(InternalMessage::ProvidersAndCatalogReady { providers, catalog, toast }) => {
                            self.state_store.set_providers(providers.clone());
                            self.state_store.set_harness_models("default", catalog.clone());
                            self.emit_ui(UiEvent::ProvidersLoaded(providers));
                            self.emit_ui(UiEvent::ModelCatalogLoaded(catalog));
                            if let Some((level, title, body)) = toast {
                                self.emit_toast(level, title, body);
                            }
                        }
                        Some(InternalMessage::ModelsReady { harness_slug, session_id, catalog }) => {
                            self.state_store.set_harness_models(harness_slug, catalog.clone());
                            let options: Vec<ModelOption> = catalog.iter().map(ModelOption::from).collect();
                            self.emit_ui(UiEvent::ModelCatalogLoaded(catalog));
                            self.emit_ui(UiEvent::AvailableModelsLoaded {
                                session_id,
                                models: options,
                            });
                        }
                        Some(InternalMessage::SessionCreated {
                            resolved_kind,
                            driver,
                            closer,
                            summary,
                        }) => {
                            self.end_in_flight_driver(&resolved_kind);
                            self.apply_session_created(resolved_kind, driver, closer, *summary);
                        }
                        Some(InternalMessage::SessionCreateFailed {
                            resolved_kind,
                            message,
                        }) => {
                            self.end_in_flight_driver(&resolved_kind);
                            let locale = self.current_locale();
                            self.emit_ui(UiEvent::SessionCreationFailed {
                                harness: resolved_kind.clone(),
                                message: message.clone(),
                            });
                            self.emit_toast(
                                ToastLevel::Error,
                                format_session_start_failed(resolved_kind.display_name(), locale),
                                Some(message),
                            );
                        }
                        Some(InternalMessage::SessionResumed {
                            requested_id,
                            resolved_kind,
                            driver,
                            closer,
                            snapshot,
                        }) => {
                            self.end_in_flight_driver(&resolved_kind);
                            self.apply_session_resumed(
                                requested_id,
                                resolved_kind,
                                driver,
                                closer,
                                *snapshot,
                            );
                        }
                        Some(InternalMessage::SessionResumeFailed {
                            resolved_kind,
                            entry_id,
                            title,
                            message,
                        }) => {
                            self.end_in_flight_driver(&resolved_kind);
                            let t = strings(self.current_locale());
                            self.emit_ui(UiEvent::SessionResumeFailed {
                                entry_id,
                                title,
                                message: message.clone(),
                            });
                            self.emit_toast(
                                ToastLevel::Warning,
                                t.toast_resume_failed,
                                Some(message),
                            );
                        }
                        Some(InternalMessage::SessionForked {
                            kind,
                            driver,
                            closer,
                            forked_summary,
                            snapshot,
                        }) => {
                            self.end_in_flight_driver(&kind);
                            self.apply_session_forked(
                                kind,
                                driver,
                                closer,
                                *forked_summary,
                                snapshot.map(|s| *s),
                            );
                        }
                        Some(InternalMessage::SessionForkFailed { kind, message }) => {
                            self.end_in_flight_driver(&kind);
                            let t = strings(self.current_locale());
                            self.emit_toast(ToastLevel::Warning, t.toast_fork_failed, Some(message));
                        }
                        Some(InternalMessage::SessionTreeReady { session_id, tree }) => {
                            if self.session_drivers.contains_key(&session_id) {
                                self.state_store.set_session_tree(&session_id, tree.clone());
                                self.emit_ui(UiEvent::SessionTreeLoaded { session_id, tree });
                            }
                        }
                        Some(InternalMessage::SessionTreeFailed { session_id, message }) => {
                            if self.session_drivers.contains_key(&session_id) {
                                self.emit_ui(UiEvent::SessionTreeFailed { session_id, message });
                            }
                        }
                        Some(InternalMessage::FilePreviewReady {
                            generation,
                            request_id,
                            preview,
                        }) => {
                            if generation != self.latest_file_preview_req_id {
                                continue;
                            }
                            self.state_store.write(|state| {
                                state.desktop_context.active_file = Some(preview.path.clone());
                                if !state.desktop_context.open_files.contains(&preview.path) {
                                    state.desktop_context.open_files.push(preview.path.clone());
                                }
                            });
                            self.sync_bridge_context();
                            self.emit_ui(UiEvent::FilePreviewLoaded {
                                request_id,
                                preview,
                            });
                        }
                        Some(InternalMessage::FilePreviewFailed {
                            generation,
                            request_id,
                            path,
                            message,
                        }) => {
                            if generation != self.latest_file_preview_req_id {
                                continue;
                            }
                            self.emit_ui(UiEvent::FilePreviewFailed {
                                request_id,
                                path,
                                message,
                            });
                        }
                        Some(InternalMessage::ModelSetResult {
                            session_id,
                            provider,
                            model_id,
                            result,
                        }) => {
                            self.apply_model_set_result(session_id, provider, model_id, result);
                        }
                        Some(InternalMessage::ThinkingLevelSetResult {
                            session_id,
                            level,
                            result,
                        }) => {
                            self.apply_thinking_level_set_result(session_id, level, result);
                        }
                        Some(InternalMessage::ApprovalModeSetResult {
                            session_id,
                            mode,
                            result,
                        }) => {
                            self.apply_approval_mode_set_result(session_id, mode, result);
                        }
                        Some(InternalMessage::RegisterDriver { driver, ack }) => {
                            self.register_custom_driver(driver);
                            let _ = ack.send(());
                        }
                        Some(InternalMessage::UpdateWindowSize { width, height, persist_ack }) => {
                            self.runtime_window_size = Some((width, height));
                            self.prefs.window_size = Some((width, height));
                            self.prefs = self.prefs.clone().sanitized();
                            if let Some(ack) = persist_ack {
                                self.save_preferences();
                                let _ = ack.send(());
                            }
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

    fn current_locale(&self) -> ResolvedLocale {
        resolve_locale(self.prefs.language)
    }

    fn emit_preferences_updated(&self) {
        self.emit_ui(UiEvent::PreferencesUpdated(Box::new(self.prefs.clone())));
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

    fn begin_in_flight_driver(&mut self, kind: &HarnessKind) {
        *self.in_flight_driver_kinds.entry(kind.clone()).or_insert(0) += 1;
    }

    fn end_in_flight_driver(&mut self, kind: &HarnessKind) {
        if let Some(count) = self.in_flight_driver_kinds.get_mut(kind) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.in_flight_driver_kinds.remove(kind);
            }
        }
    }

    fn workspace_matches_active(&self, workspace_path: Option<&Path>) -> bool {
        let active = self
            .state_store
            .read(|s| s.active_workspace().map(|w| w.path.clone()));
        match (
            workspace_path.filter(|p| !p.as_os_str().is_empty()),
            active.as_deref(),
        ) {
            (None, None) => true,
            (Some(incoming), Some(cur)) => {
                if incoming == cur {
                    true
                } else {
                    match (std::fs::canonicalize(incoming), std::fs::canonicalize(cur)) {
                        (Ok(a), Ok(b)) => a == b,
                        _ => false,
                    }
                }
            }
            _ => false,
        }
    }

    fn invalidate_active_file_preview(&mut self) {
        self.latest_file_preview_req_id = self.latest_file_preview_req_id.saturating_add(1);
        self.state_store.write(|state| {
            state.desktop_context.active_file = None;
        });
    }

    fn push_background_task(&mut self, handle: JoinHandle<()>) {
        self.background_tasks.retain(|h| !h.is_finished());
        self.background_tasks.push(handle);
    }

    fn push_closing_task(&mut self, handle: JoinHandle<()>) {
        self.closing_tasks.retain(|h| !h.is_finished());
        self.closing_tasks.push(handle);
    }

    fn alloc_driver_id(&mut self) -> u64 {
        let id = self.next_driver_id;
        self.next_driver_id = self.next_driver_id.saturating_add(1);
        id
    }

    fn rebuild_registry(&mut self) {
        let mut next = HarnessRegistry::new();
        for reg in self.typed_drivers.values() {
            next.register(reg.closer.as_trait());
        }
        self.registry = next;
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
        let custom_configs = self.prefs.effective_custom_harnesses();
        let task = tokio::spawn(async move {
            let discovered = discover_harnesses_async_with_configs(&custom_configs).await;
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
        let mut active_kinds: HashSet<HarnessKind> = self
            .session_drivers
            .values()
            .map(|binding| binding.kind.clone())
            .collect();
        for (kind, count) in &self.in_flight_driver_kinds {
            if *count > 0 {
                active_kinds.insert(kind.clone());
            }
        }

        let available_count = discovered.iter().filter(|h| h.available).count();

        // Remove stale non-active, non-custom drivers so disabled or edited custom harnesses take effect cleanly.
        self.typed_drivers.retain(|kind, reg| {
            active_kinds.contains(kind) || matches!(reg.closer, DriverCloser::Custom(_))
        });

        // Instantiate each discovered driver ONCE, preserving drivers hosting live sessions or custom mocks.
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
                    let extra_args = if item.args == ["--mode", "rpc"] {
                        Vec::new()
                    } else {
                        item.args.clone()
                    };
                    DriverCloser::Pi(Arc::new(PiRpcDriver::new(PiRpcConfig {
                        binary_path: command,
                        extra_args,
                        bridge_env: bridge_env.clone(),
                        pi_agent_dir: self.pi_agent_dir.clone(),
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
            self.typed_drivers.insert(
                item.kind.clone(),
                RegisteredDriver {
                    id: driver_id,
                    closer,
                },
            );
        }

        self.rebuild_registry();
        self.state_store.set_discovered_harnesses(discovered);
        self.emit_state_snapshot();

        // Populate historical sessions once drivers become available.
        let active_ws = self
            .state_store
            .read(|s| s.active_workspace().map(|w| w.path.clone()));
        self.spawn_historical_sessions_refresh(active_ws);

        if notify_toast {
            let locale = self.current_locale();
            self.emit_toast(
                ToastLevel::Info,
                format_discovered_harnesses(available_count, locale),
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
        let is_active = self.workspace_matches_active(Some(workspace_path.as_path()));
        let dirty_count = files.len();
        if is_active {
            self.state_store.write(|state| {
                state.desktop_context.git_branch = branch;
                state.desktop_context.git_dirty_count = dirty_count;
            });
            self.sync_bridge_context();
        }
        self.emit_ui(UiEvent::GitDiffLoaded {
            workspace_path,
            files,
        });
        if is_active {
            self.emit_state_snapshot();
        }
    }

    fn spawn_workspace_files_refresh(&mut self, workspace_path: PathBuf) {
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            let files = list_workspace_files(&workspace_path, MAX_WORKSPACE_FILES)
                .await
                .unwrap_or_default();
            let _ = tx.send(InternalMessage::WorkspaceFilesReady {
                workspace_path,
                files,
            });
        });
        self.push_background_task(task);
    }

    fn apply_workspace_files_result(
        &mut self,
        workspace_path: PathBuf,
        files: Vec<WorkspaceFileItem>,
    ) {
        if self.workspace_matches_active(Some(workspace_path.as_path())) {
            self.state_store.set_workspace_files(files.clone());
        }
        self.emit_ui(UiEvent::WorkspaceFilesLoaded {
            workspace_path,
            files,
        });
    }

    fn spawn_historical_sessions_refresh(&mut self, workspace_path: Option<PathBuf>) {
        let target_workspace = workspace_path.or_else(|| {
            self.state_store
                .read(|s| s.active_workspace().map(|w| w.path.clone()))
        });
        let filter_path = target_workspace.clone().unwrap_or_default();
        let drivers: Vec<Arc<dyn HarnessDriver>> = self
            .typed_drivers
            .values()
            .map(|r| r.closer.as_trait())
            .collect();
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            let futs = drivers.into_iter().map(|driver| {
                let path = filter_path.clone();
                async move {
                    driver
                        .list_historical_sessions(&path)
                        .await
                        .unwrap_or_default()
                }
            });
            let nested = futures::future::join_all(futs).await;
            let mut merged = Vec::new();
            let mut seen: HashSet<(String, String)> = HashSet::new();
            for list in nested {
                for entry in list {
                    let key = (
                        entry.harness.slug().to_owned(),
                        entry.id.as_str().to_owned(),
                    );
                    if seen.insert(key) {
                        merged.push(entry);
                    }
                }
            }
            merged.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
            let _ = tx.send(InternalMessage::HistoricalSessionsReady {
                workspace_path: target_workspace,
                entries: merged,
            });
        });
        self.push_background_task(task);
    }

    fn spawn_providers_refresh(&mut self) {
        let tx = self.internal_tx.clone();
        let pi_dir = self.pi_agent_dir.clone();
        let task = tokio::spawn(async move {
            let (providers, catalog) = tokio::task::spawn_blocking(move || {
                let providers = load_provider_summaries(pi_dir.as_deref());
                let catalog = load_stateless_model_catalog(pi_dir.as_deref());
                (providers, catalog)
            })
            .await
            .unwrap_or_else(|_| (Vec::new(), Vec::new()));
            let _ = tx.send(InternalMessage::ProvidersAndCatalogReady {
                providers,
                catalog,
                toast: None,
            });
        });
        self.push_background_task(task);
    }

    fn spawn_update_provider_config(&mut self, req: ProviderUpdateRequest) {
        let tx = self.internal_tx.clone();
        let ui_tx = self.ui_event_tx.clone();
        let pi_dir = self.pi_agent_dir.clone();
        let locale = self.current_locale();
        let task = tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                let updated = update_provider_config(pi_dir.as_deref(), &req)?;
                let providers = load_provider_summaries(pi_dir.as_deref());
                let catalog = load_stateless_model_catalog(pi_dir.as_deref());
                Ok::<_, CoreError>((updated, providers, catalog))
            })
            .await;

            let t = strings(locale);
            match result {
                Ok(Ok((updated, providers, catalog))) => {
                    let msg =
                        format_provider_saved(&updated.display_name, updated.configured, locale);
                    let _ = tx.send(InternalMessage::ProvidersAndCatalogReady {
                        providers,
                        catalog,
                        toast: Some((ToastLevel::Success, msg, None)),
                    });
                }
                Ok(Err(err)) => {
                    let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                        id: Uuid::new_v4().to_string(),
                        level: ToastLevel::Error,
                        title: t.toast_provider_update_failed.to_owned(),
                        body: Some(err.to_string()),
                    }));
                }
                Err(err) => {
                    let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                        id: Uuid::new_v4().to_string(),
                        level: ToastLevel::Error,
                        title: t.toast_provider_task_failed.to_owned(),
                        body: Some(err.to_string()),
                    }));
                }
            }
        });
        self.push_background_task(task);
    }

    fn spawn_test_harness_command(
        &mut self,
        harness_slug: String,
        command: PathBuf,
        args: Vec<String>,
    ) {
        let ui_tx = self.ui_event_tx.clone();
        let expanded = expand_tilde(&command);
        let task = tokio::spawn(async move {
            match test_harness_command(&expanded, &args).await {
                Ok(message) => {
                    let _ = ui_tx.send(UiEvent::HarnessTestCompleted {
                        harness_slug,
                        ok: true,
                        message,
                    });
                }
                Err(err) => {
                    let _ = ui_tx.send(UiEvent::HarnessTestCompleted {
                        harness_slug,
                        ok: false,
                        message: err.to_string(),
                    });
                }
            }
        });
        self.push_background_task(task);
    }

    fn spawn_list_available_models(&mut self, harness: Option<HarnessKind>) {
        let tx = self.internal_tx.clone();
        let pi_dir = self.pi_agent_dir.clone();
        let active_session_id = self.state_store.read(|s| s.active_session_id.clone());

        let (harness_slug, drivers): (String, Vec<Arc<dyn HarnessDriver>>) = match harness {
            Some(ref kind) => {
                let resolved = self
                    .resolve_driver_for_kind(kind)
                    .map(|(_, d)| vec![d])
                    .unwrap_or_default();
                (kind.slug().to_owned(), resolved)
            }
            None => {
                let all = self
                    .typed_drivers
                    .values()
                    .map(|r| r.closer.as_trait())
                    .collect();
                ("default".to_owned(), all)
            }
        };

        let task = tokio::spawn(async move {
            let mut merged: Vec<ModelCatalogEntry> = Vec::new();
            let mut seen: HashSet<(String, String)> = HashSet::new();

            let futs = drivers
                .into_iter()
                .map(|driver| async move { driver.list_models().await.unwrap_or_default() });
            for list in futures::future::join_all(futs).await {
                for entry in list {
                    if seen.insert((entry.provider.clone(), entry.model_id.clone())) {
                        merged.push(entry);
                    }
                }
            }

            let stateless = tokio::task::spawn_blocking(move || {
                load_stateless_model_catalog(pi_dir.as_deref())
            })
            .await
            .unwrap_or_default();
            for entry in stateless {
                if seen.insert((entry.provider.clone(), entry.model_id.clone())) {
                    merged.push(entry);
                }
            }

            let _ = tx.send(InternalMessage::ModelsReady {
                harness_slug,
                session_id: active_session_id,
                catalog: merged,
            });
        });
        self.push_background_task(task);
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

        // Automatically refresh Git diff after file-mutating tools or turn completion.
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

    fn handle_ui_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::CreateSession {
                harness,
                workspace_path,
                title,
                provider,
                model_id,
                thinking_level,
            } => {
                self.handle_create_session(
                    harness,
                    workspace_path,
                    title,
                    provider,
                    model_id,
                    thinking_level,
                );
            }
            UiCommand::SelectSession { session_id } => {
                self.state_store.select_session(&session_id);
                self.sync_bridge_context();
                self.emit_state_snapshot();
            }
            UiCommand::CloseSession { session_id } => {
                self.handle_close_session(session_id);
            }
            UiCommand::RenameSession { session_id, title } => {
                self.handle_rename_session(session_id, title);
            }
            UiCommand::TogglePinSession { session_id } => {
                self.state_store.toggle_pin_session(&session_id);
                self.emit_state_snapshot();
            }
            UiCommand::ResumeHistoricalSession { entry } => {
                self.handle_resume_historical_session(entry);
            }
            UiCommand::ListHistoricalSessions { workspace_path } => {
                self.spawn_historical_sessions_refresh(workspace_path);
            }
            UiCommand::SendPrompt {
                session_id,
                request,
            } => {
                self.handle_send_prompt(session_id, request);
            }
            UiCommand::AbortSession { session_id } => {
                self.handle_abort_session(session_id);
            }
            UiCommand::DismissSessionError { session_id } => {
                self.state_store.dismiss_error(&session_id);
                self.emit_state_snapshot();
            }
            UiCommand::ResolveApproval {
                session_id,
                decision,
            } => {
                self.handle_resolve_approval(session_id, decision);
            }
            UiCommand::SetModel {
                session_id,
                provider,
                model_id,
            } => {
                self.handle_set_model(session_id, provider, model_id);
            }
            UiCommand::SetThinkingLevel { session_id, level } => {
                self.handle_set_thinking_level(session_id, level);
            }
            UiCommand::SetApprovalMode { session_id, mode } => {
                self.handle_set_approval_mode(session_id, mode);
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
                self.handle_fork_session(session_id, entry_id);
            }
            UiCommand::LoadSessionTree { session_id } => {
                self.handle_load_session_tree(session_id);
            }
            UiCommand::AddWorkspace { path } => {
                self.handle_add_workspace(path);
            }
            UiCommand::RemoveWorkspace { workspace_id } => {
                self.handle_remove_workspace(&workspace_id);
            }
            UiCommand::SelectWorkspace { path } => {
                self.handle_select_workspace(path);
            }
            UiCommand::ListWorkspaceFiles { workspace_path } => {
                let target = workspace_path.or_else(|| {
                    self.state_store
                        .read(|s| s.active_workspace().map(|w| w.path.clone()))
                });
                if let Some(dir) = target
                    && dir.is_dir()
                {
                    self.spawn_workspace_files_refresh(dir);
                } else {
                    self.state_store.set_workspace_files(Vec::new());
                    self.emit_ui(UiEvent::WorkspaceFilesLoaded {
                        workspace_path: PathBuf::new(),
                        files: Vec::new(),
                    });
                }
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
                    let t = strings(self.current_locale());
                    self.emit_toast(ToastLevel::Warning, t.toast_no_workspace_diff, None);
                }
            }
            UiCommand::ReadWorkspaceFile {
                request_id,
                path,
                line,
            } => {
                self.handle_read_workspace_file(request_id, path, line);
            }
            UiCommand::ClearActiveFilePreview => {
                self.invalidate_active_file_preview();
                self.sync_bridge_context();
                self.emit_state_snapshot();
            }
            UiCommand::ToggleTheme { mode } => {
                self.prefs.theme_mode = theme_mode_to_preference(mode);
                self.save_preferences();
                self.emit_preferences_updated();
                self.emit_ui(UiEvent::ThemeChanged(mode));
            }
            UiCommand::UpdateLayout {
                sidebar_width,
                inspector_width,
                sidebar_visible,
                inspector_visible,
            } => {
                self.prefs.sidebar_width = sidebar_width;
                self.prefs.inspector_width = inspector_width;
                self.prefs.sidebar_visible = sidebar_visible;
                self.prefs.inspector_visible = inspector_visible;
                self.prefs = self.prefs.clone().sanitized();
                self.save_preferences();
                self.emit_preferences_updated();
            }
            UiCommand::UpdatePreferences(new_prefs) => {
                self.handle_update_preferences(*new_prefs);
            }
            UiCommand::UpdateDesktopContext(mut ctx) => {
                // Preserve/merge tracked `open_files` so incremental UI updates never clobber it.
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
            UiCommand::RefreshProviders => {
                self.spawn_providers_refresh();
            }
            UiCommand::UpdateProviderConfig(req) => {
                self.spawn_update_provider_config(req);
            }
            UiCommand::TestHarnessCommand {
                harness_slug,
                command,
                args,
            } => {
                self.spawn_test_harness_command(harness_slug, command, args);
            }
            UiCommand::ListAvailableModels { harness } => {
                self.spawn_list_available_models(harness);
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
        // If generic `HarnessKind::Acp` is requested, resolve to the first available ACP-protocol harness.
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

    /// 在会话创建或恢复后分别独立派发模型列表、初始统计与会话树加载，互不阻塞且不阻塞主循环。
    fn spawn_session_post_hydration(
        &mut self,
        session_id: SessionId,
        driver: Arc<dyn HarnessDriver>,
        closer: Option<DriverCloser>,
    ) {
        if let Some(closer_models) = closer.clone() {
            let sid = session_id.clone();
            let ui_tx = self.ui_event_tx.clone();
            let task = tokio::spawn(async move {
                let models = closer_models.fetch_available_models(&sid).await;
                if !models.is_empty() {
                    let _ = ui_tx.send(UiEvent::AvailableModelsLoaded {
                        session_id: Some(sid),
                        models,
                    });
                }
            });
            self.push_background_task(task);
        }

        if let Some(closer_stats) = closer {
            let sid = session_id.clone();
            let task = tokio::spawn(async move {
                closer_stats.refresh_initial_stats(&sid).await;
            });
            self.push_background_task(task);
        }

        if driver.capabilities().supports_tree {
            let tx = self.internal_tx.clone();
            let task = tokio::spawn(async move {
                match driver.get_session_tree(&session_id).await {
                    Ok(tree) => {
                        let _ = tx.send(InternalMessage::SessionTreeReady { session_id, tree });
                    }
                    Err(CoreError::Unsupported { .. }) => {
                        tracing::debug!(%session_id, "驱动不支持会话树查询");
                        let _ = tx.send(InternalMessage::SessionTreeReady {
                            session_id,
                            tree: SessionTree::default(),
                        });
                    }
                    Err(err) => {
                        tracing::debug!(?err, %session_id, "后台预加载会话树失败");
                        let _ = tx.send(InternalMessage::SessionTreeFailed {
                            session_id,
                            message: err.to_string(),
                        });
                    }
                }
            });
            self.push_background_task(task);
        }
    }

    fn handle_create_session(
        &mut self,
        harness: HarnessKind,
        workspace_path: Option<PathBuf>,
        title: Option<String>,
        mut provider: Option<String>,
        mut model_id: Option<String>,
        explicit_thinking: Option<ThinkingLevel>,
    ) {
        let locale = self.current_locale();
        let t = strings(locale);
        let Some((resolved_kind, driver)) = self.resolve_driver_for_kind(&harness) else {
            let hint = if harness == HarnessKind::Acp {
                t.toast_acp_install_hint
            } else {
                t.toast_harness_install_hint
            };
            self.emit_ui(UiEvent::SessionCreationFailed {
                harness: harness.clone(),
                message: hint.to_owned(),
            });
            self.emit_toast(
                ToastLevel::Warning,
                format_harness_unavailable(harness.display_name(), locale),
                Some(hint.to_owned()),
            );
            return;
        };

        let closer = if let Some(reg) = self.typed_drivers.get(&resolved_kind) {
            let id = reg.id;
            let closer = reg.closer.clone();
            self.ensure_driver_subscribed(id, &driver);
            Some(closer)
        } else {
            None
        };

        // Automatically apply configured per-harness default model and thinking level when omitted,
        // while honoring an explicit pre-session thinking level chosen in the composer.
        let configured_default = self
            .prefs
            .default_model_for(&resolved_kind)
            .or_else(|| self.prefs.default_model_for(&harness))
            .cloned();
        let mut target_thinking: Option<ThinkingLevel> = explicit_thinking;
        if provider.is_none() && model_id.is_none() {
            if let Some(def) = &configured_default {
                provider = Some(def.provider.clone());
                model_id = Some(def.model_id.clone());
                if target_thinking.is_none() {
                    target_thinking = def.thinking_level;
                }
            }
        } else if target_thinking.is_none()
            && let Some(def) = &configured_default
            && provider.as_deref() == Some(def.provider.as_str())
            && model_id.as_deref() == Some(def.model_id.as_str())
        {
            target_thinking = def.thinking_level;
        }

        let resolved_workspace = workspace_path.or_else(|| {
            self.state_store
                .read(|s| s.active_workspace().map(|w| w.path.clone()))
        });
        let pref_approval_mode = self.prefs.approval_mode;

        let request = CreateSessionRequest {
            workspace_path: resolved_workspace.clone(),
            parent_session_id: None,
            provider,
            model_id,
            thinking_level: target_thinking,
            title,
        };

        let tx = self.internal_tx.clone();
        self.begin_in_flight_driver(&resolved_kind);
        let task = tokio::spawn(async move {
            match driver.create_session(request).await {
                Ok(mut summary) => {
                    if summary.workspace_path.is_none() {
                        summary.workspace_path = resolved_workspace;
                    }
                    let session_id = summary.id.clone();

                    // Apply default thinking level if configured for this harness's default model.
                    if let Some(level) = target_thinking
                        && summary.thinking_level != level
                        && driver.set_thinking_level(&session_id, level).await.is_ok()
                    {
                        summary.thinking_level = level;
                    }

                    // Best-effort propagate non-default approval policy preset when supported by driver.
                    if pref_approval_mode != ApprovalModePreset::Ask
                        && driver
                            .set_approval_mode(&session_id, pref_approval_mode)
                            .await
                            .is_ok()
                    {
                        summary.approval_mode = pref_approval_mode;
                    }

                    let _ = tx.send(InternalMessage::SessionCreated {
                        resolved_kind,
                        driver,
                        closer,
                        summary: Box::new(summary),
                    });
                }
                Err(err) => {
                    tracing::warn!(?err, %resolved_kind, "创建会话失败");
                    let _ = tx.send(InternalMessage::SessionCreateFailed {
                        resolved_kind,
                        message: err.to_string(),
                    });
                }
            }
        });
        self.push_background_task(task);
    }

    fn apply_session_created(
        &mut self,
        resolved_kind: HarnessKind,
        driver: Arc<dyn HarnessDriver>,
        closer: Option<DriverCloser>,
        mut summary: SessionSummary,
    ) {
        if summary.git_branch.is_none() {
            summary.git_branch = self
                .state_store
                .read(|s| s.desktop_context.git_branch.clone());
        }
        let session_id = summary.id.clone();

        self.session_drivers.insert(
            session_id.clone(),
            SessionDriverBinding {
                kind: resolved_kind.clone(),
                driver: Arc::clone(&driver),
                closer: closer.clone(),
            },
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
            self.emit_preferences_updated();
        }

        self.emit_state_snapshot();
        self.emit_ui(UiEvent::SessionCreated {
            harness: resolved_kind,
            session_id: session_id.clone(),
        });
        self.spawn_session_post_hydration(session_id, driver, closer);
    }

    fn handle_close_session(&mut self, session_id: SessionId) {
        let teardown = self.session_drivers.remove(&session_id).map(|binding| {
            let closer = binding.closer.or_else(|| {
                self.typed_drivers
                    .get(&binding.kind)
                    .map(|reg| reg.closer.clone())
            });
            (binding.driver, closer)
        });
        self.state_store.remove_session(&session_id);
        self.sync_bridge_context();
        self.emit_state_snapshot();

        if let Some((driver, closer)) = teardown {
            let task = tokio::spawn(async move {
                if let Some(closer) = closer {
                    closer.close_session(&session_id).await;
                } else {
                    let _ = driver.abort(&session_id).await;
                }
            });
            self.push_closing_task(task);
        }
    }

    fn handle_rename_session(&mut self, session_id: SessionId, title: String) {
        let trimmed = title.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        self.state_store.rename_session(&session_id, &trimmed);
        self.sync_bridge_context();
        self.emit_state_snapshot();

        if let Some(binding) = self.session_drivers.get(&session_id).cloned() {
            let driver = binding.driver;
            let ui_tx = self.ui_event_tx.clone();
            let locale = self.current_locale();
            let task = tokio::spawn(async move {
                match driver.rename_session(&session_id, &trimmed).await {
                    Ok(()) => {}
                    Err(CoreError::Unsupported { .. }) => {
                        tracing::debug!(%session_id, "驱动不支持远端会话重命名");
                    }
                    Err(err) => {
                        tracing::warn!(?err, %session_id, "远端会话重命名失败");
                        let t = strings(locale);
                        let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                            id: Uuid::new_v4().to_string(),
                            level: ToastLevel::Warning,
                            title: t.toast_rename_sync_failed.to_owned(),
                            body: Some(err.to_string()),
                        }));
                    }
                }
            });
            self.push_background_task(task);
        }
    }

    fn handle_resume_historical_session(&mut self, entry: HistoricalSessionEntry) {
        let locale = self.current_locale();
        let Some((resolved_kind, driver)) = self.resolve_driver_for_kind(&entry.harness) else {
            let message = format_harness_resume_unavailable(entry.harness.display_name(), locale);
            self.emit_ui(UiEvent::SessionResumeFailed {
                entry_id: entry.id,
                title: entry.title,
                message: message.clone(),
            });
            self.emit_toast(ToastLevel::Warning, message, None);
            return;
        };

        let closer = if let Some(reg) = self.typed_drivers.get(&resolved_kind) {
            let id = reg.id;
            let closer = reg.closer.clone();
            self.ensure_driver_subscribed(id, &driver);
            Some(closer)
        } else {
            None
        };

        let requested_id = entry.id.clone();
        let tx = self.internal_tx.clone();
        self.begin_in_flight_driver(&resolved_kind);
        let task = tokio::spawn(async move {
            match driver.resume_session(&entry).await {
                Ok(mut snapshot) => {
                    if snapshot.summary.workspace_path.is_none()
                        && !entry.workspace.as_os_str().is_empty()
                    {
                        snapshot.summary.workspace_path = Some(entry.workspace.clone());
                    }
                    if snapshot.summary.title.trim().is_empty() && !entry.title.trim().is_empty() {
                        snapshot.summary.title = entry.title.clone();
                    }
                    if snapshot.summary.git_branch.is_none() {
                        let target_ws = snapshot
                            .summary
                            .workspace_path
                            .as_deref()
                            .filter(|p| !p.as_os_str().is_empty())
                            .or_else(|| {
                                (!entry.workspace.as_os_str().is_empty())
                                    .then_some(entry.workspace.as_path())
                            });
                        if let Some(ws) = target_ws {
                            snapshot.summary.git_branch = current_branch(ws).await.ok().flatten();
                        }
                    }
                    let _ = tx.send(InternalMessage::SessionResumed {
                        requested_id,
                        resolved_kind,
                        driver,
                        closer,
                        snapshot: Box::new(snapshot),
                    });
                }
                Err(err) => {
                    tracing::warn!(?err, session_id = %entry.id, "恢复历史会话失败");
                    let _ = tx.send(InternalMessage::SessionResumeFailed {
                        resolved_kind,
                        entry_id: entry.id,
                        title: entry.title,
                        message: err.to_string(),
                    });
                }
            }
        });
        self.push_background_task(task);
    }

    fn apply_session_resumed(
        &mut self,
        requested_id: SessionId,
        resolved_kind: HarnessKind,
        driver: Arc<dyn HarnessDriver>,
        closer: Option<DriverCloser>,
        snapshot: SessionSnapshot,
    ) {
        let session_id = snapshot.summary.id.clone();

        self.session_drivers.insert(
            session_id.clone(),
            SessionDriverBinding {
                kind: resolved_kind,
                driver: Arc::clone(&driver),
                closer: closer.clone(),
            },
        );
        self.state_store.hydrate_session(snapshot);
        self.state_store.select_session(&session_id);
        self.sync_bridge_context();
        self.emit_state_snapshot();
        self.emit_ui(UiEvent::SessionResumed {
            requested_id,
            session_id: session_id.clone(),
        });
        self.spawn_session_post_hydration(session_id, driver, closer);
    }

    fn handle_send_prompt(&mut self, session_id: SessionId, request: PromptRequest) {
        let locale = self.current_locale();
        let t = strings(locale);
        let Some(driver) = self
            .session_drivers
            .get(&session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            let msg = t.toast_session_disconnected.to_owned();
            self.emit_ui(UiEvent::PromptSendFailed {
                session_id: session_id.clone(),
                request,
                message: msg.clone(),
            });
            self.emit_toast(ToastLevel::Error, msg, Some(session_id.to_string()));
            return;
        };

        // Automatically replace generic session titles (e.g. "Pi Session") from the first prompt.
        let raw_prompt = request.message.clone();
        if self
            .state_store
            .auto_title_from_prompt(&session_id, &raw_prompt)
        {
            self.sync_bridge_context();
            self.emit_state_snapshot();
        }

        // Record the active model in MRU recent_models preferences.
        if let Some((provider, model_id, thinking)) = self.state_store.read(|s| {
            s.session(&session_id).and_then(|st| {
                let model_id = st.summary.model_id.clone()?;
                let provider = st.summary.provider.clone().unwrap_or_default();
                Some((provider, model_id, st.summary.thinking_level))
            })
        }) {
            let sel = ModelSelection::new(provider, model_id).with_thinking_level(Some(thinking));
            let prev = self.prefs.recent_models.clone();
            self.prefs.record_recent_model(sel);
            if self.prefs.recent_models != prev {
                self.save_preferences();
                self.emit_ui(UiEvent::PreferencesUpdated(Box::new(self.prefs.clone())));
            }
        }

        let original_request = request.clone();
        let prepared = prepare_prompt_request(request);
        let ui_tx = self.ui_event_tx.clone();
        let task = tokio::spawn(async move {
            if let Err(err) = driver.send_prompt(&session_id, prepared).await {
                tracing::warn!(?err, %session_id, "发送消息失败");
                let err_msg = err.to_string();
                let t = strings(locale);
                let _ = ui_tx.send(UiEvent::PromptSendFailed {
                    session_id,
                    request: original_request,
                    message: err_msg.clone(),
                });
                let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                    id: Uuid::new_v4().to_string(),
                    level: ToastLevel::Error,
                    title: t.toast_prompt_failed.to_owned(),
                    body: Some(err_msg),
                }));
            }
        });
        self.push_background_task(task);
    }

    fn handle_abort_session(&mut self, session_id: SessionId) {
        let Some(driver) = self
            .session_drivers
            .get(&session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            return;
        };
        let ui_tx = self.ui_event_tx.clone();
        let locale = self.current_locale();
        let task = tokio::spawn(async move {
            if let Err(err) = driver.abort(&session_id).await {
                tracing::warn!(?err, %session_id, "中断会话失败");
                let t = strings(locale);
                let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                    id: Uuid::new_v4().to_string(),
                    level: ToastLevel::Warning,
                    title: t.toast_abort_failed.to_owned(),
                    body: Some(err.to_string()),
                }));
            }
        });
        self.push_background_task(task);
    }

    fn handle_resolve_approval(
        &mut self,
        fallback_session_id: SessionId,
        decision: ApprovalDecision,
    ) {
        let locale = self.current_locale();
        let t = strings(locale);
        // Resolve by `approval_id` in the authoritative `ApprovalInbox` so cross-session
        // approvals always route back to their true source session driver.
        let (target_session_id, resolved_decision) = self
            .state_store
            .resolve_approval(&decision.request_id, decision.outcome.clone())
            .unwrap_or((fallback_session_id, decision));

        self.emit_state_snapshot();

        let Some(driver) = self
            .session_drivers
            .get(&target_session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            self.emit_toast(
                ToastLevel::Warning,
                t.toast_approval_session_inactive,
                Some(target_session_id.to_string()),
            );
            return;
        };

        let ui_tx = self.ui_event_tx.clone();
        let task = tokio::spawn(async move {
            if let Err(err) = driver
                .respond_approval(&target_session_id, resolved_decision)
                .await
            {
                tracing::warn!(?err, %target_session_id, "投递审批结果失败");
                let t = strings(locale);
                let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                    id: Uuid::new_v4().to_string(),
                    level: ToastLevel::Error,
                    title: t.toast_approval_deliver_failed.to_owned(),
                    body: Some(err.to_string()),
                }));
            }
        });
        self.push_background_task(task);
    }

    fn handle_set_model(&mut self, session_id: SessionId, provider: String, model_id: String) {
        let Some(driver) = self
            .session_drivers
            .get(&session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            return;
        };
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            let result = driver
                .set_model(&session_id, &provider, &model_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(InternalMessage::ModelSetResult {
                session_id,
                provider,
                model_id,
                result,
            });
        });
        self.push_background_task(task);
    }

    fn apply_model_set_result(
        &mut self,
        session_id: SessionId,
        provider: String,
        model_id: String,
        result: std::result::Result<(), String>,
    ) {
        match result {
            Ok(()) => {
                let mut thinking = None;
                self.state_store.write(|state| {
                    if let Some(session) = state.session_mut(&session_id) {
                        session.summary.provider = Some(provider.clone());
                        session.summary.model_id = Some(model_id.clone());
                        thinking = Some(session.summary.thinking_level);
                    }
                });
                let prev = self.prefs.recent_models.clone();
                self.prefs.record_recent_model(
                    ModelSelection::new(provider, model_id).with_thinking_level(thinking),
                );
                if self.prefs.recent_models != prev {
                    self.save_preferences();
                    self.emit_preferences_updated();
                }
                self.emit_state_snapshot();
            }
            Err(err) => {
                tracing::debug!(%err, %session_id, "切换模型被拒绝或不支持");
                let t = strings(self.current_locale());
                self.emit_toast(
                    ToastLevel::Warning,
                    t.toast_model_switch_rejected,
                    Some(err),
                );
                self.emit_state_snapshot();
            }
        }
    }

    fn handle_set_thinking_level(&mut self, session_id: SessionId, level: ThinkingLevel) {
        let Some(driver) = self
            .session_drivers
            .get(&session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            return;
        };
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            let result = driver
                .set_thinking_level(&session_id, level)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(InternalMessage::ThinkingLevelSetResult {
                session_id,
                level,
                result,
            });
        });
        self.push_background_task(task);
    }

    fn apply_thinking_level_set_result(
        &mut self,
        session_id: SessionId,
        level: ThinkingLevel,
        result: std::result::Result<(), String>,
    ) {
        match result {
            Ok(()) => {
                self.state_store.write(|state| {
                    if let Some(session) = state.session_mut(&session_id) {
                        session.summary.thinking_level = level;
                    }
                });
                self.emit_state_snapshot();
            }
            Err(err) => {
                tracing::debug!(%err, %session_id, "设置思考强度不支持或失败");
                let t = strings(self.current_locale());
                self.emit_toast(ToastLevel::Warning, t.toast_thinking_unsupported, Some(err));
                self.emit_state_snapshot();
            }
        }
    }

    fn handle_set_approval_mode(&mut self, session_id: SessionId, mode: ApprovalModePreset) {
        let Some(driver) = self
            .session_drivers
            .get(&session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            self.emit_state_snapshot();
            return;
        };
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            let result = driver.set_approval_mode(&session_id, mode).await;
            let _ = tx.send(InternalMessage::ApprovalModeSetResult {
                session_id,
                mode,
                result,
            });
        });
        self.push_background_task(task);
    }

    fn apply_approval_mode_set_result(
        &mut self,
        session_id: SessionId,
        mode: ApprovalModePreset,
        result: std::result::Result<(), CoreError>,
    ) {
        let t = strings(self.current_locale());
        match result {
            Ok(()) => {
                self.state_store
                    .set_session_approval_mode(&session_id, mode);
            }
            Err(CoreError::Unsupported { operation, .. }) => {
                self.emit_toast(
                    ToastLevel::Warning,
                    t.toast_approval_mode_unsupported,
                    Some(operation),
                );
            }
            Err(err) => {
                tracing::debug!(?err, %session_id, "设置审批模式失败");
                self.emit_toast(
                    ToastLevel::Warning,
                    t.toast_approval_mode_failed,
                    Some(err.to_string()),
                );
            }
        }
        self.emit_state_snapshot();
    }

    fn handle_compact_session(&mut self, session_id: SessionId, instructions: Option<String>) {
        let Some(driver) = self
            .session_drivers
            .get(&session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            return;
        };
        let ui_tx = self.ui_event_tx.clone();
        let locale = self.current_locale();
        let task = tokio::spawn(async move {
            if let Err(err) = driver
                .compact_session(&session_id, instructions.as_deref())
                .await
            {
                let t = strings(locale);
                let _ = ui_tx.send(UiEvent::ToastNotification(ToastNotification {
                    id: Uuid::new_v4().to_string(),
                    level: ToastLevel::Warning,
                    title: t.toast_compact_failed.to_owned(),
                    body: Some(err.to_string()),
                }));
            }
        });
        self.push_background_task(task);
    }

    fn handle_fork_session(&mut self, session_id: SessionId, entry_id: String) {
        let Some(binding) = self.session_drivers.get(&session_id).cloned() else {
            return;
        };
        let SessionDriverBinding {
            kind,
            driver,
            closer,
        } = binding;
        let tx = self.internal_tx.clone();
        self.begin_in_flight_driver(&kind);
        let task = tokio::spawn(async move {
            match driver.fork_session(&session_id, &entry_id).await {
                Ok(forked_summary) => {
                    let forked_id = forked_summary.id.clone();
                    let snapshot = driver.load_session(&forked_id).await.ok().map(Box::new);
                    let _ = tx.send(InternalMessage::SessionForked {
                        kind,
                        driver,
                        closer,
                        forked_summary: Box::new(forked_summary),
                        snapshot,
                    });
                }
                Err(err) => {
                    let _ = tx.send(InternalMessage::SessionForkFailed {
                        kind,
                        message: err.to_string(),
                    });
                }
            }
        });
        self.push_background_task(task);
    }

    fn apply_session_forked(
        &mut self,
        kind: HarnessKind,
        driver: Arc<dyn HarnessDriver>,
        closer: Option<DriverCloser>,
        forked_summary: SessionSummary,
        snapshot: Option<SessionSnapshot>,
    ) {
        let forked_id = forked_summary.id.clone();
        self.session_drivers.insert(
            forked_id.clone(),
            SessionDriverBinding {
                kind,
                driver: Arc::clone(&driver),
                closer,
            },
        );
        self.state_store.upsert_session(forked_summary);
        self.state_store.select_session(&forked_id);
        if let Some(snap) = snapshot {
            self.state_store.hydrate_session(snap);
        }
        self.sync_bridge_context();
        self.emit_state_snapshot();
        let t = strings(self.current_locale());
        self.emit_toast(ToastLevel::Success, t.toast_fork_succeeded, None);

        if driver.capabilities().supports_tree {
            let tx = self.internal_tx.clone();
            let task = tokio::spawn(async move {
                match driver.get_session_tree(&forked_id).await {
                    Ok(tree) => {
                        let _ = tx.send(InternalMessage::SessionTreeReady {
                            session_id: forked_id,
                            tree,
                        });
                    }
                    Err(CoreError::Unsupported { .. }) => {
                        let _ = tx.send(InternalMessage::SessionTreeReady {
                            session_id: forked_id,
                            tree: SessionTree::default(),
                        });
                    }
                    Err(err) => {
                        let _ = tx.send(InternalMessage::SessionTreeFailed {
                            session_id: forked_id,
                            message: err.to_string(),
                        });
                    }
                }
            });
            self.push_background_task(task);
        }
    }

    fn handle_load_session_tree(&mut self, session_id: SessionId) {
        let Some(driver) = self
            .session_drivers
            .get(&session_id)
            .map(|b| Arc::clone(&b.driver))
        else {
            let t = strings(self.current_locale());
            self.emit_ui(UiEvent::SessionTreeFailed {
                session_id,
                message: t.toast_session_disconnected.to_owned(),
            });
            return;
        };
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            match driver.get_session_tree(&session_id).await {
                Ok(tree) => {
                    let _ = tx.send(InternalMessage::SessionTreeReady { session_id, tree });
                }
                Err(CoreError::Unsupported { .. }) => {
                    tracing::debug!(%session_id, "驱动不支持会话树，返回空树以清除加载态");
                    let _ = tx.send(InternalMessage::SessionTreeReady {
                        session_id,
                        tree: SessionTree::default(),
                    });
                }
                Err(err) => {
                    tracing::debug!(?err, %session_id, "加载会话树失败");
                    let _ = tx.send(InternalMessage::SessionTreeFailed {
                        session_id,
                        message: err.to_string(),
                    });
                }
            }
        });
        self.push_background_task(task);
    }

    fn handle_add_workspace(&mut self, raw_path: PathBuf) {
        let expanded = expand_tilde(&raw_path);
        if !expanded.is_dir() {
            let t = strings(self.current_locale());
            self.emit_toast(
                ToastLevel::Warning,
                t.toast_workspace_missing,
                Some(expanded.display().to_string()),
            );
            // Push authoritative state to revert any optimistic UI insertion.
            self.emit_state_snapshot();
            return;
        }
        let canonical = std::fs::canonicalize(&expanded).unwrap_or(expanded);
        let entry = WorkspaceEntry::from_path(&canonical);
        let entry_id = entry.id.clone();
        self.invalidate_active_file_preview();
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
        self.emit_preferences_updated();
        self.sync_bridge_context();
        self.emit_state_snapshot();
        self.spawn_git_diff_refresh(canonical.clone());
        self.spawn_workspace_files_refresh(canonical.clone());
        self.spawn_historical_sessions_refresh(Some(canonical));
    }

    fn handle_remove_workspace(&mut self, workspace_id: &str) {
        let prev_active = self.state_store.read(|s| s.active_workspace_id.clone());
        let removed = self.state_store.remove_workspace(workspace_id);
        if !removed {
            return;
        }
        let next_active = self.state_store.read(|s| s.active_workspace_id.clone());
        let active_changed = prev_active != next_active;
        if active_changed {
            self.invalidate_active_file_preview();
        }
        self.prefs.workspaces = self.state_store.read(|s| s.workspaces.clone());
        self.save_preferences();
        self.emit_preferences_updated();
        self.sync_bridge_context();
        self.emit_state_snapshot();

        if !active_changed {
            return;
        }

        let next_ws = self
            .state_store
            .read(|s| s.active_workspace().map(|w| w.path.clone()));
        if let Some(ws_path) = next_ws {
            self.spawn_git_diff_refresh(ws_path.clone());
            self.spawn_workspace_files_refresh(ws_path.clone());
            self.spawn_historical_sessions_refresh(Some(ws_path));
        } else {
            self.emit_ui(UiEvent::GitDiffLoaded {
                workspace_path: PathBuf::new(),
                files: Vec::new(),
            });
            self.emit_ui(UiEvent::WorkspaceFilesLoaded {
                workspace_path: PathBuf::new(),
                files: Vec::new(),
            });
            self.spawn_historical_sessions_refresh(None);
        }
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
            self.invalidate_active_file_preview();
            self.prefs.workspaces = self.state_store.read(|s| s.workspaces.clone());
            self.save_preferences();
            self.emit_preferences_updated();
            self.sync_bridge_context();
            self.emit_state_snapshot();
            self.spawn_git_diff_refresh(ws_path.clone());
            self.spawn_workspace_files_refresh(ws_path.clone());
            self.spawn_historical_sessions_refresh(Some(ws_path));
        }
    }

    fn handle_update_preferences(&mut self, incoming: Preferences) {
        let old_custom = self.prefs.effective_custom_harnesses();
        let prev_window_size = self.prefs.window_size;
        let prev_recent = self.prefs.recent_models.clone();
        let prev_default_harness = self.prefs.default_harness.clone();
        let mut next = incoming.sanitized();

        // Always preserve authoritative workspaces from AppStateStore so stale UI snapshots
        // from Settings or popovers can never wipe added/selected or resurrect removed workspaces.
        next.workspaces = self.state_store.read(|s| s.workspaces.clone());

        // Merge MRU `recent_models` cleanly so stale UI snapshots never discard or demote
        // backend-recorded models past the MRU cap, while preserving intentional UI selections.
        let backend_head_missing = prev_recent
            .first()
            .is_some_and(|head| !next.recent_models.iter().any(|m| m.same_model(head)));
        if backend_head_missing {
            let mut merged = prev_recent;
            for sel in next.recent_models {
                if !merged.iter().any(|m| m.same_model(&sel)) {
                    merged.push(sel);
                }
            }
            next.recent_models = merged;
        } else {
            for prev_sel in prev_recent {
                if !next.recent_models.iter().any(|m| m.same_model(&prev_sel)) {
                    next.recent_models.push(prev_sel);
                }
            }
        }

        if next.default_harness.is_none() {
            next.default_harness = prev_default_harness;
        }

        // Preserve authoritative live runtime-observed window_size whenever present (no Settings
        // form edits window_size, so any differing incoming value is a stale UI snapshot).
        if let Some(live_sz) = self.runtime_window_size {
            next.window_size = Some(live_sz);
        } else if next.window_size.is_none() {
            next.window_size = prev_window_size;
        }

        self.prefs = next.sanitized();
        self.save_preferences();
        self.emit_preferences_updated();

        let new_custom = self.prefs.effective_custom_harnesses();
        if old_custom != new_custom {
            self.spawn_harness_discovery(false);
        }
    }

    fn handle_read_workspace_file(&mut self, request_id: u64, path: PathBuf, line: Option<u32>) {
        self.latest_file_preview_req_id = self.latest_file_preview_req_id.saturating_add(1);
        let generation = self.latest_file_preview_req_id;
        let (workspaces, fallback_root) = self.state_store.read(|state| {
            let ws_paths: Vec<PathBuf> = state.workspaces.iter().map(|w| w.path.clone()).collect();
            let fallback = state
                .active_workspace()
                .map(|w| w.path.clone())
                .or_else(|| state.desktop_context.active_workspace.clone());
            (ws_paths, fallback)
        });
        let locale = self.current_locale();
        let tx = self.internal_tx.clone();
        let task = tokio::spawn(async move {
            let root = resolve_workspace_root_from_snapshot(&path, &workspaces, fallback_root);
            let Some(root) = root else {
                let t = strings(locale);
                let _ = tx.send(InternalMessage::FilePreviewFailed {
                    generation,
                    request_id,
                    path,
                    message: t.toast_file_no_workspace.to_owned(),
                });
                return;
            };

            match read_workspace_file(&root, &path, DEFAULT_MAX_FILE_BYTES).await {
                Ok(file) => {
                    let language = infer_language(&file.path);
                    let preview = FilePreview {
                        path: file.path,
                        content: file.content,
                        line,
                        language,
                        truncated: file.truncated,
                    };
                    let _ = tx.send(InternalMessage::FilePreviewReady {
                        generation,
                        request_id,
                        preview,
                    });
                }
                Err(err) => {
                    let _ = tx.send(InternalMessage::FilePreviewFailed {
                        generation,
                        request_id,
                        path,
                        message: err.to_string(),
                    });
                }
            }
        });
        self.push_background_task(task);
    }

    fn handle_open_external(&self, target: &str) {
        let t = strings(self.current_locale());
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
                        t.toast_external_open_failed,
                        Some(err.to_string()),
                    );
                }
            }
            Err(reason) => {
                self.emit_toast(ToastLevel::Warning, t.toast_external_blocked, Some(reason));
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
        // 等待正在关闭的会话收尾任务在超时内退出，避免提前 abort 留下孤儿进程。
        let pending_closes = std::mem::take(&mut self.closing_tasks);
        if !pending_closes.is_empty() {
            let _ =
                tokio::time::timeout(SHUTDOWN_TIMEOUT, futures::future::join_all(pending_closes))
                    .await;
        }
        if let Some(mut bridge) = self.bridge_server.take() {
            bridge.shutdown();
        }

        // Group active sessions by their exact owning `DriverCloser` (falling back to `typed_drivers`)
        // so even if a harness discovery refreshed concurrently, every subprocess is shut down cleanly.
        let mut closers_by_ptr: HashMap<usize, (DriverCloser, Vec<SessionId>)> = HashMap::new();
        for (_, reg) in self.typed_drivers.drain() {
            let pid = reg.closer.ptr_id();
            closers_by_ptr
                .entry(pid)
                .or_insert((reg.closer, Vec::new()));
        }
        for (sid, binding) in self.session_drivers.drain() {
            let closer = binding
                .closer
                .unwrap_or_else(|| DriverCloser::Custom(binding.driver));
            let pid = closer.ptr_id();
            closers_by_ptr
                .entry(pid)
                .or_insert_with(|| (closer, Vec::new()))
                .1
                .push(sid);
        }

        let shutdown_futs: Vec<_> = closers_by_ptr
            .into_values()
            .map(|(closer, sids)| async move {
                closer.shutdown(&sids).await;
            })
            .collect();
        let _ =
            tokio::time::timeout(SHUTDOWN_TIMEOUT, futures::future::join_all(shutdown_futs)).await;
        self.in_flight_driver_kinds.clear();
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
        // Never invoke `cmd /C start` (shell metacharacter injection risk).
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

fn resolve_workspace_root_from_snapshot(
    path: &Path,
    workspaces: &[PathBuf],
    fallback_root: Option<PathBuf>,
) -> Option<PathBuf> {
    if path.is_absolute() {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        for ws in workspaces {
            let ws_canonical = std::fs::canonicalize(ws).unwrap_or_else(|_| ws.clone());
            if canonical.starts_with(&ws_canonical) {
                return Some(ws.clone());
            }
        }
    }
    fallback_root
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
