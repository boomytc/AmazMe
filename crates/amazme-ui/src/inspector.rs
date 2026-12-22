//! Collapsible 4-in-1 right Inspector panel:
//! 1. Diff & Files (`Diff` | `Files` | `Preview` with searchable workspace file browser & Attach to Chat)
//! 2. Context & Tree (honest non-zero context metrics + capability-gated Compact/Tree/Fork)
//! 3. Approvals (Global cross-session Approval Inbox with per-request inputs & diff preview)
//! 4. Terminal (Auto-resizing, Chinese IME-ready embedded PTY via `TerminalPaneView`)

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    ApprovalDecision, ApprovalInboxItem, ApprovalKind, ApprovalOutcome, ContextBudget,
    DiffFile as CoreDiffFile, DiffFileStatus, DiffLineKind, HarnessCapabilities, ResolvedApproval,
    ResolvedLocale, SessionId, SessionState, SessionTree, SessionTreeNode, WorkspaceFileItem,
};
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    diff::{Diff, DiffMode, DiffState},
    h_flex,
    input::{Input, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{
    FilePreview, InspectorTab, UiArg2Callback, UiArg3Callback, UiArgCallback, UiCallback,
};
use crate::composer::{format_tokens_compact, fuzzy_filter_workspace_files};
use crate::i18n::{LocaleTable, format_files_count, format_line_badge, strings};
use crate::terminal::TerminalPaneView;
use crate::theme::{CockpitPalette, MONO_FONT_FAMILY, harness_badge_colors, harness_short_label};

/// Display surface inside Inspector Tab 1 (`Diff` | `Files` | `Preview`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffTabSurface {
    #[default]
    DiffView,
    FilesBrowser,
    FilePreview,
}

/// Props rendered by [`render_inspector`].
pub struct InspectorProps<'a> {
    pub locale: ResolvedLocale,
    pub active_tab: InspectorTab,
    pub diff_surface: DiffTabSurface,
    pub diff_mode: DiffMode,
    pub diff_files: &'a [CoreDiffFile],
    pub selected_diff_path: Option<&'a str>,
    pub diff_state: &'a Entity<DiffState>,
    pub workspace_files: &'a [WorkspaceFileItem],
    pub file_search_input: &'a Entity<InputState>,
    pub file_search_query: &'a str,
    pub file_preview: Option<&'a FilePreview>,
    pub preview_scroll_handle: &'a ScrollHandle,
    pub active_session: Option<&'a SessionState>,
    pub active_capabilities: HarnessCapabilities,
    pub pending_approvals: &'a [ApprovalInboxItem],
    pub resolved_approvals: &'a [ResolvedApproval],
    pub approval_inputs: &'a HashMap<String, Entity<InputState>>,
    pub approvals_focus_handle: &'a FocusHandle,
    pub terminal_view: &'a Entity<TerminalPaneView>,
}

/// Callbacks wired from `CockpitView` into [`render_inspector`].
pub struct InspectorHandlers {
    pub on_select_tab: UiArgCallback<InspectorTab>,
    pub on_set_diff_surface: UiArgCallback<DiffTabSurface>,
    pub on_toggle_diff_mode: UiCallback,
    pub on_refresh_git_diff: UiCallback,
    pub on_refresh_workspace_files: UiCallback,
    pub on_select_diff_file: UiArgCallback<String>,
    pub on_open_workspace_file: UiArgCallback<String>,
    pub on_attach_preview_file: UiArgCallback<PathBuf>,
    pub on_compact_session: UiArgCallback<SessionId>,
    pub on_refresh_session_tree: UiArgCallback<SessionId>,
    pub on_fork_session: UiArg2Callback<SessionId, String>,
    pub on_focus_session: UiArgCallback<SessionId>,
    pub on_resolve_approval: UiArg2Callback<SessionId, ApprovalDecision>,
    pub on_submit_approval_reply: UiArg3Callback<SessionId, String, ApprovalKind>,
}

/// Synthesize a unified patch string from `amazme_core::DiffFile` records so `gpui-component`'s
/// `DiffFile::parse` can render GPU-accelerated split/unified diffs even when `raw_patch` is absent.
pub fn synthesize_unified_patch(files: &[CoreDiffFile]) -> String {
    let mut out = String::new();
    for file in files {
        if let Some(ref raw) = file.raw_patch
            && !raw.trim().is_empty()
        {
            out.push_str(raw);
            if !out.ends_with('\n') {
                out.push('\n');
            }
            continue;
        }
        let old_path = file.old_path.as_deref().unwrap_or(&file.path);
        out.push_str(&format!("diff --git a/{old_path} b/{}\n", file.path));
        match file.status {
            DiffFileStatus::Added | DiffFileStatus::Untracked => {
                out.push_str("--- /dev/null\n");
                out.push_str(&format!("+++ b/{}\n", file.path));
            }
            DiffFileStatus::Deleted => {
                out.push_str(&format!("--- a/{old_path}\n"));
                out.push_str("+++ /dev/null\n");
            }
            _ => {
                out.push_str(&format!("--- a/{old_path}\n"));
                out.push_str(&format!("+++ b/{}\n", file.path));
            }
        }
        for hunk in &file.hunks {
            if hunk.header.starts_with("@@") {
                out.push_str(&hunk.header);
                out.push('\n');
            } else {
                out.push_str(&format!(
                    "@@ -{},{} +{},{} @@\n",
                    hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
                ));
            }
            for line in &hunk.lines {
                let prefix = match line.kind {
                    DiffLineKind::Context => ' ',
                    DiffLineKind::Added => '+',
                    DiffLineKind::Removed => '-',
                };
                out.push(prefix);
                out.push_str(&line.content);
                out.push('\n');
            }
        }
    }
    out
}

