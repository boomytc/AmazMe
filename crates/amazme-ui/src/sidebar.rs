//! Left resizable sidebar:
//! - Scrollable Workspaces section with native folder picker (`NSOpenPanel`) & remove button
//! - Clean New Session harness launcher
//! - Workspace-grouped Sessions with Attention Watermark, Pin, inline Rename, confirm-close
//! - Collapsible local History section for 1-click session resumption
//! - Quiet bottom Settings bar (`⚙ Settings  ⌘,`) — zero diagnostic noise

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    DiscoveredHarness, HarnessKind, HarnessProtocol, HistoricalSessionEntry, ResolvedLocale,
    SessionId, SessionState, SessionStatus, WorkspaceEntry,
};
use chrono::Utc;
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    popover::Popover,
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{UiArgCallback, UiCallback};
use crate::i18n::{format_relative_time, format_show_more_sessions, strings};
use crate::palette::fuzzy_match_score;
use crate::theme::{
    CockpitPalette, FONT_SIZE_META, FONT_SIZE_UI, MONO_FONT_FAMILY, harness_badge_colors,
    harness_short_label, shortcut_mod,
};

/// Base number of recent non-urgent sessions shown per workspace group before folding.
pub const SESSION_WATERMARK_BASE: usize = 5;
/// Maximum number of historical sessions rendered in the expanded History list.
pub const MAX_HISTORY_ITEMS: usize = 50;

/// Bilingual inline copy helper local to the Sidebar module.
fn loc(locale: ResolvedLocale, zh: &'static str, en: &'static str) -> &'static str {
    match locale {
        ResolvedLocale::ZhCn => zh,
        ResolvedLocale::EnUs => en,
    }
}

/// Return `true` when a local historical entry corresponds to an already-open active session
/// (matched either by exact `SessionId` or by same workspace path + normalized non-empty title).
fn is_history_entry_already_open(
    entry: &HistoricalSessionEntry,
    active_sessions: &[SessionState],
) -> bool {
    let entry_title = entry.title.trim();
    active_sessions.iter().any(|s| {
        if s.summary.id == entry.id {
            return true;
        }
        if entry_title.is_empty() {
            return false;
        }
        s.summary
            .workspace_path
            .as_deref()
            .is_some_and(|ws| ws == entry.workspace.as_path())
            && s.summary.title.trim().eq_ignore_ascii_case(entry_title)
    })
}

/// Build the excluded historical session ID set covering both exact active IDs and
/// `(workspace, title)` duplicates of currently open sessions.
fn collect_excluded_history_ids<'a>(
    entries: &'a [HistoricalSessionEntry],
    active_sessions: &'a [SessionState],
) -> HashSet<&'a SessionId> {
    let mut excluded: HashSet<&'a SessionId> =
        active_sessions.iter().map(|s| &s.summary.id).collect();
    for entry in entries {
        if is_history_entry_already_open(entry, active_sessions) {
            excluded.insert(&entry.id);
        }
    }
    excluded
}

/// Callbacks wired from `CockpitView` into [`render_sidebar`].
pub struct SidebarHandlers {
    pub on_select_workspace: UiArgCallback<PathBuf>,
    pub on_pick_workspace_folder: UiCallback,
    pub on_remove_workspace: UiArgCallback<String>,
    pub on_pick_new_harness: UiArgCallback<HarnessKind>,
    pub on_create_session: UiArgCallback<HarnessKind>,
    pub on_dismiss_creation_error: UiCallback,
    pub on_select_session: UiArgCallback<SessionId>,
    pub on_close_session: UiArgCallback<SessionId>,
    pub on_toggle_pin_session: UiArgCallback<SessionId>,
    pub on_start_rename_session: UiArgCallback<SessionId>,
    pub on_commit_rename_session: UiCallback,
    pub on_cancel_rename_session: UiCallback,
    pub on_session_menu_open_change: UiArgCallback<Option<SessionId>>,
    pub on_toggle_group_expand: UiArgCallback<String>,
    pub on_toggle_history: UiCallback,
    pub on_toggle_history_show_subagents: UiCallback,
    pub on_resume_historical: UiArgCallback<HistoricalSessionEntry>,
    pub on_dismiss_resume_error: UiCallback,
    pub on_open_settings: UiCallback,
}

/// Data props passed to [`render_sidebar`].
pub struct SidebarProps<'a> {
    pub locale: ResolvedLocale,
    pub workspaces: &'a [WorkspaceEntry],
    pub active_workspace_id: Option<&'a str>,
    pub selected_new_harness: &'a HarnessKind,
    pub creating_session_harness: Option<&'a HarnessKind>,
    pub creation_error: Option<&'a (HarnessKind, String)>,
    pub sessions: &'a [SessionState],
    pub active_session_id: Option<&'a SessionId>,
    pub discovered_harnesses: &'a [DiscoveredHarness],
    pub historical_sessions: &'a [HistoricalSessionEntry],
    pub history_expanded: bool,
    pub history_loading: bool,
    pub history_search_input: &'a Entity<InputState>,
    pub history_search_query: &'a str,
    pub history_show_subagents: bool,
    pub resuming_session_id: Option<&'a SessionId>,
    pub resume_error: Option<&'a (HistoricalSessionEntry, String)>,
    pub expanded_session_groups: &'a HashSet<String>,
    pub renaming_session_id: Option<&'a SessionId>,
    pub rename_input: &'a Entity<InputState>,
    pub confirm_close_session_id: Option<&'a SessionId>,
    pub open_session_menu_id: Option<&'a SessionId>,
}

/// Result of filtering and searching resumable local historical sessions.
#[derive(Debug, Clone)]
pub struct FilteredHistory<'a> {
    pub visible: Vec<&'a HistoricalSessionEntry>,
    pub main_total: usize,
    pub hidden_subagents: usize,
    pub total_resumable: usize,
}

/// Filter resumable historical sessions by active-session exclusion, subagent visibility,
/// and optional fuzzy search query (matching title and harness label), capped at `limit`.
pub fn filter_historical_sessions<'a>(
    entries: &'a [HistoricalSessionEntry],
    active_ids: &HashSet<&SessionId>,
    query: &str,
    show_subagents: bool,
    limit: usize,
) -> FilteredHistory<'a> {
    let resumable: Vec<&'a HistoricalSessionEntry> = entries
        .iter()
        .filter(|h| !active_ids.contains(&h.id))
        .collect();
    let total_resumable = resumable.len();
    let main_total = resumable.iter().filter(|h| !h.is_subagent).count();
    let subagent_total = total_resumable.saturating_sub(main_total);
    let hidden_subagents = if show_subagents { 0 } else { subagent_total };

    let pool: Vec<&'a HistoricalSessionEntry> = resumable
        .into_iter()
        .filter(|h| show_subagents || !h.is_subagent)
        .collect();

    let trimmed = query.trim();
    let visible = if trimmed.is_empty() {
        pool.into_iter().take(limit).collect()
    } else {
        let mut scored: Vec<(i32, usize, &'a HistoricalSessionEntry)> = pool
            .into_iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                let title_score = fuzzy_match_score(trimmed, &entry.title);
                let harness_label = harness_short_label(&entry.harness);
                let harness_score = fuzzy_match_score(trimmed, &harness_label).map(|s| s - 30);
                let best = match (title_score, harness_score) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                }?;
                Some((best, idx, entry))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored
            .into_iter()
            .take(limit)
            .map(|(_, _, entry)| entry)
            .collect()
    };

    FilteredHistory {
        visible,
        main_total,
        hidden_subagents,
        total_resumable,
    }
}

