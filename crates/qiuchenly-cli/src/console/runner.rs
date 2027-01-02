//! Interactive confirmation, `MultiSelect` filtering, and transaction execution.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Result, bail};
use dialoguer::{Confirm, MultiSelect};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use qiuchenly_core::config::DEFAULT_CHANNEL;
use qiuchenly_core::transfer::InstallOptions;
use qiuchenly_core::transfer::aria2::Downloader;
use qiuchenly_uninstall::{DeleteReport, ScanPlan, fmt_size};
use tokio::task;

use super::table::TransactionRow;
use super::{style, table};
use crate::service::catalog::{self, GUI_BUNDLE_ID};
use crate::service::packages::{self, InstallOutcome};
use crate::service::transaction::{ExecutionContext, PendingOp};

struct PlannedInstall {
    target: String,
    display_name: String,
    version: Option<String>,
    beta: bool,
    precracked: bool,
    language: Option<String>,
    inject_after: bool,
}

struct PlannedUpgrade {
    bundle_id: String,
    display_name: String,
    from_version: String,
    to_version: String,
    beta: bool,
    precracked: bool,
    is_gui: bool,
}

enum PlannedOp {
    Install(PlannedInstall),
    Upgrade(PlannedUpgrade),
    Uninstall {
        bundle_id: String,
        display_name: String,
        plan: ScanPlan,
    },
    CleanOrphans {
        plan: ScanPlan,
    },
    Inject {
        bundle_id: String,
        display_name: String,
        restore: bool,
    },
    FailedPlan {
        action: String,
        target: String,
        message: String,
    },
}

fn spinner(message: &str) -> ProgressBar {
    let pb = ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr());
    let progress_style = ProgressStyle::with_template("{spinner} {msg}")
        .expect("static spinner template is valid")
        .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ ");
    pb.set_style(progress_style);
    pb.set_message(message.to_owned());
    pb.enable_steady_tick(Duration::from_millis(80));
    pb
}

fn is_high_confidence_unshared(item: &qiuchenly_uninstall::ScanItem) -> bool {
    item.deletable && item.confidence == "high" && item.shared_with.is_empty()
}

fn select_scan_indices(plan: &ScanPlan, yes: bool) -> Result<Vec<usize>> {
    let deletable = plan.deletable_indices();
    if deletable.is_empty() {
        return Ok(Vec::new());
    }
    if yes {
        return Ok(deletable
            .into_iter()
            .filter(|index| is_high_confidence_unshared(&plan.items[*index]))
            .collect());
    }
    let labels: Vec<String> = deletable
        .iter()
        .map(|index| {
            let item = &plan.items[*index];
            let shared = if item.shared_with.is_empty() {
                String::new()
            } else {
                " [共享]".to_owned()
            };
            format!(
                "{} [{}]{shared}",
                style::sanitize_single_line(&item.path.display().to_string()),
                item.confidence,
            )
        })
        .collect();
    let defaults: Vec<bool> = deletable
        .iter()
        .map(|index| is_high_confidence_unshared(&plan.items[*index]))
        .collect();
    let selected = MultiSelect::new()
        .with_prompt("选择要删除的项目")
        .items(&labels)
        .defaults(&defaults)
        .interact()?;

    Ok(selected.into_iter().map(|idx| deletable[idx]).collect())
}

fn print_delete_report(report: &DeleteReport) {
    println!(
        "完成: 删除 {} 项，失败 {}，释放 {}",
        report.deleted,
        report.failed.len(),
        fmt_size(report.freed_bytes)
    );
    for (path, reason) in &report.failed {
        println!(
            "  失败: {} {}",
            style::sanitize_single_line(&path.display().to_string()),
            style::sanitize_single_line(reason)
        );
    }
}

