use serde::{Deserialize, Serialize};
use similar::TextDiff;

/// File change classification within a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffFileStatus {
    Added,
    #[default]
    Modified,
    Deleted,
    Renamed,
    Copied,
    Untracked,
}

/// Line classification within a unified diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
}

/// Single line inside a diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub content: String,
}

/// Contiguous changed hunk inside a file diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    pub header: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

/// Structured diff for a single file, optionally retaining the raw unified patch for GPUI Diff rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: DiffFileStatus,
    pub additions: usize,
    pub deletions: usize,
    pub is_binary: bool,
    pub raw_patch: Option<String>,
    pub hunks: Vec<DiffHunk>,
}

/// Parse a unified diff (git format or headerless `---`/`+++` format) into structured [`DiffFile`] entries.
pub fn parse_unified_diff(patch: &str) -> Vec<DiffFile> {
    if patch.trim().is_empty() {
        return Vec::new();
    }

    let mut files: Vec<DiffFile> = Vec::new();
    let mut builder: Option<FileBuilder> = None;

    for raw_line in patch.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        // `diff --git` always starts a new file unless we are strictly inside an unfinished hunk.
        let inside_open_hunk = builder.as_ref().is_some_and(FileBuilder::has_open_hunk);

        if !inside_open_hunk && line.starts_with("diff --git ") {
            if let Some(prev) = builder.take()
                && let Some(file) = prev.finish()
            {
                files.push(file);
            }
            builder = Some(FileBuilder::from_git_header(line));
            continue;
        }

        // Headerless multi-file unified diffs start each file with `--- `.
        if !inside_open_hunk && line.starts_with("--- ") {
            let starts_new_file = match builder.as_ref() {
                None => true,
                Some(curr) => curr.has_seen_file_headers_or_hunks(),
            };
            if starts_new_file {
                if let Some(prev) = builder.take()
                    && let Some(file) = prev.finish()
                {
                    files.push(file);
                }
                let mut next = FileBuilder::new();
                next.push_raw_line(line);
                next.apply_old_header(line);
                builder = Some(next);
                continue;
            }
        }

        if let Some(curr) = builder.as_mut() {
            curr.consume_line(line);
        }
    }

    if let Some(last) = builder
        && let Some(file) = last.finish()
    {
        files.push(file);
    }

    files
}

/// Compute a unified [`DiffFile`] between `old` and `new` text using 3 lines of context.
pub fn diff_texts(path: &str, old: &str, new: &str) -> DiffFile {
    diff_texts_with_context(path, old, new, 3)
}

/// Compute a unified [`DiffFile`] between `old` and `new` text with configurable context lines.
pub fn diff_texts_with_context(
    path: &str,
    old: &str,
    new: &str,
    context_radius: usize,
) -> DiffFile {
    if old == new {
        return DiffFile {
            path: path.to_owned(),
            old_path: None,
            status: DiffFileStatus::Modified,
            additions: 0,
            deletions: 0,
            is_binary: false,
            raw_patch: None,
            hunks: Vec::new(),
        };
    }

    let (status, old_header, new_header) = if old.is_empty() {
        (
            DiffFileStatus::Added,
            "/dev/null".to_owned(),
            format!("b/{path}"),
        )
    } else if new.is_empty() {
        (
            DiffFileStatus::Deleted,
            format!("a/{path}"),
            "/dev/null".to_owned(),
        )
    } else {
        (
            DiffFileStatus::Modified,
            format!("a/{path}"),
            format!("b/{path}"),
        )
    };

    let diff = TextDiff::from_lines(old, new);
    let raw_patch = diff
        .unified_diff()
        .context_radius(context_radius)
        .header(&old_header, &new_header)
        .to_string();

    if let Some(mut parsed) = parse_unified_diff(&raw_patch).into_iter().next() {
        parsed.path = path.to_owned();
        parsed.status = status;
        if status != DiffFileStatus::Renamed && status != DiffFileStatus::Copied {
            parsed.old_path = None;
        }
        parsed.raw_patch = Some(raw_patch);
        return parsed;
    }

    DiffFile {
        path: path.to_owned(),
        old_path: None,
        status,
        additions: 0,
        deletions: 0,
        is_binary: false,
        raw_patch: (!raw_patch.is_empty()).then_some(raw_patch),
        hunks: Vec::new(),
    }
}

