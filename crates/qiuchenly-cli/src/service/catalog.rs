//! Store catalog querying, local application indexing, and update checks.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use qiuchenly_adobe::AdobeProductSummary;
use qiuchenly_core::config::DEFAULT_CHANNEL;
use qiuchenly_core::macos::apps::{self, InstalledApp};
use qiuchenly_inject::{InjectMatcher, InjectMethod};
use qiuchenly_store::catalog::{
    self as store_catalog, AppVersion, CatalogEntry, Category, CategoryApp, GuiUpdate, PopularBind,
};
use qiuchenly_store::client::Client;
use tokio::task::JoinSet;

/// Bundle identifier of the official `QiuChenAppStore` GUI application.
pub(crate) const GUI_BUNDLE_ID: &str = "com.qiuchenly.hayaku.gui";

const MAX_CONCURRENT_REQUESTS: usize = 8;

/// Installation and update state derived for a catalog item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PackageStatusBadge {
    /// Installed locally with no known newer version.
    Installed,
    /// Installed locally with a newer store release available.
    Upgrade,
    /// Not currently installed locally.
    Available,
}

/// Normalized application entry shared by CLI views and the interactive TUI.
#[derive(Debug, Clone)]
pub(crate) struct CatalogItem {
    /// macOS bundle identifier (or Adobe SAP code when not present in the store catalog).
    pub(crate) bundle_id: String,
    /// Display name reported by the store, Adobe catalog, or local bundle.
    pub(crate) name: String,
    /// Developer names listed for the entry.
    pub(crate) developer: Vec<String>,
    /// Assigned category names or keys.
    pub(crate) categories: Vec<String>,
    /// Supported CPU architectures.
    pub(crate) architectures: Vec<String>,
    /// Multi-line description supplied by the store catalog.
    pub(crate) introduction: String,
    /// Average store rating when provided by the endpoint.
    pub(crate) rating: Option<f64>,
    /// Rating count when provided by the endpoint.
    pub(crate) rating_count: Option<u64>,
    /// Download counter when provided by the endpoint.
    pub(crate) download_count: Option<u64>,
    /// Latest advertised version from the current query, when present.
    pub(crate) available_version: Option<String>,
    /// Locally installed version string, when present.
    pub(crate) installed_version: Option<String>,
    /// Filesystem path to the local `.app` bundle, when installed.
    pub(crate) installed_path: Option<PathBuf>,
    /// Newer version detected by an outdated check, when available.
    pub(crate) upgrade_version: Option<String>,
    /// Supported Hayaku injection method, when matched by cached rules.
    pub(crate) inject_method: Option<InjectMethod>,
}

impl CatalogItem {
    /// Returns the display status badge derived from local and upgrade fields.
    #[must_use]
    pub(crate) const fn status_badge(&self) -> PackageStatusBadge {
        if self.upgrade_version.is_some() {
            PackageStatusBadge::Upgrade
        } else if self.installed_version.is_some() {
            PackageStatusBadge::Installed
        } else {
            PackageStatusBadge::Available
        }
    }
}

/// Single page of normalized catalog items returned by paginated endpoints.
#[derive(Debug, Clone)]
pub(crate) struct PagedItems {
    /// Items on the returned page.
    pub(crate) items: Vec<CatalogItem>,
    /// Total number of matching items reported by the backend.
    pub(crate) total: u64,
    /// One-based page index requested.
    pub(crate) page: u32,
}

/// Full detail payload for a store or Adobe catalog item.
#[derive(Debug, Clone)]
pub(crate) struct AppDetail {
    /// Normalized metadata enriched with local installation and injection status.
    pub(crate) item: CatalogItem,
    /// Store series identifier when found in `/catalog/entries`.
    pub(crate) series_id: Option<String>,
    /// Official release list from `/appinfo/versions/{bundleId}`.
    pub(crate) official_versions: Vec<AppVersion>,
    /// Resolved Adobe product summary when matched against the Adobe catalog.
    pub(crate) adobe: Option<AdobeProductSummary>,
}

