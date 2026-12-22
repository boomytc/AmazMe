//! Integration tests for `amazme-app` (`AppRuntime`, preferences persistence, mock multi-harness
//! streaming, cross-session ApprovalInbox routing, Zero Hidden Context, Desktop Bridge `/v1/open`,
//! security validation, and graceful shutdown).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use amazme_app::menus::build_app_menus;
use amazme_app::runtime::{
    AppRuntime, AppRuntimeConfig, ExternalTarget, prepare_prompt_request, validate_external_target,
    validate_external_target_in_workspace,
};
use amazme_core::{
    ApprovalDecision, ApprovalKind, ApprovalModePreset, ApprovalOutcome, ApprovalRequest,
    BridgeAction, ContextBudget, CoreError, CoreResult, CreateSessionRequest, CustomHarnessConfig,
    DesktopContext, HarnessCapabilities, HarnessDriver, HarnessEvent, HarnessEventKind,
    HarnessKind, HarnessStatus, HistoricalSessionEntry, LanguagePreference, ModelCatalogEntry,
    ModelSelection, Preferences, PreferencesStore, PromptMode, PromptRequest,
    ProviderUpdateRequest, ResolvedLocale, SandboxAuditInfo, SandboxEnforcement, SessionId,
    SessionSnapshot, SessionStatus, SessionSummary, SessionTree, SessionTreeNode,
    TextSelectionRange, ThemePreference, ThinkingLevel, TimelineEntry, TimelineEntryKind,
    ToolCallState, ToolCallStatus, ToolKind, WorkspaceEntry,
};
use amazme_harness::{BridgeOpenPayload, bridge_http_request};
use amazme_ui::{ToastLevel, UiCommand, UiEvent};
use async_trait::async_trait;
use chrono::Utc;
use gpui_kit::component::ThemeMode;
use parking_lot::Mutex;
use serde_json::json;
use tokio::sync::broadcast;
use uuid::Uuid;

struct MockDriver {
    kind: HarnessKind,
    events: broadcast::Sender<HarnessEvent>,
    prompts: Mutex<Vec<(SessionId, PromptRequest)>>,
    approvals: Mutex<Vec<(SessionId, ApprovalDecision)>>,
    aborted: Mutex<Vec<SessionId>>,
    models: Mutex<Vec<(SessionId, String, String)>>,
    thinking_levels: Mutex<Vec<(SessionId, ThinkingLevel)>>,
    compacted: Mutex<Vec<(SessionId, Option<String>)>>,
    renamed: Mutex<Vec<(SessionId, String)>>,
    approval_modes: Mutex<Vec<(SessionId, ApprovalModePreset)>>,
    support_approval_mode: bool,
    catalog: Mutex<Vec<ModelCatalogEntry>>,
    historical: Mutex<Vec<HistoricalSessionEntry>>,
    tree_delay: Mutex<Duration>,
    fail_tree: Mutex<Option<String>>,
    fail_prompt: Mutex<Option<String>>,
    fail_resume: Mutex<Option<String>>,
}

impl MockDriver {
    fn new(kind: HarnessKind) -> Arc<Self> {
        let (events, _) = broadcast::channel(64);
        Arc::new(Self {
            kind,
            events,
            prompts: Mutex::new(Vec::new()),
            approvals: Mutex::new(Vec::new()),
            aborted: Mutex::new(Vec::new()),
            models: Mutex::new(Vec::new()),
            thinking_levels: Mutex::new(Vec::new()),
            compacted: Mutex::new(Vec::new()),
            renamed: Mutex::new(Vec::new()),
            approval_modes: Mutex::new(Vec::new()),
            support_approval_mode: true,
            catalog: Mutex::new(Vec::new()),
            historical: Mutex::new(Vec::new()),
            tree_delay: Mutex::new(Duration::ZERO),
            fail_tree: Mutex::new(None),
            fail_prompt: Mutex::new(None),
            fail_resume: Mutex::new(None),
        })
    }

    fn without_approval_mode_support(kind: HarnessKind) -> Arc<Self> {
        let (events, _) = broadcast::channel(64);
        Arc::new(Self {
            kind,
            events,
            prompts: Mutex::new(Vec::new()),
            approvals: Mutex::new(Vec::new()),
            aborted: Mutex::new(Vec::new()),
            models: Mutex::new(Vec::new()),
            thinking_levels: Mutex::new(Vec::new()),
            compacted: Mutex::new(Vec::new()),
            renamed: Mutex::new(Vec::new()),
            approval_modes: Mutex::new(Vec::new()),
            support_approval_mode: false,
            catalog: Mutex::new(Vec::new()),
            historical: Mutex::new(Vec::new()),
            tree_delay: Mutex::new(Duration::ZERO),
            fail_tree: Mutex::new(None),
            fail_prompt: Mutex::new(None),
            fail_resume: Mutex::new(None),
        })
    }

    fn emit(&self, session_id: &SessionId, kind: HarnessEventKind) {
        let _ = self.events.send(HarnessEvent {
            session_id: session_id.clone(),
            harness: self.kind.clone(),
            timestamp: Utc::now(),
            kind,
        });
    }
}

#[async_trait]
impl HarnessDriver for MockDriver {
    fn kind(&self) -> HarnessKind {
        self.kind.clone()
    }

    fn capabilities(&self) -> HarnessCapabilities {
        HarnessCapabilities {
            supports_fork: true,
            supports_tree: true,
            supports_steer: true,
            supports_follow_up: true,
            supports_thinking_level: true,
            supports_approval: true,
            supports_compaction: true,
            supports_bash: true,
        }
    }

    async fn status(&self) -> CoreResult<HarnessStatus> {
        Ok(HarnessStatus {
            kind: self.kind.clone(),
            available: true,
            version: Some("mock-1.0".to_owned()),
            binary_path: None,
            endpoint: None,
            message: None,
        })
    }

    async fn list_sessions(&self, _workspace: Option<&Path>) -> CoreResult<Vec<SessionSummary>> {
        Ok(Vec::new())
    }

    async fn create_session(&self, request: CreateSessionRequest) -> CoreResult<SessionSummary> {
        let now = Utc::now();
        let id = SessionId::new(format!(
            "{}-{}",
            self.kind.display_name().to_lowercase().replace(' ', "-"),
            Uuid::new_v4()
        ));
        Ok(SessionSummary {
            id,
            harness: self.kind.clone(),
            title: request
                .title
                .unwrap_or_else(|| format!("{} Session", self.kind.display_name())),
            workspace_path: request.workspace_path,
            git_branch: None,
            provider: request.provider,
            model_id: request.model_id,
            thinking_level: ThinkingLevel::Medium,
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
            approval_mode: ApprovalModePreset::default(),
            supported_thinking_levels: vec![
                ThinkingLevel::Off,
                ThinkingLevel::Low,
                ThinkingLevel::Medium,
                ThinkingLevel::High,
            ],
        })
    }

    async fn load_session(&self, session_id: &SessionId) -> CoreResult<SessionSnapshot> {
        let now = Utc::now();
        Ok(SessionSnapshot {
            summary: SessionSummary {
                id: session_id.clone(),
                harness: self.kind.clone(),
                title: "Loaded".to_owned(),
                workspace_path: None,
                git_branch: None,
                provider: None,
                model_id: None,
                thinking_level: ThinkingLevel::Medium,
                status: SessionStatus::Idle,
                message_count: 0,
                pending_message_count: 0,
                pending_approval_count: 0,
                context_budget: None,
                parent_session_id: None,
                created_at: now,
                updated_at: now,
                is_pinned: false,
                has_unread: false,
                approval_mode: ApprovalModePreset::default(),
                supported_thinking_levels: Vec::new(),
            },
            entries: Vec::new(),
            active_leaf_id: None,
        })
    }

    async fn send_prompt(&self, session_id: &SessionId, request: PromptRequest) -> CoreResult<()> {
        if let Some(err) = self.fail_prompt.lock().clone() {
            return Err(CoreError::Transport(err));
        }
        self.prompts
            .lock()
            .push((session_id.clone(), request.clone()));

        let msg_id = format!("assistant-{}", Uuid::new_v4());
        self.emit(
            session_id,
            HarnessEventKind::ThinkingDelta {
                entry_id: msg_id.clone(),
                delta: "Planning change".to_owned(),
            },
        );
        self.emit(
            session_id,
            HarnessEventKind::TextDelta {
                entry_id: msg_id.clone(),
                delta: "Done: ".to_owned(),
            },
        );
        self.emit(
            session_id,
            HarnessEventKind::TextDelta {
                entry_id: msg_id,
                delta: request.message,
            },
        );
        self.emit(
            session_id,
            HarnessEventKind::ToolCallStarted(ToolCallState {
                call_id: "call-1".to_owned(),
                name: "bash".to_owned(),
                kind: ToolKind::Bash,
                status: ToolCallStatus::Running,
                title: Some("cargo test".to_owned()),
                raw_input: json!({ "cmd": "cargo test" }),
                output_preview: None,
                output_full: None,
                diff: None,
                sandbox: Some(SandboxAuditInfo {
                    enforcement: SandboxEnforcement::WorkspaceWrite,
                    writable_roots: vec!["/workspace".to_owned()],
                    blocked_paths: vec!["~/.ssh".to_owned()],
                    summary: Some("Seatbelt workspace-write".to_owned()),
                }),
                is_error: false,
                started_at: Utc::now(),
                finished_at: None,
                duration_ms: None,
            }),
        );
        self.emit(
            session_id,
            HarnessEventKind::ToolCallOutputDelta {
                call_id: "call-1".to_owned(),
                chunk: "test result: ok".to_owned(),
            },
        );
        self.emit(
            session_id,
            HarnessEventKind::ToolCallFinished(ToolCallState {
                call_id: "call-1".to_owned(),
                name: "bash".to_owned(),
                kind: ToolKind::Bash,
                status: ToolCallStatus::Completed,
                title: Some("cargo test".to_owned()),
                raw_input: json!({ "cmd": "cargo test" }),
                output_preview: Some("test result: ok".to_owned()),
                output_full: Some("test result: ok".to_owned()),
                diff: None,
                sandbox: None,
                is_error: false,
                started_at: Utc::now(),
                finished_at: Some(Utc::now()),
                duration_ms: Some(42),
            }),
        );
        self.emit(
            session_id,
            HarnessEventKind::ContextBudgetUpdated(ContextBudget {
                window_tokens: 200_000,
                system_tokens: 4_000,
                history_tokens: 12_000,
                tool_output_tokens: 3_000,
                image_tokens: 0,
                used_tokens: 19_000,
                max_tokens: 200_000,
                input_tokens: 16_000,
                output_tokens: 3_000,
                cache_read_tokens: 8_000,
                cache_write_tokens: 1_000,
                cost_usd: Some(0.04),
            }),
        );
        Ok(())
    }

    async fn abort(&self, session_id: &SessionId) -> CoreResult<()> {
        self.aborted.lock().push(session_id.clone());
        Ok(())
    }

    async fn respond_approval(
        &self,
        session_id: &SessionId,
        decision: ApprovalDecision,
    ) -> CoreResult<()> {
        self.approvals.lock().push((session_id.clone(), decision));
        Ok(())
    }

