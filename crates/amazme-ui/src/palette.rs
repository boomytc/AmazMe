//! `⌘K` Command Palette registry, fuzzy filtering, and GPUI modal overlay.

use std::rc::Rc;

use amazme_core::{
    DiscoveredHarness, HarnessKind, HarnessProtocol, LanguagePreference, ResolvedLocale, SessionId,
    SessionStatus, SessionSummary,
};
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    command::{Command, CommandGroup, CommandItem, CommandState},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{InspectorTab, SettingsTab};
use crate::i18n::{LocaleTable, strings};
use crate::theme::{
    CockpitPalette, FONT_SIZE_META, FONT_SIZE_UI, MONO_FONT_FAMILY, harness_short_label,
};

/// Category grouping commands inside the `⌘K` palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaletteCategory {
    Sessions,
    Navigation,
    Inspector,
    Workspace,
    Appearance,
}

impl PaletteCategory {
    pub fn label_localized(self, t: &LocaleTable) -> &'static str {
        match self {
            Self::Sessions => t.palette_cat_sessions,
            Self::Navigation => t.palette_cat_navigation,
            Self::Inspector => t.palette_cat_inspector,
            Self::Workspace => t.palette_cat_workspace,
            Self::Appearance => t.palette_cat_appearance,
        }
    }

    pub const ORDER: &'static [Self] = &[
        Self::Sessions,
        Self::Navigation,
        Self::Inspector,
        Self::Workspace,
        Self::Appearance,
    ];
}

/// Concrete action triggered when a command palette entry is confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    CreateSession(HarnessKind),
    SelectSession(SessionId),
    CloseActiveSession,
    OpenSettings(Option<SettingsTab>),
    OpenModelPicker,
    AddWorkspace,
    FocusComposer,
    SwitchLanguage(LanguagePreference),
    ToggleTheme,
    ToggleSidebar,
    ToggleInspector,
    OpenInspectorTab(InspectorTab),
    CompactActiveSession,
    AbortActiveSession,
    RefreshGitDiff,
    RefreshHarnesses,
}

/// Single searchable entry in the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCommand {
    pub id: String,
    pub category: PaletteCategory,
    pub title: String,
    pub subtitle: Option<String>,
    pub shortcut: Option<&'static str>,
    pub keywords: Vec<String>,
    pub action: PaletteAction,
}

/// Format a human-readable subtitle for a session switch entry without ever exposing raw UUIDs.
pub(crate) fn format_session_palette_subtitle(
    session: &SessionSummary,
    locale: ResolvedLocale,
) -> String {
    let mut parts = Vec::with_capacity(4);
    parts.push(harness_short_label(&session.harness));

    if let Some(dir_name) = session
        .workspace_path
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
    {
        parts.push(dir_name.to_owned());
    }

    let status_part = match session.status {
        SessionStatus::Idle => {
            if session.message_count > 0 {
                match locale {
                    ResolvedLocale::ZhCn => format!("{} 条消息", session.message_count),
                    ResolvedLocale::EnUs => {
                        if session.message_count == 1 {
                            "1 message".to_owned()
                        } else {
                            format!("{} messages", session.message_count)
                        }
                    }
                }
            } else {
                match locale {
                    ResolvedLocale::ZhCn => "已空闲".to_owned(),
                    ResolvedLocale::EnUs => "Idle".to_owned(),
                }
            }
        }
        SessionStatus::Streaming => match locale {
            ResolvedLocale::ZhCn => "生成中".to_owned(),
            ResolvedLocale::EnUs => "Streaming".to_owned(),
        },
        SessionStatus::AwaitingApproval => match locale {
            ResolvedLocale::ZhCn => "待审批".to_owned(),
            ResolvedLocale::EnUs => "Awaiting approval".to_owned(),
        },
        SessionStatus::Compacting => match locale {
            ResolvedLocale::ZhCn => "压缩中".to_owned(),
            ResolvedLocale::EnUs => "Compacting".to_owned(),
        },
        SessionStatus::Error => match locale {
            ResolvedLocale::ZhCn => "异常".to_owned(),
            ResolvedLocale::EnUs => "Error".to_owned(),
        },
        SessionStatus::Disconnected => match locale {
            ResolvedLocale::ZhCn => "已断开".to_owned(),
            ResolvedLocale::EnUs => "Disconnected".to_owned(),
        },
    };
    parts.push(status_part);

    if let Some(model) = session
        .model_id
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        parts.push(model.to_owned());
    }

    parts.join(" · ")
}

