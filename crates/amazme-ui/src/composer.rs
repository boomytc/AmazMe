//! Codex / Zed-grade native multiline prompt composer:
//! - Searchable grouped Model Popover (`⌘/` + click pill) with Favorites, Recent (MRU), and Provider sections
//! - Thinking depth Popover listing only real supported levels (no blind cycling!)
//! - Permission mode Popover (`Shift+Tab` + click pill: Ask / Auto-Edit / Read-Only / Full Auto)
//! - `@file` fuzzy autocomplete + `+` file attachment picker + removable `PromptAttachment` chips
//! - Composer-takeover Approval Card strictly scoped to the active `session_id`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    ApprovalDecision, ApprovalInboxItem, ApprovalKind, ApprovalModePreset, ApprovalOutcome,
    ContextBudget, DesktopContext, DiffLineKind, HarnessCapabilities, ModelSelection, PromptMode,
    ResolvedLocale, SessionId, SessionStatus, ThinkingLevel, WorkspaceFileItem,
};
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Enter, IndentInline, Input, InputState, MoveDown, MoveUp, Textarea, TextareaState},
    popover::Popover,
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{ModelOption, UiArg2Callback, UiArg3Callback, UiArgCallback, UiCallback};
use crate::file_tree::split_file_display;
use crate::i18n::{approval_mode_label, strings, thinking_level_label};
use crate::palette::fuzzy_match_score;
use crate::theme::{CockpitPalette, FONT_SIZE_META, FONT_SIZE_UI, MONO_FONT_FAMILY};

/// Canonical ordering of all [`ThinkingLevel`] variants.
pub const THINKING_LEVELS: &[ThinkingLevel] = &[
    ThinkingLevel::Off,
    ThinkingLevel::Minimal,
    ThinkingLevel::Low,
    ThinkingLevel::Medium,
    ThinkingLevel::High,
    ThinkingLevel::XHigh,
];

/// Bilingual inline copy helper local to the Composer module.
fn loc(locale: ResolvedLocale, zh: &'static str, en: &'static str) -> &'static str {
    match locale {
        ResolvedLocale::ZhCn => zh,
        ResolvedLocale::EnUs => en,
    }
}

/// Cycle order for [`ApprovalModePreset`] on `Shift+Tab`.
pub fn next_approval_mode(current: ApprovalModePreset) -> ApprovalModePreset {
    match current {
        ApprovalModePreset::Ask => ApprovalModePreset::AutoEdit,
        ApprovalModePreset::AutoEdit => ApprovalModePreset::ReadOnly,
        ApprovalModePreset::ReadOnly => ApprovalModePreset::FullAuto,
        ApprovalModePreset::FullAuto => ApprovalModePreset::Ask,
    }
}

/// Resolve the real thinking levels supported by the active session / selected model.
pub fn effective_thinking_levels(
    session_supported: &[ThinkingLevel],
    model_supported: &[ThinkingLevel],
    model_supports_thinking: Option<bool>,
    harness_supports_thinking: bool,
) -> Vec<ThinkingLevel> {
    if !session_supported.is_empty() {
        return session_supported.to_vec();
    }
    if !model_supported.is_empty() {
        return model_supported.to_vec();
    }
    if model_supports_thinking == Some(false) {
        return Vec::new();
    }
    if harness_supports_thinking || model_supports_thinking == Some(true) {
        return THINKING_LEVELS.to_vec();
    }
    Vec::new()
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

/// Format a model's context window as a crisp uppercase badge (`200K`, `128K`, `1M`, `1.5M`).
pub fn format_model_context_badge(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        if tokens.is_multiple_of(1_000_000) {
            format!("{}M", tokens / 1_000_000)
        } else {
            format!("{:.1}M", tokens as f64 / 1_000_000.0)
        }
    } else if tokens >= 1_000 {
        if tokens.is_multiple_of(1_000) {
            format!("{}K", tokens / 1_000)
        } else {
            format!("{:.1}K", tokens as f64 / 1_000.0)
        }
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

/// Extract an active `@query` token from the end of composer text (preceded by start or whitespace).
pub fn extract_at_mention_query(text: &str) -> Option<&str> {
    let last_at = text.rfind('@')?;
    if last_at > 0 {
        let prev = text[..last_at].chars().next_back()?;
        if !prev.is_whitespace() {
            return None;
        }
    }
    let after = &text[last_at + 1..];
    if after.chars().any(char::is_whitespace) {
        return None;
    }
    Some(after)
}

/// Strip the trailing `@query` token when a user selects a file from `@file` autocomplete.
///
/// Leaves prompts containing emails (`user@example.com`) or non-trailing `@` tokens untouched.
pub fn strip_trailing_at_mention(text: &str) -> String {
    if extract_at_mention_query(text).is_none() {
        return text.to_owned();
    }
    let Some(last_at) = text.rfind('@') else {
        return text.to_owned();
    };
    text[..last_at].trim_end().to_owned()
}

/// Deterministic ordered row list matching the rendered sections of the Model Picker Popover
/// so keyboard `Up`/`Down`/`Enter` indices match visual row indices 1:1.
///
/// - When `is_searching` is `true`, returns a flat, deduplicated list preserving search relevance.
/// - When `is_searching` is `false`, deduplicates across sections (`Favorites -> Recent -> Provider`)
///   so each `(provider, model_id)` appears at most once.
pub fn ordered_model_picker_items(
    models: &[ModelOption],
    favorites: &[ModelSelection],
    recents: &[ModelSelection],
    is_searching: bool,
) -> Vec<ModelOption> {
    let mut seen: std::collections::HashSet<(&str, &str)> = std::collections::HashSet::new();
    if is_searching {
        return models
            .iter()
            .filter(|m| seen.insert((m.provider.as_str(), m.model_id.as_str())))
            .cloned()
            .collect();
    }

    let is_fav = |prov: &str, id: &str| {
        favorites
            .iter()
            .any(|f| f.provider == prov && f.model_id == id)
    };
    let mut ordered = Vec::new();
    for m in models {
        if is_fav(&m.provider, &m.model_id)
            && seen.insert((m.provider.as_str(), m.model_id.as_str()))
        {
            ordered.push(m.clone());
        }
    }
    let mut recent_added = 0usize;
    for r in recents.iter() {
        if let Some(m) = models
            .iter()
            .find(|m| m.provider == r.provider && m.model_id == r.model_id)
            && seen.insert((m.provider.as_str(), m.model_id.as_str()))
        {
            ordered.push(m.clone());
            recent_added += 1;
            if recent_added >= 5 {
                break;
            }
        }
    }
    let mut by_provider: BTreeMap<String, Vec<&ModelOption>> = BTreeMap::new();
    for m in models {
        if seen.insert((m.provider.as_str(), m.model_id.as_str())) {
            by_provider
                .entry(if m.provider.is_empty() {
                    String::new()
                } else {
                    m.provider.clone()
                })
                .or_default()
                .push(m);
        }
    }
    for (_, items) in by_provider {
        for m in items {
            ordered.push(m.clone());
        }
    }
    ordered
}

/// Fuzzy-filter workspace files for `@file` autocomplete and Inspector Files search.
pub fn fuzzy_filter_workspace_files<'a>(
    files: &'a [WorkspaceFileItem],
    query: &str,
    limit: usize,
) -> Vec<&'a WorkspaceFileItem> {
    let q = query.trim();
    if q.is_empty() {
        return files.iter().filter(|f| !f.is_dir).take(limit).collect();
    }
    let mut scored: Vec<(i32, usize, &'a WorkspaceFileItem)> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.is_dir)
        .filter_map(|(idx, item)| {
            let path_score = fuzzy_match_score(q, &item.rel_path);
            let file_name = item.rel_path.rsplit('/').next().unwrap_or(&item.rel_path);
            let name_score = fuzzy_match_score(q, file_name).map(|s| s + 50);
            let best = match (path_score, name_score) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            best.map(|score| (score, idx, item))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(limit).map(|(_, _, f)| f).collect()
}

/// Fuzzy-filter selectable models across `provider`, `model_id`, and `display_name`.
pub fn fuzzy_filter_models<'a>(models: &'a [ModelOption], query: &str) -> Vec<&'a ModelOption> {
    let q = query.trim();
    if q.is_empty() {
        return models.iter().collect();
    }
    let mut scored: Vec<(i32, usize, &'a ModelOption)> = models
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| {
            let combined = format!("{}/{} {}", m.provider, m.model_id, m.display_name);
            let s1 = fuzzy_match_score(q, &m.display_name);
            let s2 = fuzzy_match_score(q, &m.model_id);
            let s3 = fuzzy_match_score(q, &combined).map(|s| s - 20);
            let best = [s1, s2, s3].into_iter().flatten().max();
            best.map(|score| (score, idx, m))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, m)| m).collect()
}

/// Compute the direct-child index inside `composer-model-list-scroll` (which interleaves
/// section headers and model rows) for a given logical `row_index` in [`ordered_model_picker_items`].
pub fn model_picker_child_index(
    models: &[ModelOption],
    favorites: &[ModelSelection],
    recents: &[ModelSelection],
    is_searching: bool,
    target_row_index: usize,
) -> Option<usize> {
    if models.is_empty() {
        return None;
    }
    let mut seen: std::collections::HashSet<(&str, &str)> = std::collections::HashSet::new();
    if is_searching {
        let unique_count = models
            .iter()
            .filter(|m| seen.insert((m.provider.as_str(), m.model_id.as_str())))
            .count();
        return (target_row_index < unique_count).then_some(target_row_index);
    }

    let is_fav = |prov: &str, id: &str| {
        favorites
            .iter()
            .any(|f| f.provider == prov && f.model_id == id)
    };
    let mut fav_count = 0usize;
    for m in models {
        if is_fav(&m.provider, &m.model_id)
            && seen.insert((m.provider.as_str(), m.model_id.as_str()))
        {
            fav_count += 1;
        }
    }
    let mut recent_count = 0usize;
    for r in recents.iter() {
        if let Some(m) = models
            .iter()
            .find(|m| m.provider == r.provider && m.model_id == r.model_id)
            && seen.insert((m.provider.as_str(), m.model_id.as_str()))
        {
            recent_count += 1;
            if recent_count >= 5 {
                break;
            }
        }
    }
    let mut by_provider: BTreeMap<String, usize> = BTreeMap::new();
    for m in models {
        if seen.insert((m.provider.as_str(), m.model_id.as_str())) {
            *by_provider
                .entry(if m.provider.is_empty() {
                    String::new()
                } else {
                    m.provider.clone()
                })
                .or_default() += 1;
        }
    }

    let mut child_idx = 0usize;
    let mut row_idx = 0usize;

    if fav_count > 0 {
        child_idx += 1; // Favorites section header
        if target_row_index < row_idx + fav_count {
            return Some(child_idx + (target_row_index - row_idx));
        }
        child_idx += fav_count;
        row_idx += fav_count;
    }
    if recent_count > 0 {
        child_idx += 1; // Recent section header
        if target_row_index < row_idx + recent_count {
            return Some(child_idx + (target_row_index - row_idx));
        }
        child_idx += recent_count;
        row_idx += recent_count;
    }
    for count in by_provider.into_values() {
        child_idx += 1; // Provider section header
        if target_row_index < row_idx + count {
            return Some(child_idx + (target_row_index - row_idx));
        }
        child_idx += count;
        row_idx += count;
    }
    None
}

/// Props rendered by [`render_composer`].
pub struct ComposerProps<'a> {
    pub locale: ResolvedLocale,
    pub textarea: &'a Entity<TextareaState>,
    pub model_search_input: &'a Entity<InputState>,
    pub model_search_focus_handle: &'a FocusHandle,
    pub model_list_scroll_handle: &'a ScrollHandle,
    pub model_selected_index: usize,
    pub at_mention_selected_index: usize,
    pub has_session: bool,
    pub is_starting_session: bool,
    pub send_on_enter: bool,
    pub status: SessionStatus,
    pub capabilities: HarnessCapabilities,
    pub prompt_mode: PromptMode,
    pub attach_desktop_context: bool,
    pub desktop_context: &'a DesktopContext,
    pub attached_files: &'a [PathBuf],
    pub workspace_files: &'a [WorkspaceFileItem],
    pub at_mention_query: Option<&'a str>,
    pub current_provider: Option<&'a str>,
    pub current_model: Option<&'a str>,
    pub available_models: &'a [ModelOption],
    pub favorite_models: &'a [ModelSelection],
    pub recent_models: &'a [ModelSelection],
    pub model_search_query: &'a str,
    pub model_popover_open: bool,
    pub thinking_popover_open: bool,
    pub permission_popover_open: bool,
    pub attach_popover_open: bool,
    pub thinking_level: ThinkingLevel,
    pub supported_thinking_levels: &'a [ThinkingLevel],
    pub approval_mode: ApprovalModePreset,
    pub context_budget: Option<&'a ContextBudget>,
    pub active_session_approvals: &'a [ApprovalInboxItem],
    pub approval_inputs: &'a HashMap<String, Entity<InputState>>,
}

