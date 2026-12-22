//! Conversation timeline, product-grade empty-state onboarding, read-only tool call grouping,
//! resolution-synced inline approval cards, hover message actions, and actionable error banners.

use std::collections::HashSet;
use std::rc::Rc;

use amazme_core::{
    ApprovalOutcome, ApprovalRequest, DiffFile, DiffLineKind, DiscoveredHarness,
    HarnessCapabilities, HarnessKind, HarnessProtocol, NoticeLevel, PromptMode, ProviderSummary,
    ResolvedLocale, SandboxAuditInfo, SandboxEnforcement, SessionErrorBanner, SessionState,
    TimelineEntry, TimelineEntryKind, ToolCallState, ToolCallStatus, ToolKind,
};
use chrono::Local;
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{SettingsTab, UiArgCallback, UiCallback};
use crate::i18n::{
    LocaleTable, format_char_count, format_more_diff_lines, format_readonly_tool_group, strings,
    subagent_status_label,
};
use crate::theme::{CockpitPalette, MONO_FONT_FAMILY, harness_badge_colors, harness_short_label};

const MAX_INLINE_DIFF_LINES: usize = 14;

/// Smart one-click remediation CTA classified from a [`SessionErrorBanner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCtaAction {
    OpenProviderSettings,
    OpenModelPicker,
    CompactSession,
    OpenHarnessSettings,
}

/// Classify a session error banner into an actionable next-step CTA when recognizable.
pub fn classify_error_cta(banner: &SessionErrorBanner) -> Option<ErrorCtaAction> {
    let combined = format!("{} {}", banner.code, banner.message).to_ascii_lowercase();
    if combined.contains("401")
        || combined.contains("api_key")
        || combined.contains("api key")
        || combined.contains("unauthorized")
        || combined.contains("authentication")
        || combined.contains("invalid_key")
        || combined.contains("missing key")
        || combined.contains("credential")
    {
        return Some(ErrorCtaAction::OpenProviderSettings);
    }
    if combined.contains("429")
        || combined.contains("rate_limit")
        || combined.contains("rate limit")
        || combined.contains("quota")
        || combined.contains("overloaded")
        || combined.contains("capacity")
    {
        return Some(ErrorCtaAction::OpenModelPicker);
    }
    if combined.contains("context_length")
        || combined.contains("context window")
        || combined.contains("token limit")
        || combined.contains("too many tokens")
        || combined.contains("maximum context")
    {
        return Some(ErrorCtaAction::CompactSession);
    }
    if combined.contains("not found")
        || combined.contains("enoent")
        || combined.contains("spawn")
        || combined.contains("executable")
        || combined.contains("binary")
        || combined.contains("harness")
        || combined.contains("disconnected")
    {
        return Some(ErrorCtaAction::OpenHarnessSettings);
    }
    None
}

/// Renderable item produced by collapsing consecutive completed read-only tool calls.
#[derive(Debug)]
pub enum TimelineRenderItem<'a> {
    Single(usize, &'a TimelineEntry),
    ReadOnlyGroup {
        group_id: String,
        entries: Vec<(usize, &'a TimelineEntry, &'a ToolCallState)>,
        read_count: usize,
        search_count: usize,
    },
}

fn is_collapsible_readonly_tool(entry: &TimelineEntry) -> Option<&ToolCallState> {
    if let TimelineEntryKind::ToolCall(tc) = &entry.kind
        && matches!(tc.kind, ToolKind::Read | ToolKind::Search)
        && tc.status == ToolCallStatus::Completed
        && !tc.is_error
        && tc.diff.is_none()
    {
        return Some(tc);
    }
    None
}

/// Group consecutive completed read-only (`Read` / `Search`) tool calls of length >= 2
/// into a single collapsible summary item so file edits and failures remain prominent.
pub fn group_timeline_entries<'a>(
    visible: &[(usize, &'a TimelineEntry)],
) -> Vec<TimelineRenderItem<'a>> {
    let mut out = Vec::with_capacity(visible.len());
    let mut i = 0usize;
    while i < visible.len() {
        if is_collapsible_readonly_tool(visible[i].1).is_some() {
            let start = i;
            let mut run = Vec::new();
            let mut read_count = 0usize;
            let mut search_count = 0usize;
            while i < visible.len() {
                if let Some(tc) = is_collapsible_readonly_tool(visible[i].1) {
                    match tc.kind {
                        ToolKind::Read => read_count += 1,
                        ToolKind::Search => search_count += 1,
                        _ => {}
                    }
                    run.push((visible[i].0, visible[i].1, tc));
                    i += 1;
                } else {
                    break;
                }
            }
            if run.len() >= 2 {
                let group_id = format!("ro-group-{}", visible[start].1.id);
                out.push(TimelineRenderItem::ReadOnlyGroup {
                    group_id,
                    entries: run,
                    read_count,
                    search_count,
                });
            } else {
                out.push(TimelineRenderItem::Single(
                    visible[start].0,
                    visible[start].1,
                ));
            }
        } else {
            out.push(TimelineRenderItem::Single(visible[i].0, visible[i].1));
            i += 1;
        }
    }
    out
}

/// Props rendered by [`render_conversation`].
pub struct ConversationProps<'a> {
    pub locale: ResolvedLocale,
    pub session: Option<&'a SessionState>,
    pub active_capabilities: HarnessCapabilities,
    pub has_workspace: bool,
    pub discovered_harnesses: &'a [DiscoveredHarness],
    pub providers: &'a [ProviderSummary],
    pub scroll_handle: &'a ScrollHandle,
    pub expanded_tools: &'a HashSet<String>,
    pub expanded_tool_groups: &'a HashSet<String>,
    pub expanded_thinking: &'a HashSet<String>,
    pub expanded_sandboxes: &'a HashSet<String>,
}

/// Callbacks wired from `CockpitView` into [`render_conversation`].
pub struct ConversationHandlers {
    pub on_create_session: UiArgCallback<HarnessKind>,
    pub on_pick_workspace_folder: UiCallback,
    pub on_open_settings: UiArgCallback<SettingsTab>,
    pub on_toggle_tool: UiArgCallback<String>,
    pub on_toggle_tool_group: UiArgCallback<String>,
    pub on_toggle_thinking: UiArgCallback<String>,
    pub on_toggle_sandbox: UiArgCallback<String>,
    pub on_open_diff_file: UiArgCallback<String>,
    pub on_open_approvals: UiCallback,
    pub on_open_palette: UiCallback,
    pub on_copy_text: UiArgCallback<String>,
    pub on_edit_resend: UiArgCallback<String>,
    pub on_retry_prompt: UiArgCallback<String>,
    pub on_fork_entry: UiArgCallback<String>,
    pub on_dismiss_error: UiCallback,
    pub on_error_cta: UiArgCallback<ErrorCtaAction>,
}