fn diff_status_badge(status: DiffFileStatus, p: &CockpitPalette) -> (&'static str, Hsla) {
    match status {
        DiffFileStatus::Added => ("A", p.diff_add_fg),
        DiffFileStatus::Modified => ("M", p.approval_fg),
        DiffFileStatus::Deleted => ("D", p.diff_del_fg),
        DiffFileStatus::Renamed => ("R", p.accent),
        DiffFileStatus::Copied => ("C", p.accent),
        DiffFileStatus::Untracked => ("?", p.fg_muted),
    }
}

/// Render the collapsible 4-in-1 Inspector panel.
pub fn render_inspector(
    props: InspectorProps<'_>,
    p: &CockpitPalette,
    handlers: InspectorHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let pending_count = props.pending_approvals.len();

    v_flex()
        .size_full()
        .bg(p.inspector_bg)
        .border_l_1()
        .border_color(p.border)
        .child(
            // Segmented 4-tab bar
            h_flex()
                .px_2()
                .py_1p5()
                .gap_1()
                .border_b_1()
                .border_color(p.border)
                .bg(p.sidebar_bg)
                .children(
                    InspectorTab::ALL
                        .iter()
                        .copied()
                        .enumerate()
                        .map(|(idx, tab)| {
                            let active = tab == props.active_tab;
                            let on_select = Rc::clone(&handlers.on_select_tab);
                            let show_approval_dot =
                                tab == InspectorTab::Approvals && pending_count > 0;
                            let base_label = tab.label_localized(t);
                            let label = if tab == InspectorTab::Approvals && pending_count > 0 {
                                format!("{base_label} ({pending_count})")
                            } else {
                                base_label.to_owned()
                            };

                            h_flex()
                                .id(("inspector-tab", idx))
                                .cursor_pointer()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .justify_center()
                                .gap_1()
                                .px_1()
                                .py_1()
                                .rounded_md()
                                .bg(if active {
                                    p.selected_bg
                                } else {
                                    transparent_black()
                                })
                                .border_1()
                                .border_color(if active {
                                    p.border_strong
                                } else {
                                    transparent_black()
                                })
                                .hover(|s| s.bg(p.card_hover_bg))
                                .text_xs()
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if active {
                                    p.fg
                                } else if show_approval_dot {
                                    p.approval_fg
                                } else {
                                    p.fg_secondary
                                })
                                .on_click(move |_, window, cx| {
                                    on_select(tab, window, cx);
                                })
                                .when(show_approval_dot, |el| {
                                    el.child(
                                        div()
                                            .size(px(6.))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(p.approval_fg),
                                    )
                                })
                                .child(div().truncate().child(label))
                        }),
                ),
        )
        .child(div().flex_1().min_h_0().child(match props.active_tab {
            InspectorTab::DiffFiles => {
                render_diff_files_tab(&props, p, &handlers).into_any_element()
            }
            InspectorTab::ContextTree => {
                render_context_tree_tab(&props, p, &handlers).into_any_element()
            }
            InspectorTab::Approvals => {
                render_approvals_tab(&props, p, &handlers).into_any_element()
            }
            InspectorTab::Terminal => props.terminal_view.clone().into_any_element(),
        }))
}

