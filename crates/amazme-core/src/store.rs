use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::approval::{ApprovalDecision, ApprovalOutcome, ApprovalRequest};
use crate::context::DesktopContext;
use crate::diff::DiffFile;
use crate::event::{HarnessEvent, HarnessEventKind};
use crate::harness::{
    DiscoveredHarness, HarnessKind, ModelCatalogEntry, ProviderSummary, ThinkingLevel,
    WorkspaceFileItem,
};
use crate::persistence::{ApprovalModePreset, Preferences, WorkspaceEntry};
use crate::session::{
    HistoricalSessionEntry, SessionId, SessionSnapshot, SessionStatus, SessionSummary, SessionTree,
};
use crate::timeline::{
    NoticeLevel, TimelineEntry, TimelineEntryKind, ToolCallState, ToolCallStatus, ToolKind,
};

const TOOL_PREVIEW_MAX_BYTES: usize = 320;
const RESOLVED_APPROVAL_HISTORY_LIMIT: usize = 200;
const AUTO_TITLE_MAX_CHARS: usize = 32;

/// Single pending approval tracked in the global cross-session [`ApprovalInbox`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalInboxItem {
    pub request: ApprovalRequest,
    pub harness: HarnessKind,
    pub session_title: String,
}

/// Audit record of a resolved approval decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedApproval {
    pub request_id: String,
    pub session_id: SessionId,
    pub harness: HarnessKind,
    pub title: String,
    pub outcome: ApprovalOutcome,
    pub resolved_at: DateTime<Utc>,
}

/// Global inbox aggregating pending approval requests across all parallel harness sessions.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApprovalInbox {
    items: Vec<ApprovalInboxItem>,
    #[serde(default)]
    resolved_history: Vec<ResolvedApproval>,
}

impl ApprovalInbox {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or update a pending approval request while preserving queue order.
    pub fn push(&mut self, request: ApprovalRequest, harness: HarnessKind, session_title: String) {
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|item| item.request.id == request.id)
        {
            existing.request = request;
            existing.harness = harness;
            existing.session_title = session_title;
            return;
        }
        self.items.push(ApprovalInboxItem {
            request,
            harness,
            session_title,
        });
    }

    /// Remove and return a pending approval by `approval_id`.
    pub fn remove(&mut self, approval_id: &str) -> Option<ApprovalInboxItem> {
        let pos = self
            .items
            .iter()
            .position(|item| item.request.id == approval_id)?;
        Some(self.items.remove(pos))
    }

    /// Look up a pending approval item by `approval_id`.
    pub fn find(&self, approval_id: &str) -> Option<&ApprovalInboxItem> {
        self.items
            .iter()
            .find(|item| item.request.id == approval_id)
    }

    /// Find the owning [`SessionId`] for a pending `approval_id`.
    pub fn session_id_for(&self, approval_id: &str) -> Option<&SessionId> {
        self.find(approval_id).map(|item| &item.request.session_id)
    }

    /// All pending approvals in arrival order.
    pub fn items(&self) -> &[ApprovalInboxItem] {
        &self.items
    }

    /// Pending approvals scoped to a single session.
    pub fn items_for_session(&self, session_id: &SessionId) -> Vec<&ApprovalInboxItem> {
        self.items
            .iter()
            .filter(|item| &item.request.session_id == session_id)
            .collect()
    }

    /// Total number of pending approvals across all sessions.
    pub fn count(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Pending approval count for a single session.
    pub fn count_for_session(&self, session_id: &SessionId) -> usize {
        self.items
            .iter()
            .filter(|item| &item.request.session_id == session_id)
            .count()
    }

    /// Remove all pending approvals belonging to `session_id`; returns how many were removed.
    pub fn clear_session(&mut self, session_id: &SessionId) -> usize {
        let before = self.items.len();
        self.items
            .retain(|item| &item.request.session_id != session_id);
        before - self.items.len()
    }

    /// Keep cached session titles synchronized when a session is renamed.
    pub fn update_session_title(&mut self, session_id: &SessionId, title: &str) {
        for item in &mut self.items {
            if &item.request.session_id == session_id {
                item.session_title = title.to_owned();
            }
        }
    }

    /// Resolve a pending approval, moving it into the bounded resolution history.
    pub fn resolve(
        &mut self,
        approval_id: &str,
        outcome: ApprovalOutcome,
        resolved_at: DateTime<Utc>,
    ) -> Option<ResolvedApproval> {
        let item = self.remove(approval_id)?;
        let record = ResolvedApproval {
            request_id: item.request.id,
            session_id: item.request.session_id,
            harness: item.harness,
            title: item.request.title,
            outcome,
            resolved_at,
        };
        self.resolved_history.push(record.clone());
        if self.resolved_history.len() > RESOLVED_APPROVAL_HISTORY_LIMIT {
            let overflow = self.resolved_history.len() - RESOLVED_APPROVAL_HISTORY_LIMIT;
            self.resolved_history.drain(0..overflow);
        }
        Some(record)
    }

    /// Recent resolved approval audit records.
    pub fn resolved_history(&self) -> &[ResolvedApproval] {
        &self.resolved_history
    }

    pub fn clear_resolved_history(&mut self) {
        self.resolved_history.clear();
    }
}

/// Active error banner shown at the top of a session view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionErrorBanner {
    pub code: String,
    pub message: String,
    pub recoverable: bool,
    pub timestamp: DateTime<Utc>,
}

/// Complete client-side state for one parallel harness session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub summary: SessionSummary,
    pub entries: Vec<TimelineEntry>,
    pub active_leaf_id: Option<String>,
    pub diffs: Vec<DiffFile>,
    pub session_tree: Option<SessionTree>,
    pub pending_approvals: Vec<ApprovalRequest>,
    pub extension_statuses: BTreeMap<String, String>,
    pub extension_widgets: BTreeMap<String, Vec<String>>,
    pub error_banner: Option<SessionErrorBanner>,
    pub is_compacting: bool,
    #[serde(skip)]
    entry_index: HashMap<String, usize>,
    #[serde(skip)]
    tool_call_index: HashMap<String, usize>,
}

impl PartialEq for SessionState {
    fn eq(&self, other: &Self) -> bool {
        self.summary == other.summary
            && self.entries == other.entries
            && self.active_leaf_id == other.active_leaf_id
            && self.diffs == other.diffs
            && self.session_tree == other.session_tree
            && self.pending_approvals == other.pending_approvals
            && self.extension_statuses == other.extension_statuses
            && self.extension_widgets == other.extension_widgets
            && self.error_banner == other.error_banner
            && self.is_compacting == other.is_compacting
    }
}

impl SessionState {
    /// Construct an empty session state from a summary.
    pub fn from_summary(summary: SessionSummary) -> Self {
        Self {
            summary,
            entries: Vec::new(),
            active_leaf_id: None,
            diffs: Vec::new(),
            session_tree: None,
            pending_approvals: Vec::new(),
            extension_statuses: BTreeMap::new(),
            extension_widgets: BTreeMap::new(),
            error_banner: None,
            is_compacting: false,
            entry_index: HashMap::new(),
            tool_call_index: HashMap::new(),
        }
    }

    /// Construct a hydrated session state from a driver [`SessionSnapshot`].
    pub fn from_snapshot(snapshot: SessionSnapshot) -> Self {
        let mut state = Self::from_summary(snapshot.summary);
        state.entries = snapshot.entries;
        state.active_leaf_id = snapshot.active_leaf_id;
        state.rebuild_indices();
        state
    }

    fn placeholder(session_id: SessionId, harness: HarnessKind, timestamp: DateTime<Utc>) -> Self {
        let title = format!("{} Session", harness.display_name());
        Self::from_summary(SessionSummary {
            id: session_id,
            harness,
            title,
            workspace_path: None,
            git_branch: None,
            provider: None,
            model_id: None,
            thinking_level: ThinkingLevel::default(),
            status: SessionStatus::Idle,
            message_count: 0,
            pending_message_count: 0,
            pending_approval_count: 0,
            context_budget: None,
            parent_session_id: None,
            created_at: timestamp,
            updated_at: timestamp,
            is_pinned: false,
            has_unread: false,
            approval_mode: ApprovalModePreset::default(),
            supported_thinking_levels: Vec::new(),
        })
    }

    /// Rebuild O(1) entry and tool-call lookup indices (e.g. after deserialization).
    pub fn rebuild_indices(&mut self) {
        self.entry_index.clear();
        self.tool_call_index.clear();
        for (idx, entry) in self.entries.iter().enumerate() {
            self.entry_index.insert(entry.id.clone(), idx);
            if let TimelineEntryKind::ToolCall(tc) = &entry.kind {
                self.tool_call_index.insert(tc.call_id.clone(), idx);
            }
        }
    }

    fn ensure_indices(&mut self) {
        if self.entry_index.len() != self.entries.len() {
            self.rebuild_indices();
        }
    }

    /// Look up a timeline entry by its `entry_id`.
    pub fn entry(&self, entry_id: &str) -> Option<&TimelineEntry> {
        if let Some(&idx) = self.entry_index.get(entry_id) {
            return self.entries.get(idx);
        }
        self.entries.iter().find(|e| e.id == entry_id)
    }

    /// Look up a tool call state by its `call_id`.
    pub fn tool_call(&self, call_id: &str) -> Option<&ToolCallState> {
        if let Some(&idx) = self.tool_call_index.get(call_id)
            && let Some(TimelineEntry {
                kind: TimelineEntryKind::ToolCall(tc),
                ..
            }) = self.entries.get(idx)
        {
            return Some(tc);
        }
        self.entries.iter().find_map(|entry| match &entry.kind {
            TimelineEntryKind::ToolCall(tc) if tc.call_id == call_id => Some(tc),
            _ => None,
        })
    }

    /// Look up a tracked diff file by path.
    pub fn diff_for_path(&self, path: &str) -> Option<&DiffFile> {
        self.diffs.iter().find(|d| d.path == path)
    }

    fn push_entry(&mut self, entry: TimelineEntry) -> usize {
        self.ensure_indices();
        let idx = self.entries.len();
        self.entry_index.insert(entry.id.clone(), idx);
        if let TimelineEntryKind::ToolCall(tc) = &entry.kind {
            self.tool_call_index.insert(tc.call_id.clone(), idx);
        }
        self.active_leaf_id = Some(entry.id.clone());
        self.entries.push(entry);
        idx
    }

