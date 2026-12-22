//! Turn-level timeline activity grouping and human-readable tool summarization.
//!
//! Pure UI-independent logic powering the conversation stream's 3-tier hierarchy:
//! 1. User prompts (standalone)
//! 2. Collapsible per-turn agent activity groups (completed tool runs + thinking-only steps),
//!    while keeping active/running, failed, approval-gated, and inline-diff tools prominent
//! 3. Substantive assistant prose replies (standalone)

use amazme_core::{
    DiffLineKind, ResolvedLocale, TimelineEntry, TimelineEntryKind, ToolCallState, ToolCallStatus,
    ToolKind,
};

/// Aggregated counts for a collapsible [`TurnActivityGroup`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnActivityStats {
    pub total_tools: usize,
    pub read_count: usize,
    pub search_count: usize,
    pub edit_count: usize,
    pub write_count: usize,
    pub bash_count: usize,
    pub web_count: usize,
    pub mcp_count: usize,
    pub other_count: usize,
    pub thinking_steps: usize,
    pub failed_count: usize,
    pub running_count: usize,
    pub diff_count: usize,
}

impl TurnActivityStats {
    fn record_tool(&mut self, tc: &ToolCallState) {
        self.total_tools += 1;
        match tc.kind {
            ToolKind::Read => self.read_count += 1,
            ToolKind::Search => self.search_count += 1,
            ToolKind::Edit => self.edit_count += 1,
            ToolKind::Write => self.write_count += 1,
            ToolKind::Bash => self.bash_count += 1,
            ToolKind::Web => self.web_count += 1,
            ToolKind::Mcp => self.mcp_count += 1,
            ToolKind::Other => self.other_count += 1,
        }
        if tc.is_error || tc.status == ToolCallStatus::Failed {
            self.failed_count += 1;
        }
        if matches!(
            tc.status,
            ToolCallStatus::Pending | ToolCallStatus::Running | ToolCallStatus::AwaitingApproval
        ) {
            self.running_count += 1;
        }
        if tc.diff.is_some() {
            self.diff_count += 1;
        }
    }
}

/// Consecutive completed agent tool calls and thinking-only transitional steps grouped into
/// a single collapsible per-turn activity strip.
#[derive(Debug)]
pub struct TurnActivityGroup<'a> {
    pub group_id: String,
    pub entries: Vec<(usize, &'a TimelineEntry)>,
    pub stats: TurnActivityStats,
    pub has_active_or_error: bool,
}