fn format_history_subagent_caption(
    main_total: usize,
    hidden_subagents: usize,
    total_resumable: usize,
    show_subagents: bool,
    locale: ResolvedLocale,
) -> Option<String> {
    let sub_total = total_resumable.saturating_sub(main_total);
    if !show_subagents && hidden_subagents > 0 {
        Some(match locale {
            ResolvedLocale::ZhCn => format!("已隐藏 {hidden_subagents} 个子代理会话"),
            ResolvedLocale::EnUs => format!("{hidden_subagents} subagent sessions hidden"),
        })
    } else if show_subagents && sub_total > 0 {
        Some(match locale {
            ResolvedLocale::ZhCn => format!("当前包含 {sub_total} 个子代理会话"),
            ResolvedLocale::EnUs => format!("Includes {sub_total} subagent sessions"),
        })
    } else {
        None
    }
}

fn format_starting_harness_label(kind: &HarnessKind, locale: ResolvedLocale) -> String {
    let short = harness_short_label(kind);
    match locale {
        ResolvedLocale::ZhCn => format!("正在启动 {short}…"),
        ResolvedLocale::EnUs => format!("Starting {short}…"),
    }
}

/// Whether a session must always be surfaced above the attention watermark.
pub fn is_high_attention_session(
    session: &SessionState,
    active_session_id: Option<&SessionId>,
) -> bool {
    let s = &session.summary;
    s.is_pinned
        || active_session_id == Some(&s.id)
        || s.has_unread
        || s.pending_approval_count > 0
        || matches!(
            s.status,
            SessionStatus::Streaming | SessionStatus::AwaitingApproval | SessionStatus::Error
        )
}

/// Partition a group of sessions into `(visible, hidden_count)` respecting the attention watermark.
pub fn apply_attention_watermark<'a>(
    group: &[&'a SessionState],
    active_session_id: Option<&SessionId>,
    expanded: bool,
) -> (Vec<&'a SessionState>, usize) {
    let mut sorted: Vec<&'a SessionState> = group.to_vec();
    sorted.sort_by(|a, b| {
        b.summary
            .is_pinned
            .cmp(&a.summary.is_pinned)
            .then_with(|| b.summary.updated_at.cmp(&a.summary.updated_at))
    });

    if expanded || sorted.len() <= SESSION_WATERMARK_BASE {
        return (sorted, 0);
    }

    let mut visible = Vec::new();
    let mut normal_count = 0usize;
    for s in &sorted {
        if is_high_attention_session(s, active_session_id) {
            visible.push(*s);
        } else if normal_count < SESSION_WATERMARK_BASE {
            visible.push(*s);
            normal_count += 1;
        }
    }
    let hidden = sorted.len().saturating_sub(visible.len());
    (visible, hidden)
}

fn status_dot_color(status: SessionStatus, p: &CockpitPalette) -> Hsla {
    match status {
        SessionStatus::Idle => p.fg_muted,
        SessionStatus::Streaming => p.streaming,
        SessionStatus::AwaitingApproval => p.approval_fg,
        SessionStatus::Compacting => p.accent,
        SessionStatus::Error => p.danger_fg,
        SessionStatus::Disconnected => p.border_strong,
    }
}