fn render_diff_files_tab(
    props: &InspectorProps<'_>,
    p: &CockpitPalette,
    handlers: &InspectorHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let total_add: usize = props.diff_files.iter().map(|f| f.additions).sum();
    let total_del: usize = props.diff_files.iter().map(|f| f.deletions).sum();

    let on_toggle_mode = Rc::clone(&handlers.on_toggle_diff_mode);
    let on_refresh_diff = Rc::clone(&handlers.on_refresh_git_diff);
    let on_refresh_files = Rc::clone(&handlers.on_refresh_workspace_files);
    let on_surface_diff = Rc::clone(&handlers.on_set_diff_surface);
    let on_surface_files = Rc::clone(&handlers.on_set_diff_surface);
    let on_surface_preview = Rc::clone(&handlers.on_set_diff_surface);

    let is_files_browser = props.diff_surface == DiffTabSurface::FilesBrowser;
    let mode_label = match props.diff_mode {
        DiffMode::Split => t.inspector_diff_split,
        DiffMode::Unified => t.inspector_diff_unified,
        _ => t.inspector_diff_unified,
    };

    v_flex()
        .size_full()
        .child(
            // Diff / Files / Preview toolbar (hides Split/Unified when not in DiffView)
            h_flex()
                .px_3()
                .py_1p5()
                .items_center()
                .justify_between()
                .gap_2()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg)
                                .child(format_files_count(
                                    if props.diff_surface == DiffTabSurface::FilesBrowser {
                                        props.workspace_files.len()
                                    } else {
                                        props.diff_files.len()
                                    },
                                    props.locale,
                                )),
                        )
                        .when(props.diff_surface == DiffTabSurface::DiffView, |meta| {
                            meta.child(
                                div()
                                    .text_color(p.diff_add_fg)
                                    .child(format!("+{total_add}")),
                            )
                            .child(
                                div()
                                    .text_color(p.diff_del_fg)
                                    .child(format!("-{total_del}")),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .child({
                            let btn = Button::new("inspector-surface-diff")
                                .xsmall()
                                .label(t.inspector_surface_diff)
                                .on_click(move |_, window, cx| {
                                    on_surface_diff(DiffTabSurface::DiffView, window, cx);
                                });
                            if props.diff_surface == DiffTabSurface::DiffView {
                                btn.secondary()
                            } else {
                                btn.ghost()
                            }
                        })
                        .child({
                            let btn = Button::new("inspector-surface-files")
                                .xsmall()
                                .label(t.inspector_surface_files)
                                .on_click(move |_, window, cx| {
                                    on_surface_files(DiffTabSurface::FilesBrowser, window, cx);
                                });
                            if props.diff_surface == DiffTabSurface::FilesBrowser {
                                btn.secondary()
                            } else {
                                btn.ghost()
                            }
                        })
                        .child({
                            let btn = Button::new("inspector-surface-preview")
                                .xsmall()
                                .label(t.inspector_surface_preview)
                                .on_click(move |_, window, cx| {
                                    on_surface_preview(DiffTabSurface::FilePreview, window, cx);
                                });
                            if props.diff_surface == DiffTabSurface::FilePreview {
                                btn.secondary()
                            } else {
                                btn.ghost()
                            }
                        })
                        .when(props.diff_surface == DiffTabSurface::DiffView, |bar| {
                            bar.child(
                                Button::new("inspector-diff-mode")
                                    .ghost()
                                    .xsmall()
                                    .label(mode_label)
                                    .on_click(move |_, window, cx| {
                                        on_toggle_mode(window, cx);
                                    }),
                            )
                        })
                        .child(
                            Button::new("inspector-diff-refresh")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::RefreshCw))
                                .on_click(move |_, window, cx| {
                                    if is_files_browser {
                                        on_refresh_files(window, cx);
                                    } else {
                                        on_refresh_diff(window, cx);
                                    }
                                }),
                        ),
                ),
        )
        .when(
            props.diff_surface == DiffTabSurface::DiffView && !props.diff_files.is_empty(),
            |this| {
                this.child(
                    // Compact changed-files selector strip
                    div()
                        .id("inspector-diff-file-list")
                        .max_h(px(164.))
                        .border_b_1()
                        .border_color(p.border)
                        .overflow_y_scrollbar()
                        .child(v_flex().p_1p5().gap_0p5().children(
                            props.diff_files.iter().enumerate().map(|(idx, file)| {
                                let selected = props.selected_diff_path == Some(file.path.as_str());
                                let (badge, badge_fg) = diff_status_badge(file.status, p);
                                let path_click = file.path.clone();
                                let on_select = Rc::clone(&handlers.on_select_diff_file);

                                h_flex()
                                    .id(("inspector-diff-file-row", idx))
                                    .cursor_pointer()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if selected {
                                        p.selected_bg
                                    } else {
                                        transparent_black()
                                    })
                                    .hover(|s| s.bg(p.card_hover_bg))
                                    .on_click(move |_, window, cx| {
                                        on_select(path_click.clone(), window, cx);
                                    })
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .flex_1()
                                            .child(
                                                div()
                                                    .w(px(14.))
                                                    .text_center()
                                                    .font_family(MONO_FONT_FAMILY)
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(badge_fg)
                                                    .child(badge),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(MONO_FONT_FAMILY)
                                                    .text_xs()
                                                    .text_color(if selected {
                                                        p.fg
                                                    } else {
                                                        p.fg_secondary
                                                    })
                                                    .child(file.path.clone()),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_xs()
                                            .child(
                                                div()
                                                    .text_color(p.diff_add_fg)
                                                    .child(format!("+{}", file.additions)),
                                            )
                                            .child(
                                                div()
                                                    .text_color(p.diff_del_fg)
                                                    .child(format!("-{}", file.deletions)),
                                            ),
                                    )
                            }),
                        )),
                )
            },
        )
        .child(
            div().flex_1().min_h_0().child(match props.diff_surface {
                DiffTabSurface::DiffView => {
                    if props.diff_files.is_empty() {
                        v_flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .p_6()
                            .gap_1p5()
                            .child(Icon::new(IconName::FileText).small().text_color(p.fg_muted))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.fg_secondary)
                                    .child(t.inspector_clean_tree),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.fg_muted)
                                    .child(t.inspector_clean_tree_desc),
                            )
                            .into_any_element()
                    } else {
                        Diff::new(props.diff_state)
                            .line_number(true)
                            .split_ratio(0.5)
                            .into_any_element()
                    }
                }
                DiffTabSurface::FilesBrowser => {
                    render_workspace_files_browser(props, p, handlers).into_any_element()
                }
                DiffTabSurface::FilePreview => render_file_preview(
                    props.file_preview,
                    props.preview_scroll_handle,
                    props.locale,
                    p,
                    &handlers.on_attach_preview_file,
                )
                .into_any_element(),
            }),
        )
}

