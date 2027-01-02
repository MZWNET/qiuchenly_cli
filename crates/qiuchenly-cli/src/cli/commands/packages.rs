//! Handlers for package download and installation commands.

use anyhow::{Result, bail};
use qiuchenly_core::transfer::InstallOptions;
use qiuchenly_core::transfer::aria2::Downloader;

use super::super::args::{InstallArgs, OutputArgs};
use crate::console::{style, table};
use crate::service::packages;

pub(crate) async fn download(
    app: &str,
    version: Option<&str>,
    beta: bool,
    precracked: bool,
    url: bool,
    output: OutputArgs,
    channel: &str,
) -> Result<()> {
    let resolved = packages::resolve_download(app, version, beta, precracked, channel).await?;
    if url {
        println!("{}", style::sanitize_single_line(&resolved.url));
    } else {
        let downloader = Downloader::new(output.transfer.aria2c);
        let path = packages::download(&downloader, &resolved, output.output_dir.as_deref()).await?;
        println!(
            "下载完成: {}",
            style::sanitize_single_line(&path.display().to_string())
        );
    }

    Ok(())
}

pub(crate) async fn install(args: &InstallArgs, channel: &str) -> Result<()> {
    if args.precracked && args.language.is_some() {
        bail!("--language 仅适用于 Adobe 安装");
    }
    let downloader = Downloader::new(args.transfer.aria2c.clone());
    let outcome = packages::install(
        &downloader,
        &args.app,
        args.version.as_deref(),
        args.beta,
        args.precracked,
        channel,
        &InstallOptions {
            destination: &args.appdir,
            language: args.language.as_deref(),
            keep: args.keep_download,
        },
    )
    .await?;
    table::print_install_outcome(&outcome);

    Ok(())
}
