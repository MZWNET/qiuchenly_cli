//! Shared symlink-safe directory traversal with skip and match pruning.

use std::path::Path;

use walkdir::{DirEntry, WalkDir};

// Traverse without following symlinks, ignoring read errors and skipping depth 0; `is_skipped`
// and `visit` returning `true` both prune directory descendants.
pub(super) fn walk_tree(
    root: &Path,
    max_depth: Option<usize>,
    is_skipped: impl Fn(&Path) -> bool,
    mut visit: impl FnMut(&DirEntry) -> bool,
) {
    let mut walk = WalkDir::new(root).follow_links(false);
    if let Some(max_depth) = max_depth {
        walk = walk.max_depth(max_depth);
    }
    let iter = &mut walk.into_iter();
    while let Some(entry) = iter.next() {
        let Ok(entry) = entry else {
            continue;
        };
        if entry.depth() == 0 {
            continue;
        }
        let path = entry.path();
        if is_skipped(path) {
            if entry.file_type().is_dir() {
                iter.skip_current_dir();
            }
            continue;
        }
        if visit(&entry) && entry.file_type().is_dir() {
            iter.skip_current_dir();
        }
    }
}