    async fn set_model(
        &self,
        session_id: &SessionId,
        provider: &str,
        model_id: &str,
    ) -> CoreResult<()> {
        self.models
            .lock()
            .push((session_id.clone(), provider.to_owned(), model_id.to_owned()));
        Ok(())
    }

    async fn set_thinking_level(
        &self,
        session_id: &SessionId,
        level: ThinkingLevel,
    ) -> CoreResult<()> {
        self.thinking_levels
            .lock()
            .push((session_id.clone(), level));
        Ok(())
    }

    async fn get_session_tree(&self, _session_id: &SessionId) -> CoreResult<SessionTree> {
        let delay = *self.tree_delay.lock();
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if let Some(err) = self.fail_tree.lock().clone() {
            return Err(CoreError::Transport(err));
        }
        Ok(SessionTree {
            active_leaf_id: Some("node-2".to_owned()),
            roots: vec![SessionTreeNode {
                entry_id: "node-1".to_owned(),
                parent_id: None,
                role: "user".to_owned(),
                label: Some("Root prompt".to_owned()),
                preview: "Initial prompt".to_owned(),
                timestamp: Utc::now(),
                is_active_branch: true,
                is_leaf: false,
                children: vec![SessionTreeNode {
                    entry_id: "node-2".to_owned(),
                    parent_id: Some("node-1".to_owned()),
                    role: "assistant".to_owned(),
                    label: Some("Follow-up".to_owned()),
                    preview: "Done".to_owned(),
                    timestamp: Utc::now(),
                    is_active_branch: true,
                    is_leaf: true,
                    children: Vec::new(),
                }],
            }],
        })
    }

    async fn fork_session(
        &self,
        session_id: &SessionId,
        entry_id: &str,
    ) -> CoreResult<SessionSummary> {
        let now = Utc::now();
        Ok(SessionSummary {
            id: SessionId::new(format!("fork-{entry_id}-{}", Uuid::new_v4())),
            harness: self.kind.clone(),
            title: format!("Fork @ {entry_id}"),
            workspace_path: None,
            git_branch: None,
            provider: None,
            model_id: None,
            thinking_level: ThinkingLevel::Medium,
            status: SessionStatus::Idle,
            message_count: 1,
            pending_message_count: 0,
            pending_approval_count: 0,
            context_budget: None,
            parent_session_id: Some(session_id.clone()),
            created_at: now,
            updated_at: now,
            is_pinned: false,
            has_unread: false,
            approval_mode: ApprovalModePreset::default(),
            supported_thinking_levels: Vec::new(),
        })
    }

    async fn compact_session(
        &self,
        session_id: &SessionId,
        instructions: Option<&str>,
    ) -> CoreResult<()> {
        self.compacted
            .lock()
            .push((session_id.clone(), instructions.map(ToOwned::to_owned)));
        self.emit(session_id, HarnessEventKind::CompactionStarted);
        self.emit(
            session_id,
            HarnessEventKind::CompactionFinished {
                summary: "Compacted 12 messages".to_owned(),
            },
        );
        Ok(())
    }

    async fn list_models(&self) -> CoreResult<Vec<ModelCatalogEntry>> {
        Ok(self.catalog.lock().clone())
    }

    async fn list_historical_sessions(
        &self,
        workspace: &Path,
    ) -> CoreResult<Vec<HistoricalSessionEntry>> {
        let all = self.historical.lock().clone();
        if workspace.as_os_str().is_empty() {
            return Ok(all);
        }
        Ok(all
            .into_iter()
            .filter(|e| e.workspace == workspace || e.workspace.as_os_str().is_empty())
            .collect())
    }

    async fn resume_session(&self, entry: &HistoricalSessionEntry) -> CoreResult<SessionSnapshot> {
        if let Some(err) = self.fail_resume.lock().clone() {
            return Err(CoreError::Transport(err));
        }
        let now = Utc::now();
        Ok(SessionSnapshot {
            summary: SessionSummary {
                id: entry.id.clone(),
                harness: self.kind.clone(),
                title: entry.title.clone(),
                workspace_path: Some(entry.workspace.clone()),
                git_branch: None,
                provider: Some("anthropic".to_owned()),
                model_id: entry.model_id.clone(),
                thinking_level: ThinkingLevel::Medium,
                status: SessionStatus::Idle,
                message_count: entry.message_count.max(1),
                pending_message_count: 0,
                pending_approval_count: 0,
                context_budget: None,
                parent_session_id: None,
                created_at: entry.updated_at,
                updated_at: now,
                is_pinned: false,
                has_unread: false,
                approval_mode: ApprovalModePreset::default(),
                supported_thinking_levels: vec![ThinkingLevel::Low, ThinkingLevel::High],
            },
            entries: vec![TimelineEntry {
                id: format!("resumed-msg-{}", entry.id),
                session_id: entry.id.clone(),
                parent_id: None,
                timestamp: entry.updated_at,
                kind: TimelineEntryKind::UserMessage {
                    text: "Previously discussed architecture".to_owned(),
                    mode: PromptMode::Normal,
                    attachments: Vec::new(),
                },
            }],
            active_leaf_id: Some(format!("resumed-msg-{}", entry.id)),
        })
    }

    async fn rename_session(&self, id: &SessionId, title: &str) -> CoreResult<()> {
        self.renamed.lock().push((id.clone(), title.to_owned()));
        Ok(())
    }

    async fn set_approval_mode(&self, id: &SessionId, mode: ApprovalModePreset) -> CoreResult<()> {
        if !self.support_approval_mode {
            return Err(CoreError::Unsupported {
                harness: self.kind.display_name().to_owned(),
                operation: "set_approval_mode".to_owned(),
            });
        }
        self.approval_modes.lock().push((id.clone(), mode));
        Ok(())
    }

    fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
        self.events.subscribe()
    }
}

fn temp_dir_for_test(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("amazme-app-test-{label}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create test temp dir");
    dir
}

async fn recv_matching<F>(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<UiEvent>,
    mut predicate: F,
) -> UiEvent
where
    F: FnMut(&UiEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(ev) = rx.recv().await {
            if predicate(&ev) {
                return ev;
            }
        }
        panic!("ui event channel closed before expected event arrived");
    })
    .await
    .expect("timed out waiting for expected UiEvent")
}

#[test]
fn native_menus_support_bilingual_locales_and_new_actions() {
    let en_menus = build_app_menus(ResolvedLocale::EnUs);
    let en_names: Vec<&str> = en_menus.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(en_names, vec!["AmazMe", "File", "Edit", "View"]);
    assert!(en_menus[0].items.len() >= 3); // Settings + separator + Quit
    assert_eq!(en_menus[1].items.len(), 4); // New Session + Open Project Folder + separator + Close Session
    assert!(en_menus[2].items.len() >= 6); // Undo/Redo + separator + Cut/Copy/Paste/Select All
    assert!(en_menus[3].items.len() >= 9); // Palette, Switch Model, Focus Input, Cycle Mode, Sidebar, Inspector, Terminal, Theme

    let zh_menus = build_app_menus(ResolvedLocale::ZhCn);
    let zh_names: Vec<&str> = zh_menus.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(zh_names, vec!["AmazMe", "文件", "编辑", "视图"]);
    assert_eq!(zh_menus[0].items.len(), en_menus[0].items.len());
    assert_eq!(zh_menus[1].items.len(), en_menus[1].items.len());
    assert_eq!(zh_menus[2].items.len(), en_menus[2].items.len());
    assert_eq!(zh_menus[3].items.len(), en_menus[3].items.len());
}

#[test]
fn prepare_prompt_enforces_zero_hidden_context() {
    let plain = prepare_prompt_request(PromptRequest {
        message: "Explain main.rs".to_owned(),
        mode: PromptMode::Normal,
        attachments: Vec::new(),
        desktop_context: None,
    });
    assert_eq!(plain.message, "Explain main.rs");
    assert!(plain.desktop_context.is_none());

    let explicit = prepare_prompt_request(PromptRequest {
        message: "Refactor this function".to_owned(),
        mode: PromptMode::Normal,
        attachments: Vec::new(),
        desktop_context: Some(DesktopContext {
            active_workspace: Some(PathBuf::from("/repo")),
            active_file: Some(PathBuf::from("/repo/src/lib.rs")),
            selection: Some(TextSelectionRange {
                start_line: 10,
                start_col: 0,
                end_line: 20,
                end_col: 4,
            }),
            git_branch: Some("main".to_owned()),
            git_dirty_count: 2,
            ..DesktopContext::default()
        }),
    });
    assert!(explicit.desktop_context.is_none());
    assert!(
        explicit
            .message
            .contains("<desktop_context source=\"explicit_user_attachment\">")
    );
    assert!(explicit.message.contains("Active file: /repo/src/lib.rs"));
    assert!(explicit.message.ends_with("Refactor this function"));
}

#[test]
fn external_target_validator_allows_safe_urls_and_workspace_paths_only() {
    let ws_dir = temp_dir_for_test("external-ws");
    let inside_file = ws_dir.join("notes.md");
    std::fs::write(&inside_file, "hello").expect("write workspace file");

    let outside_dir = temp_dir_for_test("external-out");
    let outside_file = outside_dir.join("secret.txt");
    std::fs::write(&outside_file, "secret").expect("write outside file");

    let workspaces = vec![WorkspaceEntry::from_path(&ws_dir)];

    assert_eq!(
        validate_external_target("https://github.com/amazingboom/AmazMe", &workspaces),
        Ok(ExternalTarget::Url(
            "https://github.com/amazingboom/AmazMe".to_owned()
        ))
    );
    assert!(matches!(
        validate_external_target(inside_file.to_str().unwrap(), &workspaces),
        Ok(ExternalTarget::LocalPath(_))
    ));
    assert!(validate_external_target("javascript:alert(1)", &workspaces).is_err());
    assert!(validate_external_target("file:///etc/passwd", &workspaces).is_err());
    assert!(validate_external_target("https://example.com\nrm -rf", &workspaces).is_err());
    assert!(validate_external_target("https://example.com/\"&calc", &workspaces).is_err());
    assert!(validate_external_target("https://example.com/`id`", &workspaces).is_err());
    assert!(validate_external_target(outside_file.to_str().unwrap(), &workspaces).is_err());

    // L3: Relative path resolves against the active workspace (not just workspaces[0]).
    let ws2_dir = temp_dir_for_test("external-ws2");
    let ws2_file = ws2_dir.join("active-only.txt");
    std::fs::write(&ws2_file, "second").expect("write ws2 file");
    let multi_ws = vec![
        WorkspaceEntry::from_path(&ws_dir),
        WorkspaceEntry::from_path(&ws2_dir),
    ];
    assert!(matches!(
        validate_external_target_in_workspace("active-only.txt", Some(&ws2_dir), &multi_ws),
        Ok(ExternalTarget::LocalPath(_))
    ));

    let _ = std::fs::remove_dir_all(&ws_dir);
    let _ = std::fs::remove_dir_all(&ws2_dir);
    let _ = std::fs::remove_dir_all(&outside_dir);
}

