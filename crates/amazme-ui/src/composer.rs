//! Native macOS Chinese-IME-friendly multiline prompt composer.
//!
//! Uses `gpui_kit::component::input::{TextareaState, Textarea}` with `submit_on_enter(true)`,
//! exposing explicit Zero Hidden Context attachment toggle, model & thinking-level controls,
//! clickable context waterline bar, and streaming `Steer` / `Follow-Up` + `Stop` controls.

use std::rc::Rc;

use amazme_core::{
    ContextBudget, DesktopContext, HarnessCapabilities, PromptMode, SessionStatus, ThinkingLevel,
};
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{ModelOption, UiArgCallback, UiCallback};
use crate::theme::CockpitPalette;

/// Cycle order for [`ThinkingLevel`] selector.
pub const THINKING_LEVELS: &[ThinkingLevel] = &[
    ThinkingLevel::Off,
    ThinkingLevel::Minimal,
    ThinkingLevel::Low,
    ThinkingLevel::Medium,
    ThinkingLevel::High,
    ThinkingLevel::XHigh,
];

/// Compact human-readable label for a [`ThinkingLevel`].
pub fn thinking_level_label(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "Off",
        ThinkingLevel::Minimal => "Min",
        ThinkingLevel::Low => "Low",
        ThinkingLevel::Medium => "Med",
        ThinkingLevel::High => "High",
        ThinkingLevel::XHigh => "XHigh",
    }
}

/// Next [`ThinkingLevel`] in cycle order.
pub fn next_thinking_level(current: ThinkingLevel) -> ThinkingLevel {
    let idx = THINKING_LEVELS
        .iter()
        .position(|&lvl| lvl == current)
        .unwrap_or(0);
    THINKING_LEVELS[(idx + 1) % THINKING_LEVELS.len()]
}

/// Compact human-readable token formatter (`12.4k`, `1.2M`, `840`).
pub fn format_tokens_compact(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// Format an explicit attachment summary from [`DesktopContext`].
pub fn format_explicit_context_label(ctx: &DesktopContext) -> Option<String> {
    let file = ctx.active_file.as_ref()?;
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| file.display().to_string());
    match ctx.selection {
        Some(sel) => Some(format!("{name}:{}-{}", sel.start_line, sel.end_line)),
        None => Some(name),
    }
}

/// Props rendered by [`render_composer`].
pub struct ComposerProps<'a> {
    pub textarea: &'a Entity<TextareaState>,
    pub has_session: bool,
    pub status: SessionStatus,
    pub capabilities: HarnessCapabilities,
    pub prompt_mode: PromptMode,
    pub attach_desktop_context: bool,
    pub desktop_context: &'a DesktopContext,
    pub current_model: Option<&'a str>,
    pub available_models: &'a [ModelOption],
    pub thinking_level: ThinkingLevel,
    pub context_budget: Option<&'a ContextBudget>,
}

/// Callbacks wired from `CockpitView` into [`render_composer`].
pub struct ComposerHandlers {
    pub on_send: UiCallback,
    pub on_abort: UiCallback,
    pub on_set_prompt_mode: UiArgCallback<PromptMode>,
    pub on_toggle_attach_context: UiCallback,
    pub on_cycle_model: UiCallback,
    pub on_cycle_thinking: UiCallback,
    pub on_open_context_inspector: UiCallback,
}

