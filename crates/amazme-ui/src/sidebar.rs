//! Left resizable sidebar: Workspace switcher, `+ New Session` harness launcher,
//! parallel sessions list, and local discovered harnesses panel.

use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    DiscoveredHarness, HarnessKind, HarnessProtocol, SessionId, SessionState, SessionStatus,
    WorkspaceEntry,
};
use chrono::{DateTime, Utc};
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
use crate::theme::{CockpitPalette, harness_badge_colors, harness_short_label};

/// Callbacks wired from `CockpitView` into [`render_sidebar`].
pub struct SidebarHandlers {
    pub on_select_workspace: UiArgCallback<PathBuf>,
    pub on_toggle_add_workspace: UiCallback,
    pub on_submit_workspace: UiCallback,
    pub on_pick_new_harness: UiArgCallback<HarnessKind>,
    pub on_create_session: UiArgCallback<HarnessKind>,
    pub on_select_session: UiArgCallback<SessionId>,
    pub on_close_session: UiArgCallback<SessionId>,
    pub on_refresh_harnesses: UiCallback,
}

/// Data props passed to [`render_sidebar`].
pub struct SidebarProps<'a> {
    pub workspaces: &'a [WorkspaceEntry],
    pub active_workspace_id: Option<&'a str>,
    pub adding_workspace: bool,
    pub workspace_input: &'a Entity<InputState>,
    pub selected_new_harness: &'a HarnessKind,
    pub sessions: &'a [SessionState],
    pub active_session_id: Option<&'a SessionId>,
    pub discovered_harnesses: &'a [DiscoveredHarness],
}