    fn upsert_diff(&mut self, diff: DiffFile) {
        if let Some(existing) = self.diffs.iter_mut().find(|d| d.path == diff.path) {
            *existing = diff;
        } else {
            self.diffs.push(diff);
        }
    }

    fn finalize_streaming_messages(&mut self) {
        for entry in &mut self.entries {
            if let TimelineEntryKind::AssistantMessage { is_streaming, .. } = &mut entry.kind {
                *is_streaming = false;
            }
        }
    }

    fn apply_text_delta(&mut self, entry_id: String, delta: String, timestamp: DateTime<Utc>) {
        self.ensure_indices();
        if let Some(&idx) = self.entry_index.get(&entry_id)
            && let Some(entry) = self.entries.get_mut(idx)
            && let TimelineEntryKind::AssistantMessage {
                text, is_streaming, ..
            } = &mut entry.kind
        {
            text.push_str(&delta);
            *is_streaming = true;
            self.summary.updated_at = timestamp;
            if self.summary.status != SessionStatus::AwaitingApproval {
                self.summary.status = SessionStatus::Streaming;
            }
            return;
        }

        let entry = TimelineEntry {
            id: entry_id,
            session_id: self.summary.id.clone(),
            parent_id: self.active_leaf_id.clone(),
            timestamp,
            kind: TimelineEntryKind::AssistantMessage {
                text: delta,
                thinking: None,
                is_streaming: true,
                model_id: self.summary.model_id.clone(),
                usage: None,
            },
        };
        self.push_entry(entry);
        self.summary.message_count += 1;
        self.summary.updated_at = timestamp;
        if self.summary.status != SessionStatus::AwaitingApproval {
            self.summary.status = SessionStatus::Streaming;
        }
    }

    fn apply_thinking_delta(&mut self, entry_id: String, delta: String, timestamp: DateTime<Utc>) {
        self.ensure_indices();
        if let Some(&idx) = self.entry_index.get(&entry_id)
            && let Some(entry) = self.entries.get_mut(idx)
            && let TimelineEntryKind::AssistantMessage {
                thinking,
                is_streaming,
                ..
            } = &mut entry.kind
        {
            thinking.get_or_insert_with(String::new).push_str(&delta);
            *is_streaming = true;
            self.summary.updated_at = timestamp;
            if self.summary.status != SessionStatus::AwaitingApproval {
                self.summary.status = SessionStatus::Streaming;
            }
            return;
        }

        let entry = TimelineEntry {
            id: entry_id,
            session_id: self.summary.id.clone(),
            parent_id: self.active_leaf_id.clone(),
            timestamp,
            kind: TimelineEntryKind::AssistantMessage {
                text: String::new(),
                thinking: Some(delta),
                is_streaming: true,
                model_id: self.summary.model_id.clone(),
                usage: None,
            },
        };
        self.push_entry(entry);
        self.summary.message_count += 1;
        self.summary.updated_at = timestamp;
        if self.summary.status != SessionStatus::AwaitingApproval {
            self.summary.status = SessionStatus::Streaming;
        }
    }

    fn apply_timeline_entry(&mut self, incoming: TimelineEntry) {
        self.ensure_indices();
        if let TimelineEntryKind::DiffPreview(ref diff) = incoming.kind {
            self.upsert_diff(diff.clone());
        } else if let TimelineEntryKind::ToolCall(ref tc) = incoming.kind
            && let Some(ref diff) = tc.diff
        {
            self.upsert_diff(diff.clone());
        }

        if let Some(&idx) = self.entry_index.get(&incoming.id)
            && let Some(existing) = self.entries.get_mut(idx)
        {
            match (&mut existing.kind, incoming.kind) {
                (
                    TimelineEntryKind::AssistantMessage {
                        text: cur_text,
                        thinking: cur_thinking,
                        is_streaming: cur_streaming,
                        model_id: cur_model,
                        usage: cur_usage,
                    },
                    TimelineEntryKind::AssistantMessage {
                        text: new_text,
                        thinking: new_thinking,
                        is_streaming: new_streaming,
                        model_id: new_model,
                        usage: new_usage,
                    },
                ) => {
                    if !new_text.is_empty() {
                        *cur_text = new_text;
                    }
                    if let Some(thinking) = new_thinking {
                        *cur_thinking = Some(thinking);
                    }
                    *cur_streaming = new_streaming;
                    if new_model.is_some() {
                        *cur_model = new_model;
                    }
                    if new_usage.is_some() {
                        *cur_usage = new_usage;
                    }
                }
                (_, new_kind) => {
                    if let TimelineEntryKind::ToolCall(ref tc) = new_kind {
                        self.tool_call_index.insert(tc.call_id.clone(), idx);
                    }
                    existing.kind = new_kind;
                }
            }
            existing.timestamp = incoming.timestamp;
            self.summary.updated_at = incoming.timestamp;
            return;
        }

        let counts_as_message = matches!(
            incoming.kind,
            TimelineEntryKind::UserMessage { .. } | TimelineEntryKind::AssistantMessage { .. }
        );
        self.summary.updated_at = incoming.timestamp;
        self.push_entry(incoming);
        if counts_as_message {
            self.summary.message_count += 1;
        }
    }

    fn apply_tool_started(&mut self, tool: ToolCallState, timestamp: DateTime<Utc>) {
        self.ensure_indices();
        if let Some(ref diff) = tool.diff {
            self.upsert_diff(diff.clone());
        }

        if let Some(&idx) = self.tool_call_index.get(&tool.call_id)
            && let Some(TimelineEntry {
                kind: TimelineEntryKind::ToolCall(existing),
                ..
            }) = self.entries.get_mut(idx)
        {
            let existing_output = existing.output_full.take();
            let existing_preview = existing.output_preview.take();
            let existing_sandbox = existing.sandbox.take();
            let existing_diff = existing.diff.take();
            *existing = tool;
            if existing.output_full.is_none() {
                existing.output_full = existing_output;
            }
            if existing.output_preview.is_none() {
                existing.output_preview = existing_preview;
            }
            if existing.sandbox.is_none() {
                existing.sandbox = existing_sandbox;
            }
            if existing.diff.is_none() {
                existing.diff = existing_diff;
            }
            self.summary.updated_at = timestamp;
            return;
        }

        let entry = TimelineEntry {
            id: format!("tool:{}", tool.call_id),
            session_id: self.summary.id.clone(),
            parent_id: self.active_leaf_id.clone(),
            timestamp,
            kind: TimelineEntryKind::ToolCall(tool),
        };
        self.push_entry(entry);
        self.summary.updated_at = timestamp;
    }

    fn apply_tool_output_delta(
        &mut self,
        call_id: String,
        chunk: String,
        timestamp: DateTime<Utc>,
    ) {
        self.ensure_indices();
        if let Some(&idx) = self.tool_call_index.get(&call_id)
            && let Some(TimelineEntry {
                kind: TimelineEntryKind::ToolCall(tc),
                ..
            }) = self.entries.get_mut(idx)
        {
            let full = tc.output_full.get_or_insert_with(String::new);
            full.push_str(&chunk);
            append_bounded_preview(&mut tc.output_preview, &chunk);
            if tc.status == ToolCallStatus::Pending {
                tc.status = ToolCallStatus::Running;
            }
            self.summary.updated_at = timestamp;
            return;
        }

        // Synthesize a running tool call if an output chunk arrives before `ToolCallStarted`.
        let mut preview = None;
        append_bounded_preview(&mut preview, &chunk);
        let synthesized = ToolCallState {
            call_id: call_id.clone(),
            name: "tool".to_owned(),
            kind: ToolKind::Other,
            status: ToolCallStatus::Running,
            title: None,
            raw_input: serde_json::Value::Null,
            output_preview: preview,
            output_full: Some(chunk),
            diff: None,
            sandbox: None,
            is_error: false,
            started_at: timestamp,
            finished_at: None,
            duration_ms: None,
        };
        let entry = TimelineEntry {
            id: format!("tool:{call_id}"),
            session_id: self.summary.id.clone(),
            parent_id: self.active_leaf_id.clone(),
            timestamp,
            kind: TimelineEntryKind::ToolCall(synthesized),
        };
        self.push_entry(entry);
        self.summary.updated_at = timestamp;
    }

    fn apply_tool_finished(&mut self, mut finished: ToolCallState, timestamp: DateTime<Utc>) {
        self.ensure_indices();
        if let Some(&idx) = self.tool_call_index.get(&finished.call_id)
            && let Some(TimelineEntry {
                kind: TimelineEntryKind::ToolCall(existing),
                ..
            }) = self.entries.get_mut(idx)
        {
            if finished.output_full.is_none() {
                finished.output_full = existing.output_full.take();
            }
            if finished.output_preview.is_none() {
                finished.output_preview = existing
                    .output_preview
                    .take()
                    .or_else(|| finished.output_full.as_deref().map(truncate_preview));
            }
            if finished.sandbox.is_none() {
                finished.sandbox = existing.sandbox.take();
            }
            if finished.diff.is_none() {
                finished.diff = existing.diff.take();
            }
            if finished.finished_at.is_none() {
                finished.finished_at = Some(timestamp);
            }
            let diff_to_upsert = finished.diff.clone();
            *existing = finished;
            if let Some(diff) = diff_to_upsert {
                self.upsert_diff(diff);
            }
            self.summary.updated_at = timestamp;
            return;
        }

        if finished.output_preview.is_none()
            && let Some(ref full) = finished.output_full
        {
            finished.output_preview = Some(truncate_preview(full));
        }
        if finished.finished_at.is_none() {
            finished.finished_at = Some(timestamp);
        }
        if let Some(ref diff) = finished.diff {
            self.upsert_diff(diff.clone());
        }

        let entry = TimelineEntry {
            id: format!("tool:{}", finished.call_id),
            session_id: self.summary.id.clone(),
            parent_id: self.active_leaf_id.clone(),
            timestamp,
            kind: TimelineEntryKind::ToolCall(finished),
        };
        self.push_entry(entry);
        self.summary.updated_at = timestamp;
    }

