//! Collapsible 4-in-1 right Inspector panel:
//! 1. Diff & Files (`Diff` | `Files` | `Preview` with searchable workspace file browser & Attach to Chat)
//! 2. Context & Tree (honest non-zero context metrics + capability-gated Compact/Tree/Fork)
//! 3. Approvals (Global cross-session Approval Inbox with per-request inputs & diff preview)
//! 4. Terminal (Auto-resizing, Chinese IME-ready embedded PTY via `TerminalPaneView`)

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use amazme_core::{
    ApprovalDecision, ApprovalInboxItem, ApprovalKind, ApprovalOutcome, ContextBudget,
    DiffFile as CoreDiffFile, DiffFileStatus, DiffLineKind, HarnessCapabilities, ResolvedApproval,
    ResolvedLocale, SessionId, SessionState, SessionTree, SessionTreeNode, WorkspaceFileItem,
};
use gpui_kit::base::Disableable as _;
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    diff::{Diff, DiffMode, DiffState},
    h_flex,
    input::{Input, InputState},
    scroll::ScrollableElement as _,
    text::TextView,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{
    FilePreview, InspectorTab, UiArg2Callback, UiArg3Callback, UiArgCallback, UiCallback,
};
use crate::composer::format_tokens_compact;
use crate::file_tree::{FileTreeRow, build_file_tree_rows, is_markdown_path, split_file_display};
use crate::i18n::{LocaleTable, format_line_badge, strings};
use crate::terminal::TerminalPaneView;
use crate::theme::{
    CockpitPalette, FONT_SIZE_BODY, FONT_SIZE_CODE, FONT_SIZE_META, FONT_SIZE_UI, MONO_FONT_FAMILY,
    harness_badge_colors, harness_short_label,
};

/// Display surface inside Inspector Tab 1 (`Diff` | `Files` | `Preview`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffTabSurface {
    #[default]
    DiffView,
    FilesBrowser,
    FilePreview,
}

/// Alert severity derived from context window usage ratio (unified with Composer thresholds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAlertLevel {
    Normal,
    Warning,
    Critical,
}

/// Classify context budget usage ratio using the exact thresholds shared with the Composer (`0.65` / `0.85`).
pub fn context_alert_level(usage_ratio: f32) -> ContextAlertLevel {
    if usage_ratio >= 0.85 {
        ContextAlertLevel::Critical
    } else if usage_ratio >= 0.65 {
        ContextAlertLevel::Warning
    } else {
        ContextAlertLevel::Normal
    }
}

/// Bilingual inline copy helper local to the Inspector module.
fn loc(locale: ResolvedLocale, zh: &'static str, en: &'static str) -> &'static str {
    match locale {
        ResolvedLocale::ZhCn => zh,
        ResolvedLocale::EnUs => en,
    }
}

/// Format the Tier-2 sub-surface count/scope label so Diff, Files, and Preview never conflate semantics.
pub fn format_diff_surface_counter(
    surface: DiffTabSurface,
    diff_count: usize,
    workspace_file_count: usize,
    locale: ResolvedLocale,
) -> String {
    match surface {
        DiffTabSurface::DiffView => match locale {
            ResolvedLocale::ZhCn => format!("{diff_count} 个变更文件"),
            ResolvedLocale::EnUs => format!("{diff_count} changed"),
        },
        DiffTabSurface::FilesBrowser => match locale {
            ResolvedLocale::ZhCn => format!("{workspace_file_count} 个工作区文件"),
            ResolvedLocale::EnUs => {
                if workspace_file_count == 1 {
                    "1 workspace file".to_owned()
                } else {
                    format!("{workspace_file_count} workspace files")
                }
            }
        },
        DiffTabSurface::FilePreview => loc(locale, "工作区预览", "Workspace preview").to_owned(),
    }
}

/// Props rendered by [`render_inspector`].
pub struct InspectorProps<'a> {
    pub locale: ResolvedLocale,
    pub active_tab: InspectorTab,
    pub inspector_expanded: bool,
    pub diff_surface: DiffTabSurface,
    pub diff_mode: DiffMode,
    pub diff_files: &'a [CoreDiffFile],
    pub selected_diff_path: Option<&'a str>,
    pub diff_state: &'a Entity<DiffState>,
    pub active_workspace_root: Option<&'a Path>,
    pub workspace_files: &'a [WorkspaceFileItem],
    pub expanded_file_dirs: &'a HashSet<String>,
    pub file_search_input: &'a Entity<InputState>,
    pub file_search_query: &'a str,
    pub file_preview: Option<&'a FilePreview>,
    pub loading_file_path: Option<&'a Path>,
    pub file_preview_error: Option<&'a (PathBuf, String)>,
    pub file_preview_wrap: bool,
    pub file_preview_render_markdown: bool,
    pub preview_scroll_handle: &'a ScrollHandle,
    pub active_session: Option<&'a SessionState>,
    pub active_capabilities: HarnessCapabilities,
    pub session_tree_loading: bool,
    pub session_tree_error: Option<&'a str>,
    pub session_tree_error_expanded: bool,
    pub pending_approvals: &'a [ApprovalInboxItem],
    pub resolved_approvals: &'a [ResolvedApproval],
    pub approval_inputs: &'a HashMap<String, Entity<InputState>>,
    pub approvals_focus_handle: &'a FocusHandle,
    pub terminal_view: &'a Entity<TerminalPaneView>,
}

/// Callbacks wired from `CockpitView` into [`render_inspector`].
pub struct InspectorHandlers {
    pub on_select_tab: UiArgCallback<InspectorTab>,
    pub on_toggle_expand: UiCallback,
    pub on_collapse_inspector: UiCallback,
    pub on_set_diff_surface: UiArgCallback<DiffTabSurface>,
    pub on_toggle_diff_mode: UiCallback,
    pub on_refresh_git_diff: UiCallback,
    pub on_refresh_workspace_files: UiCallback,
    pub on_select_diff_file: UiArgCallback<String>,
    pub on_toggle_file_dir: UiArgCallback<String>,
    pub on_open_workspace_file: UiArgCallback<String>,
    pub on_attach_preview_file: UiArgCallback<PathBuf>,
    pub on_toggle_preview_wrap: UiCallback,
    pub on_toggle_preview_markdown: UiCallback,
    pub on_close_file_preview: UiCallback,
    pub on_retry_file_preview: UiArgCallback<PathBuf>,
    pub on_compact_session: UiArgCallback<SessionId>,
    pub on_refresh_session_tree: UiArgCallback<SessionId>,
    pub on_toggle_tree_error_details: UiCallback,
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
    let on_toggle_expand = Rc::clone(&handlers.on_toggle_expand);
    let on_collapse = Rc::clone(&handlers.on_collapse_inspector);
    let expand_tip = if props.inspector_expanded {
        loc(props.locale, "还原右栏宽度", "Restore inspector width")
    } else {
        loc(props.locale, "放大右栏视野", "Expand inspector pane")
    };
    let collapse_tip = loc(props.locale, "收起右栏", "Hide inspector");

