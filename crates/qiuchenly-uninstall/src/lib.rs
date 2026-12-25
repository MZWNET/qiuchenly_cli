//! Uninstall engine, orphan scanner, history log, and Hayaku rule loader.

mod delete;
pub mod error;
mod history;
pub mod rules;
mod scan;
mod selection;

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};

use qiuchenly_core::macos::apps;

pub use crate::error::{Result, UninstallError};
pub use crate::history::show_history;
use crate::rules::source::AppContext;
use crate::rules::{RuleDoc, RuleEntry};
use crate::scan::{ScanItem, Scanner};

/// Scans and optionally removes an installed application bundle and its matching leftovers.
///
/// Pass either a bundle identifier or a path ending in `.app`. When `yes` is `true`, only
/// deletable, high-confidence, unshared items are selected without prompting.
///
/// # Errors
///
/// Returns an error if the target application cannot be found, rules fail to load or validate, an
/// official uninstaller is required, interactive selection fails, saving history fails, or one or
/// more deletions fail.
pub fn uninstall_app(target: &str, yes: bool, dry_run: bool) -> Result<()> {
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
    println!("扫描 {} ...", app_path.display());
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
    finish_scan(scanner, yes, dry_run, Some(&app.bundle_id))
}

/// Scans for orphaned files that no longer belong to any installed application and optionally
/// removes them.
///
/// # Errors
///
/// Returns an error if rules fail to load or validate, installed applications cannot be scanned,
/// interactive selection fails, saving history fails, or one or more deletions fail.
pub fn scan_orphans(yes: bool, dry_run: bool) -> Result<()> {
    println!("扫描孤儿文件 ...");
    let mut scanner = Scanner::new(rules::load_rules()?)?;
    let installed_apps = apps::scan_installed_apps()?;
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
    finish_scan(scanner, yes, dry_run, None)
}

/// Scans for leftover files matching `app` (a bundle identifier) and optionally removes them.
///
/// # Errors
///
/// Returns an error if rules fail to load or validate, interactive selection fails, saving history
/// fails, or one or more deletions fail.
pub fn leftovers(app: &str, yes: bool, dry_run: bool) -> Result<()> {
    println!("按规则扫描 {app} 的残留 ...");
    let mut scanner = Scanner::new(rules::load_rules()?)?;
    let context = AppContext::bundle_id(app);
    scanner.scan_target(&context);
    scanner.items.retain(|item| {
        item.from_source
            || scan::infer_domain_from_path(&item.path)
                .is_some_and(|domain| domain.eq_ignore_ascii_case(app))
    });
    if scanner.items.is_empty() {
        println!("没有发现残留");
        return Ok(());
    }
    scanner.post_process(true);
    finish_scan(scanner, yes, dry_run, Some(app))
}

fn finish_scan(scanner: Scanner, yes: bool, dry_run: bool, app: Option<&str>) -> Result<()> {
    let items = scanner.items;
    let deletable: Vec<&ScanItem> = items.iter().filter(|item| item.deletable).collect();
    let total: u64 = deletable.iter().filter_map(|item| item.size_bytes).sum();
    println!(
        "发现 {} 项（{} 可删），约 {}",
        items.len(),
        deletable.len(),
        fmt_size(total)
    );
    for item in &items {
        let size = item.size_bytes.map_or_else(|| "-".to_owned(), fmt_size);
        let shared = if item.shared_with.is_empty() {
            String::new()
        } else {
            format!("  [共享: {}]", item.shared_with.join(", "))
        };
        println!(
            "  [{:<4}] {:<6} {:>9} {}{}",
            if item.deletable { "可删" } else { "保留" },
            item.confidence,
            size,
            item.path.display(),
            shared
        );
        if let Some(reason) = &item.reason {
            println!("          ↳ {reason}");
        }
    }
    if dry_run {
        println!("（dry-run，未删除）");
        return Ok(());
    }
    if deletable.is_empty() {
        println!("没有可删项");
        return Ok(());
    }
    let chosen = selection::select(&deletable, yes)?;
    if chosen.is_empty() {
        println!("未选择任何项，退出");
        return Ok(());
    }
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
    let mut deleted = 0;
    let mut failed = Vec::new();
    let mut freed = 0;
    println!("删除 {} 项...", chosen.len());
    for item in chosen {
        match delete::delete(item, &protected) {
            Ok(()) => {
                deleted += 1;
                freed += item.size_bytes.unwrap_or(0);
            }
            Err(error) => failed.push((item.path.clone(), error.to_string())),
        }
    }
    println!(
        "完成: 删除 {deleted} 项，失败 {}，释放 {}",
        failed.len(),
        fmt_size(freed)
    );
    for (path, reason) in &failed {
        println!("  失败: {} {}", path.display(), reason);
    }
    history::append(history::HistoryEntry::new(
        app,
        deleted,
        failed.len(),
        freed,
    ))
    .map_err(|error| UninstallError::HistorySave {
        source: Box::new(error),
    })?;

    if !failed.is_empty() {
        return Err(UninstallError::DeletePartialFailure {
            count: failed.len(),
        });
    }

    Ok(())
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

#[expect(
    clippy::cast_precision_loss,
    reason = "human-readable size formatting tolerates f64 rounding"
)]
fn fmt_size(bytes: u64) -> String {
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