/// Top-level renderable item produced by [`group_turn_activities`].
#[derive(Debug)]
pub enum TimelineGroupItem<'a> {
    Single(usize, &'a TimelineEntry),
    ActivityGroup(TurnActivityGroup<'a>),
}

/// Return `true` when a tool call must stay immediately visible as a standalone card
/// (actively running, awaiting approval, failed, cancelled, or carrying an inline diff).
pub fn tool_requires_prominent_card(tc: &ToolCallState) -> bool {
    tc.is_error || tc.diff.is_some() || !matches!(tc.status, ToolCallStatus::Completed)
}

fn is_thinking_only_step(entry: &TimelineEntry) -> bool {
    matches!(
        &entry.kind,
        TimelineEntryKind::AssistantMessage {
            text,
            thinking: Some(thought),
            is_streaming: false,
            ..
        } if text.trim().is_empty() && !thought.trim().is_empty()
    )
}

fn is_collapsible_activity(entry: &TimelineEntry) -> bool {
    match &entry.kind {
        TimelineEntryKind::ToolCall(tc) => !tool_requires_prominent_card(tc),
        _ => is_thinking_only_step(entry),
    }
}

/// Group consecutive completed agent tool activities and thinking-only transitional steps into
/// collapsible [`TurnActivityGroup`]s, keeping substantive replies, user messages, running/failed
/// tools, approval cards, and inline-diff edits prominently visible.
pub fn group_turn_activities<'a>(
    visible: &[(usize, &'a TimelineEntry)],
) -> Vec<TimelineGroupItem<'a>> {
    let mut out = Vec::with_capacity(visible.len());
    let mut i = 0usize;

    while i < visible.len() {
        if !is_collapsible_activity(visible[i].1) {
            out.push(TimelineGroupItem::Single(visible[i].0, visible[i].1));
            i += 1;
            continue;
        }

        let start = i;
        let mut run: Vec<(usize, &'a TimelineEntry)> = Vec::new();
        let mut stats = TurnActivityStats::default();

        while i < visible.len() && is_collapsible_activity(visible[i].1) {
            let (orig_idx, entry) = visible[i];
            match &entry.kind {
                TimelineEntryKind::ToolCall(tc) => stats.record_tool(tc),
                TimelineEntryKind::AssistantMessage { .. } => stats.thinking_steps += 1,
                _ => {}
            }
            run.push((orig_idx, entry));
            i += 1;
        }

        // Only fold runs that include at least 2 entries and at least 1 real tool invocation;
        // solitary tool calls or isolated thinking cards remain standalone without wrapper chrome.
        if run.len() >= 2 && stats.total_tools >= 1 {
            let has_active_or_error = stats.failed_count > 0 || stats.running_count > 0;
            out.push(TimelineGroupItem::ActivityGroup(TurnActivityGroup {
                group_id: format!("turn-activity-{}", visible[start].1.id),
                entries: run,
                stats,
                has_active_or_error,
            }));
        } else {
            for (orig_idx, entry) in run {
                out.push(TimelineGroupItem::Single(orig_idx, entry));
            }
        }
    }

    out
}

/// Format a human-readable bilingual summary for a [`TurnActivityStats`] group.
///
/// Examples:
/// - `zh-CN`: `"读取 4 个文件 · 搜索 2 次 · 执行 3 条命令"`
/// - `en-US`: `"Read 4 files · 2 searches · 3 commands"`
pub fn format_turn_activity_summary(stats: &TurnActivityStats, locale: ResolvedLocale) -> String {
    let mut parts: Vec<String> = Vec::new();

    match locale {
        ResolvedLocale::ZhCn => {
            if stats.read_count > 0 {
                parts.push(format!("读取 {} 个文件", stats.read_count));
            }
            if stats.search_count > 0 {
                parts.push(format!("搜索 {} 次", stats.search_count));
            }
            let modified = stats.edit_count + stats.write_count;
            if modified > 0 {
                if stats.edit_count == 0 {
                    parts.push(format!("写入 {} 个文件", stats.write_count));
                } else {
                    parts.push(format!("修改 {modified} 个文件"));
                }
            }
            if stats.bash_count > 0 {
                parts.push(format!("执行 {} 条命令", stats.bash_count));
            }
            if stats.web_count > 0 {
                parts.push(format!("联网查询 {} 次", stats.web_count));
            }
            if stats.mcp_count > 0 {
                parts.push(format!("调用 MCP {} 次", stats.mcp_count));
            }
            if stats.other_count > 0 {
                parts.push(format!("执行 {} 项操作", stats.other_count));
            }
            if stats.thinking_steps > 0 {
                parts.push(format!("思考 {} 次", stats.thinking_steps));
            }
            if parts.is_empty() {
                return "暂无工具活动".to_owned();
            }
        }
        ResolvedLocale::EnUs => {
            if stats.read_count > 0 {
                parts.push(format!(
                    "Read {} {}",
                    stats.read_count,
                    if stats.read_count == 1 {
                        "file"
                    } else {
                        "files"
                    }
                ));
            }
            if stats.search_count > 0 {
                parts.push(format!(
                    "{} {}",
                    stats.search_count,
                    if stats.search_count == 1 {
                        "search"
                    } else {
                        "searches"
                    }
                ));
            }
            let modified = stats.edit_count + stats.write_count;
            if modified > 0 {
                let verb = if stats.edit_count == 0 {
                    "Wrote"
                } else {
                    "Edited"
                };
                parts.push(format!(
                    "{verb} {modified} {}",
                    if modified == 1 { "file" } else { "files" }
                ));
            }
            if stats.bash_count > 0 {
                parts.push(format!(
                    "{} {}",
                    stats.bash_count,
                    if stats.bash_count == 1 {
                        "command"
                    } else {
                        "commands"
                    }
                ));
            }
            if stats.web_count > 0 {
                parts.push(format!(
                    "{} {}",
                    stats.web_count,
                    if stats.web_count == 1 {
                        "web lookup"
                    } else {
                        "web lookups"
                    }
                ));
            }
            if stats.mcp_count > 0 {
                parts.push(format!(
                    "{} {}",
                    stats.mcp_count,
                    if stats.mcp_count == 1 {
                        "MCP call"
                    } else {
                        "MCP calls"
                    }
                ));
            }
            if stats.other_count > 0 {
                parts.push(format!(
                    "{} {}",
                    stats.other_count,
                    if stats.other_count == 1 {
                        "action"
                    } else {
                        "actions"
                    }
                ));
            }
            if stats.thinking_steps > 0 {
                parts.push(format!(
                    "{} {}",
                    stats.thinking_steps,
                    if stats.thinking_steps == 1 {
                        "thought"
                    } else {
                        "thoughts"
                    }
                ));
            }
            if parts.is_empty() {
                return "No tool activity".to_owned();
            }
        }
    }

    parts.join(" · ")
}

/// Translate a raw [`ToolCallState`] (name + JSON parameters + output) into a human-readable
/// `(action_title, concise_summary)` pair that never exposes truncated raw JSON in collapsed view.
pub fn humanize_tool_action(
    tc: &ToolCallState,
    locale: ResolvedLocale,
) -> (String, Option<String>) {
    let title = build_human_action_title(tc, locale);
    let summary = build_concise_result_summary(tc, locale);
    (title, summary)
}

fn build_human_action_title(tc: &ToolCallState, locale: ResolvedLocale) -> String {
    let is_zh = locale == ResolvedLocale::ZhCn;

    match tc.kind {
        ToolKind::Read => {
            if let Some(path) = extract_str_arg(
                &tc.raw_input,
                &["file_path", "path", "file", "filename", "target"],
            ) {
                let short_path = compact_display_path(&path);
                let line_suffix = extract_line_range_suffix(&tc.raw_input);
                if is_zh {
                    format!("读取 {short_path}{line_suffix}")
                } else {
                    format!("Read {short_path}{line_suffix}")
                }
            } else if is_zh {
                "读取文件".to_owned()
            } else {
                "Read file".to_owned()
            }
        }
        ToolKind::Edit => {
            if let Some(path) = extract_str_arg(
                &tc.raw_input,
                &["file_path", "path", "file", "filename", "target"],
            ) {
                let short_path = compact_display_path(&path);
                if is_zh {
                    format!("修改 {short_path}")
                } else {
                    format!("Edit {short_path}")
                }
            } else if is_zh {
                "修改文件".to_owned()
            } else {
                "Edit file".to_owned()
            }
        }
        ToolKind::Write => {
            if let Some(path) = extract_str_arg(
                &tc.raw_input,
                &["file_path", "path", "file", "filename", "target"],
            ) {
                let short_path = compact_display_path(&path);
                if is_zh {
                    format!("写入 {short_path}")
                } else {
                    format!("Write {short_path}")
                }
            } else if is_zh {
                "写入文件".to_owned()
            } else {
                "Write file".to_owned()
            }
        }
        ToolKind::Bash => {
            if let Some(cmd) = extract_str_arg(&tc.raw_input, &["command", "cmd", "script"]) {
                let single = first_meaningful_line(&cmd).unwrap_or(cmd.trim());
                let short_cmd = truncate_chars(single, 56);
                if is_zh {
                    format!("执行命令：{short_cmd}")
                } else {
                    format!("Run: {short_cmd}")
                }
            } else if is_zh {
                "执行终端命令".to_owned()
            } else {
                "Run shell command".to_owned()
            }
        }
        ToolKind::Search => {
            let query = extract_str_arg(
                &tc.raw_input,
                &["pattern", "query", "regex", "glob", "search", "text"],
            );
            let scope = extract_str_arg(&tc.raw_input, &["path", "dir", "directory", "folder"])
                .map(|p| compact_display_path(&p));
            match (query, scope) {
                (Some(q), Some(sc)) => {
                    let q_short = truncate_chars(q.trim(), 40);
                    if is_zh {
                        format!("搜索 \"{q_short}\"（{sc}）")
                    } else {
                        format!("Search \"{q_short}\" in {sc}")
                    }
                }
                (Some(q), None) => {
                    let q_short = truncate_chars(q.trim(), 48);
                    if is_zh {
                        format!("搜索 \"{q_short}\"")
                    } else {
                        format!("Search \"{q_short}\"")
                    }
                }
                (None, Some(sc)) => {
                    if is_zh {
                        format!("检索 {sc}")
                    } else {
                        format!("Search {sc}")
                    }
                }
                (None, None) => {
                    if is_zh {
                        "搜索代码".to_owned()
                    } else {
                        "Search workspace".to_owned()
                    }
                }
            }
        }
        ToolKind::Web => {
            if let Some(url) = extract_str_arg(&tc.raw_input, &["url", "uri", "href"]) {
                let short_url = truncate_chars(url.trim(), 52);
                if is_zh {
                    format!("访问网页：{short_url}")
                } else {
                    format!("Fetch: {short_url}")
                }
            } else if let Some(query) = extract_str_arg(&tc.raw_input, &["query", "q", "search"]) {
                let q_short = truncate_chars(query.trim(), 48);
                if is_zh {
                    format!("联网搜索 \"{q_short}\"")
                } else {
                    format!("Web search \"{q_short}\"")
                }
            } else if is_zh {
                "联网请求".to_owned()
            } else {
                "Web request".to_owned()
            }
        }
        ToolKind::Mcp => {
            let cleaned = clean_tool_name(&tc.name);
            if let Some(arg) = extract_primary_human_arg(&tc.raw_input) {
                if is_zh {
                    format!("调用 {cleaned}：{arg}")
                } else {
                    format!("Call {cleaned}: {arg}")
                }
            } else if is_zh {
                format!("调用 {cleaned}")
            } else {
                format!("Call {cleaned}")
            }
        }
        ToolKind::Other => {
            if let Some(explicit) = tc
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !looks_like_raw_json(s))
            {
                return truncate_chars(explicit, 64);
            }
            let cleaned = clean_tool_name(&tc.name);
            if let Some(arg) = extract_primary_human_arg(&tc.raw_input) {
                format!("{cleaned} · {arg}")
            } else {
                cleaned
            }
        }
    }
}

fn build_concise_result_summary(tc: &ToolCallState, locale: ResolvedLocale) -> Option<String> {
    let is_zh = locale == ResolvedLocale::ZhCn;

    if let Some(ref diff) = tc.diff {
        let (added, deleted) = count_diff_changes(diff);
        if added > 0 || deleted > 0 {
            return Some(format!("+{added} / -{deleted}"));
        }
    }

    let raw_output = tc
        .output_preview
        .as_deref()
        .or(tc.output_full.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(output) = raw_output {
        let total_lines = output.lines().count();
        if looks_like_raw_json(output) {
            return Some(if is_zh {
                format!("已返回结构化结果（{total_lines} 行）")
            } else {
                format!(
                    "Structured output ({total_lines} {})",
                    if total_lines == 1 { "line" } else { "lines" }
                )
            });
        }
        if let Some(first) = first_meaningful_line(output) {
            let snippet = truncate_chars(first, 68);
            if total_lines > 1 {
                return Some(if is_zh {
                    format!("{snippet}（共 {total_lines} 行）")
                } else {
                    format!("{snippet} ({total_lines} lines)")
                });
            }
            return Some(snippet);
        }
    }

    if let Some(ms) = tc.duration_ms {
        return Some(format_duration_compact(ms));
    }

    None
}

fn count_diff_changes(diff: &amazme_core::DiffFile) -> (usize, usize) {
    if diff.additions > 0 || diff.deletions > 0 {
        return (diff.additions, diff.deletions);
    }
    let mut added = 0usize;
    let mut deleted = 0usize;
    for hunk in &diff.hunks {
        for line in &hunk.lines {
            match line.kind {
                DiffLineKind::Added => added += 1,
                DiffLineKind::Removed => deleted += 1,
                DiffLineKind::Context => {}
            }
        }
    }
    (added, deleted)
}

fn extract_str_arg(raw_input: &serde_json::Value, keys: &[&str]) -> Option<String> {
    let obj = raw_input.as_object()?;
    for &key in keys {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn extract_primary_human_arg(raw_input: &serde_json::Value) -> Option<String> {
    let obj = raw_input.as_object()?;
    for key in [
        "file_path",
        "path",
        "file",
        "command",
        "cmd",
        "query",
        "pattern",
        "url",
        "name",
        "target",
        "id",
    ] {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let trimmed = first_meaningful_line(val).unwrap_or(val.trim());
            if !trimmed.is_empty() && !looks_like_raw_json(trimmed) {
                let display = if matches!(key, "file_path" | "path" | "file") {
                    compact_display_path(trimmed)
                } else {
                    truncate_chars(trimmed, 44)
                };
                return Some(display);
            }
        }
    }
    None
}

fn extract_line_range_suffix(raw_input: &serde_json::Value) -> String {
    let Some(obj) = raw_input.as_object() else {
        return String::new();
    };
    let start = obj
        .get("start_line")
        .or_else(|| obj.get("offset"))
        .and_then(|v| v.as_u64());
    let end = obj.get("end_line").and_then(|v| v.as_u64());
    let limit = obj.get("limit").and_then(|v| v.as_u64());
    match (start, end, limit) {
        (Some(s), Some(e), _) if e >= s => format!(":{s}-{e}"),
        (Some(s), None, Some(l)) if l > 0 => format!(":{s}-{}", s.saturating_add(l - 1)),
        (Some(s), None, None) => format!(":{s}"),
        _ => String::new(),
    }
}

fn compact_display_path(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    match parts.len() {
        0 => truncate_chars(raw.trim(), 48),
        1 => parts[0].to_owned(),
        n => format!("{}/{}", parts[n - 2], parts[n - 1]),
    }
}

fn clean_tool_name(name: &str) -> String {
    let stripped = name
        .strip_prefix("mcp__")
        .or_else(|| name.strip_prefix("mcp_"))
        .unwrap_or(name)
        .replace("__", " / ");
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        "tool".to_owned()
    } else {
        truncate_chars(trimmed, 36)
    }
}

fn looks_like_raw_json(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with('{') && (trimmed.ends_with('}') || trimmed.contains("\":")))
        || (trimmed.starts_with('[') && (trimmed.ends_with(']') || trimmed.contains("{\"")))
}

fn first_meaningful_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !matches!(*line, "{" | "}" | "[" | "]"))
}