    v_flex()
        .size_full()
        .bg(p.inspector_bg)
        .border_l_1()
        .border_color(p.border)
        .child(
            // Tier-1 segmented 4-tab bar + right-side expand/collapse controls
            h_flex()
                .px_2()
                .py_1p5()
                .gap_1p5()
                .items_center()
                .border_b_1()
                .border_color(p.border)
                .bg(p.sidebar_bg)
                .child(
                    h_flex().flex_1().min_w_0().items_center().gap_1().children(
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
                                    .relative()
                                    .cursor_pointer()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h(px(30.))
                                    .items_center()
                                    .justify_center()
                                    .gap_1()
                                    .px_2()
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
                                    .text_size(px(FONT_SIZE_UI))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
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
                                    .when(active, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .left_2()
                                                .right_2()
                                                .bottom_0()
                                                .h(px(2.))
                                                .rounded_full()
                                                .bg(p.accent),
                                        )
                                    })
                            }),
                    ),
                )
                .child(div().w(px(1.)).h(px(18.)).flex_shrink_0().bg(p.border))
                .child(
                    h_flex()
                        .items_center()
                        .gap_0p5()
                        .flex_shrink_0()
                        .child(
                            Button::new("inspector-toggle-expand")
                                .ghost()
                                .small()
                                .compact()
                                .icon(Icon::new(if props.inspector_expanded {
                                    IconName::Minimize
                                } else {
                                    IconName::Maximize
                                }))
                                .tooltip(expand_tip)
                                .on_click(move |_, window, cx| {
                                    on_toggle_expand(window, cx);
                                }),
                        )
                        .child(
                            Button::new("inspector-collapse-pane")
                                .ghost()
                                .small()
                                .compact()
                                .icon(Icon::new(IconName::PanelRightClose))
                                .tooltip(collapse_tip)
                                .on_click(move |_, window, cx| {
                                    on_collapse(window, cx);
                                }),
                        ),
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
    let workspace_file_count = props.workspace_files.iter().filter(|f| !f.is_dir).count();
    let surface_counter = format_diff_surface_counter(
        props.diff_surface,
        props.diff_files.len(),
        workspace_file_count,
        props.locale,
    );

    let on_toggle_mode = Rc::clone(&handlers.on_toggle_diff_mode);
    let on_refresh_diff = Rc::clone(&handlers.on_refresh_git_diff);
    let on_refresh_files = Rc::clone(&handlers.on_refresh_workspace_files);
    let on_retry_preview = Rc::clone(&handlers.on_retry_file_preview);
    let preview_reload_path = props
        .file_preview
        .map(|fp| fp.path.clone())
        .or_else(|| props.file_preview_error.map(|(path, _)| path.clone()));

    let active_surface = props.diff_surface;
    let mode_label = match props.diff_mode {
        DiffMode::Split => t.inspector_diff_split,
        DiffMode::Unified => t.inspector_diff_unified,
        _ => t.inspector_diff_unified,
    };

    let surface_items = [
        (DiffTabSurface::DiffView, t.inspector_surface_diff),
        (DiffTabSurface::FilesBrowser, t.inspector_surface_files),
        (DiffTabSurface::FilePreview, t.inspector_surface_preview),
    ];

    v_flex()
        .size_full()
        .child(
            // Tier-2 Diff / Files / Preview toolbar with distinct semantics and larger click targets
            h_flex()
                .px_3()
                .py_2()
                .items_center()
                .justify_between()
                .gap_2()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(FONT_SIZE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active_surface == DiffTabSurface::FilePreview {
                                    p.accent
                                } else {
                                    p.fg
                                })
                                .child(surface_counter),
                        )
                        .when(active_surface == DiffTabSurface::DiffView, |meta| {
                            meta.child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.diff_add_fg)
                                    .child(format!("+{total_add}")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.diff_del_fg)
                                    .child(format!("-{total_del}")),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .flex_shrink_0()
                        .children(surface_items.into_iter().enumerate().map(
                            |(idx, (surface, label))| {
                                let is_active = active_surface == surface;
                                let on_set = Rc::clone(&handlers.on_set_diff_surface);
                                h_flex()
                                    .id(("inspector-surface-pill", idx))
                                    .cursor_pointer()
                                    .items_center()
                                    .justify_center()
                                    .px_2p5()
                                    .py_1()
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
                                    .text_size(px(FONT_SIZE_UI))
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_active { p.fg } else { p.fg_secondary })
                                    .on_click(move |_, window, cx| {
                                        on_set(surface, window, cx);
                                    })
                                    .child(label)
                            },
                        ))
                        .when(active_surface == DiffTabSurface::DiffView, |bar| {
                            bar.child(
                                Button::new("inspector-diff-mode")
                                    .ghost()
                                    .small()
                                    .compact()
                                    .label(mode_label)
                                    .on_click(move |_, window, cx| {
                                        on_toggle_mode(window, cx);
                                    }),
                            )
                        })
                        .child(
                            Button::new("inspector-diff-refresh")
                                .ghost()
                                .small()
                                .compact()
                                .icon(Icon::new(IconName::RefreshCw))
                                .tooltip(t.common_refresh)
                                .on_click(move |_, window, cx| match active_surface {
                                    DiffTabSurface::FilesBrowser => {
                                        on_refresh_files(window, cx);
                                    }
                                    DiffTabSurface::FilePreview => {
                                        if let Some(ref path) = preview_reload_path {
                                            on_retry_preview(path.clone(), window, cx);
                                        }
                                    }
                                    DiffTabSurface::DiffView => {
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
                                let path_tip = file.path.clone();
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
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(path_tip.clone()).build(window, cx)
                                    })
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
                                                    .text_size(px(FONT_SIZE_META))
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
                                                    .text_size(px(FONT_SIZE_UI))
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
                                            .text_size(px(FONT_SIZE_META))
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
        .child(div().flex_1().min_h_0().child(match props.diff_surface {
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
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg_secondary)
                                .child(t.inspector_clean_tree),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_META))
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
            DiffTabSurface::FilePreview => {
                render_file_preview(props, p, handlers).into_any_element()
            }
        }))
}

