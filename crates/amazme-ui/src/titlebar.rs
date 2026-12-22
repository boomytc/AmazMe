//! macOS unified frameless titlebar built on `gpui_kit::component::TitleBar`.
//!
//! Keeps clear of macOS traffic lights, surfaces the active workspace/session & harness badge,
//! changed-file count pill, global Approval Inbox pill, `⌘K` Command Palette trigger, theme switch,
//! and Sidebar/Inspector panel toggles.

use amazme_core::{HarnessKind, ResolvedLocale, SessionStatus};
use gpui_kit::component::{
    Icon, IconName, Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::UiBoxCallback;
use crate::i18n::{format_files_count, format_pending_badge, strings};
use crate::theme::{
    CockpitPalette, FONT_SIZE_META, FONT_SIZE_UI, MONO_FONT_FAMILY, harness_badge_colors,
    harness_short_label, shortcut_mod,
};

/// Format the prominent active-session harness pill so it is unmistakably distinct from
/// the sidebar's "New Session" engine selector.
pub(crate) fn format_active_harness_badge(kind: &HarnessKind, locale: ResolvedLocale) -> String {
    let short = harness_short_label(kind);
    match locale {
        ResolvedLocale::ZhCn => format!("当前：{short}"),
        ResolvedLocale::EnUs => format!("Active: {short}"),
    }
}

/// Callbacks wired from `CockpitView` into [`render_titlebar`].
pub struct TitlebarHandlers {
    pub on_toggle_sidebar: UiBoxCallback,
    pub on_toggle_inspector: UiBoxCallback,
    pub on_open_diff: UiBoxCallback,
    pub on_open_approvals: UiBoxCallback,
    pub on_open_palette: UiBoxCallback,
    pub on_toggle_theme: UiBoxCallback,
}

/// Snapshot of data rendered in the unified cockpit titlebar.
pub struct TitlebarProps<'a> {
    pub workspace_name: &'a str,
    pub session_title: Option<&'a str>,
    pub harness: Option<&'a HarnessKind>,
    pub session_status: Option<SessionStatus>,
    pub dirty_files_count: usize,
    pub pending_approvals: usize,
    pub sidebar_visible: bool,
    pub inspector_visible: bool,
    pub is_dark: bool,
    pub locale: ResolvedLocale,
}

