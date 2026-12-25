//! Store catalog queries, bundle ID resolution, and version selection helpers.

mod models;

use std::iter;

use qiuchenly_core::macos::apps;

use self::models::Popular;
pub use self::models::{
    AppVersion, CatalogEntry, CatalogList, Category, CategoryApp, CategoryApps, GuiUpdate,
    GuiUpdateDownload, LatestPackage, PopularBind,
};
use crate::client::{self, Client};
use crate::{Result, StoreError};

impl Client {
    /// Searches store catalog entries matching `keyword`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn search(&self, keyword: &str, page: u32, size: u32) -> Result<CatalogList> {
        self.get(
            "/catalog/entries",
            &[
                ("page", page.to_string()),
                ("size", size.to_string()),
                ("search", keyword.to_owned()),
            ],
        )
        .await
    }

    /// Lists store categories from `/public/category-dictionary`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn categories(&self) -> Result<Vec<Category>> {
        self.get("/public/category-dictionary", &[]).await
    }

    /// Lists applications belonging to category `key`, optionally filtered by `search`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn category_apps(
        &self,
        key: &str,
        page: u32,
        size: u32,
        search: Option<&str>,
    ) -> Result<CategoryApps> {
        let mut query = vec![("page", page.to_string()), ("size", size.to_string())];
        if let Some(search) = search {
            query.push(("search", search.to_owned()));
        }

        self.get(
            &format!(
                "/public/category-dictionary/{}/apps",
                client::encode_segment(key)
            ),
            &query,
        )
        .await
    }

    /// Fetches official release entries for `bundle_id`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn app_versions(&self, bundle_id: &str) -> Result<Vec<AppVersion>> {
        self.get(
            &format!("/appinfo/versions/{}", client::encode_segment(bundle_id)),
            &[],
        )
        .await
    }

    /// Fetches popular downloads from `/public/popular-downloads`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn popular(&self) -> Result<Vec<PopularBind>> {
        let data: Popular = self.get("/public/popular-downloads", &[]).await?;
        Ok(data.binds)
    }

    /// Checks whether a newer QiuChenAppStore GUI package exists relative to `version`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn check_gui_update(&self, version: &str) -> Result<GuiUpdate> {
        self.get(
            &format!(
                "/public/checkGuiAppUpdate/{}",
                client::encode_segment(version)
            ),
            &[("updateCheckType", "beta".to_owned())],
        )
        .await
    }

    /// Requests a download URL and SHA256 digest for the specified GUI `package`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn download_gui_update(
        &self,
        version: &str,
        package: &LatestPackage,
    ) -> Result<GuiUpdateDownload> {
        self.post(
            &format!(
                "/public/downloadGuiAppUpdate/{}",
                client::encode_segment(version)
            ),
            &serde_json::json!({
                "beta": package.beta,
                "fullVersion": package.full_version,
            }),
        )
        .await
    }
}

fn select_bundle_id<'a>(
    app: &str,
    candidates: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    exact_only: bool,
) -> Result<Option<String>> {
    let exact = exact_only
        || candidates
            .clone()
            .any(|(name, _)| name.eq_ignore_ascii_case(app));
    let mut matches = candidates.filter(|(name, _)| !exact || name.eq_ignore_ascii_case(app));
    let Some((_, bundle_id)) = matches.next() else {
        return Ok(None);
    };
    if let Some((_, second)) = matches.next() {
        let bundle_ids = iter::once(bundle_id)
            .chain(iter::once(second))
            .chain(matches.map(|(_, id)| id))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(StoreError::AmbiguousApp {
            app: app.to_owned(),
            bundle_ids,
        });
    }

    Ok(Some(bundle_id.to_owned()))
}

/// Resolves an application name or bundle identifier to a single bundle identifier.
///
/// Strings containing `.` and no spaces are treated as bundle identifiers directly. Otherwise local
/// applications are checked for an exact case-insensitive match before querying the store catalog.
///
/// # Errors
///
/// Returns [`StoreError::AmbiguousApp`] when multiple candidates match, [`StoreError::AppNotFound`]
/// when no candidate matches, or any underlying scan/network error.
pub async fn resolve_bundle_id(client: &Client, app: &str) -> Result<String> {
    if app.contains('.') && !app.contains(' ') {
        return Ok(app.to_owned());
    }
    let local = apps::scan_installed_apps()?;
    let candidates = local
        .iter()
        .map(|item| (item.name.as_str(), item.bundle_id.as_str()));
    if let Some(bundle_id) = select_bundle_id(app, candidates, true)? {
        return Ok(bundle_id);
    }
    let remote = client.search(app, 1, 20).await?;
    let candidates = remote
        .list
        .iter()
        .map(|item| (item.name.as_str(), item.bundle_id.as_str()));

    select_bundle_id(app, candidates, false)?.ok_or_else(|| StoreError::AppNotFound {
        app: app.to_owned(),
    })
}

