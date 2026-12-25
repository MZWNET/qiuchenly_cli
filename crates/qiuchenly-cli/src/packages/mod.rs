//! Download resolution and installation orchestration across store and Adobe backends.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use qiuchenly_core::config;
use qiuchenly_core::macos::archive;
use qiuchenly_core::transfer::InstallOptions;
use qiuchenly_core::transfer::aria2::Downloader;
use qiuchenly_store::client::Client;
use qiuchenly_store::{catalog, precracked};

pub(crate) struct ResolvedDownload {
    bundle_id: String,
    pub(crate) url: String,
    file_name: Option<String>,
}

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

pub(crate) async fn install(
    downloader: &Downloader,
    app: &str,
    version: Option<&str>,
    beta: bool,
    is_precracked: bool,
    channel: &str,
    options: &InstallOptions<'_>,
) -> Result<PathBuf> {
    let resolved = match resolve_download(app, version, beta, is_precracked, channel).await {
        Ok(resolved) => {
            if options.language.is_some() {
                bail!("--language 仅适用于 Adobe 安装");
            }

            resolved
        }
        Err(err) if !is_precracked => {
            return match qiuchenly_adobe::install(downloader, app, version, beta, options).await {
                Ok(Some(path)) => Ok(path),
                Ok(None) => Err(err),
                Err(adobe_err) => Err(anyhow::Error::from(adobe_err).context(err)),
            };
        }
        Err(err) => return Err(err),
    };
    let archive_path = download(downloader, &resolved, None).await?;

    install_downloaded(
        &archive_path,
        options.destination,
        &resolved.bundle_id,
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