fn render_workspace_files_browser(
    props: &InspectorProps<'_>,
    p: &CockpitPalette,
    handlers: &InspectorHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let matches = fuzzy_filter_workspace_files(props.workspace_files, props.file_search_query, 150);

    v_flex()
        .size_full()
        .child(
            div()
                .px_2p5()
                .py_2()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(Input::new(props.file_search_input).xsmall()),
        )
        .child(
            div()
                .id("inspector-ws-files-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(if matches.is_empty() {
                    v_flex()
                        .py_8()
                        .px_4()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.fg_muted)
                                .child(t.inspector_files_empty),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .p_1p5()
                        .gap_0p5()
                        .children(matches.into_iter().enumerate().map(|(idx, item)| {
                            let rel = item.rel_path.clone();
                            let on_open = Rc::clone(&handlers.on_open_workspace_file);
                            h_flex()
                                .id(("inspector-ws-file-row", idx))
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .items_center()
                                .gap_1p5()
                                .hover(|s| s.bg(p.card_hover_bg))
                                .on_click(move |_, window, cx| {
                                    on_open(rel.clone(), window, cx);
                                })
                                .child(
                                    Icon::new(IconName::FileText)
                                        .xsmall()
                                        .text_color(p.fg_muted),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_xs()
                                        .text_color(p.fg_secondary)
                                        .child(item.rel_path.clone()),
                                )
                        }))
                        .into_any_element()
                }),
        )
}

fn render_file_preview(
    preview: Option<&FilePreview>,
    scroll_handle: &ScrollHandle,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    on_attach_file: &UiArgCallback<PathBuf>,
) -> impl IntoElement {
    let t = strings(locale);
    let Some(preview) = preview else {
        return v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(p.fg_secondary)
                    .child(t.inspector_preview_empty),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.fg_muted)
                    .child(t.inspector_preview_empty_desc),
            )
            .into_any_element();
    };

    let target_line = preview.line;
    let path_label = preview.path.display().to_string();
    let attach_path = preview.path.clone();
    let on_attach = Rc::clone(on_attach_file);

    v_flex()
        .size_full()
        .bg(p.code_bg)
        .child(
            h_flex()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(p.border_subtle)
                .bg(p.inspector_bg)
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_xs()
                                .text_color(p.fg)
                                .truncate()
                                .child(path_label),
                        )
                        .when_some(preview.language.clone(), |bar, lang| {
                            bar.child(
                                div()
                                    .flex_shrink_0()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded_sm()
                                    .bg(p.selected_bg)
                                    .text_xs()
                                    .text_color(p.fg_muted)
                                    .child(lang),
                            )
                        })
                        .when_some(target_line, |bar, ln| {
                            bar.child(
                                div()
                                    .flex_shrink_0()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded_sm()
                                    .bg(p.accent_soft)
                                    .text_xs()
                                    .text_color(p.accent)
                                    .child(format_line_badge(ln, locale)),
                            )
                        }),
                )
                .child(
                    Button::new("inspector-preview-attach")
                        .secondary()
                        .xsmall()
                        .icon(Icon::new(IconName::Plus))
                        .label(t.inspector_preview_attach)
                        .on_click(move |_, window, cx| {
                            on_attach(attach_path.clone(), window, cx);
                        }),
                ),
        )
        .child(
            // Direct child line rows with horizontal + vertical scroll so long lines never clip
            div()
                .id("inspector-file-preview-scroll")
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .py_1p5()
                .font_family(MONO_FONT_FAMILY)
                .text_xs()
                .overflow_scroll()
                .track_scroll(scroll_handle)
                .children(preview.content.lines().enumerate().map(|(i, line_text)| {
                    let line_no = (i + 1) as u32;
                    let highlighted = target_line == Some(line_no);
                    h_flex()
                        .min_w_full()
                        .flex_shrink_0()
                        .px_2()
                        .py(px(1.))
                        .gap_2()
                        .bg(if highlighted {
                            p.accent_soft
                        } else {
                            transparent_black()
                        })
                        .child(
                            div()
                                .w(px(36.))
                                .text_right()
                                .flex_shrink_0()
                                .text_color(if highlighted { p.accent } else { p.fg_muted })
                                .child(line_no.to_string()),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_color(if highlighted { p.fg } else { p.fg_secondary })
                                .child(line_text.to_owned()),
                        )
                }))
                .when(preview.truncated, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .px_3()
                            .py_2()
                            .text_xs()
                            .text_color(p.fg_muted)
                            .child(t.inspector_preview_truncated),
                    )
                })
                .vertical_scrollbar(scroll_handle),
        )
        .into_any_element()
}

fn render_context_tree_tab(
    props: &InspectorProps<'_>,
    p: &CockpitPalette,
    handlers: &InspectorHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let Some(session) = props.active_session else {
        return v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                div()
                    .text_xs()
                    .text_color(p.fg_muted)
                    .child(t.inspector_context_empty),
            )
            .into_any_element();
    };

    let budget = session.summary.context_budget.clone().unwrap_or_default();
    let sid_compact = session.summary.id.clone();
    let sid_tree = session.summary.id.clone();
    let on_compact = Rc::clone(&handlers.on_compact_session);
    let on_refresh_tree = Rc::clone(&handlers.on_refresh_session_tree);

    div()
        .id("inspector-context-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .p_3()
                .gap_3()
                .child(render_context_budget_card(
                    &budget,
                    sid_compact,
                    props.active_capabilities.supports_compaction,
                    on_compact,
                    props.locale,
                    p,
                ))
                .child(render_session_tree_card(
                    &session.summary.id,
                    session.session_tree.as_ref(),
                    sid_tree,
                    props.active_capabilities,
                    on_refresh_tree,
                    &handlers.on_fork_session,
                    props.locale,
                    p,
                )),
        )
        .into_any_element()
}

