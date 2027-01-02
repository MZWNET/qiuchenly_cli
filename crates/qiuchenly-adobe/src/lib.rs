//! Adobe Creative Cloud catalog resolution, package download, and installation.

mod application;
mod catalog;
mod condition;
mod database;
mod download;
pub mod error;
mod installer;
mod model;
mod pimx;
mod response;
mod system;

use std::fs;
use std::path::PathBuf;

pub use error::{AdobeError, Result};
use qiuchenly_core::config;
use qiuchenly_core::transfer::InstallOptions;
use qiuchenly_core::transfer::aria2::Downloader;

/// Summary of a resolved Adobe product prior to download and installation.
#[derive(Debug, Clone)]
pub struct AdobeProductSummary {
    /// Adobe SAP code (for example, `"PHSP"`).
    pub sap_code: String,
    /// Product display name from the Adobe catalog.
    pub name: String,
    /// Resolved product version string.
    pub version: String,
    /// Number of dependency products installed before the main product.
    pub dependency_count: usize,
}

/// Outcome returned by [`install`].
#[derive(Debug, Clone)]
pub struct AdobeInstallOutcome {
    /// Filesystem path of the installed main `.app` bundle.
    pub installed_path: PathBuf,
    /// Retained staging directory when [`InstallOptions::keep`] is `true`.
    pub kept_staging_dir: Option<PathBuf>,
    /// Non-fatal warnings recorded during asset deployment or database registration.
    pub warnings: Vec<String>,
}

/// Resolves catalog metadata for `app` without downloading or installing packages.
///
/// Returns `Ok(None)` when no product in the Adobe catalog matches `app`.
///
/// # Errors
///
/// Returns an error if querying or parsing Adobe catalogs fails, or if dependency resolution
/// fails.
///
/// # Panics
///
/// Panics if catalog resolution returns an empty product list, which violates its internal
/// invariant.
pub async fn resolve_summary(
    app: &str,
    version: Option<&str>,
    beta: bool,
) -> Result<Option<AdobeProductSummary>> {
    let Some(products) = catalog::resolve_products(app, version, beta).await? else {
        return Ok(None);
    };

    let main = products
        .last()
        .expect("resolve_products returns a non-empty product list");
    Ok(Some(AdobeProductSummary {
        sap_code: main.sap_code.clone(),
        name: main.display_name.clone(),
        version: main.version.clone(),
        dependency_count: products.len().saturating_sub(1),
    }))
}

/// Resolves, downloads, and installs an Adobe product and its dependencies.
///
/// Returns `Ok(None)` when no product in the Adobe catalog matches `app`.
///
/// # Errors
///
/// Returns an error if catalog resolution fails, staging directories cannot be created, package
/// download or verification fails, or installation fails.
///
/// # Panics
///
/// Panics if catalog resolution returns an empty product list, which violates its internal
/// invariant.
pub async fn install(
    downloader: &Downloader,
    app: &str,
    version: Option<&str>,
    beta: bool,
    options: &InstallOptions<'_>,
) -> Result<Option<AdobeInstallOutcome>> {
    let Some(products) = catalog::resolve_products(app, version, beta).await? else {
        return Ok(None);
    };

    let main = products
        .last()
        .expect("resolve_products returns a non-empty product list");
    model::validate_path_segment(&main.sap_code, "SAPCode")?;
    model::validate_path_segment(&main.version, "版本号")?;
    let staging_root = config::download_dir(&config::load()?).join("Adobe");
    let sap_dir = staging_root.join(&main.sap_code);
    fs::create_dir_all(&sap_dir)
        .map_err(|error| AdobeError::io(format!("创建目录 {}", sap_dir.display()), error))?;
    let staging = tempfile::Builder::new()
        .prefix(&format!("{}-", main.version))
        .tempdir_in(&sap_dir)
        .map_err(|error| AdobeError::io(format!("创建暂存目录 {}", sap_dir.display()), error))?;

    let language = options.language.unwrap_or("en_US");
    let mut downloaded_products = Vec::with_capacity(products.len());
    for product in &products {
        downloaded_products
            .push(download::download_product(downloader, product, staging.path(), language).await?);
    }

    let (installed_path, warnings) =
        installer::install_products(&downloaded_products, options.destination, language)?;

    let kept_staging_dir = options.keep.then(|| staging.keep());

    Ok(Some(AdobeInstallOutcome {
        installed_path,
        kept_staging_dir,
        warnings,
    }))
}