/// Callbacks wired from `CockpitView` into [`render_composer`].
pub struct ComposerHandlers {
    pub on_send: UiCallback,
    pub on_abort: UiCallback,
    pub on_set_prompt_mode: UiArgCallback<PromptMode>,
    pub on_remove_desktop_context: UiCallback,
    pub on_attach_file: UiArg2Callback<String, bool>,
    pub on_remove_attached_file: UiArgCallback<PathBuf>,
    pub on_attach_desktop_file: UiCallback,
    pub on_select_model: UiArg2Callback<String, String>,
    pub on_toggle_favorite_model: UiArg2Callback<String, String>,
    pub on_model_nav: UiArgCallback<isize>,
    pub on_at_mention_nav: UiArgCallback<isize>,
    pub on_at_mention_confirm: UiCallback,
    pub on_at_mention_dismiss: UiCallback,
    pub on_set_thinking_level: UiArgCallback<ThinkingLevel>,
    pub on_set_approval_mode: UiArgCallback<ApprovalModePreset>,
    pub on_model_popover_change: UiArgCallback<bool>,
    pub on_thinking_popover_change: UiArgCallback<bool>,
    pub on_permission_popover_change: UiArgCallback<bool>,
    pub on_attach_popover_change: UiArgCallback<bool>,
    pub on_open_context_inspector: UiCallback,
    pub on_resolve_approval: UiArg2Callback<SessionId, ApprovalDecision>,
    pub on_submit_approval_reply: UiArg3Callback<SessionId, String, ApprovalKind>,
}