struct HunkBuilder {
    hunk: DiffHunk,
    next_old: u32,
    next_new: u32,
    remaining_old: u32,
    remaining_new: u32,
}

impl HunkBuilder {
    fn from_header(line: &str) -> Option<Self> {
        let (old_start, old_lines, new_start, new_lines) = parse_hunk_header(line)?;
        Some(Self {
            hunk: DiffHunk {
                header: line.to_owned(),
                old_start,
                old_lines,
                new_start,
                new_lines,
                lines: Vec::new(),
            },
            next_old: old_start,
            next_new: new_start,
            remaining_old: old_lines,
            remaining_new: new_lines,
        })
    }

    fn is_open(&self) -> bool {
        self.remaining_old > 0 || self.remaining_new > 0
    }

    fn push_context(&mut self, content: &str) {
        self.hunk.lines.push(DiffLine {
            kind: DiffLineKind::Context,
            old_line: Some(self.next_old),
            new_line: Some(self.next_new),
            content: content.to_owned(),
        });
        self.next_old = self.next_old.saturating_add(1);
        self.next_new = self.next_new.saturating_add(1);
        self.remaining_old = self.remaining_old.saturating_sub(1);
        self.remaining_new = self.remaining_new.saturating_sub(1);
    }

    fn push_added(&mut self, content: &str) {
        self.hunk.lines.push(DiffLine {
            kind: DiffLineKind::Added,
            old_line: None,
            new_line: Some(self.next_new),
            content: content.to_owned(),
        });
        self.next_new = self.next_new.saturating_add(1);
        self.remaining_new = self.remaining_new.saturating_sub(1);
    }

    fn push_removed(&mut self, content: &str) {
        self.hunk.lines.push(DiffLine {
            kind: DiffLineKind::Removed,
            old_line: Some(self.next_old),
            new_line: None,
            content: content.to_owned(),
        });
        self.next_old = self.next_old.saturating_add(1);
        self.remaining_old = self.remaining_old.saturating_sub(1);
    }
}

struct FileBuilder {
    git_old_path: Option<String>,
    git_new_path: Option<String>,
    header_old_path: Option<String>,
    header_new_path: Option<String>,
    rename_from: Option<String>,
    rename_to: Option<String>,
    copy_from: Option<String>,
    copy_to: Option<String>,
    explicit_status: Option<DiffFileStatus>,
    seen_old_header: bool,
    seen_new_header: bool,
    is_binary: bool,
    additions: usize,
    deletions: usize,
    raw_lines: Vec<String>,
    hunks: Vec<DiffHunk>,
    current_hunk: Option<HunkBuilder>,
}

impl FileBuilder {
    fn new() -> Self {
        Self {
            git_old_path: None,
            git_new_path: None,
            header_old_path: None,
            header_new_path: None,
            rename_from: None,
            rename_to: None,
            copy_from: None,
            copy_to: None,
            explicit_status: None,
            seen_old_header: false,
            seen_new_header: false,
            is_binary: false,
            additions: 0,
            deletions: 0,
            raw_lines: Vec::new(),
            hunks: Vec::new(),
            current_hunk: None,
        }
    }

    fn from_git_header(line: &str) -> Self {
        let mut builder = Self::new();
        builder.push_raw_line(line);
        if let Some((old_p, new_p)) = parse_git_diff_header(line) {
            builder.git_old_path = Some(old_p);
            builder.git_new_path = Some(new_p);
        }
        builder
    }

    fn push_raw_line(&mut self, line: &str) {
        self.raw_lines.push(line.to_owned());
    }

    fn has_open_hunk(&self) -> bool {
        self.current_hunk.as_ref().is_some_and(HunkBuilder::is_open)
    }

    fn has_seen_file_headers_or_hunks(&self) -> bool {
        self.seen_old_header
            || self.seen_new_header
            || !self.hunks.is_empty()
            || self.current_hunk.is_some()
    }

    fn flush_hunk(&mut self) {
        if let Some(hb) = self.current_hunk.take() {
            self.hunks.push(hb.hunk);
        }
    }