/// Extract a concise, single-line argument summary from a tool call's JSON `raw_input`.
pub fn summarize_tool_input(raw_input: &serde_json::Value) -> Option<String> {
    let obj = raw_input.as_object()?;
    for key in [
        "command",
        "cmd",
        "path",
        "file_path",
        "file",
        "pattern",
        "query",
        "url",
    ] {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let single = val.lines().next().unwrap_or(val).trim();
            if !single.is_empty() {
                return Some(truncate_chars(single, 88));
            }
        }
    }
    let compact = raw_input.to_string();
    if compact == "{}" || compact == "null" {
        None
    } else {
        Some(truncate_chars(&compact, 72))
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut iter = text.chars();
    let collected: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

fn tool_icon(kind: ToolKind) -> IconName {
    match kind {
        ToolKind::Read => IconName::FileText,
        ToolKind::Edit | ToolKind::Write => IconName::File,
        ToolKind::Bash => IconName::SquareTerminal,
        ToolKind::Search => IconName::Search,
        ToolKind::Web => IconName::Globe,
        ToolKind::Mcp => IconName::Network,
        ToolKind::Other => IconName::Settings2,
    }
}

fn sandbox_label(enforcement: SandboxEnforcement, t: &LocaleTable) -> &'static str {
    match enforcement {
        SandboxEnforcement::None => t.conv_sandbox_none,
        SandboxEnforcement::ReadOnly => t.conv_sandbox_readonly,
        SandboxEnforcement::WorkspaceWrite => t.conv_sandbox_workspace,
        SandboxEnforcement::FullIsolation => t.conv_sandbox_full,
        SandboxEnforcement::Custom => t.conv_sandbox_custom,
    }
}

fn format_local_time(ts: chrono::DateTime<chrono::Utc>) -> String {
    ts.with_timezone(&Local).format("%H:%M").to_string()
}

/// Render either the onboarding welcome cockpit or the active session's scrollable timeline.
pub fn render_conversation(
    props: ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: ConversationHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let Some(session) = props.session else {
        return render_empty_cockpit(&props, p, &handlers).into_any_element();
    };

    let error_banner = session.error_banner.clone();
    let is_compacting = session.is_compacting;

    v_flex()
        .size_full()
        .bg(p.canvas_bg)
        .when_some(error_banner, |this, banner| {
            let cta = classify_error_cta(&banner);
            let on_dismiss = Rc::clone(&handlers.on_dismiss_error);
            let on_cta = Rc::clone(&handlers.on_error_cta);

            this.child(
                h_flex()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .bg(p.danger_bg)
                    .border_b_1()
                    .border_color(p.danger_border)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Icon::new(IconName::CircleAlert)
                                    .xsmall()
                                    .text_color(p.danger_fg),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(p.danger_fg)
                                    .child(banner.message),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .when_some(cta, |row, action| {
                                let label = match action {
                                    ErrorCtaAction::OpenProviderSettings => {
                                        t.conv_error_cta_provider
                                    }
                                    ErrorCtaAction::OpenModelPicker => t.conv_error_cta_model,
                                    ErrorCtaAction::CompactSession => t.conv_error_cta_compact,
                                    ErrorCtaAction::OpenHarnessSettings => t.conv_error_cta_harness,
                                };
                                row.child(
                                    Button::new("error-banner-cta")
                                        .secondary()
                                        .xsmall()
                                        .label(label)
                                        .on_click(move |_, window, cx| {
                                            on_cta(action, window, cx);
                                        }),
                                )
                            })
                            .child(
                                Button::new("error-banner-dismiss")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::Close))
                                    .on_click(move |_, window, cx| {
                                        on_dismiss(window, cx);
                                    }),
                            ),
                    ),
            )
        })
        .when(is_compacting, |this| {
            this.child(
                h_flex()
                    .px_4()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .bg(p.accent_soft)
                    .border_b_1()
                    .border_color(p.accent_border)
                    .child(
                        Icon::new(IconName::LoaderCircle)
                            .xsmall()
                            .text_color(p.accent),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.accent)
                            .child(t.conv_compacting),
                    ),
            )
        })
        .child(
            div()
                .id("conversation-timeline-scroll")
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(props.scroll_handle)
                .vertical_scrollbar(props.scroll_handle)
                .child({
                    let visible_entries: Vec<(usize, &TimelineEntry)> = session
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, entry)| should_render_timeline_entry(entry))
                        .collect();
                    if visible_entries.is_empty() {
                        render_empty_session_hint(session, props.locale, p).into_any_element()
                    } else {
                        // Track preceding user message text for assistant Retry action
                        let mut preceding_user_text: Vec<Option<String>> =
                            Vec::with_capacity(session.entries.len());
                        let mut last_user: Option<String> = None;
                        for e in &session.entries {
                            if let TimelineEntryKind::UserMessage { text, .. } = &e.kind {
                                last_user = Some(text.clone());
                            }
                            preceding_user_text.push(last_user.clone());
                        }

                        let grouped = group_timeline_entries(&visible_entries);
                        v_flex()
                            .w_full()
                            .max_w(px(860.))
                            .mx_auto()
                            .px_5()
                            .py_4()
                            .gap_3()
                            .children(grouped.into_iter().enumerate().map(|(g_idx, item)| {
                                match item {
                                    TimelineRenderItem::Single(idx, entry) => {
                                        let retry_src =
                                            preceding_user_text.get(idx).cloned().flatten();
                                        render_timeline_entry(
                                            idx, entry, retry_src, &props, p, &handlers,
                                        )
                                    }
                                    TimelineRenderItem::ReadOnlyGroup {
                                        group_id,
                                        entries,
                                        read_count,
                                        search_count,
                                    } => render_readonly_tool_group(
                                        g_idx,
                                        group_id,
                                        entries,
                                        read_count,
                                        search_count,
                                        &props,
                                        p,
                                        &handlers,
                                    )
                                    .into_any_element(),
                                }
                            }))
                            .into_any_element()
                    }
                }),
        )
        .into_any_element()
}

