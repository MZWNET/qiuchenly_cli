//! `tabled`-based `oma`-styled tables and structured terminal renderers.

use std::fmt::Write as _;

use qiuchenly_inject::{InjectReport, InjectUpdateOutcome, InjectableApp, RestoreReport};
use qiuchenly_store::catalog::Category;
use qiuchenly_uninstall::history::HistoryEntry;
use qiuchenly_uninstall::rules::{RuleSummaryEntry, RulesSummary, RulesSyncOutcome};
use qiuchenly_uninstall::{ScanPlan, fmt_size};
use tabled::builder::Builder;
use tabled::settings::object::Columns;
use tabled::settings::{Alignment, Style};

use super::style;
use crate::service::account::ChannelEntry;
use crate::service::catalog::{AppDetail, CatalogItem, PagedItems, UpgradeEntry};
use crate::service::packages::InstallOutcome;

/// Single row rendered in the `oma`-style transaction review table.
#[derive(Debug, Clone)]
pub(crate) struct TransactionRow {
    /// Already styled action label (for example, `安装` or `升级`).
    pub(crate) action: String,
    /// Target display name and identifier.
    pub(crate) target: String,
    /// Version delta, tags, or scan summary details.
    pub(crate) detail: String,
}

/// Sanitizes `text` onto one line and truncates it to at most `max_width` terminal columns.
#[must_use]
pub(crate) fn truncate_width(text: &str, max_width: usize) -> String {
    let clean = style::sanitize_single_line(text);
    style::truncate_display_width(&clean, max_width)
}

fn finish_table(builder: Builder, right_align_last: bool) {
    let mut table = builder.build();
    table.with(Style::rounded());
    if right_align_last {
        table.modify(Columns::last(), Alignment::right());
    }
    println!("{table}");
}

/// Prints the transaction review table summarizing pending changes before confirmation.
pub(crate) fn print_transaction_table(rows: &[TransactionRow]) {
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("操作"),
        style::bold("目标"),
        style::bold("详情 / 版本"),
    ]);
    for row in rows {
        builder.push_record([row.action.clone(), row.target.clone(), row.detail.clone()]);
    }
    finish_table(builder, false);
}

/// Prints paginated search results with status badges and local metadata.
pub(crate) fn print_search_results(paged: &PagedItems) {
    println!("共 {} 条结果（第 {} 页）", paged.total, paged.page);
    if paged.items.is_empty() {
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("状态"),
        style::bold("bundleId"),
        style::bold("名称"),
        style::bold("分类"),
    ]);
    for item in &paged.items {
        let category = item
            .categories
            .first()
            .map_or_else(|| "-".to_owned(), |value| truncate_width(value, 20));
        builder.push_record([
            style::status_badge(item.status_badge()),
            style::sanitize_single_line(&item.bundle_id),
            truncate_width(&item.name, 28),
            category,
        ]);
    }
    finish_table(builder, false);
}

/// Prints the store category dictionary.
pub(crate) fn print_categories(categories: &[Category]) {
    if categories.is_empty() {
        println!("暂无分类");
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([style::bold("分类键"), style::bold("名称")]);
    for category in categories {
        builder.push_record([
            style::sanitize_single_line(&category.key),
            style::sanitize_single_line(&category.name),
        ]);
    }
    finish_table(builder, false);
}

/// Prints paginated applications belonging to a category.
pub(crate) fn print_category_apps(paged: &PagedItems) {
    println!("共 {} 个应用（第 {} 页）", paged.total, paged.page);
    if paged.items.is_empty() {
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("状态"),
        style::bold("bundleId"),
        style::bold("名称"),
        style::bold("评分"),
    ]);
    for item in &paged.items {
        let rating = match (item.rating, item.rating_count) {
            (Some(score), Some(count)) => format!("★{score:.1} ({count})"),
            (Some(score), None) => format!("★{score:.1}"),
            (None, _) => "-".to_owned(),
        };
        builder.push_record([
            style::status_badge(item.status_badge()),
            style::sanitize_single_line(&item.bundle_id),
            truncate_width(&item.name, 28),
            rating,
        ]);
    }
    finish_table(builder, true);
}

