//! Top-level GPUI desktop view (`CockpitView`) assembling TitleBar, 3-pane Resizable Layout,
//! Conversation + Codex-grade Composer, 4-in-1 Inspector, centered 2-column Settings Dialog,
//! floating Notifications, `⌘K` Command Palette, and cross-platform shortcuts.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use amazme_core::{
    AppState, ApprovalDecision, ApprovalKind, ApprovalModePreset, ApprovalOutcome, BridgeAction,
    DEFAULT_INSPECTOR_WIDTH, DEFAULT_SIDEBAR_WIDTH, DiffFile as CoreDiffFile, HarnessCapabilities,
    HarnessEventKind, HarnessKind, HistoricalSessionEntry, MAX_INSPECTOR_WIDTH, MAX_SIDEBAR_WIDTH,
    MIN_INSPECTOR_WIDTH, MIN_SIDEBAR_WIDTH, ModelCatalogEntry, ModelSelection, NoticeLevel,
    Preferences, PromptAttachment, PromptMode, PromptRequest, ResolvedLocale, SessionErrorBanner,
    SessionId, SessionStatus, SessionSummary, ThinkingLevel, TimelineEntry, TimelineEntryKind,
    WorkspaceEntry, parse_unified_diff,
};
use gpui_kit::base::{ResizeHandleContext, ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::{
    ResizablePanelEvent, ResizableState, WindowExt as _,
    command::CommandState,
    diff::{DiffFile as KitDiffFile, DiffMode, DiffState},
    h_resizable,
    input::{InputEvent, InputState, TextareaState},
    notification::{Notification, NotificationType},
    resizable_panel,
    status_bar::StatusBar,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{
    FilePreview, InspectorTab, ModelOption, SettingsTab, ToastLevel, ToastNotification, UiCommand,
    UiCommandSender, UiEvent,
};
use crate::composer::{
    ComposerHandlers, ComposerProps, effective_thinking_levels, extract_at_mention_query,
    fuzzy_filter_models, fuzzy_filter_workspace_files, model_picker_child_index,
    next_approval_mode, ordered_model_picker_items, render_composer, strip_trailing_at_mention,
};
use crate::conversation::{
    ConversationHandlers, ConversationProps, ErrorCtaAction, collect_user_timeline_item_indices,
    next_user_message_item_index, render_conversation,
};
use crate::file_tree::{default_expanded_dirs, is_markdown_path};
use crate::i18n::{resolve_locale, strings};
use crate::inspector::{
    DiffTabSurface, InspectorHandlers, InspectorProps, render_inspector, synthesize_unified_patch,
};
use crate::palette::{PaletteAction, build_palette_commands_localized, render_command_palette};
use crate::settings::{SettingsCallbacks, SettingsView};
use crate::sidebar::{SidebarHandlers, SidebarProps, render_sidebar};
use crate::terminal::{TerminalBridgeEnv, TerminalPaneView};
use crate::theme::{
    CockpitPalette, palette, set_theme_mode, set_theme_preference_in_window, toggle_theme,
};
use crate::titlebar::{TitlebarHandlers, TitlebarProps, render_titlebar};

actions!(
    amazme_ui,
    [
        TogglePalette,
        ToggleSidebar,
        ToggleInspector,
        FocusTerminal,
        NewSession,
        OpenWorkspacePicker,
        CloseActiveSession,
        OpenSettings,
        OpenModelPicker,
        FocusComposer,
        CyclePermissionMode,
        ToggleTheme,
        DismissOrAbort,
        ApproveTopPending,
        DenyTopPending,
    ]
);

#[cfg(target_os = "macos")]
macro_rules! mod_key {
    ($k:literal) => {
        concat!("cmd-", $k)
    };
}

#[cfg(not(target_os = "macos"))]
macro_rules! mod_key {
    ($k:literal) => {
        concat!("ctrl-", $k)
    };
}

/// Register all global AmazMe cockpit keyboard shortcuts on the GPUI `App`.
pub fn bind_cockpit_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(mod_key!(","), OpenSettings, Some("Cockpit")),
        KeyBinding::new(mod_key!("k"), TogglePalette, Some("Cockpit")),
        KeyBinding::new(mod_key!("/"), OpenModelPicker, Some("Cockpit")),
        KeyBinding::new(mod_key!("b"), ToggleSidebar, Some("Cockpit")),
        KeyBinding::new(mod_key!("i"), ToggleInspector, Some("Cockpit")),
        KeyBinding::new(mod_key!("j"), FocusTerminal, Some("Cockpit")),
        KeyBinding::new(mod_key!("n"), NewSession, Some("Cockpit")),
        KeyBinding::new(mod_key!("o"), OpenWorkspacePicker, Some("Cockpit")),
        KeyBinding::new(mod_key!("w"), CloseActiveSession, Some("Cockpit")),
        KeyBinding::new(mod_key!("l"), FocusComposer, Some("Cockpit")),
        KeyBinding::new(mod_key!("shift-t"), ToggleTheme, Some("Cockpit")),
        KeyBinding::new(
            "shift-tab",
            CyclePermissionMode,
            Some("Cockpit && !Terminal"),
        ),
        // Scope Escape so focused embedded PTY terminals receive raw 0x1b.
        KeyBinding::new("escape", DismissOrAbort, Some("Cockpit && !Terminal")),
        // Scope quick approval keys strictly to the Approvals panel when not typing in an Input.
        KeyBinding::new(
            mod_key!("enter"),
            ApproveTopPending,
            Some("Approvals && !Input"),
        ),
        KeyBinding::new(
            mod_key!("backspace"),
            DenyTopPending,
            Some("Approvals && !Input"),
        ),
    ]);
}

fn push_toast_notification(toast: &ToastNotification, window: &mut Window, cx: &mut App) {
    let ntype = match toast.level {
        ToastLevel::Info => NotificationType::Info,
        ToastLevel::Success => NotificationType::Success,
        ToastLevel::Warning => NotificationType::Warning,
        ToastLevel::Error => NotificationType::Error,
    };
    let notif = match &toast.body {
        Some(body) if !body.is_empty() => Notification::new()
            .with_type(ntype)
            .title(toast.title.clone())
            .message(body.clone())
            .autohide(true),
        _ => Notification::new()
            .with_type(ntype)
            .message(toast.title.clone())
            .autohide(true),
    };
    window.push_notification(notif, cx);
}

/// Interactive splitter band width (sits centered inside gpui-base's 9px straddling hitbox).
const SPLITTER_HIT_BAND_PX: f32 = 8.0;

/// Custom resizable pane divider appearance with an always-visible soft center capsule grip at rest,
/// an 8px centered interactive highlight zone, and accent highlight + widening on hover/drag.
fn cockpit_splitter_appearance(p: CockpitPalette) -> ResizeHandleRenderer {
    Rc::new(move |handle: &ResizeHandleContext, _window, _cx| {
        let state = handle.state();
        let axis = handle.axis();
        let is_engaged = !matches!(state, ResizeHandleState::Idle);
        let (grip_thickness, grip_len, grip_color, grip_opacity) = match state {
            ResizeHandleState::Idle => (px(3.), px(32.), p.splitter_handle, 1.0),
            ResizeHandleState::Hovered => (px(4.), px(44.), p.accent, 0.92),
            ResizeHandleState::Pressed => (px(4.), px(50.), p.accent, 0.96),
            ResizeHandleState::Dragging => (px(5.), px(58.), p.accent, 1.0),
        };
        let line_thickness = if is_engaged { px(2.) } else { px(1.) };
        let line_color = if is_engaged {
            p.accent
        } else {
            p.border_strong
        };
        let line_opacity = if is_engaged { 0.65 } else { 0.85 };
        let band_size = px(SPLITTER_HIT_BAND_PX);
        let band_offset = (band_size - px(1.)) * -0.5;
        let line_offset = (band_size - line_thickness) * 0.5;

        let seam = div()
            .absolute()
            .bg(line_color)
            .opacity(line_opacity)
            .map(|el| match axis {
                Axis::Horizontal => el.top_0().bottom_0().left(line_offset).w(line_thickness),
                Axis::Vertical => el.left_0().right_0().top(line_offset).h(line_thickness),
            });

        let grip = div()
            .flex_none()
            .rounded_full()
            .bg(grip_color)
            .opacity(grip_opacity)
            .map(|el| match axis {
                Axis::Horizontal => el.w(grip_thickness).h(grip_len),
                Axis::Vertical => el.h(grip_thickness).w(grip_len),
            });

        let divider = div()
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .map(|band| match axis {
                Axis::Horizontal => band.w(band_size).h_full().ml(band_offset),
                Axis::Vertical => band.h(band_size).w_full().mt(band_offset),
            })
            .when(is_engaged, |band| {
                band.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(p.splitter_hover_bg)
                        .opacity(0.5),
                )
            })
            .child(seam)
            .child(match handle.edge() {
                Some(_) => deferred(grip).into_any_element(),
                None => grip.into_any_element(),
            });

        Some(divider.into_any_element())
    })
}

fn harness_matches_creating(creating: &HarnessKind, actual: &HarnessKind) -> bool {
    creating == actual
        || (*creating == HarnessKind::Acp
            && matches!(actual, HarnessKind::Acp | HarnessKind::Custom(_)))
}

fn compute_has_inspector_activity(
    has_workspace_diffs: bool,
    has_file_preview_or_loading: bool,
    has_pending_approvals: bool,
) -> bool {
    has_workspace_diffs || has_file_preview_or_loading || has_pending_approvals
}

/// Session creation/resumption lifecycle state machine (anti-reentrancy + resilient unlock).
#[derive(Debug, Default)]
struct SessionLifecycleState {
    creating_session_harness: Option<HarnessKind>,
    creation_error: Option<(HarnessKind, String)>,
    resuming_session_id: Option<SessionId>,
    resuming_session_title: Option<String>,
    resuming_entry: Option<HistoricalSessionEntry>,
    resume_error: Option<(HistoricalSessionEntry, String)>,
}

impl SessionLifecycleState {
    fn is_busy(&self) -> bool {
        self.creating_session_harness.is_some() || self.resuming_session_id.is_some()
    }

    fn busy_toast_message(&self, locale: ResolvedLocale) -> Option<String> {
        if let Some(ref creating) = self.creating_session_harness {
            let name = creating.display_name();
            return Some(match locale {
                ResolvedLocale::ZhCn => format!("正在启动 {name} 会话，请稍候…"),
                ResolvedLocale::EnUs => format!("Starting {name} session, please wait…"),
            });
        }
        if self.resuming_session_id.is_some() {
            let title = self
                .resuming_session_title
                .as_deref()
                .filter(|s| !s.trim().is_empty());
            return Some(match (locale, title) {
                (ResolvedLocale::ZhCn, Some(t)) => format!("正在恢复会话「{t}」，请稍候…"),
                (ResolvedLocale::ZhCn, None) => "正在恢复历史会话，请稍候…".to_owned(),
                (ResolvedLocale::EnUs, Some(t)) => {
                    format!("Resuming session \"{t}\", please wait…")
                }
                (ResolvedLocale::EnUs, None) => {
                    "Resuming historical session, please wait…".to_owned()
                }
            });
        }
        None
    }

    fn begin_create(&mut self, harness: HarnessKind) -> bool {
        if self.is_busy() {
            return false;
        }
        self.creating_session_harness = Some(harness);
        self.creation_error = None;
        true
    }

    fn begin_resume(&mut self, entry: &HistoricalSessionEntry) -> bool {
        if self.is_busy() {
            return false;
        }
        self.resuming_session_id = Some(entry.id.clone());
        self.resuming_session_title = Some(entry.title.clone());
        self.resuming_entry = Some(entry.clone());
        self.resume_error = None;
        true
    }

    /// Fallback unlock when a driver (such as `PiRpcDriver`) emits `SessionStateChanged` for a
    /// brand-new session before `create_session` returns and `StateUpdated` arrives.
    fn on_early_harness_session_state(
        &mut self,
        summary: &SessionSummary,
        session_existed_before: bool,
    ) {
        if !session_existed_before
            && self
                .creating_session_harness
                .as_ref()
                .is_some_and(|creating| harness_matches_creating(creating, &summary.harness))
        {
            self.creating_session_harness = None;
            self.creation_error = None;
        }
    }

    fn on_state_updated(&mut self, state: &AppState, prev_session_ids: &HashSet<SessionId>) {
        let newly_added_session = state
            .sessions
            .iter()
            .any(|s| !prev_session_ids.contains(&s.summary.id));
        if newly_added_session {
            self.creating_session_harness = None;
            self.creation_error = None;
        }
        if let Some(ref resuming_id) = self.resuming_session_id
            && state.session(resuming_id).is_some()
        {
            self.resuming_session_id = None;
            self.resuming_session_title = None;
            self.resuming_entry = None;
            self.resume_error = None;
        }
    }

    /// Authoritative completion event from `AppRuntime`: unconditionally clears creation lock.
    fn on_session_created(&mut self) {
        self.creating_session_harness = None;
        self.creation_error = None;
    }

    fn on_session_creation_failed(&mut self, harness: HarnessKind, message: String) {
        self.creating_session_harness = None;
        self.creation_error = Some((harness, message));
    }

    fn on_session_resumed(&mut self, requested_id: &SessionId, session_id: &SessionId) {
        if self.resuming_session_id.as_ref() == Some(requested_id)
            || self.resuming_session_id.as_ref() == Some(session_id)
        {
            self.resuming_session_id = None;
            self.resuming_session_title = None;
            self.resuming_entry = None;
            self.resume_error = None;
        }
    }

    fn on_session_resume_failed(
        &mut self,
        entry_id: SessionId,
        title: String,
        message: String,
        fallback_harness: HarnessKind,
        fallback_workspace: PathBuf,
    ) {
        self.resuming_session_id = None;
        self.resuming_session_title = None;
        let entry = self
            .resuming_entry
            .take()
            .unwrap_or_else(|| HistoricalSessionEntry {
                id: entry_id,
                harness: fallback_harness,
                workspace: fallback_workspace,
                title,
                updated_at: chrono::Utc::now(),
                message_count: 0,
                storage_path: None,
                model_id: None,
                is_subagent: false,
            });
        self.resume_error = Some((entry, message));
    }
}

/// Maximum Markdown payload size (bytes) auto-rendered on open; larger files default to source
/// view to keep the UI thread responsive (users can still toggle rendered Markdown manually).
const MAX_AUTO_RENDER_MARKDOWN_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone)]
struct InFlightPrompt {
    local_id: String,
    request: PromptRequest,
    /// Number of non-local backend timeline entries present when this prompt was dispatched.
    baseline_entry_count: usize,
}

fn text_matches_in_flight(actual_text: &str, expected: &str) -> bool {
    let actual = actual_text.trim();
    actual == expected || (!expected.is_empty() && actual.ends_with(expected))
}

/// Reconcile queued optimistic prompts against an authoritative backend snapshot in FIFO order,
/// matching ONLY entries at or after each prompt's `baseline_entry_count` so repeated short
/// prompts (`"继续"`, `"ok"`) in earlier turns never falsely confirm a newly dispatched prompt.
fn reconcile_in_flight_queue(
    entries: &mut Vec<TimelineEntry>,
    session_id: &SessionId,
    queue: &mut Vec<InFlightPrompt>,
) {
    let mut next_real_idx = 0usize;
    let mut confirmed_ids = Vec::new();
    let mut remaining = Vec::with_capacity(queue.len());

    for mut item in queue.drain(..) {
        let search_start = item.baseline_entry_count.max(next_real_idx);
        let expected = item.request.message.trim();
        let matched_real_pos = entries
            .iter()
            .filter(|e| !e.id.starts_with("local-pending-"))
            .enumerate()
            .skip(search_start)
            .find(|(_, e)| {
                matches!(
                    &e.kind,
                    TimelineEntryKind::UserMessage { text, .. }
                        if text_matches_in_flight(text, expected)
                )
            })
            .map(|(real_idx, _)| real_idx);

        if let Some(real_pos) = matched_real_pos {
            confirmed_ids.push(item.local_id);
            next_real_idx = real_pos + 1;
        } else {
            // Advance baseline past any earlier confirmed matches so a subsequent snapshot
            // cannot falsely re-match an already-consumed identical prompt.
            item.baseline_entry_count = item.baseline_entry_count.max(next_real_idx);
            remaining.push(item);
        }
    }

    if !confirmed_ids.is_empty() {
        entries.retain(|e| !confirmed_ids.iter().any(|id| id == &e.id));
    }

    for item in &remaining {
        if !entries.iter().any(|e| e.id == item.local_id) {
            entries.push(TimelineEntry {
                id: item.local_id.clone(),
                session_id: session_id.clone(),
                parent_id: None,
                timestamp: chrono::Utc::now(),
                kind: TimelineEntryKind::UserMessage {
                    text: item.request.message.clone(),
                    attachments: item.request.attachments.clone(),
                    mode: item.request.mode,
                },
            });
        }
    }

    *queue = remaining;
}

