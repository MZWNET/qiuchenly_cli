//! Precracked package listing, architecture selection, and download URL resolution.

use std::borrow::Cow;
use std::env;

use serde::Deserialize;

use crate::catalog::{self, AppVersion, Release};
use crate::client::{self, Client};
use crate::{Result, StoreError};

/// Precracked release entry returned by `/uploadManage/getBindByBundleId/{bundleId}`.
#[derive(Debug, Deserialize)]
pub struct PreCrackedBind {
    /// Short display version string.
    pub version: String,
    /// Full version or build identifier string when supplied by the backend.
    #[serde(rename = "fullVersion", default)]
    pub full_version: String,
    /// Whether the backend flags this bind as beta.
    #[serde(default)]
    pub beta: bool,
    /// Installable packages attached to this release.
    #[serde(default)]
    pub packages: Vec<PreCrackedPackage>,
}

/// Individual architecture package inside a [`PreCrackedBind`].
#[derive(Debug, Deserialize)]
pub struct PreCrackedPackage {
    /// Backend file identifier required when requesting a download URL.
    #[serde(rename = "fileId")]
    pub file_id: String,
    /// Target architecture (for example, `arm64`, `x86_64`, or `universal`).
    #[serde(default)]
    pub architecture: Option<String>,
    /// Optional fallback file name supplied on the bind entry.
    #[serde(default)]
    pub name: Option<String>,
    /// Package availability classification (`unavailable` entries are skipped).
    #[serde(default)]
    pub kind: String,
}

/// Download metadata returned by `/uploadManage/downloadPreCrackedPackage/{bundleId}/{version}`.
#[derive(Debug, Deserialize)]
pub struct PreCrackedDownload {
    /// Direct download URL for the selected package.
    #[serde(rename = "downloadUrl")]
    pub download_url: String,
    /// File identifier echoed back by the backend for consistency checks.
    #[serde(rename = "fileId")]
    pub file_id: String,
    /// Returned asset kind (expected to be `"package"`).
    pub kind: String,
    /// Optional percent-encoded file name decoded before returning from [`resolve_download`].
    #[serde(rename = "fileName", default)]
    pub file_name: Option<String>,
}

impl Release for PreCrackedBind {
    fn version(&self) -> &str {
        &self.version
    }

    fn full_version(&self) -> &str {
        &self.full_version
    }

    fn beta(&self) -> bool {
        self.beta
    }
}

impl Client {
    /// Lists precracked release binds for `bundle_id`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn precracked_binds(&self, bundle_id: &str) -> Result<Vec<PreCrackedBind>> {
        self.get(
            &format!(
                "/uploadManage/getBindByBundleId/{}",
                client::encode_segment(bundle_id)
            ),
            &[],
        )
        .await
    }

    /// Requests a download URL for a specific `package` belonging to `bind`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn precracked_download(
        &self,
        bundle_id: &str,
        bind: &PreCrackedBind,
        package: &PreCrackedPackage,
    ) -> Result<PreCrackedDownload> {
        self.post(
            &format!(
                "/uploadManage/downloadPreCrackedPackage/{}/{}",
                client::encode_segment(bundle_id),
                client::encode_segment(&bind.version)
            ),
            &serde_json::json!({
                "fullVersion": bind.full_version,
                "beta": bind.beta,
                "fileId": package.file_id,
            }),
        )
        .await
    }
}

fn local_architecture() -> &'static str {
    match env::consts::ARCH {
        "aarch64" => "arm64",
        arch => arch,
    }
}

fn select_package<'a>(
    packages: &'a [PreCrackedPackage],
    arch: &str,
) -> Option<&'a PreCrackedPackage> {
    packages
        .iter()
        .filter(|package| package.kind != "unavailable")
        .find(|package| package.architecture.as_deref() == Some(arch))
        .or_else(|| {
            packages
                .iter()
                .filter(|package| package.kind != "unavailable")
                .find(|package| package.architecture.as_deref() == Some("universal"))
        })
        .or_else(|| {
            let mut usable = packages
                .iter()
                .filter(|package| package.kind != "unavailable");
            let first = usable.next()?;
            usable.next().is_none().then_some(first)
        })
}