/// Displays a scanned uninstall/cleanup plan, prompts for selection, and applies deletions.
///
/// # Errors
///
/// Returns an error if interactive selection fails, execution fails, or any deletion fails.
pub(crate) fn run_scan_plan(plan: &ScanPlan, yes: bool, dry_run: bool) -> Result<()> {
    if plan.items.is_empty() {
        println!("没有发现可清理项");
        return Ok(());
    }
    table::print_scan_plan(plan);
    if dry_run {
        println!("（dry-run，未删除）");
        return Ok(());
    }
    if plan.deletable_indices().is_empty() {
        println!("没有可删项");
        return Ok(());
    }
    let selected = select_scan_indices(plan, yes)?;
    if selected.is_empty() {
        println!("未选择任何项，退出");
        return Ok(());
    }
    println!("删除 {} 项...", selected.len());
    let report = qiuchenly_uninstall::execute_plan(plan, &selected)?;
    print_delete_report(&report);
    report.ensure_complete().map_err(Into::into)
}

fn format_target(display_name: &str, id: &str) -> String {
    let clean_name = style::sanitize_single_line(display_name);
    let clean_id = style::sanitize_single_line(id);
    if clean_name.is_empty() || clean_name == clean_id {
        clean_id
    } else {
        format!("{clean_name} ({clean_id})")
    }
}

fn format_install_detail(
    version: Option<&str>,
    beta: bool,
    precracked: bool,
    language: Option<&str>,
    inject_after: bool,
) -> String {
    let mut parts = vec![version.map_or_else(|| "最新".to_owned(), style::sanitize_single_line)];
    if beta {
        parts.push("[beta]".to_owned());
    }
    if precracked {
        parts.push("[预破解]".to_owned());
    }
    if let Some(language) = language {
        parts.push(format!("[{}]", style::sanitize_single_line(language)));
    }
    if inject_after {
        parts.push("[安装后注入]".to_owned());
    }
    parts.join(" ")
}

fn build_transaction_rows(planned: &[PlannedOp]) -> Vec<TransactionRow> {
    planned
        .iter()
        .map(|op| match op {
            PlannedOp::Install(install) => TransactionRow {
                action: style::green_bold("安装"),
                target: format_target(&install.display_name, &install.target),
                detail: format_install_detail(
                    install.version.as_deref(),
                    install.beta,
                    install.precracked,
                    install.language.as_deref(),
                    install.inject_after,
                ),
            },
            PlannedOp::Upgrade(upgrade) => {
                let mut detail =
                    style::format_version_delta(&upgrade.from_version, &upgrade.to_version);
                if upgrade.is_gui {
                    detail.push_str(" [GUI]");
                }
                if upgrade.beta {
                    detail.push_str(" [beta]");
                }
                if upgrade.precracked {
                    detail.push_str(" [预破解]");
                }
                TransactionRow {
                    action: style::yellow_bold("升级"),
                    target: format_target(&upgrade.display_name, &upgrade.bundle_id),
                    detail,
                }
            }
            PlannedOp::Uninstall {
                bundle_id,
                display_name,
                plan,
            } => TransactionRow {
                action: style::red_bold("卸载"),
                target: format_target(display_name, bundle_id),
                detail: format!(
                    "{} 项可删，约 {}",
                    plan.deletable_indices().len(),
                    fmt_size(plan.total_deletable_bytes())
                ),
            },
            PlannedOp::CleanOrphans { plan } => TransactionRow {
                action: style::red_bold("清理"),
                target: "孤儿残留".to_owned(),
                detail: format!(
                    "{} 项可删，约 {}",
                    plan.deletable_indices().len(),
                    fmt_size(plan.total_deletable_bytes())
                ),
            },
            PlannedOp::Inject {
                bundle_id,
                display_name,
                restore,
            } => TransactionRow {
                action: if *restore {
                    style::cyan("还原")
                } else {
                    style::cyan("注入")
                },
                target: format_target(display_name, bundle_id),
                detail: if *restore {
                    "恢复原始备份".to_owned()
                } else {
                    "应用 Hayaku 注入".to_owned()
                },
            },
            PlannedOp::FailedPlan {
                action,
                target,
                message,
            } => TransactionRow {
                action: style::red_bold(action),
                target: style::sanitize_single_line(target),
                detail: format!("预扫描失败: {}", style::sanitize_single_line(message)),
            },
        })
        .collect()
}