fn format_duration_compact(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{ms}ms")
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

#[cfg(test)]
mod tests {
    use super::{
        TimelineGroupItem, TurnActivityStats, format_turn_activity_summary, group_turn_activities,
        humanize_tool_action,
    };
    use amazme_core::{
        DiffFile, DiffFileStatus, DiffHunk, DiffLine, DiffLineKind, PromptMode, ResolvedLocale,
        SessionId, TimelineEntry, TimelineEntryKind, ToolCallState, ToolCallStatus, ToolKind,
    };
    use chrono::Utc;
    use serde_json::json;

    fn make_entry(id: &str, kind: TimelineEntryKind) -> TimelineEntry {
        TimelineEntry {
            id: id.to_owned(),
            session_id: SessionId::new("s1"),
            parent_id: None,
            timestamp: Utc::now(),
            kind,
        }
    }

    fn make_tool(
        id: &str,
        name: &str,
        kind: ToolKind,
        status: ToolCallStatus,
        raw_input: serde_json::Value,
    ) -> TimelineEntry {
        make_entry(
            id,
            TimelineEntryKind::ToolCall(ToolCallState {
                call_id: id.to_owned(),
                name: name.to_owned(),
                kind,
                status,
                title: None,
                raw_input,
                output_preview: None,
                output_full: None,
                diff: None,
                sandbox: None,
                is_error: status == ToolCallStatus::Failed,
                started_at: Utc::now(),
                finished_at: None,
                duration_ms: None,
            }),
        )
    }

    fn sample_diff() -> DiffFile {
        DiffFile {
            path: "src/main.rs".to_owned(),
            old_path: None,
            status: DiffFileStatus::Modified,
            additions: 2,
            deletions: 1,
            is_binary: false,
            hunks: vec![DiffHunk {
                header: "@@ -1,2 +1,3 @@".to_owned(),
                old_start: 1,
                old_lines: 2,
                new_start: 1,
                new_lines: 3,
                lines: vec![
                    DiffLine {
                        kind: DiffLineKind::Removed,
                        old_line: Some(1),
                        new_line: None,
                        content: "old".to_owned(),
                    },
                    DiffLine {
                        kind: DiffLineKind::Added,
                        old_line: None,
                        new_line: Some(1),
                        content: "new1".to_owned(),
                    },
                    DiffLine {
                        kind: DiffLineKind::Added,
                        old_line: None,
                        new_line: Some(2),
                        content: "new2".to_owned(),
                    },
                ],
            }],
            raw_patch: None,
        }
    }

    #[test]
    fn bilingual_turn_activity_summary_formats_all_categories() {
        let stats = TurnActivityStats {
            total_tools: 9,
            read_count: 4,
            search_count: 2,
            bash_count: 3,
            ..TurnActivityStats::default()
        };
        assert_eq!(
            format_turn_activity_summary(&stats, ResolvedLocale::ZhCn),
            "读取 4 个文件 · 搜索 2 次 · 执行 3 条命令"
        );
        assert_eq!(
            format_turn_activity_summary(&stats, ResolvedLocale::EnUs),
            "Read 4 files · 2 searches · 3 commands"
        );

        let single = TurnActivityStats {
            total_tools: 4,
            read_count: 1,
            write_count: 1,
            web_count: 1,
            mcp_count: 1,
            thinking_steps: 1,
            ..TurnActivityStats::default()
        };
        assert_eq!(
            format_turn_activity_summary(&single, ResolvedLocale::EnUs),
            "Read 1 file · Wrote 1 file · 1 web lookup · 1 MCP call · 1 thought"
        );
        assert_eq!(
            format_turn_activity_summary(&single, ResolvedLocale::ZhCn),
            "读取 1 个文件 · 写入 1 个文件 · 联网查询 1 次 · 调用 MCP 1 次 · 思考 1 次"
        );
    }

    #[test]
    fn humanize_tool_action_translates_inputs_without_leaking_raw_json() {
        let read_tc = ToolCallState {
            call_id: "c1".to_owned(),
            name: "read".to_owned(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            title: None,
            raw_input: json!({ "file_path": "/Users/me/repo/README.md", "start_line": 1, "end_line": 40 }),
            output_preview: Some("# AmazMe\nNative cockpit\nMore details".to_owned()),
            output_full: None,
            diff: None,
            sandbox: None,
            is_error: false,
            started_at: Utc::now(),
            finished_at: None,
            duration_ms: Some(18),
        };
        let (zh_title, zh_sum) = humanize_tool_action(&read_tc, ResolvedLocale::ZhCn);
        assert_eq!(zh_title, "读取 repo/README.md:1-40");
        assert_eq!(zh_sum.as_deref(), Some("# AmazMe（共 3 行）"));
        assert!(!zh_title.contains('{'));

        let bash_tc = ToolCallState {
            call_id: "c2".to_owned(),
            name: "bash".to_owned(),
            kind: ToolKind::Bash,
            status: ToolCallStatus::Completed,
            title: None,
            raw_input: json!({ "command": "cargo test --workspace\necho done" }),
            output_preview: Some("{\"ok\":true}".to_owned()),
            output_full: None,
            diff: None,
            sandbox: None,
            is_error: false,
            started_at: Utc::now(),
            finished_at: None,
            duration_ms: Some(1250),
        };
        let (en_title, en_sum) = humanize_tool_action(&bash_tc, ResolvedLocale::EnUs);
        assert_eq!(en_title, "Run: cargo test --workspace");
        assert_eq!(en_sum.as_deref(), Some("Structured output (1 line)"));

        let search_tc = ToolCallState {
            call_id: "c3".to_owned(),
            name: "grep".to_owned(),
            kind: ToolKind::Search,
            status: ToolCallStatus::Completed,
            title: None,
            raw_input: json!({ "pattern": "get_tree", "path": "crates/amazme-harness/src" }),
            output_preview: None,
            output_full: None,
            diff: None,
            sandbox: None,
            is_error: false,
            started_at: Utc::now(),
            finished_at: None,
            duration_ms: Some(45),
        };
        let (zh_s, zh_s_sum) = humanize_tool_action(&search_tc, ResolvedLocale::ZhCn);
        assert_eq!(zh_s, "搜索 \"get_tree\"（amazme-harness/src）");
        assert_eq!(zh_s_sum.as_deref(), Some("45ms"));

        let edit_tc = ToolCallState {
            call_id: "c4".to_owned(),
            name: "edit".to_owned(),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Completed,
            title: None,
            raw_input: json!({ "file_path": "crates/amazme-ui/src/main.rs" }),
            output_preview: None,
            output_full: None,
            diff: Some(sample_diff()),
            sandbox: None,
            is_error: false,
            started_at: Utc::now(),
            finished_at: None,
            duration_ms: None,
        };
        let (en_e, en_e_sum) = humanize_tool_action(&edit_tc, ResolvedLocale::EnUs);
        assert_eq!(en_e, "Edit src/main.rs");
        assert_eq!(en_e_sum.as_deref(), Some("+2 / -1"));
    }

    #[test]
    fn turn_grouping_folds_completed_tools_and_preserves_errors_diffs_running_and_replies() {
        let mut edit_with_diff = make_tool(
            "t-diff",
            "edit",
            ToolKind::Edit,
            ToolCallStatus::Completed,
            json!({ "file_path": "src/main.rs" }),
        );
        if let TimelineEntryKind::ToolCall(ref mut tc) = edit_with_diff.kind {
            tc.diff = Some(sample_diff());
        }

        let entries = vec![
            make_entry(
                "u1",
                TimelineEntryKind::UserMessage {
                    text: "Inspect and fix".to_owned(),
                    attachments: Vec::new(),
                    mode: PromptMode::Normal,
                },
            ),
            make_entry(
                "a-think",
                TimelineEntryKind::AssistantMessage {
                    text: "   ".to_owned(),
                    thinking: Some("Checking files first".to_owned()),
                    is_streaming: false,
                    model_id: None,
                    usage: None,
                },
            ),
            make_tool(
                "t1",
                "read",
                ToolKind::Read,
                ToolCallStatus::Completed,
                json!({ "path": "Cargo.toml" }),
            ),
            make_tool(
                "t2",
                "grep",
                ToolKind::Search,
                ToolCallStatus::Completed,
                json!({ "pattern": "timeout" }),
            ),
            make_tool(
                "t3",
                "bash",
                ToolKind::Bash,
                ToolCallStatus::Completed,
                json!({ "command": "cargo check" }),
            ),
            edit_with_diff,
            make_tool(
                "t-err",
                "bash",
                ToolKind::Bash,
                ToolCallStatus::Failed,
                json!({ "command": "cargo test" }),
            ),
            make_entry(
                "a-final",
                TimelineEntryKind::AssistantMessage {
                    text: "Here is the root cause and fix.".to_owned(),
                    thinking: None,
                    is_streaming: false,
                    model_id: None,
                    usage: None,
                },
            ),
            make_entry(
                "u2",
                TimelineEntryKind::UserMessage {
                    text: "Re-run tests".to_owned(),
                    attachments: Vec::new(),
                    mode: PromptMode::Normal,
                },
            ),
            make_tool(
                "t-run",
                "bash",
                ToolKind::Bash,
                ToolCallStatus::Running,
                json!({ "command": "cargo test" }),
            ),
        ];

        let indexed: Vec<(usize, &TimelineEntry)> = entries.iter().enumerate().collect();
        let grouped = group_turn_activities(&indexed);

        // Expected sequence:
        // 0: Single(u1)
        // 1: ActivityGroup(a-think, t1, t2, t3)
        // 2: Single(t-diff)  -- inline diff stays prominent
        // 3: Single(t-err)   -- failed tool stays prominent
        // 4: Single(a-final) -- substantive reply stays standalone
        // 5: Single(u2)
        // 6: Single(t-run)   -- running tool stays prominent
        assert_eq!(grouped.len(), 7);
        assert!(matches!(grouped[0], TimelineGroupItem::Single(0, e) if e.id == "u1"));
        match &grouped[1] {
            TimelineGroupItem::ActivityGroup(group) => {
                assert_eq!(group.entries.len(), 4);
                assert_eq!(group.stats.total_tools, 3);
                assert_eq!(group.stats.read_count, 1);
                assert_eq!(group.stats.search_count, 1);
                assert_eq!(group.stats.bash_count, 1);
                assert_eq!(group.stats.thinking_steps, 1);
                assert!(!group.has_active_or_error);
            }
            other => panic!("expected ActivityGroup at index 1, got {other:?}"),
        }
        assert!(matches!(grouped[2], TimelineGroupItem::Single(_, e) if e.id == "t-diff"));
        assert!(matches!(grouped[3], TimelineGroupItem::Single(_, e) if e.id == "t-err"));
        assert!(matches!(grouped[4], TimelineGroupItem::Single(_, e) if e.id == "a-final"));
        assert!(matches!(grouped[5], TimelineGroupItem::Single(_, e) if e.id == "u2"));
        assert!(matches!(grouped[6], TimelineGroupItem::Single(_, e) if e.id == "t-run"));
    }
}
