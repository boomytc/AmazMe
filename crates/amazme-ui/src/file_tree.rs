//! Hierarchical workspace file tree builder, search filter, and path display helpers.
//!
//! Pure UI-independent logic powering the Inspector's structured file browser so nested
//! directories sort cleanly (directories first, then files, case-insensitive) while free-text
//! search switches seamlessly to ranked fuzzy flat matches with separated filename and parent path.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use amazme_core::WorkspaceFileItem;

use crate::palette::fuzzy_match_score;

const MAX_DEFAULT_EXPANDED_TOP_DIRS: usize = 6;

/// Single flattened row ready for rendering in the workspace file browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTreeRow {
    Directory {
        rel_path: String,
        name: String,
        depth: usize,
        expanded: bool,
        file_count: usize,
    },
    File {
        rel_path: String,
        name: String,
        parent_dir: String,
        depth: usize,
    },
}

/// Split a relative workspace path into `(file_name, parent_dir)` across both `/` and `\` separators.
///
/// Examples:
/// - `"crates/amazme-ui/src/theme.rs"` -> `("theme.rs", "crates/amazme-ui/src")`
/// - `"Cargo.toml"` -> `("Cargo.toml", "")`
/// - `"src\\main.rs"` -> `("main.rs", "src")`
pub fn split_file_display(rel_path: &str) -> (&str, &str) {
    let trimmed = rel_path.trim_end_matches(['/', '\\']);
    if let Some(pos) = trimmed.rfind(['/', '\\']) {
        (&trimmed[pos + 1..], &trimmed[..pos])
    } else {
        (trimmed, "")
    }
}

/// Return `true` when `path` carries a recognized Markdown extension (case-insensitive).
pub fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "mdx" | "mkd" | "mdown"
            )
        })
}

/// Normalize a relative path to forward-slash canonical form for stable tree keys.
fn normalize_rel_path(raw: &str) -> String {
    let replaced = raw.replace('\\', "/");
    let parts: Vec<&str> = replaced
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    parts.join("/")
}

#[derive(Default)]
struct DirNode {
    rel_path: String,
    name: String,
    subdirs: BTreeMap<String, DirNode>,
    files: Vec<FileLeaf>,
}

struct FileLeaf {
    rel_path: String,
    name: String,
    parent_dir: String,
}

impl DirNode {
    fn insert_dir(&mut self, segments: &[&str]) {
        let mut cur = self;
        let mut acc = String::new();
        for &seg in segments {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            let dir_path = acc.clone();
            cur = cur
                .subdirs
                .entry(seg.to_owned())
                .or_insert_with(|| DirNode {
                    rel_path: dir_path,
                    name: seg.to_owned(),
                    subdirs: BTreeMap::new(),
                    files: Vec::new(),
                });
        }
    }

    fn insert_file(&mut self, original_rel_path: &str, normalized_rel_path: &str) {
        let segments: Vec<&str> = normalized_rel_path
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        let Some((&file_name, dir_segments)) = segments.split_last() else {
            return;
        };

        let mut cur = self;
        let mut acc = String::new();
        for &seg in dir_segments {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            let dir_path = acc.clone();
            cur = cur
                .subdirs
                .entry(seg.to_owned())
                .or_insert_with(|| DirNode {
                    rel_path: dir_path,
                    name: seg.to_owned(),
                    subdirs: BTreeMap::new(),
                    files: Vec::new(),
                });
        }

        // Avoid duplicate file rows if the input list contains duplicates.
        if cur
            .files
            .iter()
            .any(|existing| existing.rel_path == original_rel_path)
        {
            return;
        }
        let parent_dir = dir_segments.join("/");
        cur.files.push(FileLeaf {
            rel_path: original_rel_path.to_owned(),
            name: file_name.to_owned(),
            parent_dir,
        });
    }

    fn total_file_count(&self) -> usize {
        let mut count = 0usize;
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            count += node.files.len();
            for child in node.subdirs.values() {
                stack.push(child);
            }
        }
        count
    }
}

fn cmp_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_ascii_lowercase()
        .cmp(&b.to_ascii_lowercase())
        .then_with(|| a.cmp(b))
}

fn build_tree(files: &[WorkspaceFileItem]) -> DirNode {
    let mut root = DirNode::default();
    for item in files {
        let normalized = normalize_rel_path(&item.rel_path);
        if normalized.is_empty() {
            continue;
        }
        if item.is_dir {
            let segs: Vec<&str> = normalized.split('/').collect();
            root.insert_dir(&segs);
        } else {
            root.insert_file(&item.rel_path, &normalized);
        }
    }
    root
}

/// Compute the initial set of expanded top-level directories for a newly loaded workspace.
///
/// Expands all top-level directories when compact (up to 6), keeping large monorepos scannable.
pub fn default_expanded_dirs(files: &[WorkspaceFileItem]) -> HashSet<String> {
    let root = build_tree(files);
    let mut top_dirs: Vec<&DirNode> = root.subdirs.values().collect();
    top_dirs.sort_by(|a, b| cmp_case_insensitive(&a.name, &b.name));
    top_dirs
        .into_iter()
        .take(MAX_DEFAULT_EXPANDED_TOP_DIRS)
        .map(|node| node.rel_path.clone())
        .collect()
}