fn render_context_budget_card(
    budget: &ContextBudget,
    session_id: SessionId,
    supports_compaction: bool,
    on_compact: UiArgCallback<SessionId>,
    locale: ResolvedLocale,
    p: &CockpitPalette,
) -> impl IntoElement {
    let t = strings(locale);
    let window = budget.effective_window_tokens();
    let total = budget.total_tokens();
    let remaining = budget.remaining_tokens();
    let usage_pct = (budget.usage_ratio() * 100.0).round() as u32;
    let cache_pct = (budget.cache_hit_ratio() * 100.0).round() as u32;

    let denom = window.max(total).max(1) as f32;
    let breakdown = budget.breakdown_tokens();
    let (sys_w, hist_w, tools_w, img_w) = if breakdown > 0 {
        (
            (budget.system_tokens as f32 / denom).clamp(0.0, 1.0),
            (budget.history_tokens as f32 / denom).clamp(0.0, 1.0),
            (budget.tool_output_tokens as f32 / denom).clamp(0.0, 1.0),
            (budget.image_tokens as f32 / denom).clamp(0.0, 1.0),
        )
    } else {
        (0.0, (total as f32 / denom).clamp(0.0, 1.0), 0.0, 0.0)
    };

    let sum_w = sys_w + hist_w + tools_w + img_w;
    let scale = if sum_w > 1.0 { 1.0 / sum_w } else { 1.0 };
    let sys_pct = sys_w * scale;
    let hist_pct = hist_w * scale;
    let tools_pct = tools_w * scale;
    let img_pct = img_w * scale;

    // Honest non-zero legend rows (never pad fake 0-token rows)
    let mut legend_rows: Vec<(&'static str, u64, Hsla)> = Vec::new();
    if budget.system_tokens > 0 {
        legend_rows.push((t.inspector_ctx_system, budget.system_tokens, p.ctx_system));
    }
    let hist_val = if breakdown > 0 {
        budget.history_tokens
    } else {
        total
    };
    if hist_val > 0 || breakdown == 0 {
        legend_rows.push((t.inspector_ctx_history, hist_val, p.ctx_history));
    }
    if budget.tool_output_tokens > 0 {
        legend_rows.push((
            t.inspector_ctx_tools,
            budget.tool_output_tokens,
            p.ctx_tools,
        ));
    }
    if budget.image_tokens > 0 {
        legend_rows.push((t.inspector_ctx_images, budget.image_tokens, p.ctx_images));
    }
    if window > 0 {
        legend_rows.push((t.inspector_ctx_remaining, remaining, p.ctx_track));
    }

    v_flex()
        .p_3()
        .gap_2p5()
        .rounded_lg()
        .bg(p.card_bg)
        .border_1()
        .border_color(p.border)
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    v_flex()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg)
                                .child(t.inspector_context_title),
                        )
                        .child(div().text_xs().text_color(p.fg_muted).child(if window > 0 {
                            format!(
                                "{} / {} ({usage_pct}%)",
                                format_tokens_compact(total),
                                format_tokens_compact(window)
                            )
                        } else {
                            format!(
                                "{} {}",
                                format_tokens_compact(total),
                                t.inspector_tokens_suffix
                            )
                        })),
                )
                .when(supports_compaction, |row| {
                    row.child(
                        Button::new("inspector-compact-context")
                            .secondary()
                            .xsmall()
                            .icon(Icon::new(IconName::MemoryStick))
                            .label(t.inspector_compact_btn)
                            .on_click(move |_, window, cx| {
                                on_compact(session_id.clone(), window, cx);
                            }),
                    )
                }),
        )
        .child(
            h_flex()
                .w_full()
                .h(px(10.))
                .rounded_full()
                .bg(p.ctx_track)
                .overflow_hidden()
                .when(sys_pct > 0.0, |bar| {
                    bar.child(div().h_full().w(relative(sys_pct)).bg(p.ctx_system))
                })
                .when(hist_pct > 0.0, |bar| {
                    bar.child(div().h_full().w(relative(hist_pct)).bg(p.ctx_history))
                })
                .when(tools_pct > 0.0, |bar| {
                    bar.child(div().h_full().w(relative(tools_pct)).bg(p.ctx_tools))
                })
                .when(img_pct > 0.0, |bar| {
                    bar.child(div().h_full().w(relative(img_pct)).bg(p.ctx_images))
                }),
        )
        .child(
            v_flex().gap_1().children(
                legend_rows
                    .into_iter()
                    .map(|(label, tokens, swatch)| budget_legend_row(label, tokens, swatch, p)),
            ),
        )
        .when(cache_pct > 0 || budget.cost_usd.is_some(), |card| {
            card.child(
                h_flex()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .justify_between()
                    .text_xs()
                    .when(cache_pct > 0, |row| {
                        row.child(
                            div()
                                .text_color(p.fg_secondary)
                                .child(format!("{}: {cache_pct}%", t.inspector_ctx_cache_hit)),
                        )
                    })
                    .when_some(budget.cost_usd, |row, cost| {
                        row.child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_color(p.fg_secondary)
                                .child(format!("${cost:.4}")),
                        )
                    }),
            )
        })
}