/// Build the full localized live command list from discovered harnesses, sessions, and active state.
pub fn build_palette_commands_localized(
    discovered: &[DiscoveredHarness],
    sessions: &[SessionSummary],
    active_session_id: Option<&SessionId>,
    can_compact: bool,
    can_abort: bool,
    locale: ResolvedLocale,
) -> Vec<PaletteCommand> {
    let t = strings(locale);
    let mut commands = vec![
        PaletteCommand {
            id: "new-session-pi".to_owned(),
            category: PaletteCategory::Sessions,
            title: format!(
                "{}Pi{}",
                t.sidebar_new_session_prefix, t.sidebar_new_session_suffix
            ),
            subtitle: Some(t.conv_card_pi_desc.to_owned()),
            shortcut: Some("⌘N"),
            keywords: vec![
                "pi".to_owned(),
                "new".to_owned(),
                "create".to_owned(),
                "session".to_owned(),
                "新建".to_owned(),
                "会话".to_owned(),
            ],
            action: PaletteAction::CreateSession(HarnessKind::Pi),
        },
        PaletteCommand {
            id: "new-session-dsh".to_owned(),
            category: PaletteCategory::Sessions,
            title: format!(
                "{}DeepSeek Harness{}",
                t.sidebar_new_session_prefix, t.sidebar_new_session_suffix
            ),
            subtitle: Some(t.conv_card_dsh_desc.to_owned()),
            shortcut: None,
            keywords: vec![
                "dsh".to_owned(),
                "deepseek".to_owned(),
                "sandbox".to_owned(),
                "new".to_owned(),
                "新建".to_owned(),
            ],
            action: PaletteAction::CreateSession(HarnessKind::DeepSeekHarness),
        },
    ];

    for h in discovered {
        if h.available && h.protocol == HarnessProtocol::Acp {
            let short = harness_short_label(&h.kind);
            commands.push(PaletteCommand {
                id: format!("new-session-acp-{}", short.to_lowercase()),
                category: PaletteCategory::Sessions,
                title: format!(
                    "{}{}{}",
                    t.sidebar_new_session_prefix, h.display_name, t.sidebar_new_session_suffix
                ),
                subtitle: Some(t.conv_card_acp_desc.to_owned()),
                shortcut: None,
                keywords: vec![
                    "acp".to_owned(),
                    "agent".to_owned(),
                    "new".to_owned(),
                    short.to_lowercase(),
                    h.display_name.to_lowercase(),
                ],
                action: PaletteAction::CreateSession(h.kind.clone()),
            });
        }
    }

    for session in sessions {
        let is_active = active_session_id == Some(&session.id);
        let badge = harness_short_label(&session.harness);
        let title = match locale {
            ResolvedLocale::ZhCn => {
                if is_active {
                    format!("切换到：{}（当前）", session.title)
                } else {
                    format!("切换到：{}", session.title)
                }
            }
            ResolvedLocale::EnUs => {
                if is_active {
                    format!("Switch to: {} (active)", session.title)
                } else {
                    format!("Switch to: {}", session.title)
                }
            }
        };
        let mut keywords = vec![
            "switch".to_owned(),
            "session".to_owned(),
            badge.to_lowercase(),
            session.title.to_lowercase(),
        ];
        if let Some(dir_name) = session
            .workspace_path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
        {
            keywords.push(dir_name.to_lowercase());
        }
        if let Some(model) = session.model_id.as_deref().filter(|m| !m.trim().is_empty()) {
            keywords.push(model.to_lowercase());
        }
        commands.push(PaletteCommand {
            id: format!("select-session-{}", session.id),
            category: PaletteCategory::Sessions,
            title,
            subtitle: Some(format_session_palette_subtitle(session, locale)),
            shortcut: None,
            keywords,
            action: PaletteAction::SelectSession(session.id.clone()),
        });
    }

    if active_session_id.is_some() {
        commands.push(PaletteCommand {
            id: "close-active-session".to_owned(),
            category: PaletteCategory::Sessions,
            title: t.palette_close_session.to_owned(),
            subtitle: Some(t.palette_close_session_sub.to_owned()),
            shortcut: Some("⌘W"),
            keywords: vec!["close".to_owned(), "session".to_owned(), "关闭".to_owned()],
            action: PaletteAction::CloseActiveSession,
        });
    }

    if can_compact {
        commands.push(PaletteCommand {
            id: "compact-session".to_owned(),
            category: PaletteCategory::Sessions,
            title: t.palette_compact.to_owned(),
            subtitle: Some(t.palette_compact_sub.to_owned()),
            shortcut: None,
            keywords: vec![
                "compact".to_owned(),
                "context".to_owned(),
                "tokens".to_owned(),
                "压缩".to_owned(),
            ],
            action: PaletteAction::CompactActiveSession,
        });
    }

    if can_abort {
        commands.push(PaletteCommand {
            id: "abort-session".to_owned(),
            category: PaletteCategory::Sessions,
            title: t.palette_abort.to_owned(),
            subtitle: Some(t.palette_abort_sub.to_owned()),
            shortcut: Some("Esc"),
            keywords: vec![
                "abort".to_owned(),
                "stop".to_owned(),
                "cancel".to_owned(),
                "停止".to_owned(),
            ],
            action: PaletteAction::AbortActiveSession,
        });
    }

    commands.extend([
        PaletteCommand {
            id: "switch-model".to_owned(),
            category: PaletteCategory::Navigation,
            title: t.palette_switch_model.to_owned(),
            subtitle: Some(t.palette_switch_model_sub.to_owned()),
            shortcut: Some("⌘/"),
            keywords: vec![
                "model".to_owned(),
                "provider".to_owned(),
                "llm".to_owned(),
                "模型".to_owned(),
            ],
            action: PaletteAction::OpenModelPicker,
        },
        PaletteCommand {
            id: "focus-composer".to_owned(),
            category: PaletteCategory::Navigation,
            title: t.palette_focus_composer.to_owned(),
            subtitle: Some(t.palette_focus_composer_sub.to_owned()),
            shortcut: Some("⌘L"),
            keywords: vec![
                "focus".to_owned(),
                "composer".to_owned(),
                "input".to_owned(),
            ],
            action: PaletteAction::FocusComposer,
        },
        PaletteCommand {
            id: "toggle-sidebar".to_owned(),
            category: PaletteCategory::Navigation,
            title: t.palette_toggle_sidebar.to_owned(),
            subtitle: Some(t.palette_toggle_sidebar_sub.to_owned()),
            shortcut: Some("⌘B"),
            keywords: vec!["sidebar".to_owned(), "left".to_owned(), "panel".to_owned()],
            action: PaletteAction::ToggleSidebar,
        },
        PaletteCommand {
            id: "toggle-inspector".to_owned(),
            category: PaletteCategory::Navigation,
            title: t.palette_toggle_inspector.to_owned(),
            subtitle: Some(t.palette_toggle_inspector_sub.to_owned()),
            shortcut: Some("⌘I"),
            keywords: vec![
                "inspector".to_owned(),
                "right".to_owned(),
                "panel".to_owned(),
            ],
            action: PaletteAction::ToggleInspector,
        },
        PaletteCommand {
            id: "inspector-diff".to_owned(),
            category: PaletteCategory::Inspector,
            title: t.palette_open_diff.to_owned(),
            subtitle: Some(t.palette_open_diff_sub.to_owned()),
            shortcut: None,
            keywords: vec![
                "diff".to_owned(),
                "files".to_owned(),
                "git".to_owned(),
                "patch".to_owned(),
            ],
            action: PaletteAction::OpenInspectorTab(InspectorTab::DiffFiles),
        },
        PaletteCommand {
            id: "inspector-context".to_owned(),
            category: PaletteCategory::Inspector,
            title: t.palette_open_context.to_owned(),
            subtitle: Some(t.palette_open_context_sub.to_owned()),
            shortcut: None,
            keywords: vec![
                "context".to_owned(),
                "tree".to_owned(),
                "fork".to_owned(),
                "budget".to_owned(),
            ],
            action: PaletteAction::OpenInspectorTab(InspectorTab::ContextTree),
        },
        PaletteCommand {
            id: "inspector-approvals".to_owned(),
            category: PaletteCategory::Inspector,
            title: t.palette_open_approvals.to_owned(),
            subtitle: Some(t.palette_open_approvals_sub.to_owned()),
            shortcut: None,
            keywords: vec![
                "approval".to_owned(),
                "inbox".to_owned(),
                "permission".to_owned(),
            ],
            action: PaletteAction::OpenInspectorTab(InspectorTab::Approvals),
        },
        PaletteCommand {
            id: "inspector-terminal".to_owned(),
            category: PaletteCategory::Inspector,
            title: t.palette_open_terminal.to_owned(),
            subtitle: Some(t.palette_open_terminal_sub.to_owned()),
            shortcut: Some("⌘J"),
            keywords: vec!["terminal".to_owned(), "pty".to_owned(), "shell".to_owned()],
            action: PaletteAction::OpenInspectorTab(InspectorTab::Terminal),
        },
        PaletteCommand {
            id: "add-workspace".to_owned(),
            category: PaletteCategory::Workspace,
            title: t.palette_add_workspace.to_owned(),
            subtitle: Some(t.palette_add_workspace_sub.to_owned()),
            shortcut: Some("⌘O"),
            keywords: vec![
                "workspace".to_owned(),
                "project".to_owned(),
                "folder".to_owned(),
                "open".to_owned(),
                "打开".to_owned(),
            ],
            action: PaletteAction::AddWorkspace,
        },
        PaletteCommand {
            id: "refresh-git-diff".to_owned(),
            category: PaletteCategory::Workspace,
            title: t.palette_refresh_diff.to_owned(),
            subtitle: Some(t.palette_refresh_diff_sub.to_owned()),
            shortcut: None,
            keywords: vec!["git".to_owned(), "diff".to_owned(), "refresh".to_owned()],
            action: PaletteAction::RefreshGitDiff,
        },
        PaletteCommand {
            id: "refresh-harnesses".to_owned(),
            category: PaletteCategory::Workspace,
            title: t.palette_refresh_harnesses.to_owned(),
            subtitle: Some(t.palette_refresh_harnesses_sub.to_owned()),
            shortcut: None,
            keywords: vec![
                "discover".to_owned(),
                "harness".to_owned(),
                "scan".to_owned(),
            ],
            action: PaletteAction::RefreshHarnesses,
        },
        PaletteCommand {
            id: "open-settings".to_owned(),
            category: PaletteCategory::Appearance,
            title: t.palette_open_settings.to_owned(),
            subtitle: Some(t.palette_open_settings_sub.to_owned()),
            shortcut: Some("⌘,"),
            keywords: vec![
                "settings".to_owned(),
                "preferences".to_owned(),
                "config".to_owned(),
                "api".to_owned(),
                "设置".to_owned(),
            ],
            action: PaletteAction::OpenSettings(None),
        },
        PaletteCommand {
            id: "toggle-theme".to_owned(),
            category: PaletteCategory::Appearance,
            title: t.palette_toggle_theme.to_owned(),
            subtitle: Some(t.palette_toggle_theme_sub.to_owned()),
            shortcut: Some("⌘⇧T"),
            keywords: vec![
                "theme".to_owned(),
                "dark".to_owned(),
                "light".to_owned(),
                "appearance".to_owned(),
                "主题".to_owned(),
            ],
            action: PaletteAction::ToggleTheme,
        },
        PaletteCommand {
            id: "switch-lang-zh".to_owned(),
            category: PaletteCategory::Appearance,
            title: t.palette_switch_zh.to_owned(),
            subtitle: Some("简体中文 (zh-CN)".to_owned()),
            shortcut: None,
            keywords: vec![
                "language".to_owned(),
                "chinese".to_owned(),
                "zh".to_owned(),
                "中文".to_owned(),
            ],
            action: PaletteAction::SwitchLanguage(LanguagePreference::ZhCn),
        },
        PaletteCommand {
            id: "switch-lang-en".to_owned(),
            category: PaletteCategory::Appearance,
            title: t.palette_switch_en.to_owned(),
            subtitle: Some("English (en-US)".to_owned()),
            shortcut: None,
            keywords: vec![
                "language".to_owned(),
                "english".to_owned(),
                "en".to_owned(),
                "英文".to_owned(),
            ],
            action: PaletteAction::SwitchLanguage(LanguagePreference::EnUs),
        },
    ]);

    commands
}