/// Build flattened [`FileTreeRow`] entries for either hierarchical browsing (when `search_query`
/// is empty) or ranked fuzzy file search (when `search_query` is non-empty).
pub fn build_file_tree_rows(
    files: &[WorkspaceFileItem],
    search_query: &str,
    expanded_dirs: &HashSet<String>,
) -> Vec<FileTreeRow> {
    let trimmed_query = search_query.trim();
    if !trimmed_query.is_empty() {
        let mut scored: Vec<(i32, String, FileTreeRow)> = files
            .iter()
            .filter(|item| !item.is_dir)
            .filter_map(|item| {
                let normalized = normalize_rel_path(&item.rel_path);
                if normalized.is_empty() {
                    return None;
                }
                let (name, parent_dir) = split_file_display(&normalized);
                let path_score = fuzzy_match_score(trimmed_query, &normalized);
                let name_score = fuzzy_match_score(trimmed_query, name).map(|s| s + 50);
                let best = match (path_score, name_score) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                }?;
                Some((
                    best,
                    normalized.to_ascii_lowercase(),
                    FileTreeRow::File {
                        rel_path: item.rel_path.clone(),
                        name: name.to_owned(),
                        parent_dir: parent_dir.to_owned(),
                        depth: 0,
                    },
                ))
            })
            .collect();

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        return scored.into_iter().map(|(_, _, row)| row).collect();
    }

    let root = build_tree(files);
    let mut rows = Vec::new();
    flatten_dir_children(&root, 0, expanded_dirs, &mut rows);
    rows
}