fn budget_legend_row(
    label: &str,
    tokens: u64,
    swatch: Hsla,
    p: &CockpitPalette,
) -> impl IntoElement {
    h_flex()
        .items_center()
        .justify_between()
        .text_xs()
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(div().size(px(8.)).rounded_sm().bg(swatch))
                .child(div().text_color(p.fg_secondary).child(label.to_owned())),
        )
        .child(
            div()
                .font_family(MONO_FONT_FAMILY)
                .text_color(p.fg)
                .child(format_tokens_compact(tokens)),
        )
}

fn flatten_tree_nodes<'a>(
    nodes: &'a [SessionTreeNode],
    depth: usize,
    out: &mut Vec<(usize, &'a SessionTreeNode)>,
) {
    for node in nodes {
        out.push((depth, node));
        flatten_tree_nodes(&node.children, depth + 1, out);
    }
}

fn session_tree_empty_hint(supports_tree: bool, t: &LocaleTable) -> &'static str {
    if supports_tree {
        t.inspector_tree_empty_supported
    } else {
        t.inspector_tree_empty_unsupported
    }
}

#[allow(clippy::too_many_arguments)]
fn render_session_tree_card(
    session_id: &SessionId,
    tree: Option<&SessionTree>,
    sid_refresh: SessionId,
    capabilities: HarnessCapabilities,
    on_refresh_tree: UiArgCallback<SessionId>,
    on_fork_session: &UiArg2Callback<SessionId, String>,
    locale: ResolvedLocale,
    p: &CockpitPalette,
) -> impl IntoElement {
    let t = strings(locale);
    let supports_tree = capabilities.supports_tree;
    let supports_fork = capabilities.supports_fork;
    let mut flat = Vec::new();
    if let Some(tree) = tree {
        flatten_tree_nodes(&tree.roots, 0, &mut flat);
    }

    v_flex()
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(p.card_bg)
        .border_1()
        .border_color(p.border)
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(t.inspector_tree_title),
                )
                .when(supports_tree, |row| {
                    row.child(
                        Button::new("inspector-tree-refresh")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::RefreshCw))
                            .label(t.inspector_tree_load)
                            .on_click(move |_, window, cx| {
                                on_refresh_tree(sid_refresh.clone(), window, cx);
                            }),
                    )
                }),
        )
        .child(if flat.is_empty() {
            div()
                .py_2()
                .text_xs()
                .text_color(p.fg_muted)
                .child(session_tree_empty_hint(supports_tree, t))
                .into_any_element()
        } else {
            v_flex()
                .gap_1()
                .children(flat.into_iter().enumerate().map(|(idx, (depth, node))| {
                    let indent = px((depth.min(6) * 14) as f32);
                    let sid = session_id.clone();
                    let entry_id = node.entry_id.clone();
                    let on_fork = Rc::clone(on_fork_session);

                    h_flex()
                        .id(("session-tree-node", idx))
                        .pl(indent)
                        .pr_1()
                        .py_1()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .rounded_sm()
                        .bg(if node.is_active_branch {
                            p.selected_bg
                        } else {
                            transparent_black()
                        })
                        .hover(|s| s.bg(p.card_hover_bg))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .flex_1()
                                .child(div().size(px(6.)).rounded_full().flex_shrink_0().bg(
                                    if node.is_leaf {
                                        p.accent
                                    } else if node.is_active_branch {
                                        p.success_fg
                                    } else {
                                        p.fg_muted
                                    },
                                ))
                                .child(
                                    div()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(p.code_bg)
                                        .text_xs()
                                        .text_color(p.fg_muted)
                                        .child(node.role.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(p.fg_secondary)
                                        .child(
                                            node.label
                                                .clone()
                                                .unwrap_or_else(|| node.preview.clone()),
                                        ),
                                ),
                        )
                        .when(supports_fork, |row| {
                            row.child(
                                Button::new(("tree-fork-btn", idx))
                                    .ghost()
                                    .xsmall()
                                    .label(t.conv_fork)
                                    .on_click(move |_, window, cx| {
                                        on_fork(sid.clone(), entry_id.clone(), window, cx);
                                    }),
                            )
                        })
                }))
                .into_any_element()
        })
}

fn approval_kind_label(kind: ApprovalKind, t: &LocaleTable) -> &'static str {
    match kind {
        ApprovalKind::ToolExecution => t.approval_kind_tool,
        ApprovalKind::FileWrite => t.approval_kind_file,
        ApprovalKind::ShellCommand => t.approval_kind_shell,
        ApprovalKind::ExtensionConfirm => t.approval_kind_confirm,
        ApprovalKind::ExtensionSelect => t.approval_kind_select,
        ApprovalKind::ExtensionInput => t.approval_kind_input,
    }
}

