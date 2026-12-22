//! `⌘K` Command Palette registry, fuzzy filtering, and GPUI modal overlay.

use std::rc::Rc;

use amazme_core::{DiscoveredHarness, HarnessKind, HarnessProtocol, SessionId, SessionSummary};
use gpui_kit::component::{
    Icon, IconName,
    command::{Command, CommandGroup, CommandItem, CommandState},
    h_flex, v_flex,
};
use gpui_kit::*;

use crate::commands::InspectorTab;
use crate::theme::{CockpitPalette, harness_short_label};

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
    pub fn label(self) -> &'static str {
        match self {
            Self::Sessions => "Sessions",
            Self::Navigation => "Navigation",
            Self::Inspector => "Inspector",
            Self::Workspace => "Workspace",
            Self::Appearance => "Appearance",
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

/// Build the full live command list from discovered harnesses, current sessions, and active status.
pub fn build_palette_commands(
    discovered: &[DiscoveredHarness],
    sessions: &[SessionSummary],
    active_session_id: Option<&SessionId>,
    can_compact: bool,
    can_abort: bool,
) -> Vec<PaletteCommand> {
    let mut commands = vec![
        PaletteCommand {
            id: "new-session-pi".to_owned(),
            category: PaletteCategory::Sessions,
            title: "New Pi Session".to_owned(),
            subtitle: Some("Start an interactive Pi RPC coding session".to_owned()),
            shortcut: Some("⌘N"),
            keywords: vec![
                "pi".to_owned(),
                "new".to_owned(),
                "create".to_owned(),
                "session".to_owned(),
            ],
            action: PaletteAction::CreateSession(HarnessKind::Pi),
        },
        PaletteCommand {
            id: "new-session-dsh".to_owned(),
            category: PaletteCategory::Sessions,
            title: "New DeepSeek Harness Session".to_owned(),
            subtitle: Some("Start a sandboxed DSH coding session".to_owned()),
            shortcut: None,
            keywords: vec![
                "dsh".to_owned(),
                "deepseek".to_owned(),
                "sandbox".to_owned(),
                "new".to_owned(),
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
                title: format!("New {} Session", h.display_name),
                subtitle: Some(
                    h.note
                        .clone()
                        .unwrap_or_else(|| "Connect to an ACP stdio harness".to_owned()),
                ),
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
        let title = if is_active {
            format!("Switch to: {} (active)", session.title)
        } else {
            format!("Switch to: {}", session.title)
        };
        commands.push(PaletteCommand {
            id: format!("select-session-{}", session.id),
            category: PaletteCategory::Sessions,
            title,
            subtitle: Some(format!("{badge} · {}", session.id)),
            shortcut: None,
            keywords: vec![
                "switch".to_owned(),
                "session".to_owned(),
                badge.to_lowercase(),
                session.title.to_lowercase(),
            ],
            action: PaletteAction::SelectSession(session.id.clone()),
        });
    }

    if can_compact {
        commands.push(PaletteCommand {
            id: "compact-session".to_owned(),
            category: PaletteCategory::Sessions,
            title: "Compact Session Context".to_owned(),
            subtitle: Some("Summarize history to reclaim context window tokens".to_owned()),
            shortcut: None,
            keywords: vec![
                "compact".to_owned(),
                "context".to_owned(),
                "tokens".to_owned(),
            ],
            action: PaletteAction::CompactActiveSession,
        });
    }

    if can_abort {
        commands.push(PaletteCommand {
            id: "abort-session".to_owned(),
            category: PaletteCategory::Sessions,
            title: "Abort Running Agent Turn".to_owned(),
            subtitle: Some("Stop current streaming execution".to_owned()),
            shortcut: Some("Esc"),
            keywords: vec!["abort".to_owned(), "stop".to_owned(), "cancel".to_owned()],
            action: PaletteAction::AbortActiveSession,
        });
    }

    commands.extend([
        PaletteCommand {
            id: "toggle-sidebar".to_owned(),
            category: PaletteCategory::Navigation,
            title: "Toggle Sidebar".to_owned(),
            subtitle: Some("Show or hide workspaces and parallel sessions".to_owned()),
            shortcut: Some("⌘B"),
            keywords: vec!["sidebar".to_owned(), "left".to_owned(), "panel".to_owned()],
            action: PaletteAction::ToggleSidebar,
        },
        PaletteCommand {
            id: "toggle-inspector".to_owned(),
            category: PaletteCategory::Navigation,
            title: "Toggle Right Inspector".to_owned(),
            subtitle: Some("Show or hide Diff, Context, Approvals, and Terminal".to_owned()),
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
            title: "Inspector: Diff & Files".to_owned(),
            subtitle: Some("Review Git changes and preview files".to_owned()),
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
            title: "Inspector: Context & Branch Tree".to_owned(),
            subtitle: Some("Inspect token breakdown and fork session branches".to_owned()),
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
            title: "Inspector: Approvals Inbox".to_owned(),
            subtitle: Some("Review pending approvals across all sessions".to_owned()),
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
            title: "Inspector: Embedded Terminal".to_owned(),
            subtitle: Some("Focus the native PTY shell".to_owned()),
            shortcut: Some("⌘J"),
            keywords: vec!["terminal".to_owned(), "pty".to_owned(), "shell".to_owned()],
            action: PaletteAction::OpenInspectorTab(InspectorTab::Terminal),
        },
        PaletteCommand {
            id: "refresh-git-diff".to_owned(),
            category: PaletteCategory::Workspace,
            title: "Refresh Git Diff".to_owned(),
            subtitle: Some("Re-scan working tree changes".to_owned()),
            shortcut: None,
            keywords: vec!["git".to_owned(), "diff".to_owned(), "refresh".to_owned()],
            action: PaletteAction::RefreshGitDiff,
        },
        PaletteCommand {
            id: "refresh-harnesses".to_owned(),
            category: PaletteCategory::Workspace,
            title: "Rescan Local Harnesses".to_owned(),
            subtitle: Some("Probe local Pi, DSH, Claude, Codex, and ACP binaries".to_owned()),
            shortcut: None,
            keywords: vec![
                "discover".to_owned(),
                "harness".to_owned(),
                "scan".to_owned(),
            ],
            action: PaletteAction::RefreshHarnesses,
        },
        PaletteCommand {
            id: "toggle-theme".to_owned(),
            category: PaletteCategory::Appearance,
            title: "Toggle Light / Dark Theme".to_owned(),
            subtitle: Some("Switch cockpit appearance immediately".to_owned()),
            shortcut: Some("⌘⇧T"),
            keywords: vec![
                "theme".to_owned(),
                "dark".to_owned(),
                "light".to_owned(),
                "appearance".to_owned(),
            ],
            action: PaletteAction::ToggleTheme,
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
        PaletteAction::ToggleTheme => IconName::Palette,
        PaletteAction::ToggleSidebar => IconName::PanelLeft,
        PaletteAction::ToggleInspector => IconName::PanelRight,
        PaletteAction::OpenInspectorTab(InspectorTab::DiffFiles) => IconName::FileText,
        PaletteAction::OpenInspectorTab(InspectorTab::ContextTree) => IconName::ChartPie,
        PaletteAction::OpenInspectorTab(InspectorTab::Approvals) => IconName::Inbox,
        PaletteAction::OpenInspectorTab(InspectorTab::Terminal) => IconName::SquareTerminal,
        PaletteAction::CompactActiveSession => IconName::MemoryStick,
        PaletteAction::AbortActiveSession => IconName::Square,
        PaletteAction::RefreshGitDiff | PaletteAction::RefreshHarnesses => IconName::RefreshCw,
    }
}

/// Render the centered `⌘K` Command Palette modal overlay backed by `gpui_kit::component::command::Command`.
pub fn render_command_palette(
    state: &Entity<CommandState>,
    commands: &[PaletteCommand],
    p: &CockpitPalette,
    on_execute: impl Fn(PaletteAction, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_execute = Rc::new(on_execute);
    let on_close = Rc::new(on_close);
    let on_close_backdrop = Rc::clone(&on_close);
    let on_close_cancel = Rc::clone(&on_close);

    // Organize commands into category groups and keep an index table matching Command's IndexPath.
    let mut grouped_actions: Vec<Vec<PaletteAction>> = Vec::new();
    let mut command_el = Command::new(state)
        .placeholder("Type a command, harness, or session name...")
        .highlight_matches(true)
        .bordered(false)
        .max_h(px(360.));

    for &category in PaletteCategory::ORDER {
        let items_in_cat: Vec<&PaletteCommand> = commands
            .iter()
            .filter(|cmd| cmd.category == category)
            .collect();
        if items_in_cat.is_empty() {
            continue;
        }
        let mut group = CommandGroup::new().label(category.label());
        let mut action_row = Vec::with_capacity(items_in_cat.len());
        for cmd in items_in_cat {
            let label = match cmd.shortcut {
                Some(key) => format!("{}    {key}", cmd.title),
                None => cmd.title.clone(),
            };
            let item = CommandItem::new()
                .label(label)
                .icon(Icon::new(icon_for_action(&cmd.action)))
                .keywords(cmd.keywords.clone());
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
        .pt(px(84.))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            on_close_backdrop(window, cx);
        })
        .child(
            v_flex()
                .id("command-palette-modal")
                .w(px(560.))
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
                        .px_3()
                        .py_1p5()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .bg(p.sidebar_bg)
                        .justify_between()
                        .text_xs()
                        .text_color(p.fg_muted)
                        .child("↑↓ Navigate · Enter Execute · Esc Close")
                        .child("AmazMe Command Palette"),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{PaletteAction, build_palette_commands, filter_palette_commands};
    use crate::commands::InspectorTab;
    use amazme_core::{HarnessKind, SessionId, SessionSummary};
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
        }
    }

    #[test]
    fn fuzzy_filter_ranks_exact_and_subsequence_matches() {
        let sessions = vec![
            sample_session("s1", "Refactor PTY renderer", HarnessKind::Pi),
            sample_session("s2", "Audit DSH sandbox", HarnessKind::DeepSeekHarness),
        ];
        let cmds = build_palette_commands(&[], &sessions, Some(&SessionId::new("s1")), true, true);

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

        let theme_hits = filter_palette_commands("tld", &cmds);
        assert!(
            theme_hits
                .iter()
                .any(|c| c.action == PaletteAction::ToggleTheme)
        );
    }

    #[test]
    fn empty_query_returns_all_commands() {
        let cmds = build_palette_commands(&[], &[], None, false, false);
        assert_eq!(filter_palette_commands("", &cmds).len(), cmds.len());
        assert!(
            !cmds
                .iter()
                .any(|c| c.action == PaletteAction::AbortActiveSession)
        );
    }
}