/// Prints detailed metadata for a store or Adobe catalog item.
pub(crate) fn print_app_detail(detail: &AppDetail, all_versions: bool) {
    let item = &detail.item;
    if !item.name.is_empty() {
        println!("名称:      {}", style::sanitize_single_line(&item.name));
    }
    println!(
        "bundleId:  {}",
        style::sanitize_single_line(&item.bundle_id)
    );
    if let Some(series_id) = &detail.series_id {
        println!("seriesId:  {}", style::sanitize_single_line(series_id));
    }
    if !item.developer.is_empty() {
        let developers = item
            .developer
            .iter()
            .map(|value| style::sanitize_single_line(value))
            .collect::<Vec<_>>()
            .join(", ");
        println!("开发者:    {developers}");
    }
    if !item.categories.is_empty() {
        let categories = item
            .categories
            .iter()
            .map(|value| style::sanitize_single_line(value))
            .collect::<Vec<_>>()
            .join(", ");
        println!("分类:      {categories}");
    }
    if !item.architectures.is_empty() {
        let architectures = item
            .architectures
            .iter()
            .map(|value| style::sanitize_single_line(value))
            .collect::<Vec<_>>()
            .join(", ");
        println!("架构:      {architectures}");
    }
    if let Some(method) = item.inject_method {
        println!("注入支持:  {method}");
    }
    if !item.introduction.is_empty() {
        println!("简介:");
        for line in style::sanitize_terminal_text(&item.introduction).lines() {
            println!("  {line}");
        }
    }
    if let Some(adobe) = &detail.adobe {
        println!("\nAdobe 目录:");
        println!(
            "  SAPCode: {}",
            style::sanitize_single_line(&adobe.sap_code)
        );
        println!("  名称:    {}", style::sanitize_single_line(&adobe.name));
        println!("  版本:    {}", style::sanitize_single_line(&adobe.version));
        println!("  依赖数:  {}", adobe.dependency_count);
    }
    if let (Some(path), Some(version)) = (&item.installed_path, &item.installed_version) {
        println!(
            "\n本地安装:  {}",
            style::sanitize_single_line(&path.display().to_string())
        );
        println!("本地版本:  {}", style::sanitize_single_line(version));
    }
    if !detail.official_versions.is_empty() {
        println!("\n官方版本:");
        let count = if all_versions {
            detail.official_versions.len()
        } else {
            5
        };
        let mut builder = Builder::default();
        builder.push_record([
            style::bold("版本"),
            style::bold("通道"),
            style::bold("下载链接"),
        ]);
        for version in detail.official_versions.iter().take(count) {
            builder.push_record([
                style::sanitize_single_line(&version.version),
                if version.beta { "beta" } else { "stable" }.to_owned(),
                style::sanitize_single_line(&version.url),
            ]);
        }
        finish_table(builder, false);
    } else if detail.series_id.is_none() && detail.adobe.is_none() {
        println!(
            "云端目录中未找到 {}",
            style::sanitize_single_line(&item.bundle_id)
        );
    }
}

/// Prints locally installed applications.
pub(crate) fn print_installed_list(items: &[CatalogItem]) {
    if items.is_empty() {
        println!("没有匹配的应用");
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("bundleId"),
        style::bold("名称"),
        style::bold("本地版本"),
        style::bold("注入"),
    ]);
    for item in items {
        let inject = item
            .inject_method
            .map_or_else(|| "-".to_owned(), |method| method.as_str().to_owned());
        builder.push_record([
            style::sanitize_single_line(&item.bundle_id),
            truncate_width(&item.name, 26),
            item.installed_version
                .as_deref()
                .map_or_else(|| "-".to_owned(), style::sanitize_single_line),
            inject,
        ]);
    }
    finish_table(builder, false);
    println!("共 {} 个", items.len());
}

/// Prints discovered outdated application updates with red/green version diffs.
pub(crate) fn print_outdated(updates: &[UpgradeEntry]) {
    if updates.is_empty() {
        println!("没有可用更新");
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("bundleId"),
        style::bold("名称"),
        style::bold("版本变化"),
    ]);
    for update in updates {
        let name = if update.is_gui {
            format!("{} [GUI]", truncate_width(&update.name, 24))
        } else {
            truncate_width(&update.name, 28)
        };
        builder.push_record([
            style::sanitize_single_line(&update.bundle_id),
            name,
            style::format_version_delta(&update.installed_version, &update.latest_version),
        ]);
    }
    finish_table(builder, false);
}

