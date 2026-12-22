//! Conversation timeline, product-grade empty-state onboarding, turn-level tool activity grouping,
//! optimistic sending/waiting feedback, floating scroll navigation, resolution-synced inline
//! approval cards, hover message actions, and actionable error banners.

use std::collections::HashSet;
use std::rc::Rc;

use amazme_core::{
    ApprovalOutcome, ApprovalRequest, DiffFile, DiffLineKind, DiscoveredHarness,
    HarnessCapabilities, HarnessKind, HarnessProtocol, HistoricalSessionEntry, NoticeLevel,
    PromptMode, ProviderSummary, ResolvedLocale, SandboxAuditInfo, SandboxEnforcement,
    SessionErrorBanner, SessionId, SessionState, SessionStatus, TimelineEntry, TimelineEntryKind,
    ToolCallState, ToolCallStatus, ToolKind,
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
    LocaleTable, format_char_count, format_more_diff_lines, strings, subagent_status_label,
};
use crate::theme::{
    CockpitPalette, FONT_SIZE_BODY, FONT_SIZE_CODE, FONT_SIZE_HEADING, FONT_SIZE_META,
    FONT_SIZE_TITLE, FONT_SIZE_UI, MONO_FONT_FAMILY, harness_badge_colors, harness_short_label,
    shortcut_mod,
};
use crate::timeline_grouping::{
    TimelineGroupItem, TurnActivityGroup, format_turn_activity_summary, group_turn_activities,
    humanize_tool_action,
};

const MAX_INLINE_DIFF_LINES: usize = 14;

/// Smart one-click remediation CTA classified from a [`SessionErrorBanner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCtaAction {
    RestoreFailedDraft,
    OpenProviderSettings,
    OpenModelPicker,
    CompactSession,
    OpenHarnessSettings,
}

/// Classify a session error banner into an actionable next-step CTA when recognizable.
pub fn classify_error_cta(banner: &SessionErrorBanner) -> Option<ErrorCtaAction> {
    if banner.code == "prompt_send_failed_saved" {
        return Some(ErrorCtaAction::RestoreFailedDraft);
    }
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

/// Bilingual inline copy helper local to the Conversation module.
fn loc(locale: ResolvedLocale, zh: &'static str, en: &'static str) -> &'static str {
    match locale {
        ResolvedLocale::ZhCn => zh,
        ResolvedLocale::EnUs => en,
    }
}

/// Return `true` when the active session is waiting for the model to begin producing visible prose
/// (e.g. right after optimistic send, between tool calls, or before the first assistant token).
pub fn should_show_waiting_card(session: &SessionState) -> bool {
    if session.summary.status != SessionStatus::Streaming {
        return false;
    }
    let last_visible = session
        .entries
        .iter()
        .rev()
        .find(|entry| should_render_timeline_entry(entry));
    !matches!(
        last_visible.map(|entry| &entry.kind),
        Some(TimelineEntryKind::AssistantMessage {
            text,
            is_streaming: true,
            ..
        }) if !text.trim().is_empty()
    )
}

/// Collect direct-child indices of all [`TimelineEntryKind::UserMessage`] items in the grouped
/// timeline so floating Prev/Next navigation aligns 1:1 with `ScrollHandle::scroll_to_top_of_item`.
pub fn collect_user_timeline_item_indices(entries: &[TimelineEntry]) -> Vec<usize> {
    let visible: Vec<(usize, &TimelineEntry)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| should_render_timeline_entry(entry))
        .collect();
    group_turn_activities(&visible)
        .into_iter()
        .enumerate()
        .filter_map(|(item_idx, item)| match item {
            TimelineGroupItem::Single(_, entry)
                if matches!(entry.kind, TimelineEntryKind::UserMessage { .. }) =>
            {
                Some(item_idx)
            }
            _ => None,
        })
        .collect()
}

/// Compute the target direct-child item index when jumping to the previous (`delta < 0`) or next
/// (`delta > 0`) user message relative to `current_top_item`.
pub fn next_user_message_item_index(
    user_indices: &[usize],
    current_top_item: usize,
    delta: isize,
) -> Option<usize> {
    if user_indices.is_empty() {
        return None;
    }
    if delta < 0 {
        user_indices
            .iter()
            .rev()
            .copied()
            .find(|&idx| idx < current_top_item)
            .or_else(|| user_indices.first().copied())
    } else {
        user_indices
            .iter()
            .copied()
            .find(|&idx| idx > current_top_item)
            .or_else(|| user_indices.last().copied())
    }
}

