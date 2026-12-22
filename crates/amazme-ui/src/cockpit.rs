//! Top-level GPUI desktop view (`CockpitView`) assembling TitleBar, 3-pane Resizable Layout,
//! Conversation + IME Composer, 4-in-1 Inspector, StatusBar, `⌘K` Command Palette, and shortcuts.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    AppState, ApprovalDecision, ApprovalKind, ApprovalOutcome, BridgeAction,
    DEFAULT_INSPECTOR_WIDTH, DEFAULT_SIDEBAR_WIDTH, DiffFile as CoreDiffFile, HarnessCapabilities,
    HarnessEventKind, HarnessKind, MAX_INSPECTOR_WIDTH, MAX_SIDEBAR_WIDTH, MIN_INSPECTOR_WIDTH,
    MIN_SIDEBAR_WIDTH, NoticeLevel, Preferences, PromptMode, PromptRequest, SessionId,
    SessionStatus, ThinkingLevel, WorkspaceEntry, parse_unified_diff,
};
use gpui_kit::component::{
    ResizablePanelEvent, ResizableState,
    command::CommandState,
    diff::{DiffFile as KitDiffFile, DiffMode, DiffState},
    h_resizable,
    input::{InputEvent, InputState, TextareaState},
    resizable_panel,
    status_bar::StatusBar,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{
    FilePreview, InspectorTab, ModelOption, ToastLevel, ToastNotification, UiCommand,
    UiCommandSender, UiEvent,
};
use crate::composer::{ComposerHandlers, ComposerProps, next_thinking_level, render_composer};
use crate::conversation::{ConversationHandlers, ConversationProps, render_conversation};
use crate::inspector::{
    DiffTabSurface, InspectorHandlers, InspectorProps, render_inspector, synthesize_unified_patch,
};
use crate::palette::{PaletteAction, build_palette_commands, render_command_palette};
use crate::sidebar::{SidebarHandlers, SidebarProps, render_sidebar};
use crate::terminal::{TerminalBridgeEnv, TerminalPaneView};
use crate::theme::{palette, set_theme_mode, toggle_theme};
use crate::titlebar::{TitlebarHandlers, TitlebarProps, render_titlebar};

actions!(
    amazme_ui,
    [
        TogglePalette,
        ToggleSidebar,
        ToggleInspector,
        FocusTerminal,
        NewSession,
        ToggleTheme,
        DismissOrAbort,
        ApproveTopPending,
        DenyTopPending,
    ]
);

/// Register all global AmazMe cockpit keyboard shortcuts on the GPUI `App`.
pub fn bind_cockpit_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-k", TogglePalette, Some("Cockpit")),
        KeyBinding::new("cmd-b", ToggleSidebar, Some("Cockpit")),
        KeyBinding::new("cmd-i", ToggleInspector, Some("Cockpit")),
        KeyBinding::new("cmd-j", FocusTerminal, Some("Cockpit")),
        KeyBinding::new("cmd-n", NewSession, Some("Cockpit")),
        KeyBinding::new("cmd-shift-t", ToggleTheme, Some("Cockpit")),
        // Scope Escape so focused embedded PTY terminals receive raw 0x1b.
        KeyBinding::new("escape", DismissOrAbort, Some("Cockpit && !Terminal")),
        // Scope quick approval keys strictly to the Approvals panel when not typing in an Input.
        KeyBinding::new("cmd-enter", ApproveTopPending, Some("Approvals && !Input")),
        KeyBinding::new("cmd-backspace", DenyTopPending, Some("Approvals && !Input")),
    ]);
}

/// Top-level native GPUI cockpit view driven by `AppState` and bidirectional `UiCommand`/`UiEvent`.
pub struct CockpitView {
    focus_handle: FocusHandle,
    approvals_focus_handle: FocusHandle,
    state: AppState,
    cmd_tx: UiCommandSender,

    // Layout & navigation state
    sidebar_visible: bool,
    sidebar_width: f32,
    inspector_visible: bool,
    inspector_width: f32,
    inspector_tab: InspectorTab,
    palette_open: bool,
    adding_workspace: bool,
    selected_new_harness: HarnessKind,

    // Composer & input entities
    composer_state: Entity<TextareaState>,
    workspace_input: Entity<InputState>,
    approval_reply_input: Entity<InputState>,
    command_state: Entity<CommandState>,
    resizable_state: Entity<ResizableState>,
    resizable_sub: Option<Subscription>,
    terminal_view: Entity<TerminalPaneView>,
    timeline_scroll_handle: ScrollHandle,
    preview_scroll_handle: ScrollHandle,

    // Prompt & inspector local state
    prompt_mode: PromptMode,
    pending_initial_prompt: Option<PromptRequest>,
    attach_desktop_context: bool,
    session_models: HashMap<SessionId, Vec<ModelOption>>,

    // Diff & file preview state
    workspace_diffs: Vec<CoreDiffFile>,
    selected_diff_path: Option<String>,
    diff_surface: DiffTabSurface,
    diff_state: Entity<DiffState>,
    file_preview: Option<FilePreview>,

    // Per-card disclosure toggles
    expanded_tools: HashSet<String>,
    expanded_thinking: HashSet<String>,
    expanded_sandboxes: HashSet<String>,

    // Transient toast displayed in StatusBar
    active_toast: Option<ToastNotification>,

    _subscriptions: Vec<Subscription>,
}

