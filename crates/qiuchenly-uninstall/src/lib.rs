//! Uninstall engine, orphan scanner, history log, and Hayaku rule loader.

mod delete;
pub mod error;
pub mod history;
pub mod rules;
mod scan;

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};

use qiuchenly_core::macos::apps::{self, InstalledApp};

pub use crate::error::{Result, UninstallError};
use crate::rules::source::AppContext;
use crate::rules::{RuleDoc, RuleEntry};
pub use crate::scan::ScanItem;
use crate::scan::Scanner;

/// Result of scanning an application, orphans, or leftovers before deletion.
#[derive(Debug, Clone)]
pub struct ScanPlan {
    /// Target bundle identifier, or `None` for orphan scans.
    pub target_bundle_id: Option<String>,
    /// Resolved application display name when an `.app` bundle was scanned.
    pub app_name: Option<String>,
    /// Resolved `.app` bundle path when an `.app` bundle was scanned.
    pub app_path: Option<PathBuf>,
    /// Scanned candidate items, including protected non-deletable entries.
    pub items: Vec<ScanItem>,
    protected: Vec<PathBuf>,
}

impl ScanPlan {
    /// Returns indices into [`Self::items`] that are marked deletable.
    #[must_use]
    pub fn deletable_indices(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| item.deletable.then_some(index))
            .collect()
    }

    /// Returns the sum of known sizes across all deletable items in bytes.
    #[must_use]
    pub fn total_deletable_bytes(&self) -> u64 {
        self.items
            .iter()
            .filter(|item| item.deletable)
            .filter_map(|item| item.size_bytes)
            .sum()
    }
}

/// Summary of deletions attempted while executing a [`ScanPlan`].
#[derive(Debug, Clone)]
pub struct DeleteReport {
    /// Number of items deleted successfully.
    pub deleted: usize,
    /// Total known bytes reclaimed across deleted items.
    pub freed_bytes: u64,
    /// Items that failed deletion paired with their localized error messages.
    pub failed: Vec<(PathBuf, String)>,
}

impl DeleteReport {
    /// Returns [`UninstallError::DeletePartialFailure`] when any item failed deletion.
    ///
    /// # Errors
    ///
    /// Returns [`UninstallError::DeletePartialFailure`] if [`Self::failed`] is non-empty.
    pub const fn ensure_complete(&self) -> Result<()> {
        if self.failed.is_empty() {
            Ok(())
        } else {
            Err(UninstallError::DeletePartialFailure {
                count: self.failed.len(),
            })
        }
    }
}

/// Scans an installed application bundle and its matching leftovers without deleting anything.
///
/// Pass either a bundle identifier or a path ending in `.app`.
///
/// # Errors
///
/// Returns an error if the target application cannot be found, rules fail to load or validate, or
/// an official uninstaller is required.
pub fn plan_uninstall(target: &str) -> Result<ScanPlan> {
    let app_path = if Path::new(target)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
    {
        let path = PathBuf::from(target);
        if path.is_absolute() {
            path
        } else {
            env::current_dir()
                .map_err(|err| UninstallError::io("获取当前目录失败", err))?
                .join(path)
        }
    } else {
        apps::find_installed_app(target)
            .map_err(|_| UninstallError::AppNotInstalled {
                target: target.to_owned(),
            })?
            .path
    };
    if !app_path.exists() {
        return Err(UninstallError::AppPathMissing { path: app_path });
    }
    let app = apps::parse_app_bundle(&app_path)?;
    let doc = rules::load_rules()?;
    let mut context = AppContext::from_installed(&app);
    context.load_team_id(&app_path);
    check_official_uninstaller(&doc, &app.bundle_id, &app.name)?;
    check_source_uninstaller(&doc, &context)?;
    let mut scanner = Scanner::new(doc)?;
    scanner.scan_target(&context);
    scanner.items.retain(|item| {
        if item.from_source {
            return true;
        }
        let domain = scan::infer_domain_from_path(&item.path);
        domain
            .as_deref()
            .is_some_and(|domain| domain.eq_ignore_ascii_case(&app.bundle_id))
            || (domain.is_none()
                && item
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains(&app.name)))
    });
    let app_item = ScanItem::app(&app_path)
        .map_err(|err| UninstallError::io(format!("读取 {} 失败", app_path.display()), err))?;
    scanner.items.insert(0, app_item);
    scanner.post_process(false);
    Ok(build_scan_plan(
        scanner,
        Some(app.bundle_id),
        Some(app.name),
        Some(app_path),
    ))
}

/// Scans for orphaned files that no longer belong to any installed application.
///
/// # Errors
///
/// Returns an error if rules fail to load or validate, or if installed applications cannot be
/// scanned.
pub fn plan_orphans() -> Result<ScanPlan> {
    let installed_apps = apps::scan_installed_apps()?;
    plan_orphans_for(&installed_apps)
}