fn render_empty_cockpit(
    props: &ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let discovered = props.discovered_harnesses;
    let any_harness_ready = discovered.iter().any(|h| h.available);
    let any_provider_ready =
        props.providers.is_empty() || props.providers.iter().any(|prov| prov.configured);

    let mut default_cards: Vec<(HarnessKind, String, String)> = vec![
        (
            HarnessKind::Pi,
            "Pi Coding Agent".to_owned(),
            t.conv_card_pi_desc.to_owned(),
        ),
        (
            HarnessKind::DeepSeekHarness,
            "DeepSeek Harness".to_owned(),
            t.conv_card_dsh_desc.to_owned(),
        ),
    ];
    for h in discovered {
        if h.available
            && h.protocol == HarnessProtocol::Acp
            && !default_cards.iter().any(|(k, _, _)| k == &h.kind)
        {
            default_cards.push((
                h.kind.clone(),
                h.display_name.clone(),
                t.conv_card_acp_desc.to_owned(),
            ));
            if default_cards.len() >= 3 {
                break;
            }
        }
    }

    let on_pick_folder = Rc::clone(&handlers.on_pick_workspace_folder);
    let on_open_palette = Rc::clone(&handlers.on_open_palette);
    let on_settings_harness = Rc::clone(&handlers.on_open_settings);
    let on_settings_provider = Rc::clone(&handlers.on_open_settings);

    v_flex()
        .size_full()
        .bg(p.canvas_bg)
        .items_center()
        .justify_center()
        .px_6()
        .child(
            v_flex()
                .w_full()
                .max_w(px(640.))
                .gap_5()
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg)
                                .child(t.conv_welcome_title),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.fg_secondary)
                                .child(t.conv_welcome_subtitle),
                        ),
                )
                .when(!props.has_workspace, |col| {
                    col.child(
                        h_flex()
                            .p_4()
                            .rounded_lg()
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.accent_border)
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.fg)
                                            .child(t.conv_open_project_cta),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.fg_muted)
                                            .child(t.conv_open_project_desc),
                                    ),
                            )
                            .child(
                                Button::new("welcome-open-folder-btn")
                                    .primary()
                                    .small()
                                    .icon(Icon::new(IconName::FolderOpen))
                                    .label(t.conv_open_project_cta)
                                    .on_click(move |_, window, cx| {
                                        on_pick_folder(window, cx);
                                    }),
                            ),
                    )
                })
                .when(!any_harness_ready || !any_provider_ready, |col| {
                    col.child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded_lg()
                            .bg(p.approval_bg)
                            .border_1()
                            .border_color(p.approval_border)
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Icon::new(IconName::TriangleAlert)
                                            .xsmall()
                                            .text_color(p.approval_fg),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.approval_fg)
                                            .child(t.conv_setup_needed_title),
                                    ),
                            )
                            .when(!any_harness_ready, |box_el| {
                                let cb = Rc::clone(&on_settings_harness);
                                box_el.child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_xs()
                                                .text_color(p.fg_secondary)
                                                .child(t.conv_setup_no_harness),
                                        )
                                        .child(
                                            Button::new("welcome-setup-harness")
                                                .secondary()
                                                .xsmall()
                                                .label(t.conv_open_harness_settings)
                                                .on_click(move |_, window, cx| {
                                                    cb(SettingsTab::Harnesses, window, cx);
                                                }),
                                        ),
                                )
                            })
                            .when(!any_provider_ready, |box_el| {
                                let cb = Rc::clone(&on_settings_provider);
                                box_el.child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_xs()
                                                .text_color(p.fg_secondary)
                                                .child(t.conv_setup_no_provider),
                                        )
                                        .child(
                                            Button::new("welcome-setup-provider")
                                                .secondary()
                                                .xsmall()
                                                .label(t.conv_open_provider_settings)
                                                .on_click(move |_, window, cx| {
                                                    cb(SettingsTab::ProvidersModels, window, cx);
                                                }),
                                        ),
                                )
                            }),
                    )
                })
                .child(
                    h_flex()
                        .gap_2p5()
                        .children(default_cards.into_iter().enumerate().map(
                            |(idx, (kind, title, desc))| {
                                let detected = discovered.iter().find(|h| h.kind == kind);
                                let available = detected.is_some_and(|h| h.available);
                                let version = detected.and_then(|h| h.version.clone());
                                let (h_bg, h_fg, h_border) = harness_badge_colors(&kind, p);
                                let short_label = harness_short_label(&kind);
                                let on_create = Rc::clone(&handlers.on_create_session);

                                v_flex()
                                    .id(("welcome-harness-card", idx))
                                    .cursor_pointer()
                                    .flex_1()
                                    .p_3()
                                    .gap_2()
                                    .rounded_lg()
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(p.border)
                                    .hover(|s| s.bg(p.card_hover_bg).border_color(p.border_strong))
                                    .on_click(move |_, window, cx| {
                                        on_create(kind.clone(), window, cx);
                                    })
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded_sm()
                                                    .bg(h_bg)
                                                    .border_1()
                                                    .border_color(h_border)
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(h_fg)
                                                    .child(short_label),
                                            )
                                            .child(div().size(px(7.)).rounded_full().bg(
                                                if available { p.success_fg } else { p.fg_muted },
                                            )),
                                    )
                                    .child(
                                        v_flex()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.fg)
                                                    .child(title),
                                            )
                                            .child(
                                                div().text_xs().text_color(p.fg_muted).child(desc),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if available {
                                                p.success_fg
                                            } else {
                                                p.fg_muted
                                            })
                                            .child(match version {
                                                Some(v) => {
                                                    format!("{} · {v}", t.conv_detected_locally)
                                                }
                                                None if available => {
                                                    t.conv_detected_locally.to_owned()
                                                }
                                                None => t.conv_not_installed.to_owned(),
                                            }),
                                    )
                            },
                        )),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .pt_2()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_3()
                                .text_xs()
                                .text_color(p.fg_muted)
                                .child("⌘N")
                                .child("⌘/")
                                .child("⌘,")
                                .child("⌘J"),
                        )
                        .child(
                            Button::new("welcome-open-palette")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::Search))
                                .label(format!("{} (⌘K)", t.palette_footer_brand))
                                .on_click(move |_, window, cx| {
                                    on_open_palette(window, cx);
                                }),
                        ),
                ),
        )
}