/// Props rendered by [`render_conversation`].
pub struct ConversationProps<'a> {
    pub locale: ResolvedLocale,
    pub session: Option<&'a SessionState>,
    pub active_capabilities: HarnessCapabilities,
    pub has_workspace: bool,
    pub selected_new_harness: &'a HarnessKind,
    pub discovered_harnesses: &'a [DiscoveredHarness],
    pub providers: &'a [ProviderSummary],
    pub creating_session_harness: Option<&'a HarnessKind>,
    pub creation_error: Option<&'a (HarnessKind, String)>,
    pub resuming_session: Option<(&'a SessionId, &'a str)>,
    pub resume_error: Option<&'a (HistoricalSessionEntry, String)>,
    pub is_near_bottom: bool,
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
    pub on_abort_session: UiCallback,
    pub on_retry_resume_session: UiArgCallback<HistoricalSessionEntry>,
    pub on_cancel_lifecycle: UiCallback,
    pub on_dismiss_lifecycle_error: UiCallback,
    pub on_jump_user_message: UiArgCallback<isize>,
    pub on_scroll_to_bottom: UiCallback,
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
    let resuming_title = props.resuming_session.map(|(_, title)| title.to_owned());
    let resume_error = props.resume_error.cloned();

    let visible_entries: Vec<(usize, &TimelineEntry)> = session
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| should_render_timeline_entry(entry))
        .collect();
    let show_waiting = should_show_waiting_card(session);
    let user_msg_count = visible_entries
        .iter()
        .filter(|(_, entry)| matches!(entry.kind, TimelineEntryKind::UserMessage { .. }))
        .count();
    let show_floating_nav =
        !visible_entries.is_empty() && (user_msg_count >= 2 || !props.is_near_bottom);

    let on_jump_prev = Rc::clone(&handlers.on_jump_user_message);
    let on_jump_next = Rc::clone(&handlers.on_jump_user_message);
    let on_scroll_bottom = Rc::clone(&handlers.on_scroll_to_bottom);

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
                                    .small()
                                    .text_color(p.danger_fg),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(FONT_SIZE_UI))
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
                                    ErrorCtaAction::RestoreFailedDraft => {
                                        loc(props.locale, "恢复草稿", "Restore draft")
                                    }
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
                                        .small()
                                        .compact()
                                        .label(label)
                                        .on_click(move |_, window, cx| {
                                            on_cta(action, window, cx);
                                        }),
                                )
                            })
                            .child(
                                Button::new("error-banner-dismiss")
                                    .ghost()
                                    .small()
                                    .compact()
                                    .icon(Icon::new(IconName::Close))
                                    .on_click(move |_, window, cx| {
                                        on_dismiss(window, cx);
                                    }),
                            ),
                    ),
            )
        })
        .when_some(resuming_title, |this, title| {
            let label = match props.locale {
                ResolvedLocale::ZhCn => {
                    if title.trim().is_empty() {
                        "正在加载历史会话…".to_owned()
                    } else {
                        format!("正在加载历史会话「{title}」…")
                    }
                }
                ResolvedLocale::EnUs => {
                    if title.trim().is_empty() {
                        "Loading historical session…".to_owned()
                    } else {
                        format!("Loading historical session \"{title}\"…")
                    }
                }
            };
            this.child(
                h_flex()
                    .px_4()
                    .py_2()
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
                            .text_size(px(FONT_SIZE_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.accent)
                            .child(label),
                    ),
            )
        })
        .when_some(resume_error, |this, (entry, msg)| {
            let on_retry = Rc::clone(&handlers.on_retry_resume_session);
            let on_dismiss = Rc::clone(&handlers.on_dismiss_lifecycle_error);
            let header = match props.locale {
                ResolvedLocale::ZhCn => format!("历史会话恢复失败（{}）：{msg}", entry.title),
                ResolvedLocale::EnUs => {
                    format!("Failed to resume session ({}): {msg}", entry.title)
                }
            };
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
                                    .truncate()
                                    .text_size(px(FONT_SIZE_UI))
                                    .text_color(p.danger_fg)
                                    .child(header),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .child(
                                Button::new("conv-resume-err-retry")
                                    .secondary()
                                    .xsmall()
                                    .compact()
                                    .icon(Icon::new(IconName::RotateCw))
                                    .label(t.common_retry)
                                    .on_click(move |_, window, cx| {
                                        on_retry(entry.clone(), window, cx);
                                    }),
                            )
                            .child(
                                Button::new("conv-resume-err-dismiss")
                                    .ghost()
                                    .xsmall()
                                    .compact()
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
                    .py_2()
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
                            .text_size(px(FONT_SIZE_UI))
                            .text_color(p.accent)
                            .child(t.conv_compacting),
                    ),
            )
        })
        .child(
            // Outer relative wrapper pins scrollbar + floating navigation bar to the viewport
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child({
                    if visible_entries.is_empty() && !show_waiting {
                        div()
                            .id("conversation-timeline-scroll")
                            .size_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .overflow_y_scroll()
                            .track_scroll(props.scroll_handle)
                            .child(render_empty_session_hint(session, props.locale, p))
                            .into_any_element()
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

                        let grouped = group_turn_activities(&visible_entries);
                        let children: Vec<AnyElement> = grouped
                            .into_iter()
                            .enumerate()
                            .map(|(g_idx, item)| {
                                let inner = match item {
                                    TimelineGroupItem::Single(idx, entry) => {
                                        let retry_src =
                                            preceding_user_text.get(idx).cloned().flatten();
                                        render_timeline_entry(
                                            idx, entry, retry_src, &props, p, &handlers,
                                        )
                                    }
                                    TimelineGroupItem::ActivityGroup(group) => {
                                        render_turn_activity_group(
                                            g_idx, group, &props, p, &handlers,
                                        )
                                        .into_any_element()
                                    }
                                };
                                // Direct child of the `.track_scroll` container so `scroll_to_top_of_item(g_idx)` aligns 1:1
                                div()
                                    .w_full()
                                    .max_w(px(860.))
                                    .flex_shrink_0()
                                    .child(inner)
                                    .into_any_element()
                            })
                            .collect();

                        div()
                            .id("conversation-timeline-scroll")
                            .size_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .px_5()
                            .pt_4()
                            .pb_12()
                            .gap_3()
                            .overflow_y_scroll()
                            .track_scroll(props.scroll_handle)
                            .children(children)
                            .when(show_waiting, |el| {
                                el.child(
                                    div().w_full().max_w(px(860.)).flex_shrink_0().child(
                                        render_waiting_response_card(session, props.locale, p),
                                    ),
                                )
                            })
                            .into_any_element()
                    }
                })
                .vertical_scrollbar(props.scroll_handle)
                .when(show_floating_nav, |viewport| {
                    let prev_tip = loc(props.locale, "上一条用户消息", "Previous user message");
                    let next_tip = loc(props.locale, "下一条用户消息", "Next user message");
                    let bottom_tip =
                        loc(props.locale, "回到底部 / 最新", "Jump to bottom / latest");
                    let bottom_label = loc(props.locale, "回到底部", "Latest");
                    let highlight_bottom = !props.is_near_bottom;

                    viewport.child(
                        h_flex()
                            .absolute()
                            .right_4()
                            .bottom_3()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .py_1()
                            .rounded_full()
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(if highlight_bottom {
                                p.accent_border
                            } else {
                                p.border_strong
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .when(user_msg_count >= 2, |bar| {
                                bar.child(
                                    Button::new("conv-nav-prev-user")
                                        .ghost()
                                        .xsmall()
                                        .compact()
                                        .icon(Icon::new(IconName::ChevronUp))
                                        .tooltip(prev_tip)
                                        .on_click(move |_, window, cx| {
                                            on_jump_prev(-1, window, cx);
                                        }),
                                )
                                .child(
                                    Button::new("conv-nav-next-user")
                                        .ghost()
                                        .xsmall()
                                        .compact()
                                        .icon(Icon::new(IconName::ChevronDown))
                                        .tooltip(next_tip)
                                        .on_click(move |_, window, cx| {
                                            on_jump_next(1, window, cx);
                                        }),
                                )
                                .child(div().w(px(1.)).h(px(14.)).bg(p.border))
                            })
                            .child({
                                let btn = Button::new("conv-nav-bottom")
                                    .xsmall()
                                    .compact()
                                    .icon(Icon::new(IconName::ArrowDown))
                                    .tooltip(bottom_tip)
                                    .when(highlight_bottom, |b| b.label(bottom_label))
                                    .on_click(move |_, window, cx| {
                                        on_scroll_bottom(window, cx);
                                    });
                                if highlight_bottom {
                                    btn.secondary()
                                } else {
                                    btn.ghost()
                                }
                            }),
                    )
                }),
        )
        .into_any_element()
}

fn render_waiting_response_card(
    session: &SessionState,
    locale: ResolvedLocale,
    p: &CockpitPalette,
) -> impl IntoElement {
    let model_caption = session
        .summary
        .model_id
        .clone()
        .unwrap_or_else(|| harness_short_label(&session.summary.harness));

    h_flex()
        .w_full()
        .px_3p5()
        .py_2p5()
        .items_center()
        .gap_3()
        .rounded_lg()
        .bg(p.card_bg)
        .border_1()
        .border_color(p.accent_border)
        .child(
            div()
                .size(px(28.))
                .rounded_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.streaming_soft)
                .child(
                    Icon::new(IconName::LoaderCircle)
                        .small()
                        .text_color(p.streaming),
                ),
        )
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .gap_0p5()
                .child(
                    div()
                        .text_size(px(FONT_SIZE_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(loc(
                            locale,
                            "正在思考并等待响应…",
                            "Thinking and waiting for response…",
                        )),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(FONT_SIZE_META))
                        .text_color(p.fg_secondary)
                        .child(match locale {
                            ResolvedLocale::ZhCn => {
                                format!("{model_caption} · 可在右下角点击停止或按 Esc 中断")
                            }
                            ResolvedLocale::EnUs => {
                                format!(
                                    "{model_caption} · Click Stop at bottom-right or press Esc to interrupt"
                                )
                            }
                        }),
                ),
        )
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
    let is_lifecycle_busy =
        props.creating_session_harness.is_some() || props.resuming_session.is_some();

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

    div()
        .id("empty-cockpit-scroll")
        .size_full()
        .bg(p.canvas_bg)
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .min_h_full()
                .items_center()
                .justify_end()
                .px_6()
                .pt_6()
                .pb_4()
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(720.))
                        .gap_3p5()
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_TITLE + 4.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.fg)
                                .child(t.conv_welcome_title),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_BODY))
                                .text_color(p.fg_secondary)
                                .child(t.conv_welcome_subtitle),
                        )
                        .when(props.has_workspace, |hdr| {
                            hdr.child(
                                h_flex()
                                    .pt_1()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(p.success_bg)
                                            .text_size(px(FONT_SIZE_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.success_fg)
                                            .child(
                                                Icon::new(IconName::FolderOpen)
                                                    .xsmall()
                                                    .text_color(p.success_fg),
                                            )
                                            .child(loc(
                                                props.locale,
                                                "工作区已就绪",
                                                "Workspace ready",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.fg_secondary)
                                            .child(loc(
                                                props.locale,
                                                "点击下方引擎卡片直接开始，或在底部输入框输入任务",
                                                "Click an engine card below or start typing in the composer",
                                            )),
                                    ),
                            )
                        }),
                )
                .when_some(props.creating_session_harness, |col, kind| {
                    let h_name = harness_short_label(kind);
                    let on_cancel = Rc::clone(&handlers.on_cancel_lifecycle);
                    col.child(
                        h_flex()
                            .p_3()
                            .gap_2p5()
                            .items_center()
                            .justify_between()
                            .rounded_lg()
                            .bg(p.accent_soft)
                            .border_1()
                            .border_color(p.accent_border)
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2p5()
                                    .child(
                                        Icon::new(IconName::LoaderCircle)
                                            .small()
                                            .text_color(p.accent),
                                    )
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.fg)
                                                    .child(match props.locale {
                                                        ResolvedLocale::ZhCn => {
                                                            format!("正在启动 {h_name} 会话…")
                                                        }
                                                        ResolvedLocale::EnUs => {
                                                            format!("Starting {h_name} session…")
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(p.fg_secondary)
                                                    .child(loc(
                                                        props.locale,
                                                        "正在初始化后端运行时与模型连接（不会重复启动，首次冷启动可能需要数秒）",
                                                        "Initializing harness runtime and model connection (won't duplicate; first cold start may take a few seconds)",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("welcome-cancel-create")
                                    .secondary()
                                    .small()
                                    .icon(Icon::new(IconName::Close))
                                    .label(loc(props.locale, "取消等待", "Cancel"))
                                    .on_click(move |_, window, cx| {
                                        on_cancel(window, cx);
                                    }),
                            ),
                    )
                })
                .when_some(props.resuming_session, |col, (_, title)| {
                    let on_cancel = Rc::clone(&handlers.on_cancel_lifecycle);
                    col.child(
                        h_flex()
                            .p_3()
                            .gap_2p5()
                            .items_center()
                            .justify_between()
                            .rounded_lg()
                            .bg(p.accent_soft)
                            .border_1()
                            .border_color(p.accent_border)
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2p5()
                                    .child(
                                        Icon::new(IconName::LoaderCircle)
                                            .small()
                                            .text_color(p.accent),
                                    )
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.fg)
                                                    .child(match props.locale {
                                                        ResolvedLocale::ZhCn => {
                                                            format!("正在恢复历史会话「{title}」…")
                                                        }
                                                        ResolvedLocale::EnUs => {
                                                            format!(
                                                                "Resuming historical session \"{title}\"…"
                                                            )
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(p.fg_secondary)
                                                    .child(loc(
                                                        props.locale,
                                                        "正在重建对话上下文与分支记录",
                                                        "Restoring conversation history and context",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("welcome-cancel-resume")
                                    .secondary()
                                    .small()
                                    .icon(Icon::new(IconName::Close))
                                    .label(loc(props.locale, "取消等待", "Cancel"))
                                    .on_click(move |_, window, cx| {
                                        on_cancel(window, cx);
                                    }),
                            ),
                    )
                })
                .when_some(props.creation_error, |col, (kind, err_msg)| {
                    let retry_kind = kind.clone();
                    let on_retry = Rc::clone(&handlers.on_create_session);
                    let on_dismiss = Rc::clone(&handlers.on_dismiss_lifecycle_error);
                    let h_name = harness_short_label(kind);
                    col.child(
                        v_flex()
                            .p_3p5()
                            .gap_2()
                            .rounded_lg()
                            .bg(p.danger_bg)
                            .border_1()
                            .border_color(p.danger_border)
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                Icon::new(IconName::CircleAlert)
                                                    .small()
                                                    .text_color(p.danger_fg),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.danger_fg)
                                                    .child(match props.locale {
                                                        ResolvedLocale::ZhCn => {
                                                            format!("启动 {h_name} 会话失败")
                                                        }
                                                        ResolvedLocale::EnUs => {
                                                            format!(
                                                                "Failed to start {h_name} session"
                                                            )
                                                        }
                                                    }),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                Button::new("welcome-create-err-retry")
                                                    .secondary()
                                                    .small()
                                                    .compact()
                                                    .icon(Icon::new(IconName::RotateCw))
                                                    .label(t.common_retry)
                                                    .on_click(move |_, window, cx| {
                                                        on_retry(retry_kind.clone(), window, cx);
                                                    }),
                                            )
                                            .child(
                                                Button::new("welcome-create-err-dismiss")
                                                    .ghost()
                                                    .small()
                                                    .compact()
                                                    .icon(Icon::new(IconName::Close))
                                                    .on_click(move |_, window, cx| {
                                                        on_dismiss(window, cx);
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.fg_secondary)
                                    .child(err_msg.clone()),
                            ),
                    )
                })
                .when_some(props.resume_error, |col, (entry, err_msg)| {
                    let retry_entry = entry.clone();
                    let on_retry = Rc::clone(&handlers.on_retry_resume_session);
                    let on_dismiss = Rc::clone(&handlers.on_dismiss_lifecycle_error);
                    col.child(
                        v_flex()
                            .p_3p5()
                            .gap_2()
                            .rounded_lg()
                            .bg(p.danger_bg)
                            .border_1()
                            .border_color(p.danger_border)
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
                                                Icon::new(IconName::CircleAlert)
                                                    .small()
                                                    .text_color(p.danger_fg),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.danger_fg)
                                                    .child(match props.locale {
                                                        ResolvedLocale::ZhCn => {
                                                            format!(
                                                                "恢复历史会话失败 · {}",
                                                                entry.title
                                                            )
                                                        }
                                                        ResolvedLocale::EnUs => {
                                                            format!(
                                                                "Failed to resume session · {}",
                                                                entry.title
                                                            )
                                                        }
                                                    }),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .flex_shrink_0()
                                            .child(
                                                Button::new("welcome-resume-err-retry")
                                                    .secondary()
                                                    .small()
                                                    .compact()
                                                    .icon(Icon::new(IconName::RotateCw))
                                                    .label(t.common_retry)
                                                    .on_click(move |_, window, cx| {
                                                        on_retry(retry_entry.clone(), window, cx);
                                                    }),
                                            )
                                            .child(
                                                Button::new("welcome-resume-err-dismiss")
                                                    .ghost()
                                                    .small()
                                                    .compact()
                                                    .icon(Icon::new(IconName::Close))
                                                    .on_click(move |_, window, cx| {
                                                        on_dismiss(window, cx);
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.fg_secondary)
                                    .child(err_msg.clone()),
                            ),
                    )
                })
                .when(!props.has_workspace, |col| {
                    // Step-1 primary CTA: Open workspace folder (only shown when no workspace is open)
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
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(FONT_SIZE_HEADING))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.fg)
                                            .child(t.conv_open_project_cta),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(FONT_SIZE_UI))
                                            .text_color(p.fg_secondary)
                                            .child(t.conv_open_project_desc),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .id("welcome-open-folder-btn")
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3p5()
                                    .py_2()
                                    .rounded_md()
                                    .bg(p.primary_btn_bg)
                                    .hover(|s| s.bg(p.primary_btn_hover_bg))
                                    .text_size(px(FONT_SIZE_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.primary_btn_fg)
                                    .on_click(move |_, window, cx| {
                                        on_pick_folder(window, cx);
                                    })
                                    .child(
                                        Icon::new(IconName::FolderOpen)
                                            .small()
                                            .text_color(p.primary_btn_fg),
                                    )
                                    .child(t.conv_open_project_cta),
                            ),
                    )
                })
                .when(!any_harness_ready || !any_provider_ready, |col| {
                    col.child(
                        v_flex()
                            .p_3p5()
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
                                            .small()
                                            .text_color(p.approval_fg),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(FONT_SIZE_UI))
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
                                                .text_size(px(FONT_SIZE_UI))
                                                .text_color(p.fg_secondary)
                                                .child(t.conv_setup_no_harness),
                                        )
                                        .child(
                                            Button::new("welcome-setup-harness")
                                                .secondary()
                                                .small()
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
                                                .text_size(px(FONT_SIZE_UI))
                                                .text_color(p.fg_secondary)
                                                .child(t.conv_setup_no_provider),
                                        )
                                        .child(
                                            Button::new("welcome-setup-provider")
                                                .secondary()
                                                .small()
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
                        .gap_3()
                        .children(default_cards.into_iter().enumerate().map(
                            |(idx, (kind, title, desc))| {
                                let detected = discovered.iter().find(|h| h.kind == kind);
                                let available = detected.is_some_and(|h| h.available);
                                let version = detected.and_then(|h| h.version.clone());
                                let is_selected = &kind == props.selected_new_harness;
                                let is_starting_this =
                                    props.creating_session_harness == Some(&kind);
                                let (h_bg, h_fg, h_border) = harness_badge_colors(&kind, p);
                                let short_label = harness_short_label(&kind);
                                let on_create = Rc::clone(&handlers.on_create_session);
                                let ready_label = match version {
                                    Some(v) => format!(
                                        "{} · {v}",
                                        loc(props.locale, "已就绪", "Ready")
                                    ),
                                    None if available => {
                                        loc(props.locale, "已就绪", "Ready").to_owned()
                                    }
                                    None => t.conv_not_installed.to_owned(),
                                };

                                v_flex()
                                    .id(("welcome-harness-card", idx))
                                    .cursor_pointer()
                                    .flex_1()
                                    .p_3p5()
                                    .gap_2()
                                    .rounded_lg()
                                    .bg(if is_starting_this {
                                        p.accent_soft
                                    } else {
                                        p.card_bg
                                    })
                                    .border_1()
                                    .border_color(if is_starting_this {
                                        p.accent
                                    } else if is_selected {
                                        p.border_strong
                                    } else {
                                        p.border
                                    })
                                    .hover(|s| s.bg(p.card_hover_bg).border_color(p.accent))
                                    .when(!is_lifecycle_busy, |card| {
                                        card.on_click(move |_, window, cx| {
                                            on_create(kind.clone(), window, cx);
                                        })
                                    })
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(h_bg)
                                                    .border_1()
                                                    .border_color(h_border)
                                                    .text_size(px(FONT_SIZE_META))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(h_fg)
                                                    .child(short_label),
                                            )
                                            .child(if is_starting_this {
                                                div()
                                                    .px_2()
                                                    .py(px(1.))
                                                    .rounded_full()
                                                    .bg(p.accent_soft)
                                                    .text_size(px(FONT_SIZE_META))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.accent)
                                                    .child(loc(props.locale, "启动中", "Starting"))
                                                    .into_any_element()
                                            } else {
                                                h_flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_size(px(FONT_SIZE_META))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if available {
                                                        p.success_fg
                                                    } else {
                                                        p.fg_muted
                                                    })
                                                    .child(
                                                        div()
                                                            .size(px(6.))
                                                            .rounded_full()
                                                            .bg(if available {
                                                                p.success_fg
                                                            } else {
                                                                p.fg_muted
                                                            }),
                                                    )
                                                    .child(ready_label)
                                                    .into_any_element()
                                            }),
                                    )
                                    .child(
                                        v_flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_HEADING))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.fg)
                                                    .child(title),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .text_color(p.fg_secondary)
                                                    .child(desc),
                                            ),
                                    )
                                    .when(available, |card| {
                                        card.child(
                                            div()
                                                .pt_0p5()
                                                .text_size(px(FONT_SIZE_META))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if is_selected {
                                                    p.accent
                                                } else {
                                                    p.fg_secondary
                                                })
                                                .child(loc(
                                                    props.locale,
                                                    "点击开启对话 →",
                                                    "Start conversation →",
                                                )),
                                        )
                                    })
                            },
                        )),
                )
                .child({
                    let render_keycap = |key: String, caption: &'static str| {
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(2.))
                                    .rounded_sm()
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(p.border_strong)
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.fg)
                                    .child(key),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(p.fg_secondary)
                                    .child(caption),
                            )
                    };

                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap_2()
                        .pt_2p5()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .child(
                            h_flex()
                                .items_center()
                                .flex_wrap()
                                .gap_3()
                                .child(render_keycap(
                                    shortcut_mod("N"),
                                    loc(props.locale, "新建", "New"),
                                ))
                                .child(render_keycap(
                                    shortcut_mod("/"),
                                    loc(props.locale, "模型", "Model"),
                                ))
                                .child(render_keycap(
                                    shortcut_mod(","),
                                    loc(props.locale, "设置", "Settings"),
                                ))
                                .child(render_keycap(
                                    shortcut_mod("J"),
                                    loc(props.locale, "终端", "Terminal"),
                                )),
                        )
                        .child(
                            Button::new("welcome-open-palette")
                                .secondary()
                                .small()
                                .icon(Icon::new(IconName::Search))
                                .label(format!(
                                    "{} ({})",
                                    t.palette_footer_brand,
                                    shortcut_mod("K")
                                ))
                                .on_click(move |_, window, cx| {
                                    on_open_palette(window, cx);
                                }),
                        )
                }),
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
        .gap_2p5()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .bg(h_bg)
                        .border_1()
                        .border_color(h_border)
                        .text_size(px(FONT_SIZE_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(h_fg)
                        .child(harness_short_label(&session.summary.harness)),
                )
                .child(
                    div()
                        .text_size(px(FONT_SIZE_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(session.summary.title.clone()),
                ),
        )
        .child(
            div()
                .text_size(px(FONT_SIZE_BODY))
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

fn render_turn_activity_group(
    g_idx: usize,
    group: TurnActivityGroup<'_>,
    props: &ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> impl IntoElement {
    let expanded = props.expanded_tool_groups.contains(&group.group_id);
    let summary = format_turn_activity_summary(&group.stats, props.locale);
    let prefix = loc(props.locale, "执行过程：", "Activity: ");
    let step_count = group.entries.len();
    let steps_badge = match props.locale {
        ResolvedLocale::ZhCn => format!("{step_count} 步"),
        ResolvedLocale::EnUs => format!("{step_count} steps"),
    };
    let on_toggle = Rc::clone(&handlers.on_toggle_tool_group);
    let gid = group.group_id;

    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            h_flex()
                .id(("turn-activity-group-hdr", g_idx))
                .cursor_pointer()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(p.code_bg)
                .border_1()
                .border_color(if expanded {
                    p.border_strong
                } else {
                    p.border_subtle
                })
                .hover(|s| s.bg(p.card_hover_bg))
                .items_center()
                .justify_between()
                .gap_2()
                .on_click(move |_, window, cx| {
                    on_toggle(gid.clone(), window, cx);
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
                            Icon::new(IconName::Settings2)
                                .xsmall()
                                .text_color(p.fg_muted),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg_secondary)
                                .child(prefix),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(FONT_SIZE_UI))
                                .text_color(p.fg)
                                .child(summary),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_META))
                                .text_color(p.fg_muted)
                                .child(steps_badge),
                        )
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .xsmall()
                                .text_color(p.success_fg),
                        ),
                ),
        )
        .when(expanded, |col| {
            col.child(
                v_flex()
                    .pl_3()
                    .ml_1p5()
                    .border_l_2()
                    .border_color(p.border_subtle)
                    .gap_1p5()
                    .children(group.entries.into_iter().map(|(idx, entry)| {
                        match &entry.kind {
                            TimelineEntryKind::ToolCall(tc) => {
                                render_tool_call_card(idx, tc, props, p, handlers)
                                    .into_any_element()
                            }
                            TimelineEntryKind::AssistantMessage {
                                thinking: Some(thought),
                                ..
                            } => render_thinking_disclosure_card(
                                idx, &entry.id, thought, props, p, handlers,
                            )
                            .into_any_element(),
                            _ => render_timeline_entry(idx, entry, None, props, p, handlers),
                        }
                    })),
            )
        })
}