/// Scans for orphaned files against a caller-supplied list of installed applications, avoiding a
/// redundant scan of `/Applications` and `~/Applications`.
///
/// # Errors
///
/// Returns an error if rules fail to load or validate.
pub fn plan_orphans_for(installed_apps: &[InstalledApp]) -> Result<ScanPlan> {
    let mut scanner = Scanner::new(rules::load_rules()?)?;
    let installed: HashSet<String> = installed_apps
        .iter()
        .map(|app| app.bundle_id.to_lowercase())
        .collect();
    let installed_contexts: Vec<AppContext> = installed_apps
        .iter()
        .map(AppContext::from_installed)
        .collect();
    scanner.scan_orphans(&installed_contexts);
    let mut common: HashSet<String> = scanner
        .doc
        .protection
        .common_words
        .iter()
        .map(|word| word.to_lowercase())
        .collect();
    common.extend(scanner.protection.words.iter().cloned());
    scanner.items.retain(|item| {
        let name = item
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if common.contains(&name) {
            return false;
        }
        if item.from_source {
            return scan::infer_domain_from_path(&item.path)
                .is_none_or(|domain| !installed.contains(&domain.to_lowercase()));
        }
        scan::infer_domain_from_path(&item.path)
            .is_some_and(|domain| !installed.contains(&domain.to_lowercase()))
    });
    scanner.post_process(true);
    Ok(build_scan_plan(scanner, None, None, None))
}

/// Scans for leftover files matching `app` (a bundle identifier).
///
/// # Errors
///
/// Returns an error if rules fail to load or validate.
pub fn plan_leftovers(app: &str) -> Result<ScanPlan> {
    let mut scanner = Scanner::new(rules::load_rules()?)?;
    let context = AppContext::bundle_id(app);
    scanner.scan_target(&context);
    scanner.items.retain(|item| {
        item.from_source
            || scan::infer_domain_from_path(&item.path)
                .is_some_and(|domain| domain.eq_ignore_ascii_case(app))
    });
    if !scanner.items.is_empty() {
        scanner.post_process(true);
    }
    Ok(build_scan_plan(scanner, Some(app.to_owned()), None, None))
}

fn build_scan_plan(
    scanner: Scanner,
    target_bundle_id: Option<String>,
    app_name: Option<String>,
    app_path: Option<PathBuf>,
) -> ScanPlan {
    let mut protected: Vec<PathBuf> = scanner
        .doc
        .protection
        .skip_paths
        .iter()
        .map(|path| rules::expand_path(path))
        .collect();
    protected.extend(
        scanner
            .protection
            .paths
            .iter()
            .filter(|path| !path.has_glob())
            .map(|path| path.path.clone()),
    );
    ScanPlan {
        target_bundle_id,
        app_name,
        app_path,
        items: scanner.items,
        protected,
    }
}

/// Deletes the items at `selected_indices` from `plan` and records an uninstall history entry.
///
/// All indices are validated before any deletion runs. Duplicate indices are deduplicated while
/// preserving first-seen order. When `selected_indices` is empty, nothing is deleted and no
/// history entry is appended.
///
/// # Errors
///
/// Returns [`UninstallError::InvalidSelectionIndex`] if an index is out of bounds,
/// [`UninstallError::ItemNotDeletable`] if a selected item is marked non-deletable, or
/// [`UninstallError::HistorySave`] if persisting uninstall history fails after deletion attempts.
/// Individual item deletion errors are returned inside [`DeleteReport::failed`]; call
/// [`DeleteReport::ensure_complete`] to convert partial failures into an error.
pub fn execute_plan(plan: &ScanPlan, selected_indices: &[usize]) -> Result<DeleteReport> {
    if selected_indices.is_empty() {
        return Ok(DeleteReport {
            deleted: 0,
            freed_bytes: 0,
            failed: Vec::new(),
        });
    }
    let report = delete_selected(plan, selected_indices)?;
    history::append(history::HistoryEntry::new(
        plan.target_bundle_id.as_deref(),
        report.deleted,
        report.failed.len(),
        report.freed_bytes,
    ))
    .map_err(|error| UninstallError::HistorySave {
        source: Box::new(error),
    })?;
    Ok(report)
}

fn delete_selected(plan: &ScanPlan, selected_indices: &[usize]) -> Result<DeleteReport> {
    let capacity = selected_indices.len().min(plan.items.len());
    let mut seen = HashSet::with_capacity(capacity);
    let mut chosen = Vec::with_capacity(capacity);
    for &index in selected_indices {
        let item = plan
            .items
            .get(index)
            .ok_or(UninstallError::InvalidSelectionIndex {
                index,
                len: plan.items.len(),
            })?;
        if !item.deletable {
            return Err(UninstallError::ItemNotDeletable {
                path: item.path.clone(),
            });
        }
        if seen.insert(index) {
            chosen.push(item);
        }
    }
    let mut deleted = 0;
    let mut failed = Vec::new();
    let mut freed_bytes: u64 = 0;
    for item in chosen {
        match delete::delete(item, &plan.protected) {
            Ok(()) => {
                deleted += 1;
                freed_bytes = freed_bytes.saturating_add(item.size_bytes.unwrap_or(0));
            }
            Err(error) => failed.push((item.path.clone(), error.to_string())),
        }
    }
    Ok(DeleteReport {
        deleted,
        freed_bytes,
        failed,
    })
}