fn render_workspace_files_browser(
    props: &InspectorProps<'_>,
    p: &CockpitPalette,
    handlers: &InspectorHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let is_searching = !props.file_search_query.trim().is_empty();
    let rows = build_file_tree_rows(
        props.workspace_files,
        props.file_search_query,
        props.expanded_file_dirs,
    );
    let total_rows = rows.len();
    let capped_rows: Vec<FileTreeRow> = if is_searching {
        rows.into_iter().take(200).collect()
    } else {
        rows
    };

    let active_preview_rel = props
        .loading_file_path
        .or_else(|| props.file_preview.map(|fp| fp.path.as_path()));

    v_flex()
        .size_full()
        .child(
            v_flex()
                .px_2p5()
                .py_2()
                .gap_1()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(Input::new(props.file_search_input).small())
                .when(is_searching, |col| {
                    let count_text = match props.locale {
                        ResolvedLocale::ZhCn => format!("匹配到 {total_rows} 个文件"),
                        ResolvedLocale::EnUs => {
                            if total_rows == 1 {
                                "1 matching file".to_owned()
                            } else {
                                format!("{total_rows} matching files")
                            }
                        }
                    };
                    col.child(
                        div()
                            .px_0p5()
                            .text_size(px(FONT_SIZE_META))
                            .text_color(p.fg_muted)
                            .child(count_text),
                    )
                }),
        )
        .child(
            div()
                .id("inspector-ws-files-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(if capped_rows.is_empty() {
                    v_flex()
                        .py_8()
                        .px_4()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_UI))
                                .text_color(p.fg_muted)
                                .child(t.inspector_files_empty),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .p_1p5()
                        .gap_0p5()
                        .children(capped_rows.into_iter().enumerate().map(|(idx, row)| {
                            match row {
                                FileTreeRow::Directory {
                                    rel_path,
                                    name,
                                    depth,
                                    expanded,
                                    file_count,
                                } => {
                                    let on_toggle_dir = Rc::clone(&handlers.on_toggle_file_dir);
                                    let indent = px((depth.min(8) * 14) as f32 + 6.0);
                                    h_flex()
                                        .id(("inspector-ws-dir-row", idx))
                                        .cursor_pointer()
                                        .pl(indent)
                                        .pr_2()
                                        .py_1()
                                        .rounded_sm()
                                        .items_center()
                                        .justify_between()
                                        .gap_1p5()
                                        .hover(|s| s.bg(p.card_hover_bg))
                                        .on_click(move |_, window, cx| {
                                            on_toggle_dir(rel_path.clone(), window, cx);
                                        })
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    Icon::new(if expanded {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    })
                                                    .xsmall()
                                                    .text_color(p.fg_muted),
                                                )
                                                .child(
                                                    Icon::new(if expanded {
                                                        IconName::FolderOpen
                                                    } else {
                                                        IconName::Folder
                                                    })
                                                    .xsmall()
                                                    .text_color(p.accent),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(FONT_SIZE_UI))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.fg)
                                                        .child(name),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(p.code_bg)
                                                .font_family(MONO_FONT_FAMILY)
                                                .text_size(px(FONT_SIZE_META))
                                                .text_color(p.fg_muted)
                                                .child(file_count.to_string()),
                                        )
                                        .into_any_element()
                                }
                                FileTreeRow::File {
                                    rel_path,
                                    name,
                                    parent_dir,
                                    depth,
                                } => {
                                    let on_open = Rc::clone(&handlers.on_open_workspace_file);
                                    let is_md = is_markdown_path(Path::new(&name));
                                    let is_selected = is_preview_path_selected(
                                        props.active_workspace_root,
                                        active_preview_rel,
                                        &rel_path,
                                    );
                                    let path_tip = rel_path.clone();
                                    let rel_click = rel_path;

                                    if is_searching {
                                        // Search mode: two-tier readable row with prominent filename + full parent directory
                                        h_flex()
                                            .id(("inspector-ws-search-row", idx))
                                            .cursor_pointer()
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_sm()
                                            .items_start()
                                            .gap_2()
                                            .bg(if is_selected {
                                                p.selected_bg
                                            } else {
                                                transparent_black()
                                            })
                                            .hover(|s| s.bg(p.card_hover_bg))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(path_tip.clone()).build(window, cx)
                                            })
                                            .on_click(move |_, window, cx| {
                                                on_open(rel_click.clone(), window, cx);
                                            })
                                            .child(
                                                div().pt(px(2.)).child(
                                                    Icon::new(if is_md {
                                                        IconName::BookOpen
                                                    } else {
                                                        IconName::FileText
                                                    })
                                                    .xsmall()
                                                    .text_color(if is_selected {
                                                        p.accent
                                                    } else {
                                                        p.fg_muted
                                                    }),
                                                ),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(FONT_SIZE_UI))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if is_selected {
                                                                p.accent
                                                            } else {
                                                                p.fg
                                                            })
                                                            .child(name),
                                                    )
                                                    .when(!parent_dir.is_empty(), |col| {
                                                        col.child(
                                                            div()
                                                                .truncate()
                                                                .font_family(MONO_FONT_FAMILY)
                                                                .text_size(px(FONT_SIZE_META))
                                                                .text_color(p.fg_muted)
                                                                .child(parent_dir),
                                                        )
                                                    }),
                                            )
                                            .into_any_element()
                                    } else {
                                        // Tree mode: indented file leaf aligned cleanly under parent folder
                                        let indent = px((depth.min(8) * 14) as f32 + 22.0);
                                        h_flex()
                                            .id(("inspector-ws-file-row", idx))
                                            .cursor_pointer()
                                            .pl(indent)
                                            .pr_2()
                                            .py_1()
                                            .rounded_sm()
                                            .items_center()
                                            .gap_1p5()
                                            .bg(if is_selected {
                                                p.selected_bg
                                            } else {
                                                transparent_black()
                                            })
                                            .hover(|s| s.bg(p.card_hover_bg))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(path_tip.clone()).build(window, cx)
                                            })
                                            .on_click(move |_, window, cx| {
                                                on_open(rel_click.clone(), window, cx);
                                            })
                                            .child(
                                                Icon::new(if is_md {
                                                    IconName::BookOpen
                                                } else {
                                                    IconName::FileText
                                                })
                                                .xsmall()
                                                .text_color(if is_selected {
                                                    p.accent
                                                } else {
                                                    p.fg_muted
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .font_weight(if is_selected {
                                                        FontWeight::MEDIUM
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(if is_selected {
                                                        p.fg
                                                    } else {
                                                        p.fg_secondary
                                                    })
                                                    .child(name),
                                            )
                                            .into_any_element()
                                    }
                                }
                            }
                        }))
                        .into_any_element()
                }),
        )
}