/// Fuzzy subsequence score: returns `Some(score)` (higher is better) when every query character
/// matches `haystack` in order, with bonuses for substring, prefix, and word-boundary matches.
pub fn fuzzy_match_score(query: &str, haystack: &str) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let h = haystack.to_lowercase();

    if h == q {
        return Some(1000);
    }
    if h.starts_with(&q) {
        return Some(800 - (h.len() as i32 - q.len() as i32).min(200));
    }
    if let Some(pos) = h.find(&q) {
        return Some(600 - (pos as i32 * 4).min(200));
    }

    let mut score = 0i32;
    let mut h_chars = h.char_indices().peekable();
    let mut prev_match_byte: Option<usize> = None;
    let h_bytes = h.as_bytes();

    for qc in q.chars() {
        let mut matched = None;
        for (idx, hc) in h_chars.by_ref() {
            if hc == qc {
                matched = Some(idx);
                break;
            }
        }
        let idx = matched?;
        score += 10;
        if let Some(prev) = prev_match_byte
            && idx == prev + 1
        {
            score += 15;
        }
        if idx == 0
            || matches!(
                h_bytes.get(idx.saturating_sub(1)),
                Some(b' ' | b'-' | b'_' | b':' | b'/')
            )
        {
            score += 20;
        }
        prev_match_byte = Some(idx);
    }

    Some(score - (h.len() as i32 / 8))
}