/// Render a human-compact relative timestamp for session list rows.
pub fn format_relative_time(ts: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = now.signed_duration_since(ts).num_seconds().max(0);
    if secs < 45 {
        "now".to_owned()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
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

/// Render the left cockpit sidebar.
pub fn render_sidebar(
    props: SidebarProps<'_>,
    p: &CockpitPalette,
    handlers: SidebarHandlers,
) -> impl IntoElement {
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

    let on_toggle_add_ws = Rc::clone(&handlers.on_toggle_add_workspace);
    let on_submit_ws = Rc::clone(&handlers.on_submit_workspace);
    let on_create_primary = Rc::clone(&handlers.on_create_session);
    let selected_harness_clone = props.selected_new_harness.clone();
    let on_refresh_h = Rc::clone(&handlers.on_refresh_harnesses);

    v_flex()
        .size_full()
        .bg(p.sidebar_bg)
        .border_r_1()
        .border_color(p.border)
        .child(
            // Section 1: Workspaces header + switcher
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
                                .child("WORKSPACES"),
                        )
                        .child(
                            Button::new("sidebar-add-workspace-btn")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::Plus))
                                .label("Workspace")
                                .on_click(move |_, window, cx| {
                                    on_toggle_add_ws(window, cx);
                                }),
                        ),
                )
                .when(props.adding_workspace, |this| {
                    let submit = Rc::clone(&on_submit_ws);
                    this.child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(props.workspace_input).xsmall()),
                            )
                            .child(
                                Button::new("sidebar-add-workspace-confirm")
                                    .primary()
                                    .xsmall()
                                    .label("Add")
                                    .on_click(move |_, window, cx| {
                                        submit(window, cx);
                                    }),
                            ),
                    )
                })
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
                        .child("No workspace added yet")
                        .into_any_element()
                } else {
                    v_flex()
                        .gap_1()
                        .children(props.workspaces.iter().enumerate().map(|(idx, ws)| {
                            let is_active = active_ws.is_some_and(|a| a.id == ws.id);
                            let ws_path = ws.path.clone();
                            let on_select = Rc::clone(&handlers.on_select_workspace);
                            h_flex()
                                .id(("sidebar-ws", idx))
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
                                        .text_color(if is_active { p.fg } else { p.fg_secondary })
                                        .child(ws.name.clone()),
                                )
                        }))
                        .into_any_element()
                }),
        )
        .child(
            // Section 2: + New Session launcher with harness selector
            v_flex()
                .px_3()
                .py_2()
                .gap_1p5()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    h_flex().items_center().gap_1().children(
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
                            "New {} Session",
                            harness_short_label(props.selected_new_harness)
                        ))
                        .on_click(move |_, window, cx| {
                            on_create_primary(selected_harness_clone.clone(), window, cx);
                        }),
                ),
        )
        .child(
            // Section 3: Parallel sessions list (scrollable)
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
                                .child("SESSIONS"),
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
                        .child(if props.sessions.is_empty() {
                            div()
                                .px_2()
                                .py_4()
                                .text_xs()
                                .text_color(p.fg_muted)
                                .child("No active sessions. Launch Pi, DSH, or ACP above.")
                                .into_any_element()
                        } else {
                            v_flex()
                                .gap_1()
                                .children(props.sessions.iter().enumerate().map(
                                    |(idx, session)| {
                                        let summary = &session.summary;
                                        let is_active =
                                            props.active_session_id == Some(&summary.id);
                                        let sid_select = summary.id.clone();
                                        let sid_close = summary.id.clone();
                                        let on_select = Rc::clone(&handlers.on_select_session);
                                        let on_close = Rc::clone(&handlers.on_close_session);
                                        let (h_bg, h_fg, h_border) =
                                            harness_badge_colors(&summary.harness, p);
                                        let pending = summary.pending_approval_count;

                                        v_flex()
                                            .id(("sidebar-session-row", idx))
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
                                                on_select(sid_select.clone(), window, cx);
                                            })
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .size(px(7.))
                                                            .rounded_full()
                                                            .flex_shrink_0()
                                                            .bg(status_dot_color(
                                                                summary.status,
                                                                p,
                                                            )),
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
                                                        div()
                                                            .id(("sidebar-session-close", idx))
                                                            .cursor_pointer()
                                                            .p(px(2.))
                                                            .rounded_sm()
                                                            .hover(|s| s.bg(p.danger_bg))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                |_, _, cx| cx.stop_propagation(),
                                                            )
                                                            .on_click(move |_, window, cx| {
                                                                cx.stop_propagation();
                                                                on_close(
                                                                    sid_close.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            })
                                                            .child(
                                                                Icon::new(IconName::Close)
                                                                    .xsmall()
                                                                    .text_color(p.fg_muted),
                                                            ),
                                                    ),
                                            )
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
                                                                    .child(harness_short_label(
                                                                        &summary.harness,
                                                                    )),
                                                            )
                                                            .when_some(
                                                                summary.git_branch.clone(),
                                                                |meta, branch| {
                                                                    meta.child(
                                                                        div()
                                                                            .text_xs()
                                                                            .text_color(p.fg_muted)
                                                                            .truncate()
                                                                            .max_w(px(90.))
                                                                            .child(branch),
                                                                    )
                                                                },
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.fg_muted)
                                                            .child(format_relative_time(
                                                                summary.updated_at,
                                                                now,
                                                            )),
                                                    ),
                                            )
                                    },
                                ))
                                .into_any_element()
                        }),
                ),
        )
        .child(
            // Section 4: Local discovered harnesses
            v_flex()
                .px_3()
                .py_2()
                .gap_1()
                .border_t_1()
                .border_color(p.border)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg_muted)
                                .child("LOCAL HARNESSES"),
                        )
                        .child(
                            Button::new("sidebar-refresh-harnesses")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::RefreshCw))
                                .on_click(move |_, window, cx| {
                                    on_refresh_h(window, cx);
                                }),
                        ),
                )
                .child(if props.discovered_harnesses.is_empty() {
                    div()
                        .text_xs()
                        .text_color(p.fg_muted)
                        .child("Probing local binaries...")
                        .into_any_element()
                } else {
                    v_flex()
                        .gap(px(3.))
                        .children(
                            props
                                .discovered_harnesses
                                .iter()
                                .enumerate()
                                .map(|(idx, h)| {
                                    let kind = h.kind.clone();
                                    let available = h.available;
                                    let pick = Rc::clone(&handlers.on_pick_new_harness);
                                    let version_or_note = h
                                        .version
                                        .clone()
                                        .or_else(|| {
                                            if available {
                                                Some("ready".to_owned())
                                            } else {
                                                Some("not found".to_owned())
                                            }
                                        })
                                        .unwrap_or_default();

                                    h_flex()
                                        .id(("sidebar-discovered-h", idx))
                                        .when(available, |el| el.cursor_pointer())
                                        .items_center()
                                        .justify_between()
                                        .px_1p5()
                                        .py(px(3.))
                                        .rounded_sm()
                                        .hover(|s| s.bg(p.card_hover_bg))
                                        .on_click(move |_, window, cx| {
                                            if available {
                                                pick(kind.clone(), window, cx);
                                            }
                                        })
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(div().size(px(6.)).rounded_full().bg(
                                                    if available {
                                                        p.success_fg
                                                    } else {
                                                        p.fg_muted
                                                    },
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(if available {
                                                            p.fg
                                                        } else {
                                                            p.fg_muted
                                                        })
                                                        .child(h.display_name.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.fg_muted)
                                                .truncate()
                                                .max_w(px(86.))
                                                .child(version_or_note),
                                        )
                                }),
                        )
                        .into_any_element()
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::format_relative_time;
    use chrono::{Duration, Utc};

    #[test]
    fn relative_time_formats_cleanly() {
        let now = Utc::now();
        assert_eq!(
            format_relative_time(now - Duration::seconds(10), now),
            "now"
        );
        assert_eq!(format_relative_time(now - Duration::minutes(7), now), "7m");
        assert_eq!(format_relative_time(now - Duration::hours(3), now), "3h");
        assert_eq!(format_relative_time(now - Duration::days(2), now), "2d");
    }
}