fn explicit_package_ids(ops: &[PendingOp]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for op in ops {
        match op {
            PendingOp::Install { target, .. } => {
                ids.insert(target.to_ascii_lowercase());
            }
            PendingOp::Upgrade { bundle_id, .. } => {
                ids.insert(bundle_id.to_ascii_lowercase());
            }
            PendingOp::Uninstall { .. }
            | PendingOp::Inject { .. }
            | PendingOp::UpgradeAll { .. }
            | PendingOp::CleanOrphans => {}
        }
    }
    ids
}

async fn plan_operations(ops: &[PendingOp], channel: &str) -> Result<Vec<PlannedOp>> {
    let explicit_ids = explicit_package_ids(ops);
    let mut planned = Vec::new();
    let mut saw_upgrade_all = false;
    let mut saw_empty_upgrade_all = false;

    for op in ops {
        match op {
            PendingOp::UpgradeAll { beta } => {
                if saw_upgrade_all {
                    continue;
                }
                saw_upgrade_all = true;
                let expanded = expand_upgrade_all(channel, *beta, &explicit_ids).await?;
                if expanded.is_empty() {
                    saw_empty_upgrade_all = true;
                } else {
                    planned.extend(expanded);
                }
            }
            PendingOp::Uninstall {
                bundle_id,
                display_name,
            } => planned.push(plan_uninstall_op(bundle_id, display_name).await?),
            PendingOp::CleanOrphans => planned.push(plan_orphans_op().await?),
            PendingOp::Install {
                target,
                display_name,
                version,
                beta,
                precracked,
                language,
                inject_after,
            } => planned.push(PlannedOp::Install(PlannedInstall {
                target: target.clone(),
                display_name: display_name.clone(),
                version: version.clone(),
                beta: *beta,
                precracked: *precracked,
                language: language.clone(),
                inject_after: *inject_after,
            })),
            PendingOp::Upgrade {
                bundle_id,
                display_name,
                from_version,
                to_version,
                beta,
                precracked,
            } => planned.push(PlannedOp::Upgrade(PlannedUpgrade {
                bundle_id: bundle_id.clone(),
                display_name: display_name.clone(),
                from_version: from_version.clone(),
                to_version: to_version.clone(),
                beta: *beta,
                precracked: *precracked,
                is_gui: channel == DEFAULT_CHANNEL && bundle_id == GUI_BUNDLE_ID,
            })),
            PendingOp::Inject {
                bundle_id,
                display_name,
                restore,
            } => planned.push(PlannedOp::Inject {
                bundle_id: bundle_id.clone(),
                display_name: display_name.clone(),
                restore: *restore,
            }),
        }
    }

    if planned.is_empty() && saw_empty_upgrade_all {
        println!("没有可用更新");
    }

    Ok(planned)
}

async fn expand_upgrade_all(
    channel: &str,
    beta: bool,
    explicit_ids: &HashSet<String>,
) -> Result<Vec<PlannedOp>> {
    let pb = spinner("检查可用更新...");
    let local = task::spawn_blocking(catalog::load_local_index).await??;
    let result = catalog::check_outdated(channel, &[], beta, &local).await;
    pb.finish_and_clear();
    let expanded = result?
        .into_iter()
        .filter(|update| !explicit_ids.contains(&update.bundle_id.to_ascii_lowercase()))
        .map(|update| {
            PlannedOp::Upgrade(PlannedUpgrade {
                bundle_id: update.bundle_id,
                display_name: update.name,
                from_version: update.installed_version,
                to_version: update.latest_version,
                beta,
                precracked: false,
                is_gui: update.is_gui,
            })
        })
        .collect();

    Ok(expanded)
}