impl CockpitView {
    /// Construct a new [`CockpitView`] wired to an initial [`AppState`], [`UiCommandSender`],
    /// and optional loopback [`TerminalBridgeEnv`] (injected directly into the initial PTY shell).
    pub fn new(
        window: &mut Window,
        initial_state: AppState,
        cmd_tx: UiCommandSender,
        bridge_env: Option<TerminalBridgeEnv>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let approvals_focus_handle = cx.focus_handle();

        let composer_state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask Pi, DeepSeek Harness, or ACP… (Enter sends, Shift+Enter newline)")
                .auto_grow(2, 7)
                .soft_wrap(true)
                .submit_on_enter(true)
        });

        let workspace_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/workspace"));

        let approval_reply_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Reply or deny reason…"));

        let command_state = cx.new(|cx| CommandState::new(window, cx));
        let resizable_state = cx.new(|_| ResizableState::default());
        let diff_state = cx.new(|cx| DiffState::new(Vec::<KitDiffFile>::new(), cx));

        let initial_cwd = initial_state
            .active_workspace()
            .map(|w| w.path.clone())
            .or_else(|| initial_state.desktop_context.active_workspace.clone());
        let terminal_view = cx.new(|cx| TerminalPaneView::new(initial_cwd, bridge_env, cx));

        let selected_new_harness = initial_state
            .discovered_harnesses
            .iter()
            .find(|h| h.available)
            .map(|h| h.kind.clone())
            .unwrap_or(HarnessKind::Pi);

        let composer_sub = cx.subscribe_in(
            &composer_state,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    this.submit_prompt(window, cx);
                }
            },
        );

        let workspace_sub = cx.subscribe_in(
            &workspace_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.submit_workspace_input(window, cx);
                }
            },
        );

        let mut view = Self {
            focus_handle,
            approvals_focus_handle,
            state: initial_state,
            cmd_tx,
            sidebar_visible: true,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            inspector_visible: true,
            inspector_width: DEFAULT_INSPECTOR_WIDTH,
            inspector_tab: InspectorTab::DiffFiles,
            palette_open: false,
            adding_workspace: false,
            selected_new_harness,
            composer_state,
            workspace_input,
            approval_reply_input,
            command_state,
            resizable_state,
            resizable_sub: None,
            terminal_view,
            timeline_scroll_handle: ScrollHandle::new(),
            preview_scroll_handle: ScrollHandle::new(),
            prompt_mode: PromptMode::Normal,
            pending_initial_prompt: None,
            attach_desktop_context: false,
            session_models: HashMap::new(),
            workspace_diffs: Vec::new(),
            selected_diff_path: None,
            diff_surface: DiffTabSurface::DiffView,
            diff_state,
            file_preview: None,
            expanded_tools: HashSet::new(),
            expanded_thinking: HashSet::new(),
            expanded_sandboxes: HashSet::new(),
            active_toast: None,
            _subscriptions: vec![composer_sub, workspace_sub],
        };
        view.attach_resizable_subscription(cx);
        view.sync_diff_state(cx);
        view
    }

    /// Apply persisted layout and harness preferences onto the cockpit view.
    pub fn apply_preferences(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        let sanitized = prefs.clone().sanitized();
        self.sidebar_width = sanitized.sidebar_width;
        self.inspector_width = sanitized.inspector_width;
        self.inspector_visible = sanitized.inspector_visible;
        if let Some(default_harness) = sanitized.default_harness {
            self.selected_new_harness = default_harness;
        }
        self.rebuild_resizable_state(cx);
        cx.notify();
    }

    fn attach_resizable_subscription(&mut self, cx: &mut Context<Self>) {
        let state_entity = self.resizable_state.clone();
        let sub = cx.subscribe(
            &state_entity,
            |this, state, event: &ResizablePanelEvent, cx| {
                if matches!(event, ResizablePanelEvent::Resized) {
                    let sizes = state.read(cx).sizes().clone();
                    let mut changed = false;
                    if this.sidebar_visible
                        && sizes.len() >= 2
                        && let Some(&w) = sizes.first()
                    {
                        let clamped = f32::from(w).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
                        if (clamped - this.sidebar_width).abs() > 1.0 {
                            this.sidebar_width = clamped;
                            changed = true;
                        }
                    }
                    if this.inspector_visible
                        && let Some(&w) = sizes.last()
                        && sizes.len() >= 2
                    {
                        let clamped = f32::from(w).clamp(MIN_INSPECTOR_WIDTH, MAX_INSPECTOR_WIDTH);
                        if (clamped - this.inspector_width).abs() > 1.0 {
                            this.inspector_width = clamped;
                            changed = true;
                        }
                    }
                    if changed {
                        this.persist_layout();
                    }
                }
            },
        );
        self.resizable_sub = Some(sub);
    }

    fn rebuild_resizable_state(&mut self, cx: &mut Context<Self>) {
        self.resizable_state = cx.new(|_| ResizableState::default());
        self.attach_resizable_subscription(cx);
    }

    fn persist_layout(&self) {
        self.send_cmd(UiCommand::UpdateLayout {
            sidebar_width: self.sidebar_width,
            inspector_width: self.inspector_width,
            inspector_visible: self.inspector_visible,
        });
    }

    fn set_sidebar_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.sidebar_visible != visible {
            self.sidebar_visible = visible;
            self.rebuild_resizable_state(cx);
        }
    }

    fn set_inspector_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.inspector_visible != visible {
            self.inspector_visible = visible;
            self.rebuild_resizable_state(cx);
            self.persist_layout();
        }
    }

    fn is_timeline_near_bottom(&self) -> bool {
        let max_y = f32::from(self.timeline_scroll_handle.max_offset().y);
        if max_y <= 1.0 {
            return true;
        }
        let cur_y = f32::from(self.timeline_scroll_handle.offset().y);
        // `offset().y` is negative as user scrolls down toward `-max_y`.
        (max_y + cur_y) <= 48.0
    }

    fn active_session_capabilities(&self) -> HarnessCapabilities {
        let Some(session) = self.state.active_session() else {
            return HarnessCapabilities::default();
        };
        if let Some(found) = self
            .state
            .discovered_harnesses
            .iter()
            .find(|h| h.kind == session.summary.harness)
        {
            return found.capabilities;
        }
        match session.summary.harness {
            HarnessKind::Pi => HarnessCapabilities {
                supports_fork: true,
                supports_tree: true,
                supports_steer: true,
                supports_follow_up: true,
                supports_thinking_level: true,
                supports_approval: true,
                supports_compaction: true,
                supports_bash: true,
            },
            HarnessKind::DeepSeekHarness => HarnessCapabilities {
                supports_thinking_level: true,
                supports_approval: true,
                ..HarnessCapabilities::default()
            },
            _ => HarnessCapabilities {
                supports_approval: true,
                ..HarnessCapabilities::default()
            },
        }
    }

    /// Push a [`UiEvent`] from `amazme-app` into the cockpit view and trigger a GPUI re-render.
    pub fn apply_ui_event(&mut self, event: UiEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            UiEvent::StateUpdated(next_state) => {
                let prev_active_sid = self.state.active_session_id.clone();
                let prev_session_diffs = self
                    .state
                    .active_session()
                    .map(|s| s.diffs.clone())
                    .unwrap_or_default();
                let prev_entry_count = self
                    .state
                    .active_session()
                    .map(|s| s.entries.len())
                    .unwrap_or(0);
                let stick = self.is_timeline_near_bottom();

                self.state = *next_state;

                // Keep `selected_new_harness` aligned with discovered available harnesses so
                // `⌘N` / "Start & Send" never gets stuck on an uninstalled default harness.
                if !self.state.discovered_harnesses.is_empty()
                    && !self
                        .state
                        .discovered_harnesses
                        .iter()
                        .any(|h| h.available && h.kind == self.selected_new_harness)
                {
                    let ws_default = self
                        .state
                        .active_workspace()
                        .and_then(|w| w.default_harness.clone())
                        .filter(|kind| {
                            self.state
                                .discovered_harnesses
                                .iter()
                                .any(|h| h.available && &h.kind == kind)
                        });
                    if let Some(best) = ws_default.or_else(|| {
                        self.state
                            .discovered_harnesses
                            .iter()
                            .find(|h| h.available)
                            .map(|h| h.kind.clone())
                    }) {
                        self.selected_new_harness = best;
                    }
                }

                // Sync terminal CWD and active session ID unconditionally (both setters are
                // idempotent) so optimistic local UI updates never mask authoritative state.
                let new_workspace = self
                    .state
                    .active_workspace()
                    .map(|w| w.path.clone())
                    .or_else(|| self.state.desktop_context.active_workspace.clone());
                let active_sid_str = self
                    .state
                    .active_session_id
                    .as_ref()
                    .map(|id| id.as_str().to_owned());
                self.terminal_view.update(cx, |term, cx| {
                    term.set_workspace_cwd(new_workspace, cx);
                    term.set_active_session_id(active_sid_str);
                });

                // H2: Auto-dispatch queued "Start & Send" prompt as soon as the new session is ready.
                if let Some(sid) = self.state.active_session_id.clone()
                    && let Some(queued_prompt) = self.pending_initial_prompt.take()
                {
                    self.send_cmd(UiCommand::SendPrompt {
                        session_id: sid,
                        request: queued_prompt,
                    });
                }

                // H3: Only re-parse DiffState if active session or its inline diffs actually changed.
                let next_session_diffs = self
                    .state
                    .active_session()
                    .map(|s| s.diffs.clone())
                    .unwrap_or_default();
                if self.workspace_diffs.is_empty()
                    && (self.state.active_session_id != prev_active_sid
                        || next_session_diffs != prev_session_diffs)
                {
                    self.sync_diff_state(cx);
                }

                // M6: Keep timeline scrolled to bottom on new entries when user hasn't scrolled up.
                let next_entry_count = self
                    .state
                    .active_session()
                    .map(|s| s.entries.len())
                    .unwrap_or(0);
                if stick && next_entry_count > prev_entry_count {
                    self.timeline_scroll_handle.scroll_to_bottom();
                }
            }
            UiEvent::HarnessEventReceived(ev) => {
                let affects_diff = matches!(
                    ev.kind,
                    HarnessEventKind::DiffUpdated(_)
                        | HarnessEventKind::ToolCallFinished(amazme_core::ToolCallState {
                            diff: Some(_),
                            ..
                        })
                );
                let affects_timeline = matches!(
                    ev.kind,
                    HarnessEventKind::TimelineAppended(_)
                        | HarnessEventKind::TextDelta { .. }
                        | HarnessEventKind::ThinkingDelta { .. }
                        | HarnessEventKind::ToolCallStarted(_)
                        | HarnessEventKind::ToolCallFinished(_)
                        | HarnessEventKind::ApprovalRequested(_)
                        | HarnessEventKind::CompactionFinished { .. }
                );
                let stick = affects_timeline && self.is_timeline_near_bottom();
                let is_active = self.state.active_session_id.as_ref() == Some(&ev.session_id);

                self.state.apply_harness_event(*ev);

                // H3: Never re-parse DiffState during TextDelta / ThinkingDelta / ToolCallOutputDelta.
                if affects_diff && is_active {
                    self.sync_diff_state(cx);
                }
                if stick && is_active {
                    self.timeline_scroll_handle.scroll_to_bottom();
                }
            }
            UiEvent::BridgeActionReceived(action) => {
                self.handle_bridge_action(action, window, cx);
            }
            UiEvent::GitDiffLoaded {
                workspace_path: _,
                files,
            } => {
                self.workspace_diffs = files;
                if self.selected_diff_path.is_none()
                    || !self
                        .workspace_diffs
                        .iter()
                        .any(|f| Some(f.path.as_str()) == self.selected_diff_path.as_deref())
                {
                    self.selected_diff_path = self.workspace_diffs.first().map(|f| f.path.clone());
                }
                self.sync_diff_state(cx);
                if let Some(ref sel) = self.selected_diff_path {
                    self.diff_state.update(cx, |ds, cx| {
                        ds.scroll_to_file(sel, cx);
                    });
                }
            }
            UiEvent::FilePreviewLoaded(preview) => {
                // H4: Runtime already updated state_store (`active_file` + `open_files`) and synced bridge.
                self.state.desktop_context.active_file = Some(preview.path.clone());
                if !self
                    .state
                    .desktop_context
                    .open_files
                    .contains(&preview.path)
                {
                    self.state
                        .desktop_context
                        .open_files
                        .push(preview.path.clone());
                }
                let scroll_line = preview.line;
                self.file_preview = Some(preview);
                self.set_inspector_visible(true, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::FilePreview;
                // M6: Scroll preview viewport directly to the target line using GPUI child bounds.
                if let Some(ln) = scroll_line {
                    let target_idx = (ln as usize).saturating_sub(4);
                    self.preview_scroll_handle.scroll_to_top_of_item(target_idx);
                } else {
                    self.preview_scroll_handle.set_offset(point(px(0.), px(0.)));
                }
            }
            UiEvent::SessionTreeLoaded { session_id, tree } => {
                if let Some(session) = self.state.session_mut(&session_id) {
                    session.session_tree = Some(tree);
                }
            }
            UiEvent::AvailableModelsLoaded { session_id, models } => {
                if !models.is_empty()
                    && let Some(sid) = session_id.or_else(|| self.state.active_session_id.clone())
                {
                    self.session_models.insert(sid, models);
                }
            }
            UiEvent::SessionCreationFailed { .. } => {
                // H2: Restore queued "Start & Send" draft only when session creation itself fails.
                if let Some(queued) = self.pending_initial_prompt.take() {
                    let restore_text = queued.message;
                    self.composer_state.update(cx, |input, cx| {
                        input.set_value(&restore_text, window, cx);
                    });
                }
            }
            UiEvent::ToastNotification(toast) => {
                self.active_toast = Some(toast);
            }
            UiEvent::ThemeChanged(mode) => {
                set_theme_mode(mode, cx);
            }
        }
        cx.notify();
    }

    fn send_cmd(&self, cmd: UiCommand) {
        if let Err(err) = self.cmd_tx.send(cmd) {
            tracing::debug!(?err, "UI command channel closed");
        }
    }

    fn current_diff_files(&self) -> Vec<CoreDiffFile> {
        if !self.workspace_diffs.is_empty() {
            return self.workspace_diffs.clone();
        }
        self.state
            .active_session()
            .map(|s| s.diffs.clone())
            .unwrap_or_default()
    }

    fn sync_diff_state(&mut self, cx: &mut Context<Self>) {
        let files = self.current_diff_files();
        let patch = synthesize_unified_patch(&files);
        let parsed = if patch.trim().is_empty() {
            Vec::new()
        } else {
            KitDiffFile::parse(&patch).unwrap_or_default()
        };
        self.diff_state.update(cx, |diff_state, cx| {
            diff_state.set_files(parsed, cx);
        });
    }

    fn handle_bridge_action(
        &mut self,
        action: BridgeAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            BridgeAction::OpenFile { path, line, .. } => {
                self.set_inspector_visible(true, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::FilePreview;
                // Only update `active_file` after runtime validates containment (`FilePreviewLoaded`).
                self.send_cmd(UiCommand::ReadWorkspaceFile { path, line });
            }
            BridgeAction::ShowDiff { path, patch } => {
                self.set_inspector_visible(true, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::DiffView;
                if let Some(patch_text) = patch {
                    let parsed = parse_unified_diff(&patch_text);
                    if !parsed.is_empty() {
                        self.workspace_diffs = parsed;
                        self.sync_diff_state(cx);
                    }
                } else {
                    // M6: Refresh workspace git diff when showing diff without an explicit patch.
                    let workspace_path = self.state.active_workspace().map(|w| w.path.clone());
                    self.send_cmd(UiCommand::RefreshGitDiff { workspace_path });
                }
                if let Some(p) = path {
                    let s = p.display().to_string();
                    self.selected_diff_path = Some(s.clone());
                    self.diff_state.update(cx, |state, cx| {
                        state.scroll_to_file(&s, cx);
                    });
                }
            }
            BridgeAction::FocusSession { session_id } => {
                self.select_session_local(session_id, cx);
            }
            BridgeAction::Notify { level, title, body } => {
                let toast_level = match level {
                    NoticeLevel::Info => ToastLevel::Info,
                    NoticeLevel::Warning => ToastLevel::Warning,
                    NoticeLevel::Error => ToastLevel::Error,
                };
                self.active_toast = Some(ToastNotification {
                    id: format!("bridge-{}", chrono::Utc::now().timestamp_millis()),
                    level: toast_level,
                    title,
                    body: if body.is_empty() { None } else { Some(body) },
                });
            }
            BridgeAction::SendPrompt {
                session_id,
                message,
                mode,
            } => {
                if let Some(sid) = session_id.or_else(|| self.state.active_session_id.clone()) {
                    self.send_cmd(UiCommand::SendPrompt {
                        session_id: sid,
                        request: PromptRequest {
                            message,
                            mode,
                            attachments: Vec::new(),
                            desktop_context: None,
                        },
                    });
                }
            }
            BridgeAction::Status | BridgeAction::GetContext | BridgeAction::ListSessions => {}
        }
    }

    fn select_session_local(&mut self, session_id: SessionId, cx: &mut Context<Self>) {
        self.state.select_session(&session_id);
        let active_sid_str = self
            .state
            .active_session_id
            .as_ref()
            .map(|id| id.as_str().to_owned());
        self.terminal_view.update(cx, |term, _| {
            term.set_active_session_id(active_sid_str);
        });
        self.send_cmd(UiCommand::SelectSession { session_id });
        self.sync_diff_state(cx);
    }

    fn create_session(&mut self, harness: HarnessKind, cx: &mut Context<Self>) {
        self.selected_new_harness = harness.clone();
        let workspace_path = self
            .state
            .active_workspace()
            .map(|w| w.path.clone())
            .or_else(|| self.state.desktop_context.active_workspace.clone());
        // H8: Always let each newly spawned harness use its own default/detected model.
        self.send_cmd(UiCommand::CreateSession {
            harness,
            workspace_path,
            title: None,
            provider: None,
            model_id: None,
        });
        cx.notify();
    }

    fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.composer_state.read(cx).value().to_string();
        let text = raw.trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.composer_state.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });

        let desktop_context =
            if self.attach_desktop_context && self.state.desktop_context.active_file.is_some() {
                Some(self.state.desktop_context.clone())
            } else {
                None
            };

        let Some(session_id) = self.state.active_session_id.clone() else {
            // H2: Queue the prompt and auto-dispatch it as soon as the newly created session is ready.
            self.pending_initial_prompt = Some(PromptRequest {
                message: text,
                mode: PromptMode::Normal,
                attachments: Vec::new(),
                desktop_context,
            });
            self.create_session(self.selected_new_harness.clone(), cx);
            self.active_toast = Some(ToastNotification {
                id: "auto-session".to_owned(),
                level: ToastLevel::Info,
                title: format!(
                    "Starting {} session & queueing prompt…",
                    self.selected_new_harness.display_name()
                ),
                body: None,
            });
            cx.notify();
            return;
        };

        let is_streaming = self
            .state
            .active_session()
            .is_some_and(|s| s.summary.status == SessionStatus::Streaming);
        let caps = self.active_session_capabilities();
        let mode = if is_streaming {
            match self.prompt_mode {
                PromptMode::FollowUp if caps.supports_follow_up => PromptMode::FollowUp,
                PromptMode::Steer if caps.supports_steer => PromptMode::Steer,
                _ if caps.supports_steer => PromptMode::Steer,
                _ if caps.supports_follow_up => PromptMode::FollowUp,
                _ => PromptMode::Normal,
            }
        } else {
            PromptMode::Normal
        };

        self.send_cmd(UiCommand::SendPrompt {
            session_id,
            request: PromptRequest {
                message: text,
                mode,
                attachments: Vec::new(),
                desktop_context,
            },
        });
        cx.notify();
    }

    fn submit_workspace_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.workspace_input.read(cx).value().to_string();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.adding_workspace = false;
            cx.notify();
            return;
        }
        let path = PathBuf::from(trimmed);
        self.workspace_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.adding_workspace = false;
        self.state.add_workspace(WorkspaceEntry::from_path(&path));
        self.send_cmd(UiCommand::AddWorkspace { path });
        cx.notify();
    }

    fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        match action {
            PaletteAction::CreateSession(kind) => self.create_session(kind, cx),
            PaletteAction::SelectSession(session_id) => {
                self.select_session_local(session_id, cx);
            }
            PaletteAction::ToggleTheme => {
                let mode = toggle_theme(cx);
                self.send_cmd(UiCommand::ToggleTheme { mode });
            }
            PaletteAction::ToggleSidebar => {
                self.set_sidebar_visible(!self.sidebar_visible, cx);
            }
            PaletteAction::ToggleInspector => {
                self.set_inspector_visible(!self.inspector_visible, cx);
            }
            PaletteAction::OpenInspectorTab(tab) => {
                self.set_inspector_visible(true, cx);
                self.inspector_tab = tab;
                if tab == InspectorTab::Terminal {
                    let handle = self.terminal_view.read(cx).focus_handle(cx);
                    window.focus(&handle, cx);
                } else if tab == InspectorTab::Approvals {
                    window.focus(&self.approvals_focus_handle, cx);
                }
            }
            PaletteAction::CompactActiveSession => {
                if self.active_session_capabilities().supports_compaction
                    && let Some(session_id) = self.state.active_session_id.clone()
                {
                    self.send_cmd(UiCommand::CompactSession {
                        session_id,
                        instructions: None,
                    });
                }
            }
            PaletteAction::AbortActiveSession => {
                if let Some(session_id) = self.state.active_session_id.clone() {
                    self.send_cmd(UiCommand::AbortSession { session_id });
                }
            }
            PaletteAction::RefreshGitDiff => {
                let workspace_path = self.state.active_workspace().map(|w| w.path.clone());
                self.send_cmd(UiCommand::RefreshGitDiff { workspace_path });
            }
            PaletteAction::RefreshHarnesses => {
                self.send_cmd(UiCommand::RefreshHarnesses);
            }
        }
        cx.notify();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.command_state.update(cx, |cmd, cx| {
            cmd.set_query("", window, cx);
        });
        let cmd_state = self.command_state.clone();
        cmd_state.update(cx, |cmd, cx| {
            cmd.focus(window, cx);
        });
        cx.notify();
    }

    fn resolve_top_pending(&mut self, approve: bool, cx: &mut Context<Self>) {
        let Some(first) = self.state.approval_inbox.items().first().cloned() else {
            return;
        };
        let is_select_or_input = matches!(
            first.request.kind,
            ApprovalKind::ExtensionSelect | ApprovalKind::ExtensionInput
        );
        if approve && is_select_or_input {
            // M11: Never blindly approve select/input prompts via quick-approve shortcut.
            return;
        }
        let outcome = if approve {
            ApprovalOutcome::ApproveOnce
        } else if is_select_or_input {
            ApprovalOutcome::Cancel
        } else {
            ApprovalOutcome::Deny { reason: None }
        };
        let decision = ApprovalDecision {
            request_id: first.request.id.clone(),
            outcome,
        };
        self.state
            .resolve_approval(&decision.request_id, decision.outcome.clone());
        self.send_cmd(UiCommand::ResolveApproval {
            session_id: first.request.session_id,
            decision,
        });
        cx.notify();
    }
}

