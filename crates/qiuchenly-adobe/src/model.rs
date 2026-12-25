//! Shared internal data models for Adobe catalog entries and downloaded packages.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::{AdobeError, Result};

#[derive(Debug, Clone)]
pub(crate) struct Product {
    pub(crate) sap_code: String,
    pub(crate) display_name: String,
    pub(crate) version: String,
    pub(crate) base_version: String,
    pub(crate) platform: String,
    pub(crate) build_guid: String,
    pub(crate) manifest_url: Option<String>,
    pub(crate) cdn: String,
    pub(crate) dependencies: Vec<Dependency>,
}

#[derive(Debug, Clone)]
pub(crate) struct Dependency {
    pub(crate) sap_code: String,
    pub(crate) base_version: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Application {
    pub(crate) sap_code: String,
    pub(crate) name: String,
    pub(crate) family_name: Option<String>,
    pub(crate) product_version: String,
    pub(crate) base_version: String,
    pub(crate) platform: String,
    pub(crate) install_dir: String,
    pub(crate) app_launch: String,
    pub(crate) supported_languages: Vec<String>,
    pub(crate) cdn: String,
    pub(crate) packages: Vec<Package>,
    pub(crate) deferred_packages: BTreeSet<String>,
    pub(crate) is_dmg: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Package {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) full_name: String,
    pub(crate) path: String,
    pub(crate) condition: Option<String>,
    pub(crate) download_size: Option<u64>,
    pub(crate) sha256: Option<String>,
    pub(crate) install_sequence: u64,
    pub(crate) alias_name: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct DownloadedPackage {
    pub(crate) package: Package,
    pub(crate) path: PathBuf,
}

#[derive(Debug, Clone)]
pub(crate) struct DownloadedProduct {
    pub(crate) application: Application,
    pub(crate) directory: PathBuf,
    pub(crate) packages: Vec<DownloadedPackage>,
}

pub(crate) fn validate_path_segment(value: &str, label: &str) -> Result<()> {
    let mut components = Path::new(value).components();
    if !matches!(components.next(), Some(Component::Normal(part)) if part == value)
        || components.next().is_some()
    {
        return Err(AdobeError::InvalidData(format!("无效的 {label}: {value}")));
    }
    Ok(())
}

pub(crate) fn architecture(platform: &str) -> &'static str {
    match platform {
        "macarm64" => "arm64",
        p if p.starts_with("osx10") => "x64",
        _ if cfg!(target_arch = "aarch64") => "arm64",
        _ => "x64",
    }
}

pub(crate) const fn platform_preference() -> &'static [&'static str] {
    if cfg!(target_arch = "aarch64") {
        &["macarm64", "macuniversal", "osx10-64", "osx10"]
    } else {
        &["macuniversal", "osx10-64", "osx10"]
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    pub(crate) fn application(sap_code: &str, name: &str) -> Application {
        Application {
            sap_code: sap_code.to_owned(),
            name: name.to_owned(),
            family_name: None,
            product_version: "1.0.0.1".to_owned(),
            base_version: "1.0".to_owned(),
            platform: "macuniversal".to_owned(),
            install_dir: "[AdobeProgramFiles]/Test".to_owned(),
            app_launch: String::new(),
            supported_languages: Vec::new(),
            cdn: "https://cdn.example.com".to_owned(),
            packages: Vec::new(),
            deferred_packages: BTreeSet::new(),
            is_dmg: false,
        }
    }

    pub(crate) fn package(name: &str, sequence: u64, condition: Option<&str>) -> Package {
        Package {
            name: name.to_owned(),
            version: "1.0".to_owned(),
            full_name: format!("{name}.zip"),
            path: format!("/AdobeProducts/{name}.zip"),
            condition: condition.map(str::to_owned),
            download_size: None,
            sha256: None,
            install_sequence: sequence,
            alias_name: None,
        }
    }
}
