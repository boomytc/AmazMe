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
    ApprovalDecision, ApprovalKind, ApprovalOutcome, ApprovalRequest, BridgeAction, ContextBudget,
    CoreResult, CreateSessionRequest, DesktopContext, HarnessCapabilities, HarnessDriver,
    HarnessEvent, HarnessEventKind, HarnessKind, HarnessStatus, Preferences, PreferencesStore,
    PromptMode, PromptRequest, SandboxAuditInfo, SandboxEnforcement, SessionId, SessionSnapshot,
    SessionStatus, SessionSummary, SessionTree, SessionTreeNode, TextSelectionRange,
    ThemePreference, ThinkingLevel, ToolCallState, ToolCallStatus, ToolKind, WorkspaceEntry,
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
                .unwrap_or_else(|| format!("{} Mock Session", self.kind.display_name())),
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
            },
            entries: Vec::new(),
            active_leaf_id: None,
        })
    }

    async fn send_prompt(&self, session_id: &SessionId, request: PromptRequest) -> CoreResult<()> {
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
fn native_menus_include_standard_macos_sections() {
    let menus = build_app_menus();
    let names: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(names, vec!["AmazMe", "File", "Edit", "View"]);
    assert!(menus[2].items.len() >= 6); // Undo/Redo + separator + Cut/Copy/Paste/Select All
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

    // H5: Persist layout width & inspector visibility updates.
    handle
        .cmd_tx
        .send(UiCommand::UpdateLayout {
            sidebar_width: 315.0,
            inspector_width: 440.0,
            inspector_visible: false,
        })
        .expect("send update layout");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let saved_layout = store.load().expect("reload layout prefs");
    assert_eq!(saved_layout.sidebar_width, 315.0);
    assert_eq!(saved_layout.inspector_width, 440.0);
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
            path: PathBuf::from("src/hello.rs"),
            line: Some(2),
        })
        .expect("read file");
    let preview_ev = recv_matching(&mut handle.ui_event_rx, |e| {
        matches!(e, UiEvent::FilePreviewLoaded(_))
    })
    .await;
    match preview_ev {
        UiEvent::FilePreviewLoaded(preview) => {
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