fn decode_file_name(name: &str) -> String {
    percent_encoding::percent_decode_str(name)
        .decode_utf8()
        .map_or_else(|_| name.to_owned(), Cow::into_owned)
}

// Server `bind.beta` can be mislabeled (for example, `27.1.0-58756` is actually beta), so default
// stable selection cross-checks against the official version list.
fn effective_beta(bind: &PreCrackedBind, official: &[AppVersion]) -> bool {
    if bind.beta {
        return true;
    }
    if !bind.full_version.is_empty()
        && let Some(matched) = official
            .iter()
            .find(|version| version.full_version == bind.full_version)
    {
        return matched.beta;
    }
    !official
        .iter()
        .any(|version| !version.beta && version.version == bind.version)
}

/// Resolves `app`, chooses a matching precracked release and package, and requests its download.
///
/// # Errors
///
/// Returns an error if bundle ID resolution, bind lookup, official-version cross-checking, or the
/// download request fails, if no matching release or architecture package exists, or if the
/// backend response does not match the selected package.
pub async fn resolve_download(
    client: &Client,
    app: &str,
    version: Option<&str>,
    beta: bool,
) -> Result<(String, PreCrackedDownload)> {
    let bundle_id = catalog::resolve_bundle_id(client, app).await?;
    let binds = client.precracked_binds(&bundle_id).await?;
    let bind = if version.is_none() && !beta {
        if binds.is_empty() {
            return Err(StoreError::NoPreCrackedVersions { bundle_id });
        }
        let official = client.app_versions(&bundle_id).await?;
        binds
            .iter()
            .find(|bind| !effective_beta(bind, &official))
            .ok_or_else(|| StoreError::NoStablePreCrackedVersion {
                bundle_id: bundle_id.clone(),
            })?
    } else {
        catalog::select_release(&binds, version, beta).ok_or_else(|| {
            version.map_or_else(
                || StoreError::NoPreCrackedVersions {
                    bundle_id: bundle_id.clone(),
                },
                |version| StoreError::PreCrackedVersionNotFound {
                    bundle_id: bundle_id.clone(),
                    version: version.to_owned(),
                },
            )
        })?
    };
    let package = select_package(&bind.packages, local_architecture())
        .ok_or(StoreError::NoMatchingPreCrackedPackage)?;
    let download = client
        .precracked_download(&bundle_id, bind, package)
        .await?;
    if download.file_id != package.file_id || download.kind != "package" {
        return Err(StoreError::PreCrackedResponseMismatch);
    }

    Ok((
        bundle_id,
        PreCrackedDownload {
            file_name: download
                .file_name
                .as_deref()
                .or(package.name.as_deref())
                .map(decode_file_name),
            ..download
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(file_id: &str, architecture: Option<&str>, kind: &str) -> PreCrackedPackage {
        PreCrackedPackage {
            file_id: file_id.into(),
            architecture: architecture.map(str::to_owned),
            name: None,
            kind: kind.into(),
        }
    }

    #[test]
    fn package_selection_prefers_native_architecture_then_universal() {
        let packages = vec![
            package("x86", Some("x86_64"), "installer"),
            package("uni", Some("universal"), "installer"),
            package("arm", Some("arm64"), "installer"),
        ];
        assert_eq!(select_package(&packages, "arm64").unwrap().file_id, "arm");
        assert_eq!(select_package(&packages, "x86_64").unwrap().file_id, "x86");

        let universal_only = vec![package("uni", Some("universal"), "installer")];
        assert_eq!(
            select_package(&universal_only, "arm64").unwrap().file_id,
            "uni"
        );

        let single = vec![package("only", Some("x86_64"), "installer")];
        assert_eq!(select_package(&single, "arm64").unwrap().file_id, "only");

        let mixed = vec![
            package("x86", Some("x86_64"), "installer"),
            package("x86-new", Some("x86_64"), "installer"),
        ];
        assert!(select_package(&mixed, "arm64").is_none());
    }

    #[test]
    fn unavailable_packages_are_never_selected() {
        let packages = vec![
            package("bad", Some("arm64"), "unavailable"),
            package("installer", Some("arm64"), "installer"),
        ];
        assert_eq!(
            select_package(&packages, "arm64").unwrap().file_id,
            "installer"
        );
        assert!(select_package(&[package("bad", Some("arm64"), "unavailable")], "arm64").is_none());
    }

    #[test]
    fn download_response_fields_map_and_file_name_decodes() {
        let download: PreCrackedDownload = serde_json::from_str(
            r#"{"downloadUrl":"https://x/dmg","fileId":"f1","kind":"package","fileName":"Parallels%20Desktop%2027.1.0%20%E7%9B%B4%E8%A3%85%E7%A0%B4%E8%A7%A3%E7%89%88.dmg"}"#,
        )
        .unwrap();
        assert_eq!(download.download_url, "https://x/dmg");
        assert_eq!(download.file_id, "f1");
        assert_eq!(download.kind, "package");
        assert_eq!(
            download
                .file_name
                .as_deref()
                .map(decode_file_name)
                .as_deref(),
            Some("Parallels Desktop 27.1.0 直装破解版.dmg")
        );

        let plain: PreCrackedDownload = serde_json::from_str(
            r#"{"downloadUrl":"https://x/dmg","fileId":"f1","kind":"package"}"#,
        )
        .unwrap();
        assert!(plain.file_name.is_none());
    }

    #[test]
    fn beta_binds_follow_shared_release_selection() {
        let bind = |version: &str, beta: bool| PreCrackedBind {
            version: version.into(),
            full_version: format!("{version}.0"),
            beta,
            packages: vec![],
        };
        let binds = vec![bind("2.0", true), bind("1.0", false)];
        assert_eq!(
            catalog::select_release(&binds, None, false)
                .unwrap()
                .version,
            "1.0"
        );
        assert_eq!(
            catalog::select_release(&binds, None, true).unwrap().version,
            "2.0"
        );
        assert_eq!(
            catalog::select_release(&binds, Some("2.0"), false)
                .unwrap()
                .version,
            "2.0"
        );
        assert!(catalog::select_release(&binds, Some("3.0"), true).is_none());
    }

    #[test]
    fn mislabeled_binds_are_cross_checked_against_official_versions() {
        let official = |version: &str, full_version: &str, beta: bool| AppVersion {
            version: version.into(),
            full_version: full_version.into(),
            url: "u".into(),
            beta,
        };
        let bind = |version: &str, full_version: &str, beta: bool| PreCrackedBind {
            version: version.into(),
            full_version: full_version.into(),
            beta,
            packages: vec![],
        };
        // All official entries for 27.1.0 are beta, so a mislabeled bind is excluded.
        let all_beta = vec![official("27.1.0", "58756", true)];
        assert!(effective_beta(&bind("27.1.0", "58756", false), &all_beta));
        // Exact `fullVersion` match against an official stable release stays stable.
        let stable = vec![official("26.4.1", "56000", false)];
        assert!(!effective_beta(&bind("26.4.1", "56000", false), &stable));
        // Without an exact match, a stable entry with the same version keeps it stable.
        assert!(!effective_beta(&bind("26.4.1", "", false), &stable));
        // Unmatched binds are conservatively treated as beta.
        assert!(effective_beta(&bind("9.9.9", "99999", false), &stable));
        // Explicit `bind.beta` always wins over official entries.
        assert!(effective_beta(&bind("26.4.1", "56000", true), &stable));
    }
}
