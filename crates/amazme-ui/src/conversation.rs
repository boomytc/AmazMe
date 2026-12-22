//! Conversation timeline, empty-state welcome cockpit, structured ToolCallCard
//! with OS Sandbox audit badges, inline compact diff previews, and streaming Markdown.

use std::collections::HashSet;
use std::rc::Rc;

use amazme_core::{
    ApprovalRequest, DiffFile, DiffLineKind, DiscoveredHarness, HarnessKind, HarnessProtocol,
    NoticeLevel, PromptMode, SandboxAuditInfo, SandboxEnforcement, SessionState, SubagentStatus,
    TimelineEntry, TimelineEntryKind, ToolCallState, ToolCallStatus, ToolKind,
};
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

use crate::commands::{UiArgCallback, UiCallback};
use crate::theme::{CockpitPalette, harness_badge_colors, harness_short_label};

const MAX_INLINE_DIFF_LINES: usize = 14;

/// Props rendered by [`render_conversation`].
pub struct ConversationProps<'a> {
    pub session: Option<&'a SessionState>,
    pub discovered_harnesses: &'a [DiscoveredHarness],
    pub scroll_handle: &'a ScrollHandle,
    pub expanded_tools: &'a HashSet<String>,
    pub expanded_thinking: &'a HashSet<String>,
    pub expanded_sandboxes: &'a HashSet<String>,
}

/// Callbacks wired from `CockpitView` into [`render_conversation`].
pub struct ConversationHandlers {
    pub on_create_session: UiArgCallback<HarnessKind>,
    pub on_toggle_tool: UiArgCallback<String>,
    pub on_toggle_thinking: UiArgCallback<String>,
    pub on_toggle_sandbox: UiArgCallback<String>,
    pub on_open_diff_file: UiArgCallback<String>,
    pub on_open_approvals: UiCallback,
    pub on_open_palette: UiCallback,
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

fn sandbox_label(enforcement: SandboxEnforcement) -> &'static str {
    match enforcement {
        SandboxEnforcement::None => "Unsandboxed",
        SandboxEnforcement::ReadOnly => "OS Sandbox · Read-Only",
        SandboxEnforcement::WorkspaceWrite => "OS Sandbox · Workspace-Write",
        SandboxEnforcement::FullIsolation => "OS Sandbox · Full Isolation",
        SandboxEnforcement::Custom => "OS Sandbox · Policy",
    }
}

/// Render either the restrained welcome cockpit or the active session's scrollable timeline.
pub fn render_conversation(
    props: ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: ConversationHandlers,
) -> impl IntoElement {
    let Some(session) = props.session else {
        return render_empty_cockpit(props.discovered_harnesses, p, &handlers).into_any_element();
    };

    let error_banner = session.error_banner.clone();
    let is_compacting = session.is_compacting;

    v_flex()
        .size_full()
        .bg(p.canvas_bg)
        .when_some(error_banner, |this, banner| {
            this.child(
                h_flex()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .bg(p.danger_bg)
                    .border_b_1()
                    .border_color(p.danger_border)
                    .child(
                        Icon::new(IconName::CircleAlert)
                            .xsmall()
                            .text_color(p.danger_fg),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.danger_fg)
                            .child(format!("[{}] {}", banner.code, banner.message)),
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
                            .child("Compacting conversation context..."),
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
                        render_empty_session_hint(session, p).into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .max_w(px(860.))
                            .mx_auto()
                            .px_5()
                            .py_4()
                            .gap_3()
                            .children(visible_entries.into_iter().map(|(idx, entry)| {
                                render_timeline_entry(idx, entry, &props, p, &handlers)
                            }))
                            .into_any_element()
                    }
                }),
        )
        .into_any_element()
}

