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
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{UiArgCallback, UiCallback};
use crate::i18n::{format_relative_time, format_show_more_sessions, strings};
use crate::theme::{CockpitPalette, harness_badge_colors, harness_short_label};

/// Base number of recent non-urgent sessions shown per workspace group before folding.
pub const SESSION_WATERMARK_BASE: usize = 5;

/// Callbacks wired from `CockpitView` into [`render_sidebar`].
pub struct SidebarHandlers {
    pub on_select_workspace: UiArgCallback<PathBuf>,
    pub on_pick_workspace_folder: UiCallback,
    pub on_remove_workspace: UiArgCallback<String>,
    pub on_pick_new_harness: UiArgCallback<HarnessKind>,
    pub on_create_session: UiArgCallback<HarnessKind>,
    pub on_select_session: UiArgCallback<SessionId>,
    pub on_close_session: UiArgCallback<SessionId>,
    pub on_toggle_pin_session: UiArgCallback<SessionId>,
    pub on_start_rename_session: UiArgCallback<SessionId>,
    pub on_commit_rename_session: UiCallback,
    pub on_cancel_rename_session: UiCallback,
    pub on_toggle_group_expand: UiArgCallback<String>,
    pub on_toggle_history: UiCallback,
    pub on_resume_historical: UiArgCallback<HistoricalSessionEntry>,
    pub on_open_settings: UiCallback,
}

