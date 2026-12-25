//! Command-line argument parsing and subcommand dispatch.

mod args;
mod commands;

use std::path::PathBuf;
use std::process;

use anyhow::Result;
use qiuchenly_uninstall::rules;

pub(crate) use self::args::Cli;
use self::args::{ChannelAction, Command, RulesAction};
use self::commands::{account, catalog, channel, packages};

impl Cli {
    pub(crate) async fn run(self) -> Result<()> {
        match self.command {
            Command::Search {
                query,
                page,
                channel,
            } => catalog::search(&query, page, &channel.channel).await,
            Command::Categories {
                key,
                query,
                page,
                channel,
            } => {
                catalog::categories(key.as_deref(), query.as_deref(), page, &channel.channel).await
            }
            Command::Info {
                app,
                versions,
                channel,
            } => catalog::info(&app, versions, &channel.channel).await,
            Command::List { all, channel } => catalog::list(all, &channel.channel).await,
            Command::Outdated {
                apps,
                beta,
                channel,
            } => catalog::outdated(&apps, beta, &channel.channel).await,
            Command::Popular { channel } => catalog::popular(&channel.channel).await,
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
                    &channel.channel,
                )
                .await
            }
            Command::Install(args) => packages::install(&args).await,
            Command::Uninstall { target, selection } => {
                qiuchenly_uninstall::uninstall_app(&target, selection.yes, selection.dry_run)
                    .map_err(Into::into)
            }
            Command::Cleanup {
                bundle_id,
                selection,
            } => bundle_id
                .as_deref()
                .map_or_else(
                    || qiuchenly_uninstall::scan_orphans(selection.yes, selection.dry_run),
                    |bundle_id| {
                        qiuchenly_uninstall::leftovers(bundle_id, selection.yes, selection.dry_run)
                    },
                )
                .map_err(Into::into),
            Command::History { offset, limit } => {
                qiuchenly_uninstall::show_history(offset, limit).map_err(Into::into)
            }
            Command::Login {
                username,
                password_stdin,
            } => account::login(&username, password_stdin).await,
            Command::Whoami => account::whoami().await,
            Command::Logout => account::logout(),
            Command::Channel { action } => match action {
                ChannelAction::List => channel::list(),
                ChannelAction::Add { name, base_url } => channel::add(&name, &base_url),
                ChannelAction::Remove { name } => channel::remove(&name),
            },
            Command::Rules { action } => match action {
                RulesAction::Show => rules::show().map_err(Into::into),
                RulesAction::Sync => rules::sync().await.map_err(Into::into),
                RulesAction::Reset => rules::reset().map_err(Into::into),
            },
            Command::Inject {
                app,
                restore,
                list,
                update,
                transfer,
            } => run_inject(&app, restore, list, update, transfer.aria2c).await,
        }
    }
}

async fn run_inject(
    apps: &[String],
    restore: bool,
    list: bool,
    update: bool,
    aria2c: PathBuf,
) -> Result<()> {
    if update {
        return qiuchenly_inject::update(aria2c).await.map_err(Into::into);
    }
    if list {
        return qiuchenly_inject::list().map_err(Into::into);
    }

    let mut failed = Vec::new();
    for bundle_id in apps {
        let result = if restore {
            qiuchenly_inject::restore_app(bundle_id)
        } else {
            qiuchenly_inject::inject_app(bundle_id)
        };
        if let Err(error) = result {
            // Format through anyhow to render the localized Display message and source chain
            // rather than the derived enum Debug representation.
            eprintln!("{:?}\n", anyhow::Error::from(error));
            failed.push(bundle_id.as_str());
        }
    }
    if !failed.is_empty() {
        eprintln!("失败 {} 个: {}", failed.len(), failed.join(", "));
        process::exit(1);
    }
    Ok(())
}