fn render_approvals_tab(
    props: &InspectorProps<'_>,
    p: &CockpitPalette,
    handlers: &InspectorHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let focus_handle = props.approvals_focus_handle.clone();
    v_flex()
        .id("inspector-approvals-root")
        .key_context("Approvals")
        .track_focus(&focus_handle)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus_handle, cx);
        })
        .size_full()
        .child(
            h_flex()
                .px_3()
                .py_1p5()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(format!(
                            "{} ({})",
                            t.approval_inbox_title,
                            props.pending_approvals.len()
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.fg_muted)
                        .child(t.approval_shortcuts_hint),
                ),
        )
        .child(
            div()
                .id("inspector-approvals-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .p_3()
                        .gap_2p5()
                        .child(if props.pending_approvals.is_empty() {
                            v_flex()
                                .py_8()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Icon::new(IconName::CircleCheck)
                                        .small()
                                        .text_color(p.success_fg),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.fg)
                                        .child(t.approval_all_caught_up),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.fg_muted)
                                        .child(t.approval_empty_desc),
                                )
                                .into_any_element()
                        } else {
                            v_flex()
                                .gap_2p5()
                                .children(props.pending_approvals.iter().enumerate().map(
                                    |(idx, item)| {
                                        render_approval_card(
                                            idx,
                                            item,
                                            props.approval_inputs.get(&item.request.id),
                                            props.locale,
                                            p,
                                            handlers,
                                        )
                                    },
                                ))
                                .into_any_element()
                        })
                        .when(!props.resolved_approvals.is_empty(), |col| {
                            col.child(
                                v_flex()
                                    .pt_2()
                                    .gap_1()
                                    .border_t_1()
                                    .border_color(p.border_subtle)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.fg_muted)
                                            .child(t.approval_recent_decisions),
                                    )
                                    .children(props.resolved_approvals.iter().rev().take(8).map(
                                        |rec| {
                                            let outcome_label = match &rec.outcome {
                                                ApprovalOutcome::ApproveOnce => {
                                                    t.approval_resolved_approved
                                                }
                                                ApprovalOutcome::ApproveSession => {
                                                    t.approval_resolved_approved_always
                                                }
                                                ApprovalOutcome::Deny { .. } => {
                                                    t.approval_resolved_denied
                                                }
                                                ApprovalOutcome::Select { value } => value.as_str(),
                                                ApprovalOutcome::Input { .. } => {
                                                    t.approval_resolved_replied
                                                }
                                                ApprovalOutcome::Cancel => {
                                                    t.approval_resolved_cancelled
                                                }
                                            };
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .text_xs()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .flex_1()
                                                        .text_color(p.fg_secondary)
                                                        .child(rec.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(p.fg_muted)
                                                        .child(outcome_label.to_owned()),
                                                )
                                        },
                                    )),
                            )
                        }),
                ),
        )
}