/// Aggregate counts displayed in the TUI header and welcome screen.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StatusCounts {
    /// Number of locally installed applications discovered.
    pub(crate) installed: usize,
    /// Number of locally installed applications with available updates.
    pub(crate) upgradable: usize,
    /// Number of orphan leftover candidates found by the uninstall scanner.
    pub(crate) orphans: usize,
}

/// Single outdated application update discovered by [`check_outdated`].
#[derive(Debug, Clone)]
pub(crate) struct UpgradeEntry {
    /// macOS bundle identifier of the outdated application.
    pub(crate) bundle_id: String,
    /// Display name from the local bundle.
    pub(crate) name: String,
    /// Currently installed short version string.
    pub(crate) installed_version: String,
    /// Latest compatible store version string (or a fallback label for GUI updates).
    pub(crate) latest_version: String,
    /// Whether this entry uses the `QiuChenAppStore` GUI self-update endpoint.
    pub(crate) is_gui: bool,
}

/// Snapshot of locally installed applications and cached injection matching rules.
#[derive(Debug)]
pub(crate) struct LocalIndex {
    apps: Vec<InstalledApp>,
    by_bundle_id: HashMap<String, usize>,
    inject_matcher: Option<InjectMatcher>,
}

impl LocalIndex {
    /// Returns all locally installed applications scanned into this index.
    #[must_use]
    pub(crate) fn installed_apps(&self) -> &[InstalledApp] {
        &self.apps
    }

    /// Returns the number of locally installed applications.
    #[must_use]
    pub(crate) const fn installed_count(&self) -> usize {
        self.apps.len()
    }

    /// Looks up an installed application by case-insensitive `bundle_id`.
    #[must_use]
    pub(crate) fn find_installed(&self, bundle_id: &str) -> Option<&InstalledApp> {
        let index = *self.by_bundle_id.get(&bundle_id.to_ascii_lowercase())?;
        self.apps.get(index)
    }

    /// Returns the cached injection method supported for `bundle_id`, if any.
    #[must_use]
    pub(crate) fn inject_method(&self, bundle_id: &str) -> Option<InjectMethod> {
        self.inject_matcher
            .as_ref()
            .and_then(|matcher| matcher.method_for(bundle_id))
    }
}

/// Scans installed applications and loads the cached injection matcher.
///
/// # Errors
///
/// Returns an error if scanning `/Applications` or `~/Applications` fails or if the cached
/// injection list exists but cannot be parsed.
pub(crate) fn load_local_index() -> Result<LocalIndex> {
    let apps = apps::scan_installed_apps()?;
    let by_bundle_id = apps
        .iter()
        .enumerate()
        .map(|(index, app)| (app.bundle_id.to_ascii_lowercase(), index))
        .collect();
    let inject_matcher = qiuchenly_inject::load_matcher()?;

    Ok(LocalIndex {
        apps,
        by_bundle_id,
        inject_matcher,
    })
}

async fn fetch_in_order<T, F, Fut>(count: usize, mut spawn_at: F) -> Result<Vec<Result<T>>>
where
    T: Send + 'static,
    F: FnMut(usize) -> Fut,
    Fut: Future<Output = Result<T>> + Send + 'static,
{
    let mut results: Vec<Option<Result<T>>> = (0..count).map(|_| None).collect();
    let mut tasks = JoinSet::new();
    let mut next = 0;
    loop {
        while tasks.len() < MAX_CONCURRENT_REQUESTS && next < count {
            let index = next;
            next += 1;
            let future = spawn_at(index);
            tasks.spawn(async move { (index, future.await) });
        }
        let Some(joined) = tasks.join_next().await else {
            break;
        };
        let (index, outcome) = joined?;
        results[index] = Some(outcome);
    }

    Ok(results
        .into_iter()
        .map(|entry| entry.expect("every spawned index produces a result"))
        .collect())
}

fn enrich_with_local(mut item: CatalogItem, local: &LocalIndex) -> CatalogItem {
    if let Some(installed) = local.find_installed(&item.bundle_id) {
        item.installed_version = Some(installed.version.clone());
        item.installed_path = Some(installed.path.clone());
    }
    item.inject_method = local.inject_method(&item.bundle_id);
    item
}