fn render_empty_session_hint(
    session: &SessionState,
    locale: ResolvedLocale,
    p: &CockpitPalette,
) -> impl IntoElement {
    let t = strings(locale);
    let (h_bg, h_fg, h_border) = harness_badge_colors(&session.summary.harness, p);
    v_flex()
        .w_full()
        .max_w(px(640.))
        .mx_auto()
        .py_12()
        .px_6()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.))
                        .rounded_sm()
                        .bg(h_bg)
                        .border_1()
                        .border_color(h_border)
                        .text_xs()
                        .text_color(h_fg)
                        .child(harness_short_label(&session.summary.harness)),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(session.summary.title.clone()),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.fg_secondary)
                .child(t.conv_session_ready),
        )
}

fn should_render_timeline_entry(entry: &TimelineEntry) -> bool {
    match &entry.kind {
        TimelineEntryKind::AssistantMessage {
            text,
            thinking,
            is_streaming,
            ..
        } => {
            *is_streaming || !text.is_empty() || thinking.as_deref().is_some_and(|t| !t.is_empty())
        }
        _ => true,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_readonly_tool_group(
    g_idx: usize,
    group_id: String,
    entries: Vec<(usize, &TimelineEntry, &ToolCallState)>,
    read_count: usize,
    search_count: usize,
    props: &ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> impl IntoElement {
    let expanded = props.expanded_tool_groups.contains(&group_id);
    let summary = format_readonly_tool_group(read_count, search_count, props.locale);
    let on_toggle = Rc::clone(&handlers.on_toggle_tool_group);
    let gid = group_id;

    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .id(("ro-tool-group-hdr", g_idx))
                .cursor_pointer()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border_subtle)
                .hover(|s| s.bg(p.card_hover_bg))
                .items_center()
                .justify_between()
                .on_click(move |_, window, cx| {
                    on_toggle(gid.clone(), window, cx);
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .xsmall()
                            .text_color(p.fg_muted),
                        )
                        .child(Icon::new(IconName::Search).xsmall().text_color(p.fg_muted))
                        .child(div().text_xs().text_color(p.fg_secondary).child(summary)),
                )
                .child(
                    Icon::new(IconName::CircleCheck)
                        .xsmall()
                        .text_color(p.success_fg),
                ),
        )
        .when(expanded, |col| {
            col.child(
                v_flex().pl_3().gap_1p5().children(
                    entries
                        .into_iter()
                        .map(|(idx, _, tc)| render_tool_call_card(idx, tc, props, p, handlers)),
                ),
            )
        })
}

fn render_timeline_entry(
    idx: usize,
    entry: &TimelineEntry,
    preceding_user_prompt: Option<String>,
    props: &ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> AnyElement {
    let t = strings(props.locale);
    match &entry.kind {
        TimelineEntryKind::UserMessage {
            text,
            attachments,
            mode,
        } => {
            let copy_text = text.clone();
            let edit_text = text.clone();
            let fork_id = entry.id.clone();
            let on_copy = Rc::clone(&handlers.on_copy_text);
            let on_edit = Rc::clone(&handlers.on_edit_resend);
            let on_fork = Rc::clone(&handlers.on_fork_entry);
            let user_md_id = ElementId::Name(format!("user-md-{}", entry.id).into());

            v_flex()
                .id(("user-msg-card", idx))
                .group("msg-card")
                .w_full()
                .p_3()
                .gap_1p5()
                .rounded_lg()
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(Icon::new(IconName::User).xsmall().text_color(p.fg_muted))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.fg_secondary)
                                        .child(t.conv_you),
                                )
                                .when(*mode != PromptMode::Normal, |hdr| {
                                    hdr.child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded_sm()
                                            .bg(p.accent_soft)
                                            .text_xs()
                                            .text_color(p.accent)
                                            .child(match mode {
                                                PromptMode::Steer => t.composer_steer,
                                                PromptMode::FollowUp => t.composer_follow_up,
                                                PromptMode::Normal => "",
                                            }),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_0p5()
                                        .opacity(0.0)
                                        .group_hover("msg-card", |s| s.opacity(1.0))
                                        .child(
                                            Button::new(("user-copy", idx))
                                                .ghost()
                                                .xsmall()
                                                .icon(Icon::new(IconName::Copy))
                                                .label(t.common_copy)
                                                .on_click(move |_, window, cx| {
                                                    on_copy(copy_text.clone(), window, cx);
                                                }),
                                        )
                                        .child(
                                            Button::new(("user-edit", idx))
                                                .ghost()
                                                .xsmall()
                                                .icon(Icon::new(IconName::Replace))
                                                .label(t.conv_edit_resend)
                                                .on_click(move |_, window, cx| {
                                                    on_edit(edit_text.clone(), window, cx);
                                                }),
                                        )
                                        .when(
                                            props.active_capabilities.supports_fork
                                                && !fork_id.trim().is_empty()
                                                && !text.trim().is_empty(),
                                            |bar| {
                                                bar.child(
                                                    Button::new(("user-fork", idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(Icon::new(IconName::Network))
                                                        .label(t.conv_fork)
                                                        .on_click(move |_, window, cx| {
                                                            on_fork(fork_id.clone(), window, cx);
                                                        }),
                                                )
                                            },
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.fg_muted)
                                        .child(format_local_time(entry.timestamp)),
                                ),
                        ),
                )
                .child(TextView::markdown(user_md_id, text.clone()).selectable(true))
                .when(!attachments.is_empty(), |card| {
                    card.child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(attachments.iter().map(|att| {
                                let label = match att {
                                    amazme_core::PromptAttachment::FilePath { path } => path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .map(str::to_owned)
                                        .unwrap_or_else(|| path.display().to_string()),
                                    amazme_core::PromptAttachment::ImageBase64 {
                                        mime_type,
                                        ..
                                    } => {
                                        format!("{} ({mime_type})", t.conv_image_attachment)
                                    }
                                };
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .px_1p5()
                                    .py(px(2.))
                                    .rounded_sm()
                                    .bg(p.code_bg)
                                    .border_1()
                                    .border_color(p.border)
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_xs()
                                    .text_color(p.fg_secondary)
                                    .child(
                                        Icon::new(IconName::FileText)
                                            .xsmall()
                                            .text_color(p.fg_muted),
                                    )
                                    .child(label)
                            })),
                    )
                })
                .into_any_element()
        }

        TimelineEntryKind::AssistantMessage {
            text,
            thinking,
            is_streaming,
            model_id,
            ..
        } => {
            let thinking_expanded = props.expanded_thinking.contains(&entry.id);
            let entry_id_for_toggle = entry.id.clone();
            let on_toggle_thinking = Rc::clone(&handlers.on_toggle_thinking);
            let copy_md = text.clone();
            let on_copy = Rc::clone(&handlers.on_copy_text);
            let on_retry = Rc::clone(&handlers.on_retry_prompt);

            v_flex()
                .id(("assistant-msg-card", idx))
                .group("msg-card")
                .w_full()
                .gap_2()
                .py_1()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(Icon::new(IconName::Bot).xsmall().text_color(p.accent))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.fg_secondary)
                                        .child(
                                            model_id
                                                .clone()
                                                .unwrap_or_else(|| t.conv_assistant.to_owned()),
                                        ),
                                )
                                .when(*is_streaming, |hdr| {
                                    hdr.child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded_full()
                                            .bg(p.streaming_soft)
                                            .child(
                                                div().size(px(6.)).rounded_full().bg(p.streaming),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.streaming)
                                                    .child(t.conv_streaming),
                                            ),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .when(!*is_streaming && !text.is_empty(), |hdr| {
                                    hdr.child(
                                        h_flex()
                                            .items_center()
                                            .gap_0p5()
                                            .opacity(0.0)
                                            .group_hover("msg-card", |s| s.opacity(1.0))
                                            .child(
                                                Button::new(("asst-copy", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Icon::new(IconName::Copy))
                                                    .label(t.conv_copy_markdown)
                                                    .on_click(move |_, window, cx| {
                                                        on_copy(copy_md.clone(), window, cx);
                                                    }),
                                            )
                                            .when_some(preceding_user_prompt, |bar, prompt| {
                                                bar.child(
                                                    Button::new(("asst-retry", idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(Icon::new(IconName::RotateCw))
                                                        .label(t.common_retry)
                                                        .on_click(move |_, window, cx| {
                                                            on_retry(prompt.clone(), window, cx);
                                                        }),
                                                )
                                            }),
                                    )
                                })
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.fg_muted)
                                        .child(format_local_time(entry.timestamp)),
                                ),
                        ),
                )
                .when_some(
                    thinking.clone().filter(|th| !th.is_empty()),
                    |body, thought| {
                        let chars = thought.chars().count();
                        body.child(
                            v_flex()
                                .rounded_md()
                                .bg(p.code_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .child(
                                    h_flex()
                                        .id(("thinking-toggle", idx))
                                        .cursor_pointer()
                                        .px_2p5()
                                        .py_1p5()
                                        .items_center()
                                        .justify_between()
                                        .hover(|s| s.bg(p.card_hover_bg))
                                        .on_click(move |_, window, cx| {
                                            on_toggle_thinking(
                                                entry_id_for_toggle.clone(),
                                                window,
                                                cx,
                                            );
                                        })
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    Icon::new(if thinking_expanded {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    })
                                                    .xsmall()
                                                    .text_color(p.fg_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.fg_secondary)
                                                        .child(t.conv_thinking),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.fg_muted)
                                                .child(format_char_count(chars, props.locale)),
                                        ),
                                )
                                .when(thinking_expanded, |box_el| {
                                    box_el.child(
                                        div()
                                            .id(("thinking-body-scroll", idx))
                                            .max_h(px(280.))
                                            .overflow_y_scrollbar()
                                            .px_3()
                                            .pb_2p5()
                                            .pt_1()
                                            .border_t_1()
                                            .border_color(p.border_subtle)
                                            .text_xs()
                                            .text_color(p.fg_secondary)
                                            .child(thought),
                                    )
                                }),
                        )
                    },
                )
                .when(!text.is_empty(), |body| {
                    let md_id = ElementId::Name(format!("assistant-md-{}", entry.id).into());
                    body.child(
                        TextView::markdown(md_id, text.clone())
                            .selectable(true)
                            .stream_fade(*is_streaming),
                    )
                })
                .into_any_element()
        }

        TimelineEntryKind::ToolCall(tc) => {
            render_tool_call_card(idx, tc, props, p, handlers).into_any_element()
        }

        TimelineEntryKind::DiffPreview(diff) => {
            render_inline_diff_card(idx, diff, props.locale, p, &handlers.on_open_diff_file)
                .into_any_element()
        }

        TimelineEntryKind::Approval(req) => {
            render_inline_approval_card(idx, req, props.locale, p, &handlers.on_open_approvals)
                .into_any_element()
        }

        TimelineEntryKind::Compaction {
            summary,
            tokens_before,
            tokens_after,
        } => {
            let delta_text = match (tokens_before, tokens_after) {
                (Some(before), Some(after)) => format!(" · {before} → {after}"),
                _ => String::new(),
            };
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .py_1()
                .child(div().flex_1().h(px(1.)).bg(p.border))
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1()
                        .rounded_full()
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border)
                        .text_xs()
                        .text_color(p.fg_secondary)
                        .child(
                            Icon::new(IconName::MemoryStick)
                                .xsmall()
                                .text_color(p.accent),
                        )
                        .child(format!(
                            "{}: {}{}",
                            t.conv_compacted,
                            truncate_chars(summary, 56),
                            delta_text
                        )),
                )
                .child(div().flex_1().h(px(1.)).bg(p.border))
                .into_any_element()
        }

        TimelineEntryKind::SystemNotice { level, message } => {
            let (bg, fg, border, icon) = match level {
                NoticeLevel::Info => (p.card_bg, p.fg_secondary, p.border, IconName::Info),
                NoticeLevel::Warning => (
                    p.approval_bg,
                    p.approval_fg,
                    p.approval_border,
                    IconName::TriangleAlert,
                ),
                NoticeLevel::Error => (
                    p.danger_bg,
                    p.danger_fg,
                    p.danger_border,
                    IconName::CircleAlert,
                ),
            };
            h_flex()
                .w_full()
                .px_3()
                .py_2()
                .gap_2()
                .items_center()
                .rounded_md()
                .bg(bg)
                .border_1()
                .border_color(border)
                .child(Icon::new(icon).xsmall().text_color(fg))
                .child(div().text_xs().text_color(fg).child(message.clone()))
                .into_any_element()
        }

        TimelineEntryKind::SubagentSpawn {
            name,
            harness,
            status,
            ..
        } => {
            let status_color = match status {
                amazme_core::SubagentStatus::Running => p.streaming,
                amazme_core::SubagentStatus::Completed => p.success_fg,
                amazme_core::SubagentStatus::Failed => p.danger_fg,
                amazme_core::SubagentStatus::Cancelled => p.fg_muted,
            };
            h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .items_center()
                .justify_between()
                .rounded_md()
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(7.)).rounded_full().bg(status_color))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg)
                                .child(format!("{} · {name}", t.conv_subagent_prefix)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.fg_muted)
                                .child(harness_short_label(harness)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(status_color)
                        .child(subagent_status_label(*status, t)),
                )
                .into_any_element()
        }
    }
}