/// Release metadata shared by official catalog versions and precracked binds.
pub trait Release {
    /// Short display version string.
    fn version(&self) -> &str;
    /// Full version or build identifier string.
    fn full_version(&self) -> &str;
    /// Whether this release is marked as a beta build.
    fn beta(&self) -> bool;
}

/// Selects a release from `releases` using an explicit version override or stability preference.
///
/// When `requested` is `Some`, matching checks both `version` and `full_version` regardless of
/// `allow_beta`. Otherwise the first release is returned when `allow_beta` is `true`, or the
/// first non-beta release when `allow_beta` is `false`.
#[must_use]
pub fn select_release<'a, T: Release>(
    releases: &'a [T],
    requested: Option<&str>,
    allow_beta: bool,
) -> Option<&'a T> {
    match requested {
        Some(requested) => releases
            .iter()
            .find(|release| release.version() == requested || release.full_version() == requested),
        None if allow_beta => releases.first(),
        None => releases.iter().find(|release| !release.beta()),
    }
}

impl Release for AppVersion {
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

/// Resolves `app` to its bundle identifier and selects an official version.
///
/// # Errors
///
/// Returns an error if bundle ID resolution or fetching versions fails, or if no version satisfies
/// `version` and `beta`.
pub async fn resolve_version(
    client: &Client,
    app: &str,
    version: Option<&str>,
    beta: bool,
) -> Result<(String, AppVersion)> {
    let bundle_id = resolve_bundle_id(client, app).await?;
    let versions = client.app_versions(&bundle_id).await?;
    let selected = select_release(&versions, version, beta)
        .cloned()
        .ok_or_else(|| match version {
            Some(version) => StoreError::VersionNotFound {
                bundle_id: bundle_id.clone(),
                version: version.to_owned(),
            },
            None if versions.is_empty() => StoreError::NoVersions {
                bundle_id: bundle_id.clone(),
            },
            None => StoreError::NoStableVersion {
                bundle_id: bundle_id.clone(),
            },
        })?;

    Ok((bundle_id, selected))
}

/// Returns `true` when `available` is strictly newer than `installed`.
///
/// # Errors
///
/// Returns [`StoreError::InvalidVersionComparison`] if either version string cannot be compared.
pub fn is_newer(installed: &str, available: &str) -> Result<bool> {
    let ordering = version_compare::compare(available, installed).map_err(|()| {
        StoreError::InvalidVersionComparison {
            installed: installed.to_owned(),
            available: available.to_owned(),
        }
    })?;

    Ok(ordering == version_compare::Cmp::Gt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambiguous_names_require_bundle_id() {
        let candidates = [("App One", "one.id"), ("App Two", "two.id")];
        let error = select_bundle_id("App", candidates.iter().copied(), false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("one.id") && error.contains("two.id"));
        assert_eq!(
            select_bundle_id("app one", candidates.iter().copied(), false)
                .unwrap()
                .as_deref(),
            Some("one.id")
        );
        assert!(
            select_bundle_id("App", candidates.iter().copied(), true)
                .unwrap()
                .is_none()
        );
        let duplicates = [("App", "one.id"), ("app", "two.id")];
        assert!(matches!(
            select_bundle_id("APP", duplicates.iter().copied(), true).unwrap_err(),
            StoreError::AmbiguousApp { .. }
        ));
        assert_eq!(
            select_bundle_id("App", candidates[..1].iter().copied(), false)
                .unwrap()
                .as_deref(),
            Some("one.id")
        );
    }

    #[test]
    fn version_selection_skips_beta_unless_allowed_or_explicit() {
        let versions = || {
            vec![
                AppVersion {
                    version: "2.0".into(),
                    full_version: "2.0.1".into(),
                    url: "first".into(),
                    beta: true,
                },
                AppVersion {
                    version: "1.0".into(),
                    full_version: "1.0.1".into(),
                    url: "stable".into(),
                    beta: false,
                },
            ]
        };
        assert_eq!(
            select_release(&versions(), None, false).unwrap().url,
            "stable"
        );
        assert_eq!(
            select_release(&versions(), None, true).unwrap().url,
            "first"
        );
        assert_eq!(
            select_release(&versions(), Some("2.0.1"), false)
                .unwrap()
                .url,
            "first"
        );
        assert!(select_release(&versions(), Some("3.0"), true).is_none());
        let beta_only = vec![AppVersion {
            version: "2.0".into(),
            full_version: "2.0.1".into(),
            url: "first".into(),
            beta: true,
        }];
        assert!(select_release(&beta_only, None, false).is_none());
    }

    #[test]
    fn only_strictly_newer_versions_are_updates() {
        assert!(is_newer("1.0", "1.1").unwrap());
        assert!(!is_newer("1.1", "1.0").unwrap());
        assert!(!is_newer("1.0", "1.0").unwrap());
        assert!(matches!(
            is_newer("unknown", "1.0").unwrap_err(),
            StoreError::InvalidVersionComparison { .. }
        ));
    }
}