    fn set_tool_call_status(&mut self, call_id: &str, status: ToolCallStatus) {
        self.ensure_indices();
        if let Some(&idx) = self.tool_call_index.get(call_id)
            && let Some(TimelineEntry {
                kind: TimelineEntryKind::ToolCall(tc),
                ..
            }) = self.entries.get_mut(idx)
        {
            tc.status = status;
        }
    }

    fn record_approval_resolved(&mut self, request_id: &str, outcome: &ApprovalOutcome) {
        let removed_tool_call_id = self
            .pending_approvals
            .iter()
            .position(|r| r.id == request_id)
            .map(|pos| self.pending_approvals.remove(pos))
            .and_then(|req| req.tool_call_id);

        // Synchronize the inline timeline approval card so it immediately reflects the resolution.
        let approval_entry_id = format!("approval:{request_id}");
        let mut updated_inline = false;
        self.ensure_indices();
        if let Some(&idx) = self.entry_index.get(&approval_entry_id)
            && let Some(TimelineEntry {
                kind: TimelineEntryKind::Approval(req),
                ..
            }) = self.entries.get_mut(idx)
            && req.id == request_id
        {
            req.resolution = Some(outcome.clone());
            updated_inline = true;
        }
        if !updated_inline {
            for entry in &mut self.entries {
                if let TimelineEntryKind::Approval(req) = &mut entry.kind
                    && req.id == request_id
                {
                    req.resolution = Some(outcome.clone());
                }
            }
        }

        if let Some(call_id) = removed_tool_call_id {
            let next_tool_status = match outcome {
                ApprovalOutcome::ApproveOnce
                | ApprovalOutcome::ApproveSession
                | ApprovalOutcome::Select { .. }
                | ApprovalOutcome::Input { .. } => ToolCallStatus::Running,
                ApprovalOutcome::Deny { .. } => ToolCallStatus::Failed,
                ApprovalOutcome::Cancel => ToolCallStatus::Cancelled,
            };
            self.set_tool_call_status(&call_id, next_tool_status);
        }

        self.summary.pending_approval_count = self.pending_approvals.len();
        if self.pending_approvals.is_empty()
            && self.summary.status == SessionStatus::AwaitingApproval
        {
            self.summary.status = match outcome {
                ApprovalOutcome::Cancel => SessionStatus::Idle,
                _ => SessionStatus::Streaming,
            };
        }
    }
}

/// Complete unified client state for the AmazMe desktop cockpit.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppState {
    pub workspaces: Vec<WorkspaceEntry>,
    pub active_workspace_id: Option<String>,
    pub sessions: Vec<SessionState>,
    pub active_session_id: Option<SessionId>,
    pub discovered_harnesses: Vec<DiscoveredHarness>,
    pub desktop_context: DesktopContext,
    pub approval_inbox: ApprovalInbox,
    #[serde(default)]
    pub historical_sessions: Vec<HistoricalSessionEntry>,
    #[serde(default)]
    pub providers: Vec<ProviderSummary>,
    #[serde(default)]
    pub model_catalog: BTreeMap<String, Vec<ModelCatalogEntry>>,
    #[serde(default)]
    pub workspace_files: Vec<WorkspaceFileItem>,
    #[serde(default)]
    pub pinned_session_ids: Vec<SessionId>,
    #[serde(skip)]
    session_index: HashMap<SessionId, usize>,
}

impl PartialEq for AppState {
    fn eq(&self, other: &Self) -> bool {
        self.workspaces == other.workspaces
            && self.active_workspace_id == other.active_workspace_id
            && self.sessions == other.sessions
            && self.active_session_id == other.active_session_id
            && self.discovered_harnesses == other.discovered_harnesses
            && self.desktop_context == other.desktop_context
            && self.approval_inbox == other.approval_inbox
            && self.historical_sessions == other.historical_sessions
            && self.providers == other.providers
            && self.model_catalog == other.model_catalog
            && self.workspace_files == other.workspace_files
            && self.pinned_session_ids == other.pinned_session_ids
    }
}

