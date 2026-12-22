use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::session::SessionId;

/// Line/column range of an active editor selection (1-based lines, 0-based UTF-8 columns).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSelectionRange {
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

/// Live snapshot of the desktop cockpit context exposed to harnesses and `amazme-ctl`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DesktopContext {
    pub active_workspace: Option<PathBuf>,
    pub active_session_id: Option<SessionId>,
    pub active_file: Option<PathBuf>,
    pub selection: Option<TextSelectionRange>,
    pub open_files: Vec<PathBuf>,
    pub git_branch: Option<String>,
    pub git_dirty_count: usize,
    pub terminal_cwd: Option<PathBuf>,
}