fn from_catalog_entry(entry: CatalogEntry, local: &LocalIndex) -> CatalogItem {
    enrich_with_local(
        CatalogItem {
            bundle_id: entry.bundle_id,
            name: entry.name,
            developer: entry.developer,
            categories: entry.category,
            architectures: entry.architecture,
            introduction: entry.introduction,
            rating: None,
            rating_count: None,
            download_count: None,
            available_version: None,
            installed_version: None,
            installed_path: None,
            upgrade_version: None,
            inject_method: None,
        },
        local,
    )
}

fn from_category_app(app: CategoryApp, key: &str, local: &LocalIndex) -> CatalogItem {
    enrich_with_local(
        CatalogItem {
            bundle_id: app.bundle_id,
            name: app.app_name,
            developer: Vec::new(),
            categories: vec![key.to_owned()],
            architectures: Vec::new(),
            introduction: String::new(),
            rating: Some(app.rating),
            rating_count: Some(app.rating_count),
            download_count: None,
            available_version: None,
            installed_version: None,
            installed_path: None,
            upgrade_version: None,
            inject_method: None,
        },
        local,
    )
}

fn from_popular_bind(app: PopularBind, local: &LocalIndex) -> CatalogItem {
    enrich_with_local(
        CatalogItem {
            bundle_id: app.bundle_id,
            name: app.app_name,
            developer: Vec::new(),
            categories: Vec::new(),
            architectures: Vec::new(),
            introduction: String::new(),
            rating: None,
            rating_count: None,
            download_count: Some(app.download_count),
            available_version: Some(app.version),
            installed_version: None,
            installed_path: None,
            upgrade_version: None,
            inject_method: None,
        },
        local,
    )
}

fn from_installed_app(app: &InstalledApp, local: &LocalIndex) -> CatalogItem {
    CatalogItem {
        bundle_id: app.bundle_id.clone(),
        name: app.name.clone(),
        developer: Vec::new(),
        categories: Vec::new(),
        architectures: Vec::new(),
        introduction: String::new(),
        rating: None,
        rating_count: None,
        download_count: None,
        available_version: None,
        installed_version: Some(app.version.clone()),
        installed_path: Some(app.path.clone()),
        upgrade_version: None,
        inject_method: local.inject_method(&app.bundle_id),
    }
}

fn from_adobe_summary(summary: &AdobeProductSummary, local: &LocalIndex) -> CatalogItem {
    enrich_with_local(
        CatalogItem {
            bundle_id: summary.sap_code.clone(),
            name: summary.name.clone(),
            developer: vec!["Adobe".to_owned()],
            categories: vec!["Adobe".to_owned()],
            architectures: Vec::new(),
            introduction: String::new(),
            rating: None,
            rating_count: None,
            download_count: None,
            available_version: Some(summary.version.clone()),
            installed_version: None,
            installed_path: None,
            upgrade_version: None,
            inject_method: None,
        },
        local,
    )
}

/// Searches the store catalog on `channel` and enriches entries with `local`.
///
/// # Errors
///
/// Returns an error if creating the store client or executing the search request fails.
pub(crate) async fn search(
    channel: &str,
    query: &str,
    page: u32,
    limit: u32,
    local: &LocalIndex,
) -> Result<PagedItems> {
    let client = Client::from_channel(channel)?;
    let result = client.search(query, page, limit).await?;
    let items = result
        .list
        .into_iter()
        .map(|entry| from_catalog_entry(entry, local))
        .collect();

    Ok(PagedItems {
        items,
        total: result.total,
        page,
    })
}

/// Fetches the store category dictionary on `channel`.
///
/// # Errors
///
/// Returns an error if creating the store client or executing the request fails.
pub(crate) async fn categories(channel: &str) -> Result<Vec<Category>> {
    let client = Client::from_channel(channel)?;
    client.categories().await.map_err(Into::into)
}

/// Lists paginated applications inside category `key`, enriched with `local`.
///
/// # Errors
///
/// Returns an error if creating the store client or executing the request fails.
pub(crate) async fn category_apps(
    channel: &str,
    key: &str,
    query: Option<&str>,
    page: u32,
    limit: u32,
    local: &LocalIndex,
) -> Result<PagedItems> {
    let client = Client::from_channel(channel)?;
    let result = client.category_apps(key, page, limit, query).await?;
    let items = result
        .list
        .into_iter()
        .map(|app| from_category_app(app, key, local))
        .collect();

    Ok(PagedItems {
        items,
        total: result.total,
        page,
    })
}