/// Render the elevated bottom prompt composer with popovers, `@file` suggestions, and approval takeover.
pub fn render_composer(
    props: ComposerProps<'_>,
    p: &CockpitPalette,
    handlers: ComposerHandlers,
) -> impl IntoElement {
    let t = strings(props.locale);
    let is_streaming = props.status == SessionStatus::Streaming;
    let explicit_ctx_label = format_explicit_context_label(props.desktop_context);
    let attached_desktop = props.attach_desktop_context && explicit_ctx_label.is_some();

    let model_label = props
        .current_model
        .map(str::to_owned)
        .unwrap_or_else(|| t.composer_model_default.to_owned());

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
    let show_top_chips =
        attached_desktop || !props.attached_files.is_empty() || show_streaming_modes;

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
            "{}/{} · {}%",
            format_tokens_compact(b.total_tokens()),
            format_tokens_compact(b.effective_window_tokens()),
            usage_percent
        ),
        _ => t.composer_context.to_owned(),
    };

    // `@file` autocomplete candidates
    let at_matches: Vec<WorkspaceFileItem> = props
        .at_mention_query
        .map(|q| {
            fuzzy_filter_workspace_files(props.workspace_files, q, 8)
                .into_iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    // Prepare owned data for Popover closures
    let p_copy = *p;
    let locale = props.locale;
    let model_is_searching = !props.model_search_query.trim().is_empty();
    let filtered_models: Vec<ModelOption> =
        fuzzy_filter_models(props.available_models, props.model_search_query)
            .into_iter()
            .cloned()
            .collect();
    let favorites_owned: Vec<ModelSelection> = props.favorite_models.to_vec();
    let recents_owned: Vec<ModelSelection> = props.recent_models.to_vec();
    let cur_provider_owned = props.current_provider.map(str::to_owned);
    let cur_model_owned = props.current_model.map(str::to_owned);
    let model_search_input = props.model_search_input.clone();

    let supported_thinking = props.supported_thinking_levels.to_vec();
    let show_thinking = !supported_thinking.is_empty();
    let current_thinking = props.thinking_level;
    let current_approval = props.approval_mode;
    let (mode_label, _) = approval_mode_label(current_approval, t);
    let mode_color = match current_approval {
        ApprovalModePreset::Ask => p.fg_secondary,
        ApprovalModePreset::AutoEdit => p.accent,
        ApprovalModePreset::ReadOnly => p.sandbox_fg,
        ApprovalModePreset::FullAuto => p.danger_fg,
    };

    let attach_files_preview: Vec<WorkspaceFileItem> =
        fuzzy_filter_workspace_files(props.workspace_files, "", 12)
            .into_iter()
            .cloned()
            .collect();
    let desktop_file_option = explicit_ctx_label.clone();

    let on_remove_ctx = Rc::clone(&handlers.on_remove_desktop_context);
    let on_open_ctx = Rc::clone(&handlers.on_open_context_inspector);
    let on_send = Rc::clone(&handlers.on_send);
    let on_abort = Rc::clone(&handlers.on_abort);
    let on_steer = Rc::clone(&handlers.on_set_prompt_mode);
    let on_follow = Rc::clone(&handlers.on_set_prompt_mode);
    let on_select_model = Rc::clone(&handlers.on_select_model);
    let on_toggle_fav = Rc::clone(&handlers.on_toggle_favorite_model);
    let on_model_nav = Rc::clone(&handlers.on_model_nav);
    let on_at_nav = Rc::clone(&handlers.on_at_mention_nav);
    let on_at_confirm = Rc::clone(&handlers.on_at_mention_confirm);
    let on_at_dismiss = Rc::clone(&handlers.on_at_mention_dismiss);
    let on_set_thinking = Rc::clone(&handlers.on_set_thinking_level);
    let on_set_approval = Rc::clone(&handlers.on_set_approval_mode);
    let on_attach_file_pop = Rc::clone(&handlers.on_attach_file);
    let on_attach_desktop = Rc::clone(&handlers.on_attach_desktop_file);
    let on_model_open_change = Rc::clone(&handlers.on_model_popover_change);
    let on_think_open_change = Rc::clone(&handlers.on_thinking_popover_change);
    let on_perm_open_change = Rc::clone(&handlers.on_permission_popover_change);
    let on_attach_open_change = Rc::clone(&handlers.on_attach_popover_change);
    let has_at_matches = !at_matches.is_empty();
    let at_selected_idx = if at_matches.is_empty() {
        0
    } else {
        props
            .at_mention_selected_index
            .min(at_matches.len().saturating_sub(1))
    };
    let model_selected_idx = props.model_selected_index;
    let model_list_scroll_handle = props.model_list_scroll_handle.clone();

    v_flex()
        .px_4()
        .pb_3()
        .pt_2()
        .gap_2()
        .bg(p.canvas_bg)
        .border_t_1()
        .border_color(p.border_subtle)
        .when_some(props.active_session_approvals.first(), |outer, top_item| {
            // Composer-takeover Approval Card strictly scoped to the active session
            outer.child(render_composer_approval_card(
                top_item,
                props.active_session_approvals.len(),
                props.approval_inputs,
                props.locale,
                p,
                &handlers.on_resolve_approval,
                &handlers.on_submit_approval_reply,
            ))
        })
        .when(!at_matches.is_empty(), |outer| {
            // Live `@file` fuzzy completion popup above composer with clear keyboard affordances
            outer.child(
                v_flex()
                    .w_full()
                    .rounded_md()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border_strong)
                    .shadow_md()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("at-mention-list-scroll")
                            .max_h(px(210.))
                            .overflow_y_scrollbar()
                            .p_1()
                            .child(v_flex().gap_0p5().children(at_matches.into_iter().enumerate().map(
                                |(idx, item)| {
                                    let rel = item.rel_path.clone();
                                    let (file_name, parent_dir) = split_file_display(&item.rel_path);
                                    let file_name = file_name.to_owned();
                                    let parent_dir = parent_dir.to_owned();
                                    let on_pick = Rc::clone(&handlers.on_attach_file);
                                    let is_highlighted = idx == at_selected_idx;
                                    h_flex()
                                        .id(("at-mention-item", idx))
                                        .cursor_pointer()
                                        .overflow_hidden()
                                        .rounded_sm()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .bg(if is_highlighted {
                                            p.accent_soft
                                        } else {
                                            transparent_black()
                                        })
                                        .border_1()
                                        .border_color(if is_highlighted {
                                            p.accent
                                        } else {
                                            transparent_black()
                                        })
                                        .hover(|s| s.bg(p.card_hover_bg))
                                        .on_click(move |_, window, cx| {
                                            on_pick(rel.clone(), true, window, cx);
                                        })
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_2()
                                                .min_w_0()
                                                .flex_1()
                                                .when(is_highlighted, |row| {
                                                    row.child(
                                                        div()
                                                            .w(px(3.))
                                                            .h(px(22.))
                                                            .flex_shrink_0()
                                                            .bg(p.accent),
                                                    )
                                                })
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .px_2()
                                                        .py_1p5()
                                                        .child(
                                                            Icon::new(IconName::FileText)
                                                                .small()
                                                                .text_color(if is_highlighted {
                                                                    p.accent
                                                                } else {
                                                                    p.fg_muted
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_UI))
                                                                .font_weight(if is_highlighted {
                                                                    FontWeight::SEMIBOLD
                                                                } else {
                                                                    FontWeight::MEDIUM
                                                                })
                                                                .text_color(p.fg)
                                                                .flex_shrink_0()
                                                                .child(file_name),
                                                        )
                                                        .when(!parent_dir.is_empty(), |row| {
                                                            row.child(
                                                                div()
                                                                    .font_family(MONO_FONT_FAMILY)
                                                                    .text_size(px(FONT_SIZE_META))
                                                                    .text_color(p.fg_muted)
                                                                    .truncate()
                                                                    .child(parent_dir),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .when(is_highlighted, |row| {
                                            row.child(
                                                div()
                                                    .mr_2()
                                                    .flex_shrink_0()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded_sm()
                                                    .bg(p.card_bg)
                                                    .border_1()
                                                    .border_color(p.accent_border)
                                                    .font_family(MONO_FONT_FAMILY)
                                                    .text_size(px(FONT_SIZE_META))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.accent)
                                                    .child("↵"),
                                            )
                                        })
                                },
                            ))),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .border_t_1()
                            .border_color(p.border_subtle)
                            .bg(p.sidebar_bg)
                            .text_size(px(FONT_SIZE_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.fg)
                            .child(t.composer_at_mention_hint),
                    ),
            )
        })
        .child(
            v_flex()
                .w_full()
                .rounded_lg()
                .bg(p.input_bg)
                .border_1()
                .border_color(p.border_strong)
                .when(show_top_chips, |box_el| {
                    // Only show top strip when files/context are actually attached or streaming modes apply
                    box_el.child(
                        v_flex()
                            .px_2p5()
                            .pt_2()
                            .pb_1p5()
                            .gap_1p5()
                            .when(attached_desktop || !props.attached_files.is_empty(), |col| {
                                col.child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .flex_wrap()
                                        .when_some(
                                            explicit_ctx_label.filter(|_| attached_desktop),
                                            |row, label| {
                                                let rm = Rc::clone(&on_remove_ctx);
                                                row.child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .pl_3()
                                                        .pr_1p5()
                                                        .py_1()
                                                        .rounded_full()
                                                        .bg(p.accent_soft)
                                                        .border_1()
                                                        .border_color(p.accent_border)
                                                        .text_size(px(FONT_SIZE_META))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.accent)
                                                        .child(
                                                            Icon::new(IconName::FileText)
                                                                .xsmall()
                                                                .text_color(p.accent),
                                                        )
                                                        .child(label)
                                                        .child(
                                                            div()
                                                                .id("composer-rm-desktop-ctx")
                                                                .cursor_pointer()
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .size(px(22.))
                                                                .rounded_full()
                                                                .hover(|s| s.bg(p.danger_bg))
                                                                .on_click(move |_, window, cx| {
                                                                    rm(window, cx);
                                                                })
                                                                .child(
                                                                    Icon::new(IconName::Close)
                                                                        .xsmall()
                                                                        .text_color(p.accent),
                                                                ),
                                                        ),
                                                )
                                            },
                                        )
                                        .children(props.attached_files.iter().enumerate().map(
                                            |(idx, path)| {
                                                let path_rm = path.clone();
                                                let on_rm =
                                                    Rc::clone(&handlers.on_remove_attached_file);
                                                let name = path
                                                    .file_name()
                                                    .and_then(|n| n.to_str())
                                                    .map(str::to_owned)
                                                    .unwrap_or_else(|| path.display().to_string());
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .pl_3()
                                                    .pr_1p5()
                                                    .py_1()
                                                    .rounded_full()
                                                    .bg(p.selected_bg)
                                                    .border_1()
                                                    .border_color(p.border_strong)
                                                    .text_size(px(FONT_SIZE_META))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.fg)
                                                    .child(
                                                        Icon::new(IconName::FileText)
                                                            .xsmall()
                                                            .text_color(p.fg_secondary),
                                                    )
                                                    .child(name)
                                                    .child(
                                                        div()
                                                            .id(("composer-rm-att", idx))
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .size(px(22.))
                                                            .rounded_full()
                                                            .hover(|s| s.bg(p.danger_bg))
                                                            .on_click(move |_, window, cx| {
                                                                on_rm(
                                                                    path_rm.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            })
                                                            .child(
                                                                Icon::new(IconName::Close)
                                                                    .xsmall()
                                                                    .text_color(p.fg_secondary),
                                                            ),
                                                    )
                                            },
                                        )),
                                )
                            })
                            .when(show_streaming_modes, |col| {
                                let is_steer = effective_streaming_mode == PromptMode::Steer;
                                let is_follow = effective_streaming_mode == PromptMode::FollowUp;
                                let enter_behavior_desc = if is_steer {
                                    loc(
                                        props.locale,
                                        "Enter 立即插话调整方向",
                                        "Enter steers the active turn immediately",
                                    )
                                } else {
                                    loc(
                                        props.locale,
                                        "Enter 排入本轮结束后发送",
                                        "Enter queues to send after this turn",
                                    )
                                };
                                col.child(
                                    h_flex()
                                        .w_full()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap_x_2()
                                        .gap_y_1()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(p.sidebar_bg)
                                        .border_1()
                                        .border_color(p.border_subtle)
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_1p5()
                                                .flex_shrink_0()
                                                .when(props.capabilities.supports_steer, |row| {
                                                    row.child(
                                                        h_flex()
                                                            .id("composer-mode-steer")
                                                            .cursor_pointer()
                                                            .min_h(px(26.))
                                                            .items_center()
                                                            .gap_1()
                                                            .px_2()
                                                            .py_0p5()
                                                            .rounded_md()
                                                            .text_size(px(FONT_SIZE_META))
                                                            .font_weight(if is_steer {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .bg(if is_steer {
                                                                p.accent_soft
                                                            } else {
                                                                p.card_bg
                                                            })
                                                            .border_1()
                                                            .border_color(if is_steer {
                                                                p.accent
                                                            } else {
                                                                p.border
                                                            })
                                                            .text_color(if is_steer {
                                                                p.fg
                                                            } else {
                                                                p.fg_secondary
                                                            })
                                                            .hover(|s| s.bg(p.card_hover_bg))
                                                            .on_click(move |_, window, cx| {
                                                                on_steer(
                                                                    PromptMode::Steer,
                                                                    window,
                                                                    cx,
                                                                );
                                                            })
                                                            .when(is_steer, |el| {
                                                                el.child(
                                                                    Icon::new(IconName::Check)
                                                                        .xsmall()
                                                                        .text_color(p.accent),
                                                                )
                                                            })
                                                            .child(loc(
                                                                props.locale,
                                                                "插话引导",
                                                                "Steer",
                                                            )),
                                                    )
                                                })
                                                .when(
                                                    props.capabilities.supports_follow_up,
                                                    |row| {
                                                        row.child(
                                                            h_flex()
                                                                .id("composer-mode-followup")
                                                                .cursor_pointer()
                                                                .min_h(px(26.))
                                                                .items_center()
                                                                .gap_1()
                                                                .px_2()
                                                                .py_0p5()
                                                                .rounded_md()
                                                                .text_size(px(FONT_SIZE_META))
                                                                .font_weight(if is_follow {
                                                                    FontWeight::SEMIBOLD
                                                                } else {
                                                                    FontWeight::MEDIUM
                                                                })
                                                                .bg(if is_follow {
                                                                    p.accent_soft
                                                                } else {
                                                                    p.card_bg
                                                                })
                                                                .border_1()
                                                                .border_color(if is_follow {
                                                                    p.accent
                                                                } else {
                                                                    p.border
                                                                })
                                                                .text_color(if is_follow {
                                                                    p.fg
                                                                } else {
                                                                    p.fg_secondary
                                                                })
                                                                .hover(|s| s.bg(p.card_hover_bg))
                                                                .on_click(move |_, window, cx| {
                                                                    on_follow(
                                                                        PromptMode::FollowUp,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })
                                                                .when(is_follow, |el| {
                                                                    el.child(
                                                                        Icon::new(IconName::Check)
                                                                            .xsmall()
                                                                            .text_color(p.accent),
                                                                    )
                                                                })
                                                                .child(loc(
                                                                    props.locale,
                                                                    "排入追加",
                                                                    "Queue next",
                                                                )),
                                                        )
                                                    },
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(FONT_SIZE_META))
                                                .text_color(p.fg_secondary)
                                                .child(enter_behavior_desc),
                                        ),
                                )
                            }),
                    )
                })
                .child({
                    // Native IME-friendly multiline Textarea.
                    // Use `capture_action` so MoveUp/MoveDown/IndentInline/Enter are intercepted
                    // in GPUI's capture phase BEFORE `TextareaState`'s bubble-phase keybindings
                    // consume them (which otherwise bypasses `capture_key_down` completely).
                    let on_at_up = Rc::clone(&on_at_nav);
                    let on_at_down = Rc::clone(&on_at_nav);
                    let on_at_tab = Rc::clone(&on_at_confirm);
                    let on_at_enter = Rc::clone(&on_at_confirm);
                    div()
                        .px_2()
                        .py_1()
                        .capture_action(move |_: &MoveUp, window, cx| {
                            if has_at_matches {
                                on_at_up(-1, window, cx);
                                cx.stop_propagation();
                            }
                        })
                        .capture_action(move |_: &MoveDown, window, cx| {
                            if has_at_matches {
                                on_at_down(1, window, cx);
                                cx.stop_propagation();
                            }
                        })
                        .capture_action(move |_: &IndentInline, window, cx| {
                            if has_at_matches {
                                on_at_tab(window, cx);
                                cx.stop_propagation();
                            }
                        })
                        .capture_action(move |action: &Enter, window, cx| {
                            if has_at_matches && !action.shift && !action.secondary {
                                on_at_enter(window, cx);
                                cx.stop_propagation();
                            }
                        })
                        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                            if !has_at_matches {
                                return;
                            }
                            let key = event.keystroke.key.as_str();
                            let mods = event.keystroke.modifiers;
                            if key == "up" && !mods.modified() {
                                on_at_nav(-1, window, cx);
                                cx.stop_propagation();
                            } else if key == "down" && !mods.modified() {
                                on_at_nav(1, window, cx);
                                cx.stop_propagation();
                            } else if (key == "tab" || key == "enter") && !mods.modified() {
                                on_at_confirm(window, cx);
                                cx.stop_propagation();
                            } else if key == "escape" && !mods.modified() {
                                on_at_dismiss(window, cx);
                                cx.stop_propagation();
                            }
                        })
                        .child(
                            Textarea::new(props.textarea)
                                .appearance(false)
                                .bordered(false),
                        )
                })
                .child(
                    // Stable two-column bottom toolbar: left config pills wrap inside flex_1; right action buttons stay anchored bottom-right.
                    h_flex()
                        .px_2p5()
                        .py_2()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .items_end()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    // `+` File Attach Popover
                                    Popover::new("composer-attach-popover")
                                        .anchor(Anchor::BottomLeft)
                                        .offset(px(6.))
                                        .open(props.attach_popover_open)
                                        .on_open_change(move |open: &bool, window, cx| {
                                            on_attach_open_change(*open, window, cx);
                                        })
                                        .trigger(
                                            Button::new("composer-attach-btn")
                                                .secondary()
                                                .small()
                                                .min_h(px(28.))
                                                .px_2p5()
                                                .bg(p.card_bg)
                                                .border_color(p.border_strong)
                                                .icon(Icon::new(IconName::Plus)),
                                        )
                                        .content(move |_, _, _| {
                                            let t_inner = strings(locale);
                                            let on_att = Rc::clone(&on_attach_file_pop);
                                            let on_desk = Rc::clone(&on_attach_desktop);
                                            v_flex()
                                                .w(px(280.))
                                                .max_h(px(260.))
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(p_copy.fg_muted)
                                                        .child(t_inner.composer_attach_file),
                                                )
                                                .when_some(
                                                    desktop_file_option.clone(),
                                                    |col, label| {
                                                        let cb = Rc::clone(&on_desk);
                                                        col.child(
                                                            h_flex()
                                                                .id("attach-pop-active-file")
                                                                .cursor_pointer()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_sm()
                                                                .bg(p_copy.accent_soft)
                                                                .hover(|s| {
                                                                    s.bg(p_copy.card_hover_bg)
                                                                })
                                                                .items_center()
                                                                .gap_1p5()
                                                                .text_xs()
                                                                .text_color(p_copy.accent)
                                                                .on_click(move |_, window, cx| {
                                                                    cb(window, cx);
                                                                })
                                                                .child(
                                                                    Icon::new(IconName::FileText)
                                                                        .xsmall()
                                                                        .text_color(p_copy.accent),
                                                                )
                                                                .child(format!(
                                                                    "{}: {label}",
                                                                    t_inner
                                                                        .composer_attach_active_file
                                                                )),
                                                        )
                                                    },
                                                )
                                                .child(if attach_files_preview.is_empty() {
                                                    div()
                                                        .px_2()
                                                        .py_2()
                                                        .text_xs()
                                                        .text_color(p_copy.fg_muted)
                                                        .child(t_inner.composer_no_files_found)
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .id("attach-pop-files-scroll")
                                                        .max_h(px(190.))
                                                        .overflow_y_scrollbar()
                                                        .child(v_flex().gap_0p5().children(
                                                            attach_files_preview
                                                                .iter()
                                                                .enumerate()
                                                                .map(|(idx, f)| {
                                                                    let rel = f.rel_path.clone();
                                                                    let cb = Rc::clone(&on_att);
                                                                    h_flex()
                                                                        .id(("attach-pop-f", idx))
                                                                        .cursor_pointer()
                                                                        .px_2()
                                                                        .py_1()
                                                                        .rounded_sm()
                                                                        .hover(|s| {
                                                                            s.bg(p_copy
                                                                                .card_hover_bg)
                                                                        })
                                                                        .items_center()
                                                                        .gap_1p5()
                                                                        .on_click(
                                                                            move |_, window, cx| {
                                                                                cb(
                                                                                    rel.clone(),
                                                                                    false,
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )
                                                                        .child(
                                                                            Icon::new(
                                                                                IconName::File,
                                                                            )
                                                                            .xsmall()
                                                                            .text_color(
                                                                                p_copy.fg_muted,
                                                                            ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .font_family(
                                                                                    MONO_FONT_FAMILY,
                                                                                )
                                                                                .text_xs()
                                                                                .text_color(
                                                                                    p_copy.fg,
                                                                                )
                                                                                .truncate()
                                                                                .child(
                                                                                    f.rel_path
                                                                                        .clone(),
                                                                                ),
                                                                        )
                                                                }),
                                                        ))
                                                        .into_any_element()
                                                })
                                        }),
                                )
                                .child(
                                    // Searchable Grouped Model Popover
                                    Popover::new("composer-model-popover")
                                        .anchor(Anchor::BottomLeft)
                                        .offset(px(6.))
                                        .track_focus(props.model_search_focus_handle)
                                        .open(props.model_popover_open)
                                        .on_open_change(move |open: &bool, window, cx| {
                                            on_model_open_change(*open, window, cx);
                                        })
                                        .trigger(
                                            Button::new("composer-model-btn")
                                                .secondary()
                                                .small()
                                                .min_h(px(30.))
                                                .px_2p5()
                                                .dropdown_caret(true)
                                                .bg(p.card_bg)
                                                .border_color(p.border_strong)
                                                .text_size(px(FONT_SIZE_UI))
                                                .icon(Icon::new(IconName::Cpu))
                                                .label(truncate_label(&model_label, 22)),
                                        )
                                        .content(move |_, _, _| {
                                            render_model_popover_content(
                                                &model_search_input,
                                                &model_list_scroll_handle,
                                                &filtered_models,
                                                &favorites_owned,
                                                &recents_owned,
                                                model_is_searching,
                                                cur_provider_owned.as_deref(),
                                                cur_model_owned.as_deref(),
                                                model_selected_idx,
                                                locale,
                                                &p_copy,
                                                &on_select_model,
                                                &on_toggle_fav,
                                                &on_model_nav,
                                            )
                                        }),
                                )
                                .when(show_thinking, |row| {
                                    // Thinking Depth Popover (no blind cycling!)
                                    row.child(
                                        Popover::new("composer-thinking-popover")
                                            .anchor(Anchor::BottomLeft)
                                            .offset(px(6.))
                                            .open(props.thinking_popover_open)
                                            .on_open_change(move |open: &bool, window, cx| {
                                                on_think_open_change(*open, window, cx);
                                            })
                                            .trigger(
                                                Button::new("composer-thinking-btn")
                                                    .secondary()
                                                    .small()
                                                    .min_h(px(30.))
                                                    .px_2p5()
                                                    .dropdown_caret(true)
                                                    .bg(p.card_bg)
                                                    .border_color(p.border_strong)
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .icon(Icon::new(IconName::Asterisk))
                                                    .label(format!(
                                                        "{}: {}",
                                                        t.composer_thinking_prefix,
                                                        thinking_level_label(current_thinking, t)
                                                    )),
                                            )
                                            .content(move |_, _, _| {
                                                let t_inner = strings(locale);
                                                let on_pick = Rc::clone(&on_set_thinking);
                                                v_flex()
                                                    .w(px(196.))
                                                    .p_1()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .px_2()
                                                            .py_1()
                                                            .text_size(px(FONT_SIZE_META))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(p_copy.fg_muted)
                                                            .child(t_inner.composer_thinking_title),
                                                    )
                                                    .children(
                                                        supported_thinking
                                                            .iter()
                                                            .copied()
                                                            .enumerate()
                                                            .map(|(idx, lvl)| {
                                                                let active =
                                                                    lvl == current_thinking;
                                                                let cb = Rc::clone(&on_pick);
                                                                h_flex()
                                                                    .id(("think-opt", idx))
                                                                    .cursor_pointer()
                                                                    .min_h(px(28.))
                                                                    .px_2p5()
                                                                    .py_1()
                                                                    .rounded_md()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .bg(if active {
                                                                        p_copy.accent_soft
                                                                    } else {
                                                                        transparent_black()
                                                                    })
                                                                    .border_1()
                                                                    .border_color(if active {
                                                                        p_copy.accent
                                                                    } else {
                                                                        transparent_black()
                                                                    })
                                                                    .hover(|s| {
                                                                        s.bg(p_copy.card_hover_bg)
                                                                    })
                                                                    .text_size(px(FONT_SIZE_UI))
                                                                    .font_weight(if active {
                                                                        FontWeight::SEMIBOLD
                                                                    } else {
                                                                        FontWeight::NORMAL
                                                                    })
                                                                    .text_color(if active {
                                                                        p_copy.fg
                                                                    } else {
                                                                        p_copy.fg_secondary
                                                                    })
                                                                    .on_click(
                                                                        move |_, window, cx| {
                                                                            cb(lvl, window, cx);
                                                                        },
                                                                    )
                                                                    .child(thinking_level_label(
                                                                        lvl, t_inner,
                                                                    ))
                                                                    .when(active, |el| {
                                                                        el.child(
                                                                            Icon::new(
                                                                                IconName::Check,
                                                                            )
                                                                            .xsmall()
                                                                            .text_color(
                                                                                p_copy.accent,
                                                                            ),
                                                                        )
                                                                    })
                                                            }),
                                                    )
                                            }),
                                    )
                                })
                                .child(
                                    // Permission Mode Popover (`Shift+Tab` + click pill)
                                    Popover::new("composer-permission-popover")
                                        .anchor(Anchor::BottomLeft)
                                        .offset(px(6.))
                                        .open(props.permission_popover_open)
                                        .on_open_change(move |open: &bool, window, cx| {
                                            on_perm_open_change(*open, window, cx);
                                        })
                                        .trigger(
                                            Button::new("composer-permission-btn")
                                                .secondary()
                                                .small()
                                                .min_h(px(30.))
                                                .px_2p5()
                                                .dropdown_caret(true)
                                                .bg(p.card_bg)
                                                .border_color(if current_approval
                                                    == ApprovalModePreset::FullAuto
                                                {
                                                    p.danger_border
                                                } else {
                                                    p.border_strong
                                                })
                                                .text_size(px(FONT_SIZE_UI))
                                                .icon(
                                                    Icon::new(if current_approval
                                                        == ApprovalModePreset::FullAuto
                                                    {
                                                        IconName::TriangleAlert
                                                    } else {
                                                        IconName::CircleCheck
                                                    })
                                                    .text_color(mode_color),
                                                )
                                                .label(mode_label),
                                        )
                                        .content(move |_, _, _| {
                                            let t_inner = strings(locale);
                                            let on_pick = Rc::clone(&on_set_approval);
                                            v_flex()
                                                .w(px(276.))
                                                .p_1()
                                                .gap_1()
                                                .child(
                                                    h_flex()
                                                        .px_2()
                                                        .py_1()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_META))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(p_copy.fg_muted)
                                                                .child(
                                                                    t_inner
                                                                        .composer_permission_title,
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(MONO_FONT_FAMILY)
                                                                .text_size(px(FONT_SIZE_META))
                                                                .text_color(p_copy.fg_muted)
                                                                .child("⇧Tab"),
                                                        ),
                                                )
                                                .children(
                                                    [
                                                        ApprovalModePreset::Ask,
                                                        ApprovalModePreset::AutoEdit,
                                                        ApprovalModePreset::ReadOnly,
                                                        ApprovalModePreset::FullAuto,
                                                    ]
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(idx, mode)| {
                                                        let active = mode == current_approval;
                                                        let (lbl, desc) =
                                                            approval_mode_label(mode, t_inner);
                                                        let cb = Rc::clone(&on_pick);
                                                        v_flex()
                                                            .id(("perm-opt", idx))
                                                            .cursor_pointer()
                                                            .px_2p5()
                                                            .py_1p5()
                                                            .gap_0p5()
                                                            .rounded_md()
                                                            .bg(if active {
                                                                p_copy.accent_soft
                                                            } else {
                                                                transparent_black()
                                                            })
                                                            .border_1()
                                                            .border_color(if active {
                                                                p_copy.accent
                                                            } else {
                                                                transparent_black()
                                                            })
                                                            .hover(|s| s.bg(p_copy.card_hover_bg))
                                                            .on_click(move |_, window, cx| {
                                                                cb(mode, window, cx);
                                                            })
                                                            .child(
                                                                h_flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(
                                                                                FONT_SIZE_UI,
                                                                            ))
                                                                            .font_weight(
                                                                                if active {
                                                                                    FontWeight::SEMIBOLD
                                                                                } else {
                                                                                    FontWeight::MEDIUM
                                                                                },
                                                                            )
                                                                            .text_color(if mode
                                                                                == ApprovalModePreset::FullAuto
                                                                            {
                                                                                p_copy.danger_fg
                                                                            } else {
                                                                                p_copy.fg
                                                                            })
                                                                            .child(lbl),
                                                                    )
                                                                    .when(active, |el| {
                                                                        el.child(
                                                                            Icon::new(
                                                                                IconName::Check,
                                                                            )
                                                                            .xsmall()
                                                                            .text_color(
                                                                                p_copy.accent,
                                                                            ),
                                                                        )
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(FONT_SIZE_META))
                                                                    .text_color(p_copy.fg_muted)
                                                                    .child(desc),
                                                            )
                                                    }),
                                                )
                                        }),
                                )
                                .child(
                                    // Clickable mini context waterline bar -> Inspector Tab 2
                                    h_flex()
                                        .id("composer-context-waterline")
                                        .cursor_pointer()
                                        .min_h(px(30.))
                                        .items_center()
                                        .gap_1p5()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(if usage_ratio >= 0.85 {
                                            p.danger_bg
                                        } else if usage_ratio >= 0.65 {
                                            p.approval_bg
                                        } else {
                                            p.card_bg
                                        })
                                        .border_1()
                                        .border_color(if usage_ratio >= 0.85 {
                                            p.danger_border
                                        } else if usage_ratio >= 0.65 {
                                            p.approval_border
                                        } else {
                                            p.border_strong
                                        })
                                        .hover(|s| s.bg(p.card_hover_bg))
                                        .on_click(move |_, window, cx| {
                                            on_open_ctx(window, cx);
                                        })
                                        .child(
                                            div()
                                                .w(px(40.))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(p.ctx_track)
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(px(40.0 * usage_ratio.clamp(0.0, 1.0)))
                                                        .rounded_full()
                                                        .bg(waterline_color),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(FONT_SIZE_META))
                                                .font_weight(if usage_ratio >= 0.65 {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if usage_ratio >= 0.85 {
                                                    p.danger_fg
                                                } else if usage_ratio >= 0.65 {
                                                    p.approval_fg
                                                } else {
                                                    p.fg_secondary
                                                })
                                                .child(waterline_label),
                                        ),
                                ),
                        )
                        .child(
                            // Right fixed action cluster: Stop (Esc) + Send never wrap to the left.
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1p5()
                                .when(is_streaming, |actions| {
                                    actions.child(
                                        h_flex()
                                            .id("composer-stop-btn")
                                            .cursor_pointer()
                                            .min_h(px(30.))
                                            .items_center()
                                            .gap_1p5()
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(p.danger_bg)
                                            .border_1()
                                            .border_color(p.danger_fg)
                                            .hover(|s| s.bg(p.danger_border))
                                            .text_size(px(FONT_SIZE_UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.danger_fg)
                                            .on_click(move |_, window, cx| {
                                                on_abort(window, cx);
                                            })
                                            .child(
                                                Icon::new(IconName::Square)
                                                    .xsmall()
                                                    .text_color(p.danger_fg),
                                            )
                                            .child(t.composer_stop_esc),
                                    )
                                })
                                .child({
                                    let is_starting_new =
                                        props.is_starting_session && !props.has_session;
                                    let send_label = if is_starting_new {
                                        loc(props.locale, "启动中…", "Starting…")
                                    } else if is_streaming {
                                        match effective_streaming_mode {
                                            PromptMode::Steer => {
                                                loc(props.locale, "插话引导", "Steer")
                                            }
                                            PromptMode::FollowUp => {
                                                loc(props.locale, "排入追加", "Queue")
                                            }
                                            PromptMode::Normal => t.composer_send,
                                        }
                                    } else if props.has_session {
                                        t.composer_send
                                    } else {
                                        t.composer_start_and_send
                                    };
                                    let send_tip = if is_starting_new {
                                        loc(
                                            props.locale,
                                            "会话正在启动，就绪后即可发送",
                                            "Session is starting; you can send once ready",
                                        )
                                    } else if props.send_on_enter {
                                        t.composer_hint_enter
                                    } else {
                                        t.composer_hint_cmd_enter
                                    };
                                    let hover_bg = p.primary_btn_hover_bg;
                                    h_flex()
                                        .id("composer-send-btn")
                                        .min_h(px(30.))
                                        .items_center()
                                        .gap_1p5()
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(if is_starting_new {
                                            p.selected_bg
                                        } else {
                                            p.primary_btn_bg
                                        })
                                        .border_1()
                                        .border_color(if is_starting_new {
                                            p.border_strong
                                        } else {
                                            p.primary_btn_bg
                                        })
                                        .text_size(px(FONT_SIZE_UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_starting_new {
                                            p.fg_secondary
                                        } else {
                                            p.primary_btn_fg
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(send_tip).build(window, cx)
                                        })
                                        .when(is_starting_new, |el| {
                                            el.cursor(CursorStyle::Arrow)
                                        })
                                        .when(!is_starting_new, |el| {
                                            el.cursor_pointer()
                                                .hover(move |s| s.bg(hover_bg))
                                                .on_click(move |_, window, cx| {
                                                    on_send(window, cx);
                                                })
                                        })
                                        .child(
                                            Icon::new(if is_starting_new {
                                                IconName::LoaderCircle
                                            } else {
                                                IconName::ArrowUp
                                            })
                                            .small()
                                            .text_color(if is_starting_new {
                                                p.accent
                                            } else {
                                                p.primary_btn_fg
                                            }),
                                        )
                                        .child(send_label)
                                }),
                        ),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_model_popover_content(
    search_input: &Entity<InputState>,
    scroll_handle: &ScrollHandle,
    models: &[ModelOption],
    favorites: &[ModelSelection],
    recents: &[ModelSelection],
    is_searching: bool,
    current_provider: Option<&str>,
    current_model: Option<&str>,
    highlighted_index: usize,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    on_select: &UiArg2Callback<String, String>,
    on_toggle_fav: &UiArg2Callback<String, String>,
    on_nav: &UiArgCallback<isize>,
) -> AnyElement {
    let t = strings(locale);
    let is_fav = |prov: &str, id: &str| {
        favorites
            .iter()
            .any(|f| f.provider == prov && f.model_id == id)
    };
    let is_selected = |prov: &str, id: &str| {
        current_model == Some(id) && (current_provider.is_none() || current_provider == Some(prov))
    };

    let mut seen: std::collections::HashSet<(&str, &str)> = std::collections::HashSet::new();
    let mut flat_search_list: Vec<&ModelOption> = Vec::new();
    let mut fav_list: Vec<&ModelOption> = Vec::new();
    let mut recent_list: Vec<&ModelOption> = Vec::new();
    let mut by_provider: BTreeMap<String, Vec<&ModelOption>> = BTreeMap::new();

    if is_searching {
        for m in models {
            if seen.insert((m.provider.as_str(), m.model_id.as_str())) {
                flat_search_list.push(m);
            }
        }
    } else {
        for m in models {
            if is_fav(&m.provider, &m.model_id)
                && seen.insert((m.provider.as_str(), m.model_id.as_str()))
            {
                fav_list.push(m);
            }
        }
        for r in recents.iter() {
            if let Some(m) = models
                .iter()
                .find(|m| m.provider == r.provider && m.model_id == r.model_id)
                && seen.insert((m.provider.as_str(), m.model_id.as_str()))
            {
                recent_list.push(m);
                if recent_list.len() >= 5 {
                    break;
                }
            }
        }
        for m in models {
            if seen.insert((m.provider.as_str(), m.model_id.as_str())) {
                by_provider
                    .entry(if m.provider.is_empty() {
                        String::new()
                    } else {
                        m.provider.clone()
                    })
                    .or_default()
                    .push(m);
            }
        }
    }

    let total_rows = if is_searching {
        flat_search_list.len()
    } else {
        fav_list.len() + recent_list.len() + by_provider.values().map(Vec::len).sum::<usize>()
    };
    let clamped_highlight = if total_rows == 0 {
        0
    } else {
        highlighted_index.min(total_rows.saturating_sub(1))
    };

    let mut row_id = 0usize;
    let mut section_count = 0usize;
    let footer_hint = if is_searching {
        match locale {
            ResolvedLocale::ZhCn => format!("匹配 {total_rows} 个模型 · ↑↓ 移动 · Enter 切换"),
            ResolvedLocale::EnUs => {
                format!("{total_rows} matching · ↑↓ Move · Enter Switch")
            }
        }
    } else {
        match locale {
            ResolvedLocale::ZhCn => format!("共 {total_rows} 个模型 · ↑↓ 移动 · Enter 切换"),
            ResolvedLocale::EnUs => format!("{total_rows} models · ↑↓ Move · Enter Switch"),
        }
    };
    let mut list_col = v_flex()
        .id("composer-model-list-scroll")
        .max_h(px(260.))
        .pr_1()
        .gap_1()
        .overflow_y_scroll()
        .track_scroll(scroll_handle);

    if total_rows == 0 {
        list_col = list_col.child(
            div()
                .px_2p5()
                .py_4()
                .text_size(px(FONT_SIZE_UI))
                .text_color(p.fg_muted)
                .child(t.composer_model_empty),
        );
    } else if is_searching {
        for m in flat_search_list {
            list_col = list_col.child(render_model_row(
                row_id,
                m,
                is_selected(&m.provider, &m.model_id),
                row_id == clamped_highlight,
                is_fav(&m.provider, &m.model_id),
                locale,
                p,
                on_select,
                on_toggle_fav,
            ));
            row_id += 1;
        }
    } else {
        if !fav_list.is_empty() {
            list_col = list_col.child(model_section_header(
                t.composer_model_favorites,
                section_count > 0,
                p,
            ));
            section_count += 1;
            for m in fav_list {
                list_col = list_col.child(render_model_row(
                    row_id,
                    m,
                    is_selected(&m.provider, &m.model_id),
                    row_id == clamped_highlight,
                    true,
                    locale,
                    p,
                    on_select,
                    on_toggle_fav,
                ));
                row_id += 1;
            }
        }
        if !recent_list.is_empty() {
            list_col = list_col.child(model_section_header(
                t.composer_model_recent,
                section_count > 0,
                p,
            ));
            section_count += 1;
            for m in recent_list {
                list_col = list_col.child(render_model_row(
                    row_id,
                    m,
                    is_selected(&m.provider, &m.model_id),
                    row_id == clamped_highlight,
                    is_fav(&m.provider, &m.model_id),
                    locale,
                    p,
                    on_select,
                    on_toggle_fav,
                ));
                row_id += 1;
            }
        }
        for (prov, items) in by_provider {
            let header = if prov.is_empty() {
                t.composer_provider_default
            } else {
                prov.as_str()
            };
            list_col = list_col.child(model_section_header(header, section_count > 0, p));
            section_count += 1;
            for m in items {
                list_col = list_col.child(render_model_row(
                    row_id,
                    m,
                    is_selected(&m.provider, &m.model_id),
                    row_id == clamped_highlight,
                    is_fav(&m.provider, &m.model_id),
                    locale,
                    p,
                    on_select,
                    on_toggle_fav,
                ));
                row_id += 1;
            }
        }
    }

    let on_nav_up = Rc::clone(on_nav);
    let on_nav_down = Rc::clone(on_nav);
    let on_nav_cb = Rc::clone(on_nav);
    v_flex()
        .w(px(404.))
        .max_w(relative(0.92))
        .p_1()
        .gap_2()
        // Intercept MoveUp/MoveDown in GPUI capture phase BEFORE `InputState`'s bubble-phase
        // keybindings consume the arrow keys (which would otherwise bypass `capture_key_down`).
        .capture_action(move |_: &MoveUp, window, cx| {
            on_nav_up(-1, window, cx);
            cx.stop_propagation();
        })
        .capture_action(move |_: &MoveDown, window, cx| {
            on_nav_down(1, window, cx);
            cx.stop_propagation();
        })
        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
            let key = event.keystroke.key.as_str();
            if key == "up" && !event.keystroke.modifiers.modified() {
                on_nav_cb(-1, window, cx);
                cx.stop_propagation();
            } else if key == "down" && !event.keystroke.modifiers.modified() {
                on_nav_cb(1, window, cx);
                cx.stop_propagation();
            }
        })
        .child(Input::new(search_input).small())
        .child(
            div()
                .relative()
                .overflow_hidden()
                .child(list_col)
                .vertical_scrollbar(scroll_handle),
        )
        .child(
            h_flex()
                .pt_1p5()
                .px_1p5()
                .border_t_1()
                .border_color(p.border_subtle)
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(FONT_SIZE_META))
                        .text_color(p.fg_secondary)
                        .child(footer_hint),
                ),
        )
        .into_any_element()
}