fn render_thinking_disclosure_card(
    idx: usize,
    entry_id: &str,
    thought: &str,
    props: &ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let thinking_expanded = props.expanded_thinking.contains(entry_id);
    let entry_id_for_toggle = entry_id.to_owned();
    let on_toggle_thinking = Rc::clone(&handlers.on_toggle_thinking);
    let chars = thought.chars().count();
    let thought_owned = thought.to_owned();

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
                    on_toggle_thinking(entry_id_for_toggle.clone(), window, cx);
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
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg_secondary)
                                .child(t.conv_thinking),
                        ),
                )
                .child(
                    div()
                        .text_size(px(FONT_SIZE_META))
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
                    .pt_1p5()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .text_size(px(FONT_SIZE_UI))
                    .line_height(px(20.))
                    .text_color(p.fg_secondary)
                    .child(thought_owned),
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
            let is_pending = entry.id.starts_with("local-pending-");
            let copy_text = text.clone();
            let edit_text = text.clone();
            let fork_id = entry.id.clone();
            let on_copy = Rc::clone(&handlers.on_copy_text);
            let on_edit = Rc::clone(&handlers.on_edit_resend);
            let on_fork = Rc::clone(&handlers.on_fork_entry);
            let user_md_id = ElementId::Name(format!("user-md-{}", entry.id).into());

            // Tier 1: Content-sized user prompt bubble (avoids stretching 1-word prompts across
            // the full 860px column) without heavy outer box borders.
            h_flex()
                .id(("user-msg-card", idx))
                .group("msg-card")
                .w_full()
                .child(
                    v_flex()
                        .min_w(px(220.))
                        .max_w(relative(0.88))
                        .px_4()
                        .py_3()
                        .gap_1p5()
                        .rounded_xl()
                        .bg(p.sidebar_bg)
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_4()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            Icon::new(IconName::User).small().text_color(p.accent),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(FONT_SIZE_UI))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.fg)
                                                .child(t.conv_you),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(FONT_SIZE_META))
                                                .text_color(p.fg_muted)
                                                .child(format!(
                                                    "· {}",
                                                    format_local_time(entry.timestamp)
                                                )),
                                        )
                                        .when(*mode != PromptMode::Normal, |hdr| {
                                            hdr.child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded_sm()
                                                    .bg(p.accent_soft)
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(p.accent)
                                                    .child(match mode {
                                                        PromptMode::Steer => t.composer_steer,
                                                        PromptMode::FollowUp => {
                                                            t.composer_follow_up
                                                        }
                                                        PromptMode::Normal => "",
                                                    }),
                                            )
                                        })
                                        .when(is_pending, |hdr| {
                                            hdr.child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded_full()
                                                    .bg(p.streaming_soft)
                                                    .child(
                                                        Icon::new(IconName::LoaderCircle)
                                                            .xsmall()
                                                            .text_color(p.streaming),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(FONT_SIZE_META))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(p.streaming)
                                                            .child(loc(
                                                                props.locale,
                                                                "发送中…",
                                                                "Sending…",
                                                            )),
                                                    ),
                                            )
                                        }),
                                )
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
                                            !is_pending
                                                && props.active_capabilities.supports_fork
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
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SIZE_BODY + 0.5))
                                .line_height(px(23.))
                                .text_color(p.fg)
                                .child(
                                    TextView::markdown(user_md_id, text.clone()).selectable(true),
                                ),
                        )
                        .when(!attachments.is_empty(), |card| {
                            card.child(h_flex().gap_1p5().flex_wrap().children(
                                attachments.iter().map(|att| {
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
                                        .text_size(px(FONT_SIZE_META))
                                        .text_color(p.fg_secondary)
                                        .child(
                                            Icon::new(IconName::FileText)
                                                .xsmall()
                                                .text_color(p.fg_muted),
                                        )
                                        .child(label)
                                }),
                            ))
                        }),
                )
                .into_any_element()
        }

        TimelineEntryKind::AssistantMessage {
            text,
            thinking,
            is_streaming,
            model_id,
            ..
        } => {
            let copy_md = text.clone();
            let on_copy = Rc::clone(&handlers.on_copy_text);
            let on_retry = Rc::clone(&handlers.on_retry_prompt);

            // Tier 2: Substantive assistant reply sharing the exact horizontal padding/baseline as user messages
            v_flex()
                .id(("assistant-msg-card", idx))
                .group("msg-card")
                .w_full()
                .px_3p5()
                .py_2()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(Icon::new(IconName::Bot).small().text_color(p.accent))
                                .child(
                                    div()
                                        .text_size(px(FONT_SIZE_UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.fg)
                                        .child(
                                            model_id
                                                .clone()
                                                .unwrap_or_else(|| t.conv_assistant.to_owned()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_SIZE_META))
                                        .text_color(p.fg_muted)
                                        .child(format!("· {}", format_local_time(entry.timestamp))),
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
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(p.streaming)
                                                    .child(t.conv_streaming),
                                            ),
                                    )
                                }),
                        )
                        .child(h_flex().items_center().gap_1().when(
                            !*is_streaming && !text.is_empty(),
                            |hdr| {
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
                            },
                        )),
                )
                .when_some(
                    thinking.as_deref().filter(|th| !th.is_empty()),
                    |body, thought| {
                        body.child(render_thinking_disclosure_card(
                            idx, &entry.id, thought, props, p, handlers,
                        ))
                    },
                )
                .when(!text.is_empty(), |body| {
                    let md_id = ElementId::Name(format!("assistant-md-{}", entry.id).into());
                    body.child(
                        div()
                            .text_size(px(FONT_SIZE_BODY + 0.5))
                            .line_height(px(24.))
                            .text_color(p.fg)
                            .child(
                                TextView::markdown(md_id, text.clone())
                                    .selectable(true)
                                    .stream_fade(*is_streaming),
                            ),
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

    let (action_title, concise_summary) = humanize_tool_action(tc, props.locale);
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

    // Tier 3: Compact secondary tool card — humanized title & concise result first, raw JSON on demand
    v_flex()
        .w_full()
        .rounded_md()
        .bg(p.code_bg)
        .border_1()
        .border_color(if tc.is_error {
            p.danger_border
        } else {
            p.border_subtle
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
                        .items_start()
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div().pt(px(2.)).child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .xsmall()
                                .text_color(p.fg_muted),
                            ),
                        )
                        .child(
                            div().pt(px(2.)).child(
                                Icon::new(tool_icon(tc.kind))
                                    .xsmall()
                                    .text_color(p.fg_secondary),
                            ),
                        )
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(FONT_SIZE_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.fg)
                                        .child(action_title),
                                )
                                .when_some(concise_summary, |col, summary| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(if tc.is_error {
                                                p.danger_fg
                                            } else {
                                                p.fg_muted
                                            })
                                            .child(summary),
                                    )
                                }),
                        ),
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
                            hdr.child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.fg_muted)
                                    .child(dur),
                            )
                        })
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(div().size(px(6.)).rounded_full().bg(status_fg))
                                .child(
                                    div()
                                        .text_size(px(FONT_SIZE_META))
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
            let raw_tool_name = tc.name.clone();
            card.child(
                h_flex()
                    .px_3()
                    .py_1()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .bg(p.card_bg)
                    .text_size(px(FONT_SIZE_META))
                    .text_color(p.fg_muted)
                    .child(format!(
                        "{}: {raw_tool_name}",
                        loc(props.locale, "工具调用", "Tool")
                    )),
            )
            .when_some(raw_input_pretty, |c, inp| {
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
                                        .text_size(px(FONT_SIZE_META))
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
                                .max_h(px(180.))
                                .overflow_y_scrollbar()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(FONT_SIZE_CODE))
                                .line_height(px(19.))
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
                                        .text_size(px(FONT_SIZE_META))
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
                                .text_size(px(FONT_SIZE_CODE))
                                .line_height(px(19.))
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
        ErrorCtaAction, classify_error_cta, collect_user_timeline_item_indices,
        next_user_message_item_index, should_render_timeline_entry, should_show_waiting_card,
    };
    use amazme_core::{
        ApprovalModePreset, HarnessKind, PromptMode, SessionErrorBanner, SessionId, SessionState,
        SessionStatus, SessionSummary, ThinkingLevel, TimelineEntry, TimelineEntryKind,
        ToolCallState, ToolCallStatus, ToolKind,
    };
    use chrono::Utc;
    use serde_json::json;
    use std::path::PathBuf;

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

    fn make_user(id: &str, text: &str) -> TimelineEntry {
        TimelineEntry {
            id: id.to_owned(),
            session_id: SessionId::new("s1"),
            parent_id: None,
            timestamp: Utc::now(),
            kind: TimelineEntryKind::UserMessage {
                text: text.to_owned(),
                attachments: Vec::new(),
                mode: PromptMode::Normal,
            },
        }
    }

    fn make_assistant(id: &str, text: &str, is_streaming: bool) -> TimelineEntry {
        TimelineEntry {
            id: id.to_owned(),
            session_id: SessionId::new("s1"),
            parent_id: None,
            timestamp: Utc::now(),
            kind: TimelineEntryKind::AssistantMessage {
                text: text.to_owned(),
                thinking: None,
                is_streaming,
                model_id: Some("claude".to_owned()),
                usage: None,
            },
        }
    }

    #[test]
    fn user_navigation_indices_align_with_grouped_turn_items() {
        let entries = vec![
            make_user("u1", "first"),
            make_tool("t1", ToolKind::Read, ToolCallStatus::Completed, false),
            make_tool("t2", ToolKind::Bash, ToolCallStatus::Completed, false),
            make_assistant("a1", "done", false),
            make_user("u2", "second"),
            make_assistant("a2", "reply", false),
        ];
        // Grouped items: [u1 (0), ActivityGroup(t1, t2) (1), a1 (2), u2 (3), a2 (4)]
        let indices = collect_user_timeline_item_indices(&entries);
        assert_eq!(indices, vec![0, 3]);
        assert_eq!(next_user_message_item_index(&indices, 4, -1), Some(3));
        assert_eq!(next_user_message_item_index(&indices, 3, -1), Some(0));
        assert_eq!(next_user_message_item_index(&indices, 0, -1), Some(0));
        assert_eq!(next_user_message_item_index(&indices, 0, 1), Some(3));
        assert_eq!(next_user_message_item_index(&indices, 3, 1), Some(3));
    }

    #[test]
    fn waiting_card_shows_while_streaming_before_assistant_prose_arrives() {
        let now = Utc::now();
        let mut session = SessionState::from_summary(SessionSummary {
            id: SessionId::new("s1"),
            harness: HarnessKind::Pi,
            title: "Test".to_owned(),
            workspace_path: Some(PathBuf::from("/tmp/repo")),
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
        });
        assert!(!should_show_waiting_card(&session));

        session.summary.status = SessionStatus::Streaming;
        session
            .entries
            .push(make_user("local-pending-1", "explain this"));
        assert!(should_show_waiting_card(&session));

        // Empty streaming assistant shell still shows waiting feedback until prose starts
        session.entries.push(make_assistant("a1", "", true));
        assert!(should_show_waiting_card(&session));

        // Once assistant starts streaming prose text, hide the waiting card
        session
            .entries
            .push(make_assistant("a2", "Here is the answer", true));
        assert!(!should_show_waiting_card(&session));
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
        assert_eq!(
            classify_error_cta(&make_err(
                "prompt_send_failed_saved",
                "harness disconnected (current draft preserved)"
            )),
            Some(ErrorCtaAction::RestoreFailedDraft)
        );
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
