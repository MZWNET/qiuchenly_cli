//! Wire response models for catalog, version, category, and GUI update endpoints.

use serde::Deserialize;

/// Application summary returned by `/catalog/entries`.
#[derive(Debug, Deserialize)]
pub struct CatalogEntry {
    /// Store series identifier.
    #[serde(rename = "seriesId")]
    pub series_id: String,
    /// macOS bundle identifier.
    #[serde(rename = "bundleId")]
    pub bundle_id: String,
    /// Display name of the application.
    pub name: String,
    /// Optional multi-line description.
    #[serde(default)]
    pub introduction: String,
    /// Category names assigned to the application.
    #[serde(default)]
    pub category: Vec<String>,
    /// Developer names listed for the application.
    #[serde(default)]
    pub developer: Vec<String>,
    /// Supported CPU architectures.
    #[serde(default)]
    pub architecture: Vec<String>,
}

/// Paginated catalog search response.
#[derive(Debug, Deserialize)]
pub struct CatalogList {
    /// Entries on the requested page.
    #[serde(default)]
    pub list: Vec<CatalogEntry>,
    /// Total number of matching entries across all pages.
    #[serde(default)]
    pub total: u64,
}

/// Official application release returned by `/appinfo/versions/{bundleId}`.
#[derive(Debug, Clone, Deserialize)]
pub struct AppVersion {
    /// Short display version string.
    pub version: String,
    /// Full build or package version string when supplied by the backend.
    #[serde(rename = "fullVersion", default)]
    pub full_version: String,
    /// Direct download URL for this release.
    pub url: String,
    /// Whether this release is marked as a beta build.
    #[serde(default)]
    pub beta: bool,
}

/// Category dictionary entry returned by `/public/category-dictionary`.
#[derive(Debug, Deserialize)]
pub struct Category {
    /// Machine-readable category key used in category app queries.
    pub key: String,
    /// Localized display name for the category.
    pub name: String,
}

/// Application summary returned by `/public/category-dictionary/{key}/apps`.
#[derive(Debug, Deserialize)]
pub struct CategoryApp {
    /// macOS bundle identifier.
    #[serde(rename = "bundleId")]
    pub bundle_id: String,
    /// Display name of the application.
    #[serde(rename = "appName")]
    pub app_name: String,
    /// Average user rating.
    #[serde(default)]
    pub rating: f64,
    /// Total number of ratings.
    #[serde(rename = "ratingCount", default)]
    pub rating_count: u64,
}

/// Paginated list of applications within a category.
#[derive(Debug, Deserialize)]
pub struct CategoryApps {
    /// Applications on the requested page.
    #[serde(default)]
    pub list: Vec<CategoryApp>,
    /// Total number of applications in the category query.
    #[serde(default)]
    pub total: u64,
}

/// Popular download entry returned by `/public/popular-downloads`.
#[derive(Debug, Deserialize)]
pub struct PopularBind {
    /// macOS bundle identifier.
    #[serde(rename = "bundleId")]
    pub bundle_id: String,
    /// Display name of the application.
    #[serde(rename = "appName")]
    pub app_name: String,
    /// Latest popular version string.
    pub version: String,
    /// Download counter reported by the backend.
    #[serde(rename = "downloadCount", default)]
    pub download_count: u64,
}

#[derive(Deserialize)]
pub(super) struct Popular {
    pub(super) binds: Vec<PopularBind>,
}

/// Metadata for the latest QiuChenAppStore GUI package.
#[derive(Debug, Deserialize)]
pub struct LatestPackage {
    /// Short version string.
    pub version: String,
    /// Full version string when supplied by the backend.
    #[serde(rename = "fullVersion", default)]
    pub full_version: String,
    /// Whether the package is a beta build.
    #[serde(default)]
    pub beta: bool,
}

/// Update check response from `/public/checkGuiAppUpdate/{version}`.
#[derive(Debug, Deserialize)]
pub struct GuiUpdate {
    /// Whether a newer GUI package is available.
    #[serde(rename = "hasUpdate")]
    pub has_update: bool,
    /// Metadata for the newest package when available.
    #[serde(rename = "latestPackage")]
    pub latest_package: Option<LatestPackage>,
}

/// Download response from `/public/downloadGuiAppUpdate/{version}`.
#[derive(Debug, Deserialize)]
pub struct GuiUpdateDownload {
    /// Download URL for the GUI package.
    #[serde(rename = "downloadUrl")]
    pub download_url: String,
    /// Optional suggested archive file name.
    #[serde(default)]
    pub file_name: Option<String>,
    /// Expected SHA256 digest for verification.
    pub sha256: String,
    /// Package version confirmed by the backend.
    pub version: String,
}