fn model_section_header(title: &str, with_divider: bool, p: &CockpitPalette) -> impl IntoElement {
    div()
        .px_2p5()
        .pt(if with_divider { px(8.) } else { px(4.) })
        .pb_1()
        .when(with_divider, |el| {
            el.mt_1().border_t_1().border_color(p.border_subtle)
        })
        .text_size(px(FONT_SIZE_META))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.fg_secondary)
        .child(title.to_owned())
}

#[allow(clippy::too_many_arguments)]
fn render_model_row(
    idx: usize,
    m: &ModelOption,
    selected: bool,
    highlighted: bool,
    starred: bool,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    on_select: &UiArg2Callback<String, String>,
    on_toggle_fav: &UiArg2Callback<String, String>,
) -> impl IntoElement {
    let t = strings(locale);
    let prov = m.provider.clone();
    let mid = m.model_id.clone();
    let prov_fav = m.provider.clone();
    let mid_fav = m.model_id.clone();
    let select_cb = Rc::clone(on_select);
    let fav_cb = Rc::clone(on_toggle_fav);
    let supports_thinking = m.supports_thinking || !m.thinking_levels.is_empty();
    let provider_badge = if m.provider.is_empty() {
        t.composer_provider_default.to_owned()
    } else {
        m.provider.clone()
    };

    // Clearly separate "Active model" (accent surface + explicit 当前/Active badge) from
    // "Keyboard focus" (neutral hover surface + crisp subtle border) so focus never looks active.
    v_flex()
        .id(("model-row", idx))
        .cursor_pointer()
        .px_2p5()
        .py_2()
        .gap_1()
        .rounded_md()
        .bg(if selected {
            p.accent_soft
        } else if highlighted {
            p.card_hover_bg
        } else {
            transparent_black()
        })
        .border_1()
        .border_color(if selected {
            p.accent
        } else if highlighted {
            p.border_strong
        } else {
            transparent_black()
        })
        .hover(|s| if selected { s } else { s.bg(p.card_hover_bg) })
        .on_click(move |_, window, cx| {
            select_cb(prov.clone(), mid.clone(), window, cx);
        })
        .child(
            // Line 1: human-readable display name + explicit Active pill + generous star button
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
                            div()
                                .text_size(px(FONT_SIZE_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if selected { p.accent } else { p.fg })
                                .truncate()
                                .child(m.display_name.clone()),
                        )
                        .when(selected, |row| {
                            row.child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_0p5()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(p.success_bg)
                                    .border_1()
                                    .border_color(p.success_fg)
                                    .child(
                                        Icon::new(IconName::Check)
                                            .xsmall()
                                            .text_color(p.success_fg),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.success_fg)
                                            .child(loc(locale, "当前", "Active")),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .id(("model-star", idx))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(30.))
                        .flex_shrink_0()
                        .rounded_md()
                        .hover(|s| s.bg(p.selected_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            fav_cb(prov_fav.clone(), mid_fav.clone(), window, cx);
                        })
                        .child(
                            Icon::new(if starred {
                                IconName::StarFill
                            } else {
                                IconName::Star
                            })
                            .small()
                            .text_color(if starred {
                                p.approval_fg
                            } else {
                                p.fg_muted
                            }),
                        ),
                ),
        )
        .child(
            // Line 2: provider tag + monospace model_id + context window + thinking badge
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
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py(px(1.))
                                .rounded_sm()
                                .bg(p.sidebar_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.fg_secondary)
                                .child(provider_badge),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(FONT_SIZE_META))
                                .text_color(p.fg_muted)
                                .truncate()
                                .child(m.model_id.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .flex_shrink_0()
                        .when_some(m.context_window, |row, ctx_win| {
                            row.child(
                                div()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded_sm()
                                    .bg(p.sidebar_bg)
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(11.))
                                    .text_color(p.fg_secondary)
                                    .child(format_model_context_badge(ctx_win)),
                            )
                        })
                        .when(supports_thinking, |row| {
                            row.child(
                                h_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded_sm()
                                    .bg(p.accent_soft)
                                    .text_size(px(11.))
                                    .text_color(p.accent)
                                    .child(
                                        Icon::new(IconName::Asterisk).xsmall().text_color(p.accent),
                                    )
                                    .child(t.composer_model_thinking_tag),
                            )
                        }),
                ),
        )
}