#[tokio::test]
async fn runtime_loads_and_persists_preferences_and_workspaces() {
    let root = temp_dir_for_test("prefs");
    let prefs_file = root.join("preferences.json");
    let ws1 = root.join("repo-one");
    let ws2 = root.join("repo-two");
    std::fs::create_dir_all(&ws1).expect("create ws1");
    std::fs::create_dir_all(&ws2).expect("create ws2");

    let store = PreferencesStore::with_path(&prefs_file);
    store
        .save(&Preferences {
            theme_mode: ThemePreference::Dark,
            sidebar_width: 280.0,
            inspector_width: 410.0,
            inspector_visible: true,
            workspaces: vec![WorkspaceEntry::from_path(&ws1)],
            default_harness: Some(HarnessKind::Pi),
            ..Preferences::default()
        })
        .expect("seed prefs");

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: store.clone(),
        initial_workspace: None,
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    assert_eq!(handle.initial_preferences.theme_mode, ThemePreference::Dark);
    assert_eq!(handle.initial_state.workspaces.len(), 1);
    assert_eq!(handle.initial_state.workspaces[0].path, ws1);
    // M7: terminal_cwd must initialize from active workspace on boot.
    assert_eq!(
        handle.initial_state.desktop_context.terminal_cwd.as_deref(),
        Some(ws1.as_path())
    );

    // H5: Persist layout width, sidebar visibility & inspector visibility updates.
    handle
        .cmd_tx
        .send(UiCommand::UpdateLayout {
            sidebar_width: 315.0,
            inspector_width: 440.0,
            sidebar_visible: false,
            inspector_visible: false,
        })
        .expect("send update layout");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let saved_layout = store.load().expect("reload layout prefs");
    assert_eq!(saved_layout.sidebar_width, 315.0);
    assert_eq!(saved_layout.inspector_width, 440.0);
    assert!(!saved_layout.sidebar_visible);
    assert!(!saved_layout.inspector_visible);

    // Toggle theme and verify atomic persistence.
    handle
        .cmd_tx
        .send(UiCommand::ToggleTheme {
            mode: ThemeMode::Light,
        })
        .expect("send toggle theme");
    let ev = recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::ThemeChanged(ThemeMode::Light))
    })
    .await;
    assert_eq!(ev, UiEvent::ThemeChanged(ThemeMode::Light));
    assert_eq!(
        store.load().expect("reload prefs").theme_mode,
        ThemePreference::Light
    );

    // Add second workspace and verify persistence + active selection.
    handle
        .cmd_tx
        .send(UiCommand::AddWorkspace { path: ws2.clone() })
        .expect("send add workspace");
    let canonical_ws2 = std::fs::canonicalize(&ws2).expect("canonical ws2");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state)
                if state.workspaces.len() == 2
                    && state.active_workspace().is_some_and(|w| w.path == canonical_ws2)
        )
    })
    .await;
    assert_eq!(store.load().expect("reload prefs").workspaces.len(), 2);

    // Non-existent workspace produces a warning toast.
    handle
        .cmd_tx
        .send(UiCommand::AddWorkspace {
            path: root.join("does-not-exist"),
        })
        .expect("send bad workspace");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::ToastNotification(t) if t.level == ToastLevel::Warning),
    )
    .await;

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_streams_mock_harness_events_and_routes_cross_session_approvals() {
    let root = temp_dir_for_test("harness");
    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store,
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    let pi_driver = MockDriver::new(HarnessKind::Pi);
    let dsh_driver = MockDriver::new(HarnessKind::DeepSeekHarness);
    handle.controller.register_driver(pi_driver.clone()).await;
    handle.controller.register_driver(dsh_driver.clone()).await;

    // Create Session A (Pi)
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: Some("Pi Session".to_owned()),
            provider: Some("anthropic".to_owned()),
            model_id: Some("claude-sonnet-4-5".to_owned()),
            thinking_level: None,
        })
        .expect("create pi session");

    let pi_session_id = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.sessions.len() == 1),
    )
    .await
    {
        UiEvent::StateUpdated(s) => s.sessions[0].summary.id.clone(),
        _ => unreachable!(),
    };

    // Create Session B (DSH)
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::DeepSeekHarness,
            workspace_path: Some(root.clone()),
            title: Some("DSH Session".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create dsh session");

    let dsh_session_id = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.sessions.len() == 2),
    )
    .await
    {
        UiEvent::StateUpdated(s) => s.sessions[1].summary.id.clone(),
        _ => unreachable!(),
    };

    // Focus back on Session A while Session B requests approval.
    handle
        .cmd_tx
        .send(UiCommand::SelectSession {
            session_id: pi_session_id.clone(),
        })
        .expect("select pi");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::StateUpdated(s) if s.active_session_id.as_ref() == Some(&pi_session_id))
    })
    .await;

    // Send prompt with explicit desktop context to Pi session and observe streaming events.
    handle
        .cmd_tx
        .send(UiCommand::SendPrompt {
            session_id: pi_session_id.clone(),
            request: PromptRequest {
                message: "Check build".to_owned(),
                mode: PromptMode::Normal,
                attachments: Vec::new(),
                desktop_context: Some(DesktopContext {
                    active_file: Some(root.join("lib.rs")),
                    ..DesktopContext::default()
                }),
            },
        })
        .expect("send prompt");

    // Wait for ContextBudgetUpdated (last event emitted by MockDriver::send_prompt).
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::HarnessEventReceived(ev)
                if matches!(ev.kind, HarnessEventKind::ContextBudgetUpdated(_))
        )
    })
    .await;

    // Verify explicit context was formatted cleanly into driver prompt and sandbox audit preserved in state.
    {
        let prompts = pi_driver.prompts.lock();
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].1.desktop_context.is_none());
        assert!(
            prompts[0]
                .1
                .message
                .contains("<desktop_context source=\"explicit_user_attachment\">")
        );
        assert!(prompts[0].1.message.ends_with("Check build"));
    }
    handle.state_store.read(|state| {
        let s = state.session(&pi_session_id).expect("pi session exists");
        let tc = s.tool_call("call-1").expect("tool call recorded");
        assert_eq!(tc.status, ToolCallStatus::Completed);
        assert_eq!(
            tc.sandbox.as_ref().map(|sb| sb.enforcement),
            Some(SandboxEnforcement::WorkspaceWrite)
        );
        assert_eq!(
            s.summary.context_budget.as_ref().map(|b| b.used_tokens),
            Some(19_000)
        );
    });

    // Background DSH session emits an approval request.
    dsh_driver.emit(
        &dsh_session_id,
        HarnessEventKind::ApprovalRequested(ApprovalRequest {
            id: "appr-dsh-99".to_owned(),
            session_id: dsh_session_id.clone(),
            tool_call_id: None,
            kind: ApprovalKind::ToolExecution,
            title: "Run cargo clippy".to_owned(),
            description: "Requires workspace write".to_owned(),
            command_or_path: Some("cargo clippy".to_owned()),
            diff_preview: None,
            options: Vec::new(),
            placeholder: None,
            timeout_ms: None,
            created_at: Utc::now(),
            resolution: None,
        }),
    );

    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::HarnessEventReceived(ev)
                if matches!(ev.kind, HarnessEventKind::ApprovalRequested(_))
        )
    })
    .await;
    assert_eq!(handle.state_store.read(|s| s.approval_inbox.count()), 1);

    // Resolve approval even if command passes wrong fallback session_id — AppRuntime must route by approval_id to DSH!
    handle
        .cmd_tx
        .send(UiCommand::ResolveApproval {
            session_id: pi_session_id.clone(),
            decision: ApprovalDecision {
                request_id: "appr-dsh-99".to_owned(),
                outcome: ApprovalOutcome::ApproveOnce,
            },
        })
        .expect("resolve approval");

    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.approval_inbox.is_empty()),
    )
    .await;

    assert!(pi_driver.approvals.lock().is_empty());
    let dsh_approvals = dsh_driver.approvals.lock().clone();
    assert_eq!(dsh_approvals.len(), 1);
    assert_eq!(dsh_approvals[0].0, dsh_session_id);
    assert_eq!(dsh_approvals[0].1.request_id, "appr-dsh-99");
    assert_eq!(dsh_approvals[0].1.outcome, ApprovalOutcome::ApproveOnce);

    // Exercise SetModel, SetThinkingLevel, LoadSessionTree, ForkSession, CompactSession, AbortSession, CloseSession.
    handle
        .cmd_tx
        .send(UiCommand::SetModel {
            session_id: pi_session_id.clone(),
            provider: "openai".to_owned(),
            model_id: "gpt-5.2".to_owned(),
        })
        .expect("set model");
    handle
        .cmd_tx
        .send(UiCommand::SetThinkingLevel {
            session_id: pi_session_id.clone(),
            level: ThinkingLevel::High,
        })
        .expect("set thinking");
    handle
        .cmd_tx
        .send(UiCommand::LoadSessionTree {
            session_id: pi_session_id.clone(),
        })
        .expect("load tree");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::SessionTreeLoaded { session_id, tree } if session_id == &pi_session_id && tree.roots.len() == 1 && tree.roots[0].children.len() == 1)
    })
    .await;

    handle
        .cmd_tx
        .send(UiCommand::ForkSession {
            session_id: pi_session_id.clone(),
            entry_id: "node-1".to_owned(),
        })
        .expect("fork session");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.sessions.len() == 3),
    )
    .await;

    handle
        .cmd_tx
        .send(UiCommand::CompactSession {
            session_id: pi_session_id.clone(),
            instructions: Some("Keep tool results".to_owned()),
        })
        .expect("compact");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::HarnessEventReceived(ev)
                if matches!(ev.kind, HarnessEventKind::CompactionFinished { .. })
        )
    })
    .await;

    handle
        .cmd_tx
        .send(UiCommand::AbortSession {
            session_id: pi_session_id.clone(),
        })
        .expect("abort");
    handle
        .cmd_tx
        .send(UiCommand::CloseSession {
            session_id: dsh_session_id.clone(),
        })
        .expect("close dsh");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.session(&dsh_session_id).is_none()),
    )
    .await;

    assert!(!pi_driver.models.lock().is_empty());
    assert!(!pi_driver.thinking_levels.lock().is_empty());
    assert!(!pi_driver.compacted.lock().is_empty());
    assert!(!pi_driver.aborted.lock().is_empty());

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_bridge_open_file_preview_and_graceful_shutdown() {
    let root = temp_dir_for_test("bridge");
    let src_dir = root.join("src");
    std::fs::create_dir_all(&src_dir).expect("create src dir");
    let sample_file = src_dir.join("hello.rs");
    std::fs::write(&sample_file, "fn main() {\n    println!(\"hi\");\n}\n")
        .expect("write sample file");

    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));
    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store,
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: true,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime with bridge");

    let url = handle.bridge_url.clone().expect("bridge url present");
    let token = handle.bridge_token.clone().expect("bridge token present");

    // Wait for initial boot git-diff probe to finish so it cannot race with UpdateDesktopContext.
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::GitDiffLoaded { .. })
    })
    .await;

    // 1. Update desktop context via UiCommand and verify GET /v1/context reflects it live.
    let updated_ctx = DesktopContext {
        active_workspace: Some(std::fs::canonicalize(&root).unwrap()),
        active_file: Some(sample_file.clone()),
        git_branch: Some("feature/cockpit".to_owned()),
        git_dirty_count: 3,
        ..DesktopContext::default()
    };
    handle
        .cmd_tx
        .send(UiCommand::UpdateDesktopContext(updated_ctx.clone()))
        .expect("update desktop context");

    // Yield briefly so the runtime actor processes UpdateDesktopContext.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let ctx_resp = bridge_http_request(&url, &token, "GET", "/v1/context", None)
        .await
        .expect("bridge GET /v1/context");
    assert_eq!(ctx_resp.status, 200);
    let live_ctx: DesktopContext =
        serde_json::from_str(&ctx_resp.body).expect("parse live context");
    assert_eq!(live_ctx.git_branch.as_deref(), Some("feature/cockpit"));
    assert_eq!(live_ctx.git_dirty_count, 3);

    // 2. POST /v1/open pushes BridgeActionReceived to UI.
    let payload = serde_json::to_string(&BridgeOpenPayload {
        path: PathBuf::from("src/hello.rs"),
        line: Some(2),
        column: None,
        diff: false,
    })
    .expect("serialize open payload");
    let open_resp = bridge_http_request(&url, &token, "POST", "/v1/open", Some(&payload))
        .await
        .expect("bridge POST /v1/open");
    assert_eq!(open_resp.status, 200);

    let action_ev = recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::BridgeActionReceived(_))
    })
    .await;
    assert_eq!(
        action_ev,
        UiEvent::BridgeActionReceived(BridgeAction::OpenFile {
            path: PathBuf::from("src/hello.rs"),
            line: Some(2),
            column: None,
        })
    );

    // 2b. POST /v1/open with traversal path must NOT pollute desktop_context.active_file.
    let bad_open_payload = serde_json::to_string(&BridgeOpenPayload {
        path: PathBuf::from("../../etc/passwd"),
        line: None,
        column: None,
        diff: false,
    })
    .expect("serialize bad open payload");
    let bad_open_resp =
        bridge_http_request(&url, &token, "POST", "/v1/open", Some(&bad_open_payload))
            .await
            .expect("bridge POST /v1/open bad");
    assert_eq!(bad_open_resp.status, 200);
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::BridgeActionReceived(BridgeAction::OpenFile { .. })
        )
    })
    .await;
    assert_eq!(
        handle
            .state_store
            .read(|s| s.desktop_context.active_file.clone()),
        Some(sample_file.clone()),
        "unvalidated BridgeAction::OpenFile must not overwrite active_file"
    );

    // 3. ReadWorkspaceFile loads safe file preview with inferred language.
    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 1,
            path: PathBuf::from("src/hello.rs"),
            line: Some(2),
        })
        .expect("read file");
    let preview_ev = recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::FilePreviewLoaded { .. })
    })
    .await;
    match preview_ev {
        UiEvent::FilePreviewLoaded {
            request_id,
            preview,
        } => {
            assert_eq!(request_id, 1);
            assert_eq!(preview.line, Some(2));
            assert_eq!(preview.language.as_deref(), Some("rust"));
            assert!(preview.content.contains("println!(\"hi\")"));
        }
        _ => unreachable!(),
    }

    // H4: UpdateDesktopContext with empty open_files must preserve already-tracked open_files.
    handle
        .cmd_tx
        .send(UiCommand::UpdateDesktopContext(DesktopContext {
            active_workspace: Some(std::fs::canonicalize(&root).unwrap()),
            active_file: Some(sample_file.clone()),
            open_files: Vec::new(),
            ..DesktopContext::default()
        }))
        .expect("send context update");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let open_files_after = handle
        .state_store
        .read(|s| s.desktop_context.open_files.clone());
    assert!(
        !open_files_after.is_empty(),
        "open_files must not be clobbered by UpdateDesktopContext"
    );

    // H2: Unavailable harness emits SessionCreationFailed so UI can safely restore queued drafts.
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Acp,
            workspace_path: Some(root.clone()),
            title: None,
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create unavailable acp session");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::SessionCreationFailed {
                harness: HarnessKind::Acp,
                ..
            }
        )
    })
    .await;

    // H6: Live GET /v1/sessions returns real sessions registered in AppRuntime.
    let mock_pi = MockDriver::new(HarnessKind::Pi);
    handle.controller.register_driver(mock_pi).await;
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: Some("Bridge Live Session".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create session for bridge test");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.sessions.len() == 1),
    )
    .await;
    assert_eq!(
        handle
            .state_store
            .read(|s| s.active_workspace().and_then(|w| w.default_harness.clone())),
        Some(HarnessKind::Pi),
        "active workspace default_harness should persist on CreateSession"
    );
    let sess_resp = bridge_http_request(&url, &token, "GET", "/v1/sessions", None)
        .await
        .expect("bridge GET /v1/sessions");
    assert_eq!(sess_resp.status, 200);
    let live_sessions: Vec<SessionSummary> =
        serde_json::from_str(&sess_resp.body).expect("parse live sessions");
    assert_eq!(live_sessions.len(), 1);
    assert_eq!(live_sessions[0].title, "Bridge Live Session");

    // 4. Graceful shutdown stops the loopback bridge server.
    handle.controller.shutdown().await;
    let after_shutdown = bridge_http_request(&url, &token, "GET", "/v1/status", None).await;
    assert!(
        after_shutdown.is_err(),
        "bridge server should stop accepting connections after shutdown"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_boot_hydrates_providers_stateless_catalog_and_updates_provider_redacted() {
    let root = temp_dir_for_test("providers");
    let pi_dir = root.join("pi-agent");
    std::fs::create_dir_all(&pi_dir).expect("create pi dir");

    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));
    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store,
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(pi_dir.clone()),
    })
    .await
    .expect("start runtime");

    // Boot emits PreferencesUpdated, ProvidersLoaded, and ModelCatalogLoaded immediately.
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::PreferencesUpdated(_))
    })
    .await;
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::ProvidersLoaded(list) if !list.is_empty()),
    )
    .await;
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::ModelCatalogLoaded(_))
    })
    .await;

    // Update OpenAI provider with an API key + custom base_url; ensure UI never sees plaintext secret.
    let secret = "sk-test-super-secret-token-9876";
    handle
        .cmd_tx
        .send(UiCommand::UpdateProviderConfig(ProviderUpdateRequest {
            provider_id: "openai".to_owned(),
            api_key: Some(secret.to_owned()),
            clear_api_key: false,
            base_url: Some("https://api.example.test/v1".to_owned()),
        }))
        .expect("send update provider config");

    let providers_ev = recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::ProvidersLoaded(list)
                if list.iter().any(|p| p.id == "openai" && p.configured)
        )
    })
    .await;
    match providers_ev {
        UiEvent::ProvidersLoaded(list) => {
            let openai = list
                .iter()
                .find(|p| p.id == "openai")
                .expect("openai found");
            assert!(openai.configured);
            assert_eq!(
                openai.base_url.as_deref(),
                Some("https://api.example.test/v1")
            );
            let masked = openai
                .masked_secret
                .as_deref()
                .expect("masked secret present");
            assert!(!masked.contains(secret), "plaintext secret must never leak");
            assert!(masked.ends_with("9876"));
        }
        _ => unreachable!(),
    }

    // Stateless catalog should now include OpenAI's models before creating any session.
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::ModelCatalogLoaded(models)
                if models.iter().any(|m| m.provider == "openai")
        )
    })
    .await;

    // ListAvailableModels merges live driver catalog with stateless catalog.
    let mock_pi = MockDriver::new(HarnessKind::Pi);
    mock_pi.catalog.lock().push(ModelCatalogEntry {
        provider: "custom-corp".to_owned(),
        model_id: "corp-coder-1".to_owned(),
        display_name: "Corp Coder 1".to_owned(),
        context_window: Some(256_000),
        supports_thinking: true,
        thinking_levels: vec![ThinkingLevel::Low, ThinkingLevel::High],
    });
    handle.controller.register_driver(mock_pi).await;

    handle
        .cmd_tx
        .send(UiCommand::ListAvailableModels {
            harness: Some(HarnessKind::Pi),
        })
        .expect("list available models");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::ModelCatalogLoaded(models)
                if models.iter().any(|m| m.model_id == "corp-coder-1")
                    && models.iter().any(|m| m.provider == "openai")
        )
    })
    .await;

    // RefreshProviders reloads provider summaries cleanly.
    handle
        .cmd_tx
        .send(UiCommand::RefreshProviders)
        .expect("refresh providers");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::ProvidersLoaded(list) if list.iter().any(|p| p.id == "openai" && p.configured))
    })
    .await;

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_workspace_files_and_remove_workspace_persistence() {
    let root = temp_dir_for_test("ws-files");
    let ws1 = root.join("alpha");
    let ws2 = root.join("beta");
    std::fs::create_dir_all(ws1.join("src")).expect("create ws1/src");
    std::fs::create_dir_all(&ws2).expect("create ws2");
    std::fs::write(ws1.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");
    std::fs::write(ws1.join("README.md"), "# Alpha\n").expect("write readme");
    std::fs::write(ws2.join("lib.rs"), "pub fn beta() {}\n").expect("write beta lib");

    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));
    prefs_store
        .save(&Preferences {
            workspaces: vec![
                WorkspaceEntry::from_path(&ws1),
                WorkspaceEntry::from_path(&ws2),
            ],
            ..Preferences::default()
        })
        .expect("seed workspaces");

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store.clone(),
        initial_workspace: None,
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    // Boot automatically indexes active workspace files.
    let files_ev = recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::WorkspaceFilesLoaded { files, .. } if !files.is_empty()),
    )
    .await;
    match files_ev {
        UiEvent::WorkspaceFilesLoaded { files, .. } => {
            assert!(files.iter().any(|f| f.rel_path.ends_with("main.rs")));
        }
        _ => unreachable!(),
    }

    // Explicit ListWorkspaceFiles for ws2 returns ws2's files.
    handle
        .cmd_tx
        .send(UiCommand::ListWorkspaceFiles {
            workspace_path: Some(ws2.clone()),
        })
        .expect("list ws2 files");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::WorkspaceFilesLoaded { workspace_path, files }
                if workspace_path == &ws2 && files.iter().any(|f| f.rel_path == "lib.rs")
        )
    })
    .await;

    // Remove first workspace and confirm persistence & active workspace fallback.
    let first_ws_id = handle.initial_state.workspaces[0].id.clone();
    handle
        .cmd_tx
        .send(UiCommand::RemoveWorkspace {
            workspace_id: first_ws_id,
        })
        .expect("remove ws1");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state)
                if state.workspaces.len() == 1 && state.workspaces[0].path == ws2
        )
    })
    .await;

    let reloaded = prefs_store.load().expect("reload prefs after remove");
    assert_eq!(reloaded.workspaces.len(), 1);
    assert_eq!(reloaded.workspaces[0].path, ws2);

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_historical_sessions_list_resume_auto_title_rename_and_pin() {
    let root = temp_dir_for_test("history-title-pin");
    let canonical_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store.clone(),
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    let mock_pi = MockDriver::new(HarnessKind::Pi);
    let hist_entry = HistoricalSessionEntry {
        id: SessionId::new("hist-pi-42"),
        harness: HarnessKind::Pi,
        workspace: canonical_root.clone(),
        title: "Refactor Diff Engine".to_owned(),
        updated_at: Utc::now(),
        message_count: 6,
        storage_path: Some(root.join("hist-42.jsonl")),
        model_id: Some("claude-sonnet-4-5".to_owned()),
        is_subagent: false,
    };
    mock_pi.historical.lock().push(hist_entry.clone());
    handle.controller.register_driver(mock_pi.clone()).await;

    // 1. ListHistoricalSessions aggregates and returns entries.
    handle
        .cmd_tx
        .send(UiCommand::ListHistoricalSessions {
            workspace_path: Some(canonical_root.clone()),
        })
        .expect("list historical sessions");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::HistoricalSessionsLoaded { entries, .. }
                if entries.len() == 1 && entries[0].id == SessionId::new("hist-pi-42")
        )
    })
    .await;

    // 2. ResumeHistoricalSession hydrates snapshot, selects session, emits SessionResumed, and loads tree.
    handle
        .cmd_tx
        .send(UiCommand::ResumeHistoricalSession { entry: hist_entry })
        .expect("resume historical session");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state)
                if state.active_session_id.as_ref() == Some(&SessionId::new("hist-pi-42"))
                    && state.active_session().is_some_and(|s| s.entries.len() == 1)
        )
    })
    .await;
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::SessionResumed {
                requested_id,
                session_id
            } if requested_id == &SessionId::new("hist-pi-42")
                && session_id == &SessionId::new("hist-pi-42")
        )
    })
    .await;
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::SessionTreeLoaded { session_id, .. }
                if session_id == &SessionId::new("hist-pi-42")
        )
    })
    .await;

    // 3. New session with generic default title auto-titles on first SendPrompt + records recent model.
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(canonical_root.clone()),
            title: None,
            provider: Some("anthropic".to_owned()),
            model_id: Some("claude-sonnet-4-5".to_owned()),
            thinking_level: None,
        })
        .expect("create default-titled session");
    let new_sid = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.sessions.len() == 2),
    )
    .await
    {
        UiEvent::StateUpdated(s) => s.active_session_id.clone().expect("active sid"),
        _ => unreachable!(),
    };

    handle
        .cmd_tx
        .send(UiCommand::SendPrompt {
            session_id: new_sid.clone(),
            request: PromptRequest {
                message: "Fix PTY resize jitter on macOS".to_owned(),
                mode: PromptMode::Normal,
                attachments: Vec::new(),
                desktop_context: None,
            },
        })
        .expect("send first prompt");

    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state)
                if state.session(&new_sid).is_some_and(|s| s.summary.title == "Fix PTY resize jitter on macOS")
        )
    })
    .await;
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::PreferencesUpdated(prefs)
                if prefs.recent_models.iter().any(|m| m.provider == "anthropic" && m.model_id == "claude-sonnet-4-5")
        )
    })
    .await;

    // 4. Explicit RenameSession updates AppStateStore and invokes driver.rename_session.
    handle
        .cmd_tx
        .send(UiCommand::RenameSession {
            session_id: new_sid.clone(),
            title: "PTY Polish".to_owned(),
        })
        .expect("rename session");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state)
                if state.session(&new_sid).is_some_and(|s| s.summary.title == "PTY Polish")
        )
    })
    .await;
    assert_eq!(
        mock_pi.renamed.lock().as_slice(),
        &[(new_sid.clone(), "PTY Polish".to_owned())]
    );

    // 5. TogglePinSession toggles pinned state on the session summary.
    handle
        .cmd_tx
        .send(UiCommand::TogglePinSession {
            session_id: new_sid.clone(),
        })
        .expect("pin session");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state)
                if state.session(&new_sid).is_some_and(|s| s.summary.is_pinned)
        )
    })
    .await;

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_preferences_default_model_thinking_custom_harness_and_window_size() {
    let root = temp_dir_for_test("prefs-upgrade");
    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store.clone(),
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    let mock_pi = MockDriver::new(HarnessKind::Pi);
    handle.controller.register_driver(mock_pi.clone()).await;

    // UpdatePreferences with language, send_on_enter, default_models (with thinking_level), and custom_harnesses.
    let mut updated = Preferences {
        theme_mode: ThemePreference::System,
        language: LanguagePreference::ZhCn,
        send_on_enter: false,
        approval_mode: ApprovalModePreset::AutoEdit,
        window_size: Some((1520.0, 940.0)),
        ..Preferences::default()
    };
    updated.set_default_model(
        &HarnessKind::Pi,
        Some(
            ModelSelection::new("anthropic", "claude-opus-4-5")
                .with_thinking_level(Some(ThinkingLevel::High)),
        ),
    );
    updated.custom_harnesses.insert(
        "acp".to_owned(),
        CustomHarnessConfig {
            command: PathBuf::from("/nonexistent/custom-acp"),
            args: vec!["--acp".to_owned()],
            enabled: false,
        },
    );

    handle
        .cmd_tx
        .send(UiCommand::UpdatePreferences(Box::new(updated)))
        .expect("send update preferences");

    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::PreferencesUpdated(p)
                if p.language == LanguagePreference::ZhCn && !p.send_on_enter
        )
    })
    .await;

    let saved = prefs_store.load().expect("reload updated prefs");
    assert_eq!(saved.language, LanguagePreference::ZhCn);
    assert!(!saved.send_on_enter);
    assert_eq!(saved.window_size, Some((1520.0, 940.0)));
    assert_eq!(
        saved
            .default_model_for(&HarnessKind::Pi)
            .map(|m| m.model_id.as_str()),
        Some("claude-opus-4-5")
    );
    assert!(saved.custom_harnesses.contains_key("acp"));

    // CreateSession without explicit provider/model_id automatically applies configured default model & thinking level!
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: None,
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create session with default model");

    let created_sid = match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(s)
                if s.active_session().is_some_and(|sess| {
                    sess.summary.provider.as_deref() == Some("anthropic")
                        && sess.summary.model_id.as_deref() == Some("claude-opus-4-5")
                        && sess.summary.thinking_level == ThinkingLevel::High
                        && sess.summary.approval_mode == ApprovalModePreset::AutoEdit
                })
        )
    })
    .await
    {
        UiEvent::StateUpdated(s) => s.active_session_id.clone().expect("active sid"),
        _ => unreachable!(),
    };
    assert!(
        mock_pi
            .thinking_levels
            .lock()
            .iter()
            .any(|(sid, lvl)| sid == &created_sid && *lvl == ThinkingLevel::High)
    );

    // TestHarnessCommand reports failure cleanly for a missing binary.
    handle
        .cmd_tx
        .send(UiCommand::TestHarnessCommand {
            harness_slug: "acp".to_owned(),
            command: root.join("definitely-missing-binary"),
            args: vec!["--version".to_owned()],
        })
        .expect("test missing harness command");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::HarnessTestCompleted { harness_slug, ok, .. }
                if harness_slug == "acp" && !ok
        )
    })
    .await;

    // RuntimeController::persist_window_size atomically updates persisted window_size.
    handle.controller.persist_window_size(1440.0, 900.0).await;
    assert_eq!(
        prefs_store.load().expect("reload window size").window_size,
        Some((1440.0, 900.0))
    );

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_approval_mode_supported_unsupported_and_dismiss_error() {
    let root = temp_dir_for_test("approval-error");
    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store,
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    let supported_driver = MockDriver::new(HarnessKind::DeepSeekHarness);
    let unsupported_driver = MockDriver::without_approval_mode_support(HarnessKind::Pi);
    handle
        .controller
        .register_driver(supported_driver.clone())
        .await;
    handle
        .controller
        .register_driver(unsupported_driver.clone())
        .await;

    // Create supported DSH session and switch approval mode.
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::DeepSeekHarness,
            workspace_path: Some(root.clone()),
            title: Some("DSH Mode Test".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create dsh session");
    let dsh_sid = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.sessions.len() == 1),
    )
    .await
    {
        UiEvent::StateUpdated(s) => s.sessions[0].summary.id.clone(),
        _ => unreachable!(),
    };

    handle
        .cmd_tx
        .send(UiCommand::SetApprovalMode {
            session_id: dsh_sid.clone(),
            mode: ApprovalModePreset::ReadOnly,
        })
        .expect("set dsh approval mode");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(s)
                if s.session(&dsh_sid).is_some_and(|st| st.summary.approval_mode == ApprovalModePreset::ReadOnly)
        )
    })
    .await;
    assert_eq!(
        supported_driver.approval_modes.lock().as_slice(),
        &[(dsh_sid.clone(), ApprovalModePreset::ReadOnly)]
    );

    // Create unsupported Pi session: SetApprovalMode emits honest Warning toast.
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: Some("Pi Unsupported Mode".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create pi session");
    let pi_sid = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.sessions.len() == 2),
    )
    .await
    {
        UiEvent::StateUpdated(s) => s.active_session_id.clone().expect("pi sid"),
        _ => unreachable!(),
    };

    handle
        .cmd_tx
        .send(UiCommand::SetApprovalMode {
            session_id: pi_sid.clone(),
            mode: ApprovalModePreset::FullAuto,
        })
        .expect("set unsupported approval mode");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::ToastNotification(t) if t.level == ToastLevel::Warning),
    )
    .await;
    // M2: Unsupported SetApprovalMode MUST NOT optimistically mutate session approval_mode.
    assert_eq!(
        handle
            .state_store
            .read(|s| s.session(&pi_sid).map(|st| st.summary.approval_mode)),
        Some(ApprovalModePreset::Ask)
    );
    // H7: Supported driver can switch back to Ask from ReadOnly cleanly.
    handle
        .cmd_tx
        .send(UiCommand::SetApprovalMode {
            session_id: dsh_sid.clone(),
            mode: ApprovalModePreset::Ask,
        })
        .expect("switch dsh back to ask");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(s)
                if s.session(&dsh_sid)
                    .is_some_and(|st| st.summary.approval_mode == ApprovalModePreset::Ask)
        )
    })
    .await;

    // Emit an error event on Pi session, then verify DismissSessionError clears error_banner.
    unsupported_driver.emit(
        &pi_sid,
        HarnessEventKind::Error {
            code: "auth_failed".to_owned(),
            message: "Invalid API key".to_owned(),
            recoverable: true,
        },
    );
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::HarnessEventReceived(ev)
                if matches!(ev.kind, HarnessEventKind::Error { .. })
        )
    })
    .await;
    assert!(handle.state_store.read(|s| {
        s.session(&pi_sid)
            .and_then(|st| st.error_banner.as_ref())
            .is_some()
    }));

    handle
        .cmd_tx
        .send(UiCommand::DismissSessionError {
            session_id: pi_sid.clone(),
        })
        .expect("dismiss error");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(s)
                if s.session(&pi_sid).is_some_and(|st| st.error_banner.is_none())
        )
    })
    .await;

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_prevents_stale_preferences_clobber_applies_pre_session_thinking_and_localizes_toasts()
 {
    let root = temp_dir_for_test("h1-h5-m1");
    let ws1 = root.join("ws-one");
    let ws2 = root.join("ws-two");
    std::fs::create_dir_all(&ws1).expect("create ws1");
    std::fs::create_dir_all(&ws2).expect("create ws2");
    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store.clone(),
        initial_workspace: Some(ws1.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    let stale_ui_snapshot = handle.initial_preferences.clone();
    assert_eq!(stale_ui_snapshot.workspaces.len(), 1);

    // 1. Add ws2 via runtime -> emits PreferencesUpdated with 2 workspaces.
    handle
        .cmd_tx
        .send(UiCommand::AddWorkspace { path: ws2.clone() })
        .expect("add ws2");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::PreferencesUpdated(p) if p.workspaces.len() == 2),
    )
    .await;

    // Record live window size + MRU model via SetModel on a mock driver.
    handle.controller.update_window_size(1440.0, 900.0);
    let pi_driver = MockDriver::new(HarnessKind::Pi);
    handle.controller.register_driver(pi_driver.clone()).await;

    // 2. H5: CreateSession with explicit pre-session thinking_level applies XHigh immediately.
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(ws2.clone()),
            title: Some("Pre-Session Thinking".to_owned()),
            provider: Some("anthropic".to_owned()),
            model_id: Some("claude-sonnet-4-5".to_owned()),
            thinking_level: Some(ThinkingLevel::XHigh),
        })
        .expect("create session with explicit thinking");
    let sid = match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(s)
                if s.active_session()
                    .is_some_and(|sess| sess.summary.thinking_level == ThinkingLevel::XHigh)
        )
    })
    .await
    {
        UiEvent::StateUpdated(s) => s.active_session_id.clone().expect("sid"),
        _ => unreachable!(),
    };

    handle
        .cmd_tx
        .send(UiCommand::SetModel {
            session_id: sid.clone(),
            provider: "openai".to_owned(),
            model_id: "gpt-5".to_owned(),
        })
        .expect("set model");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::PreferencesUpdated(p)
                if p.recent_models.iter().any(|m| m.model_id == "gpt-5")
        )
    })
    .await;

    // 3. H1: Sending a stale Preferences snapshot (with only 1 workspace, a FULL 8-entry stale
    // recent_models list missing backend-recorded `gpt-5`, AND a stale non-None window_size
    // `1200x800` from before a resize) to switch language to ZhCn MUST NOT wipe ws2, evict
    // `gpt-5` past the 8-item MRU cap, or clobber live runtime window_size `1440x900`!
    let mut stale_lang_update = stale_ui_snapshot;
    stale_lang_update.language = LanguagePreference::ZhCn;
    stale_lang_update.window_size = Some((1200.0, 800.0));
    stale_lang_update.recent_models = (0..8)
        .map(|i| ModelSelection::new("anthropic", format!("stale-model-{i}")))
        .collect();
    handle
        .cmd_tx
        .send(UiCommand::UpdatePreferences(Box::new(stale_lang_update)))
        .expect("send stale update prefs");

    let synced_prefs = match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::PreferencesUpdated(p) if p.language == LanguagePreference::ZhCn
        )
    })
    .await
    {
        UiEvent::PreferencesUpdated(p) => *p,
        _ => unreachable!(),
    };
    assert_eq!(
        synced_prefs.workspaces.len(),
        2,
        "stale UpdatePreferences must not wipe workspaces"
    );
    assert_eq!(
        synced_prefs
            .recent_models
            .first()
            .map(|m| m.model_id.as_str()),
        Some("gpt-5"),
        "stale 8-entry UpdatePreferences must preserve backend MRU head without eviction"
    );
    assert_eq!(
        synced_prefs.window_size,
        Some((1440.0, 900.0)),
        "stale non-None window_size in UpdatePreferences must never clobber live runtime window_size"
    );

    // 4. M1: With language = ZhCn, runtime toasts emit Chinese copy!
    handle
        .cmd_tx
        .send(UiCommand::AddWorkspace {
            path: root.join("nonexistent-dir"),
        })
        .expect("add missing dir");
    let toast = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::ToastNotification(t) if t.level == ToastLevel::Warning),
    )
    .await
    {
        UiEvent::ToastNotification(t) => t,
        _ => unreachable!(),
    };
    assert_eq!(toast.title, "工作区目录不存在");

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_does_not_block_on_slow_session_tree_when_reading_files_and_sending_prompts() {
    let root = temp_dir_for_test("nonblocking-tree");
    let src_dir = root.join("src");
    std::fs::create_dir_all(&src_dir).expect("create src dir");
    std::fs::write(src_dir.join("fast.rs"), "pub fn fast() -> u32 { 42 }\n").expect("write file");
    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store.clone(),
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    let mock_pi = MockDriver::new(HarnessKind::Pi);
    handle.controller.register_driver(mock_pi.clone()).await;

    // 1. 先创建会话（此时树响应很快），再将 get_session_tree 设为 5 秒慢请求。
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: Some("Non-blocking Test".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create session");
    let session_id = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.active_session_id.is_some()),
    )
    .await
    {
        UiEvent::StateUpdated(s) => s.active_session_id.expect("active session id"),
        _ => unreachable!(),
    };
    let _ = recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::SessionTreeLoaded { .. })
    })
    .await;

    // 2. 发起故意挂起 5 秒的 LoadSessionTree，随后立即并发发出 ReadWorkspaceFile 与 SendPrompt。
    *mock_pi.tree_delay.lock() = Duration::from_secs(5);
    let started = std::time::Instant::now();
    handle
        .cmd_tx
        .send(UiCommand::LoadSessionTree {
            session_id: session_id.clone(),
        })
        .expect("send slow load_session_tree");
    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 99,
            path: PathBuf::from("src/fast.rs"),
            line: Some(1),
        })
        .expect("send concurrent read_workspace_file");
    handle
        .cmd_tx
        .send(UiCommand::SendPrompt {
            session_id: session_id.clone(),
            request: PromptRequest {
                message: "concurrent prompt while tree hangs".to_owned(),
                mode: PromptMode::Normal,
                attachments: Vec::new(),
                desktop_context: None,
            },
        })
        .expect("send concurrent prompt");

    let mut got_file = false;
    let mut got_harness_event = false;
    while !(got_file && got_harness_event) {
        let ev = tokio::time::timeout(Duration::from_millis(500), handle.ui_event_rx.recv())
            .await
            .expect("concurrent commands must not be blocked by 5s get_session_tree")
            .expect("ui event channel open");
        match ev {
            UiEvent::FilePreviewLoaded {
                request_id,
                preview,
            } => {
                assert_eq!(request_id, 99);
                assert!(preview.content.contains("fast()"));
                got_file = true;
            }
            UiEvent::HarnessEventReceived(he) if he.session_id == session_id => {
                got_harness_event = true;
            }
            _ => {}
        }
    }

    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "concurrent file preview and prompt took too long ({elapsed:?}), run_loop was blocked"
    );

    // 3. 关闭时应立刻取消挂起的 5s 后台树任务并干净退出。
    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn runtime_emits_structured_failure_events_with_original_prompt_and_request_ids() {
    let root = temp_dir_for_test("structured-failures");
    let src_dir = root.join("src");
    std::fs::create_dir_all(&src_dir).expect("create src dir");
    let ok_file = src_dir.join("ok.rs");
    std::fs::write(&ok_file, "fn ok() {}\n").expect("write ok file");
    let canonical_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    let prefs_store = PreferencesStore::with_path(root.join("preferences.json"));

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: prefs_store.clone(),
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    let mock_pi = MockDriver::new(HarnessKind::Pi);
    handle.controller.register_driver(mock_pi.clone()).await;

    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: Some("Failure Contract".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create session");
    let session_id = match recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.active_session_id.is_some()),
    )
    .await
    {
        UiEvent::StateUpdated(s) => s.active_session_id.expect("active session id"),
        _ => unreachable!(),
    };
    let _ = recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::SessionTreeLoaded { .. })
    })
    .await;

    // 1. PromptSendFailed 必须回传原始未拼接上下文的 PromptRequest（保留附件与 desktop_context）。
    *mock_pi.fail_prompt.lock() = Some("upstream transport closed".to_owned());
    let original_req = PromptRequest {
        message: "Keep my raw draft intact".to_owned(),
        mode: PromptMode::Normal,
        attachments: vec![amazme_core::PromptAttachment::FilePath {
            path: ok_file.clone(),
        }],
        desktop_context: Some(DesktopContext {
            active_workspace: Some(canonical_root.clone()),
            active_file: Some(ok_file.clone()),
            selection: Some(TextSelectionRange {
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
            }),
            ..DesktopContext::default()
        }),
    };
    handle
        .cmd_tx
        .send(UiCommand::SendPrompt {
            session_id: session_id.clone(),
            request: original_req.clone(),
        })
        .expect("send failing prompt");
    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::PromptSendFailed { .. })
    })
    .await
    {
        UiEvent::PromptSendFailed {
            session_id: failed_sid,
            request,
            message,
        } => {
            assert_eq!(failed_sid, session_id);
            assert_eq!(request, original_req);
            assert!(message.contains("upstream transport closed"));
        }
        _ => unreachable!(),
    }

    // 2. ReadWorkspaceFile 成功与失败均携带严格匹配的 request_id。
    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 41,
            path: PathBuf::from("src/ok.rs"),
            line: None,
        })
        .expect("read ok file");
    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::FilePreviewLoaded { request_id: 41, .. })
    })
    .await
    {
        UiEvent::FilePreviewLoaded {
            request_id,
            preview,
        } => {
            assert_eq!(request_id, 41);
            assert!(preview.content.contains("fn ok()"));
        }
        _ => unreachable!(),
    }

    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 42,
            path: PathBuf::from("src/does_not_exist.rs"),
            line: None,
        })
        .expect("read missing file");
    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::FilePreviewFailed { request_id: 42, .. })
    })
    .await
    {
        UiEvent::FilePreviewFailed {
            request_id,
            path,
            message,
        } => {
            assert_eq!(request_id, 42);
            assert_eq!(path, PathBuf::from("src/does_not_exist.rs"));
            assert!(!message.is_empty());
        }
        _ => unreachable!(),
    }

    // 3. LoadSessionTree 失败发射带 session_id 的 SessionTreeFailed。
    *mock_pi.fail_tree.lock() = Some("tree RPC timed out".to_owned());
    handle
        .cmd_tx
        .send(UiCommand::LoadSessionTree {
            session_id: session_id.clone(),
        })
        .expect("send failing load_session_tree");
    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::SessionTreeFailed { .. })
    })
    .await
    {
        UiEvent::SessionTreeFailed {
            session_id: failed_sid,
            message,
        } => {
            assert_eq!(failed_sid, session_id);
            assert!(message.contains("tree RPC timed out"));
        }
        _ => unreachable!(),
    }

    // 4. ResumeHistoricalSession 失败发射带 entry_id 与 title 的 SessionResumeFailed。
    *mock_pi.fail_resume.lock() = Some("session file corrupted".to_owned());
    let bad_entry = HistoricalSessionEntry {
        id: SessionId::new("hist-broken-99"),
        harness: HarnessKind::Pi,
        workspace: canonical_root,
        title: "Broken Historical Chat".to_owned(),
        updated_at: Utc::now(),
        message_count: 3,
        storage_path: Some(root.join("broken.jsonl")),
        model_id: None,
        is_subagent: false,
    };
    handle
        .cmd_tx
        .send(UiCommand::ResumeHistoricalSession { entry: bad_entry })
        .expect("send failing resume");
    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::SessionResumeFailed { .. })
    })
    .await
    {
        UiEvent::SessionResumeFailed {
            entry_id,
            title,
            message,
        } => {
            assert_eq!(entry_id, SessionId::new("hist-broken-99"));
            assert_eq!(title, "Broken Historical Chat");
            assert!(message.contains("session file corrupted"));
        }
        _ => unreachable!(),
    }

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn clear_active_file_preview_and_stale_requests_never_resurrect_desktop_context() {
    let root = std::env::temp_dir().join(format!("amazme-clear-preview-{}", Uuid::new_v4()));
    let ws1 = root.join("ws1");
    let ws2 = root.join("ws2");
    std::fs::create_dir_all(&ws1).expect("create ws1");
    std::fs::create_dir_all(&ws2).expect("create ws2");
    let file_a = ws1.join("a.rs");
    let file_b = ws1.join("b.rs");
    std::fs::write(&file_a, "fn a() {}\n").expect("write a.rs");
    std::fs::write(&file_b, "fn b() {}\n").expect("write b.rs");
    let canonical_a = std::fs::canonicalize(&file_a).unwrap_or(file_a.clone());
    let canonical_b = std::fs::canonicalize(&file_b).unwrap_or(file_b.clone());

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: PreferencesStore::with_path(root.join("prefs.json")),
        initial_workspace: Some(ws1.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: None,
    })
    .await
    .expect("start runtime");

    // 1. Open file A and confirm desktop_context.active_file is populated.
    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 1,
            path: file_a.clone(),
            line: None,
        })
        .expect("read file a");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::FilePreviewLoaded { request_id: 1, .. })
    })
    .await;
    assert_eq!(
        handle.desktop_context.read().active_file.as_ref(),
        Some(&canonical_a)
    );

    // 2. ClearActiveFilePreview clears active_file on backend and emits StateUpdated with active_file = None.
    handle
        .cmd_tx
        .send(UiCommand::ClearActiveFilePreview)
        .expect("clear active file preview");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state) if state.desktop_context.active_file.is_none()
        )
    })
    .await;
    assert!(handle.desktop_context.read().active_file.is_none());

    // 3. Fire file A then immediately supersede with file B; final active_file must be B (never stale A).
    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 2,
            path: file_a.clone(),
            line: None,
        })
        .expect("read file a (superseded)");
    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 3,
            path: file_b.clone(),
            line: None,
        })
        .expect("read file b (latest)");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::FilePreviewLoaded {
                request_id: 3,
                preview
            } if preview.path == canonical_b
        )
    })
    .await;
    assert_eq!(
        handle.desktop_context.read().active_file.as_ref(),
        Some(&canonical_b)
    );

    // 4. Switching workspace clears active_file cleanly.
    handle
        .cmd_tx
        .send(UiCommand::SelectWorkspace { path: ws2.clone() })
        .expect("select ws2");
    let state_after_ws2 = match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(state)
                if state.desktop_context.active_file.is_none()
                    && state.workspaces.len() == 2
        )
    })
    .await
    {
        UiEvent::StateUpdated(s) => s,
        _ => unreachable!(),
    };
    assert!(handle.desktop_context.read().active_file.is_none());

    // 5. Open a file in ws2, then remove INACTIVE ws1 -> ws2's active_file must remain intact!
    let file_c = ws2.join("c.rs");
    std::fs::write(&file_c, "fn c() {}\n").expect("write c.rs");
    let canonical_c = std::fs::canonicalize(&file_c).unwrap_or(file_c.clone());
    handle
        .cmd_tx
        .send(UiCommand::ReadWorkspaceFile {
            request_id: 4,
            path: file_c.clone(),
            line: None,
        })
        .expect("read file c");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::FilePreviewLoaded { request_id: 4, .. })
    })
    .await;
    assert_eq!(
        handle.desktop_context.read().active_file.as_ref(),
        Some(&canonical_c)
    );

    let ws1_id = state_after_ws2
        .workspaces
        .iter()
        .find(|w| w.id != state_after_ws2.active_workspace_id.as_deref().unwrap_or(""))
        .expect("ws1 entry")
        .id
        .clone();
    let ws2_id = state_after_ws2
        .active_workspace_id
        .clone()
        .expect("ws2 active id");
    handle
        .cmd_tx
        .send(UiCommand::RemoveWorkspace {
            workspace_id: ws1_id,
        })
        .expect("remove inactive ws1");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.workspaces.len() == 1),
    )
    .await;
    assert_eq!(
        handle.desktop_context.read().active_file.as_ref(),
        Some(&canonical_c),
        "removing an inactive workspace must not wipe the active workspace's open file preview"
    );

    // 6. Removing the ACTIVE workspace ws2 clears active_file cleanly.
    handle
        .cmd_tx
        .send(UiCommand::RemoveWorkspace {
            workspace_id: ws2_id,
        })
        .expect("remove active ws2");
    recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::StateUpdated(s)
                if s.workspaces.is_empty() && s.desktop_context.active_file.is_none()
        )
    })
    .await;
    assert!(handle.desktop_context.read().active_file.is_none());

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn load_session_tree_unsupported_and_remapped_resume_id_emit_completion_events() {
    struct UnsupportedTreeDriver {
        events: broadcast::Sender<HarnessEvent>,
    }

    #[async_trait]
    impl HarnessDriver for UnsupportedTreeDriver {
        fn kind(&self) -> HarnessKind {
            HarnessKind::Acp
        }

        fn capabilities(&self) -> HarnessCapabilities {
            HarnessCapabilities::default()
        }

        async fn status(&self) -> CoreResult<HarnessStatus> {
            Ok(HarnessStatus {
                kind: HarnessKind::Acp,
                available: true,
                version: Some("mock".to_owned()),
                binary_path: None,
                endpoint: None,
                message: None,
            })
        }

        async fn create_session(&self, req: CreateSessionRequest) -> CoreResult<SessionSummary> {
            Ok(SessionSummary {
                id: SessionId::new("acp-no-tree-1"),
                harness: HarnessKind::Acp,
                title: req.title.unwrap_or_else(|| "ACP Session".to_owned()),
                workspace_path: req.workspace_path,
                git_branch: None,
                provider: None,
                model_id: None,
                thinking_level: ThinkingLevel::Medium,
                status: SessionStatus::Idle,
                message_count: 0,
                pending_message_count: 0,
                pending_approval_count: 0,
                context_budget: None,
                parent_session_id: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
                is_pinned: false,
                has_unread: false,
                approval_mode: ApprovalModePreset::Ask,
                supported_thinking_levels: Vec::new(),
            })
        }

        async fn list_sessions(&self, _: Option<&Path>) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }

        async fn load_session(&self, session_id: &SessionId) -> CoreResult<SessionSnapshot> {
            Err(CoreError::SessionNotFound(session_id.to_string()))
        }

        async fn resume_session(
            &self,
            entry: &HistoricalSessionEntry,
        ) -> CoreResult<SessionSnapshot> {
            let remapped = SessionId::new(format!("remapped-{}", entry.id));
            Ok(SessionSnapshot {
                summary: SessionSummary {
                    id: remapped,
                    harness: HarnessKind::Acp,
                    title: entry.title.clone(),
                    workspace_path: Some(entry.workspace.clone()),
                    git_branch: None,
                    provider: None,
                    model_id: entry.model_id.clone(),
                    thinking_level: ThinkingLevel::Medium,
                    status: SessionStatus::Idle,
                    message_count: 0,
                    pending_message_count: 0,
                    pending_approval_count: 0,
                    context_budget: None,
                    parent_session_id: None,
                    created_at: Utc::now(),
                    updated_at: Utc::now(),
                    is_pinned: false,
                    has_unread: false,
                    approval_mode: ApprovalModePreset::Ask,
                    supported_thinking_levels: Vec::new(),
                },
                entries: Vec::new(),
                active_leaf_id: None,
            })
        }

        async fn send_prompt(&self, _: &SessionId, _: PromptRequest) -> CoreResult<()> {
            Ok(())
        }

        async fn abort(&self, _: &SessionId) -> CoreResult<()> {
            Ok(())
        }

        async fn respond_approval(&self, _: &SessionId, _: ApprovalDecision) -> CoreResult<()> {
            Ok(())
        }

        async fn set_model(&self, _: &SessionId, _: &str, _: &str) -> CoreResult<()> {
            Ok(())
        }

        async fn set_thinking_level(&self, _: &SessionId, _: ThinkingLevel) -> CoreResult<()> {
            Ok(())
        }

        async fn fork_session(&self, _: &SessionId, _: &str) -> CoreResult<SessionSummary> {
            Err(CoreError::Unsupported {
                harness: "acp".to_owned(),
                operation: "fork_session".to_owned(),
            })
        }

        async fn compact_session(&self, _: &SessionId, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }

        async fn get_session_tree(&self, _: &SessionId) -> CoreResult<SessionTree> {
            Err(CoreError::Unsupported {
                harness: "acp".to_owned(),
                operation: "get_session_tree".to_owned(),
            })
        }

        fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
            self.events.subscribe()
        }
    }

    let root = std::env::temp_dir().join(format!("amazme-unsupported-tree-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("create temp root");
    let (events, _) = broadcast::channel(16);
    let driver = Arc::new(UnsupportedTreeDriver { events });

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: PreferencesStore::with_path(root.join("prefs.json")),
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: None,
    })
    .await
    .expect("start runtime");

    handle.controller.register_driver(driver).await;
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Acp,
            workspace_path: Some(root.clone()),
            title: None,
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("create acp session");

    let sid = SessionId::new("acp-no-tree-1");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.session(&sid).is_some()),
    )
    .await;

    handle
        .cmd_tx
        .send(UiCommand::LoadSessionTree {
            session_id: sid.clone(),
        })
        .expect("load session tree");

    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::SessionTreeLoaded { .. })
    })
    .await
    {
        UiEvent::SessionTreeLoaded { session_id, tree } => {
            assert_eq!(session_id, sid);
            assert!(tree.roots.is_empty());
        }
        _ => unreachable!(),
    }

    let hist = HistoricalSessionEntry {
        id: SessionId::new("orig-acp-7"),
        harness: HarnessKind::Acp,
        workspace: root.clone(),
        title: "Remapped ACP".to_owned(),
        updated_at: Utc::now(),
        message_count: 1,
        storage_path: None,
        model_id: None,
        is_subagent: false,
    };
    handle
        .cmd_tx
        .send(UiCommand::ResumeHistoricalSession { entry: hist })
        .expect("resume remapped acp session");
    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::SessionResumed { .. })
    })
    .await
    {
        UiEvent::SessionResumed {
            requested_id,
            session_id,
        } => {
            assert_eq!(requested_id, SessionId::new("orig-acp-7"));
            assert_eq!(session_id, SessionId::new("remapped-orig-acp-7"));
        }
        _ => unreachable!(),
    }

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn concurrent_refresh_harnesses_during_slow_create_preserves_driver_and_shuts_down_cleanly() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct SlowCreateDriver {
        events: broadcast::Sender<HarnessEvent>,
        create_started: Arc<tokio::sync::Notify>,
        allow_finish: Arc<tokio::sync::Notify>,
        aborted_sessions: Arc<AtomicUsize>,
        created_flag: Arc<AtomicBool>,
    }

    #[async_trait]
    impl HarnessDriver for SlowCreateDriver {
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
                version: Some("slow-mock".to_owned()),
                binary_path: None,
                endpoint: None,
                message: None,
            })
        }

        async fn create_session(&self, req: CreateSessionRequest) -> CoreResult<SessionSummary> {
            self.create_started.notify_one();
            self.allow_finish.notified().await;
            self.created_flag.store(true, Ordering::SeqCst);
            Ok(SessionSummary {
                id: SessionId::new("slow-pi-session-1"),
                harness: HarnessKind::Pi,
                title: req.title.unwrap_or_else(|| "Slow Pi".to_owned()),
                workspace_path: req.workspace_path,
                git_branch: None,
                provider: None,
                model_id: None,
                thinking_level: ThinkingLevel::Medium,
                status: SessionStatus::Idle,
                message_count: 0,
                pending_message_count: 0,
                pending_approval_count: 0,
                context_budget: None,
                parent_session_id: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
                is_pinned: false,
                has_unread: false,
                approval_mode: ApprovalModePreset::Ask,
                supported_thinking_levels: Vec::new(),
            })
        }

        async fn list_sessions(
            &self,
            _: Option<&std::path::Path>,
        ) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }

        async fn load_session(&self, id: &SessionId) -> CoreResult<SessionSnapshot> {
            Err(CoreError::SessionNotFound(id.to_string()))
        }

        async fn send_prompt(&self, _: &SessionId, _: PromptRequest) -> CoreResult<()> {
            Ok(())
        }

        async fn abort(&self, _: &SessionId) -> CoreResult<()> {
            self.aborted_sessions.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        async fn respond_approval(&self, _: &SessionId, _: ApprovalDecision) -> CoreResult<()> {
            Ok(())
        }

        async fn set_model(&self, _: &SessionId, _: &str, _: &str) -> CoreResult<()> {
            Ok(())
        }

        async fn set_thinking_level(&self, _: &SessionId, _: ThinkingLevel) -> CoreResult<()> {
            Ok(())
        }

        async fn fork_session(&self, _: &SessionId, _: &str) -> CoreResult<SessionSummary> {
            Err(CoreError::Unsupported {
                harness: "pi".to_owned(),
                operation: "fork_session".to_owned(),
            })
        }

        async fn compact_session(&self, _: &SessionId, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }

        async fn get_session_tree(&self, _: &SessionId) -> CoreResult<SessionTree> {
            Ok(SessionTree::default())
        }

        fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
            self.events.subscribe()
        }
    }

    let root = std::env::temp_dir().join(format!("amazme-concurrent-refresh-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("create temp root");
    let (events, _) = broadcast::channel(16);
    let create_started = Arc::new(tokio::sync::Notify::new());
    let allow_finish = Arc::new(tokio::sync::Notify::new());
    let aborted_sessions = Arc::new(AtomicUsize::new(0));
    let created_flag = Arc::new(AtomicBool::new(false));
    let driver = Arc::new(SlowCreateDriver {
        events,
        create_started: Arc::clone(&create_started),
        allow_finish: Arc::clone(&allow_finish),
        aborted_sessions: Arc::clone(&aborted_sessions),
        created_flag: Arc::clone(&created_flag),
    });

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: PreferencesStore::with_path(root.join("prefs.json")),
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: None,
    })
    .await
    .expect("start runtime");

    handle.controller.register_driver(driver).await;

    // 1. Start a slow create_session so `in_flight_driver_kinds[Pi] == 1`.
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: Some("In-Flight Session".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("send create");
    tokio::time::timeout(Duration::from_secs(3), create_started.notified())
        .await
        .expect("create_session started");

    // 2. Trigger RefreshHarnesses concurrently while create_session is still in flight.
    handle
        .cmd_tx
        .send(UiCommand::RefreshHarnesses)
        .expect("refresh harnesses");
    // Give discovery a moment to run alongside the in-flight create.
    tokio::time::sleep(Duration::from_millis(50)).await;

    // 3. Unblock create_session and verify the session registers cleanly under its owning driver.
    allow_finish.notify_one();
    let sid = SessionId::new("slow-pi-session-1");
    recv_matching(
        &mut handle.ui_event_rx,
        |e| matches!(e, UiEvent::StateUpdated(s) if s.session(&sid).is_some()),
    )
    .await;
    assert!(created_flag.load(Ordering::SeqCst));

    // 4. Shutdown must invoke the owning driver's teardown on the created session.
    handle.controller.shutdown().await;
    assert!(
        aborted_sessions.load(Ordering::SeqCst) >= 1,
        "shutdown must cleanly close the session created across a concurrent RefreshHarnesses"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn create_session_that_emits_early_session_state_still_emits_session_created() {
    struct EarlyStatePiDriver {
        events: broadcast::Sender<HarnessEvent>,
    }

    #[async_trait]
    impl HarnessDriver for EarlyStatePiDriver {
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
                version: Some("early-pi".to_owned()),
                binary_path: None,
                endpoint: None,
                message: None,
            })
        }

        async fn create_session(&self, req: CreateSessionRequest) -> CoreResult<SessionSummary> {
            let now = Utc::now();
            let summary = SessionSummary {
                id: SessionId::new("pi-early-state-1"),
                harness: HarnessKind::Pi,
                title: req.title.unwrap_or_else(|| "Pi Early".to_owned()),
                workspace_path: req.workspace_path,
                git_branch: None,
                provider: req.provider,
                model_id: req.model_id,
                thinking_level: req.thinking_level.unwrap_or(ThinkingLevel::Medium),
                status: SessionStatus::Idle,
                message_count: 0,
                pending_message_count: 0,
                pending_approval_count: 0,
                context_budget: None,
                parent_session_id: req.parent_session_id,
                created_at: now,
                updated_at: now,
                is_pinned: false,
                has_unread: false,
                approval_mode: ApprovalModePreset::Ask,
                supported_thinking_levels: Vec::new(),
            };

            // Reproduce real `PiRpcDriver::spawn_pi_session` ordering: broadcast
            // `SessionStateChanged` BEFORE `create_session` returns `Ok(summary)`.
            let _ = self.events.send(HarnessEvent {
                session_id: summary.id.clone(),
                harness: HarnessKind::Pi,
                timestamp: now,
                kind: HarnessEventKind::SessionStateChanged(summary.clone()),
            });
            tokio::time::sleep(Duration::from_millis(25)).await;
            Ok(summary)
        }

        async fn list_sessions(&self, _: Option<&Path>) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }

        async fn load_session(&self, id: &SessionId) -> CoreResult<SessionSnapshot> {
            Err(CoreError::SessionNotFound(id.to_string()))
        }

        async fn send_prompt(&self, _: &SessionId, _: PromptRequest) -> CoreResult<()> {
            Ok(())
        }

        async fn abort(&self, _: &SessionId) -> CoreResult<()> {
            Ok(())
        }

        async fn respond_approval(&self, _: &SessionId, _: ApprovalDecision) -> CoreResult<()> {
            Ok(())
        }

        async fn set_model(&self, _: &SessionId, _: &str, _: &str) -> CoreResult<()> {
            Ok(())
        }

        async fn set_thinking_level(&self, _: &SessionId, _: ThinkingLevel) -> CoreResult<()> {
            Ok(())
        }

        async fn fork_session(&self, _: &SessionId, _: &str) -> CoreResult<SessionSummary> {
            Err(CoreError::Unsupported {
                harness: "pi".to_owned(),
                operation: "fork_session".to_owned(),
            })
        }

        async fn compact_session(&self, _: &SessionId, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }

        async fn get_session_tree(&self, _: &SessionId) -> CoreResult<SessionTree> {
            Ok(SessionTree::default())
        }

        fn subscribe(&self) -> broadcast::Receiver<HarnessEvent> {
            self.events.subscribe()
        }
    }

    let root = temp_dir_for_test("early-session-state");
    let (events, _) = broadcast::channel(16);
    let early_pi = Arc::new(EarlyStatePiDriver { events });
    let dsh = MockDriver::new(HarnessKind::DeepSeekHarness);

    let mut handle = AppRuntime::start(AppRuntimeConfig {
        preferences_store: PreferencesStore::with_path(root.join("prefs.json")),
        initial_workspace: Some(root.clone()),
        auto_discover: false,
        start_bridge: false,
        pi_agent_dir: Some(root.join("pi-agent")),
    })
    .await
    .expect("start runtime");

    handle.controller.register_driver(early_pi).await;
    handle.controller.register_driver(dsh).await;

    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::Pi,
            workspace_path: Some(root.clone()),
            title: Some("Pi Early".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("send create pi");

    let expected_pi_sid = SessionId::new("pi-early-state-1");
    let mut saw_early_harness_event = false;
    let mut saw_state_updated = false;
    let mut saw_session_created = false;

    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(ev) = handle.ui_event_rx.recv().await {
            match ev {
                UiEvent::HarnessEventReceived(he)
                    if he.session_id == expected_pi_sid
                        && matches!(he.kind, HarnessEventKind::SessionStateChanged(_)) =>
                {
                    saw_early_harness_event = true;
                }
                UiEvent::StateUpdated(state) if state.session(&expected_pi_sid).is_some() => {
                    saw_state_updated = true;
                }
                UiEvent::SessionCreated {
                    harness,
                    session_id,
                } if harness == HarnessKind::Pi && session_id == expected_pi_sid => {
                    saw_session_created = true;
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("timed out waiting for UiEvent::SessionCreated");

    assert!(
        saw_early_harness_event,
        "expected early HarnessEventReceived(SessionStateChanged) before SessionCreated"
    );
    assert!(
        saw_state_updated,
        "expected StateUpdated for new Pi session"
    );
    assert!(
        saw_session_created,
        "expected explicit UiEvent::SessionCreated even after early SessionStateChanged"
    );

    // Creating a second session (DSH) right after also emits explicit UiEvent::SessionCreated.
    handle
        .cmd_tx
        .send(UiCommand::CreateSession {
            harness: HarnessKind::DeepSeekHarness,
            workspace_path: Some(root.clone()),
            title: Some("DSH Next".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: None,
        })
        .expect("send create dsh");

    match recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(
            e,
            UiEvent::SessionCreated {
                harness: HarnessKind::DeepSeekHarness,
                ..
            }
        )
    })
    .await
    {
        UiEvent::SessionCreated {
            harness,
            session_id,
        } => {
            assert_eq!(harness, HarnessKind::DeepSeekHarness);
            assert!(session_id.as_str().starts_with("deepseek-harness-"));
        }
        _ => unreachable!(),
    }

    handle.controller.shutdown().await;
    let _ = std::fs::remove_dir_all(&root);
}