fn render_tool_call_card(
    idx: usize,
    tc: &ToolCallState,
    props: &ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let expanded = props.expanded_tools.contains(&tc.call_id);
    let sandbox_expanded = props.expanded_sandboxes.contains(&tc.call_id);
    let call_id_toggle = tc.call_id.clone();
    let call_id_sandbox = tc.call_id.clone();
    let on_toggle = Rc::clone(&handlers.on_toggle_tool);
    let on_toggle_sandbox = Rc::clone(&handlers.on_toggle_sandbox);
    let on_copy = Rc::clone(&handlers.on_copy_text);

    let (status_label, status_fg) = match tc.status {
        ToolCallStatus::Pending => (t.conv_tool_pending, p.fg_muted),
        ToolCallStatus::Running => (t.conv_tool_running, p.streaming),
        ToolCallStatus::AwaitingApproval => (t.conv_tool_approval, p.approval_fg),
        ToolCallStatus::Completed => (t.conv_tool_done, p.success_fg),
        ToolCallStatus::Failed => (t.conv_tool_failed, p.danger_fg),
        ToolCallStatus::Cancelled => (t.conv_tool_cancelled, p.fg_muted),
    };

    let param_summary = tc
        .title
        .clone()
        .or_else(|| summarize_tool_input(&tc.raw_input));
    let duration_label = tc.duration_ms.map(|ms| {
        if ms >= 1000 {
            format!("{:.1}s", ms as f64 / 1000.0)
        } else {
            format!("{ms}ms")
        }
    });

    let raw_input_pretty =
        if tc.raw_input.is_null() || tc.raw_input.as_object().is_some_and(|m| m.is_empty()) {
            None
        } else {
            serde_json::to_string_pretty(&tc.raw_input).ok()
        };
    let output_text = tc
        .output_full
        .as_deref()
        .or(tc.output_preview.as_deref())
        .map(str::to_owned);

    v_flex()
        .w_full()
        .rounded_lg()
        .bg(p.card_bg)
        .border_1()
        .border_color(if tc.is_error {
            p.danger_border
        } else {
            p.border
        })
        .overflow_hidden()
        .child(
            // Tool header row
            h_flex()
                .id(("tool-card-hdr", idx))
                .cursor_pointer()
                .px_3()
                .py_2()
                .items_center()
                .justify_between()
                .gap_2()
                .hover(|s| s.bg(p.card_hover_bg))
                .on_click(move |_, window, cx| {
                    on_toggle(call_id_toggle.clone(), window, cx);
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
                            Icon::new(tool_icon(tc.kind))
                                .xsmall()
                                .text_color(p.fg_secondary),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg)
                                .child(tc.name.clone()),
                        )
                        .when_some(param_summary, |hdr, summary| {
                            hdr.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_xs()
                                    .text_color(p.fg_muted)
                                    .child(summary),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .when_some(tc.sandbox.clone(), |hdr, sb| {
                            hdr.child(render_sandbox_pill(
                                idx,
                                &sb,
                                props.locale,
                                p,
                                call_id_sandbox.clone(),
                                Rc::clone(&on_toggle_sandbox),
                            ))
                        })
                        .when_some(duration_label, |hdr, dur| {
                            hdr.child(div().text_xs().text_color(p.fg_muted).child(dur))
                        })
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(div().size(px(6.)).rounded_full().bg(status_fg))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(status_fg)
                                        .child(status_label),
                                ),
                        ),
                ),
        )
        .when_some(
            tc.sandbox.as_ref().filter(|_| sandbox_expanded),
            |card, sb| card.child(render_sandbox_audit_details(sb, props.locale, p)),
        )
        .when(expanded, |card| {
            let copy_cb_in = Rc::clone(&on_copy);
            let copy_cb_out = Rc::clone(&on_copy);
            card.when_some(raw_input_pretty, |c, inp| {
                let copy_val = inp.clone();
                c.child(
                    v_flex()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .bg(p.code_bg)
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.fg_muted)
                                        .child(t.conv_tool_input_label),
                                )
                                .child(
                                    Button::new(("tool-copy-in", idx))
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::Copy))
                                        .label(t.common_copy)
                                        .on_click(move |_, window, cx| {
                                            copy_cb_in(copy_val.clone(), window, cx);
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id(("tool-in-scroll", idx))
                                .max_h(px(160.))
                                .overflow_y_scrollbar()
                                .font_family(MONO_FONT_FAMILY)
                                .text_xs()
                                .text_color(p.fg_secondary)
                                .child(truncate_chars(&inp, 3000)),
                        ),
                )
            })
            .when_some(output_text, |c, out| {
                let copy_val = out.clone();
                c.child(
                    v_flex()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .bg(p.code_bg)
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.fg_muted)
                                        .child(t.conv_tool_output_label),
                                )
                                .child(
                                    Button::new(("tool-copy-out", idx))
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::Copy))
                                        .label(t.common_copy)
                                        .on_click(move |_, window, cx| {
                                            copy_cb_out(copy_val.clone(), window, cx);
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id(("tool-out-scroll", idx))
                                .max_h(px(300.))
                                .overflow_y_scrollbar()
                                .font_family(MONO_FONT_FAMILY)
                                .text_xs()
                                .text_color(if tc.is_error {
                                    p.danger_fg
                                } else {
                                    p.fg_secondary
                                })
                                .child(truncate_chars(&out, 4000)),
                        ),
                )
            })
        })
        .when_some(tc.diff.as_ref(), |card, diff| {
            card.child(div().border_t_1().border_color(p.border_subtle).child(
                render_inline_diff_card(
                    idx + 10_000,
                    diff,
                    props.locale,
                    p,
                    &handlers.on_open_diff_file,
                ),
            ))
        })
}