impl AppState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed initial workspace state from persisted explicit [`Preferences`].
    pub fn from_preferences(prefs: &Preferences) -> Self {
        let active_workspace_id = prefs.workspaces.first().map(|w| w.id.clone());
        let active_workspace_path = prefs.workspaces.first().map(|w| w.path.clone());
        let mut state = Self {
            workspaces: prefs.workspaces.clone(),
            active_workspace_id,
            ..Self::default()
        };
        state.desktop_context.active_workspace = active_workspace_path.clone();
        state.desktop_context.terminal_cwd = active_workspace_path;
        state
    }

    /// Rebuild internal session lookup indices (e.g. after deserialization).
    pub fn rebuild_indices(&mut self) {
        self.session_index.clear();
        for (idx, session) in self.sessions.iter_mut().enumerate() {
            session.rebuild_indices();
            self.session_index.insert(session.summary.id.clone(), idx);
        }
    }

    fn ensure_session_index(&mut self) {
        if self.session_index.len() != self.sessions.len() {
            self.session_index.clear();
            for (idx, session) in self.sessions.iter().enumerate() {
                self.session_index.insert(session.summary.id.clone(), idx);
            }
        }
    }

    fn session_idx(&mut self, session_id: &SessionId) -> Option<usize> {
        self.ensure_session_index();
        self.session_index.get(session_id).copied()
    }

    fn ensure_session_idx(
        &mut self,
        session_id: &SessionId,
        harness: &HarnessKind,
        timestamp: DateTime<Utc>,
    ) -> usize {
        if let Some(idx) = self.session_idx(session_id) {
            return idx;
        }
        let idx = self.sessions.len();
        self.sessions.push(SessionState::placeholder(
            session_id.clone(),
            harness.clone(),
            timestamp,
        ));
        self.session_index.insert(session_id.clone(), idx);
        if self.active_session_id.is_none() {
            self.active_session_id = Some(session_id.clone());
            self.desktop_context.active_session_id = Some(session_id.clone());
        }
        idx
    }

    /// Add or update a session summary.
    pub fn upsert_session(&mut self, mut summary: SessionSummary) {
        let session_id = summary.id.clone();
        if summary.is_pinned && !self.pinned_session_ids.contains(&session_id) {
            self.pinned_session_ids.push(session_id.clone());
        } else if self.pinned_session_ids.contains(&session_id) {
            summary.is_pinned = true;
        }

        if let Some(idx) = self.session_idx(&session_id) {
            let session = &mut self.sessions[idx];
            let pending_count = session.pending_approvals.len();
            let prev_budget = session.summary.context_budget.clone();
            let prev_title = session.summary.title.clone();
            let prev_unread = session.summary.has_unread;
            let prev_thinking_levels = session.summary.supported_thinking_levels.clone();
            let is_active = self.active_session_id.as_ref() == Some(&session_id);

            session.summary = summary;
            if session.summary.context_budget.is_none() {
                session.summary.context_budget = prev_budget;
            }
            if !is_default_session_title(&prev_title, &session.summary.harness)
                && is_default_session_title(&session.summary.title, &session.summary.harness)
            {
                session.summary.title = prev_title;
            }
            if session.summary.supported_thinking_levels.is_empty() {
                session.summary.supported_thinking_levels = prev_thinking_levels;
            }
            session.summary.has_unread = if is_active {
                false
            } else {
                session.summary.has_unread || prev_unread
            };
            session.summary.pending_approval_count = pending_count;
            let title = session.summary.title.clone();
            self.approval_inbox
                .update_session_title(&session_id, &title);
            return;
        }

        let idx = self.sessions.len();
        self.sessions.push(SessionState::from_summary(summary));
        self.session_index.insert(session_id.clone(), idx);
        if self.active_session_id.is_none() {
            self.active_session_id = Some(session_id.clone());
            self.desktop_context.active_session_id = Some(session_id);
            self.sessions[idx].summary.has_unread = false;
        }
    }

    /// Hydrate a full [`SessionSnapshot`] (replacing entries and refreshing indices).
    pub fn hydrate_session(&mut self, mut snapshot: SessionSnapshot) {
        let session_id = snapshot.summary.id.clone();
        let harness = snapshot.summary.harness.clone();
        if snapshot.summary.is_pinned && !self.pinned_session_ids.contains(&session_id) {
            self.pinned_session_ids.push(session_id.clone());
        } else if self.pinned_session_ids.contains(&session_id) {
            snapshot.summary.is_pinned = true;
        }
        let title = snapshot.summary.title.clone();
        let state = SessionState::from_snapshot(snapshot);

        if let Some(idx) = self.session_idx(&session_id) {
            let existing_approvals = std::mem::take(&mut self.sessions[idx].pending_approvals);
            let existing_tree = self.sessions[idx].session_tree.take();
            let prev_thinking_levels = self.sessions[idx].summary.supported_thinking_levels.clone();
            let mut next = state;
            next.pending_approvals = existing_approvals;
            next.summary.pending_approval_count = next.pending_approvals.len();
            next.session_tree = existing_tree;
            if next.summary.supported_thinking_levels.is_empty() {
                next.summary.supported_thinking_levels = prev_thinking_levels;
            }
            self.sessions[idx] = next;
        } else {
            let idx = self.sessions.len();
            self.sessions.push(state);
            self.session_index.insert(session_id.clone(), idx);
        }

        self.approval_inbox
            .update_session_title(&session_id, &title);
        // Ensure any pending approval cards present in hydrated entries remain consistent.
        if let Some(idx) = self.session_idx(&session_id) {
            let pending = self.sessions[idx].pending_approvals.clone();
            for req in pending {
                self.approval_inbox
                    .push(req, harness.clone(), title.clone());
            }
        }
        if self.active_session_id.is_none() {
            self.active_session_id = Some(session_id.clone());
            self.desktop_context.active_session_id = Some(session_id.clone());
            if let Some(idx) = self.session_idx(&session_id) {
                self.sessions[idx].summary.has_unread = false;
            }
        }
    }

    /// Close and remove a session, cleaning its pending approvals from [`ApprovalInbox`].
    pub fn remove_session(&mut self, session_id: &SessionId) -> Option<SessionState> {
        let idx = self.session_idx(session_id)?;
        let removed = self.sessions.remove(idx);
        self.approval_inbox.clear_session(session_id);
        self.pinned_session_ids.retain(|pid| pid != session_id);

        // Re-index remaining sessions after vector removal.
        self.session_index.clear();
        for (i, s) in self.sessions.iter().enumerate() {
            self.session_index.insert(s.summary.id.clone(), i);
        }

        if self.active_session_id.as_ref() == Some(session_id) {
            self.active_session_id = self.sessions.first().map(|s| s.summary.id.clone());
            self.desktop_context.active_session_id = self.active_session_id.clone();
            if let Some(first) = self.sessions.first_mut() {
                first.summary.has_unread = false;
            }
        }

        Some(removed)
    }

    /// Switch the active session pointer and clear its unread marker. Returns `true` if the session exists.
    pub fn select_session(&mut self, session_id: &SessionId) -> bool {
        if let Some(idx) = self.session_idx(session_id) {
            self.active_session_id = Some(session_id.clone());
            self.desktop_context.active_session_id = Some(session_id.clone());
            self.sessions[idx].summary.has_unread = false;
            true
        } else {
            false
        }
    }

    pub fn session(&self, session_id: &SessionId) -> Option<&SessionState> {
        if let Some(&idx) = self.session_index.get(session_id) {
            return self.sessions.get(idx);
        }
        self.sessions.iter().find(|s| &s.summary.id == session_id)
    }

    pub fn session_mut(&mut self, session_id: &SessionId) -> Option<&mut SessionState> {
        let idx = self.session_idx(session_id)?;
        self.sessions.get_mut(idx)
    }

    pub fn active_session(&self) -> Option<&SessionState> {
        let id = self.active_session_id.as_ref()?;
        self.session(id)
    }

    pub fn active_session_mut(&mut self) -> Option<&mut SessionState> {
        let id = self.active_session_id.clone()?;
        self.session_mut(&id)
    }

    pub fn add_workspace(&mut self, entry: WorkspaceEntry) {
        if let Some(existing) = self
            .workspaces
            .iter_mut()
            .find(|w| w.id == entry.id || w.path == entry.path)
        {
            *existing = entry.clone();
            if self.active_workspace_id.is_none() {
                self.active_workspace_id = Some(existing.id.clone());
                self.desktop_context.active_workspace = Some(existing.path.clone());
                if self.desktop_context.terminal_cwd.is_none() {
                    self.desktop_context.terminal_cwd = Some(existing.path.clone());
                }
            }
            return;
        }
        if self.active_workspace_id.is_none() {
            self.active_workspace_id = Some(entry.id.clone());
            self.desktop_context.active_workspace = Some(entry.path.clone());
            if self.desktop_context.terminal_cwd.is_none() {
                self.desktop_context.terminal_cwd = Some(entry.path.clone());
            }
        }
        self.workspaces.push(entry);
    }

    pub fn remove_workspace(&mut self, workspace_id: &str) -> bool {
        let Some(pos) = self.workspaces.iter().position(|w| w.id == workspace_id) else {
            return false;
        };
        self.workspaces.remove(pos);
        if self.active_workspace_id.as_deref() == Some(workspace_id) {
            self.active_workspace_id = self.workspaces.first().map(|w| w.id.clone());
            let next_path = self.workspaces.first().map(|w| w.path.clone());
            self.desktop_context.active_workspace = next_path.clone();
            self.desktop_context.terminal_cwd = next_path;
            self.workspace_files.clear();
        }
        true
    }

    pub fn select_workspace(&mut self, workspace_id: &str) -> bool {
        if let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id) {
            let changed = self.active_workspace_id.as_deref() != Some(workspace_id);
            let ws_id = ws.id.clone();
            let ws_path = ws.path.clone();
            self.active_workspace_id = Some(ws_id);
            self.desktop_context.active_workspace = Some(ws_path.clone());
            if changed {
                self.desktop_context.terminal_cwd = Some(ws_path);
                self.workspace_files.clear();
            }
            true
        } else {
            false
        }
    }

    pub fn active_workspace(&self) -> Option<&WorkspaceEntry> {
        let id = self.active_workspace_id.as_deref()?;
        self.workspaces.iter().find(|w| w.id == id)
    }

    pub fn set_discovered_harnesses(&mut self, harnesses: Vec<DiscoveredHarness>) {
        self.discovered_harnesses = harnesses;
    }

    pub fn set_desktop_context(&mut self, context: DesktopContext) {
        self.desktop_context = context;
    }

    pub fn set_historical_sessions(&mut self, sessions: Vec<HistoricalSessionEntry>) {
        self.historical_sessions = sessions;
    }

    pub fn set_providers(&mut self, providers: Vec<ProviderSummary>) {
        self.providers = providers;
    }

    pub fn set_model_catalog(&mut self, catalog: BTreeMap<String, Vec<ModelCatalogEntry>>) {
        self.model_catalog = catalog;
    }

    pub fn set_harness_models(
        &mut self,
        harness_slug: impl Into<String>,
        models: Vec<ModelCatalogEntry>,
    ) {
        self.model_catalog.insert(harness_slug.into(), models);
    }

    pub fn set_workspace_files(&mut self, files: Vec<WorkspaceFileItem>) {
        self.workspace_files = files;
    }

    pub fn set_session_tree(&mut self, session_id: &SessionId, tree: SessionTree) {
        if let Some(session) = self.session_mut(session_id) {
            session.active_leaf_id = tree.active_leaf_id.clone();
            session.session_tree = Some(tree);
        }
    }

    /// Rename a session (live and/or historical) and keep approval inbox labels synchronized.
    pub fn rename_session(&mut self, session_id: &SessionId, title: impl AsRef<str>) -> bool {
        let trimmed = title.as_ref().trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut updated = false;
        if let Some(session) = self.session_mut(session_id) {
            session.summary.title = trimmed.to_owned();
            session.summary.updated_at = Utc::now();
            self.approval_inbox
                .update_session_title(session_id, trimmed);
            updated = true;
        }
        for entry in &mut self.historical_sessions {
            if &entry.id == session_id {
                entry.title = trimmed.to_owned();
                updated = true;
            }
        }
        updated
    }

    /// Derive a concise title (at most 32 characters) from the first user prompt, only when
    /// the session still carries a generic default title (e.g. `"Pi Session"`).
    pub fn auto_title_from_prompt(&mut self, session_id: &SessionId, prompt: &str) -> bool {
        let Some(idx) = self.session_idx(session_id) else {
            return false;
        };
        let session = &self.sessions[idx];
        if !is_default_session_title(&session.summary.title, &session.summary.harness) {
            return false;
        }
        let Some(derived) = derive_auto_title(prompt) else {
            return false;
        };
        self.sessions[idx].summary.title = derived.clone();
        self.approval_inbox
            .update_session_title(session_id, &derived);
        true
    }

    /// Clear the unread notification dot for a session.
    pub fn mark_session_read(&mut self, session_id: &SessionId) -> bool {
        if let Some(session) = self.session_mut(session_id) {
            session.summary.has_unread = false;
            true
        } else {
            false
        }
    }

    /// Toggle whether `session_id` is pinned in the sidebar. Returns the new pinned state.
    pub fn toggle_pin_session(&mut self, session_id: &SessionId) -> bool {
        let now_pinned = if let Some(pos) = self
            .pinned_session_ids
            .iter()
            .position(|id| id == session_id)
        {
            self.pinned_session_ids.remove(pos);
            false
        } else {
            self.pinned_session_ids.push(session_id.clone());
            true
        };
        if let Some(session) = self.session_mut(session_id) {
            session.summary.is_pinned = now_pinned;
        }
        now_pinned
    }

    pub fn dismiss_error(&mut self, session_id: &SessionId) {
        if let Some(session) = self.session_mut(session_id) {
            session.error_banner = None;
        }
    }

    /// Update the approval mode preset recorded on a session summary.
    pub fn set_session_approval_mode(
        &mut self,
        session_id: &SessionId,
        mode: ApprovalModePreset,
    ) -> bool {
        if let Some(session) = self.session_mut(session_id) {
            session.summary.approval_mode = mode;
            true
        } else {
            false
        }
    }

    /// Update the supported thinking levels advertised for a session's active model.
    pub fn set_supported_thinking_levels(
        &mut self,
        session_id: &SessionId,
        levels: Vec<ThinkingLevel>,
    ) -> bool {
        if let Some(session) = self.session_mut(session_id) {
            session.summary.supported_thinking_levels = levels;
            true
        } else {
            false
        }
    }

    /// Resolve a pending approval locally from the global [`ApprovalInbox`], returning the
    /// owning [`SessionId`] and [`ApprovalDecision`] to dispatch back to the harness driver.
    pub fn resolve_approval(
        &mut self,
        approval_id: &str,
        outcome: ApprovalOutcome,
    ) -> Option<(SessionId, ApprovalDecision)> {
        let resolved = self
            .approval_inbox
            .resolve(approval_id, outcome.clone(), Utc::now())?;
        let session_id = resolved.session_id;
        if let Some(session) = self.session_mut(&session_id) {
            session.record_approval_resolved(approval_id, &outcome);
        }
        Some((
            session_id,
            ApprovalDecision {
                request_id: approval_id.to_owned(),
                outcome,
            },
        ))
    }

    /// Deterministically reduce a [`HarnessEvent`] into the unified client state.
    pub fn apply_harness_event(&mut self, event: HarnessEvent) {
        let HarnessEvent {
            session_id,
            harness,
            timestamp,
            kind,
        } = event;

        let idx = self.ensure_session_idx(&session_id, &harness, timestamp);

        match kind {
            HarnessEventKind::SessionStateChanged(new_summary) => {
                let is_active = self.active_session_id.as_ref() == Some(&session_id);
                let is_pinned_in_state = self.pinned_session_ids.contains(&session_id);
                let session = &mut self.sessions[idx];
                let prev_budget = session.summary.context_budget.clone();
                let prev_status = session.summary.status;
                let prev_title = session.summary.title.clone();
                let prev_unread = session.summary.has_unread;
                let prev_pinned = session.summary.is_pinned;
                let prev_thinking_levels = session.summary.supported_thinking_levels.clone();
                let next_status = new_summary.status;
                let incoming_unread = new_summary.has_unread;

                session.summary = new_summary;
                if session.summary.context_budget.is_none() {
                    session.summary.context_budget = prev_budget;
                }
                if !is_default_session_title(&prev_title, &session.summary.harness)
                    && is_default_session_title(&session.summary.title, &session.summary.harness)
                {
                    session.summary.title = prev_title;
                }
                if session.summary.supported_thinking_levels.is_empty() {
                    session.summary.supported_thinking_levels = prev_thinking_levels;
                }
                session.summary.is_pinned =
                    session.summary.is_pinned || prev_pinned || is_pinned_in_state;
                session.summary.has_unread = if is_active {
                    false
                } else if prev_status == SessionStatus::Streaming
                    && next_status == SessionStatus::Idle
                {
                    true
                } else {
                    prev_unread || incoming_unread
                };
                session.summary.pending_approval_count = session.pending_approvals.len();
                if next_status != SessionStatus::Streaming {
                    session.finalize_streaming_messages();
                }
                if next_status == SessionStatus::Streaming {
                    session.error_banner = None;
                }
                if next_status != SessionStatus::Compacting {
                    session.is_compacting = false;
                }
                let title = session.summary.title.clone();
                if session.summary.is_pinned && !self.pinned_session_ids.contains(&session_id) {
                    self.pinned_session_ids.push(session_id.clone());
                }
                self.approval_inbox
                    .update_session_title(&session_id, &title);
            }
            HarnessEventKind::TimelineAppended(entry) => {
                let completed_assistant = matches!(
                    &entry.kind,
                    TimelineEntryKind::AssistantMessage {
                        is_streaming: false,
                        ..
                    }
                );
                let is_active = self.active_session_id.as_ref() == Some(&session_id);
                self.sessions[idx].apply_timeline_entry(entry);
                if completed_assistant && !is_active {
                    self.sessions[idx].summary.has_unread = true;
                }
            }
            HarnessEventKind::TextDelta { entry_id, delta } => {
                self.sessions[idx].apply_text_delta(entry_id, delta, timestamp);
            }
            HarnessEventKind::ThinkingDelta { entry_id, delta } => {
                self.sessions[idx].apply_thinking_delta(entry_id, delta, timestamp);
            }
            HarnessEventKind::ToolCallStarted(tool_call) => {
                self.sessions[idx].apply_tool_started(tool_call, timestamp);
            }
            HarnessEventKind::ToolCallOutputDelta { call_id, chunk } => {
                self.sessions[idx].apply_tool_output_delta(call_id, chunk, timestamp);
            }
            HarnessEventKind::ToolCallFinished(tool_call) => {
                self.sessions[idx].apply_tool_finished(tool_call, timestamp);
            }
            HarnessEventKind::DiffUpdated(diff) => {
                let session = &mut self.sessions[idx];
                session.upsert_diff(diff);
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::ApprovalRequested(request) => {
                let session = &mut self.sessions[idx];
                if let Some(existing) = session
                    .pending_approvals
                    .iter_mut()
                    .find(|r| r.id == request.id)
                {
                    *existing = request.clone();
                } else {
                    session.pending_approvals.push(request.clone());
                }
                if let Some(ref call_id) = request.tool_call_id {
                    session.set_tool_call_status(call_id, ToolCallStatus::AwaitingApproval);
                }

                let timeline_entry = TimelineEntry {
                    id: format!("approval:{}", request.id),
                    session_id: session_id.clone(),
                    parent_id: session.active_leaf_id.clone(),
                    timestamp,
                    kind: TimelineEntryKind::Approval(request.clone()),
                };
                session.apply_timeline_entry(timeline_entry);

                session.summary.pending_approval_count = session.pending_approvals.len();
                session.summary.status = SessionStatus::AwaitingApproval;
                session.summary.updated_at = timestamp;
                let title = session.summary.title.clone();

                self.approval_inbox.push(request, harness, title);
            }
            HarnessEventKind::ApprovalResolved {
                request_id,
                outcome,
            } => {
                self.approval_inbox
                    .resolve(&request_id, outcome.clone(), timestamp);
                let session = &mut self.sessions[idx];
                session.record_approval_resolved(&request_id, &outcome);
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::ContextBudgetUpdated(budget) => {
                let session = &mut self.sessions[idx];
                session.summary.context_budget = Some(budget);
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::CompactionStarted => {
                let session = &mut self.sessions[idx];
                session.is_compacting = true;
                session.summary.status = SessionStatus::Compacting;
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::CompactionFinished { summary } => {
                let session = &mut self.sessions[idx];
                session.is_compacting = false;
                if session.summary.status == SessionStatus::Compacting {
                    session.summary.status = SessionStatus::Idle;
                }
                let tokens_before = session
                    .summary
                    .context_budget
                    .as_ref()
                    .map(|b| b.total_tokens());
                let compaction_entry = TimelineEntry {
                    id: format!(
                        "compaction:{}",
                        timestamp.timestamp_nanos_opt().unwrap_or(0)
                    ),
                    session_id: session_id.clone(),
                    parent_id: session.active_leaf_id.clone(),
                    timestamp,
                    kind: TimelineEntryKind::Compaction {
                        summary,
                        tokens_before,
                        tokens_after: None,
                    },
                };
                session.apply_timeline_entry(compaction_entry);
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::ExtensionStatus { key, text } => {
                let session = &mut self.sessions[idx];
                match text {
                    Some(value) => {
                        session.extension_statuses.insert(key, value);
                    }
                    None => {
                        session.extension_statuses.remove(&key);
                    }
                }
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::ExtensionWidget { key, lines } => {
                let session = &mut self.sessions[idx];
                match lines {
                    Some(value) => {
                        session.extension_widgets.insert(key, value);
                    }
                    None => {
                        session.extension_widgets.remove(&key);
                    }
                }
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::Error {
                code,
                message,
                recoverable,
            } => {
                let session = &mut self.sessions[idx];
                session.error_banner = Some(SessionErrorBanner {
                    code: code.clone(),
                    message: message.clone(),
                    recoverable,
                    timestamp,
                });
                let notice = TimelineEntry {
                    id: format!(
                        "error:{}:{}",
                        code,
                        timestamp.timestamp_nanos_opt().unwrap_or(0)
                    ),
                    session_id: session_id.clone(),
                    parent_id: session.active_leaf_id.clone(),
                    timestamp,
                    kind: TimelineEntryKind::SystemNotice {
                        level: NoticeLevel::Error,
                        message,
                    },
                };
                session.apply_timeline_entry(notice);
                if !recoverable {
                    session.summary.status = SessionStatus::Error;
                    session.finalize_streaming_messages();
                }
                session.summary.updated_at = timestamp;
            }
            HarnessEventKind::Disconnected { reason } => {
                let session = &mut self.sessions[idx];
                session.summary.status = SessionStatus::Disconnected;
                session.finalize_streaming_messages();
                session.pending_approvals.clear();
                session.summary.pending_approval_count = 0;
                session.is_compacting = false;
                session.error_banner = Some(SessionErrorBanner {
                    code: "disconnected".to_owned(),
                    message: reason,
                    recoverable: false,
                    timestamp,
                });
                session.summary.updated_at = timestamp;
                self.approval_inbox.clear_session(&session_id);
            }
        }
    }
}

/// Thread-safe, revision-tracked handle to [`AppState`] shared between harness workers and GPUI views.
#[derive(Debug, Clone)]
pub struct AppStateStore {
    inner: Arc<RwLock<AppState>>,
    revision: Arc<AtomicU64>,
}

impl Default for AppStateStore {
    fn default() -> Self {
        Self::new(AppState::default())
    }
}

impl AppStateStore {
    pub fn new(initial: AppState) -> Self {
        Self {
            inner: Arc::new(RwLock::new(initial)),
            revision: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn from_preferences(prefs: &Preferences) -> Self {
        Self::new(AppState::from_preferences(prefs))
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> AppState {
        self.inner.read().clone()
    }

    pub fn read<R>(&self, f: impl FnOnce(&AppState) -> R) -> R {
        let guard = self.inner.read();
        f(&guard)
    }

    pub fn write<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut guard = self.inner.write();
        let result = f(&mut guard);
        self.revision.fetch_add(1, Ordering::Release);
        result
    }

    pub fn apply_harness_event(&self, event: HarnessEvent) -> u64 {
        let mut guard = self.inner.write();
        guard.apply_harness_event(event);
        self.revision.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn resolve_approval(
        &self,
        approval_id: &str,
        outcome: ApprovalOutcome,
    ) -> Option<(SessionId, ApprovalDecision)> {
        self.write(|state| state.resolve_approval(approval_id, outcome))
    }

    pub fn upsert_session(&self, summary: SessionSummary) {
        self.write(|state| state.upsert_session(summary));
    }

    pub fn hydrate_session(&self, snapshot: SessionSnapshot) {
        self.write(|state| state.hydrate_session(snapshot));
    }

    pub fn remove_session(&self, session_id: &SessionId) -> Option<SessionState> {
        self.write(|state| state.remove_session(session_id))
    }

    pub fn select_session(&self, session_id: &SessionId) -> bool {
        self.write(|state| state.select_session(session_id))
    }

    pub fn add_workspace(&self, entry: WorkspaceEntry) {
        self.write(|state| state.add_workspace(entry));
    }

    pub fn remove_workspace(&self, workspace_id: &str) -> bool {
        self.write(|state| state.remove_workspace(workspace_id))
    }

    pub fn select_workspace(&self, workspace_id: &str) -> bool {
        self.write(|state| state.select_workspace(workspace_id))
    }

    pub fn set_discovered_harnesses(&self, harnesses: Vec<DiscoveredHarness>) {
        self.write(|state| state.set_discovered_harnesses(harnesses));
    }

    pub fn set_desktop_context(&self, context: DesktopContext) {
        self.write(|state| state.set_desktop_context(context));
    }

    pub fn set_historical_sessions(&self, sessions: Vec<HistoricalSessionEntry>) {
        self.write(|state| state.set_historical_sessions(sessions));
    }

    pub fn set_providers(&self, providers: Vec<ProviderSummary>) {
        self.write(|state| state.set_providers(providers));
    }

    pub fn set_model_catalog(&self, catalog: BTreeMap<String, Vec<ModelCatalogEntry>>) {
        self.write(|state| state.set_model_catalog(catalog));
    }

    pub fn set_harness_models(
        &self,
        harness_slug: impl Into<String>,
        models: Vec<ModelCatalogEntry>,
    ) {
        self.write(|state| state.set_harness_models(harness_slug, models));
    }

    pub fn set_workspace_files(&self, files: Vec<WorkspaceFileItem>) {
        self.write(|state| state.set_workspace_files(files));
    }

    pub fn set_session_tree(&self, session_id: &SessionId, tree: SessionTree) {
        self.write(|state| state.set_session_tree(session_id, tree));
    }

    pub fn rename_session(&self, session_id: &SessionId, title: impl AsRef<str>) -> bool {
        self.write(|state| state.rename_session(session_id, title))
    }

    pub fn auto_title_from_prompt(&self, session_id: &SessionId, prompt: &str) -> bool {
        self.write(|state| state.auto_title_from_prompt(session_id, prompt))
    }

    pub fn mark_session_read(&self, session_id: &SessionId) -> bool {
        self.write(|state| state.mark_session_read(session_id))
    }

    pub fn toggle_pin_session(&self, session_id: &SessionId) -> bool {
        self.write(|state| state.toggle_pin_session(session_id))
    }

    pub fn dismiss_error(&self, session_id: &SessionId) {
        self.write(|state| state.dismiss_error(session_id));
    }

    pub fn set_session_approval_mode(
        &self,
        session_id: &SessionId,
        mode: ApprovalModePreset,
    ) -> bool {
        self.write(|state| state.set_session_approval_mode(session_id, mode))
    }

    pub fn set_supported_thinking_levels(
        &self,
        session_id: &SessionId,
        levels: Vec<ThinkingLevel>,
    ) -> bool {
        self.write(|state| state.set_supported_thinking_levels(session_id, levels))
    }
}

fn is_default_session_title(title: &str, harness: &HarnessKind) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return true;
    }
    let expected_default = format!("{} Session", harness.display_name());
    if trimmed.eq_ignore_ascii_case(&expected_default) {
        return true;
    }
    matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "session"
            | "new session"
            | "untitled"
            | "untitled session"
            | "pi session"
            | "dsh session"
            | "deepseek harness session"
            | "acp session"
            | "claude code session"
            | "codex session"
    ) || trimmed == "新会话"
}

fn derive_auto_title(prompt: &str) -> Option<String> {
    let first_line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let collapsed: String = first_line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= AUTO_TITLE_MAX_CHARS {
        return Some(collapsed);
    }

    let limit = AUTO_TITLE_MAX_CHARS - 1;
    let mut prefix: String = collapsed.chars().take(limit).collect();
    if let Some(last_space) = prefix.rfind(' ')
        && prefix[..last_space].chars().count() >= 16
    {
        prefix.truncate(last_space);
    }
    let cleaned = prefix.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':' | '、' | '，' | '。')
    });
    let base = if cleaned.is_empty() {
        prefix.trim_end()
    } else {
        cleaned
    };
    Some(format!("{base}…"))
}

fn append_bounded_preview(preview: &mut Option<String>, chunk: &str) {
    let buf = preview.get_or_insert_with(String::new);
    if buf.len() >= TOOL_PREVIEW_MAX_BYTES {
        return;
    }
    let remaining = TOOL_PREVIEW_MAX_BYTES - buf.len();
    if chunk.len() <= remaining {
        buf.push_str(chunk);
    } else {
        let mut end = remaining;
        while end > 0 && !chunk.is_char_boundary(end) {
            end -= 1;
        }
        buf.push_str(&chunk[..end]);
        buf.push_str("...");
    }
}

fn truncate_preview(text: &str) -> String {
    if text.len() <= TOOL_PREVIEW_MAX_BYTES {
        return text.to_owned();
    }
    let mut end = TOOL_PREVIEW_MAX_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::ApprovalKind;
    use crate::diff::diff_texts;
    use crate::session::ContextBudget;
    use crate::timeline::{SandboxAuditInfo, SandboxEnforcement};

    fn make_summary(id: &str, harness: HarnessKind, title: &str) -> SessionSummary {
        let now = Utc::now();
        SessionSummary {
            id: SessionId::new(id),
            harness,
            title: title.to_owned(),
            workspace_path: None,
            git_branch: None,
            provider: Some("anthropic".to_owned()),
            model_id: Some("claude-sonnet".to_owned()),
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
            approval_mode: ApprovalModePreset::default(),
            supported_thinking_levels: Vec::new(),
        }
    }

    fn make_event(session_id: &str, harness: HarnessKind, kind: HarnessEventKind) -> HarnessEvent {
        HarnessEvent {
            session_id: SessionId::new(session_id),
            harness,
            timestamp: Utc::now(),
            kind,
        }
    }

    #[test]
    fn streams_text_and_thinking_deltas_across_parallel_sessions_without_loss() {
        let store = AppStateStore::default();
        store.upsert_session(make_summary("s-pi", HarnessKind::Pi, "Pi Session"));
        store.upsert_session(make_summary(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            "DSH Session",
        ));

        // Interleave streaming deltas across both sessions (including tail chunks without prior TimelineAppended).
        for chunk in ["plan ", "step ", "1"] {
            store.apply_harness_event(make_event(
                "s-pi",
                HarnessKind::Pi,
                HarnessEventKind::ThinkingDelta {
                    entry_id: "msg-1".to_owned(),
                    delta: chunk.to_owned(),
                },
            ));
        }
        for i in 0..200 {
            store.apply_harness_event(make_event(
                "s-pi",
                HarnessKind::Pi,
                HarnessEventKind::TextDelta {
                    entry_id: "msg-1".to_owned(),
                    delta: format!("tok{i} "),
                },
            ));
        }
        store.apply_harness_event(make_event(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            HarnessEventKind::TextDelta {
                entry_id: "dsh-1".to_owned(),
                delta: "DSH answer".to_owned(),
            },
        ));

        // Finalize Pi session via SessionStateChanged -> Idle.
        let mut idle_summary = make_summary("s-pi", HarnessKind::Pi, "Pi Session");
        idle_summary.status = SessionStatus::Idle;
        store.apply_harness_event(make_event(
            "s-pi",
            HarnessKind::Pi,
            HarnessEventKind::SessionStateChanged(idle_summary),
        ));

        store.read(|state| {
            let pi = state.session(&SessionId::new("s-pi")).expect("pi session");
            assert_eq!(pi.summary.status, SessionStatus::Idle);
            let entry = pi.entry("msg-1").expect("msg-1 exists");
            match &entry.kind {
                TimelineEntryKind::AssistantMessage {
                    text,
                    thinking,
                    is_streaming,
                    ..
                } => {
                    assert_eq!(thinking.as_deref(), Some("plan step 1"));
                    assert!(text.starts_with("tok0 tok1 "));
                    assert!(text.ends_with("tok199 "));
                    assert!(!*is_streaming);
                }
                other => panic!("unexpected entry kind: {other:?}"),
            }

            let dsh = state
                .session(&SessionId::new("s-dsh"))
                .expect("dsh session");
            assert_eq!(dsh.summary.status, SessionStatus::Streaming);
            let dsh_entry = dsh.entry("dsh-1").expect("dsh-1 exists");
            match &dsh_entry.kind {
                TimelineEntryKind::AssistantMessage {
                    text, is_streaming, ..
                } => {
                    assert_eq!(text, "DSH answer");
                    assert!(*is_streaming);
                }
                other => panic!("unexpected entry kind: {other:?}"),
            }
        });
    }

    #[test]
    fn approval_inbox_aggregates_and_resolves_across_parallel_sessions() {
        let store = AppStateStore::default();
        store.upsert_session(make_summary("s1", HarnessKind::Pi, "Refactor API"));
        store.upsert_session(make_summary(
            "s2",
            HarnessKind::DeepSeekHarness,
            "Audit Sandbox",
        ));

        let req1 = ApprovalRequest {
            id: "appr-1".to_owned(),
            session_id: SessionId::new("s1"),
            tool_call_id: None,
            kind: ApprovalKind::ShellCommand,
            title: "Run cargo test".to_owned(),
            description: "Execute workspace tests".to_owned(),
            command_or_path: Some("cargo test".to_owned()),
            diff_preview: None,
            options: Vec::new(),
            placeholder: None,
            timeout_ms: None,
            created_at: Utc::now(),
            resolution: None,
        };
        let req2 = ApprovalRequest {
            id: "appr-2".to_owned(),
            session_id: SessionId::new("s2"),
            tool_call_id: Some("call-2".to_owned()),
            kind: ApprovalKind::FileWrite,
            title: "Write Cargo.toml".to_owned(),
            description: "Update manifest".to_owned(),
            command_or_path: Some("Cargo.toml".to_owned()),
            diff_preview: None,
            options: Vec::new(),
            placeholder: None,
            timeout_ms: None,
            created_at: Utc::now(),
            resolution: None,
        };

        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::ApprovalRequested(req1),
        ));
        store.apply_harness_event(make_event(
            "s2",
            HarnessKind::DeepSeekHarness,
            HarnessEventKind::ApprovalRequested(req2),
        ));

        store.read(|state| {
            assert_eq!(state.approval_inbox.count(), 2);
            assert_eq!(
                state.approval_inbox.session_id_for("appr-1"),
                Some(&SessionId::new("s1"))
            );
            assert_eq!(
                state.approval_inbox.session_id_for("appr-2"),
                Some(&SessionId::new("s2"))
            );
            assert_eq!(
                state
                    .session(&SessionId::new("s1"))
                    .expect("s1")
                    .summary
                    .status,
                SessionStatus::AwaitingApproval
            );
        });

        let (resolved_sid, decision) = store
            .resolve_approval("appr-2", ApprovalOutcome::ApproveOnce)
            .expect("approval resolved");
        assert_eq!(resolved_sid, SessionId::new("s2"));
        assert_eq!(decision.request_id, "appr-2");
        assert_eq!(decision.outcome, ApprovalOutcome::ApproveOnce);

        store.read(|state| {
            assert_eq!(state.approval_inbox.count(), 1);
            assert_eq!(state.approval_inbox.resolved_history().len(), 1);
            assert_eq!(
                state
                    .session(&SessionId::new("s2"))
                    .expect("s2")
                    .summary
                    .pending_approval_count,
                0
            );
        });

        // Removing session s1 must purge its remaining approval from the inbox.
        store.remove_session(&SessionId::new("s1"));
        store.read(|state| {
            assert!(state.approval_inbox.is_empty());
            assert_eq!(state.active_session_id, Some(SessionId::new("s2")));
        });
    }

    #[test]
    fn tool_lifecycle_preserves_streamed_output_inline_diff_and_sandbox_audit() {
        let store = AppStateStore::default();
        store.upsert_session(make_summary(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            "Sandbox Run",
        ));

        let sandbox = SandboxAuditInfo {
            enforcement: SandboxEnforcement::WorkspaceWrite,
            writable_roots: vec!["/Users/boom/workspace/AmazMe".to_owned()],
            blocked_paths: vec!["/etc/hosts".to_owned()],
            summary: Some("Seatbelt workspace-write profile active".to_owned()),
        };

        let started = ToolCallState {
            call_id: "tc-1".to_owned(),
            name: "edit_file".to_owned(),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Running,
            title: Some("Edit lib.rs".to_owned()),
            raw_input: serde_json::json!({ "path": "src/lib.rs" }),
            output_preview: None,
            output_full: None,
            diff: None,
            sandbox: Some(sandbox.clone()),
            is_error: false,
            started_at: Utc::now(),
            finished_at: None,
            duration_ms: None,
        };

        store.apply_harness_event(make_event(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            HarnessEventKind::ToolCallStarted(started),
        ));
        store.apply_harness_event(make_event(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            HarnessEventKind::ToolCallOutputDelta {
                call_id: "tc-1".to_owned(),
                chunk: "Applying patch...\n".to_owned(),
            },
        ));
        store.apply_harness_event(make_event(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            HarnessEventKind::ToolCallOutputDelta {
                call_id: "tc-1".to_owned(),
                chunk: "Done.\n".to_owned(),
            },
        ));

        let inline_diff = diff_texts("src/lib.rs", "pub mod a;\n", "pub mod a;\npub mod b;\n");
        let finished = ToolCallState {
            call_id: "tc-1".to_owned(),
            name: "edit_file".to_owned(),
            kind: ToolKind::Edit,
            status: ToolCallStatus::Completed,
            title: Some("Edit lib.rs".to_owned()),
            raw_input: serde_json::json!({ "path": "src/lib.rs" }),
            output_preview: None,
            output_full: None, // Should preserve streamed output!
            diff: Some(inline_diff),
            sandbox: None, // Should preserve sandbox info from started event!
            is_error: false,
            started_at: Utc::now(),
            finished_at: Some(Utc::now()),
            duration_ms: Some(42),
        };
        store.apply_harness_event(make_event(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            HarnessEventKind::ToolCallFinished(finished),
        ));

        store.read(|state| {
            let session = state.session(&SessionId::new("s-dsh")).expect("session");
            let tc = session.tool_call("tc-1").expect("tool call");
            assert_eq!(tc.status, ToolCallStatus::Completed);
            assert_eq!(
                tc.output_full.as_deref(),
                Some("Applying patch...\nDone.\n")
            );
            assert_eq!(tc.sandbox.as_ref(), Some(&sandbox));
            assert!(tc.diff.is_some());
            assert!(session.diff_for_path("src/lib.rs").is_some());
        });
    }

    #[test]
    fn context_budget_compaction_and_error_banner_transitions() {
        let store = AppStateStore::default();
        store.upsert_session(make_summary("s1", HarnessKind::Pi, "Budget Test"));

        let budget = ContextBudget {
            used_tokens: 0,
            max_tokens: 200_000,
            window_tokens: 200_000,
            system_tokens: 10_000,
            history_tokens: 50_000,
            tool_output_tokens: 30_000,
            image_tokens: 10_000,
            input_tokens: 20_000,
            output_tokens: 5_000,
            cache_read_tokens: 80_000,
            cache_write_tokens: 0,
            cost_usd: Some(0.12),
        };
        assert_eq!(budget.total_tokens(), 100_000);
        assert!((budget.usage_ratio() - 0.5).abs() < 1e-6);
        assert!((budget.cache_hit_ratio() - 0.8).abs() < 1e-6);
        assert_eq!(budget.remaining_tokens(), 100_000);

        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::ContextBudgetUpdated(budget),
        ));
        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::CompactionStarted,
        ));
        store.read(|state| {
            let s = state.session(&SessionId::new("s1")).expect("s1");
            assert!(s.is_compacting);
            assert_eq!(s.summary.status, SessionStatus::Compacting);
        });

        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::CompactionFinished {
                summary: "Compacted 18 turns".to_owned(),
            },
        ));
        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::Error {
                code: "rate_limit".to_owned(),
                message: "429 Too Many Requests".to_owned(),
                recoverable: true,
            },
        ));

        store.read(|state| {
            let s = state.session(&SessionId::new("s1")).expect("s1");
            assert!(!s.is_compacting);
            assert_eq!(s.summary.status, SessionStatus::Idle);
            assert_eq!(
                s.error_banner.as_ref().map(|b| b.code.as_str()),
                Some("rate_limit")
            );
            assert!(s.entries.iter().any(|e| matches!(
                &e.kind,
                TimelineEntryKind::Compaction {
                    tokens_before: Some(100_000),
                    ..
                }
            )));
        });

        store.dismiss_error(&SessionId::new("s1"));
        store.read(|state| {
            let s = state.session(&SessionId::new("s1")).expect("s1");
            assert!(s.error_banner.is_none());
        });
    }

    #[test]
    fn handles_out_of_order_tool_output_disconnect_and_workspace_selection() {
        let store = AppStateStore::default();
        let ws1 = WorkspaceEntry::from_path("/tmp/repo-a");
        let ws2 = WorkspaceEntry::from_path("/tmp/repo-b");
        let ws1_id = ws1.id.clone();
        let ws2_id = ws2.id.clone();
        store.add_workspace(ws1);
        store.add_workspace(ws2);
        assert!(store.select_workspace(&ws2_id));
        store.read(|state| {
            assert_eq!(
                state.active_workspace().map(|w| w.id.as_str()),
                Some(ws2_id.as_str())
            );
        });
        assert!(store.remove_workspace(&ws2_id));
        store.read(|state| {
            assert_eq!(
                state.active_workspace().map(|w| w.id.as_str()),
                Some(ws1_id.as_str())
            );
        });

        // Out-of-order tool delta for an unseen session auto-creates session and running tool call.
        store.apply_harness_event(make_event(
            "s-auto",
            HarnessKind::Acp,
            HarnessEventKind::ToolCallOutputDelta {
                call_id: "orphan-call".to_owned(),
                chunk: "chunk-1\n".to_owned(),
            },
        ));
        store.apply_harness_event(make_event(
            "s-auto",
            HarnessKind::Acp,
            HarnessEventKind::ApprovalRequested(ApprovalRequest {
                id: "appr-auto".to_owned(),
                session_id: SessionId::new("s-auto"),
                tool_call_id: Some("orphan-call".to_owned()),
                kind: ApprovalKind::ToolExecution,
                title: "Allow tool".to_owned(),
                description: "Needs permission".to_owned(),
                command_or_path: None,
                diff_preview: None,
                options: vec!["allow".to_owned(), "deny".to_owned()],
                placeholder: None,
                timeout_ms: None,
                created_at: Utc::now(),
                resolution: None,
            }),
        ));

        store.read(|state| {
            let s = state
                .session(&SessionId::new("s-auto"))
                .expect("auto session");
            let tc = s.tool_call("orphan-call").expect("synthesized tool");
            assert_eq!(tc.status, ToolCallStatus::AwaitingApproval);
            assert_eq!(tc.output_full.as_deref(), Some("chunk-1\n"));
            assert_eq!(state.approval_inbox.count(), 1);
        });

        // Disconnect clears pending approvals and sets status to Disconnected.
        store.apply_harness_event(make_event(
            "s-auto",
            HarnessKind::Acp,
            HarnessEventKind::Disconnected {
                reason: "process exited".to_owned(),
            },
        ));
        store.read(|state| {
            let s = state
                .session(&SessionId::new("s-auto"))
                .expect("auto session");
            assert_eq!(s.summary.status, SessionStatus::Disconnected);
            assert_eq!(s.summary.pending_approval_count, 0);
            assert!(state.approval_inbox.is_empty());
            assert_eq!(
                s.error_banner.as_ref().map(|b| b.code.as_str()),
                Some("disconnected")
            );
        });

        // Serialization roundtrip preserves full semantic state and rebuilds indices cleanly.
        let snapshot = store.snapshot();
        let json = serde_json::to_string(&snapshot).expect("serialize AppState");
        let mut restored: AppState = serde_json::from_str(&json).expect("deserialize AppState");
        restored.rebuild_indices();
        assert_eq!(restored, snapshot);
        assert!(
            restored
                .session(&SessionId::new("s-auto"))
                .expect("restored session")
                .tool_call("orphan-call")
                .is_some()
        );
    }

    #[test]
    fn approval_resolution_writes_back_to_inline_timeline_card_via_both_paths() {
        let store = AppStateStore::default();
        store.upsert_session(make_summary("s1", HarnessKind::Pi, "Approval Sync"));

        let req_local = ApprovalRequest {
            id: "appr-local".to_owned(),
            session_id: SessionId::new("s1"),
            tool_call_id: None,
            kind: ApprovalKind::ShellCommand,
            title: "Run tests".to_owned(),
            description: "cargo test".to_owned(),
            command_or_path: Some("cargo test".to_owned()),
            diff_preview: None,
            options: Vec::new(),
            placeholder: None,
            timeout_ms: None,
            created_at: Utc::now(),
            resolution: None,
        };
        let req_event = ApprovalRequest {
            id: "appr-event".to_owned(),
            session_id: SessionId::new("s1"),
            tool_call_id: None,
            kind: ApprovalKind::FileWrite,
            title: "Edit file".to_owned(),
            description: "src/lib.rs".to_owned(),
            command_or_path: Some("src/lib.rs".to_owned()),
            diff_preview: None,
            options: Vec::new(),
            placeholder: None,
            timeout_ms: None,
            created_at: Utc::now(),
            resolution: None,
        };

        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::ApprovalRequested(req_local),
        ));
        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::ApprovalRequested(req_event),
        ));

        // Path 1: local resolution via AppStateStore::resolve_approval.
        store
            .resolve_approval("appr-local", ApprovalOutcome::ApproveOnce)
            .expect("local approval resolved");

        // Path 2: driver-emitted HarnessEventKind::ApprovalResolved.
        let deny = ApprovalOutcome::Deny {
            reason: Some("unsafe".to_owned()),
        };
        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::ApprovalResolved {
                request_id: "appr-event".to_owned(),
                outcome: deny.clone(),
            },
        ));

        store.read(|state| {
            let s = state.session(&SessionId::new("s1")).expect("s1");
            match &s.entry("approval:appr-local").expect("local card").kind {
                TimelineEntryKind::Approval(req) => {
                    assert_eq!(req.resolution, Some(ApprovalOutcome::ApproveOnce));
                }
                other => panic!("unexpected entry kind: {other:?}"),
            }
            match &s.entry("approval:appr-event").expect("event card").kind {
                TimelineEntryKind::Approval(req) => {
                    assert_eq!(req.resolution, Some(deny.clone()));
                }
                other => panic!("unexpected entry kind: {other:?}"),
            }
        });
    }

    #[test]
    fn auto_title_and_rename_preserve_custom_names_and_sync_inbox() {
        let store = AppStateStore::default();
        let sid_pi = SessionId::new("s-pi");
        let sid_dsh = SessionId::new("s-dsh");
        store.upsert_session(make_summary("s-pi", HarnessKind::Pi, "Pi Session"));
        store.upsert_session(make_summary(
            "s-dsh",
            HarnessKind::DeepSeekHarness,
            "DeepSeek Harness Session",
        ));

        // Long English prompt truncates cleanly within 32 chars.
        assert!(store.auto_title_from_prompt(
            &sid_pi,
            "   Refactor the authentication middleware for multi-tenant isolation\nwith extra details  "
        ));
        store.read(|state| {
            let title = &state.session(&sid_pi).expect("s-pi").summary.title;
            assert!(title.chars().count() <= 32, "title too long: {title}");
            assert!(title.starts_with("Refactor the authentication"));
            assert!(title.ends_with('…'));
        });

        // Subsequent prompt does not overwrite non-default title.
        assert!(!store.auto_title_from_prompt(&sid_pi, "Another prompt"));

        // Subsequent SessionStateChanged carrying generic "Pi Session" preserves the derived title.
        let generic_summary = make_summary("s-pi", HarnessKind::Pi, "Pi Session");
        store.apply_harness_event(make_event(
            "s-pi",
            HarnessKind::Pi,
            HarnessEventKind::SessionStateChanged(generic_summary),
        ));
        store.read(|state| {
            let title = &state.session(&sid_pi).expect("s-pi").summary.title;
            assert_ne!(title, "Pi Session");
        });

        // CJK prompt within 32 chars is preserved cleanly.
        assert!(store.auto_title_from_prompt(&sid_dsh, "优化持久化模块并支持中英文自动切换"));
        store.read(|state| {
            assert_eq!(
                state.session(&sid_dsh).expect("s-dsh").summary.title,
                "优化持久化模块并支持中英文自动切换"
            );
        });

        // Explicit rename updates live session, historical list, and approval inbox.
        store.set_historical_sessions(vec![HistoricalSessionEntry {
            id: sid_dsh.clone(),
            harness: HarnessKind::DeepSeekHarness,
            workspace: std::path::PathBuf::from("/tmp/repo"),
            title: "Old Title".to_owned(),
            updated_at: Utc::now(),
            message_count: 1,
            storage_path: None,
            model_id: None,
            is_subagent: false,
        }]);
        assert!(!store.rename_session(&sid_dsh, "   "));
        assert!(store.rename_session(&sid_dsh, "  Custom Session Name  "));
        store.read(|state| {
            assert_eq!(
                state.session(&sid_dsh).expect("s-dsh").summary.title,
                "Custom Session Name"
            );
            assert_eq!(state.historical_sessions[0].title, "Custom Session Name");
        });
    }

    #[test]
    fn unread_indicator_pinning_approval_mode_and_workspace_switching() {
        let store = AppStateStore::default();
        let s1 = SessionId::new("s1");
        let s2 = SessionId::new("s2");
        store.upsert_session(make_summary("s1", HarnessKind::Pi, "Active Session"));
        store.upsert_session(make_summary("s2", HarnessKind::Pi, "Background Session"));
        // s1 is active by default.
        assert_eq!(
            store.read(|s| s.active_session_id.clone()),
            Some(s1.clone())
        );

        // Background session streams then finishes -> has_unread becomes true.
        store.apply_harness_event(make_event(
            "s2",
            HarnessKind::Pi,
            HarnessEventKind::TextDelta {
                entry_id: "m-bg".to_owned(),
                delta: "Working...".to_owned(),
            },
        ));
        let mut s2_idle = make_summary("s2", HarnessKind::Pi, "Background Session");
        s2_idle.status = SessionStatus::Idle;
        store.apply_harness_event(make_event(
            "s2",
            HarnessKind::Pi,
            HarnessEventKind::SessionStateChanged(s2_idle),
        ));
        store.read(|state| {
            assert!(state.session(&s2).expect("s2").summary.has_unread);
            assert!(!state.session(&s1).expect("s1").summary.has_unread);
        });

        // Selecting s2 automatically clears has_unread.
        assert!(store.select_session(&s2));
        store.read(|state| {
            assert!(!state.session(&s2).expect("s2").summary.has_unread);
        });

        // Now s1 is in the background; a completed AssistantMessage timeline entry sets has_unread.
        store.apply_harness_event(make_event(
            "s1",
            HarnessKind::Pi,
            HarnessEventKind::TimelineAppended(TimelineEntry {
                id: "m-done".to_owned(),
                session_id: s1.clone(),
                parent_id: None,
                timestamp: Utc::now(),
                kind: TimelineEntryKind::AssistantMessage {
                    text: "Completed response".to_owned(),
                    thinking: None,
                    is_streaming: false,
                    model_id: Some("claude-sonnet".to_owned()),
                    usage: None,
                },
            }),
        ));
        store.read(|state| {
            assert!(state.session(&s1).expect("s1").summary.has_unread);
        });
        assert!(store.mark_session_read(&s1));
        store.read(|state| {
            assert!(!state.session(&s1).expect("s1").summary.has_unread);
        });

        // Pinning, approval mode, and supported thinking levels.
        assert!(store.toggle_pin_session(&s2));
        assert!(store.set_session_approval_mode(&s2, ApprovalModePreset::AutoEdit));
        assert!(store.set_supported_thinking_levels(
            &s2,
            vec![
                ThinkingLevel::Off,
                ThinkingLevel::Medium,
                ThinkingLevel::High
            ]
        ));
        store.read(|state| {
            let session = state.session(&s2).expect("s2");
            assert!(session.summary.is_pinned);
            assert_eq!(state.pinned_session_ids, vec![s2.clone()]);
            assert_eq!(session.summary.approval_mode, ApprovalModePreset::AutoEdit);
            assert_eq!(session.summary.supported_thinking_levels.len(), 3);
        });
        assert!(!store.toggle_pin_session(&s2));
        store.read(|state| {
            assert!(!state.session(&s2).expect("s2").summary.is_pinned);
            assert!(state.pinned_session_ids.is_empty());
        });

        // Workspace switch updates desktop_context.terminal_cwd and clears stale workspace_files.
        let ws1 = WorkspaceEntry::from_path("/tmp/ws-one");
        let ws2 = WorkspaceEntry::from_path("/tmp/ws-two");
        let ws2_id = ws2.id.clone();
        let ws2_path = ws2.path.clone();
        store.add_workspace(ws1);
        store.add_workspace(ws2);
        store.set_workspace_files(vec![WorkspaceFileItem {
            rel_path: "README.md".to_owned(),
            is_dir: false,
            size_bytes: 42,
        }]);
        assert!(store.select_workspace(&ws2_id));
        store.read(|state| {
            assert_eq!(
                state.desktop_context.active_workspace,
                Some(ws2_path.clone())
            );
            assert_eq!(state.desktop_context.terminal_cwd, Some(ws2_path.clone()));
            assert!(state.workspace_files.is_empty());
        });
    }

    #[test]
    fn switching_approval_mode_back_to_ask_is_preserved() {
        let store = AppStateStore::default();
        let sid = SessionId::new("s-mode");
        let mut initial = make_summary("s-mode", HarnessKind::DeepSeekHarness, "DSH Session");
        initial.approval_mode = ApprovalModePreset::FullAuto;
        store.upsert_session(initial);
        store.read(|s| {
            assert_eq!(
                s.session(&sid).expect("session").summary.approval_mode,
                ApprovalModePreset::FullAuto
            );
        });

        // 1. SessionStateChanged transitioning FullAuto -> Ask must take effect.
        let mut ask_summary = make_summary("s-mode", HarnessKind::DeepSeekHarness, "DSH Session");
        ask_summary.approval_mode = ApprovalModePreset::Ask;
        store.apply_harness_event(make_event(
            "s-mode",
            HarnessKind::DeepSeekHarness,
            HarnessEventKind::SessionStateChanged(ask_summary.clone()),
        ));
        store.read(|s| {
            assert_eq!(
                s.session(&sid).expect("session").summary.approval_mode,
                ApprovalModePreset::Ask
            );
        });

        // 2. upsert_session transitioning FullAuto -> Ask must take effect.
        assert!(store.set_session_approval_mode(&sid, ApprovalModePreset::FullAuto));
        store.upsert_session(ask_summary.clone());
        store.read(|s| {
            assert_eq!(
                s.session(&sid).expect("session").summary.approval_mode,
                ApprovalModePreset::Ask
            );
        });

        // 3. hydrate_session transitioning AutoEdit -> Ask must take effect.
        assert!(store.set_session_approval_mode(&sid, ApprovalModePreset::AutoEdit));
        store.hydrate_session(SessionSnapshot {
            summary: ask_summary,
            entries: Vec::new(),
            active_leaf_id: None,
        });
        store.read(|s| {
            assert_eq!(
                s.session(&sid).expect("session").summary.approval_mode,
                ApprovalModePreset::Ask
            );
        });
    }
}