    fn apply_old_header(&mut self, line: &str) {
        self.seen_old_header = true;
        let raw_path = line.strip_prefix("--- ").unwrap_or_default();
        match parse_diff_header_path(raw_path, Some("a/")) {
            None => {
                self.header_old_path = None;
                self.explicit_status = Some(DiffFileStatus::Added);
            }
            Some(path) => {
                self.header_old_path = Some(path);
            }
        }
    }

    fn apply_new_header(&mut self, line: &str) {
        self.seen_new_header = true;
        let raw_path = line.strip_prefix("+++ ").unwrap_or_default();
        match parse_diff_header_path(raw_path, Some("b/")) {
            None => {
                self.header_new_path = None;
                self.explicit_status = Some(DiffFileStatus::Deleted);
            }
            Some(path) => {
                self.header_new_path = Some(path);
            }
        }
    }

    fn consume_line(&mut self, line: &str) {
        self.push_raw_line(line);

        if let Some(hunk) = self.current_hunk.as_mut() {
            if hunk.is_open() {
                if line.starts_with('\\') {
                    return;
                }
                if let Some(content) = line.strip_prefix('+') {
                    hunk.push_added(content);
                    self.additions += 1;
                    return;
                }
                if let Some(content) = line.strip_prefix('-') {
                    hunk.push_removed(content);
                    self.deletions += 1;
                    return;
                }
                if let Some(content) = line.strip_prefix(' ') {
                    hunk.push_context(content);
                    return;
                }
                if line.is_empty() {
                    hunk.push_context("");
                    return;
                }
            } else if line.starts_with('\\') {
                // Trailing `\ No newline at end of file` right after the final hunk line.
                return;
            }
        }

        if line.starts_with("@@ ")
            && let Some(next_hunk) = HunkBuilder::from_header(line)
        {
            self.flush_hunk();
            self.current_hunk = Some(next_hunk);
            return;
        }

        if line.starts_with("--- ") {
            self.flush_hunk();
            self.apply_old_header(line);
            return;
        }

        if line.starts_with("+++ ") {
            self.apply_new_header(line);
            return;
        }

        if line.starts_with("new file mode ") {
            self.explicit_status = Some(DiffFileStatus::Added);
            return;
        }

        if line.starts_with("deleted file mode ") {
            self.explicit_status = Some(DiffFileStatus::Deleted);
            return;
        }

        if let Some(rest) = line.strip_prefix("rename from ") {
            self.rename_from = Some(unquote_git_path(rest.trim()));
            self.explicit_status = Some(DiffFileStatus::Renamed);
            return;
        }

        if let Some(rest) = line.strip_prefix("rename to ") {
            self.rename_to = Some(unquote_git_path(rest.trim()));
            self.explicit_status = Some(DiffFileStatus::Renamed);
            return;
        }

        if let Some(rest) = line.strip_prefix("copy from ") {
            self.copy_from = Some(unquote_git_path(rest.trim()));
            self.explicit_status = Some(DiffFileStatus::Copied);
            return;
        }

        if let Some(rest) = line.strip_prefix("copy to ") {
            self.copy_to = Some(unquote_git_path(rest.trim()));
            self.explicit_status = Some(DiffFileStatus::Copied);
            return;
        }

        if line == "GIT binary patch"
            || (line.starts_with("Binary files ") && line.ends_with(" differ"))
        {
            self.is_binary = true;
        }
    }