impl Focusable for CockpitView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CockpitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let active_session = self.state.active_session();
        let workspace_name = self
            .state
            .active_workspace()
            .map(|w| w.name.as_str())
            .unwrap_or("AmazMe");
        let pending_approvals_count = self.state.approval_inbox.count();

        let entity = cx.entity();

        // Titlebar handlers
        let titlebar_el = render_titlebar(
            TitlebarProps {
                workspace_name,
                session_title: active_session.map(|s| s.summary.title.as_str()),
                harness: active_session.map(|s| &s.summary.harness),
                session_status: active_session.map(|s| s.summary.status),
                pending_approvals: pending_approvals_count,
                sidebar_visible: self.sidebar_visible,
                inspector_visible: self.inspector_visible,
                is_dark: p.is_dark,
            },
            &p,
            TitlebarHandlers {
                on_toggle_sidebar: {
                    let e = entity.clone();
                    Box::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.set_sidebar_visible(!this.sidebar_visible, cx);
                            cx.notify();
                        });
                    })
                },
                on_toggle_inspector: {
                    let e = entity.clone();
                    Box::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.set_inspector_visible(!this.inspector_visible, cx);
                            cx.notify();
                        });
                    })
                },
                on_open_approvals: {
                    let e = entity.clone();
                    Box::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.set_inspector_visible(true, cx);
                            this.inspector_tab = InspectorTab::Approvals;
                            window.focus(&this.approvals_focus_handle, cx);
                            cx.notify();
                        });
                    })
                },
                on_open_palette: {
                    let e = entity.clone();
                    Box::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_palette(window, cx);
                        });
                    })
                },
                on_toggle_theme: {
                    let e = entity.clone();
                    Box::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            let mode = toggle_theme(cx);
                            this.send_cmd(UiCommand::ToggleTheme { mode });
                            cx.notify();
                        });
                    })
                },
            },
        );

        // Sidebar
        let sidebar_el = if self.sidebar_visible {
            Some(render_sidebar(
                SidebarProps {
                    workspaces: &self.state.workspaces,
                    active_workspace_id: self.state.active_workspace_id.as_deref(),
                    adding_workspace: self.adding_workspace,
                    workspace_input: &self.workspace_input,
                    selected_new_harness: &self.selected_new_harness,
                    sessions: &self.state.sessions,
                    active_session_id: self.state.active_session_id.as_ref(),
                    discovered_harnesses: &self.state.discovered_harnesses,
                },
                &p,
                SidebarHandlers {
                    on_select_workspace: {
                        let e = entity.clone();
                        Rc::new(move |path, _, cx| {
                            e.update(cx, |this, cx| {
                                if let Some((ws_id, ws_default_harness)) = this
                                    .state
                                    .workspaces
                                    .iter()
                                    .find(|w| w.path == path)
                                    .map(|w| (w.id.clone(), w.default_harness.clone()))
                                {
                                    this.state.select_workspace(&ws_id);
                                    if let Some(default_h) = ws_default_harness {
                                        this.selected_new_harness = default_h;
                                    }
                                }
                                this.terminal_view.update(cx, |term, cx| {
                                    term.set_workspace_cwd(Some(path.clone()), cx);
                                });
                                // `AppRuntime::handle_select_workspace` triggers Git diff refresh.
                                this.send_cmd(UiCommand::SelectWorkspace { path });
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_add_workspace: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| {
                                this.adding_workspace = !this.adding_workspace;
                                if this.adding_workspace {
                                    this.workspace_input.update(cx, |input, cx| {
                                        input.focus(window, cx);
                                    });
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_submit_workspace: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| {
                                this.submit_workspace_input(window, cx);
                            });
                        })
                    },
                    on_pick_new_harness: {
                        let e = entity.clone();
                        Rc::new(move |kind, _, cx| {
                            e.update(cx, |this, cx| {
                                this.selected_new_harness = kind;
                                cx.notify();
                            });
                        })
                    },
                    on_create_session: {
                        let e = entity.clone();
                        Rc::new(move |kind, _, cx| {
                            e.update(cx, |this, cx| {
                                this.create_session(kind, cx);
                            });
                        })
                    },
                    on_select_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.select_session_local(session_id, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_close_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.session_models.remove(&session_id);
                                this.state.remove_session(&session_id);
                                this.send_cmd(UiCommand::CloseSession { session_id });
                                this.sync_diff_state(cx);
                                cx.notify();
                            });
                        })
                    },
                    on_refresh_harnesses: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.send_cmd(UiCommand::RefreshHarnesses);
                                cx.notify();
                            });
                        })
                    },
                },
            ))
        } else {
            None
        };

        // Conversation + Composer center pane
        let conversation_el = render_conversation(
            ConversationProps {
                session: active_session,
                discovered_harnesses: &self.state.discovered_harnesses,
                scroll_handle: &self.timeline_scroll_handle,
                expanded_tools: &self.expanded_tools,
                expanded_thinking: &self.expanded_thinking,
                expanded_sandboxes: &self.expanded_sandboxes,
            },
            &p,
            ConversationHandlers {
                on_create_session: {
                    let e = entity.clone();
                    Rc::new(move |kind, _, cx| {
                        e.update(cx, |this, cx| this.create_session(kind, cx));
                    })
                },
                on_toggle_tool: {
                    let e = entity.clone();
                    Rc::new(move |call_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_tools.remove(&call_id) {
                                this.expanded_tools.insert(call_id);
                            }
                            cx.notify();
                        });
                    })
                },
                on_toggle_thinking: {
                    let e = entity.clone();
                    Rc::new(move |entry_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_thinking.remove(&entry_id) {
                                this.expanded_thinking.insert(entry_id);
                            }
                            cx.notify();
                        });
                    })
                },
                on_toggle_sandbox: {
                    let e = entity.clone();
                    Rc::new(move |call_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_sandboxes.remove(&call_id) {
                                this.expanded_sandboxes.insert(call_id);
                            }
                            cx.notify();
                        });
                    })
                },
                on_open_diff_file: {
                    let e = entity.clone();
                    Rc::new(move |path, _, cx| {
                        e.update(cx, |this, cx| {
                            this.set_inspector_visible(true, cx);
                            this.inspector_tab = InspectorTab::DiffFiles;
                            this.diff_surface = DiffTabSurface::DiffView;
                            this.selected_diff_path = Some(path.clone());
                            this.diff_state.update(cx, |ds, cx| {
                                ds.scroll_to_file(&path, cx);
                            });
                            cx.notify();
                        });
                    })
                },
                on_open_approvals: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.set_inspector_visible(true, cx);
                            this.inspector_tab = InspectorTab::Approvals;
                            window.focus(&this.approvals_focus_handle, cx);
                            cx.notify();
                        });
                    })
                },
                on_open_palette: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| this.open_palette(window, cx));
                    })
                },
            },
        );

        let active_caps = self.active_session_capabilities();
        let active_models: &[ModelOption] = self
            .state
            .active_session_id
            .as_ref()
            .and_then(|sid| self.session_models.get(sid))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let composer_el = render_composer(
            ComposerProps {
                textarea: &self.composer_state,
                has_session: active_session.is_some(),
                status: active_session
                    .map(|s| s.summary.status)
                    .unwrap_or(SessionStatus::Idle),
                capabilities: active_caps,
                prompt_mode: self.prompt_mode,
                attach_desktop_context: self.attach_desktop_context,
                desktop_context: &self.state.desktop_context,
                current_model: active_session.and_then(|s| s.summary.model_id.as_deref()),
                available_models: active_models,
                thinking_level: active_session
                    .map(|s| s.summary.thinking_level)
                    .unwrap_or(ThinkingLevel::Medium),
                context_budget: active_session.and_then(|s| s.summary.context_budget.as_ref()),
            },
            &p,
            ComposerHandlers {
                on_send: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| this.submit_prompt(window, cx));
                    })
                },
                on_abort: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            if let Some(session_id) = this.state.active_session_id.clone() {
                                this.send_cmd(UiCommand::AbortSession { session_id });
                            }
                            cx.notify();
                        });
                    })
                },
                on_set_prompt_mode: {
                    let e = entity.clone();
                    Rc::new(move |mode, _, cx| {
                        e.update(cx, |this, cx| {
                            this.prompt_mode = mode;
                            cx.notify();
                        });
                    })
                },
                on_toggle_attach_context: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            if this.state.desktop_context.active_file.is_some() {
                                this.attach_desktop_context = !this.attach_desktop_context;
                            } else {
                                this.attach_desktop_context = false;
                            }
                            cx.notify();
                        });
                    })
                },
                on_cycle_model: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            let Some(session_id) = this.state.active_session_id.clone() else {
                                return;
                            };
                            let Some(models) = this.session_models.get(&session_id) else {
                                return;
                            };
                            if models.is_empty() {
                                return;
                            }
                            let current_model = this
                                .state
                                .active_session()
                                .and_then(|s| s.summary.model_id.as_deref());
                            let cur_idx = current_model
                                .and_then(|cur| models.iter().position(|m| m.model_id == cur))
                                .unwrap_or(0);
                            let next_idx = (cur_idx + 1) % models.len();
                            let chosen = models[next_idx].clone();
                            // H8: Do not optimistically clobber `detected_model`; let harness confirm via StateUpdated.
                            this.send_cmd(UiCommand::SetModel {
                                session_id,
                                provider: chosen.provider,
                                model_id: chosen.model_id,
                            });
                            cx.notify();
                        });
                    })
                },
                on_cycle_thinking: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            let caps = this.active_session_capabilities();
                            if !caps.supports_thinking_level {
                                return;
                            }
                            if let Some(session) = this.state.active_session() {
                                let next = next_thinking_level(session.summary.thinking_level);
                                let session_id = session.summary.id.clone();
                                this.send_cmd(UiCommand::SetThinkingLevel {
                                    session_id,
                                    level: next,
                                });
                            }
                            cx.notify();
                        });
                    })
                },
                on_open_context_inspector: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.set_inspector_visible(true, cx);
                            this.inspector_tab = InspectorTab::ContextTree;
                            if this.active_session_capabilities().supports_tree
                                && let Some(session_id) = this.state.active_session_id.clone()
                            {
                                this.send_cmd(UiCommand::LoadSessionTree { session_id });
                            }
                            cx.notify();
                        });
                    })
                },
            },
        );

        // Inspector right pane
        let diff_files = self.current_diff_files();
        let diff_mode = self.diff_state.read(cx).mode();
        let inspector_el = if self.inspector_visible {
            Some(render_inspector(
                InspectorProps {
                    active_tab: self.inspector_tab,
                    diff_surface: self.diff_surface,
                    diff_mode,
                    diff_files: &diff_files,
                    selected_diff_path: self.selected_diff_path.as_deref(),
                    diff_state: &self.diff_state,
                    file_preview: self.file_preview.as_ref(),
                    preview_scroll_handle: &self.preview_scroll_handle,
                    active_session,
                    active_capabilities: active_caps,
                    pending_approvals: self.state.approval_inbox.items(),
                    resolved_approvals: self.state.approval_inbox.resolved_history(),
                    approval_reply_input: &self.approval_reply_input,
                    approvals_focus_handle: &self.approvals_focus_handle,
                    terminal_view: &self.terminal_view,
                },
                &p,
                InspectorHandlers {
                    on_select_tab: {
                        let e = entity.clone();
                        Rc::new(move |tab, window, cx| {
                            e.update(cx, |this, cx| {
                                this.inspector_tab = tab;
                                if tab == InspectorTab::Terminal {
                                    let h = this.terminal_view.read(cx).focus_handle(cx);
                                    window.focus(&h, cx);
                                } else if tab == InspectorTab::Approvals {
                                    window.focus(&this.approvals_focus_handle, cx);
                                } else if tab == InspectorTab::ContextTree
                                    && let Some(sid) = this.state.active_session_id.clone()
                                {
                                    this.send_cmd(UiCommand::LoadSessionTree { session_id: sid });
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_set_diff_surface: {
                        let e = entity.clone();
                        Rc::new(move |surface, _, cx| {
                            e.update(cx, |this, cx| {
                                this.diff_surface = surface;
                                // H4: Load preview on demand when switching to FilePreview for the selected diff file.
                                if surface == DiffTabSurface::FilePreview
                                    && let Some(ref rel_path) = this.selected_diff_path
                                {
                                    let full_path = this
                                        .state
                                        .active_workspace()
                                        .map(|w| w.path.join(rel_path))
                                        .unwrap_or_else(|| PathBuf::from(rel_path));
                                    let needs_load = this
                                        .file_preview
                                        .as_ref()
                                        .is_none_or(|fp| fp.path != full_path);
                                    if needs_load {
                                        this.send_cmd(UiCommand::ReadWorkspaceFile {
                                            path: full_path,
                                            line: None,
                                        });
                                    }
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_diff_mode: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.diff_state.update(cx, |state, cx| {
                                    let next = match state.mode() {
                                        DiffMode::Split => DiffMode::Unified,
                                        _ => DiffMode::Split,
                                    };
                                    state.set_mode(next, cx);
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_refresh_git_diff: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                let workspace_path =
                                    this.state.active_workspace().map(|w| w.path.clone());
                                this.send_cmd(UiCommand::RefreshGitDiff { workspace_path });
                                cx.notify();
                            });
                        })
                    },
                    on_select_diff_file: {
                        let e = entity.clone();
                        Rc::new(move |path, _, cx| {
                            e.update(cx, |this, cx| {
                                this.selected_diff_path = Some(path.clone());
                                if this.diff_surface == DiffTabSurface::FilePreview {
                                    let full_path = this
                                        .state
                                        .active_workspace()
                                        .map(|w| w.path.join(&path))
                                        .unwrap_or_else(|| PathBuf::from(&path));
                                    this.send_cmd(UiCommand::ReadWorkspaceFile {
                                        path: full_path,
                                        line: None,
                                    });
                                } else {
                                    // H4: Stay in Diff view and scroll straight to the clicked file.
                                    this.diff_surface = DiffTabSurface::DiffView;
                                    this.diff_state.update(cx, |state, cx| {
                                        state.scroll_to_file(&path, cx);
                                    });
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_compact_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.active_session_capabilities().supports_compaction {
                                    return;
                                }
                                this.send_cmd(UiCommand::CompactSession {
                                    session_id,
                                    instructions: None,
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_refresh_session_tree: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.active_session_capabilities().supports_tree {
                                    return;
                                }
                                this.send_cmd(UiCommand::LoadSessionTree { session_id });
                                cx.notify();
                            });
                        })
                    },
                    on_fork_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, entry_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.active_session_capabilities().supports_fork {
                                    return;
                                }
                                this.send_cmd(UiCommand::ForkSession {
                                    session_id,
                                    entry_id,
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_focus_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.select_session_local(session_id, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_resolve_approval: {
                        let e = entity.clone();
                        Rc::new(move |session_id, decision, _, cx| {
                            e.update(cx, |this, cx| {
                                this.state.resolve_approval(
                                    &decision.request_id,
                                    decision.outcome.clone(),
                                );
                                this.send_cmd(UiCommand::ResolveApproval {
                                    session_id,
                                    decision,
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_submit_approval_reply: {
                        let e = entity.clone();
                        Rc::new(move |session_id, request_id, kind, window, cx| {
                            e.update(cx, |this, cx| {
                                let text =
                                    this.approval_reply_input.read(cx).value().trim().to_owned();
                                this.approval_reply_input.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                                let outcome = if kind == ApprovalKind::ExtensionInput {
                                    ApprovalOutcome::Input { value: text }
                                } else {
                                    ApprovalOutcome::Deny {
                                        reason: if text.is_empty() { None } else { Some(text) },
                                    }
                                };
                                let decision = ApprovalDecision {
                                    request_id: request_id.clone(),
                                    outcome: outcome.clone(),
                                };
                                this.state.resolve_approval(&request_id, outcome);
                                this.send_cmd(UiCommand::ResolveApproval {
                                    session_id,
                                    decision,
                                });
                                cx.notify();
                            });
                        })
                    },
                },
            ))
        } else {
            None
        };

        // Resizable 3-pane workspace body (keyed by active panel mask so hide/show preserves widths)
        let layout_key = ((self.sidebar_visible as usize) << 1) | (self.inspector_visible as usize);
        let mut split =
            h_resizable(("amazme-cockpit-split", layout_key)).with_state(&self.resizable_state);
        if let Some(sidebar) = sidebar_el {
            split = split.child(
                resizable_panel()
                    .size(px(self.sidebar_width))
                    .size_range(px(MIN_SIDEBAR_WIDTH)..px(MAX_SIDEBAR_WIDTH))
                    .fixed()
                    .child(sidebar),
            );
        }
        split = split.child(
            resizable_panel().child(
                v_flex()
                    .size_full()
                    .bg(p.canvas_bg)
                    .child(div().flex_1().min_h_0().child(conversation_el))
                    .child(composer_el),
            ),
        );
        if let Some(inspector) = inspector_el {
            split = split.child(
                resizable_panel()
                    .size(px(self.inspector_width))
                    .size_range(px(MIN_INSPECTOR_WIDTH)..px(MAX_INSPECTOR_WIDTH))
                    .fixed()
                    .child(inspector),
            );
        }

        // Status bar metadata
        let branch_text = self
            .state
            .desktop_context
            .git_branch
            .as_deref()
            .or_else(|| active_session.and_then(|s| s.summary.git_branch.as_deref()))
            .unwrap_or("no-git");
        let dirty = self
            .workspace_diffs
            .len()
            .max(self.state.desktop_context.git_dirty_count);
        let left_status = format!("{workspace_name} ({branch_text}, {dirty}Δ)");

        let (term_cols, term_rows) = self.terminal_view.read(cx).dimensions();
        let right_status = format!(
            "{} sessions · {} pending · PTY {term_cols}×{term_rows}",
            self.state.sessions.len(),
            pending_approvals_count
        );

        let toast_text = self.active_toast.as_ref().map(|t| match &t.body {
            Some(body) => format!("{} — {body}", t.title),
            None => t.title.clone(),
        });

        // Optional ⌘K Command Palette overlay
        let palette_overlay = if self.palette_open {
            let summaries: Vec<_> = self
                .state
                .sessions
                .iter()
                .map(|s| s.summary.clone())
                .collect();
            let can_compact = active_session.is_some() && active_caps.supports_compaction;
            let can_abort =
                active_session.is_some_and(|s| s.summary.status == SessionStatus::Streaming);
            let commands = build_palette_commands(
                &self.state.discovered_harnesses,
                &summaries,
                self.state.active_session_id.as_ref(),
                can_compact,
                can_abort,
            );
            let e_exec = entity.clone();
            let e_close = entity;
            Some(render_command_palette(
                &self.command_state,
                &commands,
                &p,
                move |action, window, cx| {
                    e_exec.update(cx, |this, cx| {
                        this.execute_palette_action(action, window, cx);
                    });
                },
                move |_, cx| {
                    e_close.update(cx, |this, cx| {
                        this.palette_open = false;
                        cx.notify();
                    });
                },
            ))
        } else {
            None
        };

        let _ = window;

        div()
            .relative()
            .size_full()
            .key_context("Cockpit")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &TogglePalette, window, cx| {
                if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                } else {
                    this.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.set_sidebar_visible(!this.sidebar_visible, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| {
                this.set_inspector_visible(!this.inspector_visible, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusTerminal, window, cx| {
                this.set_inspector_visible(true, cx);
                this.inspector_tab = InspectorTab::Terminal;
                let h = this.terminal_view.read(cx).focus_handle(cx);
                window.focus(&h, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewSession, _, cx| {
                this.create_session(this.selected_new_harness.clone(), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| {
                let mode = toggle_theme(cx);
                this.send_cmd(UiCommand::ToggleTheme { mode });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DismissOrAbort, window, cx| {
                if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                } else if this.adding_workspace {
                    this.adding_workspace = false;
                    cx.notify();
                } else if let Some(queued) = this.pending_initial_prompt.take() {
                    let restore_text = queued.message;
                    this.composer_state.update(cx, |input, cx| {
                        input.set_value(&restore_text, window, cx);
                    });
                    cx.notify();
                } else if let Some(session) = this.state.active_session()
                    && session.summary.status == SessionStatus::Streaming
                {
                    let sid = session.summary.id.clone();
                    this.send_cmd(UiCommand::AbortSession { session_id: sid });
                }
            }))
            .on_action(cx.listener(|this, _: &ApproveTopPending, _, cx| {
                if this.inspector_visible && this.inspector_tab == InspectorTab::Approvals {
                    this.resolve_top_pending(true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DenyTopPending, _, cx| {
                if this.inspector_visible && this.inspector_tab == InspectorTab::Approvals {
                    this.resolve_top_pending(false, cx);
                }
            }))
            .child(
                v_flex()
                    .size_full()
                    .bg(p.canvas_bg)
                    .text_color(p.fg)
                    .child(titlebar_el)
                    .child(div().flex_1().min_h_0().child(split))
                    .child(
                        StatusBar::new()
                            .left(left_status)
                            .when_some(toast_text, |bar, msg| bar.child(msg))
                            .right(right_status),
                    ),
            )
            .when_some(palette_overlay, |root, overlay| root.child(overlay))
    }
}