fn render_approval_card(
    idx: usize,
    item: &ApprovalInboxItem,
    reply_input: Option<&Entity<InputState>>,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    handlers: &InspectorHandlers,
) -> impl IntoElement {
    let t = strings(locale);
    let req = &item.request;
    let (h_bg, h_fg, h_border) = harness_badge_colors(&item.harness, p);
    let sid_focus = req.session_id.clone();
    let on_focus = Rc::clone(&handlers.on_focus_session);

    let sid_once = req.session_id.clone();
    let req_id_once = req.id.clone();
    let on_once = Rc::clone(&handlers.on_resolve_approval);

    let sid_always = req.session_id.clone();
    let req_id_always = req.id.clone();
    let on_always = Rc::clone(&handlers.on_resolve_approval);

    let sid_deny = req.session_id.clone();
    let req_id_deny = req.id.clone();
    let on_deny = Rc::clone(&handlers.on_resolve_approval);

    let sid_reply = req.session_id.clone();
    let req_id_reply = req.id.clone();
    let req_kind = req.kind;
    let on_reply = Rc::clone(&handlers.on_submit_approval_reply);

    let is_select = req.kind == ApprovalKind::ExtensionSelect;
    let is_input = req.kind == ApprovalKind::ExtensionInput;

    v_flex()
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(p.card_bg)
        .border_1()
        .border_color(p.approval_border)
        .child(
            // Session + kind + timeout header
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .id(("approval-jump-session", idx))
                        .cursor_pointer()
                        .items_center()
                        .gap_1p5()
                        .on_click(move |_, window, cx| {
                            on_focus(sid_focus.clone(), window, cx);
                        })
                        .child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(h_bg)
                                .border_1()
                                .border_color(h_border)
                                .text_xs()
                                .text_color(h_fg)
                                .child(harness_short_label(&item.harness)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg)
                                .truncate()
                                .max_w(px(150.))
                                .child(item.session_title.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.approval_fg)
                                .child(approval_kind_label(req.kind, t)),
                        )
                        .when_some(req.timeout_ms, |row, ms| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(p.fg_muted)
                                    .child(format!("{}s", ms / 1000)),
                            )
                        }),
                ),
        )
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(req.title.clone()),
                )
                .when(!req.description.is_empty(), |col| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(p.fg_secondary)
                            .child(req.description.clone()),
                    )
                })
                .when_some(req.command_or_path.clone(), |col, cmd| {
                    col.child(
                        div()
                            .px_2()
                            .py_1p5()
                            .rounded_md()
                            .bg(p.code_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .font_family(MONO_FONT_FAMILY)
                            .text_xs()
                            .text_color(p.fg)
                            .child(cmd),
                    )
                })
                .when_some(req.diff_preview.as_ref(), |col, diff| {
                    let preview_lines: Vec<(DiffLineKind, String)> = diff
                        .hunks
                        .iter()
                        .flat_map(|h| h.lines.iter())
                        .take(8)
                        .map(|l| (l.kind, l.content.clone()))
                        .collect();
                    col.child(
                        v_flex()
                            .rounded_md()
                            .bg(p.code_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .py_1()
                            .font_family(MONO_FONT_FAMILY)
                            .text_xs()
                            .children(preview_lines.into_iter().map(|(kind, content)| {
                                let (bg, fg, prefix) = match kind {
                                    DiffLineKind::Added => (p.diff_add_bg, p.diff_add_fg, "+"),
                                    DiffLineKind::Removed => (p.diff_del_bg, p.diff_del_fg, "-"),
                                    DiffLineKind::Context => {
                                        (transparent_black(), p.fg_secondary, " ")
                                    }
                                };
                                div()
                                    .px_2()
                                    .bg(bg)
                                    .text_color(fg)
                                    .truncate()
                                    .child(format!("{prefix} {content}"))
                            })),
                    )
                }),
        )
        .when(is_select && !req.options.is_empty(), |card| {
            card.child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .children(req.options.iter().enumerate().map(|(opt_idx, opt)| {
                        let sid = req.session_id.clone();
                        let rid = req.id.clone();
                        let val = opt.clone();
                        let resolve = Rc::clone(&handlers.on_resolve_approval);
                        Button::new(("approval-opt", idx * 100 + opt_idx))
                            .secondary()
                            .xsmall()
                            .label(opt.clone())
                            .on_click(move |_, window, cx| {
                                resolve(
                                    sid.clone(),
                                    ApprovalDecision {
                                        request_id: rid.clone(),
                                        outcome: ApprovalOutcome::Select { value: val.clone() },
                                    },
                                    window,
                                    cx,
                                );
                            })
                    })),
            )
        })
        .when_some(reply_input.filter(|_| !is_select), |card, input_ent| {
            // Dedicated per-request input (supports multiple concurrent ExtensionInput cards + Enter submit)
            card.child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(input_ent).xsmall()),
                    )
                    .child(
                        Button::new(("approval-reply-send", idx))
                            .secondary()
                            .xsmall()
                            .label(if is_input {
                                t.approval_reply
                            } else {
                                t.approval_deny_with_note
                            })
                            .on_click(move |_, window, cx| {
                                on_reply(
                                    sid_reply.clone(),
                                    req_id_reply.clone(),
                                    req_kind,
                                    window,
                                    cx,
                                );
                            }),
                    ),
            )
        })
        .child(if is_select || is_input {
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new(("approval-cancel", idx))
                        .danger()
                        .xsmall()
                        .label(t.approval_cancel)
                        .on_click(move |_, window, cx| {
                            on_deny(
                                sid_deny.clone(),
                                ApprovalDecision {
                                    request_id: req_id_deny.clone(),
                                    outcome: ApprovalOutcome::Cancel,
                                },
                                window,
                                cx,
                            );
                        }),
                )
                .into_any_element()
        } else {
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new(("approval-approve-once", idx))
                        .primary()
                        .xsmall()
                        .icon(Icon::new(IconName::Check))
                        .label(t.approval_approve)
                        .on_click(move |_, window, cx| {
                            on_once(
                                sid_once.clone(),
                                ApprovalDecision {
                                    request_id: req_id_once.clone(),
                                    outcome: ApprovalOutcome::ApproveOnce,
                                },
                                window,
                                cx,
                            );
                        }),
                )
                .when(req.kind != ApprovalKind::ExtensionConfirm, |row| {
                    row.child(
                        Button::new(("approval-approve-always", idx))
                            .secondary()
                            .xsmall()
                            .label(t.approval_approve_always)
                            .on_click(move |_, window, cx| {
                                on_always(
                                    sid_always.clone(),
                                    ApprovalDecision {
                                        request_id: req_id_always.clone(),
                                        outcome: ApprovalOutcome::ApproveSession,
                                    },
                                    window,
                                    cx,
                                );
                            }),
                    )
                })
                .child(
                    Button::new(("approval-deny", idx))
                        .danger()
                        .xsmall()
                        .label(t.approval_deny)
                        .on_click(move |_, window, cx| {
                            on_deny(
                                sid_deny.clone(),
                                ApprovalDecision {
                                    request_id: req_id_deny.clone(),
                                    outcome: ApprovalOutcome::Deny { reason: None },
                                },
                                window,
                                cx,
                            );
                        }),
                )
                .into_any_element()
        })
}

#[cfg(test)]
mod tests {
    use super::{session_tree_empty_hint, synthesize_unified_patch};
    use crate::i18n::{EN_US, ZH_CN};
    use amazme_core::diff_texts;

    #[test]
    fn synthesize_unified_patch_parses_into_gpui_diff_files() {
        let core_diff = diff_texts(
            "crates/amazme-ui/src/lib.rs",
            "pub mod theme;\n",
            "pub mod theme;\npub mod cockpit;\n",
        );
        let patch = synthesize_unified_patch(&[core_diff]);
        let parsed = gpui_kit::component::diff::DiffFile::parse(&patch)
            .expect("synthesized patch should parse in gpui-component DiffFile");
        assert_eq!(parsed.len(), 1);
    }

    #[test]
    fn session_tree_empty_hint_reflects_harness_capability_in_both_locales() {
        assert!(session_tree_empty_hint(true, &EN_US).contains("Load Tree"));
        assert!(session_tree_empty_hint(false, &EN_US).contains("not supported"));
        assert!(session_tree_empty_hint(true, &ZH_CN).contains("加载分支"));
        assert!(session_tree_empty_hint(false, &ZH_CN).contains("不支持"));
    }
}