/// Filter and rank [`PaletteCommand`]s against a free-text query.
pub fn filter_palette_commands<'a>(
    query: &str,
    commands: &'a [PaletteCommand],
) -> Vec<&'a PaletteCommand> {
    if query.trim().is_empty() {
        return commands.iter().collect();
    }
    let mut scored: Vec<(i32, usize, &'a PaletteCommand)> = commands
        .iter()
        .enumerate()
        .filter_map(|(idx, cmd)| {
            let mut best = fuzzy_match_score(query, &cmd.title);
            if let Some(ref sub) = cmd.subtitle
                && let Some(s) = fuzzy_match_score(query, sub)
            {
                let weighted = s - 40;
                best = Some(best.map_or(weighted, |b| b.max(weighted)));
            }
            for kw in &cmd.keywords {
                if let Some(s) = fuzzy_match_score(query, kw) {
                    let weighted = s - 20;
                    best = Some(best.map_or(weighted, |b| b.max(weighted)));
                }
            }
            best.map(|score| (score, idx, cmd))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, cmd)| cmd).collect()
}

fn icon_for_action(action: &PaletteAction) -> IconName {
    match action {
        PaletteAction::CreateSession(_) => IconName::Plus,
        PaletteAction::SelectSession(_) => IconName::Bot,
        PaletteAction::CloseActiveSession => IconName::Close,
        PaletteAction::OpenSettings(_) => IconName::Settings,
        PaletteAction::OpenModelPicker => IconName::Cpu,
        PaletteAction::AddWorkspace => IconName::FolderOpen,
        PaletteAction::FocusComposer => IconName::Replace,
        PaletteAction::SwitchLanguage(_) => IconName::Globe,
        PaletteAction::ToggleTheme => IconName::Palette,
        PaletteAction::ToggleSidebar => IconName::PanelLeft,
        PaletteAction::ToggleInspector => IconName::PanelRight,
        PaletteAction::OpenInspectorTab(InspectorTab::DiffFiles) => IconName::FileText,
        PaletteAction::OpenInspectorTab(InspectorTab::ContextTree) => IconName::MemoryStick,
        PaletteAction::OpenInspectorTab(InspectorTab::Approvals) => IconName::Inbox,
        PaletteAction::OpenInspectorTab(InspectorTab::Terminal) => IconName::SquareTerminal,
        PaletteAction::CompactActiveSession => IconName::MemoryStick,
        PaletteAction::AbortActiveSession => IconName::Square,
        PaletteAction::RefreshGitDiff | PaletteAction::RefreshHarnesses => IconName::RefreshCw,
    }
}