fn render_empty_cockpit(
    discovered: &[DiscoveredHarness],
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> impl IntoElement {
    let mut default_cards: Vec<(HarnessKind, String, String)> = vec![
        (
            HarnessKind::Pi,
            "Pi Coding Agent".to_owned(),
            "JSONL RPC · Steering · Branch Tree".to_owned(),
        ),
        (
            HarnessKind::DeepSeekHarness,
            "DeepSeek Harness".to_owned(),
            "OS Sandbox Audit · ACP Streaming".to_owned(),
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
                h.note
                    .clone()
                    .unwrap_or_else(|| "JSON-RPC 2.0 · ACP Protocol".to_owned()),
            ));
            if default_cards.len() >= 3 {
                break;
            }
        }
    }

    let on_open_palette = Rc::clone(&handlers.on_open_palette);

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
                                .child("AmazMe Cockpit"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.fg_secondary)
                                .child("Native macOS GPUI multi-harness workbench. Transparent context, parallel agents, zero hidden memory."),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2p5()
                        .children(default_cards.into_iter().enumerate().map(|(idx, (kind, title, desc))| {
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
                                        .child(
                                            div()
                                                .size(px(7.))
                                                .rounded_full()
                                                .bg(if available {
                                                    p.success_fg
                                                } else {
                                                    p.fg_muted
                                                }),
                                        ),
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
                                            div()
                                                .text_xs()
                                                .text_color(p.fg_muted)
                                                .child(desc),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if available { p.success_fg } else { p.fg_muted })
                                        .child(match version {
                                            Some(v) => format!("Detected · {v}"),
                                            None if available => "Detected locally".to_owned(),
                                            None => "Not installed".to_owned(),
                                        }),
                                )
                        })),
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
                                .child("⌘N New Session")
                                .child("⌘B Sidebar")
                                .child("⌘I Inspector")
                                .child("⌘J Terminal"),
                        )
                        .child(
                            Button::new("welcome-open-palette")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::Search))
                                .label("Command Palette (⌘K)")
                                .on_click(move |_, window, cx| {
                                    on_open_palette(window, cx);
                                }),
                        ),
                ),
        )
}

fn render_empty_session_hint(session: &SessionState, p: &CockpitPalette) -> impl IntoElement {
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
                .child("Session ready. Type a prompt below (Enter to send, Shift+Enter for newline). No hidden context is injected unless you explicitly attach a file."),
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

fn render_timeline_entry(
    idx: usize,
    entry: &TimelineEntry,
    props: &ConversationProps<'_>,
    p: &CockpitPalette,
    handlers: &ConversationHandlers,
) -> AnyElement {
    match &entry.kind {
        TimelineEntryKind::UserMessage {
            text,
            attachments,
            mode,
        } => v_flex()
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
                                    .child("You"),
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
                                            PromptMode::Steer => "Steer",
                                            PromptMode::FollowUp => "Follow-Up",
                                            PromptMode::Normal => "",
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.fg_muted)
                            .child(entry.timestamp.format("%H:%M:%S").to_string()),
                    ),
            )
            .child(div().text_sm().text_color(p.fg).child(text.clone()))
            .when(!attachments.is_empty(), |card| {
                card.child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(attachments.iter().map(|att| {
                            let label = match att {
                                amazme_core::PromptAttachment::FilePath { path } => {
                                    path.display().to_string()
                                }
                                amazme_core::PromptAttachment::ImageBase64 {
                                    mime_type, ..
                                } => {
                                    format!("Image ({mime_type})")
                                }
                            };
                            div()
                                .px_1p5()
                                .py(px(2.))
                                .rounded_sm()
                                .bg(p.code_bg)
                                .border_1()
                                .border_color(p.border)
                                .text_xs()
                                .text_color(p.fg_secondary)
                                .child(label)
                        })),
                )
            })
            .into_any_element(),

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

            v_flex()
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
                                                .unwrap_or_else(|| "Assistant".to_owned()),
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
                                                    .child("Streaming"),
                                            ),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.fg_muted)
                                .child(entry.timestamp.format("%H:%M:%S").to_string()),
                        ),
                )
                .when_some(
                    thinking.clone().filter(|t| !t.is_empty()),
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
                                                        .child("Thinking"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.fg_muted)
                                                .child(format!("{chars} chars")),
                                        ),
                                )
                                .when(thinking_expanded, |box_el| {
                                    box_el.child(
                                        div()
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
            render_inline_diff_card(idx, diff, p, &handlers.on_open_diff_file).into_any_element()
        }

        TimelineEntryKind::Approval(req) => {
            render_inline_approval_card(idx, req, p, &handlers.on_open_approvals).into_any_element()
        }

        TimelineEntryKind::Compaction {
            summary,
            tokens_before,
            tokens_after,
        } => {
            let delta_text = match (tokens_before, tokens_after) {
                (Some(before), Some(after)) => format!(" · {before} → {after} tokens"),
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
                            "Compacted: {}{}",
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
                SubagentStatus::Running => p.streaming,
                SubagentStatus::Completed => p.success_fg,
                SubagentStatus::Failed => p.danger_fg,
                SubagentStatus::Cancelled => p.fg_muted,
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
                                .child(format!("Subagent · {name}")),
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
                        .child(format!("{status:?}")),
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
    let expanded = props.expanded_tools.contains(&tc.call_id);
    let sandbox_expanded = props.expanded_sandboxes.contains(&tc.call_id);
    let call_id_toggle = tc.call_id.clone();
    let call_id_sandbox = tc.call_id.clone();
    let on_toggle = Rc::clone(&handlers.on_toggle_tool);
    let on_toggle_sandbox = Rc::clone(&handlers.on_toggle_sandbox);

    let (status_label, status_fg) = match tc.status {
        ToolCallStatus::Pending => ("Pending", p.fg_muted),
        ToolCallStatus::Running => ("Running", p.streaming),
        ToolCallStatus::AwaitingApproval => ("Approval", p.approval_fg),
        ToolCallStatus::Completed => ("Done", p.success_fg),
        ToolCallStatus::Failed => ("Failed", p.danger_fg),
        ToolCallStatus::Cancelled => ("Cancelled", p.fg_muted),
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
                                    .font_family("Menlo")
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
            |card, sb| card.child(render_sandbox_audit_details(sb, p)),
        )
        .when(expanded, |card| {
            card.when_some(output_text, |c, out| {
                c.child(
                    div()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .bg(p.code_bg)
                        .font_family("Menlo")
                        .text_xs()
                        .text_color(if tc.is_error {
                            p.danger_fg
                        } else {
                            p.fg_secondary
                        })
                        .child(truncate_chars(&out, 2400)),
                )
            })
        })
        .when_some(tc.diff.as_ref(), |card, diff| {
            card.child(div().border_t_1().border_color(p.border_subtle).child(
                render_inline_diff_card(idx + 10_000, diff, p, &handlers.on_open_diff_file),
            ))
        })
}

fn render_sandbox_pill(
    idx: usize,
    sandbox: &SandboxAuditInfo,
    p: &CockpitPalette,
    call_id: String,
    on_toggle: UiArgCallback<String>,
) -> impl IntoElement {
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
            "{} · {} blocked",
            sandbox_label(sandbox.enforcement),
            sandbox.blocked_paths.len()
        )
    } else {
        sandbox_label(sandbox.enforcement).to_owned()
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
    p: &CockpitPalette,
) -> impl IntoElement {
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
                    .font_family("Menlo")
                    .child(format!(
                        "Writable roots: {}",
                        sandbox.writable_roots.join(", ")
                    )),
            )
        })
        .when(!sandbox.blocked_paths.is_empty(), |el| {
            el.child(
                div()
                    .text_color(p.approval_fg)
                    .font_family("Menlo")
                    .child(format!(
                        "Blocked paths: {}",
                        sandbox.blocked_paths.join(", ")
                    )),
            )
        })
}