/// Render the redesigned left cockpit sidebar.
pub fn render_sidebar(
    props: SidebarProps<'_>,
    p: &CockpitPalette,
    handlers: SidebarHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let now = Utc::now();
    let active_ws = props
        .active_workspace_id
        .and_then(|id| props.workspaces.iter().find(|w| w.id == id))
        .or_else(|| props.workspaces.first());

    let mut launcher_harnesses = vec![HarnessKind::Pi, HarnessKind::DeepSeekHarness];
    for h in props.discovered_harnesses {
        if h.available
            && h.protocol == HarnessProtocol::Acp
            && !launcher_harnesses.contains(&h.kind)
        {
            launcher_harnesses.push(h.kind.clone());
        }
    }
    if !launcher_harnesses.contains(props.selected_new_harness) {
        launcher_harnesses.push(props.selected_new_harness.clone());
    }

    // Group sessions into: Pinned, Workspace buckets, and Unassigned bucket
    let pinned_sessions: Vec<&SessionState> = props
        .sessions
        .iter()
        .filter(|s| s.summary.is_pinned)
        .collect();

    let mut ws_groups: Vec<(String, String, Vec<&SessionState>)> = Vec::new();
    let mut ws_bucket_idx: HashMap<PathBuf, usize> = HashMap::new();
    for ws in props.workspaces {
        let idx = ws_groups.len();
        ws_bucket_idx.insert(ws.path.clone(), idx);
        ws_groups.push((ws.id.clone(), ws.name.clone(), Vec::new()));
    }
    let mut other_sessions: Vec<&SessionState> = Vec::new();

    for session in props.sessions {
        if session.summary.is_pinned {
            continue;
        }
        if let Some(ref wp) = session.summary.workspace_path
            && let Some(&b_idx) = ws_bucket_idx.get(wp)
        {
            ws_groups[b_idx].2.push(session);
        } else {
            other_sessions.push(session);
        }
    }
    ws_groups.retain(|(_, _, list)| !list.is_empty());

    // Filter out historical sessions that are already open (by id or workspace+title), apply subagent filter + search
    let excluded_history_ids =
        collect_excluded_history_ids(props.historical_sessions, props.sessions);
    let filtered_history = filter_historical_sessions(
        props.historical_sessions,
        &excluded_history_ids,
        props.history_search_query,
        props.history_show_subagents,
        MAX_HISTORY_ITEMS,
    );
    let history_badge_count = if props.history_show_subagents {
        filtered_history.total_resumable
    } else {
        filtered_history.main_total
    };

    let is_creating = props.creating_session_harness.is_some();
    let is_busy_lifecycle = is_creating || props.resuming_session_id.is_some();
    let on_pick_ws = Rc::clone(&handlers.on_pick_workspace_folder);
    let on_create_primary = Rc::clone(&handlers.on_create_session);
    let on_retry_create = Rc::clone(&handlers.on_create_session);
    let on_dismiss_create_err = Rc::clone(&handlers.on_dismiss_creation_error);
    let selected_harness_clone = props.selected_new_harness.clone();
    let on_toggle_history = Rc::clone(&handlers.on_toggle_history);
    let on_toggle_subagents_main = Rc::clone(&handlers.on_toggle_history_show_subagents);
    let on_toggle_subagents_all = Rc::clone(&handlers.on_toggle_history_show_subagents);
    let on_dismiss_resume_err = Rc::clone(&handlers.on_dismiss_resume_error);
    let on_retry_resume = Rc::clone(&handlers.on_resume_historical);
    let on_open_settings = Rc::clone(&handlers.on_open_settings);

    v_flex()
        .size_full()
        .bg(p.sidebar_bg)
        .border_r_1()
        .border_color(p.border)
        .child(
            // Section 1: Scrollable Workspaces with native folder picker + hover remove
            v_flex()
                .px_3()
                .pt_2p5()
                .pb_2()
                .gap_1p5()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_META))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg_muted)
                                .child(t.sidebar_workspaces),
                        )
                        .child(
                            Button::new("sidebar-add-workspace-btn")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::FolderOpen))
                                .label(t.sidebar_add_workspace)
                                .on_click(move |_, window, cx| {
                                    on_pick_ws(window, cx);
                                }),
                        ),
                )
                .child(if props.workspaces.is_empty() {
                    div()
                        .px_2p5()
                        .py_2()
                        .rounded_md()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border_subtle)
                        .text_size(px(FONT_SIZE_META))
                        .text_color(p.fg_muted)
                        .child(t.sidebar_no_workspace)
                        .into_any_element()
                } else {
                    div()
                        .id("sidebar-workspaces-scroll")
                        .max_h(px(156.))
                        .overflow_y_scrollbar()
                        .child(v_flex().gap_0p5().children(
                            props.workspaces.iter().enumerate().map(|(idx, ws)| {
                                let is_active = active_ws.is_some_and(|a| a.id == ws.id);
                                let ws_path = ws.path.clone();
                                let ws_id = ws.id.clone();
                                let on_select = Rc::clone(&handlers.on_select_workspace);
                                let on_remove = Rc::clone(&handlers.on_remove_workspace);

                                h_flex()
                                    .id(("sidebar-ws", idx))
                                    .group("ws-row")
                                    .cursor_pointer()
                                    .items_center()
                                    .gap_2()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(if is_active {
                                        p.selected_bg
                                    } else {
                                        transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if is_active {
                                        p.border
                                    } else {
                                        transparent_black()
                                    })
                                    .relative()
                                    .hover(|s| s.bg(p.card_hover_bg))
                                    .on_click(move |_, window, cx| {
                                        on_select(ws_path.clone(), window, cx);
                                    })
                                    .child(
                                        Icon::new(if is_active {
                                            IconName::FolderOpen
                                        } else {
                                            IconName::FolderClosed
                                        })
                                        .small()
                                        .text_color(if is_active { p.accent } else { p.fg_muted }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(FONT_SIZE_UI))
                                            .font_weight(if is_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if is_active {
                                                p.fg
                                            } else {
                                                p.fg_secondary
                                            })
                                            .child(ws.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(("sidebar-ws-remove", idx))
                                            .cursor_pointer()
                                            .hidden()
                                            .group_hover("ws-row", |s| s.flex())
                                            .items_center()
                                            .justify_center()
                                            .size(px(22.))
                                            .absolute()
                                            .right_1()
                                            .rounded_sm()
                                            .bg(if is_active {
                                                p.selected_bg
                                            } else {
                                                p.card_hover_bg
                                            })
                                            .hover(|s| s.bg(p.danger_bg))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                on_remove(ws_id.clone(), window, cx);
                                            })
                                            .child(
                                                Icon::new(IconName::Close)
                                                    .xsmall()
                                                    .text_color(p.fg_muted),
                                            ),
                                    )
                            }),
                        ))
                        .into_any_element()
                }),
        )
        .child(
            // Section 2: + New Session launcher with explicit engine semantics, loading & retry
            v_flex()
                .px_3()
                .py_2p5()
                .gap_2()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg_muted)
                                .child(t.sidebar_new_engine_label),
                        )
                        .child(
                            h_flex().items_center().flex_wrap().gap_1p5().children(
                                launcher_harnesses.into_iter().enumerate().map(|(idx, kind)| {
                                    let selected = &kind == props.selected_new_harness;
                                    let pick = Rc::clone(&handlers.on_pick_new_harness);
                                    let label = harness_short_label(&kind);
                                    h_flex()
                                        .id(("sidebar-harness-pick", idx))
                                        .cursor(if is_busy_lifecycle {
                                            CursorStyle::Arrow
                                        } else {
                                            CursorStyle::PointingHand
                                        })
                                        .flex_1()
                                        .min_h(px(28.))
                                        .items_center()
                                        .justify_center()
                                        .gap_1()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .text_size(px(FONT_SIZE_META))
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .bg(if selected { p.accent_soft } else { p.card_bg })
                                        .text_color(if selected { p.fg } else { p.fg_secondary })
                                        .border_1()
                                        .border_color(if selected { p.accent } else { p.border })
                                        .when(!is_busy_lifecycle && !selected, |el| {
                                            el.hover(|s| {
                                                s.bg(p.card_hover_bg)
                                                    .border_color(p.border_strong)
                                            })
                                        })
                                        .when(is_busy_lifecycle, |el| el.opacity(0.65))
                                        .on_click(move |_, window, cx| {
                                            if !is_busy_lifecycle {
                                                pick(kind.clone(), window, cx);
                                            }
                                        })
                                        .when(selected, |el| {
                                            el.child(
                                                Icon::new(IconName::Check)
                                                    .xsmall()
                                                    .text_color(p.accent),
                                            )
                                        })
                                        .child(label)
                                }),
                            ),
                        ),
                )
                .child({
                    let primary_label = if let Some(creating_kind) = props.creating_session_harness
                    {
                        format_starting_harness_label(creating_kind, props.locale)
                    } else {
                        format!(
                            "{}{}{}",
                            t.sidebar_new_session_prefix,
                            harness_short_label(props.selected_new_harness),
                            t.sidebar_new_session_suffix
                        )
                    };
                    let hover_bg = p.primary_btn_hover_bg;
                    h_flex()
                        .id("sidebar-new-session")
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .items_center()
                        .justify_center()
                        .gap_1p5()
                        .bg(p.primary_btn_bg)
                        .border_1()
                        .border_color(p.primary_btn_bg)
                        .text_size(px(FONT_SIZE_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.primary_btn_fg)
                        .when(is_busy_lifecycle, |el| {
                            el.opacity(0.75).cursor(CursorStyle::Arrow)
                        })
                        .when(!is_busy_lifecycle, |el| {
                            el.cursor_pointer().hover(move |s| s.bg(hover_bg))
                        })
                        .on_click(move |_, window, cx| {
                            if !is_busy_lifecycle {
                                on_create_primary(selected_harness_clone.clone(), window, cx);
                            }
                        })
                        .child(
                            Icon::new(if is_creating {
                                IconName::LoaderCircle
                            } else {
                                IconName::Plus
                            })
                            .small()
                            .text_color(p.primary_btn_fg),
                        )
                        .child(primary_label)
                })
                .when_some(props.creation_error, |section, (failed_kind, err_msg)| {
                    let retry_kind = failed_kind.clone();
                    let retry_cb = Rc::clone(&on_retry_create);
                    let dismiss_cb = Rc::clone(&on_dismiss_create_err);
                    section.child(
                        v_flex()
                            .p_2p5()
                            .gap_1p5()
                            .rounded_md()
                            .bg(p.danger_bg)
                            .border_1()
                            .border_color(p.danger_border)
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.danger_fg)
                                    .child(err_msg.clone()),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_end()
                                    .gap_1p5()
                                    .child(
                                        Button::new("sidebar-create-err-retry")
                                            .secondary()
                                            .xsmall()
                                            .label(t.common_retry)
                                            .on_click(move |_, window, cx| {
                                                retry_cb(retry_kind.clone(), window, cx);
                                            }),
                                    )
                                    .child(
                                        Button::new("sidebar-create-err-dismiss")
                                            .ghost()
                                            .xsmall()
                                            .label(t.common_close)
                                            .on_click(move |_, window, cx| {
                                                dismiss_cb(window, cx);
                                            }),
                                    ),
                            ),
                    )
                }),
        )
        .child(
            // Section 3: Grouped Sessions + Collapsible History
            v_flex()
                .flex_1()
                .min_h_0()
                .child(
                    h_flex()
                        .px_3()
                        .pt_2p5()
                        .pb_1()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_META))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg_muted)
                                .child(t.sidebar_sessions),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_META))
                                .text_color(p.fg_muted)
                                .child(props.sessions.len().to_string()),
                        ),
                )
                .child(
                    div()
                        .id("sidebar-sessions-scroll")
                        .flex_1()
                        .min_h_0()
                        .px_2()
                        .pb_2()
                        .overflow_y_scrollbar()
                        .child(
                            v_flex()
                                .gap_2()
                                .child(if props.sessions.is_empty() {
                                    div()
                                        .px_2()
                                        .py_3()
                                        .text_size(px(FONT_SIZE_META))
                                        .text_color(p.fg_muted)
                                        .child(t.sidebar_no_sessions)
                                        .into_any_element()
                                } else {
                                    let mut row_counter = 0usize;
                                    let mut col = v_flex().gap_2();

                                    if !pinned_sessions.is_empty() {
                                        let mut pin_group = v_flex().gap_1().child(
                                            h_flex()
                                                .px_1p5()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    Icon::new(IconName::StarFill)
                                                        .xsmall()
                                                        .text_color(p.accent),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(FONT_SIZE_META))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(p.fg_muted)
                                                        .child(t.sidebar_pinned),
                                                ),
                                        );
                                        for s in pinned_sessions {
                                            pin_group = pin_group.child(render_session_row(
                                                row_counter,
                                                s,
                                                now,
                                                &props,
                                                p,
                                                &handlers,
                                            ));
                                            row_counter += 1;
                                        }
                                        col = col.child(pin_group);
                                    }

                                    for (group_id, group_name, list) in ws_groups {
                                        let expanded =
                                            props.expanded_session_groups.contains(&group_id);
                                        let (visible, hidden) = apply_attention_watermark(
                                            &list,
                                            props.active_session_id,
                                            expanded,
                                        );
                                        let (_, collapsed_hidden) = apply_attention_watermark(
                                            &list,
                                            props.active_session_id,
                                            false,
                                        );
                                        let mut grp_col = v_flex().gap_1().child(
                                            div()
                                                .px_1p5()
                                                .text_size(px(FONT_SIZE_META))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.fg_muted)
                                                .truncate()
                                                .child(group_name),
                                        );
                                        for s in visible {
                                            grp_col = grp_col.child(render_session_row(
                                                row_counter,
                                                s,
                                                now,
                                                &props,
                                                p,
                                                &handlers,
                                            ));
                                            row_counter += 1;
                                        }
                                        if hidden > 0 || (expanded && collapsed_hidden > 0) {
                                            let gid = group_id.clone();
                                            let on_toggle =
                                                Rc::clone(&handlers.on_toggle_group_expand);
                                            let label = if hidden > 0 {
                                                format_show_more_sessions(hidden, props.locale)
                                            } else {
                                                t.sidebar_show_less.to_owned()
                                            };
                                            grp_col = grp_col.child(
                                                div()
                                                    .id(("sidebar-group-more", row_counter))
                                                    .cursor_pointer()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .hover(|s| s.bg(p.card_hover_bg))
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(p.accent)
                                                    .on_click(move |_, window, cx| {
                                                        on_toggle(gid.clone(), window, cx);
                                                    })
                                                    .child(label),
                                            );
                                            row_counter += 1;
                                        }
                                        col = col.child(grp_col);
                                    }

                                    if !other_sessions.is_empty() {
                                        let group_id = "__other__".to_owned();
                                        let expanded =
                                            props.expanded_session_groups.contains(&group_id);
                                        let (visible, hidden) = apply_attention_watermark(
                                            &other_sessions,
                                            props.active_session_id,
                                            expanded,
                                        );
                                        let (_, collapsed_hidden) = apply_attention_watermark(
                                            &other_sessions,
                                            props.active_session_id,
                                            false,
                                        );
                                        let mut other_col = v_flex().gap_1();
                                        if !props.workspaces.is_empty() {
                                            other_col = other_col.child(
                                                div()
                                                    .px_1p5()
                                                    .text_size(px(FONT_SIZE_META))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.fg_muted)
                                                    .child(t.sidebar_other_sessions),
                                            );
                                        }
                                        for s in visible {
                                            other_col = other_col.child(render_session_row(
                                                row_counter,
                                                s,
                                                now,
                                                &props,
                                                p,
                                                &handlers,
                                            ));
                                            row_counter += 1;
                                        }
                                        if hidden > 0 || (expanded && collapsed_hidden > 0) {
                                            let gid = group_id;
                                            let on_toggle =
                                                Rc::clone(&handlers.on_toggle_group_expand);
                                            let label = if hidden > 0 {
                                                format_show_more_sessions(hidden, props.locale)
                                            } else {
                                                t.sidebar_show_less.to_owned()
                                            };
                                            other_col = other_col.child(
                                                div()
                                                    .id(("sidebar-other-more", row_counter))
                                                    .cursor_pointer()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .hover(|s| s.bg(p.card_hover_bg))
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(p.accent)
                                                    .on_click(move |_, window, cx| {
                                                        on_toggle(gid.clone(), window, cx);
                                                    })
                                                    .child(label),
                                            );
                                        }
                                        col = col.child(other_col);
                                    }

                                    col.into_any_element()
                                })
                                .child(
                                    // Collapsible local History section with live search, subagent filter & error retry
                                    v_flex()
                                        .pt_2()
                                        .border_t_1()
                                        .border_color(p.border_subtle)
                                        .gap_1p5()
                                        .child(
                                            h_flex()
                                                .id("sidebar-history-toggle")
                                                .cursor_pointer()
                                                .px_1p5()
                                                .py_1()
                                                .rounded_sm()
                                                .hover(|s| s.bg(p.card_hover_bg))
                                                .items_center()
                                                .justify_between()
                                                .on_click(move |_, window, cx| {
                                                    on_toggle_history(window, cx);
                                                })
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(
                                                            Icon::new(if props.history_expanded {
                                                                IconName::ChevronDown
                                                            } else {
                                                                IconName::ChevronRight
                                                            })
                                                            .xsmall()
                                                            .text_color(p.fg_muted),
                                                        )
                                                        .child(
                                                            Icon::new(IconName::GalleryVerticalEnd)
                                                                .xsmall()
                                                                .text_color(p.fg_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_META))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(p.fg_muted)
                                                                .child(t.sidebar_history),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .when(props.history_loading, |row| {
                                                            row.child(
                                                                Icon::new(IconName::LoaderCircle)
                                                                    .xsmall()
                                                                    .text_color(p.accent),
                                                            )
                                                        })
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_META))
                                                                .text_color(if props.history_loading {
                                                                    p.accent
                                                                } else {
                                                                    p.fg_muted
                                                                })
                                                                .child(if props.history_loading {
                                                                    loc(
                                                                        props.locale,
                                                                        "同步中…",
                                                                        "Syncing…",
                                                                    )
                                                                    .to_owned()
                                                                } else {
                                                                    history_badge_count.to_string()
                                                                }),
                                                        ),
                                                ),
                                        )
                                        .when(props.history_expanded, |hist| {
                                            let show_all = props.history_show_subagents;
                                            let subagent_caption = format_history_subagent_caption(
                                                filtered_history.main_total,
                                                filtered_history.hidden_subagents,
                                                filtered_history.total_resumable,
                                                show_all,
                                                props.locale,
                                            );
                                            let main_filter_label = format!(
                                                "{} ({})",
                                                loc(props.locale, "仅主会话", "Main"),
                                                filtered_history.main_total
                                            );
                                            let all_filter_label = format!(
                                                "{} ({})",
                                                loc(props.locale, "全部", "All"),
                                                filtered_history.total_resumable
                                            );
                                            let has_query =
                                                !props.history_search_query.trim().is_empty();
                                            let hist = hist
                                                .when_some(
                                                    props.resume_error,
                                                    |col, (failed_entry, err_msg)| {
                                                        let entry_retry = failed_entry.clone();
                                                        let retry_cb = Rc::clone(&on_retry_resume);
                                                        let dismiss_cb =
                                                            Rc::clone(&on_dismiss_resume_err);
                                                        col.child(
                                                            v_flex()
                                                                .mx_1()
                                                                .p_2()
                                                                .gap_1()
                                                                .rounded_md()
                                                                .bg(p.danger_bg)
                                                                .border_1()
                                                                .border_color(p.danger_border)
                                                                .child(
                                                                    div()
                                                                        .text_size(px(FONT_SIZE_META))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(p.danger_fg)
                                                                        .truncate()
                                                                        .child(
                                                                            failed_entry
                                                                                .title
                                                                                .clone(),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(FONT_SIZE_META))
                                                                        .text_color(p.danger_fg)
                                                                        .child(err_msg.clone()),
                                                                )
                                                                .child(
                                                                    h_flex()
                                                                        .items_center()
                                                                        .justify_end()
                                                                        .gap_1()
                                                                        .child(
                                                                            Button::new(
                                                                                "sidebar-resume-err-retry",
                                                                            )
                                                                            .secondary()
                                                                            .xsmall()
                                                                            .label(t.common_retry)
                                                                            .on_click(
                                                                                move |_,
                                                                                      window,
                                                                                      cx| {
                                                                                    retry_cb(
                                                                                        entry_retry
                                                                                            .clone(),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            Button::new(
                                                                                "sidebar-resume-err-dismiss",
                                                                            )
                                                                            .ghost()
                                                                            .xsmall()
                                                                            .label(t.common_close)
                                                                            .on_click(
                                                                                move |_,
                                                                                      window,
                                                                                      cx| {
                                                                                    dismiss_cb(
                                                                                        window, cx,
                                                                                    );
                                                                                },
                                                                            ),
                                                                        ),
                                                                ),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    // Row 1: full-width search box; Row 2: Main/All segmented buttons + subagent caption
                                                    v_flex()
                                                        .px_1()
                                                        .gap_1p5()
                                                        .child(
                                                            Input::new(props.history_search_input)
                                                                .small(),
                                                        )
                                                        .child(
                                                            h_flex()
                                                                .w_full()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .child(
                                                                    h_flex()
                                                                        .id("sidebar-hist-filter-main")
                                                                        .cursor_pointer()
                                                                        .flex_1()
                                                                        .min_h(px(26.))
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .gap_1()
                                                                        .px_2()
                                                                        .py_0p5()
                                                                        .rounded_md()
                                                                        .bg(if !show_all {
                                                                            p.accent_soft
                                                                        } else {
                                                                            p.card_bg
                                                                        })
                                                                        .border_1()
                                                                        .border_color(if !show_all {
                                                                            p.accent
                                                                        } else {
                                                                            p.border
                                                                        })
                                                                        .hover(|s| {
                                                                            s.bg(p.card_hover_bg)
                                                                        })
                                                                        .text_size(px(FONT_SIZE_META))
                                                                        .font_weight(if !show_all {
                                                                            FontWeight::SEMIBOLD
                                                                        } else {
                                                                            FontWeight::MEDIUM
                                                                        })
                                                                        .text_color(if !show_all {
                                                                            p.fg
                                                                        } else {
                                                                            p.fg_secondary
                                                                        })
                                                                        .on_click(
                                                                            move |_, window, cx| {
                                                                                if show_all {
                                                                                    on_toggle_subagents_main(window, cx);
                                                                                }
                                                                            },
                                                                        )
                                                                        .when(!show_all, |el| {
                                                                            el.child(
                                                                                Icon::new(
                                                                                    IconName::Check,
                                                                                )
                                                                                .xsmall()
                                                                                .text_color(
                                                                                    p.accent,
                                                                                ),
                                                                            )
                                                                        })
                                                                        .child(
                                                                            div()
                                                                                .truncate()
                                                                                .child(
                                                                                    main_filter_label,
                                                                                ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    h_flex()
                                                                        .id("sidebar-hist-filter-all")
                                                                        .cursor_pointer()
                                                                        .flex_1()
                                                                        .min_h(px(26.))
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .gap_1()
                                                                        .px_2()
                                                                        .py_0p5()
                                                                        .rounded_md()
                                                                        .bg(if show_all {
                                                                            p.accent_soft
                                                                        } else {
                                                                            p.card_bg
                                                                        })
                                                                        .border_1()
                                                                        .border_color(if show_all {
                                                                            p.accent
                                                                        } else {
                                                                            p.border
                                                                        })
                                                                        .hover(|s| {
                                                                            s.bg(p.card_hover_bg)
                                                                        })
                                                                        .text_size(px(FONT_SIZE_META))
                                                                        .font_weight(if show_all {
                                                                            FontWeight::SEMIBOLD
                                                                        } else {
                                                                            FontWeight::MEDIUM
                                                                        })
                                                                        .text_color(if show_all {
                                                                            p.fg
                                                                        } else {
                                                                            p.fg_secondary
                                                                        })
                                                                        .on_click(
                                                                            move |_, window, cx| {
                                                                                if !show_all {
                                                                                    on_toggle_subagents_all(window, cx);
                                                                                }
                                                                            },
                                                                        )
                                                                        .when(show_all, |el| {
                                                                            el.child(
                                                                                Icon::new(
                                                                                    IconName::Check,
                                                                                )
                                                                                .xsmall()
                                                                                .text_color(
                                                                                    p.accent,
                                                                                ),
                                                                            )
                                                                        })
                                                                        .child(
                                                                            div()
                                                                                .truncate()
                                                                                .child(
                                                                                    all_filter_label,
                                                                                ),
                                                                        ),
                                                                ),
                                                        )
                                                        .when_some(
                                                            subagent_caption,
                                                            |col, caption| {
                                                                let scope_note = loc(
                                                                    props.locale,
                                                                    "已打开会话在上方",
                                                                    "Open sessions above",
                                                                );
                                                                col.child(
                                                                    div()
                                                                        .px_0p5()
                                                                        .text_size(px(
                                                                            FONT_SIZE_META,
                                                                        ))
                                                                        .text_color(p.fg_muted)
                                                                        .truncate()
                                                                        .child(format!(
                                                                            "{scope_note} · {caption}"
                                                                        )),
                                                                )
                                                            },
                                                        ),
                                                );

                                            if filtered_history.visible.is_empty() {
                                                hist.child(
                                                    div()
                                                        .px_2()
                                                        .py_1p5()
                                                        .text_size(px(FONT_SIZE_META))
                                                        .text_color(p.fg_muted)
                                                        .child(if has_query {
                                                            t.sidebar_history_no_match
                                                        } else {
                                                            t.sidebar_no_history
                                                        }),
                                                )
                                            } else {
                                                hist.child(
                                                    v_flex().gap_1p5().children(
                                                        filtered_history
                                                            .visible
                                                            .into_iter()
                                                            .enumerate()
                                                            .map(|(h_idx, entry)| {
                                                                let entry_clone = entry.clone();
                                                                let is_resuming =
                                                                    props.resuming_session_id
                                                                        == Some(&entry.id);
                                                                let on_resume = Rc::clone(
                                                                    &handlers.on_resume_historical,
                                                                );
                                                                let (h_bg, h_fg, h_border) =
                                                                    harness_badge_colors(
                                                                        &entry.harness,
                                                                        p,
                                                                    );
                                                                v_flex()
                                                                    .id((
                                                                        "sidebar-history-row",
                                                                        h_idx,
                                                                    ))
                                                                    .cursor(if is_busy_lifecycle {
                                                                        CursorStyle::Arrow
                                                                    } else {
                                                                        CursorStyle::PointingHand
                                                                    })
                                                                    .px_2()
                                                                    .py_2()
                                                                    .gap_1()
                                                                    .rounded_md()
                                                                    .bg(if is_resuming {
                                                                        p.accent_soft
                                                                    } else {
                                                                        transparent_black()
                                                                    })
                                                                    .when(!is_busy_lifecycle, |el| {
                                                                        el.hover(|s| {
                                                                            s.bg(p.card_hover_bg)
                                                                        })
                                                                    })
                                                                    .on_click(
                                                                        move |_, window, cx| {
                                                                            if !is_busy_lifecycle {
                                                                                on_resume(
                                                                                    entry_clone
                                                                                        .clone(),
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            }
                                                                        },
                                                                    )
                                                                    .child(
                                                                        // Up to 2 clean readable lines with generous line height
                                                                        div()
                                                                            .id((
                                                                                "sidebar-hist-title",
                                                                                h_idx,
                                                                            ))
                                                                            .text_size(px(
                                                                                FONT_SIZE_UI,
                                                                            ))
                                                                            .line_height(px(19.))
                                                                            .max_h(px(38.))
                                                                            .overflow_hidden()
                                                                            .text_color(p.fg)
                                                                            .font_weight(
                                                                                if is_resuming {
                                                                                    FontWeight::SEMIBOLD
                                                                                } else {
                                                                                    FontWeight::MEDIUM
                                                                                },
                                                                            )
                                                                            .tooltip({
                                                                                let full_title =
                                                                                    entry
                                                                                        .title
                                                                                        .clone();
                                                                                move |window, cx| {
                                                                                    Tooltip::new(
                                                                                        full_title
                                                                                            .clone(),
                                                                                    )
                                                                                    .build(
                                                                                        window, cx,
                                                                                    )
                                                                                }
                                                                            })
                                                                            .child(
                                                                                entry.title.clone(),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        h_flex()
                                                                            .items_center()
                                                                            .justify_between()
                                                                            .gap_1p5()
                                                                            .child(
                                                                                h_flex()
                                                                                    .items_center()
                                                                                    .gap_1p5()
                                                                                    .min_w_0()
                                                                                    .child(
                                                                                        div()
                                                                                            .px_1p5()
                                                                                            .py(px(1.))
                                                                                            .rounded_sm()
                                                                                            .bg(h_bg)
                                                                                            .border_1()
                                                                                            .border_color(h_border)
                                                                                            .text_size(px(11.))
                                                                                            .font_weight(FontWeight::MEDIUM)
                                                                                            .text_color(h_fg)
                                                                                            .child(harness_short_label(
                                                                                                &entry.harness,
                                                                                            )),
                                                                                    )
                                                                                    .when(
                                                                                        entry
                                                                                            .is_subagent,
                                                                                        |meta| {
                                                                                            meta.child(
                                                                                                div()
                                                                                                    .px_1()
                                                                                                    .rounded_sm()
                                                                                                    .bg(p.selected_bg)
                                                                                                    .text_size(px(11.))
                                                                                                    .text_color(p.fg_muted)
                                                                                                    .child(t.sidebar_subagent_badge),
                                                                                            )
                                                                                        },
                                                                                    ),
                                                                            )
                                                                            .child(if is_resuming {
                                                                                h_flex()
                                                                                    .items_center()
                                                                                    .gap_1()
                                                                                    .text_size(px(
                                                                                        FONT_SIZE_META,
                                                                                    ))
                                                                                    .text_color(
                                                                                        p.accent,
                                                                                    )
                                                                                    .child(
                                                                                        Icon::new(
                                                                                            IconName::LoaderCircle,
                                                                                        )
                                                                                        .xsmall()
                                                                                        .text_color(
                                                                                            p.accent,
                                                                                        ),
                                                                                    )
                                                                                    .child(t.sidebar_history_resuming)
                                                                                    .into_any_element()
                                                                            } else {
                                                                                div()
                                                                                    .text_size(px(
                                                                                        FONT_SIZE_META,
                                                                                    ))
                                                                                    .text_color(
                                                                                        p.fg_muted,
                                                                                    )
                                                                                    .child(
                                                                                        if entry.has_known_timestamp() {
                                                                                            format_relative_time(
                                                                                                entry
                                                                                                    .updated_at,
                                                                                                now,
                                                                                                props
                                                                                                    .locale,
                                                                                            )
                                                                                        } else {
                                                                                            loc(
                                                                                                props.locale,
                                                                                                "已保存",
                                                                                                "Saved",
                                                                                            )
                                                                                            .to_owned()
                                                                                        },
                                                                                    )
                                                                                    .into_any_element()
                                                                            }),
                                                                    )
                                                            }),
                                                    ),
                                                )
                                            }
                                        }),
                                ),
                        ),
                ),
        )
        .child(
            // Section 4: Quiet bottom Settings bar
            h_flex()
                .id("sidebar-settings-footer")
                .cursor_pointer()
                .px_3()
                .py_2p5()
                .border_t_1()
                .border_color(p.border)
                .items_center()
                .justify_between()
                .hover(|s| s.bg(p.card_hover_bg))
                .on_click(move |_, window, cx| {
                    on_open_settings(window, cx);
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Icon::new(IconName::Settings)
                                .small()
                                .text_color(p.fg_secondary),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg)
                                .child(t.sidebar_settings),
                        ),
                )
                .child(
                    div()
                        .px_1p5()
                        .py(px(2.))
                        .rounded_sm()
                        .bg(p.selected_bg)
                        .border_1()
                        .border_color(p.border_subtle)
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(FONT_SIZE_META))
                        .text_color(p.fg_secondary)
                        .child(shortcut_mod(",")),
                ),
        )
}

fn render_session_row(
    idx: usize,
    session: &SessionState,
    now: chrono::DateTime<Utc>,
    props: &SidebarProps<'_>,
    p: &CockpitPalette,
    handlers: &SidebarHandlers,
) -> impl IntoElement {
    let summary = &session.summary;
    let is_active = props.active_session_id == Some(&summary.id);
    let is_renaming = props.renaming_session_id == Some(&summary.id);
    let is_confirming_close = props.confirm_close_session_id == Some(&summary.id);
    let is_menu_open = props.open_session_menu_id == Some(&summary.id);
    let sid_select = summary.id.clone();
    let sid_close = summary.id.clone();
    let sid_pin = summary.id.clone();
    let sid_rename = summary.id.clone();
    let sid_menu = summary.id.clone();
    let is_pinned = summary.is_pinned;
    let on_select = Rc::clone(&handlers.on_select_session);
    let on_close = Rc::clone(&handlers.on_close_session);
    let on_pin = Rc::clone(&handlers.on_toggle_pin_session);
    let on_start_rename = Rc::clone(&handlers.on_start_rename_session);
    let on_commit_rename = Rc::clone(&handlers.on_commit_rename_session);
    let on_cancel_rename = Rc::clone(&handlers.on_cancel_rename_session);
    let on_menu_change = Rc::clone(&handlers.on_session_menu_open_change);
    let (h_bg, h_fg, h_border) = harness_badge_colors(&summary.harness, p);
    let pending = summary.pending_approval_count;
    let p_copy = *p;
    let locale = props.locale;

    // Active session uses clean left rail + soft tint without stacking an extra outer border
    // or idle blue dot; status dot appears only for active states (streaming/approval/error/unread).
    let show_status_dot = summary.status != SessionStatus::Idle || summary.has_unread;
    h_flex()
        .id(("sidebar-session-row", idx))
        .group("session-row")
        .cursor_pointer()
        .relative()
        .overflow_hidden()
        .rounded_md()
        .bg(if is_active {
            p.selected_bg
        } else {
            transparent_black()
        })
        .hover(|s| s.bg(p.card_hover_bg))
        .on_click(move |_, window, cx| {
            if !is_renaming {
                on_select(sid_select.clone(), window, cx);
            }
        })
        .when(is_active, |row| {
            // Crisp 3px left accent rail for the selected session
            row.child(div().w(px(3.)).self_stretch().flex_shrink_0().bg(p.accent))
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .px_2p5()
                .py_2()
                .gap_1()
                .child(if is_renaming {
                    h_flex()
                        .items_center()
                        .gap_1()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(props.rename_input).xsmall()),
                        )
                        .child(
                            div()
                                .id(("sidebar-rename-ok", idx))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(24.))
                                .rounded_sm()
                                .bg(p.primary_btn_bg)
                                .hover(|s| s.bg(p.primary_btn_hover_bg))
                                .tooltip({
                                    let save_tip = strings(locale).common_save;
                                    move |window, cx| Tooltip::new(save_tip).build(window, cx)
                                })
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    on_commit_rename(window, cx);
                                })
                                .child(
                                    Icon::new(IconName::Check)
                                        .xsmall()
                                        .text_color(p.primary_btn_fg),
                                ),
                        )
                        .child(
                            Button::new(("sidebar-rename-cancel", idx))
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::Close))
                                .tooltip(strings(locale).common_cancel)
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    on_cancel_rename(window, cx);
                                }),
                        )
                        .into_any_element()
                } else {
                    let on_menu_open = Rc::clone(&on_menu_change);
                    let on_menu_close_pin = Rc::clone(&on_menu_change);
                    let on_menu_close_rename = Rc::clone(&on_menu_change);
                    let full_session_title = summary.title.clone();
                    let actions_tip = match locale {
                        ResolvedLocale::ZhCn => "会话操作",
                        ResolvedLocale::EnUs => "Session actions",
                    };
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .when(show_status_dot, |row| {
                            row.child(div().size(px(7.)).rounded_full().flex_shrink_0().bg(
                                if summary.has_unread && summary.status == SessionStatus::Idle {
                                    p.accent
                                } else {
                                    status_dot_color(summary.status, p)
                                },
                            ))
                        })
                        .child(
                            div()
                                .id(("sidebar-session-title", idx))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(if is_active || summary.has_unread {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(p.fg)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(full_session_title.clone()).build(window, cx)
                                })
                                .child(summary.title.clone()),
                        )
                        .when(pending > 0, |row| {
                            row.child(
                                div()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(p.approval_bg)
                                    .border_1()
                                    .border_color(p.approval_border)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.approval_fg)
                                    .child(pending.to_string()),
                            )
                        })
                        .child(
                            // Keep a stable 26x26px right flex slot at all times so opening the menu
                            // never shifts from `absolute` into normal flow or causes title jitter.
                            div()
                                .id(("sidebar-session-more-wrap", idx))
                                .flex_shrink_0()
                                .w(px(26.))
                                .h(px(26.))
                                .when(!is_menu_open && !is_confirming_close, |wrap| {
                                    wrap.opacity(if is_active { 0.55 } else { 0.0 })
                                        .group_hover("session-row", |s| s.opacity(1.0))
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(|_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    Popover::new(("sidebar-session-menu", idx))
                                        .anchor(Anchor::TopRight)
                                        .offset(px(4.))
                                        .open(is_menu_open)
                                        .on_open_change(move |open: &bool, window, cx| {
                                            on_menu_open(
                                                if *open { Some(sid_menu.clone()) } else { None },
                                                window,
                                                cx,
                                            );
                                        })
                                        .trigger(
                                            Button::new(("sidebar-session-more-btn", idx))
                                                .ghost()
                                                .small()
                                                .w(px(26.))
                                                .h(px(26.))
                                                .tooltip(actions_tip)
                                                .icon(Icon::new(IconName::Ellipsis)),
                                        )
                                        .content(move |_, _, _| {
                                            let t_menu = strings(locale);
                                            let pin_cb = Rc::clone(&on_pin);
                                            let pin_close = Rc::clone(&on_menu_close_pin);
                                            let rename_cb = Rc::clone(&on_start_rename);
                                            let rename_close = Rc::clone(&on_menu_close_rename);
                                            let close_cb = Rc::clone(&on_close);
                                            let sid_p = sid_pin.clone();
                                            let sid_r = sid_rename.clone();
                                            let sid_c = sid_close.clone();

                                            v_flex()
                                                .w(px(176.))
                                                .p_1()
                                                .gap_0p5()
                                                .child(
                                                    h_flex()
                                                        .id(("session-menu-pin", idx))
                                                        .cursor_pointer()
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded_sm()
                                                        .items_center()
                                                        .gap_2()
                                                        .hover(|s| s.bg(p_copy.card_hover_bg))
                                                        .text_size(px(FONT_SIZE_UI))
                                                        .text_color(p_copy.fg)
                                                        .on_click(move |_, window, cx| {
                                                            cx.stop_propagation();
                                                            pin_close(None, window, cx);
                                                            pin_cb(sid_p.clone(), window, cx);
                                                        })
                                                        .child(
                                                            Icon::new(if is_pinned {
                                                                IconName::StarOff
                                                            } else {
                                                                IconName::Star
                                                            })
                                                            .small()
                                                            .text_color(if is_pinned {
                                                                p_copy.accent
                                                            } else {
                                                                p_copy.fg_muted
                                                            }),
                                                        )
                                                        .child(if is_pinned {
                                                            t_menu.sidebar_action_unpin
                                                        } else {
                                                            t_menu.sidebar_action_pin
                                                        }),
                                                )
                                                .child(
                                                    h_flex()
                                                        .id(("session-menu-rename", idx))
                                                        .cursor_pointer()
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded_sm()
                                                        .items_center()
                                                        .gap_2()
                                                        .hover(|s| s.bg(p_copy.card_hover_bg))
                                                        .text_size(px(FONT_SIZE_UI))
                                                        .text_color(p_copy.fg)
                                                        .on_click(move |_, window, cx| {
                                                            cx.stop_propagation();
                                                            rename_close(None, window, cx);
                                                            rename_cb(sid_r.clone(), window, cx);
                                                        })
                                                        .child(
                                                            Icon::new(IconName::ALargeSmall)
                                                                .small()
                                                                .text_color(p_copy.fg_muted),
                                                        )
                                                        .child(t_menu.sidebar_action_rename),
                                                )
                                                .child(
                                                    div()
                                                        .h(px(1.))
                                                        .my_0p5()
                                                        .bg(p_copy.border_subtle),
                                                )
                                                .child(
                                                    h_flex()
                                                        .id(("session-menu-close", idx))
                                                        .cursor_pointer()
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded_sm()
                                                        .items_center()
                                                        .gap_2()
                                                        .bg(if is_confirming_close {
                                                            p_copy.danger_bg
                                                        } else {
                                                            transparent_black()
                                                        })
                                                        .border_1()
                                                        .border_color(if is_confirming_close {
                                                            p_copy.danger_border
                                                        } else {
                                                            transparent_black()
                                                        })
                                                        .hover(|s| s.bg(p_copy.danger_bg))
                                                        .text_size(px(FONT_SIZE_UI))
                                                        .font_weight(if is_confirming_close {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(p_copy.danger_fg)
                                                        .on_click(move |_, window, cx| {
                                                            cx.stop_propagation();
                                                            close_cb(sid_c.clone(), window, cx);
                                                        })
                                                        .child(
                                                            Icon::new(IconName::Close)
                                                                .small()
                                                                .text_color(p_copy.danger_fg),
                                                        )
                                                        .child(if is_confirming_close {
                                                            t_menu.sidebar_action_confirm_close
                                                        } else {
                                                            t_menu.sidebar_action_close
                                                        }),
                                                )
                                        }),
                                ),
                        )
                        .into_any_element()
                })
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .pl_3()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded_sm()
                                        .bg(h_bg)
                                        .border_1()
                                        .border_color(h_border)
                                        .text_size(px(FONT_SIZE_META))
                                        .text_color(h_fg)
                                        .child(harness_short_label(&summary.harness)),
                                )
                                .when_some(summary.git_branch.clone(), |meta, branch| {
                                    meta.child(
                                        div()
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.fg_muted)
                                            .truncate()
                                            .max_w(px(96.))
                                            .child(branch),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_META))
                                .text_color(p.fg_muted)
                                .child(format_relative_time(summary.updated_at, now, props.locale)),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{SESSION_WATERMARK_BASE, apply_attention_watermark};
    use amazme_core::{
        ApprovalModePreset, HarnessKind, SessionId, SessionState, SessionStatus, SessionSummary,
        ThinkingLevel,
    };
    use chrono::{Duration, Utc};

    fn make_session(id: &str, mins_ago: i64, status: SessionStatus, unread: bool) -> SessionState {
        let ts = Utc::now() - Duration::minutes(mins_ago);
        SessionState::from_summary(SessionSummary {
            id: SessionId::new(id),
            harness: HarnessKind::Pi,
            title: format!("Session {id}"),
            workspace_path: None,
            git_branch: None,
            provider: None,
            model_id: None,
            thinking_level: ThinkingLevel::Medium,
            status,
            message_count: 1,
            pending_message_count: 0,
            pending_approval_count: 0,
            context_budget: None,
            parent_session_id: None,
            created_at: ts,
            updated_at: ts,
            is_pinned: false,
            has_unread: unread,
            approval_mode: ApprovalModePreset::Ask,
            supported_thinking_levels: Vec::new(),
        })
    }

    #[test]
    fn attention_watermark_always_surfaces_urgent_sessions_above_cap() {
        let mut sessions = Vec::new();
        for i in 0..8 {
            sessions.push(make_session(
                &format!("idle-{i}"),
                i,
                SessionStatus::Idle,
                false,
            ));
        }
        // An older session that is streaming must still surface!
        sessions.push(make_session(
            "running-old",
            90,
            SessionStatus::Streaming,
            false,
        ));
        sessions.push(make_session("unread-old", 120, SessionStatus::Idle, true));

        let refs: Vec<&SessionState> = sessions.iter().collect();
        let (visible, hidden) = apply_attention_watermark(&refs, None, false);
        assert_eq!(visible.len(), SESSION_WATERMARK_BASE + 2);
        assert_eq!(hidden, 3);
        assert!(
            visible
                .iter()
                .any(|s| s.summary.id == SessionId::new("running-old"))
        );
        assert!(
            visible
                .iter()
                .any(|s| s.summary.id == SessionId::new("unread-old"))
        );

        let (expanded_vis, expanded_hidden) = apply_attention_watermark(&refs, None, true);
        assert_eq!(expanded_vis.len(), sessions.len());
        assert_eq!(expanded_hidden, 0);
    }

    #[test]
    fn historical_session_filter_hides_subagents_by_default_and_supports_search() {
        use super::{MAX_HISTORY_ITEMS, filter_historical_sessions};
        use amazme_core::HistoricalSessionEntry;
        use std::collections::HashSet;

        let now = Utc::now();
        let make_hist = |id: &str, title: &str, harness: HarnessKind, is_subagent: bool| {
            HistoricalSessionEntry {
                id: SessionId::new(id),
                harness,
                title: title.to_owned(),
                workspace: std::path::PathBuf::from("/tmp/ws"),
                model_id: None,
                storage_path: None,
                updated_at: now,
                message_count: 5,
                is_subagent,
            }
        };

        let entries = vec![
            make_hist("h1", "Fix Pi deep tree timeout", HarnessKind::Pi, false),
            make_hist("h2", "subagent-delegate: inspect ui", HarnessKind::Pi, true),
            make_hist(
                "h3",
                "Audit DSH sandbox",
                HarnessKind::DeepSeekHarness,
                false,
            ),
            make_hist(
                "h4",
                "subagent-reviewer: verify diff",
                HarnessKind::Pi,
                true,
            ),
            make_hist("open-1", "Already open", HarnessKind::Pi, false),
        ];

        let open_id = SessionId::new("open-1");
        let active_ids: HashSet<&SessionId> = HashSet::from([&open_id]);

        // Default mode hides subagents and excludes open sessions.
        let main_only =
            filter_historical_sessions(&entries, &active_ids, "", false, MAX_HISTORY_ITEMS);
        assert_eq!(main_only.main_total, 2);
        assert_eq!(main_only.hidden_subagents, 2);
        assert_eq!(main_only.total_resumable, 4);
        assert_eq!(main_only.visible.len(), 2);
        assert!(main_only.visible.iter().all(|e| !e.is_subagent));

        // Show-all mode reveals subagents too.
        let all = filter_historical_sessions(&entries, &active_ids, "", true, MAX_HISTORY_ITEMS);
        assert_eq!(all.hidden_subagents, 0);
        assert_eq!(all.visible.len(), 4);

        // Fuzzy search ranks matching title cleanly.
        let search =
            filter_historical_sessions(&entries, &active_ids, "sandbox", false, MAX_HISTORY_ITEMS);
        assert_eq!(search.visible.len(), 1);
        assert_eq!(search.visible[0].id, SessionId::new("h3"));

        // Subagent search when show_subagents=true finds delegate entry.
        let sub_search =
            filter_historical_sessions(&entries, &active_ids, "delegate", true, MAX_HISTORY_ITEMS);
        assert_eq!(sub_search.visible.len(), 1);
        assert_eq!(sub_search.visible[0].id, SessionId::new("h2"));
    }

    #[test]
    fn history_dedupes_active_sessions_by_workspace_and_title() {
        use super::{MAX_HISTORY_ITEMS, collect_excluded_history_ids, filter_historical_sessions};
        use amazme_core::HistoricalSessionEntry;

        let now = Utc::now();
        let mut active = make_session("runtime-1", 1, SessionStatus::Idle, false);
        active.summary.workspace_path = Some(std::path::PathBuf::from("/repo/amazme"));
        active.summary.title = "Refactor Inspector Preview".to_owned();

        let entries = vec![
            HistoricalSessionEntry {
                id: SessionId::new("disk-same-title"),
                harness: HarnessKind::Pi,
                title: "  refactor inspector preview ".to_owned(),
                workspace: std::path::PathBuf::from("/repo/amazme"),
                model_id: None,
                storage_path: None,
                updated_at: now,
                message_count: 4,
                is_subagent: false,
            },
            HistoricalSessionEntry {
                id: SessionId::new("disk-other-ws"),
                harness: HarnessKind::Pi,
                title: "Refactor Inspector Preview".to_owned(),
                workspace: std::path::PathBuf::from("/repo/other"),
                model_id: None,
                storage_path: None,
                updated_at: now,
                message_count: 4,
                is_subagent: false,
            },
            HistoricalSessionEntry {
                id: SessionId::new("disk-distinct"),
                harness: HarnessKind::DeepSeekHarness,
                title: "Another session".to_owned(),
                workspace: std::path::PathBuf::from("/repo/amazme"),
                model_id: None,
                storage_path: None,
                updated_at: now,
                message_count: 2,
                is_subagent: false,
            },
        ];

        let active_sessions = vec![active];
        let excluded = collect_excluded_history_ids(&entries, &active_sessions);
        let filtered =
            filter_historical_sessions(&entries, &excluded, "", false, MAX_HISTORY_ITEMS);
        assert_eq!(filtered.visible.len(), 2);
        assert!(
            !filtered
                .visible
                .iter()
                .any(|e| e.id == SessionId::new("disk-same-title"))
        );
        assert!(
            filtered
                .visible
                .iter()
                .any(|e| e.id == SessionId::new("disk-other-ws"))
        );
        assert!(
            filtered
                .visible
                .iter()
                .any(|e| e.id == SessionId::new("disk-distinct"))
        );
    }
}