async fn plan_uninstall_op(bundle_id: &str, display_name: &str) -> Result<PlannedOp> {
    let pb = spinner(&format!(
        "扫描 {} ...",
        style::sanitize_single_line(display_name)
    ));
    let target = bundle_id.to_owned();
    let scanned =
        task::spawn_blocking(move || qiuchenly_uninstall::plan_uninstall(&target)).await?;
    pb.finish_and_clear();

    Ok(match scanned {
        Ok(plan) => PlannedOp::Uninstall {
            bundle_id: bundle_id.to_owned(),
            display_name: display_name.to_owned(),
            plan,
        },
        Err(error) => PlannedOp::FailedPlan {
            action: "卸载".to_owned(),
            target: format_target(display_name, bundle_id),
            message: error.to_string(),
        },
    })
}

async fn plan_orphans_op() -> Result<PlannedOp> {
    let pb = spinner("扫描孤儿残留...");
    let scanned = task::spawn_blocking(qiuchenly_uninstall::plan_orphans).await?;
    pb.finish_and_clear();

    Ok(match scanned {
        Ok(plan) => PlannedOp::CleanOrphans { plan },
        Err(error) => PlannedOp::FailedPlan {
            action: "清理".to_owned(),
            target: "孤儿残留".to_owned(),
            message: error.to_string(),
        },
    })
}

fn apply_scan_plan(label: &str, plan: &ScanPlan, yes: bool) -> Result<Option<String>> {
    println!("\n{}", style::heading(label));
    table::print_scan_plan(plan);
    let selected = select_scan_indices(plan, yes)?;
    if selected.is_empty() {
        println!("未选择任何项，跳过");
        return Ok(None);
    }
    match qiuchenly_uninstall::execute_plan(plan, &selected) {
        Ok(report) => {
            print_delete_report(&report);
            if let Err(error) = report.ensure_complete() {
                eprintln!("{error}");
                return Ok(Some(label.to_owned()));
            }
            Ok(None)
        }
        Err(error) => {
            eprintln!("{error:?}\n");
            Ok(Some(label.to_owned()))
        }
    }
}

async fn execute_install_op(
    install: &PlannedInstall,
    downloader: &Downloader,
    ctx: &ExecutionContext,
    failures: &mut Vec<String>,
) {
    let options = InstallOptions {
        destination: &ctx.appdir,
        language: install.language.as_deref(),
        keep: ctx.keep_download,
    };
    let result = packages::install(
        downloader,
        &install.target,
        install.version.as_deref(),
        install.beta,
        install.precracked,
        &ctx.channel,
        &options,
    )
    .await;
    match result {
        Ok(outcome) => {
            table::print_install_outcome(&outcome);
            if install.inject_after {
                let bundle_id = match &outcome {
                    InstallOutcome::Store { bundle_id, .. } => bundle_id.as_str(),
                    InstallOutcome::Adobe(_) => install.target.as_str(),
                };
                run_inject_action(bundle_id, bundle_id, false, failures);
            }
        }
        Err(error) => {
            eprintln!("{error:?}\n");
            failures.push(format!(
                "安装 {}",
                format_target(&install.display_name, &install.target)
            ));
        }
    }
}

async fn execute_upgrade_op(
    upgrade: &PlannedUpgrade,
    downloader: &Downloader,
    ctx: &ExecutionContext,
    failures: &mut Vec<String>,
) {
    let options = InstallOptions {
        destination: &ctx.appdir,
        language: None,
        keep: ctx.keep_download,
    };
    if upgrade.is_gui {
        match packages::upgrade_gui(downloader, &upgrade.from_version, &options).await {
            Ok(path) => println!(
                "安装完成: {}",
                style::sanitize_single_line(&path.display().to_string())
            ),
            Err(error) => {
                eprintln!("{error:?}\n");
                failures.push(format!(
                    "升级 {}",
                    format_target(&upgrade.display_name, &upgrade.bundle_id)
                ));
            }
        }
    } else {
        match packages::install(
            downloader,
            &upgrade.bundle_id,
            Some(&upgrade.to_version),
            upgrade.beta,
            upgrade.precracked,
            &ctx.channel,
            &options,
        )
        .await
        {
            Ok(outcome) => table::print_install_outcome(&outcome),
            Err(error) => {
                eprintln!("{error:?}\n");
                failures.push(format!(
                    "升级 {}",
                    format_target(&upgrade.display_name, &upgrade.bundle_id)
                ));
            }
        }
    }
}