fn render_inline_diff_card(
    idx: usize,
    diff: &DiffFile,
    p: &CockpitPalette,
    on_open_diff_file: &UiArgCallback<String>,
) -> impl IntoElement {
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
                                .font_family("Menlo")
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
                        .label("Inspect Diff")
                        .on_click(move |_, window, cx| {
                            on_open(path_for_click.clone(), window, cx);
                        }),
                ),
        )
        .child(
            v_flex()
                .py_1()
                .font_family("Menlo")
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
                    el.child(
                        div()
                            .px_3()
                            .py_1()
                            .text_xs()
                            .text_color(p.fg_muted)
                            .child(format!(
                                "… {} more lines (open Diff Inspector for full view)",
                                total_lines - MAX_INLINE_DIFF_LINES
                            )),
                    )
                }),
        )
}

fn render_inline_approval_card(
    idx: usize,
    req: &ApprovalRequest,
    p: &CockpitPalette,
    on_open_approvals: &UiCallback,
) -> impl IntoElement {
    let on_open = Rc::clone(on_open_approvals);
    h_flex()
        .w_full()
        .px_3()
        .py_2()
        .items_center()
        .justify_between()
        .gap_2()
        .rounded_lg()
        .bg(p.approval_bg)
        .border_1()
        .border_color(p.approval_border)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    Icon::new(IconName::Inbox)
                        .xsmall()
                        .text_color(p.approval_fg),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.approval_fg)
                                .child(req.title.clone()),
                        )
                        .when_some(req.command_or_path.clone(), |col, cmd| {
                            col.child(
                                div()
                                    .font_family("Menlo")
                                    .text_xs()
                                    .text_color(p.fg_secondary)
                                    .truncate()
                                    .child(cmd),
                            )
                        }),
                ),
        )
        .child(
            Button::new(("inline-approval-jump", idx))
                .warning()
                .xsmall()
                .label("Review in Inbox")
                .on_click(move |_, window, cx| {
                    on_open(window, cx);
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::{should_render_timeline_entry, summarize_tool_input};
    use amazme_core::{SessionId, TimelineEntry, TimelineEntryKind};
    use chrono::Utc;
    use serde_json::json;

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