/// Fetches popular downloads on `channel`, enriched with `local`.
///
/// # Errors
///
/// Returns an error if creating the store client or executing the request fails.
pub(crate) async fn popular(channel: &str, local: &LocalIndex) -> Result<Vec<CatalogItem>> {
    let client = Client::from_channel(channel)?;
    let items = client
        .popular()
        .await?
        .into_iter()
        .map(|app| from_popular_bind(app, local))
        .collect();

    Ok(items)
}

/// Resolves full store and optional Adobe product metadata for `app`.
///
/// # Errors
///
/// Returns an error if the target cannot be resolved in either catalog or if an underlying request
/// fails.
pub(crate) async fn app_detail(channel: &str, app: &str, local: &LocalIndex) -> Result<AppDetail> {
    let client = Client::from_channel(channel)?;
    let bundle_id = match store_catalog::resolve_bundle_id(&client, app).await {
        Ok(bundle_id) => bundle_id,
        Err(store_err) => {
            return match qiuchenly_adobe::resolve_summary(app, None, true).await {
                Ok(Some(adobe)) => Ok(AppDetail {
                    item: from_adobe_summary(&adobe, local),
                    series_id: None,
                    official_versions: Vec::new(),
                    adobe: Some(adobe),
                }),
                Ok(None) => Err(store_err.into()),
                Err(adobe_err) => Err(anyhow::Error::from(adobe_err).context(store_err)),
            };
        }
    };

    let result = client.search(&bundle_id, 1, 20).await?;
    let entry = result
        .list
        .into_iter()
        .find(|candidate| candidate.bundle_id.eq_ignore_ascii_case(&bundle_id));
    let official_versions = client.app_versions(&bundle_id).await?;
    let should_check_adobe =
        entry.is_none() || bundle_id.to_ascii_lowercase().starts_with("com.adobe.");
    let adobe = if should_check_adobe {
        qiuchenly_adobe::resolve_summary(&bundle_id, None, true).await?
    } else {
        None
    };

    let (series_id, mut item) = if let Some(entry) = entry {
        (
            Some(entry.series_id.clone()),
            from_catalog_entry(entry, local),
        )
    } else if let Some(summary) = &adobe {
        (None, from_adobe_summary(summary, local))
    } else {
        let name = local
            .find_installed(&bundle_id)
            .map_or_default(|installed| installed.name.clone());
        (
            None,
            enrich_with_local(
                CatalogItem {
                    bundle_id,
                    name,
                    developer: Vec::new(),
                    categories: Vec::new(),
                    architectures: Vec::new(),
                    introduction: String::new(),
                    rating: None,
                    rating_count: None,
                    download_count: None,
                    available_version: None,
                    installed_version: None,
                    installed_path: None,
                    upgrade_version: None,
                    inject_method: None,
                },
                local,
            ),
        )
    };
    if item.available_version.is_none() {
        item.available_version = official_versions
            .iter()
            .find(|version| !version.beta)
            .or_else(|| official_versions.first())
            .map(|version| version.version.clone());
    }

    Ok(AppDetail {
        item,
        series_id,
        official_versions,
        adobe,
    })
}

/// Lists locally installed applications, optionally filtering to entries present in the store.
///
/// # Errors
///
/// Returns an error if creating the store client or any catalog lookup fails.
pub(crate) async fn list_installed(
    channel: &str,
    all: bool,
    local: &LocalIndex,
) -> Result<Vec<CatalogItem>> {
    if all {
        return Ok(local
            .installed_apps()
            .iter()
            .map(|app| from_installed_app(app, local))
            .collect());
    }
    let client = Arc::new(Client::from_channel(channel)?);
    let installed = local.installed_apps();
    let matches = fetch_in_order(installed.len(), |index| {
        let client = Arc::clone(&client);
        let bundle_id = installed[index].bundle_id.clone();
        async move {
            let result = client.search(&bundle_id, 1, 20).await?;
            Ok(result
                .list
                .into_iter()
                .find(|entry| entry.bundle_id.eq_ignore_ascii_case(&bundle_id)))
        }
    })
    .await?;

    let mut items = Vec::new();
    for (app, matched) in installed.iter().zip(matches) {
        let Some(entry) = matched? else {
            continue;
        };
        let mut item = from_catalog_entry(entry, local);
        if item.name.is_empty() {
            item.name.clone_from(&app.name);
        }
        items.push(item);
    }

    Ok(items)
}