fn flatten_dir_children<'a>(
    node: &'a DirNode,
    depth: usize,
    expanded_dirs: &HashSet<String>,
    out: &mut Vec<FileTreeRow>,
) {
    // Explicit stack traversal to guarantee stack safety on deeply nested trees.
    enum Frame<'a> {
        Dir { dir: &'a DirNode, depth: usize },
        File { file: &'a FileLeaf, depth: usize },
    }

    let push_children = |parent: &'a DirNode, child_depth: usize, stack: &mut Vec<Frame<'a>>| {
        let mut sorted_dirs: Vec<&DirNode> = parent.subdirs.values().collect();
        sorted_dirs.sort_by(|a, b| cmp_case_insensitive(&a.name, &b.name));

        let mut sorted_files: Vec<&FileLeaf> = parent.files.iter().collect();
        sorted_files.sort_by(|a, b| cmp_case_insensitive(&a.name, &b.name));

        // Push in reverse order onto LIFO stack so directories come first, then files.
        for file in sorted_files.into_iter().rev() {
            stack.push(Frame::File {
                file,
                depth: child_depth,
            });
        }
        for dir in sorted_dirs.into_iter().rev() {
            stack.push(Frame::Dir {
                dir,
                depth: child_depth,
            });
        }
    };

    let mut stack = Vec::new();
    push_children(node, depth, &mut stack);

    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Dir { dir, depth } => {
                let expanded = expanded_dirs.contains(&dir.rel_path);
                let file_count = dir.total_file_count();
                out.push(FileTreeRow::Directory {
                    rel_path: dir.rel_path.clone(),
                    name: dir.name.clone(),
                    depth,
                    expanded,
                    file_count,
                });
                if expanded {
                    push_children(dir, depth + 1, &mut stack);
                }
            }
            Frame::File { file, depth } => {
                out.push(FileTreeRow::File {
                    rel_path: file.rel_path.clone(),
                    name: file.name.clone(),
                    parent_dir: file.parent_dir.clone(),
                    depth,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FileTreeRow, build_file_tree_rows, default_expanded_dirs, is_markdown_path,
        split_file_display,
    };
    use amazme_core::WorkspaceFileItem;
    use std::collections::HashSet;
    use std::path::Path;

    fn file(rel_path: &str) -> WorkspaceFileItem {
        WorkspaceFileItem {
            rel_path: rel_path.to_owned(),
            is_dir: false,
            size_bytes: 128,
        }
    }

    fn dir(rel_path: &str) -> WorkspaceFileItem {
        WorkspaceFileItem {
            rel_path: rel_path.to_owned(),
            is_dir: true,
            size_bytes: 0,
        }
    }

    #[test]
    fn empty_workspace_produces_empty_tree_and_defaults() {
        let expanded = default_expanded_dirs(&[]);
        assert!(expanded.is_empty());
        assert!(build_file_tree_rows(&[], "", &expanded).is_empty());
        assert!(build_file_tree_rows(&[], "main", &expanded).is_empty());
    }

    #[test]
    fn directories_sort_before_files_case_insensitively_and_respect_expansion() {
        let items = vec![
            file("README.md"),
            file("Cargo.toml"),
            file("src/Zebra.rs"),
            file("src/alpha.rs"),
            file("crates/ui/theme.rs"),
            file("crates/core/lib.rs"),
            dir("docs"),
        ];

        // Start with only `crates` expanded.
        let mut expanded = HashSet::new();
        expanded.insert("crates".to_owned());

        let rows = build_file_tree_rows(&items, "", &expanded);
        assert_eq!(
            rows,
            vec![
                FileTreeRow::Directory {
                    rel_path: "crates".to_owned(),
                    name: "crates".to_owned(),
                    depth: 0,
                    expanded: true,
                    file_count: 2,
                },
                FileTreeRow::Directory {
                    rel_path: "crates/core".to_owned(),
                    name: "core".to_owned(),
                    depth: 1,
                    expanded: false,
                    file_count: 1,
                },
                FileTreeRow::Directory {
                    rel_path: "crates/ui".to_owned(),
                    name: "ui".to_owned(),
                    depth: 1,
                    expanded: false,
                    file_count: 1,
                },
                FileTreeRow::Directory {
                    rel_path: "docs".to_owned(),
                    name: "docs".to_owned(),
                    depth: 0,
                    expanded: false,
                    file_count: 0,
                },
                FileTreeRow::Directory {
                    rel_path: "src".to_owned(),
                    name: "src".to_owned(),
                    depth: 0,
                    expanded: false,
                    file_count: 2,
                },
                FileTreeRow::File {
                    rel_path: "Cargo.toml".to_owned(),
                    name: "Cargo.toml".to_owned(),
                    parent_dir: "".to_owned(),
                    depth: 0,
                },
                FileTreeRow::File {
                    rel_path: "README.md".to_owned(),
                    name: "README.md".to_owned(),
                    parent_dir: "".to_owned(),
                    depth: 0,
                },
            ]
        );

        // Expand `src` and verify case-insensitive child file sorting.
        expanded.insert("src".to_owned());
        let rows_with_src = build_file_tree_rows(&items, "", &expanded);
        let src_files: Vec<&str> = rows_with_src
            .iter()
            .filter_map(|row| match row {
                FileTreeRow::File { name, depth: 1, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(src_files, vec!["alpha.rs", "Zebra.rs"]);
    }

    #[test]
    fn default_expanded_dirs_caps_large_workspaces() {
        let items: Vec<WorkspaceFileItem> = (0..10)
            .map(|i| file(&format!("dir_{i:02}/file.rs")))
            .collect();
        let expanded = default_expanded_dirs(&items);
        assert_eq!(expanded.len(), 6);
        assert!(expanded.contains("dir_00"));
        assert!(expanded.contains("dir_05"));
        assert!(!expanded.contains("dir_09"));
    }

    #[test]
    fn search_query_returns_ranked_flat_files_with_parent_dir() {
        let items = vec![
            file("crates/amazme-ui/src/theme.rs"),
            file("crates/amazme-ui/src/terminal.rs"),
            file("docs/theme_notes.md"),
            dir("crates/amazme-ui/src"),
        ];

        let rows = build_file_tree_rows(&items, "theme", &HashSet::new());
        assert_eq!(rows.len(), 2);
        // Exact filename match ("theme.rs") outranks "theme_notes.md".
        assert_eq!(
            rows[0],
            FileTreeRow::File {
                rel_path: "crates/amazme-ui/src/theme.rs".to_owned(),
                name: "theme.rs".to_owned(),
                parent_dir: "crates/amazme-ui/src".to_owned(),
                depth: 0,
            }
        );
        assert_eq!(
            rows[1],
            FileTreeRow::File {
                rel_path: "docs/theme_notes.md".to_owned(),
                name: "theme_notes.md".to_owned(),
                parent_dir: "docs".to_owned(),
                depth: 0,
            }
        );
    }

    #[test]
    fn split_file_display_and_cross_platform_separators_work() {
        assert_eq!(
            split_file_display("crates/amazme-ui/src/lib.rs"),
            ("lib.rs", "crates/amazme-ui/src")
        );
        assert_eq!(split_file_display("Cargo.toml"), ("Cargo.toml", ""));
        assert_eq!(
            split_file_display(r"crates\amazme-ui\src\lib.rs"),
            ("lib.rs", r"crates\amazme-ui\src")
        );

        let win_items = vec![file(r"crates\amazme-ui\src\lib.rs")];
        let mut expanded = HashSet::new();
        expanded.insert("crates".to_owned());
        expanded.insert("crates/amazme-ui".to_owned());
        expanded.insert("crates/amazme-ui/src".to_owned());
        let rows = build_file_tree_rows(&win_items, "", &expanded);
        assert!(rows.iter().any(|r| matches!(
            r,
            FileTreeRow::File {
                name,
                parent_dir,
                depth: 3,
                ..
            } if name == "lib.rs" && parent_dir == "crates/amazme-ui/src"
        )));
    }

    #[test]
    fn markdown_extension_detection_is_case_insensitive() {
        assert!(is_markdown_path(Path::new("README.md")));
        assert!(is_markdown_path(Path::new("docs/GUIDE.MD")));
        assert!(is_markdown_path(Path::new("notes/spec.markdown")));
        assert!(is_markdown_path(Path::new("web/page.mdx")));
        assert!(!is_markdown_path(Path::new("src/main.rs")));
        assert!(!is_markdown_path(Path::new("Makefile")));
    }
}