/// Prints popular downloads ranked by download count.
pub(crate) fn print_popular(items: &[CatalogItem]) {
    if items.is_empty() {
        println!("暂无热门下载");
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("状态"),
        style::bold("bundleId"),
        style::bold("名称"),
        style::bold("版本"),
        style::bold("下载量"),
    ]);
    for item in items {
        builder.push_record([
            style::status_badge(item.status_badge()),
            style::sanitize_single_line(&item.bundle_id),
            truncate_width(&item.name, 28),
            item.available_version
                .as_deref()
                .map_or_else(|| "-".to_owned(), style::sanitize_single_line),
            item.download_count.unwrap_or(0).to_string(),
        ]);
    }
    finish_table(builder, true);
}

/// Prints a scanned uninstall or cleanup plan with reasons and shared-owner annotations.
pub(crate) fn print_scan_plan(plan: &ScanPlan) {
    let deletable = plan.deletable_indices();
    println!(
        "发现 {} 项（{} 可删），约 {}",
        plan.items.len(),
        deletable.len(),
        fmt_size(plan.total_deletable_bytes())
    );
    if plan.items.is_empty() {
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("状态"),
        style::bold("置信度"),
        style::bold("路径与说明"),
        style::bold("大小"),
    ]);
    for item in &plan.items {
        let status = if item.deletable {
            style::yellow_bold("可删")
        } else {
            style::dim("保留")
        };
        let mut path_cell = style::sanitize_single_line(&item.path.display().to_string());
        if !item.shared_with.is_empty() {
            let owners = item
                .shared_with
                .iter()
                .map(|owner| style::sanitize_single_line(owner))
                .collect::<Vec<_>>()
                .join(", ");
            write!(path_cell, "  [共享: {owners}]").expect("writing to String cannot fail");
        }
        if let Some(reason) = &item.reason {
            write!(path_cell, "\n↳ {}", style::sanitize_single_line(reason))
                .expect("writing to String cannot fail");
        }
        let size = item.size_bytes.map_or_else(|| "-".to_owned(), fmt_size);
        builder.push_record([status, item.confidence.to_owned(), path_cell, size]);
    }
    finish_table(builder, true);
}

/// Prints uninstall history entries.
pub(crate) fn print_history(entries: &[HistoryEntry]) {
    if entries.is_empty() {
        println!("暂无卸载历史");
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("时间"),
        style::bold("应用"),
        style::bold("删除"),
        style::bold("失败"),
        style::bold("跳过"),
        style::bold("释放空间"),
    ]);
    for entry in entries {
        builder.push_record([
            style::sanitize_single_line(&entry.created_at),
            entry
                .app
                .as_deref()
                .map_or_else(|| "-".to_owned(), style::sanitize_single_line),
            entry.deleted_count.to_string(),
            entry.failed_count.to_string(),
            entry.skipped_count.to_string(),
            fmt_size(entry.freed_bytes),
        ]);
    }
    finish_table(builder, true);
}

/// Prints a summary of the active uninstall rules document.
pub(crate) fn print_rules_summary(summary: &RulesSummary) {
    println!(
        "{}（来源 {}，版本 {}，{} 条编译规则，{} 条源码规则，{} 个保护路径，{} 个官方卸载器）",
        style::heading("卸载规则"),
        style::sanitize_single_line(&summary.source_label),
        style::sanitize_single_line(&summary.version),
        summary.compiled_count,
        summary.source_count,
        summary.skip_path_count,
        summary.official_uninstaller_count
    );
    if summary.preview.is_empty() {
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("类型"),
        style::bold("规则"),
        style::bold("详情"),
    ]);
    for rule in &summary.preview {
        match rule {
            RuleSummaryEntry::Compiled {
                path,
                deep,
                filter_count,
            } => {
                builder.push_record([
                    "compiled".to_owned(),
                    style::sanitize_single_line(path),
                    format!("deep={deep}, filters={filter_count}"),
                ]);
            }
            RuleSummaryEntry::Source {
                kind,
                title,
                uninstaller,
                item_count,
            } => {
                let extra = uninstaller.as_deref().map_or_else(
                    || format!("items={item_count}"),
                    |value| {
                        format!(
                            "官方卸载器 {}，items={item_count}",
                            style::sanitize_single_line(value)
                        )
                    },
                );
                builder.push_record([
                    style::sanitize_single_line(kind),
                    style::sanitize_single_line(title),
                    extra,
                ]);
            }
        }
    }
    finish_table(builder, false);
    if summary.total_rules > summary.preview.len() {
        println!("… 共 {} 条", summary.total_rules);
    }
}