fn render_sandbox_pill(
    idx: usize,
    sandbox: &SandboxAuditInfo,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    call_id: String,
    on_toggle: UiArgCallback<String>,
) -> impl IntoElement {
    let t = strings(locale);
    let has_blocked = !sandbox.blocked_paths.is_empty();
    let (bg, fg, border) = if has_blocked {
        (p.approval_bg, p.approval_fg, p.approval_border)
    } else if sandbox.enforcement == SandboxEnforcement::None {
        (p.selected_bg, p.fg_muted, p.border)
    } else {
        (p.sandbox_bg, p.sandbox_fg, p.sandbox_border)
    };

    let label = if has_blocked {
        format!(
            "{} · {}",
            sandbox_label(sandbox.enforcement, t),
            sandbox.blocked_paths.len()
        )
    } else {
        sandbox_label(sandbox.enforcement, t).to_owned()
    };

    h_flex()
        .id(("tool-sandbox-pill", idx))
        .cursor_pointer()
        .items_center()
        .gap_1()
        .px_1p5()
        .py(px(1.))
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_toggle(call_id.clone(), window, cx);
        })
        .child(
            Icon::new(if has_blocked {
                IconName::TriangleAlert
            } else {
                IconName::CircleCheck
            })
            .xsmall()
            .text_color(fg),
        )
        .child(label)
}