fn run_inject_action(
    bundle_id: &str,
    display_name: &str,
    restore: bool,
    failures: &mut Vec<String>,
) {
    let result = if restore {
        qiuchenly_inject::restore_app(bundle_id)
            .map(|report| table::print_restore_report(bundle_id, &report))
    } else {
        qiuchenly_inject::inject_app(bundle_id)
            .map(|report| table::print_inject_report(bundle_id, &report))
    };
    if let Err(error) = result {
        let err = anyhow::Error::from(error);
        eprintln!("{err:?}\n");
        let verb = if restore { "还原" } else { "注入" };
        failures.push(format!("{verb} {}", format_target(display_name, bundle_id)));
    }
}

async fn execute_planned_op(
    op: PlannedOp,
    downloader: &Downloader,
    ctx: &ExecutionContext,
    failures: &mut Vec<String>,
) -> Result<()> {
    match op {
        PlannedOp::Install(install) => {
            execute_install_op(&install, downloader, ctx, failures).await;
        }
        PlannedOp::Upgrade(upgrade) => {
            execute_upgrade_op(&upgrade, downloader, ctx, failures).await;
        }
        PlannedOp::Uninstall {
            bundle_id,
            display_name,
            plan,
        } => {
            let label = format!("卸载 {}", format_target(&display_name, &bundle_id));
            if let Some(failed) = apply_scan_plan(&label, &plan, ctx.yes)? {
                failures.push(failed);
            }
        }
        PlannedOp::CleanOrphans { plan } => {
            if plan.deletable_indices().is_empty() {
                println!("没有可清理的孤儿残留");
                return Ok(());
            }
            if let Some(failed) = apply_scan_plan("清理孤儿残留", &plan, ctx.yes)? {
                failures.push(failed);
            }
        }
        PlannedOp::Inject {
            bundle_id,
            display_name,
            restore,
        } => {
            run_inject_action(&bundle_id, &display_name, restore, failures);
        }
        PlannedOp::FailedPlan { target, .. } => {
            failures.push(target);
        }
    }

    Ok(())
}

/// Expands, reviews, confirms, and sequentially executes a queued list of [`PendingOp`] items.
///
/// # Errors
///
/// Returns an error if pre-expansion fails, interactive confirmation fails, or any operation fails.
pub(crate) async fn execute_transaction(ops: &[PendingOp], ctx: &ExecutionContext) -> Result<()> {
    if ops.is_empty() {
        return Ok(());
    }
    let planned = plan_operations(ops, &ctx.channel).await?;
    if planned.is_empty() {
        return Ok(());
    }
    let rows = build_transaction_rows(&planned);
    table::print_transaction_table(&rows);
    if ctx.dry_run {
        println!("（dry-run，未执行更改）");
        return Ok(());
    }
    if !ctx.yes {
        let confirmed = Confirm::new()
            .with_prompt("是否应用以上更改？")
            .default(false)
            .interact()?;
        if !confirmed {
            println!("已取消");
            return Ok(());
        }
    }
    let downloader = Downloader::new(ctx.aria2c.clone());
    let mut failures = Vec::new();
    for op in planned {
        execute_planned_op(op, &downloader, ctx, &mut failures).await?;
    }
    if !failures.is_empty() {
        bail!(
            "以下 {} 项操作失败: {}",
            failures.len(),
            failures.join(", ")
        );
    }
    println!("{}", style::green_bold("全部操作已完成"));

    Ok(())
}