/// Data props passed to [`render_sidebar`].
pub struct SidebarProps<'a> {
    pub locale: ResolvedLocale,
    pub workspaces: &'a [WorkspaceEntry],
    pub active_workspace_id: Option<&'a str>,
    pub selected_new_harness: &'a HarnessKind,
    pub sessions: &'a [SessionState],
    pub active_session_id: Option<&'a SessionId>,
    pub discovered_harnesses: &'a [DiscoveredHarness],
    pub historical_sessions: &'a [HistoricalSessionEntry],
    pub history_expanded: bool,
    pub expanded_session_groups: &'a HashSet<String>,
    pub renaming_session_id: Option<&'a SessionId>,
    pub rename_input: &'a Entity<InputState>,
    pub confirm_close_session_id: Option<&'a SessionId>,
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

    // Filter out historical sessions that are already open
    let active_ids: HashSet<&SessionId> = props.sessions.iter().map(|s| &s.summary.id).collect();
    let resumable_history: Vec<&HistoricalSessionEntry> = props
        .historical_sessions
        .iter()
        .filter(|h| !active_ids.contains(&h.id))
        .collect();

    let on_pick_ws = Rc::clone(&handlers.on_pick_workspace_folder);
    let on_create_primary = Rc::clone(&handlers.on_create_session);
    let selected_harness_clone = props.selected_new_harness.clone();
    let on_toggle_history = Rc::clone(&handlers.on_toggle_history);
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
                                .text_xs()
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
                        .px_2()
                        .py_1p5()
                        .rounded_md()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border_subtle)
                        .text_xs()
                        .text_color(p.fg_muted)
                        .child(t.sidebar_no_workspace)
                        .into_any_element()
                } else {
                    div()
                        .id("sidebar-workspaces-scroll")
                        .max_h(px(148.))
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
                                    .gap_1p5()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(if is_active {
                                        p.selected_bg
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
                                        .xsmall()
                                        .text_color(if is_active { p.accent } else { p.fg_muted }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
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
                                            .absolute()
                                            .right_1()
                                            .p(px(2.))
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
            // Section 2: + New Session launcher
            v_flex()
                .px_3()
                .py_2()
                .gap_1p5()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    h_flex().items_center().flex_wrap().gap_1().children(
                        launcher_harnesses
                            .into_iter()
                            .enumerate()
                            .map(|(idx, kind)| {
                                let selected = &kind == props.selected_new_harness;
                                let (bg, fg, border) = harness_badge_colors(&kind, p);
                                let pick = Rc::clone(&handlers.on_pick_new_harness);
                                let label = harness_short_label(&kind);
                                div()
                                    .id(("sidebar-harness-pick", idx))
                                    .cursor_pointer()
                                    .flex_1()
                                    .px_1p5()
                                    .py(px(3.))
                                    .rounded_md()
                                    .text_center()
                                    .text_xs()
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .bg(if selected { bg } else { p.card_bg })
                                    .text_color(if selected { fg } else { p.fg_secondary })
                                    .border_1()
                                    .border_color(if selected { border } else { p.border })
                                    .on_click(move |_, window, cx| {
                                        pick(kind.clone(), window, cx);
                                    })
                                    .child(label)
                            }),
                    ),
                )
                .child(
                    Button::new("sidebar-new-session")
                        .primary()
                        .small()
                        .w_full()
                        .icon(Icon::new(IconName::Plus))
                        .label(format!(
                            "{}{}{}",
                            t.sidebar_new_session_prefix,
                            harness_short_label(props.selected_new_harness),
                            t.sidebar_new_session_suffix
                        ))
                        .on_click(move |_, window, cx| {
                            on_create_primary(selected_harness_clone.clone(), window, cx);
                        }),
                ),
        )
        .child(
            // Section 3: Grouped Sessions + Collapsible History
            v_flex()
                .flex_1()
                .min_h_0()
                .child(
                    h_flex()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg_muted)
                                .child(t.sidebar_sessions),
                        )
                        .child(
                            div()
                                .text_xs()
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
                                        .text_xs()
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
                                                        .text_xs()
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
                                                .text_xs()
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
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .hover(|s| s.bg(p.card_hover_bg))
                                                    .text_xs()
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
                                                    .text_xs()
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
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .hover(|s| s.bg(p.card_hover_bg))
                                                    .text_xs()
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
                                    // Collapsible local History section
                                    v_flex()
                                        .pt_2()
                                        .border_t_1()
                                        .border_color(p.border_subtle)
                                        .gap_1()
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
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(p.fg_muted)
                                                                .child(t.sidebar_history),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(p.fg_muted)
                                                        .child(resumable_history.len().to_string()),
                                                ),
                                        )
                                        .when(props.history_expanded, |hist| {
                                            if resumable_history.is_empty() {
                                                hist.child(
                                                    div()
                                                        .px_2()
                                                        .py_1()
                                                        .text_xs()
                                                        .text_color(p.fg_muted)
                                                        .child(t.sidebar_no_history),
                                                )
                                            } else {
                                                hist.children(
                                                    resumable_history.into_iter().take(15).enumerate().map(
                                                        |(h_idx, entry)| {
                                                            let entry_clone = entry.clone();
                                                            let on_resume = Rc::clone(
                                                                &handlers.on_resume_historical,
                                                            );
                                                            let (h_bg, h_fg, h_border) =
                                                                harness_badge_colors(
                                                                    &entry.harness,
                                                                    p,
                                                                );
                                                            v_flex()
                                                                .id(("sidebar-history-row", h_idx))
                                                                .cursor_pointer()
                                                                .px_2()
                                                                .py_1p5()
                                                                .gap_0p5()
                                                                .rounded_md()
                                                                .hover(|s| s.bg(p.card_hover_bg))
                                                                .on_click(move |_, window, cx| {
                                                                    on_resume(
                                                                        entry_clone.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(p.fg_secondary)
                                                                        .truncate()
                                                                        .child(entry.title.clone()),
                                                                )
                                                                .child(
                                                                    h_flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .child(
                                                                            div()
                                                                                .px_1()
                                                                                .rounded_sm()
                                                                                .bg(h_bg)
                                                                                .border_1()
                                                                                .border_color(
                                                                                    h_border,
                                                                                )
                                                                                .text_xs()
                                                                                .text_color(h_fg)
                                                                                .child(
                                                                                    harness_short_label(
                                                                                        &entry
                                                                                            .harness,
                                                                                    ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_xs()
                                                                                .text_color(
                                                                                    p.fg_muted,
                                                                                )
                                                                                .child(
                                                                                    format_relative_time(
                                                                                        entry.updated_at,
                                                                                        now,
                                                                                        props.locale,
                                                                                    ),
                                                                                ),
                                                                        ),
                                                                )
                                                        },
                                                    ),
                                                )
                                            }
                                        }),
                                ),
                        ),
                ),
        )
        .child(
            // Section 4: Quiet bottom Settings bar (replaces diagnostic LOCAL HARNESSES block)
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
                                .xsmall()
                                .text_color(p.fg_secondary),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg)
                                .child(t.sidebar_settings),
                        ),
                )
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.))
                        .rounded_sm()
                        .bg(p.selected_bg)
                        .text_xs()
                        .text_color(p.fg_muted)
                        .child("⌘,"),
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
    let t = strings(props.locale);
    let summary = &session.summary;
    let is_active = props.active_session_id == Some(&summary.id);
    let is_renaming = props.renaming_session_id == Some(&summary.id);
    let is_confirming_close = props.confirm_close_session_id == Some(&summary.id);
    let sid_select = summary.id.clone();
    let sid_close = summary.id.clone();
    let sid_pin = summary.id.clone();
    let sid_rename = summary.id.clone();
    let on_select = Rc::clone(&handlers.on_select_session);
    let on_close = Rc::clone(&handlers.on_close_session);
    let on_pin = Rc::clone(&handlers.on_toggle_pin_session);
    let on_start_rename = Rc::clone(&handlers.on_start_rename_session);
    let on_commit_rename = Rc::clone(&handlers.on_commit_rename_session);
    let on_cancel_rename = Rc::clone(&handlers.on_cancel_rename_session);
    let (h_bg, h_fg, h_border) = harness_badge_colors(&summary.harness, p);
    let pending = summary.pending_approval_count;

    v_flex()
        .id(("sidebar-session-row", idx))
        .group("session-row")
        .cursor_pointer()
        .px_2()
        .py_1p5()
        .gap_1()
        .rounded_md()
        .bg(if is_active {
            p.selected_bg
        } else {
            transparent_black()
        })
        .border_1()
        .border_color(if is_active {
            p.border_strong
        } else {
            transparent_black()
        })
        .hover(|s| s.bg(p.card_hover_bg))
        .on_click(move |_, window, cx| {
            if !is_renaming {
                on_select(sid_select.clone(), window, cx);
            }
        })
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
                    Button::new(("sidebar-rename-ok", idx))
                        .primary()
                        .xsmall()
                        .icon(Icon::new(IconName::Check))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            on_commit_rename(window, cx);
                        }),
                )
                .child(
                    Button::new(("sidebar-rename-cancel", idx))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::Close))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            on_cancel_rename(window, cx);
                        }),
                )
                .into_any_element()
        } else {
            h_flex()
                .relative()
                .items_center()
                .gap_1p5()
                .child(div().size(px(7.)).rounded_full().flex_shrink_0().bg(
                    if summary.has_unread && summary.status == SessionStatus::Idle {
                        p.accent
                    } else {
                        status_dot_color(summary.status, p)
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(if is_active || summary.has_unread {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(p.fg)
                        .child(summary.title.clone()),
                )
                .when(pending > 0, |row| {
                    row.child(
                        div()
                            .px_1()
                            .rounded_full()
                            .bg(p.approval_bg)
                            .border_1()
                            .border_color(p.approval_border)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.approval_fg)
                            .child(pending.to_string()),
                    )
                })
                .child(
                    // Hover quick actions: overlay on hover (display:none when unhovered so titles keep full width
                    // and invisible buttons cannot be clicked accidentally); stay mounted inline during confirm-close.
                    // Must carry an `.id(...)` so GPUI allocates `InteractiveElementState::hover_state`
                    // and evaluates `.group_hover("session-row", ...)` during `request_layout`.
                    h_flex()
                        .id(("sidebar-session-actions", idx))
                        .items_center()
                        .gap_0p5()
                        .flex_shrink_0()
                        .when(!is_confirming_close, |actions| {
                            actions
                                .hidden()
                                .group_hover("session-row", |s| s.flex())
                                .absolute()
                                .right_0()
                                .px_0p5()
                                .rounded_sm()
                                .bg(if is_active {
                                    p.selected_bg
                                } else {
                                    p.card_hover_bg
                                })
                                .child(
                                    div()
                                        .id(("sidebar-session-pin", idx))
                                        .cursor_pointer()
                                        .p(px(2.))
                                        .rounded_sm()
                                        .hover(|s| s.bg(p.selected_bg))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            on_pin(sid_pin.clone(), window, cx);
                                        })
                                        .child(
                                            Icon::new(if summary.is_pinned {
                                                IconName::StarOff
                                            } else {
                                                IconName::Star
                                            })
                                            .xsmall()
                                            .text_color(if summary.is_pinned {
                                                p.accent
                                            } else {
                                                p.fg_muted
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(("sidebar-session-rename", idx))
                                        .cursor_pointer()
                                        .p(px(2.))
                                        .rounded_sm()
                                        .hover(|s| s.bg(p.selected_bg))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            on_start_rename(sid_rename.clone(), window, cx);
                                        })
                                        .child(
                                            Icon::new(IconName::ALargeSmall)
                                                .xsmall()
                                                .text_color(p.fg_muted),
                                        ),
                                )
                        })
                        .child(if is_confirming_close {
                            div()
                                .id(("sidebar-session-close-confirm", idx))
                                .cursor_pointer()
                                .px_1p5()
                                .py(px(1.))
                                .rounded_sm()
                                .bg(p.danger_bg)
                                .border_1()
                                .border_color(p.danger_border)
                                .text_xs()
                                .text_color(p.danger_fg)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    on_close(sid_close.clone(), window, cx);
                                })
                                .child(t.sidebar_confirm_close)
                                .into_any_element()
                        } else {
                            div()
                                .id(("sidebar-session-close", idx))
                                .cursor_pointer()
                                .p(px(2.))
                                .rounded_sm()
                                .hover(|s| s.bg(p.danger_bg))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    on_close(sid_close.clone(), window, cx);
                                })
                                .child(Icon::new(IconName::Close).xsmall().text_color(p.fg_muted))
                                .into_any_element()
                        }),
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
                        .gap_1()
                        .child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(h_bg)
                                .border_1()
                                .border_color(h_border)
                                .text_xs()
                                .text_color(h_fg)
                                .child(harness_short_label(&summary.harness)),
                        )
                        .when_some(summary.git_branch.clone(), |meta, branch| {
                            meta.child(
                                div()
                                    .text_xs()
                                    .text_color(p.fg_muted)
                                    .truncate()
                                    .max_w(px(90.))
                                    .child(branch),
                            )
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.fg_muted)
                        .child(format_relative_time(summary.updated_at, now, props.locale)),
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
}