fn render_sandbox_audit_details(
    sandbox: &SandboxAuditInfo,
    locale: ResolvedLocale,
    p: &CockpitPalette,
) -> impl IntoElement {
    let t = strings(locale);
    v_flex()
        .px_3()
        .py_2()
        .gap_1()
        .bg(p.sandbox_bg)
        .border_t_1()
        .border_color(p.sandbox_border)
        .text_xs()
        .when_some(sandbox.summary.clone(), |el, summary| {
            el.child(div().text_color(p.fg).child(summary))
        })
        .when(!sandbox.writable_roots.is_empty(), |el| {
            el.child(
                div()
                    .text_color(p.sandbox_fg)
                    .font_family(MONO_FONT_FAMILY)
                    .child(format!(
                        "{}: {}",
                        t.conv_sandbox_writable,
                        sandbox.writable_roots.join(", ")
                    )),
            )
        })
        .when(!sandbox.blocked_paths.is_empty(), |el| {
            el.child(
                div()
                    .text_color(p.approval_fg)
                    .font_family(MONO_FONT_FAMILY)
                    .child(format!(
                        "{}: {}",
                        t.conv_sandbox_blocked,
                        sandbox.blocked_paths.join(", ")
                    )),
            )
        })
}

fn render_inline_diff_card(
    idx: usize,
    diff: &DiffFile,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    on_open_diff_file: &UiArgCallback<String>,
) -> impl IntoElement {
    let t = strings(locale);
    let path_for_click = diff.path.clone();
    let on_open = Rc::clone(on_open_diff_file);
    let preview_lines: Vec<(DiffLineKind, String)> = diff
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .take(MAX_INLINE_DIFF_LINES)
        .map(|line| (line.kind, line.content.clone()))
        .collect();
    let total_lines: usize = diff.hunks.iter().map(|h| h.lines.len()).sum();

    v_flex()
        .w_full()
        .bg(p.code_bg)
        .child(
            h_flex()
                .px_3()
                .py_1p5()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_xs()
                                .text_color(p.fg)
                                .child(diff.path.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.diff_add_fg)
                                .child(format!("+{}", diff.additions)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.diff_del_fg)
                                .child(format!("-{}", diff.deletions)),
                        ),
                )
                .child(
                    Button::new(("inline-diff-open", idx))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::ExternalLink))
                        .label(t.conv_inspect_diff)
                        .on_click(move |_, window, cx| {
                            on_open(path_for_click.clone(), window, cx);
                        }),
                ),
        )
        .child(
            v_flex()
                .py_1()
                .font_family(MONO_FONT_FAMILY)
                .text_xs()
                .children(preview_lines.into_iter().map(|(kind, content)| {
                    let (bg, fg, prefix) = match kind {
                        DiffLineKind::Added => (p.diff_add_bg, p.diff_add_fg, "+"),
                        DiffLineKind::Removed => (p.diff_del_bg, p.diff_del_fg, "-"),
                        DiffLineKind::Context => (transparent_black(), p.fg_secondary, " "),
                    };
                    div()
                        .px_3()
                        .py(px(1.))
                        .bg(bg)
                        .text_color(fg)
                        .truncate()
                        .child(format!("{prefix} {content}"))
                }))
                .when(total_lines > MAX_INLINE_DIFF_LINES, |el| {
                    el.child(div().px_3().py_1().text_xs().text_color(p.fg_muted).child(
                        format_more_diff_lines(total_lines - MAX_INLINE_DIFF_LINES, locale),
                    ))
                }),
        )
}

fn render_inline_approval_card(
    idx: usize,
    req: &ApprovalRequest,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    on_open_approvals: &UiCallback,
) -> impl IntoElement {
    let t = strings(locale);
    let on_open = Rc::clone(on_open_approvals);

    let (bg, fg, border, icon, resolution_badge) = match &req.resolution {
        None => (
            p.approval_bg,
            p.approval_fg,
            p.approval_border,
            IconName::Inbox,
            None,
        ),
        Some(ApprovalOutcome::ApproveOnce) => (
            p.success_bg,
            p.success_fg,
            p.sandbox_border,
            IconName::CircleCheck,
            Some(t.approval_resolved_approved.to_owned()),
        ),
        Some(ApprovalOutcome::ApproveSession) => (
            p.success_bg,
            p.success_fg,
            p.sandbox_border,
            IconName::CircleCheck,
            Some(t.approval_resolved_approved_always.to_owned()),
        ),
        Some(ApprovalOutcome::Select { value }) => (
            p.success_bg,
            p.success_fg,
            p.sandbox_border,
            IconName::CircleCheck,
            Some(value.clone()),
        ),
        Some(ApprovalOutcome::Input { .. }) => (
            p.success_bg,
            p.success_fg,
            p.sandbox_border,
            IconName::CircleCheck,
            Some(t.approval_resolved_replied.to_owned()),
        ),
        Some(ApprovalOutcome::Deny { .. }) => (
            p.card_bg,
            p.fg_muted,
            p.border,
            IconName::Close,
            Some(t.approval_resolved_denied.to_owned()),
        ),
        Some(ApprovalOutcome::Cancel) => (
            p.card_bg,
            p.fg_muted,
            p.border,
            IconName::Close,
            Some(t.approval_resolved_cancelled.to_owned()),
        ),
    };

    h_flex()
        .w_full()
        .px_3()
        .py_2()
        .items_center()
        .justify_between()
        .gap_2()
        .rounded_lg()
        .bg(bg)
        .border_1()
        .border_color(border)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(Icon::new(icon).xsmall().text_color(fg))
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(req.title.clone()),
                        )
                        .when_some(req.command_or_path.clone(), |col, cmd| {
                            col.child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_xs()
                                    .text_color(p.fg_secondary)
                                    .truncate()
                                    .child(cmd),
                            )
                        }),
                ),
        )
        .child(if let Some(badge) = resolution_badge {
            div()
                .px_2()
                .py(px(2.))
                .rounded_full()
                .bg(p.card_bg)
                .border_1()
                .border_color(border)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .child(badge)
                .into_any_element()
        } else {
            Button::new(("inline-approval-jump", idx))
                .warning()
                .xsmall()
                .label(t.approval_review_in_inbox)
                .on_click(move |_, window, cx| {
                    on_open(window, cx);
                })
                .into_any_element()
        })
}

