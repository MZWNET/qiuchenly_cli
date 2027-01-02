//! Command-line argument parsing and subcommand dispatch.

mod args;
mod commands;

use std::io::{self, IsTerminal};
use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::CommandFactory;
use qiuchenly_core::macos::apps;
use qiuchenly_core::transfer::aria2::Downloader;
use qiuchenly_uninstall::{history, rules};

pub(crate) use self::args::Cli;
use self::args::{ChannelAction, Command, RulesAction, TuiArgs};
use self::commands::{account, catalog, channel, packages};
use crate::console::{runner, style, table};
use crate::service::account as account_service;
use crate::service::transaction::ExecutionContext;
use crate::tui;

impl Cli {
    /// Parses color settings and executes the selected subcommand or interactive TUI.
    ///
    /// # Errors
    ///
    /// Returns an error if channel resolution, TUI startup, subcommand execution, or transaction
    /// application fails.
    pub(crate) async fn run(self) -> Result<()> {
        style::init_color(self.color.into());

        let Some(command) = self.command else {
            if io::stdin().is_terminal() && io::stdout().is_terminal() {
                let ctx = default_context(None)?;
                return run_tui(ctx).await;
            }
            Self::command().print_help()?;
            return Ok(());
        };

        dispatch(command).await
    }
}

async fn dispatch(command: Command) -> Result<()> {
    match command {
        Command::Tui(args) => {
            if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
                bail!("TUI 模式需要在交互式终端中运行");
            }
            run_tui(context_from_tui_args(args)?).await
        }
        Command::Search {
            query,
            page,
            channel,
        } => catalog::search(&query, page, &resolve_channel(&channel)?).await,
        Command::Categories {
            key,
            query,
            page,
            channel,
        } => {
            catalog::categories(
                key.as_deref(),
                query.as_deref(),
                page,
                &resolve_channel(&channel)?,
            )
            .await
        }
        Command::Info {
            app,
            versions,
            channel,
        } => catalog::info(&app, versions, &resolve_channel(&channel)?).await,
        Command::List { all, channel } => catalog::list(all, &resolve_channel(&channel)?).await,
        Command::Outdated {
            apps,
            beta,
            channel,
        } => catalog::outdated(&apps, beta, &resolve_channel(&channel)?).await,
        Command::Popular { channel } => catalog::popular(&resolve_channel(&channel)?).await,
        Command::Download {
            app,
            version,
            beta,
            precracked,
            url,
            output,
            channel,
        } => {
            packages::download(
                &app,
                version.as_deref(),
                beta,
                precracked,
                url,
                output,
                &resolve_channel(&channel)?,
            )
            .await
        }
        Command::Install(args) => packages::install(&args, &resolve_channel(&args.channel)?).await,
        Command::Uninstall { target, selection } => {
            run_uninstall(&target, selection.yes, selection.dry_run)
        }
        Command::Cleanup {
            bundle_id,
            selection,
        } => run_cleanup(bundle_id.as_deref(), selection.yes, selection.dry_run),
        Command::History { offset, limit } => run_history(offset, limit),
        Command::Login {
            username,
            password_stdin,
        } => account::login(&username, password_stdin).await,
        Command::Whoami => account::whoami().await,
        Command::Logout => account::logout(),
        Command::Channel { action } => run_channel(action),
        Command::Rules { action } => run_rules(action).await,
        Command::Inject {
            app,
            restore,
            list,
            update,
            transfer,
        } => run_inject(&app, restore, list, update, transfer.aria2c).await,
    }
}

fn run_history(offset: u64, limit: u64) -> Result<()> {
    let entries = history::list(
        usize::try_from(offset).unwrap_or(usize::MAX),
        usize::try_from(limit).unwrap_or(usize::MAX),
    )?;
    table::print_history(&entries);
    Ok(())
}

fn run_uninstall(target: &str, yes: bool, dry_run: bool) -> Result<()> {
    let plan = qiuchenly_uninstall::plan_uninstall(target)?;
    runner::run_scan_plan(&plan, yes, dry_run)
}

fn run_cleanup(bundle_id: Option<&str>, yes: bool, dry_run: bool) -> Result<()> {
    let plan = bundle_id.map_or_else(
        qiuchenly_uninstall::plan_orphans,
        qiuchenly_uninstall::plan_leftovers,
    )?;
    runner::run_scan_plan(&plan, yes, dry_run)
}

fn resolve_channel(args: &args::ChannelArgs) -> Result<String> {
    account_service::active_channel(args.channel.as_deref())
}

fn run_channel(action: ChannelAction) -> Result<()> {
    match action {
        ChannelAction::List => channel::list(),
        ChannelAction::Add { name, base_url } => channel::add(&name, &base_url),
        ChannelAction::Remove { name } => channel::remove(&name),
        ChannelAction::Use { name } => channel::use_channel(&name),
    }
}

async fn run_rules(action: RulesAction) -> Result<()> {
    match action {
        RulesAction::Show => {
            let summary = rules::inspect(8)?;
            table::print_rules_summary(&summary);
        }
        RulesAction::Sync => {
            let outcome = rules::sync().await?;
            table::print_rules_sync(&outcome);
        }
        RulesAction::Reset => {
            rules::reset()?;
            println!("已恢复内置卸载规则");
        }
    }
    Ok(())
}

fn default_context(channel_override: Option<&str>) -> Result<ExecutionContext> {
    Ok(ExecutionContext {
        channel: account_service::active_channel(channel_override)?,
        appdir: PathBuf::from("/Applications"),
        aria2c: PathBuf::from("aria2c"),
        keep_download: false,
        yes: false,
        dry_run: false,
    })
}

fn context_from_tui_args(args: TuiArgs) -> Result<ExecutionContext> {
    Ok(ExecutionContext {
        channel: account_service::active_channel(args.channel.channel.as_deref())?,
        appdir: args.appdir,
        aria2c: args.transfer.aria2c,
        keep_download: args.keep_download,
        yes: args.yes,
        dry_run: args.dry_run,
    })
}

async fn run_tui(ctx: ExecutionContext) -> Result<()> {
    let Some(ops) = tui::run(ctx.clone()).await? else {
        return Ok(());
    };
    runner::execute_transaction(&ops, &ctx).await
}

async fn run_inject(
    apps_to_patch: &[String],
    restore: bool,
    list: bool,
    update: bool,
    aria2c: PathBuf,
) -> Result<()> {
    if update {
        let downloader = Downloader::new(aria2c);
        let outcome = qiuchenly_inject::update(&downloader).await?;
        table::print_inject_update(&outcome);
        return Ok(());
    }
    if list {
        let installed = apps::scan_installed_apps()?;
        let supported = qiuchenly_inject::list_supported(&installed)?;
        table::print_inject_list(&supported);
        return Ok(());
    }

    let mut failed = Vec::new();
    for bundle_id in apps_to_patch {
        let result = if restore {
            qiuchenly_inject::restore_app(bundle_id)
                .map(|report| table::print_restore_report(bundle_id, &report))
        } else {
            qiuchenly_inject::inject_app(bundle_id)
                .map(|report| table::print_inject_report(bundle_id, &report))
        };
        if let Err(error) = result {
            // Format through anyhow to render the localized Display message and source chain
            // rather than the derived enum Debug representation.
            eprintln!("{:?}\n", anyhow::Error::from(error));
            failed.push(bundle_id.as_str());
        }
    }
    if !failed.is_empty() {
        bail!("失败 {} 个: {}", failed.len(), failed.join(", "));
    }

    Ok(())
}