/// Prints the result of synchronizing cloud uninstall rules.
pub(crate) fn print_rules_sync(outcome: &RulesSyncOutcome) {
    match outcome {
        RulesSyncOutcome::Saved { path, version } => {
            println!(
                "规则已保存: {} (version {})",
                style::sanitize_single_line(&path.display().to_string()),
                style::sanitize_single_line(version)
            );
        }
        RulesSyncOutcome::NoSubscribedRuleset => {
            println!("云端没有已订阅的规则合集，保留本地规则");
        }
    }
}

/// Prints configured API channels and highlights the active one.
pub(crate) fn print_channels(entries: &[ChannelEntry]) {
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("状态"),
        style::bold("名称"),
        style::bold("类型"),
        style::bold("地址"),
    ]);
    for entry in entries {
        let state = if entry.active {
            style::green_bold("当前")
        } else {
            style::dim("-")
        };
        let kind = if entry.builtin { "内置" } else { "自定义" };
        builder.push_record([
            state,
            style::sanitize_single_line(&entry.name),
            kind.to_owned(),
            style::sanitize_single_line(&entry.base_url),
        ]);
    }
    finish_table(builder, false);
}

/// Prints applications supported by the cached Hayaku injection list.
pub(crate) fn print_inject_list(apps: &[InjectableApp]) {
    if apps.is_empty() {
        println!("没有可注入的应用记录");
        return;
    }
    let mut builder = Builder::default();
    builder.push_record([
        style::bold("bundleId"),
        style::bold("已装"),
        style::bold("注入方式"),
    ]);
    for app in apps {
        let installed = if app.installed {
            style::green_bold("是")
        } else {
            style::dim("否")
        };
        builder.push_record([
            style::sanitize_single_line(&app.bundle_id),
            installed,
            app.method.to_string(),
        ]);
    }
    finish_table(builder, false);
}

/// Prints the result of updating the cached Hayaku injection configuration.
pub(crate) fn print_inject_update(outcome: &InjectUpdateOutcome) {
    match outcome {
        InjectUpdateOutcome::UpToDate { store_version } => {
            println!(
                "注入列表已是最新（QiuChenAppStore {}）",
                style::sanitize_single_line(store_version)
            );
        }
        InjectUpdateOutcome::Updated {
            store_version,
            app_count,
        } => {
            println!(
                "注入列表已更新（QiuChenAppStore {}，{app_count} 个应用）",
                style::sanitize_single_line(store_version)
            );
        }
    }
}

/// Prints a summary of a completed injection operation.
pub(crate) fn print_inject_report(bundle_id: &str, report: &InjectReport) {
    let suffix = if report.elevated {
        "（已提权）"
    } else {
        ""
    };
    println!(
        "{} {}{suffix} -> {}",
        style::green_bold("已注入"),
        style::sanitize_single_line(bundle_id),
        style::sanitize_single_line(&report.app_path.display().to_string())
    );
    for binary in &report.patched_binaries {
        println!(
            "  {}",
            style::sanitize_single_line(&binary.display().to_string())
        );
    }
}

/// Prints a summary of a completed injection-restore operation.
pub(crate) fn print_restore_report(bundle_id: &str, report: &RestoreReport) {
    if report.restored_binaries.is_empty() && !report.elevated {
        println!("{} 没有找到备份", style::sanitize_single_line(bundle_id));
        return;
    }
    let suffix = if report.elevated {
        "（已提权）"
    } else {
        ""
    };
    println!(
        "{} {}{suffix} -> {}",
        style::cyan("已还原"),
        style::sanitize_single_line(bundle_id),
        style::sanitize_single_line(&report.app_path.display().to_string())
    );
    for binary in &report.restored_binaries {
        println!(
            "  {}",
            style::sanitize_single_line(&binary.display().to_string())
        );
    }
}

/// Prints the outcome of installing a store archive or Adobe product.
pub(crate) fn print_install_outcome(outcome: &InstallOutcome) {
    match outcome {
        InstallOutcome::Store { installed_path, .. } => {
            println!(
                "安装完成: {}",
                style::sanitize_single_line(&installed_path.display().to_string())
            );
        }
        InstallOutcome::Adobe(adobe) => {
            for warning in &adobe.warnings {
                eprintln!("警告: {}", style::sanitize_single_line(warning));
            }
            if let Some(staging) = &adobe.kept_staging_dir {
                println!(
                    "安装包已保留: {}",
                    style::sanitize_single_line(&staging.display().to_string())
                );
            }
            println!(
                "安装完成: {}",
                style::sanitize_single_line(&adobe.installed_path.display().to_string())
            );
        }
    }
}