fn display_path_parts(path: &Path) -> (String, String) {
    let raw = path.display().to_string();
    let (name, parent) = split_file_display(&raw);
    if name.is_empty() {
        (raw, String::new())
    } else {
        (name.to_owned(), parent.to_owned())
    }
}

fn render_file_preview(
    props: &InspectorProps<'_>,
    p: &CockpitPalette,
    handlers: &InspectorHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);

    // 1. Loading state (never flash "no file open" while an async workspace read is in flight)
    if let Some(loading_path) = props.loading_file_path {
        let (file_name, parent_dir) = display_path_parts(loading_path);
        return v_flex()
            .size_full()
            .bg(p.code_bg)
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(360.))
                    .p_4()
                    .gap_2()
                    .rounded_lg()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.accent_border)
                    .items_center()
                    .child(
                        Icon::new(IconName::LoaderCircle)
                            .small()
                            .text_color(p.accent),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .child(format!(
                                "{} {file_name}",
                                loc(props.locale, "正在加载", "Loading")
                            )),
                    )
                    .when(!parent_dir.is_empty(), |col| {
                        col.child(
                            div()
                                .max_w_full()
                                .truncate()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(FONT_SIZE_META))
                                .text_color(p.fg_muted)
                                .child(parent_dir),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_META))
                            .text_color(p.fg_secondary)
                            .child(loc(
                                props.locale,
                                "正在读取工作区文件内容，请稍候…",
                                "Reading workspace file contents…",
                            )),
                    ),
            )
            .into_any_element();
    }

    // 2. Inline error state with one-click retry
    if let Some((err_path, err_msg)) = props.file_preview_error {
        let (file_name, parent_dir) = display_path_parts(err_path);
        let retry_path = err_path.clone();
        let on_retry = Rc::clone(&handlers.on_retry_file_preview);
        let on_close = Rc::clone(&handlers.on_close_file_preview);

        return v_flex()
            .size_full()
            .bg(p.code_bg)
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(400.))
                    .p_4()
                    .gap_2p5()
                    .rounded_lg()
                    .bg(p.danger_bg)
                    .border_1()
                    .border_color(p.danger_border)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Icon::new(IconName::CircleAlert)
                                    .small()
                                    .text_color(p.danger_fg),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FONT_SIZE_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.danger_fg)
                                    .child(format!(
                                        "{}: {file_name}",
                                        loc(props.locale, "无法预览文件", "Unable to preview file")
                                    )),
                            ),
                    )
                    .when(!parent_dir.is_empty(), |col| {
                        col.child(
                            div()
                                .truncate()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(FONT_SIZE_META))
                                .text_color(p.fg_muted)
                                .child(parent_dir),
                        )
                    })
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(FONT_SIZE_META))
                            .text_color(p.fg_secondary)
                            .child(err_msg.clone()),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_end()
                            .gap_1p5()
                            .child(
                                Button::new("inspector-preview-error-close")
                                    .ghost()
                                    .small()
                                    .label(t.common_close)
                                    .on_click(move |_, window, cx| {
                                        on_close(window, cx);
                                    }),
                            )
                            .child(
                                Button::new("inspector-preview-error-retry")
                                    .secondary()
                                    .small()
                                    .icon(Icon::new(IconName::RotateCw))
                                    .label(t.common_retry)
                                    .on_click(move |_, window, cx| {
                                        on_retry(retry_path.clone(), window, cx);
                                    }),
                            ),
                    ),
            )
            .into_any_element();
    }

    // 3. Empty state
    let Some(preview) = props.file_preview else {
        return v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .gap_1p5()
            .child(Icon::new(IconName::FileText).small().text_color(p.fg_muted))
            .child(
                div()
                    .text_size(px(FONT_SIZE_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.fg_secondary)
                    .child(t.inspector_preview_empty),
            )
            .child(
                div()
                    .text_size(px(FONT_SIZE_META))
                    .text_color(p.fg_muted)
                    .child(t.inspector_preview_empty_desc),
            )
            .into_any_element();
    };

    // 4. Active file preview (Markdown rendered / Source with line numbers + Wrap / H-Scroll)
    let target_line = preview.line;
    let (file_name, parent_dir) = display_path_parts(&preview.path);
    let attach_path = preview.path.clone();
    let is_markdown = is_markdown_path(&preview.path);
    let show_rendered_markdown = is_markdown && props.file_preview_render_markdown;
    let wrap_lines = props.file_preview_wrap;
    let total_lines = preview.content.lines().count().max(1);

    let on_attach = Rc::clone(&handlers.on_attach_preview_file);
    let on_toggle_wrap = Rc::clone(&handlers.on_toggle_preview_wrap);
    let on_toggle_md = Rc::clone(&handlers.on_toggle_preview_markdown);
    let on_close = Rc::clone(&handlers.on_close_file_preview);
    let scroll_handle = props.preview_scroll_handle;

    let scope_hint = loc(
        props.locale,
        "工作区预览（切换会话保持打开）",
        "Workspace preview (persists across sessions)",
    );
    let wrap_label = loc(props.locale, "自动换行", "Wrap");
    let md_toggle_label = if show_rendered_markdown {
        loc(props.locale, "查看源码", "Source")
    } else {
        loc(props.locale, "Markdown 渲染", "Render MD")
    };
    let close_tip = loc(props.locale, "关闭预览", "Close preview");

    let footer_hint = if show_rendered_markdown {
        match props.locale {
            ResolvedLocale::ZhCn => {
                format!("Markdown 渲染视图 · 共 {total_lines} 行源码")
            }
            ResolvedLocale::EnUs => {
                format!("Rendered Markdown · {total_lines} source lines")
            }
        }
    } else if wrap_lines {
        match props.locale {
            ResolvedLocale::ZhCn => format!("共 {total_lines} 行 · 已开启自动换行"),
            ResolvedLocale::EnUs => format!("{total_lines} lines · Soft wrap enabled"),
        }
    } else {
        match props.locale {
            ResolvedLocale::ZhCn => {
                format!("共 {total_lines} 行 · 支持横向滚动（可切换自动换行）")
            }
            ResolvedLocale::EnUs => {
                format!("{total_lines} lines · Horizontal scroll enabled (toggle Wrap)")
            }
        }
    };

    v_flex()
        .size_full()
        .bg(p.code_bg)
        .child(
            // Structured 2-row preview header: clear ownership + filename + actions
            v_flex()
                .px_3()
                .py_2()
                .gap_1p5()
                .border_b_1()
                .border_color(p.border_subtle)
                .bg(p.inspector_bg)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    Icon::new(if is_markdown {
                                        IconName::BookOpen
                                    } else {
                                        IconName::FileText
                                    })
                                    .xsmall()
                                    .text_color(p.accent),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(FONT_SIZE_UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.fg)
                                        .child(file_name),
                                )
                                .when_some(preview.language.clone(), |bar, lang| {
                                    bar.child(
                                        div()
                                            .flex_shrink_0()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded_sm()
                                            .bg(p.selected_bg)
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.fg_secondary)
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
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.accent)
                                            .child(format_line_badge(ln, props.locale)),
                                    )
                                }),
                        )
                        .child(
                            Button::new("inspector-preview-close")
                                .ghost()
                                .xsmall()
                                .compact()
                                .icon(Icon::new(IconName::Close))
                                .tooltip(close_tip)
                                .on_click(move |_, window, cx| {
                                    on_close(window, cx);
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded_sm()
                                        .bg(p.accent_soft)
                                        .text_size(px(FONT_SIZE_META))
                                        .text_color(p.accent)
                                        .child(scope_hint),
                                )
                                .when(!parent_dir.is_empty(), |bar| {
                                    bar.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.fg_muted)
                                            .child(parent_dir),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .when(is_markdown, |bar| {
                                    let btn = Button::new("inspector-preview-md-toggle")
                                        .xsmall()
                                        .compact()
                                        .icon(Icon::new(if show_rendered_markdown {
                                            IconName::FileText
                                        } else {
                                            IconName::Eye
                                        }))
                                        .label(md_toggle_label)
                                        .on_click(move |_, window, cx| {
                                            on_toggle_md(window, cx);
                                        });
                                    bar.child(if show_rendered_markdown {
                                        btn.secondary()
                                    } else {
                                        btn.ghost()
                                    })
                                })
                                .when(!show_rendered_markdown, |bar| {
                                    let btn = Button::new("inspector-preview-wrap-toggle")
                                        .xsmall()
                                        .compact()
                                        .label(wrap_label)
                                        .on_click(move |_, window, cx| {
                                            on_toggle_wrap(window, cx);
                                        });
                                    bar.child(if wrap_lines {
                                        btn.secondary()
                                    } else {
                                        btn.ghost()
                                    })
                                })
                                .child(
                                    Button::new("inspector-preview-attach")
                                        .secondary()
                                        .xsmall()
                                        .compact()
                                        .icon(Icon::new(IconName::Plus))
                                        .label(t.inspector_preview_attach)
                                        .on_click(move |_, window, cx| {
                                            on_attach(attach_path.clone(), window, cx);
                                        }),
                                ),
                        ),
                ),
        )
        .child(if show_rendered_markdown {
            let md_id = ElementId::Name(
                format!(
                    "inspector-preview-md-{}-{}",
                    preview.path.display(),
                    preview.content.len()
                )
                .into(),
            );
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .bg(p.canvas_bg)
                .child(
                    div()
                        .id("inspector-file-preview-md-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(scroll_handle)
                        .px_4()
                        .py_3()
                        .text_size(px(FONT_SIZE_BODY))
                        .line_height(px(22.))
                        .text_color(p.fg)
                        .child(TextView::markdown(md_id, preview.content.clone()).selectable(true))
                        .when(preview.truncated, |el| {
                            el.child(
                                div()
                                    .pt_3()
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.fg_muted)
                                    .child(t.inspector_preview_truncated),
                            )
                        }),
                )
                .vertical_scrollbar(scroll_handle)
                .into_any_element()
        } else {
            // Source view: direct child line rows at FONT_SIZE_CODE (13px) so `scroll_to_top_of_item` aligns 1:1
            let line_rows = preview.content.lines().enumerate().map(|(i, line_text)| {
                let line_no = (i + 1) as u32;
                let highlighted = target_line == Some(line_no);
                h_flex()
                    .when(wrap_lines, |r| r.w_full().items_start())
                    .when(!wrap_lines, |r| r.min_w_full().items_center())
                    .flex_shrink_0()
                    .px_2p5()
                    .py(px(1.))
                    .gap_2p5()
                    .bg(if highlighted {
                        p.accent_soft
                    } else {
                        transparent_black()
                    })
                    .child(
                        div()
                            .w(px(38.))
                            .text_right()
                            .flex_shrink_0()
                            .text_color(if highlighted { p.accent } else { p.fg_muted })
                            .child(line_no.to_string()),
                    )
                    .child(
                        div()
                            .when(wrap_lines, |c| c.flex_1().min_w_0().whitespace_normal())
                            .when(!wrap_lines, |c| c.whitespace_nowrap())
                            .text_color(if highlighted { p.fg } else { p.fg_secondary })
                            .child(if line_text.is_empty() {
                                " ".to_owned()
                            } else {
                                line_text.to_owned()
                            }),
                    )
            });

            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .id(if wrap_lines {
                            "inspector-file-preview-scroll-wrap"
                        } else {
                            "inspector-file-preview-scroll-nowrap"
                        })
                        .size_full()
                        .flex()
                        .flex_col()
                        .when(!wrap_lines, |el| el.items_start())
                        .py_2()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(FONT_SIZE_CODE))
                        .line_height(px(20.))
                        .when(wrap_lines, |el| el.overflow_y_scroll())
                        .when(!wrap_lines, |el| el.overflow_scroll())
                        .track_scroll(scroll_handle)
                        .children(line_rows)
                        .when(preview.truncated, |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .px_3()
                                    .py_2()
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.fg_muted)
                                    .child(t.inspector_preview_truncated),
                            )
                        }),
                )
                .vertical_scrollbar(scroll_handle)
                .when(!wrap_lines, |el| el.horizontal_scrollbar(scroll_handle))
                .into_any_element()
        })
        .child(
            // Subtle bottom status bar indicating line count & scroll/wrap state
            h_flex()
                .px_3()
                .py_1()
                .items_center()
                .justify_between()
                .gap_2()
                .border_t_1()
                .border_color(p.border_subtle)
                .bg(p.inspector_bg)
                .text_size(px(FONT_SIZE_META))
                .text_color(p.fg_muted)
                .child(div().truncate().child(footer_hint))
                .when(preview.truncated, |bar| {
                    bar.child(div().flex_shrink_0().text_color(p.approval_fg).child(loc(
                        props.locale,
                        "已截断",
                        "Truncated",
                    )))
                }),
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
                    .text_size(px(FONT_SIZE_UI))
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
                    &session.summary.title,
                    session.session_tree.as_ref(),
                    props.session_tree_loading,
                    props.session_tree_error,
                    props.session_tree_error_expanded,
                    sid_tree,
                    props.active_capabilities,
                    on_refresh_tree,
                    &handlers.on_toggle_tree_error_details,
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
    let usage_ratio = budget.usage_ratio();
    let usage_pct = (usage_ratio * 100.0).round() as u32;
    let cache_pct = (budget.cache_hit_ratio() * 100.0).round() as u32;
    let alert_level = if window > 0 {
        context_alert_level(usage_ratio)
    } else {
        ContextAlertLevel::Normal
    };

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
    let total_bar_pct = (sum_w * scale).clamp(0.0, 1.0);

    let (card_border, pct_fg) = match alert_level {
        ContextAlertLevel::Critical => (p.danger_border, p.danger_fg),
        ContextAlertLevel::Warning => (p.approval_border, p.approval_fg),
        ContextAlertLevel::Normal => (p.border, p.fg_muted),
    };

    let remaining_notice = if window > 0 {
        let rem_str = format_tokens_compact(remaining);
        Some(match alert_level {
            ContextAlertLevel::Critical => match locale {
                ResolvedLocale::ZhCn => {
                    format!("已使用 {usage_pct}%，仅剩约 {rem_str} tokens，即将触发上下文上限")
                }
                ResolvedLocale::EnUs => {
                    format!(
                        "{usage_pct}% used, only ~{rem_str} tokens left — nearing context limit"
                    )
                }
            },
            ContextAlertLevel::Warning => match locale {
                ResolvedLocale::ZhCn => {
                    format!("已使用 {usage_pct}%，剩余约 {rem_str} tokens，建议适时压缩释放空间")
                }
                ResolvedLocale::EnUs => {
                    format!(
                        "{usage_pct}% used, ~{rem_str} tokens remaining — consider compacting soon"
                    )
                }
            },
            ContextAlertLevel::Normal => match locale {
                ResolvedLocale::ZhCn => {
                    format!("已使用 {usage_pct}%，剩余约 {rem_str} tokens 可用")
                }
                ResolvedLocale::EnUs => {
                    format!("{usage_pct}% used, ~{rem_str} tokens available")
                }
            },
        })
    } else {
        None
    };

    let compaction_note = loc(
        locale,
        "压缩会将早期对话归纳为摘要以释放窗口，近期消息保持原样；原始历史仍保留在本地会话文件中。",
        "Compacting summarizes earlier turns to free window space while keeping recent messages intact; full history stays in the local session file.",
    );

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
        .border_color(card_border)
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg)
                                .child(t.inspector_context_title),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(FONT_SIZE_META))
                                .font_weight(if alert_level == ContextAlertLevel::Normal {
                                    FontWeight::NORMAL
                                } else {
                                    FontWeight::SEMIBOLD
                                })
                                .text_color(pct_fg)
                                .child(if window > 0 {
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
                                }),
                        ),
                )
                .when(supports_compaction, |row| {
                    let btn = Button::new("inspector-compact-context")
                        .small()
                        .compact()
                        .icon(Icon::new(IconName::MemoryStick))
                        .label(t.inspector_compact_btn)
                        .on_click(move |_, window, cx| {
                            on_compact(session_id.clone(), window, cx);
                        });
                    row.child(if alert_level == ContextAlertLevel::Critical {
                        btn.danger()
                    } else if alert_level == ContextAlertLevel::Warning {
                        btn.warning()
                    } else {
                        btn.secondary()
                    })
                }),
        )
        .child(
            // Unified alert bar: full red at >= 85%, full amber at >= 65%, segmented breakdown below 65%
            h_flex()
                .w_full()
                .h(px(10.))
                .rounded_full()
                .bg(p.ctx_track)
                .overflow_hidden()
                .map(|bar| match alert_level {
                    ContextAlertLevel::Critical => bar.when(total_bar_pct > 0.0, |b| {
                        b.child(div().h_full().w(relative(total_bar_pct)).bg(p.danger_fg))
                    }),
                    ContextAlertLevel::Warning => bar.when(total_bar_pct > 0.0, |b| {
                        b.child(div().h_full().w(relative(total_bar_pct)).bg(p.approval_fg))
                    }),
                    ContextAlertLevel::Normal => bar
                        .when(sys_pct > 0.0, |b| {
                            b.child(div().h_full().w(relative(sys_pct)).bg(p.ctx_system))
                        })
                        .when(hist_pct > 0.0, |b| {
                            b.child(div().h_full().w(relative(hist_pct)).bg(p.ctx_history))
                        })
                        .when(tools_pct > 0.0, |b| {
                            b.child(div().h_full().w(relative(tools_pct)).bg(p.ctx_tools))
                        })
                        .when(img_pct > 0.0, |b| {
                            b.child(div().h_full().w(relative(img_pct)).bg(p.ctx_images))
                        }),
                }),
        )
        .when_some(remaining_notice, |card, notice| {
            let (bg, fg, border, icon) = match alert_level {
                ContextAlertLevel::Critical => (
                    p.danger_bg,
                    p.danger_fg,
                    p.danger_border,
                    IconName::CircleAlert,
                ),
                ContextAlertLevel::Warning => (
                    p.approval_bg,
                    p.approval_fg,
                    p.approval_border,
                    IconName::TriangleAlert,
                ),
                ContextAlertLevel::Normal => {
                    (p.code_bg, p.fg_secondary, p.border_subtle, IconName::Info)
                }
            };
            card.child(
                h_flex()
                    .px_2p5()
                    .py_1p5()
                    .gap_1p5()
                    .items_start()
                    .rounded_md()
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .child(
                        div()
                            .pt(px(2.))
                            .child(Icon::new(icon).xsmall().text_color(fg)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(FONT_SIZE_META))
                            .font_weight(if alert_level == ContextAlertLevel::Normal {
                                FontWeight::NORMAL
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(fg)
                            .child(notice),
                    ),
            )
        })
        .child(
            v_flex().gap_1().children(
                legend_rows
                    .into_iter()
                    .map(|(label, tokens, swatch)| budget_legend_row(label, tokens, swatch, p)),
            ),
        )
        .when(supports_compaction, |card| {
            card.child(
                div()
                    .pt_1p5()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .text_size(px(FONT_SIZE_META))
                    .text_color(p.fg_muted)
                    .child(compaction_note),
            )
        })
        .when(cache_pct > 0 || budget.cost_usd.is_some(), |card| {
            card.child(
                h_flex()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .justify_between()
                    .text_size(px(FONT_SIZE_META))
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
        .text_size(px(FONT_SIZE_META))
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

fn is_preview_path_selected(
    workspace_root: Option<&Path>,
    active_preview: Option<&Path>,
    rel_path: &str,
) -> bool {
    let Some(ap) = active_preview else {
        return false;
    };
    let target = Path::new(rel_path);
    if let Some(root) = workspace_root {
        if let Ok(stripped) = ap.strip_prefix(root) {
            return stripped == target;
        }
        if let (Ok(canon_ap), Ok(canon_root)) =
            (std::fs::canonicalize(ap), std::fs::canonicalize(root))
            && let Ok(stripped) = canon_ap.strip_prefix(&canon_root)
        {
            return stripped == target;
        }
    }
    ap.ends_with(target)
}

fn flatten_tree_nodes<'a>(
    nodes: &'a [SessionTreeNode],
    depth: usize,
    out: &mut Vec<(usize, &'a SessionTreeNode)>,
) {
    let mut stack: Vec<(usize, &'a SessionTreeNode)> =
        nodes.iter().rev().map(|node| (depth, node)).collect();
    while let Some((d, node)) = stack.pop() {
        out.push((d, node));
        for child in node.children.iter().rev() {
            stack.push((d + 1, child));
        }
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
    session_title: &str,
    tree: Option<&SessionTree>,
    tree_loading: bool,
    tree_error: Option<&str>,
    tree_error_expanded: bool,
    sid_refresh: SessionId,
    capabilities: HarnessCapabilities,
    on_refresh_tree: UiArgCallback<SessionId>,
    on_toggle_tree_error_details: &UiCallback,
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
    let on_retry_tree = Rc::clone(&on_refresh_tree);
    let sid_retry = sid_refresh.clone();
    let on_toggle_details = Rc::clone(on_toggle_tree_error_details);

    v_flex()
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(p.card_bg)
        .border_1()
        .border_color(if tree_error.is_some() {
            p.danger_border
        } else {
            p.border
        })
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(FONT_SIZE_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(t.inspector_tree_title),
                )
                .when(supports_tree, |row| {
                    row.child(
                        Button::new("inspector-tree-refresh")
                            .ghost()
                            .small()
                            .compact()
                            .disabled(tree_loading)
                            .icon(Icon::new(if tree_loading {
                                IconName::LoaderCircle
                            } else {
                                IconName::RefreshCw
                            }))
                            .label(if tree_loading {
                                loc(locale, "加载中…", "Loading…")
                            } else {
                                t.inspector_tree_load
                            })
                            .on_click(move |_, window, cx| {
                                on_refresh_tree(sid_refresh.clone(), window, cx);
                            }),
                    )
                }),
        )
        .child(if tree_loading {
            h_flex()
                .p_2p5()
                .gap_2()
                .items_center()
                .rounded_md()
                .bg(p.accent_soft)
                .border_1()
                .border_color(p.accent_border)
                .child(
                    Icon::new(IconName::LoaderCircle)
                        .xsmall()
                        .text_color(p.accent),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(FONT_SIZE_META))
                        .text_color(p.fg)
                        .child(match locale {
                            ResolvedLocale::ZhCn => {
                                format!("正在加载「{session_title}」的分支树…")
                            }
                            ResolvedLocale::EnUs => {
                                format!("Loading branch tree for \"{session_title}\"…")
                            }
                        }),
                )
                .into_any_element()
        } else if let Some(err_msg) = tree_error {
            let concise_line = err_msg
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or(err_msg)
                .to_owned();
            let toggle_label = if tree_error_expanded {
                loc(locale, "收起详情", "Hide details")
            } else {
                loc(locale, "查看详情", "Show details")
            };
            let retry_label = loc(locale, "重试加载", "Retry");

            v_flex()
                .p_2p5()
                .gap_2()
                .rounded_md()
                .bg(p.danger_bg)
                .border_1()
                .border_color(p.danger_border)
                .child(
                    h_flex()
                        .items_start()
                        .gap_1p5()
                        .child(
                            div().pt(px(2.)).child(
                                Icon::new(IconName::CircleAlert)
                                    .xsmall()
                                    .text_color(p.danger_fg),
                            ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(FONT_SIZE_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.danger_fg)
                                        .child(match locale {
                                            ResolvedLocale::ZhCn => {
                                                format!("加载失败 · {session_title}")
                                            }
                                            ResolvedLocale::EnUs => {
                                                format!("Load failed · {session_title}")
                                            }
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_SIZE_META))
                                        .text_color(p.fg_secondary)
                                        .child(concise_line),
                                ),
                        ),
                )
                .when(tree_error_expanded, |box_el| {
                    box_el.child(
                        div()
                            .id("inspector-tree-error-details")
                            .max_h(px(140.))
                            .overflow_y_scrollbar()
                            .p_2()
                            .rounded_sm()
                            .bg(p.code_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(FONT_SIZE_META))
                            .text_color(p.fg_secondary)
                            .child(err_msg.to_owned()),
                    )
                })
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Button::new("inspector-tree-error-toggle")
                                .ghost()
                                .xsmall()
                                .compact()
                                .label(toggle_label)
                                .on_click(move |_, window, cx| {
                                    on_toggle_details(window, cx);
                                }),
                        )
                        .child(
                            Button::new("inspector-tree-error-retry")
                                .secondary()
                                .xsmall()
                                .compact()
                                .icon(Icon::new(IconName::RotateCw))
                                .label(retry_label)
                                .on_click(move |_, window, cx| {
                                    on_retry_tree(sid_retry.clone(), window, cx);
                                }),
                        ),
                )
                .into_any_element()
        } else if flat.is_empty() {
            div()
                .py_2()
                .text_size(px(FONT_SIZE_META))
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
                                        .text_size(px(FONT_SIZE_META))
                                        .text_color(p.fg_muted)
                                        .child(node.role.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(FONT_SIZE_UI))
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
    use super::{
        ContextAlertLevel, DiffTabSurface, context_alert_level, flatten_tree_nodes,
        format_diff_surface_counter, is_preview_path_selected, session_tree_empty_hint,
        synthesize_unified_patch,
    };
    use crate::i18n::{EN_US, ZH_CN};
    use amazme_core::{ResolvedLocale, SessionTreeNode, diff_texts};
    use std::path::Path;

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

    #[test]
    fn diff_surface_counters_separate_diff_files_and_preview_semantics() {
        assert_eq!(
            format_diff_surface_counter(DiffTabSurface::DiffView, 3, 42, ResolvedLocale::ZhCn),
            "3 个变更文件"
        );
        assert_eq!(
            format_diff_surface_counter(DiffTabSurface::DiffView, 3, 42, ResolvedLocale::EnUs),
            "3 changed"
        );
        assert_eq!(
            format_diff_surface_counter(DiffTabSurface::FilesBrowser, 0, 42, ResolvedLocale::ZhCn),
            "42 个工作区文件"
        );
        assert_eq!(
            format_diff_surface_counter(DiffTabSurface::FilesBrowser, 0, 42, ResolvedLocale::EnUs),
            "42 workspace files"
        );
        assert_eq!(
            format_diff_surface_counter(DiffTabSurface::FilePreview, 0, 42, ResolvedLocale::ZhCn),
            "工作区预览"
        );
        assert_eq!(
            format_diff_surface_counter(DiffTabSurface::FilePreview, 0, 42, ResolvedLocale::EnUs),
            "Workspace preview"
        );
    }

    #[test]
    fn context_alert_level_matches_composer_thresholds() {
        assert_eq!(context_alert_level(0.40), ContextAlertLevel::Normal);
        assert_eq!(context_alert_level(0.64), ContextAlertLevel::Normal);
        assert_eq!(context_alert_level(0.65), ContextAlertLevel::Warning);
        assert_eq!(context_alert_level(0.84), ContextAlertLevel::Warning);
        assert_eq!(context_alert_level(0.85), ContextAlertLevel::Critical);
        assert_eq!(context_alert_level(0.99), ContextAlertLevel::Critical);
    }

    #[test]
    fn flatten_tree_nodes_handles_500_level_deep_tree_and_preserves_preorder() {
        // Build a 500-level deep linear chain iteratively to verify zero stack overflow.
        let mut node = SessionTreeNode {
            entry_id: "e-499".to_owned(),
            parent_id: Some("e-498".to_owned()),
            role: "assistant".to_owned(),
            preview: "leaf".to_owned(),
            label: None,
            timestamp: chrono::Utc::now(),
            is_active_branch: true,
            is_leaf: true,
            children: Vec::new(),
        };
        for depth in (0..499).rev() {
            node = SessionTreeNode {
                entry_id: format!("e-{depth}"),
                parent_id: if depth == 0 {
                    None
                } else {
                    Some(format!("e-{}", depth - 1))
                },
                role: if depth % 2 == 0 { "user" } else { "assistant" }.to_owned(),
                preview: format!("turn {depth}"),
                label: None,
                timestamp: chrono::Utc::now(),
                is_active_branch: true,
                is_leaf: false,
                children: vec![node],
            };
        }

        let roots = vec![node];
        let mut flat = Vec::new();
        flatten_tree_nodes(&roots, 0, &mut flat);
        assert_eq!(flat.len(), 500);
        assert_eq!(flat[0].0, 0);
        assert_eq!(flat[0].1.entry_id, "e-0");
        assert_eq!(flat[499].0, 499);
        assert_eq!(flat[499].1.entry_id, "e-499");

        // Verify sibling pre-order preservation on a branching tree.
        let make = |id: &str, children: Vec<SessionTreeNode>| SessionTreeNode {
            entry_id: id.to_owned(),
            parent_id: None,
            role: "user".to_owned(),
            preview: id.to_owned(),
            label: None,
            timestamp: chrono::Utc::now(),
            is_active_branch: false,
            is_leaf: children.is_empty(),
            children,
        };
        let branch = vec![make(
            "root",
            vec![
                make("a", vec![make("a1", vec![]), make("a2", vec![])]),
                make("b", vec![make("b1", vec![])]),
            ],
        )];
        let mut branch_flat = Vec::new();
        flatten_tree_nodes(&branch, 0, &mut branch_flat);
        let order: Vec<(usize, &str)> = branch_flat
            .iter()
            .map(|(d, n)| (*d, n.entry_id.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                (0, "root"),
                (1, "a"),
                (2, "a1"),
                (2, "a2"),
                (1, "b"),
                (2, "b1"),
            ]
        );
    }

    #[test]
    fn preview_path_selection_uses_exact_path_segments() {
        let root = Path::new("/workspace");
        let preview = Path::new("/workspace/src/my_main.rs");
        assert!(!is_preview_path_selected(
            Some(root),
            Some(preview),
            "main.rs"
        ));
        assert!(!is_preview_path_selected(
            Some(root),
            Some(preview),
            "src/main.rs"
        ));
        // With workspace root known, root `my_main.rs` must NOT highlight when `src/my_main.rs` is open.
        assert!(!is_preview_path_selected(
            Some(root),
            Some(preview),
            "my_main.rs"
        ));
        assert!(is_preview_path_selected(
            Some(root),
            Some(preview),
            "src/my_main.rs"
        ));
        // Without workspace root, still requires exact path-segment suffix (never matches `main.rs` on `my_main.rs`).
        assert!(!is_preview_path_selected(None, Some(preview), "main.rs"));
        assert!(is_preview_path_selected(
            None,
            Some(preview),
            "src/my_main.rs"
        ));
        assert!(!is_preview_path_selected(
            Some(root),
            None,
            "src/my_main.rs"
        ));
    }
}
