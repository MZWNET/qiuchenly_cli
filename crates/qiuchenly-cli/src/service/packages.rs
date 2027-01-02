//! Download resolution and installation orchestration across store, Adobe, and GUI updates.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use qiuchenly_adobe::AdobeInstallOutcome;
use qiuchenly_core::config::{self, DEFAULT_CHANNEL};
use qiuchenly_core::macos::archive;
use qiuchenly_core::transfer::aria2::Downloader;
use qiuchenly_core::transfer::{InstallOptions, checksum};
use qiuchenly_store::client::Client;
use qiuchenly_store::{catalog, precracked};

/// Resolved direct download target and metadata.
pub(crate) struct ResolvedDownload {
    bundle_id: String,
    pub(crate) url: String,
    file_name: Option<String>,
}

/// Outcome returned after installing a store package or an Adobe product.
#[derive(Debug, Clone)]
pub(crate) enum InstallOutcome {
    /// Store or GUI archive installed at `installed_path`.
    Store {
        /// Resolved macOS bundle identifier of the installed app.
        bundle_id: String,
        /// Destination path of the installed `.app` bundle.
        installed_path: PathBuf,
    },
    /// Adobe Creative Cloud installation outcome carrying warnings and optional staging path.
    Adobe(AdobeInstallOutcome),
}

/// Resolves `app` to a store official or precracked download URL.
///
/// # Errors
///
/// Returns an error if creating the store client, resolving the bundle ID or release, or fetching
/// the download URL fails.
pub(crate) async fn resolve_download(
    app: &str,
    version: Option<&str>,
    beta: bool,
    is_precracked: bool,
    channel: &str,
) -> Result<ResolvedDownload> {
    let client = if is_precracked {
        Client::authenticated_channel(channel)?
    } else {
        Client::from_channel(channel)?
    };
    if is_precracked {
        let (bundle_id, download) =
            precracked::resolve_download(&client, app, version, beta).await?;
        Ok(ResolvedDownload {
            bundle_id,
            url: download.download_url,
            file_name: download.file_name,
        })
    } else {
        let (bundle_id, version) = catalog::resolve_version(&client, app, version, beta).await?;
        Ok(ResolvedDownload {
            bundle_id,
            url: version.url,
            file_name: None,
        })
    }
}

/// Downloads `resolved` into `output_dir` or the configured default download directory.
///
/// # Errors
///
/// Returns an error if reading configuration, creating the directory, or running `aria2c` fails.
pub(crate) async fn download(
    downloader: &Downloader,
    resolved: &ResolvedDownload,
    output_dir: Option<&Path>,
) -> Result<PathBuf> {
    let dir = match output_dir {
        Some(dir) => dir.to_path_buf(),
        None => config::download_dir(&config::load()?),
    };
    fs::create_dir_all(&dir).with_context(|| format!("创建下载目录 {}", dir.display()))?;
    downloader
        .download(&resolved.url, &dir, resolved.file_name.as_deref())
        .await
        .map_err(Into::into)
}

/// Resolves, downloads, and installs `app` from the store catalog or Adobe backend.
///
/// # Errors
///
/// Returns an error if resolution fails in both backends, `--language` is passed for a non-Adobe
/// package, downloading fails, archive installation fails, or cleanup fails when `options.keep` is
/// `false`.
pub(crate) async fn install(
    downloader: &Downloader,
    app: &str,
    version: Option<&str>,
    beta: bool,
    is_precracked: bool,
    channel: &str,
    options: &InstallOptions<'_>,
) -> Result<InstallOutcome> {
    let resolved = match resolve_download(app, version, beta, is_precracked, channel).await {
        Ok(resolved) => {
            if options.language.is_some() {
                bail!("--language 仅适用于 Adobe 安装");
            }

            resolved
        }
        Err(err) if !is_precracked => {
            return match qiuchenly_adobe::install(downloader, app, version, beta, options).await {
                Ok(Some(outcome)) => Ok(InstallOutcome::Adobe(outcome)),
                Ok(None) => Err(err),
                Err(adobe_err) => Err(anyhow::Error::from(adobe_err).context(err)),
            };
        }
        Err(err) => return Err(err),
    };
    let archive_path = download(downloader, &resolved, None).await?;
    let installed_path = install_downloaded(
        &archive_path,
        options.destination,
        &resolved.bundle_id,
        options.keep,
    )?;

    Ok(InstallOutcome::Store {
        bundle_id: resolved.bundle_id,
        installed_path,
    })
}

/// Downloads, verifies, and installs the latest `QiuChenAppStore` GUI update package.
///
/// # Errors
///
/// Returns an error if the update check reports no available package, downloading or SHA256
/// verification fails, archive installation fails, or deleting the downloaded archive fails.
pub(crate) async fn upgrade_gui(
    downloader: &Downloader,
    installed_version: &str,
    options: &InstallOptions<'_>,
) -> Result<PathBuf> {
    let client = Client::from_channel(DEFAULT_CHANNEL)?;
    let update = client.check_gui_update(installed_version).await?;
    let package = update
        .latest_package
        .context("GUI 更新响应缺少 latestPackage")?;
    let download = client
        .download_gui_update(installed_version, &package)
        .await?;
    let dir = config::download_dir(&config::load()?);
    fs::create_dir_all(&dir).with_context(|| format!("创建下载目录 {}", dir.display()))?;
    let archive_path = downloader
        .download(&download.download_url, &dir, download.file_name.as_deref())
        .await?;
    checksum::verify_sha256(&archive_path, &download.sha256, "GUI 更新包")?;

    install_downloaded(
        &archive_path,
        options.destination,
        super::catalog::GUI_BUNDLE_ID,
        options.keep,
    )
}

fn install_downloaded(
    archive_path: &Path,
    destination: &Path,
    bundle_id: &str,
    keep: bool,
) -> Result<PathBuf> {
    let installed = archive::install(archive_path, destination, bundle_id)?;
    if !keep {
        fs::remove_file(archive_path)
            .with_context(|| format!("安装成功，但删除下载文件 {} 失败", archive_path.display()))?;
    }

    Ok(installed)
}