    fn finish(mut self) -> Option<DiffFile> {
        self.flush_hunk();

        let status = self.explicit_status.unwrap_or(DiffFileStatus::Modified);

        let path = match status {
            DiffFileStatus::Deleted => self
                .header_old_path
                .clone()
                .or_else(|| self.git_old_path.clone())
                .or_else(|| self.git_new_path.clone()),
            DiffFileStatus::Renamed => self
                .rename_to
                .clone()
                .or_else(|| self.header_new_path.clone())
                .or_else(|| self.git_new_path.clone()),
            DiffFileStatus::Copied => self
                .copy_to
                .clone()
                .or_else(|| self.header_new_path.clone())
                .or_else(|| self.git_new_path.clone()),
            _ => self
                .header_new_path
                .clone()
                .or_else(|| self.git_new_path.clone())
                .or_else(|| self.header_old_path.clone())
                .or_else(|| self.git_old_path.clone()),
        }?;

        let old_path = match status {
            DiffFileStatus::Renamed => self
                .rename_from
                .or(self.header_old_path)
                .or(self.git_old_path),
            DiffFileStatus::Copied => self
                .copy_from
                .or(self.header_old_path)
                .or(self.git_old_path),
            _ => {
                let candidate = self.header_old_path.or(self.git_old_path);
                candidate.filter(|old| old != &path)
            }
        };

        let raw_patch = if self.raw_lines.is_empty() {
            None
        } else {
            let mut joined = self.raw_lines.join("\n");
            joined.push('\n');
            Some(joined)
        };

        Some(DiffFile {
            path,
            old_path,
            status,
            additions: self.additions,
            deletions: self.deletions,
            is_binary: self.is_binary,
            raw_patch,
            hunks: self.hunks,
        })
    }
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let end_idx = rest.find(" @@")?;
    let range_spec = rest[..end_idx].trim();

    let mut parts = range_spec.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;

    let (old_start, old_lines) = parse_range_pair(old_part)?;
    let (new_start, new_lines) = parse_range_pair(new_part)?;

    Some((old_start, old_lines, new_start, new_lines))
}

fn parse_range_pair(spec: &str) -> Option<(u32, u32)> {
    if let Some((start, count)) = spec.split_once(',') {
        Some((start.parse().ok()?, count.parse().ok()?))
    } else {
        Some((spec.parse().ok()?, 1))
    }
}

fn parse_git_diff_header(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("diff --git ")?.trim();
    if rest.starts_with('"') {
        let (first, after_first) = split_quoted_token(rest)?;
        let (second, _) = split_quoted_token(after_first.trim_start())?;
        return Some((
            strip_prefix_if_present(&first, "a/"),
            strip_prefix_if_present(&second, "b/"),
        ));
    }

    if let Some((lhs, rhs)) = rest.split_once(" b/") {
        return Some((
            strip_prefix_if_present(lhs.trim(), "a/"),
            rhs.trim().to_owned(),
        ));
    }

    let mut parts = rest.split_whitespace();
    let lhs = parts.next()?;
    let rhs = parts.next()?;
    Some((
        strip_prefix_if_present(lhs, "a/"),
        strip_prefix_if_present(rhs, "b/"),
    ))
}

fn split_quoted_token(input: &str) -> Option<(String, &str)> {
    if let Some(after_quote) = input.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = after_quote.char_indices().peekable();
        while let Some((idx, ch)) = chars.next() {
            match ch {
                '"' => return Some((out, &after_quote[idx + 1..])),
                '\\' => {
                    if let Some((_, escaped)) = chars.next() {
                        match escaped {
                            'n' => out.push('\n'),
                            't' => out.push('\t'),
                            'r' => out.push('\r'),
                            '\\' => out.push('\\'),
                            '"' => out.push('"'),
                            other => {
                                out.push('\\');
                                out.push(other);
                            }
                        }
                    }
                }
                other => out.push(other),
            }
        }
        None
    } else if let Some((tok, rest)) = input.split_once(' ') {
        Some((tok.to_owned(), rest))
    } else {
        Some((input.to_owned(), ""))
    }
}

fn parse_diff_header_path(raw: &str, git_prefix: Option<&str>) -> Option<String> {
    // Unified diff headers may append a tab followed by a timestamp.
    let path_part = raw.split('\t').next().unwrap_or(raw).trim();
    if path_part.is_empty() || path_part == "/dev/null" {
        return None;
    }
    let unquoted = unquote_git_path(path_part);
    if unquoted == "/dev/null" {
        return None;
    }
    Some(match git_prefix {
        Some(prefix) => strip_prefix_if_present(&unquoted, prefix),
        None => unquoted,
    })
}

fn unquote_git_path(raw: &str) -> String {
    if raw.starts_with('"')
        && raw.ends_with('"')
        && let Some((decoded, _)) = split_quoted_token(raw)
    {
        return decoded;
    }
    raw.to_owned()
}