/// Confirm the earliest matching in-flight prompt when a real backend `UserMessage` arrives.
fn confirm_in_flight_on_user_message(
    entries: &mut Vec<TimelineEntry>,
    queue: &mut Vec<InFlightPrompt>,
    incoming_text: &str,
) -> bool {
    let real_count = entries
        .iter()
        .filter(|e| !e.id.starts_with("local-pending-"))
        .count();

    let Some(pos) = queue.iter().position(|item| {
        real_count >= item.baseline_entry_count
            && text_matches_in_flight(incoming_text, item.request.message.trim())
    }) else {
        return false;
    };

    let confirmed = queue.remove(pos);
    entries.retain(|e| e.id != confirmed.local_id);

    // Advance remaining prompts' baselines past this newly appended real entry so a subsequent
    // snapshot cannot double-confirm the next queued prompt with the same message.
    let next_baseline = real_count.saturating_add(1);
    for item in queue.iter_mut() {
        item.baseline_entry_count = item.baseline_entry_count.max(next_baseline);
    }
    true
}

fn should_auto_render_markdown(path: &Path, line: Option<u32>, content_len: usize) -> bool {
    is_markdown_path(path) && line.is_none() && content_len <= MAX_AUTO_RENDER_MARKDOWN_BYTES
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CockpitPaneLayout {
    show_sidebar: bool,
    show_center: bool,
    sidebar_w: f32,
    sidebar_min: f32,
    sidebar_max: f32,
    center_min: f32,
    inspector_w: f32,
    inspector_min: f32,
    inspector_max: f32,
}

fn compute_cockpit_pane_layout(
    viewport_w: f32,
    sidebar_visible: bool,
    inspector_visible: bool,
    inspector_expanded: bool,
    pref_sidebar_w: f32,
    pref_inspector_w: f32,
) -> CockpitPaneLayout {
    let vp_w = if viewport_w > 1.0 { viewport_w } else { 1280.0 };

    // On viewports below 1280px, expanding the inspector switches to a dedicated full-width
    // reading surface (hiding sidebar & center) instead of crushing the conversation and composer
    // into a narrow multi-row strip.
    if inspector_visible && inspector_expanded && vp_w < 1280.0 {
        return CockpitPaneLayout {
            show_sidebar: false,
            show_center: false,
            sidebar_w: 0.0,
            sidebar_min: MIN_SIDEBAR_WIDTH,
            sidebar_max: MAX_SIDEBAR_WIDTH,
            center_min: 0.0,
            inspector_w: vp_w,
            inspector_min: MIN_INSPECTOR_WIDTH.min(vp_w),
            inspector_max: vp_w,
        };
    }

    let center_min = (vp_w * 0.42).clamp(260.0, 400.0).min(vp_w);
    let side_budget = (vp_w - center_min).max(0.0);

    // On narrow viewports, temporarily fold the sidebar when 3 panes cannot fit minimal side bounds,
    // preventing horizontal overflow.
    let show_sidebar = if sidebar_visible && inspector_visible && side_budget < 280.0 {
        false
    } else {
        sidebar_visible
    };

    let inspector_max_cap = if inspector_expanded {
        MAX_INSPECTOR_WIDTH.max(680.0)
    } else {
        MAX_INSPECTOR_WIDTH
    };

    match (show_sidebar, inspector_visible) {
        (true, true) => {
            let (sidebar_min, inspector_min) =
                if MIN_SIDEBAR_WIDTH + MIN_INSPECTOR_WIDTH <= side_budget {
                    (MIN_SIDEBAR_WIDTH, MIN_INSPECTOR_WIDTH)
                } else {
                    let ratio = (side_budget / (MIN_SIDEBAR_WIDTH + MIN_INSPECTOR_WIDTH)).max(0.0);
                    let sb = (MIN_SIDEBAR_WIDTH * ratio)
                        .floor()
                        .clamp(120.0, (side_budget - 160.0).max(120.0));
                    let ins = (side_budget - sb).floor().max(160.0);
                    (sb, ins)
                };
            let sidebar_max = MAX_SIDEBAR_WIDTH
                .min((side_budget - inspector_min).max(sidebar_min))
                .max(sidebar_min);
            let sidebar_w = pref_sidebar_w.clamp(sidebar_min, sidebar_max);
            let inspector_max = inspector_max_cap
                .min((side_budget - sidebar_w).max(inspector_min))
                .max(inspector_min);
            let desired_inspector = if inspector_expanded {
                (vp_w * 0.55).clamp(inspector_min, inspector_max)
            } else {
                pref_inspector_w.clamp(inspector_min, inspector_max)
            };
            CockpitPaneLayout {
                show_sidebar: true,
                show_center: true,
                sidebar_w,
                sidebar_min,
                sidebar_max,
                center_min,
                inspector_w: desired_inspector,
                inspector_min,
                inspector_max,
            }
        }
        (true, false) => {
            let sidebar_min = MIN_SIDEBAR_WIDTH.min(side_budget);
            let sidebar_max = MAX_SIDEBAR_WIDTH.min(side_budget).max(sidebar_min);
            let sidebar_w = pref_sidebar_w.clamp(sidebar_min, sidebar_max);
            CockpitPaneLayout {
                show_sidebar: true,
                show_center: true,
                sidebar_w,
                sidebar_min,
                sidebar_max,
                center_min,
                inspector_w: 0.0,
                inspector_min: MIN_INSPECTOR_WIDTH,
                inspector_max: inspector_max_cap,
            }
        }
        (false, true) => {
            let inspector_min = MIN_INSPECTOR_WIDTH.min(side_budget);
            let inspector_max = inspector_max_cap.min(side_budget).max(inspector_min);
            let inspector_w = if inspector_expanded {
                (vp_w * 0.55).clamp(inspector_min, inspector_max)
            } else {
                pref_inspector_w.clamp(inspector_min, inspector_max)
            };
            CockpitPaneLayout {
                show_sidebar: false,
                show_center: true,
                sidebar_w: 0.0,
                sidebar_min: MIN_SIDEBAR_WIDTH,
                sidebar_max: MAX_SIDEBAR_WIDTH,
                center_min,
                inspector_w,
                inspector_min,
                inspector_max,
            }
        }
        (false, false) => CockpitPaneLayout {
            show_sidebar: false,
            show_center: true,
            sidebar_w: 0.0,
            sidebar_min: MIN_SIDEBAR_WIDTH,
            sidebar_max: MAX_SIDEBAR_WIDTH,
            center_min,
            inspector_w: 0.0,
            inspector_min: MIN_INSPECTOR_WIDTH,
            inspector_max: inspector_max_cap,
        },
    }
}

fn paths_match_workspace(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Top-level native GPUI cockpit view driven by `AppState` and bidirectional `UiCommand`/`UiEvent`.
pub struct CockpitView {
    focus_handle: FocusHandle,
    approvals_focus_handle: FocusHandle,
    state: AppState,
    preferences: Preferences,
    locale: ResolvedLocale,
    cmd_tx: UiCommandSender,
    bridge_env: Option<TerminalBridgeEnv>,

    // Layout & navigation state
    sidebar_visible: bool,
    sidebar_width: f32,
    inspector_visible: bool,
    inspector_user_override: Option<bool>,
    inspector_expanded: bool,
    inspector_width: f32,
    inspector_tab: InspectorTab,
    palette_open: bool,
    history_expanded: bool,
    history_loading: bool,
    history_show_subagents: bool,
    selected_new_harness: HarnessKind,
    pre_session_thinking: ThinkingLevel,

    // Persistent modal & input entities
    settings_view: Entity<SettingsView>,
    composer_state: Entity<TextareaState>,
    model_search_input: Entity<InputState>,
    file_search_input: Entity<InputState>,
    history_search_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    composer_approval_inputs: HashMap<String, Entity<InputState>>,
    composer_approval_input_subs: HashMap<String, Subscription>,
    inspector_approval_inputs: HashMap<String, Entity<InputState>>,
    inspector_approval_input_subs: HashMap<String, Subscription>,
    command_state: Entity<CommandState>,
    resizable_state: Entity<ResizableState>,
    resizable_sub: Option<Subscription>,
    last_effective_show_sidebar: bool,
    last_layout_key: Option<usize>,
    terminal_view: Entity<TerminalPaneView>,
    timeline_scroll_handles: HashMap<SessionId, ScrollHandle>,
    fallback_timeline_scroll_handle: ScrollHandle,
    preview_scroll_handle: ScrollHandle,
    model_list_scroll_handle: ScrollHandle,
    pending_selected_session: Option<SessionId>,

    // Composer popovers, mentions & attachments
    model_popover_open: bool,
    model_selected_index: usize,
    at_mention_selected_index: usize,
    at_mention_dismissed_text: Option<String>,
    thinking_popover_open: bool,
    permission_popover_open: bool,
    attach_popover_open: bool,
    prompt_mode: PromptMode,
    pending_initial_prompt: Option<PromptRequest>,
    next_local_prompt_seq: u64,
    in_flight_prompts: HashMap<SessionId, Vec<InFlightPrompt>>,
    in_flight_prev_status: HashMap<SessionId, SessionStatus>,
    prompt_send_errors: HashMap<SessionId, String>,
    failed_prompt_drafts: HashMap<SessionId, PromptRequest>,
    attach_desktop_context: bool,
    attached_files: Vec<PathBuf>,
    session_models: HashMap<SessionId, Vec<ModelOption>>,

    // Session lifecycle progress & error state (anti-reentrancy + inline feedback)
    lifecycle: SessionLifecycleState,

    // Sidebar session management local state
    expanded_session_groups: HashSet<String>,
    renaming_session_id: Option<SessionId>,
    confirm_close_session_id: Option<SessionId>,
    open_session_menu_id: Option<SessionId>,

    // Diff, file preview & session tree state
    workspace_diffs: Vec<CoreDiffFile>,
    selected_diff_path: Option<String>,
    diff_surface: DiffTabSurface,
    diff_state: Entity<DiffState>,
    file_preview: Option<FilePreview>,
    file_preview_wrap: bool,
    file_preview_render_markdown: bool,
    expanded_file_dirs: HashSet<String>,
    expanded_file_dirs_workspace: Option<PathBuf>,
    next_file_preview_req_id: u64,
    active_file_preview_req_id: u64,
    loading_file_path: Option<PathBuf>,
    file_preview_error: Option<(PathBuf, String)>,
    session_tree_errors: HashMap<SessionId, String>,
    session_tree_loading: HashSet<SessionId>,
    session_tree_error_details_open: HashSet<SessionId>,

    // Per-card disclosure toggles
    expanded_tools: HashSet<String>,
    expanded_tool_groups: HashSet<String>,
    expanded_thinking: HashSet<String>,
    expanded_sandboxes: HashSet<String>,

    _subscriptions: Vec<Subscription>,
}

impl CockpitView {
    /// Construct a new [`CockpitView`] wired to an initial [`AppState`], [`UiCommandSender`],
    /// and optional loopback [`TerminalBridgeEnv`].
    pub fn new(
        window: &mut Window,
        initial_state: AppState,
        cmd_tx: UiCommandSender,
        bridge_env: Option<TerminalBridgeEnv>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let approvals_focus_handle = cx.focus_handle();
        let preferences = Preferences::default();
        let locale = resolve_locale(preferences.language);
        let t = strings(locale);

        let composer_state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t.composer_placeholder_enter)
                .auto_grow(2, 7)
                .soft_wrap(true)
                .submit_on_enter(true)
        });
        let model_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.composer_model_search));
        let file_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.inspector_files_search));
        let history_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.sidebar_history_search_placeholder)
        });
        let rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.sidebar_rename_placeholder));

        let command_state = cx.new(|cx| CommandState::new(window, cx));
        let resizable_state = cx.new(|_| ResizableState::default());
        let diff_state = cx.new(|cx| DiffState::new(Vec::<KitDiffFile>::new(), cx));

        let initial_cwd = initial_state
            .active_workspace()
            .map(|w| w.path.clone())
            .or_else(|| initial_state.desktop_context.active_workspace.clone());
        let weak_self = cx.weak_entity();
        let terminal_view = cx.new(|cx| {
            let mut tv = TerminalPaneView::new(initial_cwd, bridge_env.clone(), cx);
            tv.set_locale(locale, cx);
            let expand_weak = weak_self.clone();
            tv.set_on_toggle_expand(Some(Rc::new(move |_, cx| {
                let _ = expand_weak.update(cx, |this, cx| {
                    this.toggle_inspector_expanded(cx);
                });
            })));
            tv
        });

        // Pre-built persistent SettingsView (never constructed inside `window.open_dialog` closure)
        let settings_callbacks = SettingsCallbacks {
            on_update_preferences: {
                let weak = weak_self.clone();
                Rc::new(move |prefs, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.apply_and_persist_preferences(prefs, window, cx);
                    });
                })
            },
            on_update_provider: {
                let weak = weak_self.clone();
                Rc::new(move |req, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::UpdateProviderConfig(req));
                        cx.notify();
                    });
                })
            },
            on_refresh_providers: {
                let weak = weak_self.clone();
                Rc::new(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::RefreshProviders);
                        cx.notify();
                    });
                })
            },
            on_refresh_harnesses: {
                let weak = weak_self.clone();
                Rc::new(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::RefreshHarnesses);
                        cx.notify();
                    });
                })
            },
            on_test_harness: {
                let weak = weak_self;
                Rc::new(move |slug, command, args, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::TestHarnessCommand {
                            harness_slug: slug,
                            command,
                            args,
                        });
                        cx.notify();
                    });
                })
            },
            on_close: Rc::new(|window, cx| {
                window.close_dialog(cx);
            }),
        };
        let settings_view = cx.new(|cx| {
            SettingsView::new(
                window,
                locale,
                preferences.clone(),
                bridge_env.clone(),
                settings_callbacks,
                cx,
            )
        });

        let selected_new_harness = initial_state
            .discovered_harnesses
            .iter()
            .find(|h| h.available)
            .map(|h| h.kind.clone())
            .unwrap_or(HarnessKind::Pi);

        let composer_sub = cx.subscribe_in(
            &composer_state,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary, shift } => {
                    if !*shift && !*secondary && this.has_active_at_mention_matches(cx) {
                        this.confirm_at_mention(window, cx);
                        return;
                    }
                    let should_send = if this.preferences.send_on_enter {
                        !*shift
                    } else {
                        *secondary
                    };
                    if should_send {
                        this.submit_prompt(window, cx);
                    }
                }
                InputEvent::Change => {
                    this.at_mention_selected_index = 0;
                    this.at_mention_dismissed_text = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        let model_search_sub = cx.subscribe_in(
            &model_search_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.model_selected_index = 0;
                    this.model_list_scroll_handle
                        .set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if this.model_popover_open => {
                    this.confirm_selected_model(window, cx);
                }
                _ => {}
            },
        );
        let file_search_sub = cx.subscribe(&file_search_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let history_search_sub =
            cx.subscribe(&history_search_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let rename_sub = cx.subscribe_in(
            &rename_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_session_rename(window, cx);
                }
            },
        );
        // Live OS Light/Dark appearance tracking when `ThemePreference::System` is active.
        let appearance_weak = cx.weak_entity();
        let appearance_sub = window.observe_window_appearance(move |window, cx| {
            let _ = appearance_weak.update(cx, |this, cx| {
                if this.preferences.theme_mode == amazme_core::ThemePreference::System {
                    set_theme_preference_in_window(
                        amazme_core::ThemePreference::System,
                        window,
                        cx,
                    );
                    cx.notify();
                }
            });
        });

        let initial_expanded_file_dirs = default_expanded_dirs(&initial_state.workspace_files);
        let initial_expanded_dirs_ws = initial_state.active_workspace().map(|w| w.path.clone());
        let initial_inspector_visible = !initial_state.approval_inbox.items().is_empty();
        let mut view = Self {
            focus_handle,
            approvals_focus_handle,
            state: initial_state,
            preferences,
            locale,
            cmd_tx,
            bridge_env,
            sidebar_visible: true,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            inspector_visible: initial_inspector_visible,
            inspector_user_override: None,
            inspector_expanded: false,
            inspector_width: DEFAULT_INSPECTOR_WIDTH,
            inspector_tab: InspectorTab::DiffFiles,
            palette_open: false,
            history_expanded: false,
            history_loading: false,
            history_show_subagents: false,
            selected_new_harness,
            pre_session_thinking: ThinkingLevel::Medium,
            settings_view,
            composer_state,
            model_search_input,
            file_search_input,
            history_search_input,
            rename_input,
            composer_approval_inputs: HashMap::new(),
            composer_approval_input_subs: HashMap::new(),
            inspector_approval_inputs: HashMap::new(),
            inspector_approval_input_subs: HashMap::new(),
            command_state,
            resizable_state,
            resizable_sub: None,
            last_effective_show_sidebar: true,
            last_layout_key: None,
            terminal_view,
            timeline_scroll_handles: HashMap::new(),
            fallback_timeline_scroll_handle: ScrollHandle::new(),
            preview_scroll_handle: ScrollHandle::new(),
            model_list_scroll_handle: ScrollHandle::new(),
            pending_selected_session: None,
            model_popover_open: false,
            model_selected_index: 0,
            at_mention_selected_index: 0,
            at_mention_dismissed_text: None,
            thinking_popover_open: false,
            permission_popover_open: false,
            attach_popover_open: false,
            prompt_mode: PromptMode::Normal,
            pending_initial_prompt: None,
            next_local_prompt_seq: 0,
            in_flight_prompts: HashMap::new(),
            in_flight_prev_status: HashMap::new(),
            prompt_send_errors: HashMap::new(),
            failed_prompt_drafts: HashMap::new(),
            attach_desktop_context: false,
            attached_files: Vec::new(),
            session_models: HashMap::new(),
            lifecycle: SessionLifecycleState::default(),
            expanded_session_groups: HashSet::new(),
            renaming_session_id: None,
            confirm_close_session_id: None,
            open_session_menu_id: None,
            workspace_diffs: Vec::new(),
            selected_diff_path: None,
            diff_surface: DiffTabSurface::DiffView,
            diff_state,
            file_preview: None,
            file_preview_wrap: false,
            file_preview_render_markdown: true,
            expanded_file_dirs: initial_expanded_file_dirs,
            expanded_file_dirs_workspace: initial_expanded_dirs_ws,
            next_file_preview_req_id: 0,
            active_file_preview_req_id: 0,
            loading_file_path: None,
            file_preview_error: None,
            session_tree_errors: HashMap::new(),
            session_tree_loading: HashSet::new(),
            session_tree_error_details_open: HashSet::new(),
            expanded_tools: HashSet::new(),
            expanded_tool_groups: HashSet::new(),
            expanded_thinking: HashSet::new(),
            expanded_sandboxes: HashSet::new(),
            _subscriptions: vec![
                composer_sub,
                model_search_sub,
                file_search_sub,
                history_search_sub,
                rename_sub,
                appearance_sub,
            ],
        };
        view.attach_resizable_subscription(cx);
        view.sync_diff_state(cx);
        view.sync_approval_inputs(window, cx);
        view.sync_settings_view(cx);
        view
    }

    /// Return the currently active resolved UI locale (for native menu bar synchronization).
    pub fn current_locale(&self) -> ResolvedLocale {
        self.locale
    }

    pub fn creating_session_harness(&self) -> Option<&HarnessKind> {
        self.lifecycle.creating_session_harness.as_ref()
    }

    pub fn creation_error(&self) -> Option<&(HarnessKind, String)> {
        self.lifecycle.creation_error.as_ref()
    }

    pub fn resuming_session(&self) -> Option<(&SessionId, &str)> {
        self.lifecycle.resuming_session_id.as_ref().map(|id| {
            (
                id,
                self.lifecycle
                    .resuming_session_title
                    .as_deref()
                    .unwrap_or(""),
            )
        })
    }

    pub fn resume_error(&self) -> Option<&(HistoricalSessionEntry, String)> {
        self.lifecycle.resume_error.as_ref()
    }

    pub fn loading_file_path(&self) -> Option<&Path> {
        self.loading_file_path.as_deref()
    }

    pub fn file_preview_error(&self) -> Option<&(PathBuf, String)> {
        self.file_preview_error.as_ref()
    }

    pub fn session_tree_error(&self, session_id: &SessionId) -> Option<&str> {
        self.session_tree_errors.get(session_id).map(String::as_str)
    }

    pub fn is_session_tree_loading(&self, session_id: &SessionId) -> bool {
        self.session_tree_loading.contains(session_id)
    }

    pub fn prompt_send_error(&self, session_id: &SessionId) -> Option<&str> {
        self.prompt_send_errors.get(session_id).map(String::as_str)
    }

    pub fn is_inspector_expanded(&self) -> bool {
        self.inspector_expanded
    }

    fn has_inspector_activity(&self) -> bool {
        compute_has_inspector_activity(
            !self.workspace_diffs.is_empty(),
            self.file_preview.is_some() || self.loading_file_path.is_some(),
            !self.state.approval_inbox.items().is_empty(),
        )
    }

    /// Apply persisted layout, locale, theme, and harness preferences onto the cockpit view.
    pub fn apply_preferences(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        let sanitized = prefs.clone().sanitized();
        let next_locale = resolve_locale(sanitized.language);
        let send_on_enter = sanitized.send_on_enter;

        // 首页无活跃会话/变更且用户未手动展开时保持右栏收起，避免空状态喧宾夺主。
        let target_inspector_visible = match self.inspector_user_override {
            Some(explicit) => explicit,
            None => sanitized.inspector_visible && self.has_inspector_activity(),
        };

        let layout_changed = (self.sidebar_width - sanitized.sidebar_width).abs() > 0.5
            || self.sidebar_visible != sanitized.sidebar_visible
            || (self.inspector_width - sanitized.inspector_width).abs() > 0.5
            || self.inspector_visible != target_inspector_visible;

        self.sidebar_width = sanitized.sidebar_width;
        self.sidebar_visible = sanitized.sidebar_visible;
        self.inspector_width = sanitized.inspector_width;
        self.inspector_visible = target_inspector_visible;
        let prev_harness = self.selected_new_harness.clone();
        let prev_default_thinking = self
            .preferences
            .default_model_for(&prev_harness)
            .and_then(|sel| sel.thinking_level);
        if let Some(ref default_harness) = sanitized.default_harness {
            self.selected_new_harness = default_harness.clone();
        }
        let next_default_thinking = sanitized
            .default_model_for(&self.selected_new_harness)
            .and_then(|sel| sel.thinking_level);
        // Only adopt default-model thinking when the harness or its configured default thinking
        // actually changed (e.g. initial load or Settings edit), never clobbering an explicit
        // pre-session thinking override on unrelated `PreferencesUpdated` events.
        if let Some(def_thinking) = next_default_thinking
            && (self.selected_new_harness != prev_harness
                || next_default_thinking != prev_default_thinking)
        {
            self.pre_session_thinking = def_thinking;
        }
        self.locale = next_locale;
        self.preferences = sanitized;

        self.composer_state.update(cx, |ta, cx| {
            ta.set_submit_on_enter(send_on_enter, cx);
        });
        self.terminal_view.update(cx, |tv, cx| {
            tv.set_locale(next_locale, cx);
        });
        if layout_changed {
            self.rebuild_resizable_state(cx);
        }
        self.sync_settings_view(cx);
        cx.notify();
    }

    /// Apply preferences when a `&mut Window` is available (also updates live input placeholders and theme).
    pub fn apply_preferences_in_window(
        &mut self,
        prefs: &Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_theme = self.preferences.theme_mode;
        self.apply_preferences(prefs, cx);
        if self.preferences.theme_mode != prev_theme
            || self.preferences.theme_mode == amazme_core::ThemePreference::System
        {
            set_theme_preference_in_window(self.preferences.theme_mode, window, cx);
        }
        self.refresh_localized_placeholders(window, cx);
    }

    fn apply_and_persist_preferences(
        &mut self,
        prefs: Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sanitized = prefs.sanitized();
        set_theme_preference_in_window(sanitized.theme_mode, window, cx);
        self.apply_preferences(&sanitized, cx);
        self.refresh_localized_placeholders(window, cx);
        self.send_cmd(UiCommand::UpdatePreferences(Box::new(sanitized)));
        cx.notify();
    }

    fn refresh_localized_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = strings(self.locale);
        let composer_ph = if self.preferences.send_on_enter {
            t.composer_placeholder_enter
        } else {
            t.composer_placeholder_cmd_enter
        };
        self.composer_state.update(cx, |ta, cx| {
            ta.set_placeholder(composer_ph, window, cx);
        });
        self.model_search_input.update(cx, |inp, cx| {
            inp.set_placeholder(t.composer_model_search, window, cx);
        });
        self.file_search_input.update(cx, |inp, cx| {
            inp.set_placeholder(t.inspector_files_search, window, cx);
        });
        self.history_search_input.update(cx, |inp, cx| {
            inp.set_placeholder(t.sidebar_history_search_placeholder, window, cx);
        });
        self.rename_input.update(cx, |inp, cx| {
            inp.set_placeholder(t.sidebar_rename_placeholder, window, cx);
        });
        self.settings_view.update(cx, |sv, cx| {
            sv.refresh_placeholders(window, cx);
        });
    }

    fn flattened_model_catalog(&self) -> Vec<ModelCatalogEntry> {
        let mut out = Vec::new();
        for entries in self.state.model_catalog.values() {
            for entry in entries {
                if !out.iter().any(|e: &ModelCatalogEntry| {
                    e.provider == entry.provider && e.model_id == entry.model_id
                }) {
                    out.push(entry.clone());
                }
            }
        }
        out
    }

    fn sync_settings_view(&self, cx: &mut Context<Self>) {
        let locale = self.locale;
        let prefs = self.preferences.clone();
        let harnesses = self.state.discovered_harnesses.clone();
        let providers = self.state.providers.clone();
        let catalog = self.flattened_model_catalog();
        let bridge_env = self.bridge_env.clone();
        self.settings_view.update(cx, |sv, cx| {
            sv.sync_data(locale, prefs, harnesses, providers, catalog, bridge_env, cx);
        });
    }

    /// Open the centered 2-column Settings Dialog (reusing the persistent `Entity<SettingsView>`).
    pub fn open_settings(
        &mut self,
        tab: Option<SettingsTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target_tab) = tab {
            self.settings_view.update(cx, |sv, cx| {
                sv.set_tab(target_tab, cx);
            });
        }
        self.sync_settings_view(cx);
        self.send_cmd(UiCommand::RefreshProviders);
        if window.has_active_dialog(cx) {
            return;
        }
        let view = self.settings_view.clone();
        window.open_dialog(cx, move |dialog, window, _| {
            let vp = window.viewport_size();
            let w = (f32::from(vp.width) - 48.0).clamp(520.0, 840.0);
            let h = (f32::from(vp.height) - 48.0).clamp(360.0, 620.0);
            dialog
                .centered()
                .w(px(w))
                .h(px(h))
                .p_0()
                .overlay(true)
                .overlay_closable(true)
                .keyboard(true)
                .close_button(false)
                .on_close(|_, _, _| {})
                .content({
                    let v = view.clone();
                    move |content, _, _| content.size_full().p_0().child(v.clone())
                })
        });
    }

    /// Launch the native OS directory picker (`NSOpenPanel` on macOS) to add a workspace folder.
    fn pick_workspace_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = strings(self.locale);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t.sidebar_open_folder_prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |view, _, cx| {
                    view.add_workspace_path(dir, cx);
                });
            }
        })
        .detach();
    }

    fn add_workspace_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.clear_workspace_transient_state();
        let entry = WorkspaceEntry::from_path(&path);
        let entry_id = entry.id.clone();
        self.state.add_workspace(entry);
        let target_id = self
            .state
            .workspaces
            .iter()
            .find(|w| w.path == path)
            .map(|w| w.id.clone())
            .unwrap_or(entry_id);
        self.state.select_workspace(&target_id);
        self.sync_diff_state(cx);
        self.send_cmd(UiCommand::AddWorkspace { path: path.clone() });
        self.send_cmd(UiCommand::ListWorkspaceFiles {
            workspace_path: Some(path),
        });
        cx.notify();
    }

    fn sync_approval_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = strings(self.locale);
        let active_ids: HashSet<String> = self
            .state
            .approval_inbox
            .items()
            .iter()
            .map(|item| item.request.id.clone())
            .collect();

        self.composer_approval_inputs
            .retain(|req_id, _| active_ids.contains(req_id));
        self.composer_approval_input_subs
            .retain(|req_id, _| active_ids.contains(req_id));
        self.inspector_approval_inputs
            .retain(|req_id, _| active_ids.contains(req_id));
        self.inspector_approval_input_subs
            .retain(|req_id, _| active_ids.contains(req_id));

        let pending_snapshot: Vec<_> = self.state.approval_inbox.items().to_vec();
        for item in pending_snapshot {
            let req_id = item.request.id.clone();
            let placeholder = item
                .request
                .placeholder
                .clone()
                .unwrap_or_else(|| t.approval_reply_placeholder.to_owned());

            // Keep distinct InputState entities for Composer takeover vs Inspector Inbox so the same
            // Entity<InputState> is never mounted twice in the same GPUI frame.
            if !self.composer_approval_inputs.contains_key(&req_id) {
                let ph = placeholder.clone();
                let input_entity = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
                let sid = item.request.session_id.clone();
                let rid = req_id.clone();
                let kind = item.request.kind;
                let sub = cx.subscribe_in(
                    &input_entity,
                    window,
                    move |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_approval_reply(
                                sid.clone(),
                                rid.clone(),
                                kind,
                                true,
                                window,
                                cx,
                            );
                        }
                    },
                );
                self.composer_approval_inputs
                    .insert(req_id.clone(), input_entity);
                self.composer_approval_input_subs
                    .insert(req_id.clone(), sub);
            }

            if !self.inspector_approval_inputs.contains_key(&req_id) {
                let input_entity =
                    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                let sid = item.request.session_id.clone();
                let rid = req_id.clone();
                let kind = item.request.kind;
                let sub = cx.subscribe_in(
                    &input_entity,
                    window,
                    move |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_approval_reply(
                                sid.clone(),
                                rid.clone(),
                                kind,
                                false,
                                window,
                                cx,
                            );
                        }
                    },
                );
                self.inspector_approval_inputs
                    .insert(req_id.clone(), input_entity);
                self.inspector_approval_input_subs.insert(req_id, sub);
            }
        }
    }

    fn submit_approval_reply(
        &mut self,
        session_id: SessionId,
        request_id: String,
        kind: ApprovalKind,
        from_composer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let primary = if from_composer {
            &self.composer_approval_inputs
        } else {
            &self.inspector_approval_inputs
        };
        let secondary = if from_composer {
            &self.inspector_approval_inputs
        } else {
            &self.composer_approval_inputs
        };
        let text = primary
            .get(&request_id)
            .map(|inp| inp.read(cx).value().trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                secondary
                    .get(&request_id)
                    .map(|inp| inp.read(cx).value().trim().to_owned())
            })
            .unwrap_or_default();
        if let Some(inp) = self.composer_approval_inputs.get(&request_id) {
            inp.update(cx, |i, cx| i.set_value("", window, cx));
        }
        if let Some(inp) = self.inspector_approval_inputs.get(&request_id) {
            inp.update(cx, |i, cx| i.set_value("", window, cx));
        }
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
        self.state.resolve_approval(&request_id, outcome);
        self.send_cmd(UiCommand::ResolveApproval {
            session_id,
            decision,
        });
        self.sync_approval_inputs(window, cx);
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
                    if this.last_effective_show_sidebar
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
                        && !this.inspector_expanded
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
            sidebar_visible: self.sidebar_visible,
            inspector_visible: self.inspector_visible,
        });
    }

    fn set_sidebar_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.sidebar_visible != visible {
            self.sidebar_visible = visible;
            self.preferences.sidebar_visible = visible;
            self.rebuild_resizable_state(cx);
            self.persist_layout();
        }
    }

    fn set_inspector_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.set_inspector_visible_with_source(visible, true, cx);
    }

    fn set_inspector_visible_with_source(
        &mut self,
        visible: bool,
        user_initiated: bool,
        cx: &mut Context<Self>,
    ) {
        if user_initiated {
            self.inspector_user_override = Some(visible);
        }
        if !visible && self.inspector_expanded {
            self.inspector_expanded = false;
            self.terminal_view.update(cx, |tv, cx| {
                tv.set_expanded(false, cx);
            });
        }
        if self.inspector_visible != visible {
            self.inspector_visible = visible;
            if user_initiated {
                self.preferences.inspector_visible = visible;
                self.persist_layout();
            }
            self.rebuild_resizable_state(cx);
        }
    }

    fn maybe_auto_open_inspector(&mut self, cx: &mut Context<Self>) {
        if self.inspector_user_override == Some(false) {
            return;
        }
        if !self.inspector_visible && self.preferences.inspector_visible {
            self.set_inspector_visible_with_source(true, false, cx);
        }
    }

    fn toggle_inspector_expanded(&mut self, cx: &mut Context<Self>) {
        let next = !self.inspector_expanded;
        self.inspector_expanded = next;
        if next && !self.inspector_visible {
            self.inspector_visible = true;
            self.inspector_user_override = Some(true);
        }
        self.terminal_view.update(cx, |tv, cx| {
            tv.set_expanded(next, cx);
        });
        self.rebuild_resizable_state(cx);
        cx.notify();
    }

    fn timeline_scroll_handle_for(&mut self, session_id: &SessionId) -> ScrollHandle {
        self.timeline_scroll_handles
            .entry(session_id.clone())
            .or_default()
            .clone()
    }

    fn active_timeline_scroll_handle(&mut self) -> ScrollHandle {
        if let Some(sid) = self.state.active_session_id.clone() {
            self.timeline_scroll_handle_for(&sid)
        } else {
            self.fallback_timeline_scroll_handle.clone()
        }
    }

    fn workspace_matches_active(&self, workspace_path: Option<&Path>) -> bool {
        let active = self.state.active_workspace().map(|w| w.path.as_path());
        match (workspace_path.filter(|p| !p.as_os_str().is_empty()), active) {
            (None, None) => true,
            (Some(incoming), Some(cur)) => paths_match_workspace(incoming, cur),
            _ => false,
        }
    }

    fn clear_workspace_transient_state(&mut self) {
        self.next_file_preview_req_id = self.next_file_preview_req_id.saturating_add(1);
        self.active_file_preview_req_id = self.next_file_preview_req_id;
        self.file_preview = None;
        self.loading_file_path = None;
        self.file_preview_error = None;
        self.state.desktop_context.active_file = None;
        self.workspace_diffs.clear();
        self.selected_diff_path = None;
        self.history_loading = false;
        if self.diff_surface == DiffTabSurface::FilePreview {
            self.diff_surface = DiffTabSurface::DiffView;
        }
    }

    fn request_workspace_file_preview(&mut self, path: PathBuf, line: Option<u32>) {
        self.next_file_preview_req_id = self.next_file_preview_req_id.saturating_add(1);
        let request_id = self.next_file_preview_req_id;
        self.active_file_preview_req_id = request_id;
        self.loading_file_path = Some(path.clone());
        self.file_preview_error = None;
        self.send_cmd(UiCommand::ReadWorkspaceFile {
            request_id,
            path,
            line,
        });
    }

    fn close_file_preview(&mut self, cx: &mut Context<Self>) {
        // Bump request id so any stale async read in flight is discarded.
        self.next_file_preview_req_id = self.next_file_preview_req_id.saturating_add(1);
        self.active_file_preview_req_id = self.next_file_preview_req_id;
        if let Some(prev) = self.file_preview.take()
            && self.state.desktop_context.active_file.as_ref() == Some(&prev.path)
        {
            self.state.desktop_context.active_file = None;
        }
        self.loading_file_path = None;
        self.file_preview_error = None;
        if self.diff_surface == DiffTabSurface::FilePreview
            && !self.state.workspace_files.is_empty()
        {
            self.diff_surface = DiffTabSurface::FilesBrowser;
        }
        self.send_cmd(UiCommand::ClearActiveFilePreview);
        cx.notify();
    }

    fn jump_user_message(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(sid) = self.state.active_session_id.clone() else {
            return;
        };
        let Some(session) = self.state.session(&sid) else {
            return;
        };
        let user_indices = collect_user_timeline_item_indices(&session.entries);
        let handle = self.timeline_scroll_handle_for(&sid);
        let (top_ix, _) = handle.logical_scroll_top();
        if let Some(target_idx) = next_user_message_item_index(&user_indices, top_ix, delta) {
            handle.scroll_to_top_of_item(target_idx);
            cx.notify();
        }
    }

    fn request_session_tree(&mut self, session_id: SessionId) {
        self.session_tree_errors.remove(&session_id);
        self.session_tree_error_details_open.remove(&session_id);
        self.session_tree_loading.insert(session_id.clone());
        self.send_cmd(UiCommand::LoadSessionTree { session_id });
    }

    fn resume_historical_session(
        &mut self,
        entry: HistoricalSessionEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.lifecycle.begin_resume(&entry) {
            if let Some(msg) = self.lifecycle.busy_toast_message(self.locale) {
                window.push_notification(Notification::info(msg), cx);
            }
            cx.notify();
            return;
        }
        self.pending_selected_session = None;
        self.send_cmd(UiCommand::ResumeHistoricalSession { entry });
        cx.notify();
    }

    fn dispatch_prompt_optimistic(&mut self, session_id: SessionId, request: PromptRequest) {
        self.next_local_prompt_seq = self.next_local_prompt_seq.saturating_add(1);
        let local_entry_id = format!("local-pending-{}", self.next_local_prompt_seq);
        let (prev_status, baseline_entry_count) = self
            .state
            .session(&session_id)
            .map(|s| {
                let real_count = s
                    .entries
                    .iter()
                    .filter(|e| !e.id.starts_with("local-pending-"))
                    .count();
                (s.summary.status, real_count)
            })
            .unwrap_or((SessionStatus::Idle, 0));
        if let Some(session) = self.state.session_mut(&session_id) {
            session.entries.push(TimelineEntry {
                id: local_entry_id.clone(),
                session_id: session_id.clone(),
                parent_id: None,
                timestamp: chrono::Utc::now(),
                kind: TimelineEntryKind::UserMessage {
                    text: request.message.clone(),
                    attachments: request.attachments.clone(),
                    mode: request.mode,
                },
            });
            session.summary.status = SessionStatus::Streaming;
            session.error_banner = None;
        }
        self.in_flight_prompts
            .entry(session_id.clone())
            .or_default()
            .push(InFlightPrompt {
                local_id: local_entry_id,
                request: request.clone(),
                baseline_entry_count,
            });
        self.in_flight_prev_status
            .entry(session_id.clone())
            .or_insert(prev_status);
        self.prompt_send_errors.remove(&session_id);
        self.failed_prompt_drafts.remove(&session_id);
        let handle = self.timeline_scroll_handle_for(&session_id);
        handle.scroll_to_bottom();
        self.send_cmd(UiCommand::SendPrompt {
            session_id,
            request,
        });
    }

    /// 当后端推送全量 `StateUpdated` 时，按 FIFO 队列保留尚未被真实事件替换的本地乐观用户消息与等待态，
    /// 并保留尚未被用户忽略或重发清除的本地发送失败横幅（含待恢复草稿提示）。
    fn preserve_in_flight_prompts_after_snapshot(&mut self) {
        let sids: Vec<SessionId> = self.in_flight_prompts.keys().cloned().collect();
        for sid in sids {
            let Some(session) = self.state.session_mut(&sid) else {
                self.in_flight_prompts.remove(&sid);
                self.in_flight_prev_status.remove(&sid);
                continue;
            };
            let Some(queue) = self.in_flight_prompts.get_mut(&sid) else {
                continue;
            };
            reconcile_in_flight_queue(&mut session.entries, &sid, queue);
            if queue.is_empty() {
                self.in_flight_prompts.remove(&sid);
                self.in_flight_prev_status.remove(&sid);
            } else if session.summary.status == SessionStatus::Idle {
                session.summary.status = SessionStatus::Streaming;
            }
        }

        let err_sids: Vec<SessionId> = self.prompt_send_errors.keys().cloned().collect();
        for sid in err_sids {
            let Some(msg) = self.prompt_send_errors.get(&sid).cloned() else {
                continue;
            };
            let has_saved_draft = self.failed_prompt_drafts.contains_key(&sid);
            if let Some(session) = self.state.session_mut(&sid)
                && session.error_banner.is_none()
            {
                session.error_banner = Some(SessionErrorBanner {
                    code: if has_saved_draft {
                        "prompt_send_failed_saved".to_owned()
                    } else {
                        "prompt_send_failed".to_owned()
                    },
                    message: msg,
                    recoverable: true,
                    timestamp: chrono::Utc::now(),
                });
            }
        }
    }

    fn is_timeline_near_bottom(&self) -> bool {
        let Some(handle) = self
            .state
            .active_session_id
            .as_ref()
            .and_then(|sid| self.timeline_scroll_handles.get(sid))
        else {
            return true;
        };
        let max_y = f32::from(handle.max_offset().y);
        if max_y <= 1.0 {
            return true;
        }
        let cur_y = f32::from(handle.offset().y);
        (max_y + cur_y) <= 48.0
    }

    fn active_session_capabilities(&self) -> HarnessCapabilities {
        let target_harness = self
            .state
            .active_session()
            .map(|s| &s.summary.harness)
            .unwrap_or(&self.selected_new_harness);
        if let Some(found) = self
            .state
            .discovered_harnesses
            .iter()
            .find(|h| &h.kind == target_harness)
        {
            return found.capabilities;
        }
        match target_harness {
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

    /// Merge live session models with the stateless global model catalog so model picking
    /// works seamlessly BOTH before and during sessions.
    fn merged_available_models(&self) -> Vec<ModelOption> {
        let mut out: Vec<ModelOption> = Vec::new();
        if let Some(sid) = self.state.active_session_id.as_ref()
            && let Some(live) = self.session_models.get(sid)
        {
            for m in live {
                if !out
                    .iter()
                    .any(|e| e.provider == m.provider && e.model_id == m.model_id)
                {
                    out.push(m.clone());
                }
            }
        }
        for entries in self.state.model_catalog.values() {
            for entry in entries {
                if !out
                    .iter()
                    .any(|e| e.provider == entry.provider && e.model_id == entry.model_id)
                {
                    out.push(ModelOption::from(entry));
                }
            }
        }
        out
    }

    /// Push a [`UiEvent`] from `amazme-app` into the cockpit view and trigger a GPUI re-render.
    pub fn apply_ui_event(&mut self, event: UiEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            UiEvent::StateUpdated(mut next_state) => {
                let prev_active_sid = self.state.active_session_id.clone();
                let prev_session_ids: HashSet<SessionId> = self
                    .state
                    .sessions
                    .iter()
                    .map(|s| s.summary.id.clone())
                    .collect();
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

                // Guard against in-flight stale snapshots flashing back to a previous session
                // right after the user optimistically switched sessions locally.
                if let Some(pending_sid) = self.pending_selected_session.clone() {
                    let backend_activated_brand_new = next_state
                        .active_session_id
                        .as_ref()
                        .is_some_and(|id| !prev_session_ids.contains(id));
                    if next_state.active_session_id.as_ref() == Some(&pending_sid)
                        || backend_activated_brand_new
                    {
                        self.pending_selected_session = None;
                    } else if next_state.session(&pending_sid).is_some() {
                        next_state.select_session(&pending_sid);
                    } else {
                        self.pending_selected_session = None;
                    }
                }

                self.state = *next_state;
                let live_ids: HashSet<SessionId> = self
                    .state
                    .sessions
                    .iter()
                    .map(|s| s.summary.id.clone())
                    .collect();
                self.timeline_scroll_handles
                    .retain(|sid, _| live_ids.contains(sid));
                self.prompt_send_errors
                    .retain(|sid, _| live_ids.contains(sid));
                self.failed_prompt_drafts
                    .retain(|sid, _| live_ids.contains(sid));
                self.preserve_in_flight_prompts_after_snapshot();
                if self.expanded_file_dirs.is_empty() && !self.state.workspace_files.is_empty() {
                    self.expanded_file_dirs = default_expanded_dirs(&self.state.workspace_files);
                    self.expanded_file_dirs_workspace =
                        self.state.active_workspace().map(|w| w.path.clone());
                }

                self.lifecycle
                    .on_state_updated(&self.state, &prev_session_ids);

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

                if let Some(sid) = self.state.active_session_id.clone()
                    && let Some(queued_prompt) = self.pending_initial_prompt.take()
                {
                    self.dispatch_prompt_optimistic(sid, queued_prompt);
                }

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

                if self.state.active_session_id != prev_active_sid {
                    if let Some(next_sid) = self.state.active_session_id.clone()
                        && !self.timeline_scroll_handles.contains_key(&next_sid)
                    {
                        let handle = self.timeline_scroll_handle_for(&next_sid);
                        handle.scroll_to_bottom();
                    }
                } else if let Some(active_sid) = self.state.active_session_id.clone() {
                    let next_entry_count = self
                        .state
                        .session(&active_sid)
                        .map(|s| s.entries.len())
                        .unwrap_or(0);
                    if stick && next_entry_count > prev_entry_count {
                        let handle = self.timeline_scroll_handle_for(&active_sid);
                        handle.scroll_to_bottom();
                    }
                }

                self.sync_approval_inputs(window, cx);
                self.sync_settings_view(cx);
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
                let approval_requested = matches!(ev.kind, HarnessEventKind::ApprovalRequested(_));
                let affects_approvals = approval_requested
                    || matches!(ev.kind, HarnessEventKind::ApprovalResolved { .. });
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
                let ev_sid = ev.session_id.clone();
                let is_active = self.state.active_session_id.as_ref() == Some(&ev_sid);
                let session_existed_before = self.state.session(&ev_sid).is_some();

                // 当收到匹配的真实 UserMessage 时按 FIFO 队列移除对应本地乐观条目；会话结束时清理在途标记。
                match &ev.kind {
                    HarnessEventKind::TimelineAppended(entry) => {
                        if let TimelineEntryKind::UserMessage { text, .. } = &entry.kind
                            && let Some(session) = self.state.session_mut(&ev_sid)
                            && let Some(queue) = self.in_flight_prompts.get_mut(&ev_sid)
                        {
                            confirm_in_flight_on_user_message(&mut session.entries, queue, text);
                            if queue.is_empty() {
                                self.in_flight_prompts.remove(&ev_sid);
                                self.in_flight_prev_status.remove(&ev_sid);
                            }
                        }
                    }
                    HarnessEventKind::SessionStateChanged(summary) => {
                        self.lifecycle
                            .on_early_harness_session_state(summary, session_existed_before);
                        if matches!(
                            summary.status,
                            SessionStatus::Idle
                                | SessionStatus::Error
                                | SessionStatus::Disconnected
                        ) {
                            self.in_flight_prompts.remove(&ev_sid);
                            self.in_flight_prev_status.remove(&ev_sid);
                        }
                    }
                    _ => {}
                }

                self.state.apply_harness_event(*ev);

                if approval_requested {
                    self.maybe_auto_open_inspector(cx);
                }
                if affects_diff && is_active {
                    self.sync_diff_state(cx);
                }
                if affects_approvals {
                    self.sync_approval_inputs(window, cx);
                }
                if stick && is_active {
                    let handle = self.timeline_scroll_handle_for(&ev_sid);
                    handle.scroll_to_bottom();
                }
            }
            UiEvent::BridgeActionReceived(action) => {
                self.handle_bridge_action(action, window, cx);
            }
            UiEvent::GitDiffLoaded {
                workspace_path,
                files,
            } => {
                if !self.workspace_matches_active(Some(workspace_path.as_path())) {
                    return;
                }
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
            UiEvent::FilePreviewLoaded {
                request_id,
                preview,
            } => {
                if request_id != self.active_file_preview_req_id {
                    return;
                }
                self.loading_file_path = None;
                self.file_preview_error = None;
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
                if is_markdown_path(&preview.path) {
                    self.file_preview_render_markdown = should_auto_render_markdown(
                        &preview.path,
                        preview.line,
                        preview.content.len(),
                    );
                }
                let show_rendered_md =
                    is_markdown_path(&preview.path) && self.file_preview_render_markdown;
                self.file_preview = Some(preview);
                self.set_inspector_visible_with_source(true, false, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::FilePreview;
                if let Some(ln) = scroll_line
                    && !show_rendered_md
                {
                    let target_idx = (ln as usize).saturating_sub(4);
                    self.preview_scroll_handle.scroll_to_top_of_item(target_idx);
                } else {
                    self.preview_scroll_handle.set_offset(point(px(0.), px(0.)));
                }
            }
            UiEvent::FilePreviewFailed {
                request_id,
                path,
                message,
            } => {
                if request_id != self.active_file_preview_req_id {
                    return;
                }
                self.loading_file_path = None;
                self.file_preview_error = Some((path, message));
            }
            UiEvent::SessionTreeLoaded { session_id, tree } => {
                self.session_tree_loading.remove(&session_id);
                self.session_tree_errors.remove(&session_id);
                self.session_tree_error_details_open.remove(&session_id);
                if let Some(session) = self.state.session_mut(&session_id) {
                    session.session_tree = Some(tree);
                }
            }
            UiEvent::SessionTreeFailed {
                session_id,
                message,
            } => {
                self.session_tree_loading.remove(&session_id);
                self.session_tree_errors.insert(session_id, message);
            }
            UiEvent::PromptSendFailed {
                session_id,
                request,
                message,
            } => {
                let mut removed_local_id = None;
                let mut queue_now_empty = true;
                if let Some(queue) = self.in_flight_prompts.get_mut(&session_id) {
                    let pos = queue
                        .iter()
                        .position(|item| {
                            item.request.message == request.message
                                && item.request.mode == request.mode
                        })
                        .or_else(|| (!queue.is_empty()).then_some(0));
                    if let Some(idx) = pos {
                        removed_local_id = Some(queue.remove(idx).local_id);
                    }
                    queue_now_empty = queue.is_empty();
                    if queue_now_empty {
                        self.in_flight_prompts.remove(&session_id);
                    }
                }
                let prev_status = if queue_now_empty {
                    self.in_flight_prev_status
                        .remove(&session_id)
                        .unwrap_or(SessionStatus::Idle)
                } else {
                    SessionStatus::Streaming
                };

                let is_active = self.state.active_session_id.as_ref() == Some(&session_id);
                let composer_empty = self.composer_state.read(cx).value().trim().is_empty();
                let restored_directly = is_active && composer_empty;
                let banner_msg = if restored_directly {
                    message
                } else {
                    let preview: String = request.message.trim().chars().take(48).collect();
                    match self.locale {
                        ResolvedLocale::ZhCn => {
                            format!("{message}（未覆写当前草稿，失败内容：「{preview}」）")
                        }
                        ResolvedLocale::EnUs => {
                            format!("{message} (current draft preserved; failed: \"{preview}\")")
                        }
                    }
                };
                if let Some(session) = self.state.session_mut(&session_id) {
                    if let Some(local_id) = removed_local_id {
                        session.entries.retain(|e| e.id != local_id);
                    }
                    if queue_now_empty {
                        session.summary.status = prev_status;
                    }
                    session.error_banner = Some(SessionErrorBanner {
                        code: if restored_directly {
                            "prompt_send_failed".to_owned()
                        } else {
                            "prompt_send_failed_saved".to_owned()
                        },
                        message: banner_msg.clone(),
                        recoverable: true,
                        timestamp: chrono::Utc::now(),
                    });
                }
                self.prompt_send_errors
                    .insert(session_id.clone(), banner_msg);
                if restored_directly {
                    self.failed_prompt_drafts.remove(&session_id);
                    self.restore_queued_prompt(request, window, cx);
                } else {
                    self.failed_prompt_drafts.insert(session_id, request);
                }
            }
            UiEvent::SessionResumed {
                requested_id,
                session_id,
            } => {
                self.lifecycle
                    .on_session_resumed(&requested_id, &session_id);
            }
            UiEvent::SessionResumeFailed {
                entry_id,
                title,
                message,
            } => {
                let fallback_workspace = self
                    .state
                    .active_workspace()
                    .map(|w| w.path.clone())
                    .unwrap_or_default();
                self.lifecycle.on_session_resume_failed(
                    entry_id,
                    title,
                    message,
                    self.selected_new_harness.clone(),
                    fallback_workspace,
                );
                if let Some(queued) = self.pending_initial_prompt.take() {
                    self.restore_queued_prompt(queued, window, cx);
                }
            }
            UiEvent::AvailableModelsLoaded { session_id, models } => {
                if !models.is_empty()
                    && let Some(sid) = session_id.or_else(|| self.state.active_session_id.clone())
                {
                    self.session_models.insert(sid, models);
                }
            }
            UiEvent::ModelCatalogLoaded(catalog) => {
                self.state.set_harness_models("default", catalog);
                self.sync_settings_view(cx);
            }
            UiEvent::ProvidersLoaded(providers) => {
                self.state.set_providers(providers);
                self.sync_settings_view(cx);
            }
            UiEvent::HistoricalSessionsLoaded {
                workspace_path,
                entries,
            } => {
                if !self.workspace_matches_active(workspace_path.as_deref()) {
                    return;
                }
                self.history_loading = false;
                self.state.set_historical_sessions(entries);
            }
            UiEvent::WorkspaceFilesLoaded {
                workspace_path,
                files,
            } => {
                if !self.workspace_matches_active(Some(workspace_path.as_path())) {
                    return;
                }
                let workspace_changed =
                    self.expanded_file_dirs_workspace.as_ref() != Some(&workspace_path);
                self.state.set_workspace_files(files);
                if workspace_changed || self.expanded_file_dirs.is_empty() {
                    self.expanded_file_dirs = default_expanded_dirs(&self.state.workspace_files);
                    self.expanded_file_dirs_workspace = Some(workspace_path);
                }
            }
            UiEvent::PreferencesUpdated(prefs) => {
                self.apply_preferences_in_window(&prefs, window, cx);
            }
            UiEvent::HarnessTestCompleted {
                harness_slug,
                ok,
                message,
            } => {
                let ntype = if ok {
                    NotificationType::Success
                } else {
                    NotificationType::Error
                };
                window.push_notification(
                    Notification::new()
                        .with_type(ntype)
                        .message(message.clone()),
                    cx,
                );
                self.settings_view.update(cx, |sv, cx| {
                    sv.record_harness_test_result(harness_slug, ok, message, cx);
                });
            }
            UiEvent::SessionCreated { session_id, .. } => {
                self.lifecycle.on_session_created();
                let target_sid = if self.state.session(&session_id).is_some() {
                    Some(session_id)
                } else {
                    self.state.active_session_id.clone()
                };
                if let Some(sid) = target_sid
                    && let Some(queued_prompt) = self.pending_initial_prompt.take()
                {
                    self.dispatch_prompt_optimistic(sid, queued_prompt);
                }
            }
            UiEvent::SessionCreationFailed { harness, message } => {
                // Runtime already emits the single localized ToastNotification for session creation failure.
                // Restore the queued prompt text, file attachments, and desktop context cleanly.
                self.lifecycle.on_session_creation_failed(harness, message);
                if let Some(queued) = self.pending_initial_prompt.take() {
                    self.restore_queued_prompt(queued, window, cx);
                }
            }
            UiEvent::ToastNotification(toast) => {
                push_toast_notification(&toast, window, cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            BridgeAction::OpenFile { path, line, .. } => {
                self.set_inspector_visible_with_source(true, false, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::FilePreview;
                self.request_workspace_file_preview(path, line);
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
                let toast = ToastNotification {
                    id: format!("bridge-{}", chrono::Utc::now().timestamp_millis()),
                    level: match level {
                        NoticeLevel::Info => ToastLevel::Info,
                        NoticeLevel::Warning => ToastLevel::Warning,
                        NoticeLevel::Error => ToastLevel::Error,
                    },
                    title,
                    body: if body.is_empty() { None } else { Some(body) },
                };
                push_toast_notification(&toast, window, cx);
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
        self.confirm_close_session_id = None;
        self.pending_selected_session = Some(session_id.clone());
        let first_view = !self.timeline_scroll_handles.contains_key(&session_id);
        let handle = self.timeline_scroll_handle_for(&session_id);
        if first_view {
            handle.scroll_to_bottom();
        }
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

    fn restore_queued_prompt(
        &mut self,
        queued: PromptRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore_text = queued.message;
        self.composer_state.update(cx, |input, cx| {
            input.set_value(&restore_text, window, cx);
        });
        for att in queued.attachments {
            if let PromptAttachment::FilePath { path } = att
                && !self.attached_files.contains(&path)
            {
                self.attached_files.push(path);
            }
        }
        if queued.desktop_context.is_some() {
            self.attach_desktop_context = true;
        }
    }

    fn create_session(
        &mut self,
        harness: HarnessKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // 防重入：创建或恢复进行中给出清晰提示而非静默无响应。
        if !self.lifecycle.begin_create(harness.clone()) {
            if let Some(msg) = self.lifecycle.busy_toast_message(self.locale) {
                window.push_notification(Notification::info(msg), cx);
            }
            cx.notify();
            return false;
        }
        self.pending_selected_session = None;
        self.selected_new_harness = harness.clone();
        let workspace_path = self
            .state
            .active_workspace()
            .map(|w| w.path.clone())
            .or_else(|| self.state.desktop_context.active_workspace.clone());
        let preferred_model = self.preferences.default_model_for(&harness).cloned();
        let (provider, model_id) = match preferred_model {
            Some(sel) => (Some(sel.provider), Some(sel.model_id)),
            None => (None, None),
        };
        let thinking_level = Some(self.pre_session_thinking);
        self.send_cmd(UiCommand::CreateSession {
            harness,
            workspace_path,
            title: None,
            provider,
            model_id,
            thinking_level,
        });
        cx.notify();
        true
    }

    fn request_close_session(&mut self, session_id: SessionId, cx: &mut Context<Self>) {
        let is_busy = self.state.session(&session_id).is_some_and(|s| {
            matches!(
                s.summary.status,
                SessionStatus::Streaming | SessionStatus::AwaitingApproval
            )
        });
        if is_busy && self.confirm_close_session_id.as_ref() != Some(&session_id) {
            self.confirm_close_session_id = Some(session_id.clone());
            self.open_session_menu_id = Some(session_id);
            cx.notify();
            return;
        }
        self.confirm_close_session_id = None;
        self.open_session_menu_id = None;
        if self.pending_selected_session.as_ref() == Some(&session_id) {
            self.pending_selected_session = None;
        }
        self.session_models.remove(&session_id);
        self.timeline_scroll_handles.remove(&session_id);
        self.session_tree_errors.remove(&session_id);
        self.session_tree_loading.remove(&session_id);
        self.session_tree_error_details_open.remove(&session_id);
        self.in_flight_prompts.remove(&session_id);
        self.in_flight_prev_status.remove(&session_id);
        self.prompt_send_errors.remove(&session_id);
        self.failed_prompt_drafts.remove(&session_id);
        self.state.remove_session(&session_id);
        self.send_cmd(UiCommand::CloseSession { session_id });
        self.sync_diff_state(cx);
        cx.notify();
    }

    fn start_session_rename(
        &mut self,
        session_id: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_title = self
            .state
            .session(&session_id)
            .map(|s| s.summary.title.clone())
            .unwrap_or_default();
        self.renaming_session_id = Some(session_id);
        self.rename_input.update(cx, |input, cx| {
            input.set_value(&current_title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_session_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session_id) = self.renaming_session_id.take() else {
            return;
        };
        let title = self.rename_input.read(cx).value().trim().to_owned();
        self.rename_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        if !title.is_empty() {
            self.state.rename_session(&session_id, title.clone());
            self.send_cmd(UiCommand::RenameSession { session_id, title });
        }
        cx.notify();
    }

    fn attach_workspace_rel_file(
        &mut self,
        rel_path: String,
        strip_at_mention: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let full_path = self
            .state
            .active_workspace()
            .map(|w| w.path.join(&rel_path))
            .unwrap_or_else(|| PathBuf::from(&rel_path));
        if !self.attached_files.contains(&full_path) {
            self.attached_files.push(full_path);
        }
        if strip_at_mention {
            let current = self.composer_state.read(cx).value().to_string();
            let stripped = strip_trailing_at_mention(&current);
            self.composer_state.update(cx, |ta, cx| {
                ta.set_value(&stripped, window, cx);
                ta.focus(window, cx);
            });
        }
        self.attach_popover_open = false;
        cx.notify();
    }

    fn select_model(
        &mut self,
        provider: String,
        model_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model_popover_open = false;
        let current_thinking = self
            .state
            .active_session()
            .map(|s| s.summary.thinking_level)
            .unwrap_or(self.pre_session_thinking);
        let sel = ModelSelection::new(provider.clone(), model_id.clone())
            .with_thinking_level(Some(current_thinking));
        let target_harness = self
            .state
            .active_session()
            .map(|s| s.summary.harness.clone())
            .unwrap_or_else(|| self.selected_new_harness.clone());

        let mut next_prefs = self.preferences.clone();
        next_prefs.record_recent_model(sel.clone());
        next_prefs.set_default_model(&target_harness, Some(sel));
        self.apply_and_persist_preferences(next_prefs, window, cx);

        if let Some(session_id) = self.state.active_session_id.clone() {
            self.send_cmd(UiCommand::SetModel {
                session_id,
                provider,
                model_id,
            });
        }
        cx.notify();
    }

    fn toggle_favorite_model(
        &mut self,
        provider: String,
        model_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next_prefs = self.preferences.clone();
        next_prefs.toggle_favorite_model(ModelSelection::new(provider, model_id));
        self.apply_and_persist_preferences(next_prefs, window, cx);
    }

    fn set_thinking_level(&mut self, level: ThinkingLevel, cx: &mut Context<Self>) {
        self.thinking_popover_open = false;
        self.pre_session_thinking = level;
        if let Some(session_id) = self.state.active_session_id.clone() {
            self.send_cmd(UiCommand::SetThinkingLevel { session_id, level });
        }
        cx.notify();
    }

    fn set_approval_mode(
        &mut self,
        mode: ApprovalModePreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.permission_popover_open = false;
        if mode == ApprovalModePreset::FullAuto {
            let t = strings(self.locale);
            window.push_notification(
                Notification::warning(t.composer_permission_full_auto_warn),
                cx,
            );
        }
        if let Some(session_id) = self.state.active_session_id.clone() {
            self.send_cmd(UiCommand::SetApprovalMode { session_id, mode });
        } else {
            let mut next_prefs = self.preferences.clone();
            next_prefs.approval_mode = mode;
            self.apply_and_persist_preferences(next_prefs, window, cx);
        }
        cx.notify();
    }

    fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.composer_state.read(cx).value().to_string();
        let text = raw.trim().to_owned();
        if text.is_empty() {
            return;
        }

        // Prevent silently overwriting an already-queued initial prompt while the first session
        // is still booting; keep the user's new draft intact in the composer and notify cleanly.
        if self.state.active_session_id.is_none() && self.pending_initial_prompt.is_some() {
            let msg = match self.locale {
                ResolvedLocale::ZhCn => "会话正在启动，首条消息已排队；当前输入已保留",
                ResolvedLocale::EnUs => {
                    "Session is still starting with your first message queued; current draft kept"
                }
            };
            window.push_notification(Notification::info(msg), cx);
            cx.notify();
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
        let attachments: Vec<PromptAttachment> = std::mem::take(&mut self.attached_files)
            .into_iter()
            .map(|path| PromptAttachment::FilePath { path })
            .collect();

        let Some(session_id) = self.state.active_session_id.clone() else {
            self.pending_initial_prompt = Some(PromptRequest {
                message: text,
                mode: PromptMode::Normal,
                attachments,
                desktop_context,
            });
            if self.create_session(self.selected_new_harness.clone(), window, cx) {
                let t = strings(self.locale);
                window.push_notification(Notification::info(t.composer_starting_session), cx);
            }
            cx.notify();
            return;
        };

        self.state.auto_title_from_prompt(&session_id, &text);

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

        self.dispatch_prompt_optimistic(
            session_id,
            PromptRequest {
                message: text,
                mode,
                attachments,
                desktop_context,
            },
        );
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
            PaletteAction::CreateSession(kind) => {
                self.create_session(kind, window, cx);
            }
            PaletteAction::SelectSession(session_id) => {
                self.select_session_local(session_id, cx);
            }
            PaletteAction::CloseActiveSession => {
                if let Some(sid) = self.state.active_session_id.clone() {
                    self.request_close_session(sid, cx);
                }
            }
            PaletteAction::OpenSettings(tab) => {
                self.open_settings(tab, window, cx);
            }
            PaletteAction::OpenModelPicker => {
                self.open_model_picker(window, cx);
            }
            PaletteAction::AddWorkspace => {
                self.pick_workspace_folder(window, cx);
            }
            PaletteAction::FocusComposer => {
                self.composer_state
                    .update(cx, |ta, cx| ta.focus(window, cx));
            }
            PaletteAction::SwitchLanguage(lang) => {
                let mut next = self.preferences.clone();
                next.language = lang;
                self.apply_and_persist_preferences(next, window, cx);
            }
            PaletteAction::ToggleTheme => {
                let mode = toggle_theme(cx);
                self.preferences.theme_mode = if mode.is_dark() {
                    amazme_core::ThemePreference::Dark
                } else {
                    amazme_core::ThemePreference::Light
                };
                self.send_cmd(UiCommand::ToggleTheme { mode });
                self.sync_settings_view(cx);
            }
            PaletteAction::ToggleSidebar => {
                self.set_sidebar_visible(!self.sidebar_visible, cx);
            }
            PaletteAction::ToggleInspector => {
                self.set_inspector_visible(!self.inspector_visible, cx);
            }
            PaletteAction::OpenInspectorTab(tab) => {
                self.open_inspector_tab(tab, window, cx);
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

    fn open_inspector_tab(
        &mut self,
        tab: InspectorTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_inspector_visible(true, cx);
        self.inspector_tab = tab;
        if tab == InspectorTab::Terminal {
            let handle = self.terminal_view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        } else if tab == InspectorTab::Approvals {
            window.focus(&self.approvals_focus_handle, cx);
        } else if tab == InspectorTab::ContextTree
            && self.active_session_capabilities().supports_tree
            && let Some(sid) = self.state.active_session_id.clone()
        {
            self.request_session_tree(sid);
        }
    }

    fn close_all_composer_popovers(&mut self) {
        self.model_popover_open = false;
        self.thinking_popover_open = false;
        self.permission_popover_open = false;
        self.attach_popover_open = false;
    }

    fn open_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_composer_popovers();
        self.model_popover_open = true;
        self.model_selected_index = 0;
        self.model_list_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        self.model_search_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
            inp.focus(window, cx);
        });
        let harness = self
            .state
            .active_session()
            .map(|s| s.summary.harness.clone())
            .unwrap_or_else(|| self.selected_new_harness.clone());
        self.send_cmd(UiCommand::ListAvailableModels {
            harness: Some(harness),
        });
        cx.notify();
    }

    fn current_ordered_model_items(&self, cx: &App) -> Vec<ModelOption> {
        let available = self.merged_available_models();
        let query = self.model_search_input.read(cx).value().to_string();
        let is_searching = !query.trim().is_empty();
        let filtered: Vec<ModelOption> = fuzzy_filter_models(&available, &query)
            .into_iter()
            .cloned()
            .collect();
        ordered_model_picker_items(
            &filtered,
            &self.preferences.favorite_models,
            &self.preferences.recent_models,
            is_searching,
        )
    }

    fn navigate_model_picker(&mut self, delta: isize, cx: &mut Context<Self>) {
        let available = self.merged_available_models();
        let query = self.model_search_input.read(cx).value().to_string();
        let is_searching = !query.trim().is_empty();
        let filtered: Vec<ModelOption> = fuzzy_filter_models(&available, &query)
            .into_iter()
            .cloned()
            .collect();
        let items = ordered_model_picker_items(
            &filtered,
            &self.preferences.favorite_models,
            &self.preferences.recent_models,
            is_searching,
        );
        let len = items.len();
        if len == 0 {
            self.model_selected_index = 0;
            return;
        }
        let cur = self.model_selected_index.min(len - 1) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.model_selected_index = next;
        if let Some(child_ix) = model_picker_child_index(
            &filtered,
            &self.preferences.favorite_models,
            &self.preferences.recent_models,
            is_searching,
            next,
        ) {
            self.model_list_scroll_handle.scroll_to_item(child_ix);
        }
        cx.notify();
    }

    fn confirm_selected_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.current_ordered_model_items(cx);
        if items.is_empty() {
            return;
        }
        let idx = self.model_selected_index.min(items.len() - 1);
        let picked = &items[idx];
        self.select_model(picked.provider.clone(), picked.model_id.clone(), window, cx);
    }

    fn current_at_mention_matches(&self, cx: &App) -> Vec<String> {
        let text = self.composer_state.read(cx).value().to_string();
        if self.at_mention_dismissed_text.as_deref() == Some(text.as_str()) {
            return Vec::new();
        }
        let Some(query) = extract_at_mention_query(&text) else {
            return Vec::new();
        };
        fuzzy_filter_workspace_files(&self.state.workspace_files, query, 8)
            .into_iter()
            .map(|item| item.rel_path.clone())
            .collect()
    }

    fn dismiss_at_mention(&mut self, cx: &mut Context<Self>) {
        let text = self.composer_state.read(cx).value().to_string();
        self.at_mention_dismissed_text = Some(text);
        self.at_mention_selected_index = 0;
        cx.notify();
    }

    fn has_active_at_mention_matches(&self, cx: &App) -> bool {
        !self.current_at_mention_matches(cx).is_empty()
    }

    fn navigate_at_mention(&mut self, delta: isize, cx: &mut Context<Self>) {
        let matches = self.current_at_mention_matches(cx);
        let len = matches.len();
        if len == 0 {
            self.at_mention_selected_index = 0;
            return;
        }
        let cur = self.at_mention_selected_index.min(len - 1) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.at_mention_selected_index = next;
        cx.notify();
    }

    fn confirm_at_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.current_at_mention_matches(cx);
        if matches.is_empty() {
            return;
        }
        let idx = self.at_mention_selected_index.min(matches.len() - 1);
        let rel_path = matches[idx].clone();
        self.at_mention_selected_index = 0;
        self.attach_workspace_rel_file(rel_path, true, window, cx);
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

    fn resolve_top_pending(&mut self, approve: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.state.approval_inbox.items().first().cloned() else {
            return;
        };
        let is_select_or_input = matches!(
            first.request.kind,
            ApprovalKind::ExtensionSelect | ApprovalKind::ExtensionInput
        );
        if approve && is_select_or_input {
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
        self.sync_approval_inputs(window, cx);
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
        let active_timeline_scroll_handle = self.active_timeline_scroll_handle();
        let viewport_w = f32::from(window.viewport_size().width);
        let pane_layout = compute_cockpit_pane_layout(
            viewport_w,
            self.sidebar_visible,
            self.inspector_visible,
            self.inspector_expanded,
            self.sidebar_width,
            self.inspector_width,
        );
        let layout_key = ((pane_layout.show_sidebar as usize) << 3)
            | ((pane_layout.show_center as usize) << 2)
            | ((self.inspector_visible as usize) << 1)
            | (self.inspector_expanded as usize);
        self.last_effective_show_sidebar = pane_layout.show_sidebar;
        if self.last_layout_key != Some(layout_key) {
            self.last_layout_key = Some(layout_key);
            self.resizable_state.update(cx, |state, _| state.clear());
        }
        let p = palette(cx);
        let t = strings(self.locale);
        let active_session = self.state.active_session();
        let workspace_name = self
            .state
            .active_workspace()
            .map(|w| w.name.as_str())
            .unwrap_or("AmazMe");
        let pending_approvals_count = self.state.approval_inbox.count();
        let dirty_files_count = self
            .workspace_diffs
            .len()
            .max(self.state.desktop_context.git_dirty_count);

        let entity = cx.entity();

        // Titlebar
        let titlebar_el = render_titlebar(
            TitlebarProps {
                workspace_name,
                session_title: active_session.map(|s| s.summary.title.as_str()),
                harness: active_session.map(|s| &s.summary.harness),
                session_status: active_session.map(|s| s.summary.status),
                dirty_files_count,
                pending_approvals: pending_approvals_count,
                sidebar_visible: self.sidebar_visible,
                inspector_visible: self.inspector_visible,
                is_dark: p.is_dark,
                locale: self.locale,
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
                on_open_diff: {
                    let e = entity.clone();
                    Box::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_inspector_tab(InspectorTab::DiffFiles, window, cx);
                            this.diff_surface = DiffTabSurface::DiffView;
                            cx.notify();
                        });
                    })
                },
                on_open_approvals: {
                    let e = entity.clone();
                    Box::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_inspector_tab(InspectorTab::Approvals, window, cx);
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
                            this.preferences.theme_mode = if mode.is_dark() {
                                amazme_core::ThemePreference::Dark
                            } else {
                                amazme_core::ThemePreference::Light
                            };
                            this.send_cmd(UiCommand::ToggleTheme { mode });
                            this.sync_settings_view(cx);
                            cx.notify();
                        });
                    })
                },
            },
        );

        // Sidebar
        let history_search_query = self.history_search_input.read(cx).value().to_string();
        let sidebar_el = if self.sidebar_visible {
            Some(render_sidebar(
                SidebarProps {
                    locale: self.locale,
                    workspaces: &self.state.workspaces,
                    active_workspace_id: self.state.active_workspace_id.as_deref(),
                    selected_new_harness: &self.selected_new_harness,
                    creating_session_harness: self.lifecycle.creating_session_harness.as_ref(),
                    creation_error: self.lifecycle.creation_error.as_ref(),
                    sessions: &self.state.sessions,
                    active_session_id: self.state.active_session_id.as_ref(),
                    discovered_harnesses: &self.state.discovered_harnesses,
                    historical_sessions: &self.state.historical_sessions,
                    history_expanded: self.history_expanded,
                    history_loading: self.history_loading,
                    history_search_input: &self.history_search_input,
                    history_search_query: &history_search_query,
                    history_show_subagents: self.history_show_subagents,
                    resuming_session_id: self.lifecycle.resuming_session_id.as_ref(),
                    resume_error: self.lifecycle.resume_error.as_ref(),
                    expanded_session_groups: &self.expanded_session_groups,
                    renaming_session_id: self.renaming_session_id.as_ref(),
                    rename_input: &self.rename_input,
                    confirm_close_session_id: self.confirm_close_session_id.as_ref(),
                    open_session_menu_id: self.open_session_menu_id.as_ref(),
                },
                &p,
                SidebarHandlers {
                    on_select_workspace: {
                        let e = entity.clone();
                        Rc::new(move |path, _, cx| {
                            e.update(cx, |this, cx| {
                                this.clear_workspace_transient_state();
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
                                this.sync_diff_state(cx);
                                this.send_cmd(UiCommand::SelectWorkspace { path: path.clone() });
                                this.send_cmd(UiCommand::ListWorkspaceFiles {
                                    workspace_path: Some(path),
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_pick_workspace_folder: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| this.pick_workspace_folder(window, cx));
                        })
                    },
                    on_remove_workspace: {
                        let e = entity.clone();
                        Rc::new(move |workspace_id, _, cx| {
                            e.update(cx, |this, cx| {
                                let was_active = this.state.active_workspace_id.as_deref()
                                    == Some(workspace_id.as_str());
                                this.state.remove_workspace(&workspace_id);
                                if was_active {
                                    this.clear_workspace_transient_state();
                                    this.sync_diff_state(cx);
                                }
                                this.send_cmd(UiCommand::RemoveWorkspace { workspace_id });
                                cx.notify();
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
                        Rc::new(move |kind, window, cx| {
                            e.update(cx, |this, cx| {
                                this.create_session(kind, window, cx);
                            });
                        })
                    },
                    on_dismiss_creation_error: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.lifecycle.creation_error = None;
                                cx.notify();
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
                            e.update(cx, |this, cx| this.request_close_session(session_id, cx));
                        })
                    },
                    on_toggle_pin_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.state.toggle_pin_session(&session_id);
                                this.send_cmd(UiCommand::TogglePinSession { session_id });
                                cx.notify();
                            });
                        })
                    },
                    on_start_rename_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, window, cx| {
                            e.update(cx, |this, cx| {
                                this.start_session_rename(session_id, window, cx);
                            });
                        })
                    },
                    on_commit_rename_session: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| this.commit_session_rename(window, cx));
                        })
                    },
                    on_cancel_rename_session: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.renaming_session_id = None;
                                cx.notify();
                            });
                        })
                    },
                    on_session_menu_open_change: {
                        let e = entity.clone();
                        Rc::new(move |maybe_sid, _, cx| {
                            e.update(cx, |this, cx| {
                                if maybe_sid.is_none() {
                                    this.confirm_close_session_id = None;
                                }
                                this.open_session_menu_id = maybe_sid;
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_group_expand: {
                        let e = entity.clone();
                        Rc::new(move |group_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.expanded_session_groups.remove(&group_id) {
                                    this.expanded_session_groups.insert(group_id);
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_history: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.history_expanded = !this.history_expanded;
                                if this.history_expanded {
                                    this.history_loading = true;
                                    let ws = this.state.active_workspace().map(|w| w.path.clone());
                                    this.send_cmd(UiCommand::ListHistoricalSessions {
                                        workspace_path: ws,
                                    });
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_history_show_subagents: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.history_show_subagents = !this.history_show_subagents;
                                cx.notify();
                            });
                        })
                    },
                    on_resume_historical: {
                        let e = entity.clone();
                        Rc::new(move |entry, window, cx| {
                            e.update(cx, |this, cx| {
                                this.resume_historical_session(entry, window, cx);
                            });
                        })
                    },
                    on_dismiss_resume_error: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.lifecycle.resume_error = None;
                                cx.notify();
                            });
                        })
                    },
                    on_open_settings: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| this.open_settings(None, window, cx));
                        })
                    },
                },
            ))
        } else {
            None
        };

        // Conversation timeline
        let active_caps = self.active_session_capabilities();
        let conversation_el = render_conversation(
            ConversationProps {
                locale: self.locale,
                session: active_session,
                active_capabilities: active_caps,
                has_workspace: !self.state.workspaces.is_empty(),
                selected_new_harness: &self.selected_new_harness,
                discovered_harnesses: &self.state.discovered_harnesses,
                providers: &self.state.providers,
                creating_session_harness: self.lifecycle.creating_session_harness.as_ref(),
                creation_error: self.lifecycle.creation_error.as_ref(),
                resuming_session: self.resuming_session(),
                resume_error: self.lifecycle.resume_error.as_ref(),
                is_near_bottom: self.is_timeline_near_bottom(),
                scroll_handle: &active_timeline_scroll_handle,
                expanded_tools: &self.expanded_tools,
                expanded_tool_groups: &self.expanded_tool_groups,
                expanded_thinking: &self.expanded_thinking,
                expanded_sandboxes: &self.expanded_sandboxes,
            },
            &p,
            ConversationHandlers {
                on_create_session: {
                    let e = entity.clone();
                    Rc::new(move |kind, window, cx| {
                        e.update(cx, |this, cx| {
                            this.create_session(kind, window, cx);
                        });
                    })
                },
                on_pick_workspace_folder: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| this.pick_workspace_folder(window, cx));
                    })
                },
                on_open_settings: {
                    let e = entity.clone();
                    Rc::new(move |tab, window, cx| {
                        e.update(cx, |this, cx| this.open_settings(Some(tab), window, cx));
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
                on_toggle_tool_group: {
                    let e = entity.clone();
                    Rc::new(move |group_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_tool_groups.remove(&group_id) {
                                this.expanded_tool_groups.insert(group_id);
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
                            this.open_inspector_tab(InspectorTab::Approvals, window, cx);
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
                on_copy_text: {
                    let copied_msg = t.common_copied;
                    Rc::new(move |text, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        window.push_notification(Notification::success(copied_msg), cx);
                    })
                },
                on_edit_resend: {
                    let e = entity.clone();
                    Rc::new(move |text, window, cx| {
                        e.update(cx, |this, cx| {
                            this.composer_state.update(cx, |ta, cx| {
                                ta.set_value(&text, window, cx);
                                ta.focus(window, cx);
                            });
                            cx.notify();
                        });
                    })
                },
                on_retry_prompt: {
                    let e = entity.clone();
                    Rc::new(move |prompt, _, cx| {
                        e.update(cx, |this, cx| {
                            if let Some(session_id) = this.state.active_session_id.clone() {
                                this.dispatch_prompt_optimistic(
                                    session_id,
                                    PromptRequest {
                                        message: prompt,
                                        mode: PromptMode::Normal,
                                        attachments: Vec::new(),
                                        desktop_context: None,
                                    },
                                );
                            }
                            cx.notify();
                        });
                    })
                },
                on_fork_entry: {
                    let e = entity.clone();
                    Rc::new(move |entry_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if this.active_session_capabilities().supports_fork
                                && let Some(session_id) = this.state.active_session_id.clone()
                            {
                                this.send_cmd(UiCommand::ForkSession {
                                    session_id,
                                    entry_id,
                                });
                            }
                            cx.notify();
                        });
                    })
                },
                on_dismiss_error: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            if let Some(session_id) = this.state.active_session_id.clone() {
                                this.prompt_send_errors.remove(&session_id);
                                this.failed_prompt_drafts.remove(&session_id);
                                this.state.dismiss_error(&session_id);
                                this.send_cmd(UiCommand::DismissSessionError { session_id });
                            }
                            cx.notify();
                        });
                    })
                },
                on_error_cta: {
                    let e = entity.clone();
                    Rc::new(move |action, window, cx| {
                        e.update(cx, |this, cx| match action {
                            ErrorCtaAction::RestoreFailedDraft => {
                                if let Some(session_id) = this.state.active_session_id.clone()
                                    && let Some(saved) =
                                        this.failed_prompt_drafts.remove(&session_id)
                                {
                                    this.prompt_send_errors.remove(&session_id);
                                    this.state.dismiss_error(&session_id);
                                    this.restore_queued_prompt(saved, window, cx);
                                    cx.notify();
                                }
                            }
                            ErrorCtaAction::OpenProviderSettings => {
                                this.open_settings(Some(SettingsTab::ProvidersModels), window, cx);
                            }
                            ErrorCtaAction::OpenModelPicker => {
                                this.open_model_picker(window, cx);
                            }
                            ErrorCtaAction::CompactSession => {
                                if let Some(session_id) = this.state.active_session_id.clone() {
                                    this.send_cmd(UiCommand::CompactSession {
                                        session_id,
                                        instructions: None,
                                    });
                                }
                            }
                            ErrorCtaAction::OpenHarnessSettings => {
                                this.open_settings(Some(SettingsTab::Harnesses), window, cx);
                            }
                        });
                    })
                },
                on_abort_session: {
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
                on_retry_resume_session: {
                    let e = entity.clone();
                    Rc::new(move |entry, window, cx| {
                        e.update(cx, |this, cx| {
                            this.resume_historical_session(entry, window, cx);
                        });
                    })
                },
                on_cancel_lifecycle: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.lifecycle.creating_session_harness = None;
                            this.lifecycle.resuming_session_id = None;
                            this.lifecycle.resuming_session_title = None;
                            this.lifecycle.resuming_entry = None;
                            if let Some(queued) = this.pending_initial_prompt.take() {
                                this.restore_queued_prompt(queued, window, cx);
                            }
                            cx.notify();
                        });
                    })
                },
                on_dismiss_lifecycle_error: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.lifecycle.creation_error = None;
                            this.lifecycle.resume_error = None;
                            cx.notify();
                        });
                    })
                },
                on_jump_user_message: {
                    let e = entity.clone();
                    Rc::new(move |delta, _, cx| {
                        e.update(cx, |this, cx| {
                            this.jump_user_message(delta, cx);
                        });
                    })
                },
                on_scroll_to_bottom: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            let handle = this.active_timeline_scroll_handle();
                            handle.scroll_to_bottom();
                            cx.notify();
                        });
                    })
                },
            },
        );

        // Composer
        let available_models = self.merged_available_models();
        let composer_text = self.composer_state.read(cx).value().to_string();
        let at_query_owned =
            if self.at_mention_dismissed_text.as_deref() == Some(composer_text.as_str()) {
                None
            } else {
                extract_at_mention_query(&composer_text).map(str::to_owned)
            };
        let model_search_query = self.model_search_input.read(cx).value().to_string();

        let pre_session_sel = self
            .preferences
            .default_model_for(&self.selected_new_harness);
        let current_provider = active_session
            .and_then(|s| s.summary.provider.as_deref())
            .or_else(|| pre_session_sel.map(|s| s.provider.as_str()));
        let current_model = active_session
            .and_then(|s| s.summary.model_id.as_deref())
            .or_else(|| pre_session_sel.map(|s| s.model_id.as_str()));

        let matched_model_opt = current_model.and_then(|mid| {
            available_models.iter().find(|m| {
                m.model_id == mid
                    && (current_provider.is_none() || current_provider == Some(m.provider.as_str()))
            })
        });
        let supported_thinking = effective_thinking_levels(
            active_session
                .map(|s| s.summary.supported_thinking_levels.as_slice())
                .unwrap_or(&[]),
            matched_model_opt
                .map(|m| m.thinking_levels.as_slice())
                .unwrap_or(&[]),
            matched_model_opt.map(|m| m.supports_thinking),
            active_caps.supports_thinking_level,
        );

        let active_session_approvals: Vec<_> = self
            .state
            .active_session_id
            .as_ref()
            .map(|sid| {
                self.state
                    .approval_inbox
                    .items_for_session(sid)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let current_approval_mode = active_session
            .map(|s| s.summary.approval_mode)
            .unwrap_or(self.preferences.approval_mode);

        let model_search_focus_handle = self.model_search_input.read(cx).focus_handle(cx);
        let composer_el = render_composer(
            ComposerProps {
                locale: self.locale,
                textarea: &self.composer_state,
                model_search_input: &self.model_search_input,
                model_search_focus_handle: &model_search_focus_handle,
                model_list_scroll_handle: &self.model_list_scroll_handle,
                model_selected_index: self.model_selected_index,
                at_mention_selected_index: self.at_mention_selected_index,
                has_session: active_session.is_some(),
                is_starting_session: self.lifecycle.is_busy(),
                send_on_enter: self.preferences.send_on_enter,
                status: active_session
                    .map(|s| s.summary.status)
                    .unwrap_or(SessionStatus::Idle),
                capabilities: active_caps,
                prompt_mode: self.prompt_mode,
                attach_desktop_context: self.attach_desktop_context,
                desktop_context: &self.state.desktop_context,
                attached_files: &self.attached_files,
                workspace_files: &self.state.workspace_files,
                at_mention_query: at_query_owned.as_deref(),
                current_provider,
                current_model,
                available_models: &available_models,
                favorite_models: &self.preferences.favorite_models,
                recent_models: &self.preferences.recent_models,
                model_search_query: &model_search_query,
                model_popover_open: self.model_popover_open,
                thinking_popover_open: self.thinking_popover_open,
                permission_popover_open: self.permission_popover_open,
                attach_popover_open: self.attach_popover_open,
                thinking_level: active_session
                    .map(|s| s.summary.thinking_level)
                    .unwrap_or(self.pre_session_thinking),
                supported_thinking_levels: &supported_thinking,
                approval_mode: current_approval_mode,
                context_budget: active_session.and_then(|s| s.summary.context_budget.as_ref()),
                active_session_approvals: &active_session_approvals,
                approval_inputs: &self.composer_approval_inputs,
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
                on_remove_desktop_context: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.attach_desktop_context = false;
                            cx.notify();
                        });
                    })
                },
                on_attach_file: {
                    let e = entity.clone();
                    Rc::new(move |rel_path, strip_at_mention, window, cx| {
                        e.update(cx, |this, cx| {
                            this.attach_workspace_rel_file(rel_path, strip_at_mention, window, cx);
                        });
                    })
                },
                on_remove_attached_file: {
                    let e = entity.clone();
                    Rc::new(move |path, _, cx| {
                        e.update(cx, |this, cx| {
                            this.attached_files.retain(|p| p != &path);
                            cx.notify();
                        });
                    })
                },
                on_attach_desktop_file: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            if this.state.desktop_context.active_file.is_some() {
                                this.attach_desktop_context = true;
                            }
                            this.attach_popover_open = false;
                            cx.notify();
                        });
                    })
                },
                on_select_model: {
                    let e = entity.clone();
                    Rc::new(move |provider, model_id, window, cx| {
                        e.update(cx, |this, cx| {
                            this.select_model(provider, model_id, window, cx);
                        });
                    })
                },
                on_toggle_favorite_model: {
                    let e = entity.clone();
                    Rc::new(move |provider, model_id, window, cx| {
                        e.update(cx, |this, cx| {
                            this.toggle_favorite_model(provider, model_id, window, cx);
                        });
                    })
                },
                on_model_nav: {
                    let e = entity.clone();
                    Rc::new(move |delta, _, cx| {
                        e.update(cx, |this, cx| {
                            this.navigate_model_picker(delta, cx);
                        });
                    })
                },
                on_at_mention_nav: {
                    let e = entity.clone();
                    Rc::new(move |delta, _, cx| {
                        e.update(cx, |this, cx| {
                            this.navigate_at_mention(delta, cx);
                        });
                    })
                },
                on_at_mention_confirm: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.confirm_at_mention(window, cx);
                        });
                    })
                },
                on_at_mention_dismiss: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.dismiss_at_mention(cx);
                        });
                    })
                },
                on_set_thinking_level: {
                    let e = entity.clone();
                    Rc::new(move |level, _, cx| {
                        e.update(cx, |this, cx| this.set_thinking_level(level, cx));
                    })
                },
                on_set_approval_mode: {
                    let e = entity.clone();
                    Rc::new(move |mode, window, cx| {
                        e.update(cx, |this, cx| this.set_approval_mode(mode, window, cx));
                    })
                },
                on_model_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, window, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.open_model_picker(window, cx);
                            } else {
                                this.model_popover_open = false;
                                cx.notify();
                            }
                        });
                    })
                },
                on_thinking_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, _, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.close_all_composer_popovers();
                            }
                            this.thinking_popover_open = open;
                            cx.notify();
                        });
                    })
                },
                on_permission_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, _, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.close_all_composer_popovers();
                            }
                            this.permission_popover_open = open;
                            cx.notify();
                        });
                    })
                },
                on_attach_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, _, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.close_all_composer_popovers();
                            }
                            this.attach_popover_open = open;
                            if open && this.state.workspace_files.is_empty() {
                                let ws = this.state.active_workspace().map(|w| w.path.clone());
                                this.send_cmd(UiCommand::ListWorkspaceFiles { workspace_path: ws });
                            }
                            cx.notify();
                        });
                    })
                },
                on_open_context_inspector: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_inspector_tab(InspectorTab::ContextTree, window, cx);
                            cx.notify();
                        });
                    })
                },
                on_resolve_approval: {
                    let e = entity.clone();
                    Rc::new(move |session_id, decision, window, cx| {
                        e.update(cx, |this, cx| {
                            this.state
                                .resolve_approval(&decision.request_id, decision.outcome.clone());
                            this.send_cmd(UiCommand::ResolveApproval {
                                session_id,
                                decision,
                            });
                            this.sync_approval_inputs(window, cx);
                            cx.notify();
                        });
                    })
                },
                on_submit_approval_reply: {
                    let e = entity.clone();
                    Rc::new(move |session_id, request_id, kind, window, cx| {
                        e.update(cx, |this, cx| {
                            this.submit_approval_reply(
                                session_id, request_id, kind, true, window, cx,
                            );
                        });
                    })
                },
            },
        );

        // Inspector right pane (0px when collapsed!)
        let diff_files = self.current_diff_files();
        let diff_mode = self.diff_state.read(cx).mode();
        let file_search_query = self.file_search_input.read(cx).value().to_string();
        let active_sid = active_session.map(|s| &s.summary.id);
        let session_tree_loading =
            active_sid.is_some_and(|sid| self.session_tree_loading.contains(sid));
        let session_tree_error =
            active_sid.and_then(|sid| self.session_tree_errors.get(sid).map(String::as_str));
        let session_tree_error_expanded =
            active_sid.is_some_and(|sid| self.session_tree_error_details_open.contains(sid));
        let inspector_el = if self.inspector_visible {
            Some(render_inspector(
                InspectorProps {
                    locale: self.locale,
                    active_tab: self.inspector_tab,
                    inspector_expanded: self.inspector_expanded,
                    inspector_focus_mode: !pane_layout.show_center,
                    diff_surface: self.diff_surface,
                    diff_mode,
                    diff_files: &diff_files,
                    selected_diff_path: self.selected_diff_path.as_deref(),
                    diff_state: &self.diff_state,
                    active_workspace_root: self.state.active_workspace().map(|w| w.path.as_path()),
                    workspace_files: &self.state.workspace_files,
                    attached_files: &self.attached_files,
                    expanded_file_dirs: &self.expanded_file_dirs,
                    file_search_input: &self.file_search_input,
                    file_search_query: &file_search_query,
                    file_preview: self.file_preview.as_ref(),
                    loading_file_path: self.loading_file_path.as_deref(),
                    file_preview_error: self.file_preview_error.as_ref(),
                    file_preview_wrap: self.file_preview_wrap,
                    file_preview_render_markdown: self.file_preview_render_markdown,
                    preview_scroll_handle: &self.preview_scroll_handle,
                    active_session,
                    active_capabilities: active_caps,
                    session_tree_loading,
                    session_tree_error,
                    session_tree_error_expanded,
                    pending_approvals: self.state.approval_inbox.items(),
                    resolved_approvals: self.state.approval_inbox.resolved_history(),
                    approval_inputs: &self.inspector_approval_inputs,
                    approvals_focus_handle: &self.approvals_focus_handle,
                    terminal_view: &self.terminal_view,
                },
                &p,
                InspectorHandlers {
                    on_select_tab: {
                        let e = entity.clone();
                        Rc::new(move |tab, window, cx| {
                            e.update(cx, |this, cx| {
                                this.open_inspector_tab(tab, window, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_expand: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.toggle_inspector_expanded(cx);
                            });
                        })
                    },
                    on_collapse_inspector: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.set_inspector_visible(false, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_set_diff_surface: {
                        let e = entity.clone();
                        Rc::new(move |surface, _, cx| {
                            e.update(cx, |this, cx| {
                                this.diff_surface = surface;
                                if surface == DiffTabSurface::FilesBrowser
                                    && this.state.workspace_files.is_empty()
                                {
                                    let ws = this.state.active_workspace().map(|w| w.path.clone());
                                    this.send_cmd(UiCommand::ListWorkspaceFiles {
                                        workspace_path: ws,
                                    });
                                } else if surface == DiffTabSurface::FilePreview
                                    && this.file_preview.is_none()
                                    && this.loading_file_path.is_none()
                                    && this.file_preview_error.is_none()
                                    && let Some(ref rel_path) = this.selected_diff_path
                                {
                                    let full_path = this
                                        .state
                                        .active_workspace()
                                        .map(|w| w.path.join(rel_path))
                                        .unwrap_or_else(|| PathBuf::from(rel_path));
                                    this.request_workspace_file_preview(full_path, None);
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
                    on_refresh_workspace_files: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                let workspace_path =
                                    this.state.active_workspace().map(|w| w.path.clone());
                                this.send_cmd(UiCommand::ListWorkspaceFiles { workspace_path });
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
                                    this.request_workspace_file_preview(full_path, None);
                                } else {
                                    this.diff_surface = DiffTabSurface::DiffView;
                                    this.diff_state.update(cx, |state, cx| {
                                        state.scroll_to_file(&path, cx);
                                    });
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_file_dir: {
                        let e = entity.clone();
                        Rc::new(move |dir_rel, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.expanded_file_dirs.remove(&dir_rel) {
                                    this.expanded_file_dirs.insert(dir_rel);
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_open_workspace_file: {
                        let e = entity.clone();
                        Rc::new(move |rel_path, _, cx| {
                            e.update(cx, |this, cx| {
                                let full_path = this
                                    .state
                                    .active_workspace()
                                    .map(|w| w.path.join(&rel_path))
                                    .unwrap_or_else(|| PathBuf::from(&rel_path));
                                this.diff_surface = DiffTabSurface::FilePreview;
                                this.request_workspace_file_preview(full_path, None);
                                cx.notify();
                            });
                        })
                    },
                    on_attach_preview_file: {
                        let e = entity.clone();
                        Rc::new(move |path, _, cx| {
                            e.update(cx, |this, cx| {
                                // Toggle attachment inline without pushing a top-right toast that
                                // obscures the Inspector navigation bar or lingers after removal.
                                if let Some(idx) =
                                    this.attached_files.iter().position(|p| p == &path)
                                {
                                    this.attached_files.remove(idx);
                                } else {
                                    this.attached_files.push(path);
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_preview_wrap: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.file_preview_wrap = !this.file_preview_wrap;
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_preview_markdown: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.file_preview_render_markdown =
                                    !this.file_preview_render_markdown;
                                this.preview_scroll_handle.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            });
                        })
                    },
                    on_close_file_preview: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.close_file_preview(cx);
                            });
                        })
                    },
                    on_retry_file_preview: {
                        let e = entity.clone();
                        Rc::new(move |path, _, cx| {
                            e.update(cx, |this, cx| {
                                this.diff_surface = DiffTabSurface::FilePreview;
                                this.request_workspace_file_preview(path, None);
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
                                this.request_session_tree(session_id);
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_tree_error_details: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                if let Some(sid) = this.state.active_session_id.clone() {
                                    if !this.session_tree_error_details_open.remove(&sid) {
                                        this.session_tree_error_details_open.insert(sid);
                                    }
                                    cx.notify();
                                }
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
                        Rc::new(move |session_id, decision, window, cx| {
                            e.update(cx, |this, cx| {
                                this.state.resolve_approval(
                                    &decision.request_id,
                                    decision.outcome.clone(),
                                );
                                this.send_cmd(UiCommand::ResolveApproval {
                                    session_id,
                                    decision,
                                });
                                this.sync_approval_inputs(window, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_submit_approval_reply: {
                        let e = entity.clone();
                        Rc::new(move |session_id, request_id, kind, window, cx| {
                            e.update(cx, |this, cx| {
                                this.submit_approval_reply(
                                    session_id, request_id, kind, false, window, cx,
                                );
                            });
                        })
                    },
                },
            ))
        } else {
            None
        };

        // Resizable 3-pane workspace body (or dedicated full-width Inspector focus mode on narrow windows).
        let body_el = if !pane_layout.show_center
            && let Some(inspector) = inspector_el
        {
            div().size_full().child(inspector).into_any_element()
        } else {
            let mut split = h_resizable(("amazme-cockpit-split", layout_key))
                .with_state(&self.resizable_state)
                .with_handle_appearance(cockpit_splitter_appearance(p));
            if pane_layout.show_sidebar
                && let Some(sidebar) = sidebar_el
            {
                split = split.child(
                    resizable_panel()
                        .size(px(pane_layout.sidebar_w))
                        .size_range(px(pane_layout.sidebar_min)..px(pane_layout.sidebar_max))
                        .fixed()
                        .child(sidebar),
                );
            }
            split = split.child(
                resizable_panel().child(
                    v_flex()
                        .size_full()
                        .min_w(px(pane_layout.center_min))
                        .bg(p.canvas_bg)
                        .child(div().flex_1().min_h_0().child(conversation_el))
                        .child(composer_el),
                ),
            );
            if let Some(inspector) = inspector_el {
                split = split.child(
                    resizable_panel()
                        .size(px(pane_layout.inspector_w))
                        .size_range(px(pane_layout.inspector_min)..px(pane_layout.inspector_max))
                        .fixed()
                        .child(inspector),
                );
            }
            split.into_any_element()
        };

        // Clean StatusBar (no PTY 88×28, no `no-git`, no raw toast text!)
        let branch_opt = self
            .state
            .desktop_context
            .git_branch
            .as_deref()
            .or_else(|| active_session.and_then(|s| s.summary.git_branch.as_deref()));
        let left_status = match branch_opt {
            Some(branch) if dirty_files_count > 0 => {
                format!("{workspace_name} · {branch} ({dirty_files_count}Δ)")
            }
            Some(branch) => format!("{workspace_name} · {branch}"),
            None => format!("{workspace_name} · {}", t.status_local_folder),
        };
        let right_status = if pending_approvals_count > 0 {
            format!(
                "{} {} · {} {}",
                self.state.sessions.len(),
                t.status_sessions,
                pending_approvals_count,
                t.status_pending
            )
        } else {
            format!("{} {}", self.state.sessions.len(), t.status_sessions)
        };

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
            let commands = build_palette_commands_localized(
                &self.state.discovered_harnesses,
                &summaries,
                self.state.active_session_id.as_ref(),
                can_compact,
                can_abort,
                self.locale,
            );
            let e_exec = entity.clone();
            let e_close = entity;
            Some(render_command_palette(
                &self.command_state,
                &commands,
                self.locale,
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
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenModelPicker, window, cx| {
                if this.model_popover_open {
                    this.model_popover_open = false;
                    cx.notify();
                } else {
                    this.open_model_picker(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                this.composer_state
                    .update(cx, |ta, cx| ta.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &CloseActiveSession, _, cx| {
                if let Some(sid) = this.state.active_session_id.clone() {
                    this.request_close_session(sid, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CyclePermissionMode, window, cx| {
                let current = this
                    .state
                    .active_session()
                    .map(|s| s.summary.approval_mode)
                    .unwrap_or(this.preferences.approval_mode);
                let next = next_approval_mode(current);
                this.set_approval_mode(next, window, cx);
            }))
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
                this.open_inspector_tab(InspectorTab::Terminal, window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewSession, window, cx| {
                this.create_session(this.selected_new_harness.clone(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenWorkspacePicker, window, cx| {
                this.pick_workspace_folder(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| {
                let mode = toggle_theme(cx);
                this.preferences.theme_mode = if mode.is_dark() {
                    amazme_core::ThemePreference::Dark
                } else {
                    amazme_core::ThemePreference::Light
                };
                this.send_cmd(UiCommand::ToggleTheme { mode });
                this.sync_settings_view(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DismissOrAbort, window, cx| {
                if window.has_active_dialog(cx) {
                    window.close_dialog(cx);
                } else if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                } else if this.model_popover_open
                    || this.thinking_popover_open
                    || this.permission_popover_open
                    || this.attach_popover_open
                {
                    this.model_popover_open = false;
                    this.thinking_popover_open = false;
                    this.permission_popover_open = false;
                    this.attach_popover_open = false;
                    cx.notify();
                } else if this.has_active_at_mention_matches(cx) {
                    this.dismiss_at_mention(cx);
                } else if this.open_session_menu_id.is_some() {
                    this.open_session_menu_id = None;
                    this.confirm_close_session_id = None;
                    cx.notify();
                } else if this.renaming_session_id.is_some() {
                    this.renaming_session_id = None;
                    cx.notify();
                } else if this.confirm_close_session_id.is_some() {
                    this.confirm_close_session_id = None;
                    cx.notify();
                } else if this.inspector_visible && this.inspector_expanded {
                    this.toggle_inspector_expanded(cx);
                } else if let Some(queued) = this.pending_initial_prompt.take() {
                    this.restore_queued_prompt(queued, window, cx);
                    cx.notify();
                } else if let Some(session) = this.state.active_session()
                    && session.summary.status == SessionStatus::Streaming
                {
                    let sid = session.summary.id.clone();
                    this.send_cmd(UiCommand::AbortSession { session_id: sid });
                }
            }))
            .on_action(cx.listener(|this, _: &ApproveTopPending, window, cx| {
                if this.inspector_visible && this.inspector_tab == InspectorTab::Approvals {
                    this.resolve_top_pending(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DenyTopPending, window, cx| {
                if this.inspector_visible && this.inspector_tab == InspectorTab::Approvals {
                    this.resolve_top_pending(false, window, cx);
                }
            }))
            .child(
                v_flex()
                    .size_full()
                    .bg(p.canvas_bg)
                    .text_color(p.fg)
                    .child(titlebar_el)
                    .child(div().flex_1().min_h_0().child(body_el))
                    .child(StatusBar::new().left(left_status).right(right_status)),
            )
            .when_some(palette_overlay, |root, overlay| root.child(overlay))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        InFlightPrompt, MAX_AUTO_RENDER_MARKDOWN_BYTES, SessionLifecycleState,
        compute_cockpit_pane_layout, compute_has_inspector_activity,
        confirm_in_flight_on_user_message, reconcile_in_flight_queue, should_auto_render_markdown,
    };
    use amazme_core::{
        AppState, ApprovalModePreset, HarnessEvent, HarnessEventKind, HarnessKind, PromptMode,
        PromptRequest, ResolvedLocale, SessionId, SessionStatus, SessionSummary, ThinkingLevel,
        TimelineEntry, TimelineEntryKind,
    };
    use std::collections::HashSet;
    use std::path::Path;

    fn make_user_entry(id: &str, text: &str) -> TimelineEntry {
        TimelineEntry {
            id: id.to_owned(),
            session_id: SessionId::new("s1"),
            parent_id: None,
            timestamp: chrono::Utc::now(),
            kind: TimelineEntryKind::UserMessage {
                text: text.to_owned(),
                attachments: Vec::new(),
                mode: PromptMode::Normal,
            },
        }
    }

    fn make_prompt(msg: &str, mode: PromptMode) -> PromptRequest {
        PromptRequest {
            message: msg.to_owned(),
            mode,
            attachments: Vec::new(),
            desktop_context: None,
        }
    }

    #[test]
    fn in_flight_queue_does_not_false_confirm_repeated_short_prompts_from_history() {
        let sid = SessionId::new("s1");
        // History already contains "继续" and "ok" at indices 0 and 1.
        let mut snapshot_entries =
            vec![make_user_entry("u-0", "继续"), make_user_entry("u-1", "ok")];
        let mut queue = vec![
            InFlightPrompt {
                local_id: "local-pending-1".to_owned(),
                request: make_prompt("继续", PromptMode::Normal),
                baseline_entry_count: 2,
            },
            InFlightPrompt {
                local_id: "local-pending-2".to_owned(),
                request: make_prompt("继续", PromptMode::FollowUp),
                baseline_entry_count: 2,
            },
        ];

        // Snapshot still has only the 2 historical entries; neither in-flight prompt may be confirmed.
        reconcile_in_flight_queue(&mut snapshot_entries, &sid, &mut queue);
        assert_eq!(queue.len(), 2);
        assert!(snapshot_entries.iter().any(|e| e.id == "local-pending-1"));
        assert!(snapshot_entries.iter().any(|e| e.id == "local-pending-2"));

        // Backend echoes the first new "继续" at index 2 -> only local-pending-1 is confirmed,
        // and local-pending-2's baseline advances past index 2 to 3.
        let mut snapshot_after_first = vec![
            make_user_entry("u-0", "继续"),
            make_user_entry("u-1", "ok"),
            make_user_entry("u-2", "继续"),
        ];
        reconcile_in_flight_queue(&mut snapshot_after_first, &sid, &mut queue);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].local_id, "local-pending-2");
        assert_eq!(queue[0].baseline_entry_count, 3);
        assert!(
            !snapshot_after_first
                .iter()
                .any(|e| e.id == "local-pending-1")
        );
        assert!(
            snapshot_after_first
                .iter()
                .any(|e| e.id == "local-pending-2")
        );

        // Another snapshot arrives BEFORE the second "继续" is echoed (e.g. assistant reply or
        // status tick). local-pending-2 MUST NOT re-match u-2 and disappear!
        let mut snapshot_before_second = vec![
            make_user_entry("u-0", "继续"),
            make_user_entry("u-1", "ok"),
            make_user_entry("u-2", "继续"),
        ];
        reconcile_in_flight_queue(&mut snapshot_before_second, &sid, &mut queue);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].local_id, "local-pending-2");
        assert!(
            snapshot_before_second
                .iter()
                .any(|e| e.id == "local-pending-2")
        );

        // Second real "继续" arrives incrementally -> confirms local-pending-2 and clears queue.
        let confirmed =
            confirm_in_flight_on_user_message(&mut snapshot_before_second, &mut queue, "继续");
        assert!(confirmed);
        assert!(queue.is_empty());
        assert!(
            !snapshot_before_second
                .iter()
                .any(|e| e.id == "local-pending-2")
        );
    }

    #[test]
    fn narrow_viewport_pane_layout_never_overflows_774px_window() {
        let normal = compute_cockpit_pane_layout(774.0, true, true, false, 260.0, 380.0);
        assert!(normal.show_sidebar);
        assert!(
            normal.sidebar_w + normal.center_min + normal.inspector_w <= 774.0 + 0.5,
            "3-pane layout overflowed 774px: {normal:?}"
        );

        let expanded = compute_cockpit_pane_layout(774.0, true, true, true, 260.0, 380.0);
        assert!(!expanded.show_sidebar);
        assert!(
            !expanded.show_center,
            "narrow 774px expanded inspector should switch to full-width reading focus instead of crushing center"
        );
        assert!((expanded.inspector_w - 774.0).abs() <= 0.5);

        let medium_expanded = compute_cockpit_pane_layout(1120.0, true, true, true, 260.0, 380.0);
        assert!(
            !medium_expanded.show_center,
            "1120px expanded inspector should also use exclusive reading focus instead of squeezing conversation"
        );
        assert!((medium_expanded.inspector_w - 1120.0).abs() <= 0.5);

        let wide = compute_cockpit_pane_layout(1440.0, true, true, true, 260.0, 380.0);
        assert!(wide.show_sidebar);
        assert!(wide.show_center);
        assert!(wide.sidebar_w + wide.center_min + wide.inspector_w <= 1440.0 + 0.5);

        // Ultra-narrow viewport (480px): auto-folds sidebar and never overflows.
        let ultra_narrow = compute_cockpit_pane_layout(480.0, true, true, false, 260.0, 380.0);
        assert!(!ultra_narrow.show_sidebar);
        assert!(
            ultra_narrow.center_min + ultra_narrow.inspector_w <= 480.0 + 0.5,
            "ultra-narrow layout overflowed 480px: {ultra_narrow:?}"
        );
    }

    #[test]
    fn markdown_auto_render_switches_to_source_for_line_jump_or_large_file() {
        assert!(should_auto_render_markdown(
            Path::new("README.md"),
            None,
            2048
        ));
        assert!(!should_auto_render_markdown(
            Path::new("README.md"),
            Some(42),
            2048
        ));
        assert!(!should_auto_render_markdown(
            Path::new("HUGE.md"),
            None,
            MAX_AUTO_RENDER_MARKDOWN_BYTES + 1
        ));
        assert!(!should_auto_render_markdown(
            Path::new("main.rs"),
            None,
            100
        ));
    }

    fn make_session_summary(id: &str, harness: HarnessKind) -> SessionSummary {
        let now = chrono::Utc::now();
        SessionSummary {
            id: SessionId::new(id),
            harness,
            title: "Session".to_owned(),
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
            approval_mode: ApprovalModePreset::Ask,
            supported_thinking_levels: Vec::new(),
        }
    }

    #[test]
    fn early_harness_session_state_then_state_updated_and_session_created_never_locks_creation() {
        // Scenario A: Real PiRpcDriver ordering — HarnessEventReceived(SessionStateChanged)
        // inserts the session BEFORE StateUpdated + SessionCreated arrive.
        let mut state = AppState::default();
        let mut lifecycle = SessionLifecycleState::default();

        assert!(lifecycle.begin_create(HarnessKind::Pi));
        assert_eq!(lifecycle.creating_session_harness, Some(HarnessKind::Pi));

        // While creating, duplicate create returns false with a clear user-facing busy message.
        assert!(!lifecycle.begin_create(HarnessKind::DeepSeekHarness));
        assert!(
            lifecycle
                .busy_toast_message(ResolvedLocale::ZhCn)
                .is_some_and(|m| m.contains("Pi"))
        );
        assert!(
            lifecycle
                .busy_toast_message(ResolvedLocale::EnUs)
                .is_some_and(|m| m.contains("Pi"))
        );

        let pi_summary = make_session_summary("pi-early-1", HarnessKind::Pi);
        let existed_before = state.session(&pi_summary.id).is_some();
        assert!(!existed_before);
        lifecycle.on_early_harness_session_state(&pi_summary, existed_before);
        state.apply_harness_event(HarnessEvent {
            session_id: pi_summary.id.clone(),
            harness: HarnessKind::Pi,
            timestamp: chrono::Utc::now(),
            kind: HarnessEventKind::SessionStateChanged(pi_summary.clone()),
        });
        // Double-insurance fallback already cleared the lock on early SessionStateChanged.
        assert_eq!(lifecycle.creating_session_harness, None);

        // Scenario B: Even if early SessionStateChanged did NOT clear creating_session_harness
        // (simulating the exact pre-fix stuck state where prev_session_ids already contains the ID
        // so StateUpdated sees newly_added_session == false), UiEvent::SessionCreated MUST
        // unconditionally clear creating_session_harness so a subsequent DSH session can be created.
        lifecycle.creating_session_harness = Some(HarnessKind::Pi);
        let prev_ids: HashSet<SessionId> = state
            .sessions
            .iter()
            .map(|s| s.summary.id.clone())
            .collect();
        assert!(prev_ids.contains(&pi_summary.id));
        lifecycle.on_state_updated(&state, &prev_ids);
        // StateUpdated alone could not see a newly added ID because it was already in prev_ids.
        assert_eq!(lifecycle.creating_session_harness, Some(HarnessKind::Pi));

        // Explicit UiEvent::SessionCreated unconditionally unlocks creation!
        lifecycle.on_session_created();
        assert_eq!(lifecycle.creating_session_harness, None);
        assert_eq!(lifecycle.creation_error, None);

        // Immediately creating a DSH session afterwards succeeds cleanly.
        assert!(lifecycle.begin_create(HarnessKind::DeepSeekHarness));
        assert_eq!(
            lifecycle.creating_session_harness,
            Some(HarnessKind::DeepSeekHarness)
        );
    }

    #[test]
    fn inspector_activity_keeps_right_pane_collapsed_for_clean_session() {
        // Brand-new clean session with 0 diffs, no preview/loading, and 0 pending approvals.
        assert!(!compute_has_inspector_activity(false, false, false));

        // Real right-pane content activates inspector activity.
        assert!(compute_has_inspector_activity(true, false, false));
        assert!(compute_has_inspector_activity(false, true, false));
        assert!(compute_has_inspector_activity(false, false, true));
    }
}