/// Render the native macOS unified cockpit titlebar.
pub fn render_titlebar(
    props: TitlebarProps<'_>,
    p: &CockpitPalette,
    handlers: TitlebarHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let on_toggle_sidebar = handlers.on_toggle_sidebar;
    let on_toggle_inspector = handlers.on_toggle_inspector;
    let on_open_diff = handlers.on_open_diff;
    let on_open_approvals = handlers.on_open_approvals;
    let on_open_palette = handlers.on_open_palette;
    let on_toggle_theme = handlers.on_toggle_theme;

    let sidebar_icon = if props.sidebar_visible {
        IconName::PanelLeftClose
    } else {
        IconName::PanelLeftOpen
    };
    let inspector_icon = if props.inspector_visible {
        IconName::PanelRightClose
    } else {
        IconName::PanelRightOpen
    };
    let theme_icon = if props.is_dark {
        IconName::Sun
    } else {
        IconName::Moon
    };

    let has_approvals = props.pending_approvals > 0;
    let approval_bg = if has_approvals {
        p.approval_bg
    } else {
        p.card_bg
    };
    let approval_fg = if has_approvals {
        p.approval_fg
    } else {
        p.fg_secondary
    };
    let approval_border = if has_approvals {
        p.approval_border
    } else {
        p.border
    };

    TitleBar::new()
        .bg(p.titlebar_bg)
        .border_b_1()
        .border_color(p.border)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .pr_2()
                .child(
                    // Left cluster: Sidebar toggle + Workspace / Session breadcrumb + Harness pill
                    h_flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            Button::new("titlebar-toggle-sidebar")
                                .ghost()
                                .small()
                                .icon(Icon::new(sidebar_icon))
                                .on_click(move |_, window, cx| {
                                    on_toggle_sidebar(window, cx);
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg)
                                .truncate()
                                .max_w(px(190.))
                                .child(props.workspace_name.to_owned()),
                        )
                        .when_some(props.session_title, |this, title| {
                            this.child(
                                div()
                                    .text_size(px(FONT_SIZE_UI))
                                    .text_color(p.fg_muted)
                                    .child("/"),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_UI))
                                    .text_color(p.fg_secondary)
                                    .truncate()
                                    .max_w(px(240.))
                                    .child(title.to_owned()),
                            )
                        })
                        .when_some(props.harness, |this, kind| {
                            let (bg, fg, border) = harness_badge_colors(kind, p);
                            let is_streaming =
                                props.session_status == Some(SessionStatus::Streaming);
                            this.child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_full()
                                    .bg(bg)
                                    .border_1()
                                    .border_color(border)
                                    .text_size(px(FONT_SIZE_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(div().size(px(7.)).rounded_full().bg(if is_streaming {
                                        p.streaming
                                    } else {
                                        fg
                                    }))
                                    .child(format_active_harness_badge(kind, props.locale)),
                            )
                        }),
                )
                .child(
                    // Right cluster: Dirty Diff badge + Approval Inbox + ⌘K Palette + Theme + Inspector
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .when(props.dirty_files_count > 0, |cluster| {
                            cluster.child(
                                h_flex()
                                    .id("titlebar-diff-badge")
                                    .cursor_pointer()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_full()
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(p.border)
                                    .hover(|s| s.bg(p.card_hover_bg))
                                    .text_size(px(FONT_SIZE_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.fg_secondary)
                                    .on_click(move |_, window, cx| {
                                        on_open_diff(window, cx);
                                    })
                                    .child(
                                        Icon::new(IconName::FileText).small().text_color(p.accent),
                                    )
                                    .child(format_files_count(
                                        props.dirty_files_count,
                                        props.locale,
                                    )),
                            )
                        })
                        .child(
                            h_flex()
                                .id("titlebar-approval-inbox")
                                .cursor_pointer()
                                .items_center()
                                .gap_1p5()
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(approval_bg)
                                .border_1()
                                .border_color(approval_border)
                                .hover(|s| {
                                    if has_approvals {
                                        s
                                    } else {
                                        s.bg(p.card_hover_bg)
                                    }
                                })
                                .text_size(px(FONT_SIZE_META))
                                .font_weight(if has_approvals {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(approval_fg)
                                .on_click(move |_, window, cx| {
                                    on_open_approvals(window, cx);
                                })
                                .when(has_approvals, |pill| {
                                    pill.child(div().size(px(7.)).rounded_full().bg(p.approval_fg))
                                })
                                .child(Icon::new(IconName::Inbox).small().text_color(approval_fg))
                                .child(if has_approvals {
                                    format_pending_badge(props.pending_approvals, props.locale)
                                } else {
                                    t.titlebar_inbox.to_owned()
                                }),
                        )
                        .child(
                            h_flex()
                                .id("titlebar-command-palette")
                                .cursor_pointer()
                                .items_center()
                                .gap_2()
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(p.border)
                                .hover(|s| s.bg(p.card_hover_bg))
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg_secondary)
                                .on_click(move |_, window, cx| {
                                    on_open_palette(window, cx);
                                })
                                .child(
                                    Icon::new(IconName::Search)
                                        .small()
                                        .text_color(p.fg_secondary),
                                )
                                .child(t.titlebar_command)
                                .child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded_sm()
                                        .bg(p.selected_bg)
                                        .border_1()
                                        .border_color(p.border)
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(FONT_SIZE_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.fg)
                                        .child(shortcut_mod("K")),
                                ),
                        )
                        .child(
                            Button::new("titlebar-toggle-theme")
                                .ghost()
                                .small()
                                .icon(Icon::new(theme_icon))
                                .on_click(move |_, window, cx| {
                                    on_toggle_theme(window, cx);
                                }),
                        )
                        .child(
                            Button::new("titlebar-toggle-inspector")
                                .ghost()
                                .small()
                                .icon(Icon::new(inspector_icon))
                                .on_click(move |_, window, cx| {
                                    on_toggle_inspector(window, cx);
                                }),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::format_active_harness_badge;
    use amazme_core::{HarnessKind, ResolvedLocale};

    #[test]
    fn active_harness_badge_distinguishes_current_session_engine() {
        assert_eq!(
            format_active_harness_badge(&HarnessKind::Pi, ResolvedLocale::ZhCn),
            "当前：Pi"
        );
        assert_eq!(
            format_active_harness_badge(&HarnessKind::DeepSeekHarness, ResolvedLocale::ZhCn),
            "当前：DSH"
        );
        assert_eq!(
            format_active_harness_badge(&HarnessKind::Pi, ResolvedLocale::EnUs),
            "Active: Pi"
        );
        assert_eq!(
            format_active_harness_badge(&HarnessKind::Acp, ResolvedLocale::EnUs),
            "Active: ACP"
        );
    }
}
