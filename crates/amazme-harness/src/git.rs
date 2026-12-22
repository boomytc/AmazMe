//! Workspace Git status/diff inspection, safe file reading, and lightweight file tree scanning.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use amazme_core::diff::{diff_texts, parse_unified_diff};
use amazme_core::{CoreError, CoreResult, DiffFile, DiffFileStatus};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt as _;
use tokio::process::Command;

/// Default maximum bytes read when previewing a workspace file (1 MiB).
pub const DEFAULT_MAX_FILE_BYTES: usize = 1024 * 1024;
/// Maximum bytes read when generating a preview diff for an untracked file (256 KiB).
const MAX_UNTRACKED_PREVIEW_BYTES: usize = 256 * 1024;

const IGNORED_TREE_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".next",
    ".venv",
    "__pycache__",
    "dist",
    ".DS_Store",
];

/// Safe workspace file read result returned to the Inspector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileContent {
    pub path: PathBuf,
    pub relative_path: String,
    pub content: String,
    pub is_binary: bool,
    pub truncated: bool,
    pub byte_len: usize,
}

/// Lightweight node returned by [`scan_workspace_tree`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTreeEntry {
    pub name: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub depth: usize,
}

/// Query the current Git branch name for `repo_dir`, if it is inside a Git worktree.
pub async fn current_branch(repo_dir: &Path) -> CoreResult<Option<String>> {
    let output = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(repo_dir)
        .output()
        .await
        .map_err(CoreError::Io)?;

    if !output.status.success() {
        return Ok(None);
    }

    let branch = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if branch.is_empty() {
        Ok(None)
    } else {
        Ok(Some(branch))
    }
}

/// Count dirty (staged, unstaged, or untracked) entries in `repo_dir`.
pub async fn git_dirty_count(repo_dir: &Path) -> CoreResult<usize> {
    let status = parse_porcelain_status(repo_dir).await?;
    Ok(status.len())
}