fn render_composer_approval_card(
    item: &ApprovalInboxItem,
    total_for_session: usize,
    approval_inputs: &HashMap<String, Entity<InputState>>,
    locale: ResolvedLocale,
    p: &CockpitPalette,
    on_resolve: &UiArg2Callback<SessionId, ApprovalDecision>,
    on_submit_reply: &UiArg3Callback<SessionId, String, ApprovalKind>,
) -> impl IntoElement {
    let t = strings(locale);
    let req = &item.request;
    let is_select = req.kind == ApprovalKind::ExtensionSelect;
    let is_input = req.kind == ApprovalKind::ExtensionInput;

    let sid_once = req.session_id.clone();
    let rid_once = req.id.clone();
    let cb_once = Rc::clone(on_resolve);

    let sid_always = req.session_id.clone();
    let rid_always = req.id.clone();
    let cb_always = Rc::clone(on_resolve);

    let sid_deny = req.session_id.clone();
    let rid_deny = req.id.clone();
    let cb_deny = Rc::clone(on_resolve);

    let sid_reply = req.session_id.clone();
    let rid_reply = req.id.clone();
    let kind_reply = req.kind;
    let cb_reply = Rc::clone(on_submit_reply);

    let dedicated_input = approval_inputs.get(&req.id);

    v_flex()
        .w_full()
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(p.card_bg)
        .border_1()
        .border_color(p.approval_border)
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
                            Icon::new(IconName::TriangleAlert)
                                .xsmall()
                                .text_color(p.approval_fg),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.approval_fg)
                                .child(if total_for_session > 1 {
                                    format!("{} (1/{total_for_session})", t.approval_pending_banner)
                                } else {
                                    t.approval_pending_banner.to_owned()
                                }),
                        ),
                )
                .when_some(req.timeout_ms, |hdr, ms| {
                    hdr.child(
                        div()
                            .text_xs()
                            .text_color(p.fg_muted)
                            .child(format!("{}s", ms / 1000)),
                    )
                }),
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
                        let resolve = Rc::clone(on_resolve);
                        Button::new(("composer-appr-opt", opt_idx))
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
        .when_some(dedicated_input.filter(|_| !is_select), |card, input_ent| {
            card.child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(input_ent).xsmall()),
                    )
                    .child(
                        Button::new("composer-appr-reply-send")
                            .secondary()
                            .xsmall()
                            .label(if is_input {
                                t.approval_reply
                            } else {
                                t.approval_deny_with_note
                            })
                            .on_click(move |_, window, cx| {
                                cb_reply(
                                    sid_reply.clone(),
                                    rid_reply.clone(),
                                    kind_reply,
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
                    Button::new("composer-appr-cancel")
                        .danger()
                        .xsmall()
                        .label(t.approval_cancel)
                        .on_click(move |_, window, cx| {
                            cb_deny(
                                sid_deny.clone(),
                                ApprovalDecision {
                                    request_id: rid_deny.clone(),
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
                    Button::new("composer-appr-once")
                        .primary()
                        .xsmall()
                        .icon(Icon::new(IconName::Check))
                        .label(t.approval_approve)
                        .on_click(move |_, window, cx| {
                            cb_once(
                                sid_once.clone(),
                                ApprovalDecision {
                                    request_id: rid_once.clone(),
                                    outcome: ApprovalOutcome::ApproveOnce,
                                },
                                window,
                                cx,
                            );
                        }),
                )
                .when(req.kind != ApprovalKind::ExtensionConfirm, |row| {
                    row.child(
                        Button::new("composer-appr-always")
                            .secondary()
                            .xsmall()
                            .label(t.approval_approve_always)
                            .on_click(move |_, window, cx| {
                                cb_always(
                                    sid_always.clone(),
                                    ApprovalDecision {
                                        request_id: rid_always.clone(),
                                        outcome: ApprovalOutcome::ApproveSession,
                                    },
                                    window,
                                    cx,
                                );
                            }),
                    )
                })
                .child(
                    Button::new("composer-appr-deny")
                        .danger()
                        .xsmall()
                        .label(t.approval_deny)
                        .on_click(move |_, window, cx| {
                            cb_deny(
                                sid_deny.clone(),
                                ApprovalDecision {
                                    request_id: rid_deny.clone(),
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

fn truncate_label(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
mod tests {
    use super::{
        effective_thinking_levels, extract_at_mention_query, format_explicit_context_label,
        format_tokens_compact, fuzzy_filter_models, fuzzy_filter_workspace_files,
        strip_trailing_at_mention,
    };
    use crate::commands::ModelOption;
    use amazme_core::{DesktopContext, TextSelectionRange, ThinkingLevel, WorkspaceFileItem};
    use std::path::PathBuf;

    #[test]
    fn at_mention_extraction_and_stripping_handle_edge_cases() {
        assert_eq!(extract_at_mention_query("fix @src/main"), Some("src/main"));
        assert_eq!(extract_at_mention_query("@"), Some(""));
        assert_eq!(extract_at_mention_query("email user@example.com"), None);
        assert_eq!(extract_at_mention_query("hello @file done"), None);
        assert_eq!(strip_trailing_at_mention("inspect @src/lib.rs"), "inspect");
        // Prompts containing emails or decorators MUST NOT be destroyed by `+` attach or stripping.
        assert_eq!(
            strip_trailing_at_mention("send report to alice@example.com"),
            "send report to alice@example.com"
        );
        assert_eq!(
            strip_trailing_at_mention("check @tokio::main and @Override in code"),
            "check @tokio::main and @Override in code"
        );
    }

    #[test]
    fn fuzzy_model_and_file_matching_rank_best_hits_first() {
        let models = vec![
            ModelOption::new("anthropic", "claude-sonnet-4", "Claude Sonnet 4"),
            ModelOption::new("openai", "gpt-5", "GPT-5"),
            ModelOption::new("deepseek", "deepseek-reasoner", "DeepSeek Reasoner"),
        ];
        let hits = fuzzy_filter_models(&models, "snnt");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].model_id, "claude-sonnet-4");

        let files = vec![
            WorkspaceFileItem {
                rel_path: "crates/amazme-ui/src/composer.rs".to_owned(),
                is_dir: false,
                size_bytes: 100,
            },
            WorkspaceFileItem {
                rel_path: "crates/amazme-ui/src/cockpit.rs".to_owned(),
                is_dir: false,
                size_bytes: 200,
            },
            WorkspaceFileItem {
                rel_path: "crates/amazme-ui/src".to_owned(),
                is_dir: true,
                size_bytes: 0,
            },
        ];
        let f_hits = fuzzy_filter_workspace_files(&files, "comp", 5);
        assert_eq!(f_hits.len(), 1);
        assert_eq!(f_hits[0].rel_path, "crates/amazme-ui/src/composer.rs");
    }

    #[test]
    fn effective_thinking_levels_respects_real_model_and_session_support() {
        assert_eq!(
            effective_thinking_levels(&[ThinkingLevel::Low, ThinkingLevel::High], &[], None, true),
            vec![ThinkingLevel::Low, ThinkingLevel::High]
        );
        assert!(effective_thinking_levels(&[], &[], Some(false), true).is_empty());
        assert!(effective_thinking_levels(&[], &[], None, false).is_empty());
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
    fn ordered_model_picker_items_matches_visual_sections_and_recent_cap() {
        let models: Vec<ModelOption> = (0..7)
            .map(|i| ModelOption::new("openai", format!("m-{i}"), format!("Model {i}")))
            .collect();
        // Include a duplicate favorite entry and overlapping recent entry to verify deduplication
        // across Favorites -> Recent -> Provider and recent cap of 5.
        let favorites = vec![
            super::ModelSelection::new("openai", "m-0"),
            super::ModelSelection::new("openai", "m-0"),
        ];
        let recents: Vec<super::ModelSelection> = (0..7)
            .map(|i| super::ModelSelection::new("openai", format!("m-{i}")))
            .collect();
        let ordered = super::ordered_model_picker_items(&models, &favorites, &recents, false);
        // Deduplicated: 1 favorite (m-0) + 5 recent (m-1..m-5) + 1 remaining provider row (m-6) = 7 unique rows.
        assert_eq!(ordered.len(), 7);
        assert_eq!(ordered[0].model_id, "m-0");
        assert_eq!(ordered[1].model_id, "m-1");
        assert_eq!(ordered[5].model_id, "m-5");
        assert_eq!(ordered[6].model_id, "m-6");

        // Direct child indices account for section headers:
        // [0]=FavHdr, [1]=m-0, [2]=RecHdr, [3..=7]=m-1..m-5, [8]=ProvHdr, [9]=m-6
        assert_eq!(
            super::model_picker_child_index(&models, &favorites, &recents, false, 0),
            Some(1)
        );
        assert_eq!(
            super::model_picker_child_index(&models, &favorites, &recents, false, 1),
            Some(3)
        );
        assert_eq!(
            super::model_picker_child_index(&models, &favorites, &recents, false, 5),
            Some(7)
        );
        assert_eq!(
            super::model_picker_child_index(&models, &favorites, &recents, false, 6),
            Some(9)
        );
        assert_eq!(
            super::model_picker_child_index(&models, &favorites, &recents, false, 7),
            None
        );

        // Search mode returns a flat deduplicated list with 1:1 child index and no section headers.
        let searched = super::ordered_model_picker_items(&models[..1], &favorites, &recents, true);
        assert_eq!(searched.len(), 1);
        assert_eq!(
            super::model_picker_child_index(&models[..1], &favorites, &recents, true, 0),
            Some(0)
        );
        assert_eq!(
            super::model_picker_child_index(&models[..1], &favorites, &recents, true, 1),
            None
        );
    }

    #[test]
    fn token_formatter_scales_cleanly() {
        assert_eq!(format_tokens_compact(512), "512");
        assert_eq!(format_tokens_compact(24_500), "24.5k");
        assert_eq!(format_tokens_compact(1_250_000), "1.2M");
        assert_eq!(super::format_model_context_badge(200_000), "200K");
        assert_eq!(super::format_model_context_badge(128_000), "128K");
        assert_eq!(super::format_model_context_badge(1_000_000), "1M");
        assert_eq!(super::format_model_context_badge(1_500_000), "1.5M");
    }
}