#[cfg(test)]
mod tests {
    use super::{
        ErrorCtaAction, TimelineRenderItem, classify_error_cta, group_timeline_entries,
        should_render_timeline_entry, summarize_tool_input,
    };
    use amazme_core::{
        SessionErrorBanner, SessionId, TimelineEntry, TimelineEntryKind, ToolCallState,
        ToolCallStatus, ToolKind,
    };
    use chrono::Utc;
    use serde_json::json;

    fn make_tool(
        id: &str,
        kind: ToolKind,
        status: ToolCallStatus,
        is_error: bool,
    ) -> TimelineEntry {
        TimelineEntry {
            id: id.to_owned(),
            session_id: SessionId::new("s1"),
            parent_id: None,
            timestamp: Utc::now(),
            kind: TimelineEntryKind::ToolCall(ToolCallState {
                call_id: id.to_owned(),
                name: format!("{kind:?}"),
                kind,
                status,
                title: None,
                raw_input: json!({}),
                output_preview: None,
                output_full: None,
                is_error,
                started_at: Utc::now(),
                finished_at: Some(Utc::now()),
                duration_ms: Some(12),
                diff: None,
                sandbox: None,
            }),
        }
    }

    #[test]
    fn readonly_tool_grouping_collapses_consecutive_reads_and_searches() {
        let entries = [
            make_tool("t1", ToolKind::Read, ToolCallStatus::Completed, false),
            make_tool("t2", ToolKind::Read, ToolCallStatus::Completed, false),
            make_tool("t3", ToolKind::Search, ToolCallStatus::Completed, false),
            make_tool("t4", ToolKind::Edit, ToolCallStatus::Completed, false),
            make_tool("t5", ToolKind::Read, ToolCallStatus::Completed, false),
            make_tool("t6", ToolKind::Read, ToolCallStatus::Failed, true),
        ];
        let indexed: Vec<(usize, &TimelineEntry)> = entries.iter().enumerate().collect();
        let grouped = group_timeline_entries(&indexed);
        assert_eq!(grouped.len(), 4);
        match &grouped[0] {
            TimelineRenderItem::ReadOnlyGroup {
                read_count,
                search_count,
                entries,
                ..
            } => {
                assert_eq!(*read_count, 2);
                assert_eq!(*search_count, 1);
                assert_eq!(entries.len(), 3);
            }
            _ => panic!("expected ReadOnlyGroup for first 3 read/search tools"),
        }
        assert!(matches!(grouped[1], TimelineRenderItem::Single(3, _)));
        assert!(matches!(grouped[2], TimelineRenderItem::Single(4, _)));
        assert!(matches!(grouped[3], TimelineRenderItem::Single(5, _)));
    }

    #[test]
    fn error_cta_classifier_detects_auth_rate_context_and_harness_errors() {
        let make_err = |code: &str, msg: &str| SessionErrorBanner {
            code: code.to_owned(),
            message: msg.to_owned(),
            recoverable: true,
            timestamp: Utc::now(),
        };
        assert_eq!(
            classify_error_cta(&make_err("401", "Invalid API key")),
            Some(ErrorCtaAction::OpenProviderSettings)
        );
        assert_eq!(
            classify_error_cta(&make_err("429", "Rate limit exceeded")),
            Some(ErrorCtaAction::OpenModelPicker)
        );
        assert_eq!(
            classify_error_cta(&make_err("context_length", "Token limit reached")),
            Some(ErrorCtaAction::CompactSession)
        );
        assert_eq!(
            classify_error_cta(&make_err("spawn_failed", "pi binary not found")),
            Some(ErrorCtaAction::OpenHarnessSettings)
        );
    }

    #[test]
    fn summarize_tool_input_prefers_command_or_path() {
        assert_eq!(
            summarize_tool_input(&json!({"command": "cargo test -p amazme-ui\necho ok"}))
                .as_deref(),
            Some("cargo test -p amazme-ui")
        );
        assert_eq!(
            summarize_tool_input(&json!({"path": "crates/amazme-ui/src/theme.rs"})).as_deref(),
            Some("crates/amazme-ui/src/theme.rs")
        );
        assert_eq!(summarize_tool_input(&json!({})), None);
    }

    #[test]
    fn skips_finalized_empty_assistant_message_shells() {
        let make_msg = |text: &str, thinking: Option<&str>, is_streaming: bool| TimelineEntry {
            id: "a1".to_owned(),
            session_id: SessionId::new("s1"),
            parent_id: None,
            timestamp: Utc::now(),
            kind: TimelineEntryKind::AssistantMessage {
                text: text.to_owned(),
                thinking: thinking.map(ToOwned::to_owned),
                is_streaming,
                model_id: Some("claude".to_owned()),
                usage: None,
            },
        };

        assert!(!should_render_timeline_entry(&make_msg("", None, false)));
        assert!(!should_render_timeline_entry(&make_msg(
            "",
            Some(""),
            false
        )));
        assert!(should_render_timeline_entry(&make_msg("", None, true)));
        assert!(should_render_timeline_entry(&make_msg("hi", None, false)));
        assert!(should_render_timeline_entry(&make_msg(
            "",
            Some("thought"),
            false
        )));
    }
}
