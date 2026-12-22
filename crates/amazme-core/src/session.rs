use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

use crate::harness::{HarnessKind, ThinkingLevel};
use crate::timeline::TimelineEntry;

/// Stable identifier for a coding-agent session within a harness.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl AsRef<str> for SessionId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// High-level lifecycle state of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    #[default]
    Idle,
    Streaming,
    AwaitingApproval,
    Compacting,
    Error,
    Disconnected,
}

/// Token occupancy, transparent breakdown, and optional cost accounting for a session's active context window.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ContextBudget {
    #[serde(default)]
    pub used_tokens: u64,
    #[serde(default)]
    pub max_tokens: u64,
    #[serde(default)]
    pub window_tokens: u64,
    #[serde(default)]
    pub system_tokens: u64,
    #[serde(default)]
    pub history_tokens: u64,
    #[serde(default)]
    pub tool_output_tokens: u64,
    #[serde(default)]
    pub image_tokens: u64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

impl ContextBudget {
    /// Effective context window capacity (`window_tokens` if set, otherwise `max_tokens`).
    pub fn effective_window_tokens(&self) -> u64 {
        if self.window_tokens > 0 {
            self.window_tokens
        } else {
            self.max_tokens
        }
    }

    /// Sum of transparent category breakdown buckets (`system + history + tool_output + image`).
    pub fn breakdown_tokens(&self) -> u64 {
        self.system_tokens
            .saturating_add(self.history_tokens)
            .saturating_add(self.tool_output_tokens)
            .saturating_add(self.image_tokens)
    }

    /// Total tokens occupying the active context window.
    ///
    /// Prefers the larger of `used_tokens` and [`Self::breakdown_tokens`], falling back to
    /// `input_tokens + output_tokens` when neither is populated.
    pub fn total_tokens(&self) -> u64 {
        let direct = self.used_tokens.max(self.breakdown_tokens());
        if direct > 0 {
            direct
        } else {
            self.input_tokens.saturating_add(self.output_tokens)
        }
    }

    /// Remaining free tokens in the active context window.
    pub fn remaining_tokens(&self) -> u64 {
        self.effective_window_tokens()
            .saturating_sub(self.total_tokens())
    }

    /// Ratio in `[0.0, 1.0]` representing context window fill level.
    pub fn usage_ratio(&self) -> f32 {
        let window = self.effective_window_tokens();
        if window == 0 {
            return 0.0;
        }
        (self.total_tokens() as f64 / window as f64).clamp(0.0, 1.0) as f32
    }

    /// Prompt cache hit ratio in `[0.0, 1.0]`.
    pub fn cache_hit_ratio(&self) -> f32 {
        if self.cache_read_tokens == 0 {
            return 0.0;
        }
        let explicit_denom = self
            .cache_read_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.input_tokens);
        let denom = if self.input_tokens == 0 && self.cache_write_tokens == 0 {
            explicit_denom.max(self.total_tokens())
        } else {
            explicit_denom
        };
        if denom == 0 {
            return 0.0;
        }
        (self.cache_read_tokens as f64 / denom as f64).clamp(0.0, 1.0) as f32
    }
}

/// Lightweight metadata displayed in the session sidebar and switcher.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: SessionId,
    pub harness: HarnessKind,
    pub title: String,
    pub workspace_path: Option<PathBuf>,
    pub git_branch: Option<String>,
    pub provider: Option<String>,
    pub model_id: Option<String>,
    pub thinking_level: ThinkingLevel,
    pub status: SessionStatus,
    pub message_count: usize,
    pub pending_message_count: usize,
    pub pending_approval_count: usize,
    pub context_budget: Option<ContextBudget>,
    pub parent_session_id: Option<SessionId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Hydrated session state returned when opening or attaching to a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub summary: SessionSummary,
    pub entries: Vec<TimelineEntry>,
    pub active_leaf_id: Option<String>,
}

/// Single node in a branching session history (Pi JSONL tree / DSH branches).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTreeNode {
    pub entry_id: String,
    pub parent_id: Option<String>,
    pub role: String,
    pub label: Option<String>,
    pub preview: String,
    pub timestamp: DateTime<Utc>,
    pub is_active_branch: bool,
    pub is_leaf: bool,
    pub children: Vec<SessionTreeNode>,
}

/// Full branching history tree for a session.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SessionTree {
    pub roots: Vec<SessionTreeNode>,
    pub active_leaf_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_budget_supports_legacy_and_breakdown_accounting() {
        // Legacy Wave 0 style (only used_tokens + max_tokens)
        let legacy = ContextBudget {
            used_tokens: 40_000,
            max_tokens: 100_000,
            ..ContextBudget::default()
        };
        assert_eq!(legacy.effective_window_tokens(), 100_000);
        assert_eq!(legacy.total_tokens(), 40_000);
        assert_eq!(legacy.remaining_tokens(), 60_000);
        assert!((legacy.usage_ratio() - 0.4).abs() < 1e-6);
        assert_eq!(legacy.cache_hit_ratio(), 0.0);

        // Zero Hidden Context breakdown style
        let detailed = ContextBudget {
            window_tokens: 200_000,
            system_tokens: 15_000,
            history_tokens: 45_000,
            tool_output_tokens: 35_000,
            image_tokens: 5_000,
            cache_read_tokens: 75_000,
            cache_write_tokens: 25_000,
            ..ContextBudget::default()
        };
        assert_eq!(detailed.breakdown_tokens(), 100_000);
        assert_eq!(detailed.total_tokens(), 100_000);
        assert!((detailed.usage_ratio() - 0.5).abs() < 1e-6);
        assert!((detailed.cache_hit_ratio() - 0.75).abs() < 1e-6);

        // Zero window safely returns 0.0
        let empty = ContextBudget::default();
        assert_eq!(empty.usage_ratio(), 0.0);
        assert_eq!(empty.cache_hit_ratio(), 0.0);
    }
}