/// Inspect staged, unstaged, and untracked changes in `repo_dir` as structured [`DiffFile`] entries.
///
/// Reuses `amazme_core::diff::parse_unified_diff` for tracked unified patches and safely generates
/// preview diffs for untracked text files.
pub async fn workspace_git_diff(repo_dir: &Path) -> CoreResult<Vec<DiffFile>> {
    let status_entries = parse_porcelain_status(repo_dir).await?;
    if status_entries.is_empty() {
        return Ok(Vec::new());
    }

    let has_head = Command::new("git")
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(repo_dir)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    let mut files = Vec::new();
    let mut seen_paths = HashSet::new();

    if has_head {
        let patch =
            run_git_diff(repo_dir, &["diff", "--no-ext-diff", "--no-color", "HEAD"]).await?;
        for file in parse_unified_diff(&patch) {
            seen_paths.insert(file.path.clone());
            files.push(file);
        }
    } else {
        let staged_patch = run_git_diff(
            repo_dir,
            &["diff", "--cached", "--no-ext-diff", "--no-color"],
        )
        .await?;
        for file in parse_unified_diff(&staged_patch) {
            seen_paths.insert(file.path.clone());
            files.push(file);
        }
        let unstaged_patch =
            run_git_diff(repo_dir, &["diff", "--no-ext-diff", "--no-color"]).await?;
        for file in parse_unified_diff(&unstaged_patch) {
            if seen_paths.insert(file.path.clone()) {
                files.push(file);
            }
        }
    }

    // Add safe previews for untracked files (`??`) reported by porcelain -z.
    for entry in status_entries {
        if entry.is_untracked
            && seen_paths.insert(entry.path.clone())
            && let Ok(untracked_diff) = build_untracked_diff(repo_dir, &entry.path).await
        {
            files.push(untracked_diff);
        }
    }

    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Safely read a file inside `workspace_root`, rejecting any path traversal or symlink escape.
pub async fn read_workspace_file(
    workspace_root: &Path,
    target_path: &Path,
    max_bytes: usize,
) -> CoreResult<WorkspaceFileContent> {
    let canonical_root = tokio::fs::canonicalize(workspace_root).await.map_err(|e| {
        CoreError::InvalidArgument(format!(
            "workspace root `{}` is not accessible: {e}",
            workspace_root.display()
        ))
    })?;

    let candidate = if target_path.is_absolute() {
        target_path.to_path_buf()
    } else {
        canonical_root.join(target_path)
    };

    let canonical_target = tokio::fs::canonicalize(&candidate).await.map_err(|e| {
        CoreError::InvalidArgument(format!(
            "file `{}` cannot be resolved: {e}",
            target_path.display()
        ))
    })?;

    if !canonical_target.starts_with(&canonical_root) {
        return Err(CoreError::InvalidArgument(format!(
            "path `{}` escapes workspace root `{}`",
            target_path.display(),
            canonical_root.display()
        )));
    }

    let meta = tokio::fs::metadata(&canonical_target).await?;
    if !meta.is_file() {
        return Err(CoreError::InvalidArgument(format!(
            "path `{}` is not a regular file",
            canonical_target.display()
        )));
    }

    let effective_limit = if max_bytes == 0 {
        DEFAULT_MAX_FILE_BYTES
    } else {
        max_bytes
    };
    let file_len = usize::try_from(meta.len()).unwrap_or(usize::MAX);

    // Bounded read: never load files larger than `effective_limit + 1` bytes into memory.
    let file = tokio::fs::File::open(&canonical_target).await?;
    let mut raw = Vec::with_capacity(effective_limit.min(file_len).min(64 * 1024));
    file.take(effective_limit.saturating_add(1) as u64)
        .read_to_end(&mut raw)
        .await?;

    let truncated = raw.len() > effective_limit || file_len > effective_limit;
    let byte_len = file_len.max(raw.len());
    let slice = if raw.len() > effective_limit {
        &raw[..effective_limit]
    } else {
        &raw[..]
    };

    let is_binary = slice.contains(&0u8);
    let content = if is_binary {
        String::new()
    } else {
        String::from_utf8_lossy(slice).into_owned()
    };

    let relative_path = canonical_target
        .strip_prefix(&canonical_root)
        .unwrap_or(&canonical_target)
        .to_string_lossy()
        .replace('\\', "/");

    Ok(WorkspaceFileContent {
        path: canonical_target,
        relative_path,
        content,
        is_binary,
        truncated,
        byte_len,
    })
}

/// Scan a lightweight directory tree under `workspace_root`, skipping build/VCS artifacts
/// and never following symlinks outside the canonical root.
pub fn scan_workspace_tree(
    workspace_root: &Path,
    max_depth: usize,
    max_entries: usize,
) -> CoreResult<Vec<WorkspaceTreeEntry>> {
    let canonical_root = std::fs::canonicalize(workspace_root).map_err(|e| {
        CoreError::InvalidArgument(format!(
            "workspace root `{}` is not accessible: {e}",
            workspace_root.display()
        ))
    })?;

    let mut entries = Vec::new();
    scan_dir_recursive(
        &canonical_root,
        &canonical_root,
        0,
        max_depth,
        max_entries,
        &mut entries,
    )?;
    Ok(entries)
}

fn scan_dir_recursive(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    max_entries: usize,
    out: &mut Vec<WorkspaceTreeEntry>,
) -> CoreResult<()> {
    if depth > max_depth || out.len() >= max_entries {
        return Ok(());
    }

    let read_dir = std::fs::read_dir(dir)?;
    let mut children = Vec::new();
    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if IGNORED_TREE_DIRS.contains(&name.as_str()) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        children.push((name, entry.path(), file_type.is_dir()));
    }

    // Directories first, then lexicographical order.
    children.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

    for (name, path, is_dir) in children {
        if out.len() >= max_entries {
            break;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        out.push(WorkspaceTreeEntry {
            name,
            relative_path: rel,
            is_dir,
            depth,
        });
        if is_dir && depth < max_depth {
            scan_dir_recursive(root, &path, depth + 1, max_depth, max_entries, out)?;
        }
    }

    Ok(())
}

#[derive(Debug, Clone)]
struct PorcelainEntry {
    path: String,
    is_untracked: bool,
}

async fn parse_porcelain_status(repo_dir: &Path) -> CoreResult<Vec<PorcelainEntry>> {
    let output = Command::new("git")
        .args(["status", "--porcelain=v1", "-z", "-uall"])
        .current_dir(repo_dir)
        .output()
        .await
        .map_err(CoreError::Io)?;

    if !output.status.success() {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    let mut iter = output.stdout.split(|b| *b == 0);
    while let Some(record) = iter.next() {
        if record.len() < 4 {
            continue;
        }
        let xy = &record[0..2];
        let path_bytes = &record[3..];
        let path = String::from_utf8_lossy(path_bytes).into_owned();
        let is_rename_or_copy = xy[0] == b'R' || xy[0] == b'C' || xy[1] == b'R' || xy[1] == b'C';
        if is_rename_or_copy {
            // In `-z` mode, the original path follows as the next NUL-delimited field.
            let _orig = iter.next();
        }
        entries.push(PorcelainEntry {
            path,
            is_untracked: xy == b"??",
        });
    }
    Ok(entries)
}

async fn run_git_diff(repo_dir: &Path, args: &[&str]) -> CoreResult<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo_dir)
        .output()
        .await
        .map_err(CoreError::Io)?;

    if !output.status.success() {
        return Ok(String::new());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn build_untracked_diff(repo_dir: &Path, rel_path: &str) -> CoreResult<DiffFile> {
    let file_data =
        read_workspace_file(repo_dir, Path::new(rel_path), MAX_UNTRACKED_PREVIEW_BYTES).await?;

    if file_data.is_binary {
        return Ok(DiffFile {
            path: rel_path.to_owned(),
            old_path: None,
            status: DiffFileStatus::Untracked,
            additions: 0,
            deletions: 0,
            is_binary: true,
            raw_patch: None,
            hunks: Vec::new(),
        });
    }

    let mut diff_file = diff_texts(rel_path, "", &file_data.content);
    diff_file.status = DiffFileStatus::Untracked;
    Ok(diff_file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let path = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .await
            .expect("git command executes");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[tokio::test]
    async fn git_diff_captures_modified_deleted_and_untracked_files() {
        let dir = TempDirGuard::new("amazme-git-test");
        git(dir.path(), &["init", "-b", "main"]).await;
        git(dir.path(), &["config", "user.name", "Test"]).await;
        git(dir.path(), &["config", "user.email", "test@example.com"]).await;

        std::fs::write(dir.path().join("keep.txt"), "line1\nline2\n").expect("write keep");
        std::fs::write(dir.path().join("remove.txt"), "bye\n").expect("write remove");
        git(dir.path(), &["add", "."]).await;
        git(dir.path(), &["commit", "-m", "initial"]).await;

        // Modify keep.txt, delete remove.txt, add untracked.txt.
        std::fs::write(dir.path().join("keep.txt"), "line1\nline2-edited\nline3\n")
            .expect("modify keep");
        std::fs::remove_file(dir.path().join("remove.txt")).expect("delete remove");
        std::fs::write(dir.path().join("untracked.txt"), "hello\nworld\n")
            .expect("write untracked");

        assert_eq!(
            current_branch(dir.path()).await.expect("branch"),
            Some("main".to_owned())
        );
        assert_eq!(git_dirty_count(dir.path()).await.expect("dirty count"), 3);

        let diffs = workspace_git_diff(dir.path()).await.expect("diff succeeds");
        assert_eq!(diffs.len(), 3);

        let keep = diffs
            .iter()
            .find(|f| f.path == "keep.txt")
            .expect("keep.txt diff");
        assert_eq!(keep.status, DiffFileStatus::Modified);
        assert_eq!(keep.additions, 2);
        assert_eq!(keep.deletions, 1);

        let removed = diffs
            .iter()
            .find(|f| f.path == "remove.txt")
            .expect("remove.txt diff");
        assert_eq!(removed.status, DiffFileStatus::Deleted);
        assert_eq!(removed.deletions, 1);

        let untracked = diffs
            .iter()
            .find(|f| f.path == "untracked.txt")
            .expect("untracked.txt diff");
        assert_eq!(untracked.status, DiffFileStatus::Untracked);
        assert_eq!(untracked.additions, 2);
        assert_eq!(untracked.hunks.len(), 1);
    }

    #[tokio::test]
    async fn read_workspace_file_blocks_path_traversal_and_symlink_escape() {
        let root = TempDirGuard::new("amazme-root");
        let outside = TempDirGuard::new("amazme-outside");

        std::fs::write(root.path().join("inside.txt"), "ok").expect("write inside");
        let secret = outside.path().join("secret.txt");
        std::fs::write(&secret, "top-secret").expect("write secret");

        let ok = read_workspace_file(root.path(), Path::new("inside.txt"), 1024)
            .await
            .expect("inside read succeeds");
        assert_eq!(ok.content, "ok");

        // Relative traversal outside workspace must fail.
        let escape_rel = PathBuf::from("..")
            .join(outside.path().file_name().expect("outside name"))
            .join("secret.txt");
        let err = read_workspace_file(root.path(), &escape_rel, 1024)
            .await
            .expect_err("traversal must be rejected");
        assert!(matches!(err, CoreError::InvalidArgument(_)));

        // Direct absolute path outside workspace must fail.
        let err_abs = read_workspace_file(root.path(), &secret, 1024)
            .await
            .expect_err("outside absolute path must be rejected");
        assert!(matches!(err_abs, CoreError::InvalidArgument(_)));

        #[cfg(unix)]
        {
            let link_path = root.path().join("escape-link.txt");
            std::os::unix::fs::symlink(&secret, &link_path).expect("create symlink");
            let err_link = read_workspace_file(root.path(), Path::new("escape-link.txt"), 1024)
                .await
                .expect_err("symlink escape must be rejected");
            assert!(matches!(err_link, CoreError::InvalidArgument(_)));
        }
    }

    #[test]
    fn scan_workspace_tree_skips_git_target_and_node_modules() {
        let root = TempDirGuard::new("amazme-tree");
        std::fs::create_dir_all(root.path().join(".git/objects")).unwrap();
        std::fs::create_dir_all(root.path().join("target/debug")).unwrap();
        std::fs::create_dir_all(root.path().join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.path().join("src")).unwrap();
        std::fs::write(root.path().join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(root.path().join("Cargo.toml"), "[package]").unwrap();

        let entries = scan_workspace_tree(root.path(), 4, 100).expect("scan tree");
        let paths: Vec<&str> = entries.iter().map(|e| e.relative_path.as_str()).collect();
        assert!(paths.contains(&"src"));
        assert!(paths.contains(&"src/main.rs"));
        assert!(paths.contains(&"Cargo.toml"));
        assert!(!paths.iter().any(|p| p.contains(".git")));
        assert!(!paths.iter().any(|p| p.contains("target")));
        assert!(!paths.iter().any(|p| p.contains("node_modules")));
    }

    #[tokio::test]
    async fn read_workspace_file_bounds_large_reads_without_loading_entire_file() {
        let root = TempDirGuard::new("amazme-bounded");
        let big = "abcdefghij".repeat(200); // 2000 bytes
        std::fs::write(root.path().join("large.txt"), &big).expect("write large file");

        let res = read_workspace_file(root.path(), Path::new("large.txt"), 64)
            .await
            .expect("bounded read succeeds");
        assert!(res.truncated);
        assert_eq!(res.byte_len, 2000);
        assert_eq!(res.content.len(), 64);
        assert_eq!(res.content, &big[..64]);
    }
}