fn check_official_uninstaller(doc: &RuleDoc, bundle_id: &str, name: &str) -> Result<()> {
    for official in &doc.official_uninstallers {
        if official
            .bundle_prefixes
            .iter()
            .any(|prefix| bundle_id.starts_with(prefix.trim_end_matches('*')))
            || official
                .name_fragments
                .iter()
                .any(|fragment| name.to_lowercase().contains(&fragment.to_lowercase()))
        {
            let message = official.reason.clone().unwrap_or_else(|| {
                format!("请使用 {} 官方卸载器，避免破坏共享组件", official.vendor)
            });
            return Err(UninstallError::OfficialUninstallerRequired(message));
        }
    }
    Ok(())
}

// Block uninstall when a matching source rule declares an official uninstaller.
fn check_source_uninstaller(doc: &RuleDoc, context: &AppContext) -> Result<()> {
    for entry in &doc.rules {
        let RuleEntry::Source(rule) = entry else {
            continue;
        };
        let Some(uninstaller) = &rule.uninstaller else {
            continue;
        };
        if rule.matches_app(context) {
            return Err(UninstallError::OfficialUninstallerRequired(format!(
                "请先使用 {} 官方卸载器: {}",
                uninstaller.name, uninstaller.what
            )));
        }
    }
    Ok(())
}

/// Formats a byte count using binary units (`B`, `KiB`, `MiB`, `GiB`).
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "human-readable size formatting tolerates f64 rounding"
)]
pub fn fmt_size(bytes: u64) -> String {
    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn test_plan(items: Vec<ScanItem>) -> ScanPlan {
        ScanPlan {
            target_bundle_id: Some("com.example.App".to_owned()),
            app_name: Some("Example".to_owned()),
            app_path: None,
            items,
            protected: Vec::new(),
        }
    }

    #[test]
    fn scan_plan_computes_deletable_indices_and_total_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let first_path = root.join("first");
        let second_path = root.join("second");
        let third_path = root.join("third");
        for path in [&first_path, &second_path, &third_path] {
            fs::write(path, "data").unwrap();
        }
        let mut first = ScanItem::app(&first_path).unwrap();
        first.size_bytes = Some(100);
        let mut second = ScanItem::app(&second_path).unwrap();
        second.deletable = false;
        second.size_bytes = Some(500);
        let mut third = ScanItem::app(&third_path).unwrap();
        third.size_bytes = Some(250);

        let plan = test_plan(vec![first, second, third]);
        assert_eq!(plan.deletable_indices(), vec![0, 2]);
        assert_eq!(plan.total_deletable_bytes(), 350);
    }

    #[test]
    fn execute_plan_rejects_invalid_and_protected_indices_before_deleting() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let deletable_path = root.join("deletable");
        let kept_path = root.join("kept");
        fs::write(&deletable_path, "a").unwrap();
        fs::write(&kept_path, "b").unwrap();

        let deletable = ScanItem::app(&deletable_path).unwrap();
        let mut kept = ScanItem::app(&kept_path).unwrap();
        kept.deletable = false;
        let plan = test_plan(vec![deletable, kept]);

        assert!(matches!(
            delete_selected(&plan, &[0, 5]).unwrap_err(),
            UninstallError::InvalidSelectionIndex { index: 5, len: 2 }
        ));
        assert!(matches!(
            delete_selected(&plan, &[0, 1]).unwrap_err(),
            UninstallError::ItemNotDeletable { .. }
        ));
        assert!(deletable_path.exists());
        assert!(kept_path.exists());
    }

    #[test]
    fn delete_selected_deduplicates_indices_and_empty_execute_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let target = root.join("item");
        fs::write(&target, "payload").unwrap();
        let mut item = ScanItem::app(&target).unwrap();
        item.size_bytes = Some(7);
        let plan = test_plan(vec![item]);

        let empty = execute_plan(&plan, &[]).unwrap();
        assert_eq!(empty.deleted, 0);
        assert_eq!(empty.freed_bytes, 0);
        assert_eq!(empty.failed, Vec::<(PathBuf, String)>::new());
        empty.ensure_complete().unwrap();
        assert!(target.exists());

        let report = delete_selected(&plan, &[0, 0]).unwrap();
        assert_eq!(report.deleted, 1);
        assert_eq!(report.freed_bytes, 7);
        assert_eq!(report.failed, Vec::<(PathBuf, String)>::new());
        assert!(!target.exists());
    }

    #[test]
    fn delete_report_ensure_complete_reports_partial_failure() {
        let report = DeleteReport {
            deleted: 1,
            freed_bytes: 64,
            failed: vec![(PathBuf::from("/tmp/missing"), "denied".to_owned())],
        };
        assert!(matches!(
            report.ensure_complete().unwrap_err(),
            UninstallError::DeletePartialFailure { count: 1 }
        ));
    }
}