enum OutdatedCheck {
    Gui(GuiUpdate),
    Versions(Vec<AppVersion>),
}

/// Checks locally installed applications for newer releases on `channel`.
///
/// When `targets` is non-empty, each target must match a unique installed application by
/// case-insensitive bundle identifier or display name.
///
/// # Errors
///
/// Returns an error if target resolution fails, creating the store client or querying versions
/// fails, an explicit target has no compatible version, or comparing versions fails.
pub(crate) async fn check_outdated(
    channel: &str,
    targets: &[String],
    beta: bool,
    local: &LocalIndex,
) -> Result<Vec<UpgradeEntry>> {
    let installed = local.installed_apps();
    let client = Arc::new(Client::from_channel(channel)?);
    let selected = !targets.is_empty();
    let mut selected_bundle_ids = HashSet::new();
    if selected {
        for target in targets {
            let mut matches = installed.iter().filter(|app| {
                app.bundle_id.eq_ignore_ascii_case(target) || app.name.eq_ignore_ascii_case(target)
            });
            let Some(first) = matches.next() else {
                bail!("未安装应用：{target}");
            };
            if let Some(second) = matches.next() {
                let bundle_ids = iter::once(first)
                    .chain(iter::once(second))
                    .chain(matches)
                    .map(|app| app.bundle_id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                bail!("应用名称 {target} 不明确，请指定 bundle ID：{bundle_ids}");
            }
            selected_bundle_ids.insert(first.bundle_id.as_str());
        }
    }
    let filtered: Vec<&InstalledApp> = installed
        .iter()
        .filter(|app| !selected || selected_bundle_ids.contains(app.bundle_id.as_str()))
        .collect();
    let outcomes = fetch_in_order(filtered.len(), |index| {
        let client = Arc::clone(&client);
        let bundle_id = filtered[index].bundle_id.clone();
        let version = filtered[index].version.clone();
        let check_gui = channel == DEFAULT_CHANNEL && bundle_id == GUI_BUNDLE_ID;
        async move {
            if check_gui {
                Ok(OutdatedCheck::Gui(client.check_gui_update(&version).await?))
            } else {
                Ok(OutdatedCheck::Versions(
                    client.app_versions(&bundle_id).await?,
                ))
            }
        }
    })
    .await?;

    let mut updates = Vec::new();
    for (app, outcome) in filtered.into_iter().zip(outcomes) {
        match outcome? {
            OutdatedCheck::Gui(update) => {
                if update.has_update {
                    let latest_version = update
                        .latest_package
                        .map_or_else(|| "有新版本可用".to_owned(), |package| package.version);
                    updates.push(UpgradeEntry {
                        bundle_id: app.bundle_id.clone(),
                        name: app.name.clone(),
                        installed_version: app.version.clone(),
                        latest_version,
                        is_gui: true,
                    });
                }
            }
            OutdatedCheck::Versions(versions) => {
                let Some(latest) = store_catalog::select_release(&versions, None, beta) else {
                    if selected {
                        if versions.is_empty() {
                            bail!("{} 没有官方版本信息", app.bundle_id);
                        }
                        bail!("{} 没有稳定版本，使用 --beta 可包含测试版", app.bundle_id);
                    }
                    continue;
                };
                if store_catalog::is_newer(&app.version, &latest.version)? {
                    updates.push(UpgradeEntry {
                        bundle_id: app.bundle_id.clone(),
                        name: app.name.clone(),
                        installed_version: app.version.clone(),
                        latest_version: latest.version.clone(),
                        is_gui: false,
                    });
                }
            }
        }
    }

    Ok(updates)
}