/// Return `true` when `keystroke` is a bare `Escape` press with no modifiers.
pub(crate) fn is_unmodified_escape(keystroke: &Keystroke) -> bool {
    keystroke.key == "escape"
        && !keystroke.modifiers.control
        && !keystroke.modifiers.alt
        && !keystroke.modifiers.shift
        && !keystroke.modifiers.platform
        && !keystroke.modifiers.function
}

/// Render the centered `⌘K` Command Palette modal overlay with subtitles & right-aligned shortcut badges.
pub fn render_command_palette(
    state: &Entity<CommandState>,
    commands: &[PaletteCommand],
    locale: ResolvedLocale,
    p: &CockpitPalette,
    on_execute: impl Fn(PaletteAction, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = strings(locale);
    let on_execute = Rc::new(on_execute);
    let on_close = Rc::new(on_close);
    let on_close_backdrop = Rc::clone(&on_close);
    let on_close_cancel = Rc::clone(&on_close);
    let on_close_action_cancel = Rc::clone(&on_close);
    let on_close_escape = Rc::clone(&on_close);
    let state_for_action_cancel = state.clone();
    let state_for_escape = state.clone();

    let empty_msg = match locale {
        ResolvedLocale::ZhCn => "没有找到匹配的命令",
        ResolvedLocale::EnUs => "No matching commands found",
    };

    let mut grouped_actions: Vec<Vec<PaletteAction>> = Vec::new();
    let fg = p.fg;
    let fg_secondary = p.fg_secondary;
    let badge_bg = p.selected_bg;
    let border_strong = p.border_strong;
    let accent = p.accent;

    let mut command_el = Command::new(state)
        .placeholder(t.palette_placeholder)
        .highlight_matches(true)
        .bordered(false)
        .bg(p.card_bg)
        .text_color(fg)
        .text_size(px(FONT_SIZE_UI))
        .max_h(px(440.))
        .empty(move |_, _, _| {
            div()
                .py_6()
                .px_4()
                .text_center()
                .text_size(px(FONT_SIZE_UI))
                .text_color(fg_secondary)
                .child(empty_msg)
        });

    for &category in PaletteCategory::ORDER {
        let items_in_cat: Vec<&PaletteCommand> = commands
            .iter()
            .filter(|cmd| cmd.category == category)
            .collect();
        if items_in_cat.is_empty() {
            continue;
        }
        let mut group = CommandGroup::new().label(category.label_localized(t));
        let mut action_row = Vec::with_capacity(items_in_cat.len());
        for cmd in items_in_cat {
            let icon_name = icon_for_action(&cmd.action);
            let title_text = cmd.title.clone();
            let subtitle_text = cmd.subtitle.clone();
            let shortcut_text = cmd.shortcut;

            let mut keywords = cmd.keywords.clone();
            if let Some(ref sub) = cmd.subtitle {
                keywords.push(sub.clone());
            }

            let item = CommandItem::new()
                .label(cmd.title.clone())
                .keywords(keywords)
                .child(move |_, _| {
                    h_flex()
                        .w_full()
                        .py_2()
                        .px_1p5()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2p5()
                                .min_w_0()
                                .flex_1()
                                .child(Icon::new(icon_name.clone()).small().text_color(accent))
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .flex_1()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(px(FONT_SIZE_UI))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .truncate()
                                                .child(title_text.clone()),
                                        )
                                        .when_some(subtitle_text.clone(), |col, sub| {
                                            col.child(
                                                div()
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(fg_secondary)
                                                    .truncate()
                                                    .child(sub),
                                            )
                                        }),
                                ),
                        )
                        .when_some(shortcut_text, |row, key| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py(px(3.))
                                    .rounded_sm()
                                    .bg(badge_bg)
                                    .border_1()
                                    .border_color(border_strong)
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(FONT_SIZE_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(key),
                            )
                        })
                });
            group = group.item(item);
            action_row.push(cmd.action.clone());
        }
        grouped_actions.push(action_row);
        command_el = command_el.group(group);
    }

    let actions_table = Rc::new(grouped_actions);
    let on_execute_confirm = Rc::clone(&on_execute);
    command_el = command_el
        .on_confirm(move |index_path, window, cx| {
            if let Some(action) = actions_table
                .get(index_path.section)
                .and_then(|sec| sec.get(index_path.row))
                .cloned()
            {
                on_execute_confirm(action, window, cx);
            }
        })
        .on_cancel(move |window, cx| {
            on_close_cancel(window, cx);
        });

    div()
        .id("command-palette-backdrop")
        .absolute()
        .inset_0()
        .bg(p.overlay_backdrop)
        .flex()
        .items_start()
        .justify_center()
        .pt(px(72.))
        .px_4()
        // Intercept `gpui_kit::base::actions::Cancel` in capture phase BEFORE `Command::on_action_cancel`
        // so Esc always closes the palette in one step even when the query is non-empty, AND never
        // leaks out to Cockpit's `DismissOrAbort` (which could abort a streaming session).
        .capture_action(move |_: &gpui_kit::base::actions::Cancel, window, cx| {
            state_for_action_cancel.update(cx, |cmd_state, cx| {
                cmd_state.set_query("", window, cx);
            });
            on_close_action_cancel(window, cx);
            cx.stop_propagation();
        })
        // Fallback for bare Escape when focus is outside the Command input.
        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
            if is_unmodified_escape(&event.keystroke) {
                state_for_escape.update(cx, |cmd_state, cx| {
                    cmd_state.set_query("", window, cx);
                });
                on_close_escape(window, cx);
                cx.stop_propagation();
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            on_close_backdrop(window, cx);
        })
        .child(
            v_flex()
                .id("command-palette-modal")
                .w(px(580.))
                .max_w(relative(0.92))
                .rounded_lg()
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border_strong)
                .shadow_lg()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(command_el)
                .child(
                    h_flex()
                        .px_4()
                        .py_2p5()
                        .gap_2()
                        .border_t_1()
                        .border_color(p.border_strong)
                        .bg(p.sidebar_bg)
                        .justify_between()
                        .text_size(px(FONT_SIZE_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.fg_secondary)
                        .child(div().min_w_0().truncate().child(t.palette_footer_hint))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(p.fg_secondary)
                                .child(t.palette_footer_brand),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{PaletteAction, build_palette_commands_localized, filter_palette_commands};
    use crate::commands::InspectorTab;
    use amazme_core::{ApprovalModePreset, HarnessKind, ResolvedLocale, SessionId, SessionSummary};
    use chrono::Utc;

    fn sample_session(id: &str, title: &str, harness: HarnessKind) -> SessionSummary {
        SessionSummary {
            id: SessionId::new(id),
            harness,
            title: title.to_owned(),
            workspace_path: None,
            git_branch: Some("main".to_owned()),
            provider: None,
            model_id: None,
            thinking_level: amazme_core::ThinkingLevel::Medium,
            status: amazme_core::SessionStatus::Idle,
            message_count: 2,
            pending_message_count: 0,
            pending_approval_count: 0,
            context_budget: None,
            parent_session_id: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            is_pinned: false,
            has_unread: false,
            approval_mode: ApprovalModePreset::default(),
            supported_thinking_levels: Vec::new(),
        }
    }

    #[test]
    fn fuzzy_filter_ranks_exact_and_subsequence_matches() {
        let sessions = vec![
            sample_session("s1", "Refactor PTY renderer", HarnessKind::Pi),
            sample_session("s2", "Audit DSH sandbox", HarnessKind::DeepSeekHarness),
        ];
        let cmds = build_palette_commands_localized(
            &[],
            &sessions,
            Some(&SessionId::new("s1")),
            true,
            true,
            ResolvedLocale::EnUs,
        );

        let term_hits = filter_palette_commands("terminal", &cmds);
        assert!(!term_hits.is_empty());
        assert_eq!(
            term_hits[0].action,
            PaletteAction::OpenInspectorTab(InspectorTab::Terminal)
        );

        let dsh_hits = filter_palette_commands("dsh", &cmds);
        assert!(dsh_hits.iter().any(|c| matches!(
            c.action,
            PaletteAction::CreateSession(HarnessKind::DeepSeekHarness)
        )));
        assert!(
            dsh_hits
                .iter()
                .any(|c| c.action == PaletteAction::SelectSession(SessionId::new("s2")))
        );

        let settings_hits = filter_palette_commands("settings", &cmds);
        assert!(
            settings_hits
                .iter()
                .any(|c| matches!(c.action, PaletteAction::OpenSettings(_)))
        );

        let zh_cmds = build_palette_commands_localized(
            &[],
            &sessions,
            Some(&SessionId::new("s1")),
            true,
            true,
            ResolvedLocale::ZhCn,
        );
        let zh_settings = filter_palette_commands("设置", &zh_cmds);
        assert!(
            zh_settings
                .iter()
                .any(|c| matches!(c.action, PaletteAction::OpenSettings(_)))
        );
    }

    #[test]
    fn empty_query_returns_all_commands() {
        let cmds =
            build_palette_commands_localized(&[], &[], None, false, false, ResolvedLocale::EnUs);
        assert_eq!(filter_palette_commands("", &cmds).len(), cmds.len());
        assert!(
            !cmds
                .iter()
                .any(|c| c.action == PaletteAction::AbortActiveSession)
        );
        let add_ws = cmds
            .iter()
            .find(|c| c.id == "add-workspace")
            .expect("add-workspace command");
        assert_eq!(add_ws.shortcut, Some("⌘O"));
    }

    #[test]
    fn unmodified_escape_detector_matches_only_bare_escape() {
        use super::is_unmodified_escape;
        use gpui_kit::{Keystroke, Modifiers};

        let bare_esc = Keystroke {
            modifiers: Modifiers::default(),
            key: "escape".to_owned(),
            key_char: None,
        };
        assert!(is_unmodified_escape(&bare_esc));

        let cmd_esc = Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: "escape".to_owned(),
            key_char: None,
        };
        assert!(!is_unmodified_escape(&cmd_esc));

        let enter = Keystroke {
            modifiers: Modifiers::default(),
            key: "enter".to_owned(),
            key_char: None,
        };
        assert!(!is_unmodified_escape(&enter));
    }

    #[test]
    fn session_palette_subtitle_never_exposes_raw_uuid_and_is_human_readable() {
        use std::path::PathBuf;

        let raw_uuid = "550e8400-e29b-41d4-a716-446655440000";
        let mut session = sample_session(raw_uuid, "Polish cockpit UI", HarnessKind::Pi);
        session.workspace_path = Some(PathBuf::from("/Users/boom/workspace/AmazMe"));
        session.model_id = Some("claude-sonnet-4".to_owned());
        session.message_count = 3;

        let zh_cmds = build_palette_commands_localized(
            &[],
            std::slice::from_ref(&session),
            None,
            false,
            false,
            ResolvedLocale::ZhCn,
        );
        let zh_switch = zh_cmds
            .iter()
            .find(|c| c.action == PaletteAction::SelectSession(SessionId::new(raw_uuid)))
            .expect("session switch command");
        let zh_sub = zh_switch.subtitle.as_deref().expect("subtitle present");
        assert!(
            !zh_sub.contains(raw_uuid),
            "raw session UUID must never appear in palette subtitle: {zh_sub}"
        );
        assert!(zh_sub.contains("Pi"));
        assert!(zh_sub.contains("AmazMe"));
        assert!(zh_sub.contains("3 条消息"));
        assert!(zh_sub.contains("claude-sonnet-4"));

        let mut empty_idle =
            sample_session(raw_uuid, "Fresh session", HarnessKind::DeepSeekHarness);
        empty_idle.message_count = 0;
        let en_cmds = build_palette_commands_localized(
            &[],
            &[empty_idle],
            None,
            false,
            false,
            ResolvedLocale::EnUs,
        );
        let en_switch = en_cmds
            .iter()
            .find(|c| c.action == PaletteAction::SelectSession(SessionId::new(raw_uuid)))
            .expect("en session switch command");
        let en_sub = en_switch.subtitle.as_deref().expect("subtitle present");
        assert!(!en_sub.contains(raw_uuid));
        assert_eq!(en_sub, "DSH · Idle");
    }
}