/// Render the elevated bottom prompt composer.
pub fn render_composer(
    props: ComposerProps<'_>,
    p: &CockpitPalette,
    handlers: ComposerHandlers,
) -> impl IntoElement {
    let is_streaming = props.status == SessionStatus::Streaming;
    let explicit_ctx_label = format_explicit_context_label(props.desktop_context);
    let can_attach = explicit_ctx_label.is_some();
    let attached = props.attach_desktop_context && can_attach;

    let model_label = props
        .current_model
        .map(str::to_owned)
        .unwrap_or_else(|| "Default model".to_owned());
    let has_model_choices = !props.available_models.is_empty();
    let effective_streaming_mode = if is_streaming {
        match props.prompt_mode {
            PromptMode::FollowUp if props.capabilities.supports_follow_up => PromptMode::FollowUp,
            PromptMode::Steer if props.capabilities.supports_steer => PromptMode::Steer,
            _ if props.capabilities.supports_steer => PromptMode::Steer,
            _ if props.capabilities.supports_follow_up => PromptMode::FollowUp,
            _ => PromptMode::Normal,
        }
    } else {
        PromptMode::Normal
    };
    let show_streaming_modes = is_streaming
        && (props.capabilities.supports_steer || props.capabilities.supports_follow_up);

    let usage_ratio = props
        .context_budget
        .map(ContextBudget::usage_ratio)
        .unwrap_or(0.0);
    let usage_percent = (usage_ratio * 100.0).round() as u32;
    let waterline_color = if usage_ratio >= 0.85 {
        p.danger_fg
    } else if usage_ratio >= 0.65 {
        p.approval_fg
    } else {
        p.accent
    };
    let waterline_label = match props.context_budget {
        Some(b) if b.effective_window_tokens() > 0 => format!(
            "{} / {} ({}%)",
            format_tokens_compact(b.total_tokens()),
            format_tokens_compact(b.effective_window_tokens()),
            usage_percent
        ),
        _ => "Context".to_owned(),
    };

    let on_toggle_ctx = Rc::clone(&handlers.on_toggle_attach_context);
    let on_open_ctx = Rc::clone(&handlers.on_open_context_inspector);
    let on_cycle_model = Rc::clone(&handlers.on_cycle_model);
    let on_cycle_thinking = Rc::clone(&handlers.on_cycle_thinking);
    let on_send = Rc::clone(&handlers.on_send);
    let on_abort = Rc::clone(&handlers.on_abort);
    let on_steer = Rc::clone(&handlers.on_set_prompt_mode);
    let on_follow = Rc::clone(&handlers.on_set_prompt_mode);

    v_flex()
        .px_4()
        .pb_3()
        .pt_2()
        .bg(p.canvas_bg)
        .border_t_1()
        .border_color(p.border_subtle)
        .child(
            v_flex()
                .w_full()
                .rounded_lg()
                .bg(p.input_bg)
                .border_1()
                .border_color(p.border_strong)
                .child(
                    // Top bar inside composer: Explicit context chip (Zero Hidden Context) + Streaming mode pills
                    h_flex()
                        .px_2p5()
                        .pt_2()
                        .pb_1()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .id("composer-explicit-context-chip")
                                .when(can_attach, |el| el.cursor_pointer())
                                .when(!can_attach, |el| el.opacity(0.65))
                                .items_center()
                                .gap_1p5()
                                .px_2()
                                .py(px(2.))
                                .rounded_full()
                                .bg(if attached { p.accent_soft } else { p.card_bg })
                                .border_1()
                                .border_color(if attached { p.accent_border } else { p.border })
                                .text_xs()
                                .text_color(if attached { p.accent } else { p.fg_muted })
                                .when(can_attach, |el| {
                                    el.on_click(move |_, window, cx| {
                                        on_toggle_ctx(window, cx);
                                    })
                                })
                                .child(
                                    Icon::new(if attached {
                                        IconName::CircleCheck
                                    } else {
                                        IconName::FileText
                                    })
                                    .xsmall()
                                    .text_color(if attached { p.accent } else { p.fg_muted }),
                                )
                                .child(match explicit_ctx_label {
                                    Some(label) if attached => {
                                        format!("Attached: {label}")
                                    }
                                    Some(label) => {
                                        format!("Attach {label} (Zero Hidden Context)")
                                    }
                                    None => {
                                        "Zero Hidden Context · Open a file to attach".to_owned()
                                    }
                                }),
                        )
                        .when(show_streaming_modes, |bar| {
                            let is_steer = effective_streaming_mode == PromptMode::Steer;
                            let is_follow = effective_streaming_mode == PromptMode::FollowUp;
                            bar.child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .when(props.capabilities.supports_steer, |row| {
                                        row.child(
                                            div()
                                                .id("composer-mode-steer")
                                                .cursor_pointer()
                                                .px_1p5()
                                                .py(px(2.))
                                                .rounded_sm()
                                                .text_xs()
                                                .font_weight(if is_steer {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .bg(if is_steer {
                                                    p.streaming_soft
                                                } else {
                                                    transparent_black()
                                                })
                                                .border_1()
                                                .border_color(if is_steer {
                                                    p.streaming
                                                } else {
                                                    p.border
                                                })
                                                .text_color(if is_steer {
                                                    p.streaming
                                                } else {
                                                    p.fg_muted
                                                })
                                                .on_click(move |_, window, cx| {
                                                    on_steer(PromptMode::Steer, window, cx);
                                                })
                                                .child("Steer"),
                                        )
                                    })
                                    .when(props.capabilities.supports_follow_up, |row| {
                                        row.child(
                                            div()
                                                .id("composer-mode-followup")
                                                .cursor_pointer()
                                                .px_1p5()
                                                .py(px(2.))
                                                .rounded_sm()
                                                .text_xs()
                                                .font_weight(if is_follow {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .bg(if is_follow {
                                                    p.accent_soft
                                                } else {
                                                    transparent_black()
                                                })
                                                .border_1()
                                                .border_color(if is_follow {
                                                    p.accent_border
                                                } else {
                                                    p.border
                                                })
                                                .text_color(if is_follow {
                                                    p.accent
                                                } else {
                                                    p.fg_muted
                                                })
                                                .on_click(move |_, window, cx| {
                                                    on_follow(PromptMode::FollowUp, window, cx);
                                                })
                                                .child("Follow-Up"),
                                        )
                                    }),
                            )
                        }),
                )
                .child(
                    // Native IME-friendly multiline Textarea
                    div().px_2().py_1().child(
                        Textarea::new(props.textarea)
                            .appearance(false)
                            .bordered(false),
                    ),
                )
                .child(
                    // Bottom control strip: Model + Thinking + Context waterline + Stop/Send
                    h_flex()
                        .px_2p5()
                        .py_1p5()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .id("composer-model-btn")
                                        .when(has_model_choices, |el| {
                                            el.cursor_pointer().hover(|s| s.bg(p.card_hover_bg))
                                        })
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py(px(3.))
                                        .rounded_md()
                                        .bg(p.card_bg)
                                        .border_1()
                                        .border_color(p.border)
                                        .text_xs()
                                        .text_color(p.fg_secondary)
                                        .when(has_model_choices, |el| {
                                            el.on_click(move |_, window, cx| {
                                                on_cycle_model(window, cx);
                                            })
                                        })
                                        .child(
                                            Icon::new(IconName::Cpu)
                                                .xsmall()
                                                .text_color(p.fg_muted),
                                        )
                                        .child(div().truncate().max_w(px(150.)).child(model_label)),
                                )
                                .child({
                                    let can_think = props.has_session
                                        && props.capabilities.supports_thinking_level;
                                    h_flex()
                                        .id("composer-thinking-btn")
                                        .when(can_think, |el| {
                                            el.cursor_pointer().hover(|s| s.bg(p.card_hover_bg))
                                        })
                                        .when(!can_think, |el| el.opacity(0.55))
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py(px(3.))
                                        .rounded_md()
                                        .bg(p.card_bg)
                                        .border_1()
                                        .border_color(p.border)
                                        .text_xs()
                                        .text_color(p.fg_secondary)
                                        .when(can_think, |el| {
                                            el.on_click(move |_, window, cx| {
                                                on_cycle_thinking(window, cx);
                                            })
                                        })
                                        .child(format!(
                                            "Think: {}",
                                            thinking_level_label(props.thinking_level)
                                        ))
                                })
                                .child(
                                    // Clickable mini context waterline bar -> Inspector Tab 2
                                    h_flex()
                                        .id("composer-context-waterline")
                                        .cursor_pointer()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2()
                                        .py(px(3.))
                                        .rounded_md()
                                        .hover(|s| s.bg(p.card_hover_bg))
                                        .on_click(move |_, window, cx| {
                                            on_open_ctx(window, cx);
                                        })
                                        .child(
                                            div()
                                                .w(px(44.))
                                                .h(px(5.))
                                                .rounded_full()
                                                .bg(p.ctx_track)
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(px(44.0 * usage_ratio.clamp(0.0, 1.0)))
                                                        .rounded_full()
                                                        .bg(waterline_color),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.fg_muted)
                                                .child(waterline_label),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.fg_muted)
                                        .child("⏎ Send · ⇧⏎ Newline"),
                                )
                                .when(is_streaming, |actions| {
                                    actions.child(
                                        Button::new("composer-stop-btn")
                                            .danger()
                                            .xsmall()
                                            .icon(Icon::new(IconName::Square))
                                            .label("Stop")
                                            .on_click(move |_, window, cx| {
                                                on_abort(window, cx);
                                            }),
                                    )
                                })
                                .child(
                                    Button::new("composer-send-btn")
                                        .primary()
                                        .xsmall()
                                        .icon(Icon::new(IconName::ArrowUp))
                                        .label(if is_streaming {
                                            match effective_streaming_mode {
                                                PromptMode::Steer => "Steer",
                                                PromptMode::FollowUp => "Queue",
                                                PromptMode::Normal => "Send",
                                            }
                                        } else if props.has_session {
                                            "Send"
                                        } else {
                                            "Start & Send"
                                        })
                                        .on_click(move |_, window, cx| {
                                            on_send(window, cx);
                                        }),
                                ),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{format_explicit_context_label, format_tokens_compact, next_thinking_level};
    use amazme_core::{DesktopContext, TextSelectionRange, ThinkingLevel};
    use std::path::PathBuf;

    #[test]
    fn thinking_level_cycles_through_all_variants() {
        let mut lvl = ThinkingLevel::Off;
        for expected in [
            ThinkingLevel::Minimal,
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
            ThinkingLevel::XHigh,
            ThinkingLevel::Off,
        ] {
            lvl = next_thinking_level(lvl);
            assert_eq!(lvl, expected);
        }
    }

    #[test]
    fn explicit_context_label_formats_file_and_selection() {
        let mut ctx = DesktopContext::default();
        assert_eq!(format_explicit_context_label(&ctx), None);

        ctx.active_file = Some(PathBuf::from("/repo/crates/amazme-ui/src/cockpit.rs"));
        assert_eq!(
            format_explicit_context_label(&ctx).as_deref(),
            Some("cockpit.rs")
        );

        ctx.selection = Some(TextSelectionRange {
            start_line: 12,
            start_col: 0,
            end_line: 48,
            end_col: 4,
        });
        assert_eq!(
            format_explicit_context_label(&ctx).as_deref(),
            Some("cockpit.rs:12-48")
        );
    }

    #[test]
    fn token_formatter_scales_cleanly() {
        assert_eq!(format_tokens_compact(512), "512");
        assert_eq!(format_tokens_compact(24_500), "24.5k");
        assert_eq!(format_tokens_compact(1_250_000), "1.2M");
    }
}