fn strip_prefix_if_present(path: &str, prefix: &str) -> String {
    path.strip_prefix(prefix).unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_file_git_diff_with_add_modify_delete_rename() {
        let patch = "\
diff --git a/src/old.rs b/src/old.rs
deleted file mode 100644
index 1234567..0000000
--- a/src/old.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-fn obsolete() {}
-fn gone() {}
diff --git a/src/new.rs b/src/new.rs
new file mode 100644
index 0000000..abcdef0
--- /dev/null
+++ b/src/new.rs
@@ -0,0 +1,2 @@
+pub fn hello() {}
+pub fn world() {}
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 pub mod a;
-pub mod old;
+pub mod new;
+pub mod extra;
 pub mod z;
diff --git a/src/before.rs b/src/after.rs
similarity index 90%
rename from src/before.rs
rename to src/after.rs
--- a/src/before.rs
+++ b/src/after.rs
@@ -1 +1 @@
-const X: i32 = 1;
+const X: i32 = 2;
";

        let files = parse_unified_diff(patch);
        assert_eq!(files.len(), 4);

        // Deleted file
        assert_eq!(files[0].path, "src/old.rs");
        assert_eq!(files[0].status, DiffFileStatus::Deleted);
        assert_eq!(files[0].additions, 0);
        assert_eq!(files[0].deletions, 2);
        assert_eq!(files[0].hunks[0].lines[0].old_line, Some(1));
        assert_eq!(files[0].hunks[0].lines[0].new_line, None);
        assert_eq!(files[0].hunks[0].lines[1].old_line, Some(2));

        // Added file
        assert_eq!(files[1].path, "src/new.rs");
        assert_eq!(files[1].status, DiffFileStatus::Added);
        assert_eq!(files[1].additions, 2);
        assert_eq!(files[1].deletions, 0);
        assert_eq!(files[1].hunks[0].lines[0].old_line, None);
        assert_eq!(files[1].hunks[0].lines[0].new_line, Some(1));
        assert_eq!(files[1].hunks[0].lines[1].new_line, Some(2));

        // Modified file
        assert_eq!(files[2].path, "src/lib.rs");
        assert_eq!(files[2].status, DiffFileStatus::Modified);
        assert_eq!(files[2].additions, 2);
        assert_eq!(files[2].deletions, 1);
        let lines = &files[2].hunks[0].lines;
        assert_eq!(lines[0].kind, DiffLineKind::Context);
        assert_eq!((lines[0].old_line, lines[0].new_line), (Some(1), Some(1)));
        assert_eq!(lines[1].kind, DiffLineKind::Removed);
        assert_eq!((lines[1].old_line, lines[1].new_line), (Some(2), None));
        assert_eq!(lines[2].kind, DiffLineKind::Added);
        assert_eq!((lines[2].old_line, lines[2].new_line), (None, Some(2)));
        assert_eq!(lines[3].kind, DiffLineKind::Added);
        assert_eq!((lines[3].old_line, lines[3].new_line), (None, Some(3)));
        assert_eq!(lines[4].kind, DiffLineKind::Context);
        assert_eq!((lines[4].old_line, lines[4].new_line), (Some(3), Some(4)));

        // Renamed file with implicit count=1 hunk header
        assert_eq!(files[3].path, "src/after.rs");
        assert_eq!(files[3].old_path.as_deref(), Some("src/before.rs"));
        assert_eq!(files[3].status, DiffFileStatus::Renamed);
        assert_eq!(files[3].hunks[0].old_lines, 1);
        assert_eq!(files[3].hunks[0].new_lines, 1);
        assert_eq!(files[3].additions, 1);
        assert_eq!(files[3].deletions, 1);
    }

    #[test]
    fn parses_headerless_multi_file_diff_and_no_newline_marker() {
        let patch = "\
--- a/first.txt\t2026-01-01 00:00:00 +0000
+++ b/first.txt\t2026-01-01 00:01:00 +0000
@@ -1,2 +1,2 @@
 alpha
-beta
\\ No newline at end of file
+BETA
\\ No newline at end of file
--- a/second.txt
+++ b/second.txt
@@ -1,2 +1,2 @@
--- separator
+=== separator
 keep
";

        let files = parse_unified_diff(patch);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "first.txt");
        assert_eq!(files[0].additions, 1);
        assert_eq!(files[0].deletions, 1);
        assert_eq!(files[0].hunks[0].lines.len(), 3);

        // `--- separator` inside an active hunk is treated as a removed `-- separator` line.
        assert_eq!(files[1].path, "second.txt");
        assert_eq!(files[1].hunks[0].lines[0].kind, DiffLineKind::Removed);
        assert_eq!(files[1].hunks[0].lines[0].content, "-- separator");
        assert_eq!(files[1].hunks[0].lines[1].kind, DiffLineKind::Added);
        assert_eq!(files[1].hunks[0].lines[1].content, "=== separator");
    }

    #[test]
    fn parses_pure_rename_and_binary_file() {
        let patch = "\
diff --git a/docs/a.md b/docs/b.md
similarity index 100%
rename from docs/a.md
rename to docs/b.md
diff --git a/assets/icon.png b/assets/icon.png
new file mode 100644
Binary files /dev/null and b/assets/icon.png differ
";

        let files = parse_unified_diff(patch);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].status, DiffFileStatus::Renamed);
        assert_eq!(files[0].old_path.as_deref(), Some("docs/a.md"));
        assert_eq!(files[0].path, "docs/b.md");
        assert!(files[0].hunks.is_empty());

        assert_eq!(files[1].status, DiffFileStatus::Added);
        assert_eq!(files[1].path, "assets/icon.png");
        assert!(files[1].is_binary);
    }

    #[test]
    fn diff_texts_generates_accurate_hunks_and_roundtrips() {
        let old = "line 1\nline 2\nline 3\nline 4\nline 5\n";
        let new = "line 1\nline 2 modified\nline 3\nline 4\nline 5\nline 6\n";

        let diff = diff_texts("src/demo.rs", old, new);
        assert_eq!(diff.path, "src/demo.rs");
        assert_eq!(diff.status, DiffFileStatus::Modified);
        assert_eq!(diff.additions, 2);
        assert_eq!(diff.deletions, 1);
        assert_eq!(diff.hunks.len(), 1);

        let raw = diff.raw_patch.as_deref().expect("raw patch present");
        let reparsed = parse_unified_diff(raw);
        assert_eq!(reparsed.len(), 1);
        assert_eq!(reparsed[0].hunks, diff.hunks);
        assert_eq!(reparsed[0].additions, 2);
        assert_eq!(reparsed[0].deletions, 1);
    }

    #[test]
    fn diff_texts_handles_added_deleted_and_identical() {
        let added = diff_texts("added.rs", "", "fn a() {}\nfn b() {}\n");
        assert_eq!(added.status, DiffFileStatus::Added);
        assert_eq!(added.additions, 2);
        assert_eq!(added.deletions, 0);

        let deleted = diff_texts("deleted.rs", "fn gone() {}\n", "");
        assert_eq!(deleted.status, DiffFileStatus::Deleted);
        assert_eq!(deleted.additions, 0);
        assert_eq!(deleted.deletions, 1);

        let same = diff_texts("same.rs", "unchanged\n", "unchanged\n");
        assert_eq!(same.additions, 0);
        assert_eq!(same.deletions, 0);
        assert!(same.hunks.is_empty());
        assert!(same.raw_patch.is_none());
    }

    #[test]
    fn parses_quoted_paths_with_spaces_and_crlf() {
        let patch = concat!(
            "diff --git \"a/my dir/file name.rs\" \"b/my dir/file name.rs\"\r\n",
            "--- \"a/my dir/file name.rs\"\r\n",
            "+++ \"b/my dir/file name.rs\"\r\n",
            "@@ -1,1 +1,2 @@\r\n",
            " fn main() {}\r\n",
            "+fn helper() {}\r\n",
        );

        let files = parse_unified_diff(patch);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "my dir/file name.rs");
        assert_eq!(files[0].status, DiffFileStatus::Modified);
        assert_eq!(files[0].additions, 1);
        assert_eq!(files[0].deletions, 0);
        assert_eq!(files[0].hunks[0].lines.len(), 2);
    }
}
