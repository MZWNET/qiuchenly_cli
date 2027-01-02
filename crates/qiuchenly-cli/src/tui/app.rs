//! Application state container, event handling, and async response reconciliation.

use std::collections::HashMap;
use std::mem;
use std::path::PathBuf;
use std::sync::Arc;

use qiuchenly_inject::{InjectMethod, InjectUpdateOutcome, InjectableApp};
use qiuchenly_store::catalog::Category;
use qiuchenly_uninstall::rules::RulesSyncOutcome;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;
use tokio::time::{Duration, Instant};
use tui_input::Input;

use super::key_binding;
use super::state::{
    ADOBE_LANGUAGES, AccountField, AccountModal, AccountTab, AppAction, AppDetailModal,
    BgRenderMode, CatalogView, ChannelFormField, DetailOptions, FocusPane, InstalledFilter,
    ListEntryRef, LoadedViews, Modal, StartupChecks, VersionChoice, WorkerCommand, WorkerMessage,
};
use crate::service::account;
use crate::service::catalog::{
    CatalogItem, LocalIndex, PackageStatusBadge, StatusCounts, UpgradeEntry,
};
use crate::service::transaction::PendingOp;

/// Debounce delay before issuing store search or category-filter requests after typing.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);

/// Number of rows jumped by `PageUp` and `PageDown`.
const PAGE_STEP: usize = 5;

/// Spinner frames shown in the top header while background tasks run.
const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Complete in-memory state of the interactive TUI.
#[derive(Debug)]
pub(super) struct App {
    /// Active store API channel name.
    pub(super) channel: String,
    /// Monotonic counter invalidated when the active channel changes.
    channel_generation: u64,
    /// Path to the `aria2c` executable passed to `inject::update`.
    aria2c: PathBuf,
    /// Background highlight mode adapted for `NO_COLOR`.
    pub(super) bg_mode: BgRenderMode,
    /// Shared local installed-apps and injection-matcher index.
    pub(super) local: Option<Arc<LocalIndex>>,
    /// Signed-in account username, when authenticated.
    pub(super) username: Option<String>,
    /// Live header counts for installed, upgradable, and orphan items.
    pub(super) status_counts: StatusCounts,
    /// Total reclaimable bytes discovered by the background orphan scan.
    pub(super) orphan_bytes: u64,
    /// Completion flags for background startup scans.
    pub(super) checks: StartupChecks,
    /// Map from bundle ID to discovered store update entry.
    pub(super) outdated_map: HashMap<String, UpgradeEntry>,
    /// Active top-level catalog view.
    pub(super) active_view: CatalogView,
    /// Active keyboard focus pane.
    pub(super) focus: FocusPane,
    /// Search bar input state (used for global search and in-category filtering).
    pub(super) search_input: Input,
    /// Scheduled deadline for debounced search dispatch.
    pending_search_deadline: Option<Instant>,
    /// Results returned for the active global search query.
    pub(super) search_items: Vec<CatalogItem>,
    /// Total matching items reported for the active global search.
    pub(super) search_total: u64,
    /// Last loaded 1-based page for global search.
    pub(super) search_page: u32,
    /// Error message from the most recent global search.
    pub(super) search_error: Option<String>,
    /// Cached popular downloads list.
    pub(super) popular_items: Vec<CatalogItem>,
    /// Error message from loading popular downloads.
    pub(super) popular_error: Option<String>,
    /// Cached store category dictionary.
    pub(super) categories: Vec<Category>,
    /// Error message from loading categories.
    pub(super) categories_error: Option<String>,
    /// Index of the selected category inside [`Self::categories`].
    pub(super) selected_category: usize,
    /// Cached apps inside the selected category.
    pub(super) category_items: Vec<CatalogItem>,
    /// Total apps reported for the active category query.
    pub(super) category_total: u64,
    /// Last loaded 1-based page for the active category query.
    pub(super) category_page: u32,
    /// Active filter mode in [`CatalogView::Installed`].
    pub(super) installed_filter: InstalledFilter,
    /// Cached store-matched installed applications (`None` before first load).
    pub(super) installed_items_store: Option<Vec<CatalogItem>>,
    /// Cached full list of locally installed applications (`None` before first load).
    pub(super) installed_items_all: Option<Vec<CatalogItem>>,
    /// Cached list of applications supported by Hayaku injection.
    pub(super) injectable_items: Vec<InjectableApp>,
    /// Completion flags for lazy-loaded catalog views.
    pub(super) loaded: LoadedViews,
    /// Error message when loading the injectable list fails.
    pub(super) injectable_error: Option<String>,
    /// Selection and scroll state for the packages pane.
    pub(super) packages_state: ListState,
    /// Queued transaction operations to apply on exit.
    pub(super) pending_ops: Vec<PendingOp>,
    /// Selection state for the pending queue pane.
    pub(super) pending_state: ListState,
    /// Whether the right-hand pending queue pane is visible.
    pub(super) show_pending: bool,
    /// Active modal overlay, if any.
    pub(super) modal: Modal,
    /// Transient status line shown in the packages block footer or subtitle.
    pub(super) status_note: Option<String>,
    /// Current spinner animation index.
    spinner_idx: usize,
    /// Number of background tasks currently in flight.
    in_flight: usize,
    /// Monotonic request ID generator for cancelling stale responses.
    next_request_id: u64,
    /// Latest request ID emitted for global search.
    active_search_request: u64,
    /// Latest request ID emitted for category apps.
    active_category_request: u64,
    /// Latest request ID emitted for installed list loading.
    active_installed_request: u64,
    /// Outbound worker commands drained by the async runner loop.
    commands: Vec<WorkerCommand>,
}

impl App {
    /// Creates a new TUI state instance targeting `channel`.
    pub(super) fn new(channel: String, aria2c: PathBuf, bg_mode: BgRenderMode) -> Self {
        Self {
            channel,
            channel_generation: 0,
            aria2c,
            bg_mode,
            local: None,
            username: None,
            status_counts: StatusCounts::default(),
            orphan_bytes: 0,
            checks: StartupChecks::default(),
            outdated_map: HashMap::new(),
            active_view: CatalogView::Search,
            focus: FocusPane::Search,
            search_input: Input::default(),
            pending_search_deadline: None,
            search_items: Vec::new(),
            search_total: 0,
            search_page: 0,
            search_error: None,
            popular_items: Vec::new(),
            popular_error: None,
            categories: Vec::new(),
            categories_error: None,
            selected_category: 0,
            category_items: Vec::new(),
            category_total: 0,
            category_page: 0,
            installed_filter: InstalledFilter::Store,
            installed_items_store: None,
            installed_items_all: None,
            injectable_items: Vec::new(),
            loaded: LoadedViews::default(),
            injectable_error: None,
            packages_state: ListState::default(),
            pending_ops: Vec::new(),
            pending_state: ListState::default(),
            show_pending: false,
            modal: Modal::None,
            status_note: None,
            spinner_idx: 0,
            in_flight: 1, // Accounts for initial spawn_startup.
            next_request_id: 0,
            active_search_request: 0,
            active_category_request: 0,
            active_installed_request: 0,
            commands: Vec::new(),
        }
    }

    /// Drains queued background commands to be spawned by the event loop.
    pub(super) fn take_commands(&mut self) -> Vec<WorkerCommand> {
        mem::take(&mut self.commands)
    }

    /// Returns the active debounced search deadline, if scheduled.
    pub(super) const fn search_deadline(&self) -> Option<Instant> {
        self.pending_search_deadline
    }

    /// Returns whether any background task is active.
    pub(super) const fn has_active_work(&self) -> bool {
        self.in_flight > 0
    }

    /// Returns the current spinner glyph when work is active.
    pub(super) const fn spinner_glyph(&self) -> Option<&'static str> {
        if self.has_active_work() {
            Some(SPINNER_FRAMES[self.spinner_idx])
        } else {
            None
        }
    }

    /// Advances the spinner frame when background work is running.
    pub(super) const fn tick_spinner(&mut self) -> bool {
        if !self.has_active_work() {
            return false;
        }
        self.spinner_idx = (self.spinner_idx + 1) % SPINNER_FRAMES.len();
        true
    }

    /// Returns the borrowed list entries visible in the active catalog view.
    pub(super) fn current_entries(&self) -> Vec<ListEntryRef<'_>> {
        match self.active_view {
            CatalogView::Search => self
                .search_items
                .iter()
                .map(ListEntryRef::Package)
                .collect(),
            CatalogView::Popular => self
                .popular_items
                .iter()
                .map(ListEntryRef::Package)
                .collect(),
            CatalogView::Categories => self
                .category_items
                .iter()
                .map(ListEntryRef::Package)
                .collect(),
            CatalogView::Installed => match self.installed_filter {
                InstalledFilter::Store => self
                    .installed_items_store
                    .iter()
                    .flatten()
                    .map(ListEntryRef::Package)
                    .collect(),
                InstalledFilter::All => self
                    .installed_items_all
                    .iter()
                    .flatten()
                    .map(ListEntryRef::Package)
                    .collect(),
                InstalledFilter::Upgradable => {
                    let source = self
                        .installed_items_all
                        .as_deref()
                        .or(self.installed_items_store.as_deref())
                        .unwrap_or(&[]);
                    source
                        .iter()
                        .filter(|item| {
                            self.outdated_map.contains_key(&item.bundle_id)
                                || item.upgrade_version.is_some()
                        })
                        .map(ListEntryRef::Package)
                        .collect()
                }
            },
            CatalogView::Injectable => self
                .injectable_items
                .iter()
                .map(ListEntryRef::Injectable)
                .collect(),
        }
    }

    /// Returns whether additional pages can be fetched for the active view.
    pub(super) fn has_more_pages(&self) -> bool {
        match self.active_view {
            CatalogView::Search => {
                self.search_page > 0
                    && u64::try_from(self.search_items.len()).unwrap_or(u64::MAX)
                        < self.search_total
            }
            CatalogView::Categories => {
                self.category_page > 0
                    && u64::try_from(self.category_items.len()).unwrap_or(u64::MAX)
                        < self.category_total
            }
            CatalogView::Popular | CatalogView::Installed | CatalogView::Injectable => false,
        }
    }

    /// Returns whether the package ID is already staged in [`Self::pending_ops`].
    pub(super) fn is_queued(&self, bundle_id: &str) -> bool {
        self.pending_ops
            .iter()
            .any(|op| op.matches_package(bundle_id))
    }

    /// Returns the total number of displayed rows in the currently active category, if any.
    pub(super) fn active_category(&self) -> Option<&Category> {
        self.categories.get(self.selected_category)
    }

    const fn alloc_request_id(&mut self) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1);
        self.next_request_id
    }

    fn queue_command(&mut self, command: WorkerCommand) {
        self.in_flight = self.in_flight.saturating_add(1);
        self.commands.push(command);
    }

    fn show_info(&mut self, title: impl Into<String>, message: impl Into<String>) {
        self.modal = Modal::Info {
            title: title.into(),
            message: message.into(),
        };
    }

    fn ensure_selection(&mut self, len: usize) {
        if len == 0 {
            self.packages_state.select(None);
            return;
        }
        let next = self
            .packages_state
            .selected()
            .map_or(0, |idx| idx.min(len.saturating_sub(1)));
        self.packages_state.select(Some(next));
    }

    /// Triggers the debounced search or category filter immediately when the timer elapses.
    pub(super) fn flush_search_debounce(&mut self) {
        self.pending_search_deadline = None;
        self.dispatch_search_for_active_view(1, false);
    }

    fn dispatch_search_for_active_view(&mut self, page: u32, append: bool) {
        let Some(local) = self.local.as_ref().map(Arc::clone) else {
            return;
        };
        let query = self.search_input.value().trim().to_owned();
        match self.active_view {
            CatalogView::Search => {
                if query.is_empty() {
                    self.search_items.clear();
                    self.search_total = 0;
                    self.search_page = 0;
                    self.search_error = None;
                    self.packages_state.select(None);
                    return;
                }
                let request_id = self.alloc_request_id();
                self.active_search_request = request_id;
                self.search_error = None;
                self.queue_command(WorkerCommand::Search {
                    request_id,
                    channel: self.channel.clone(),
                    query,
                    page,
                    append,
                    local,
                });
            }
            CatalogView::Categories => {
                let Some(key) = self.active_category().map(|cat| cat.key.clone()) else {
                    return;
                };
                let request_id = self.alloc_request_id();
                self.active_category_request = request_id;
                self.categories_error = None;
                self.queue_command(WorkerCommand::LoadCategoryApps {
                    request_id,
                    channel: self.channel.clone(),
                    key,
                    query: (!query.is_empty()).then_some(query),
                    page,
                    append,
                    local,
                });
            }
            CatalogView::Popular | CatalogView::Installed | CatalogView::Injectable => {}
        }
    }

    fn load_active_view_if_needed(&mut self) {
        let Some(local) = self.local.as_ref().map(Arc::clone) else {
            return;
        };
        match self.active_view {
            CatalogView::Search => {}
            CatalogView::Popular => {
                if !self.loaded.popular {
                    self.popular_error = None;
                    self.queue_command(WorkerCommand::LoadPopular {
                        channel: self.channel.clone(),
                        generation: self.channel_generation,
                        local,
                    });
                }
            }
            CatalogView::Categories => {
                if !self.loaded.categories {
                    self.categories_error = None;
                    self.queue_command(WorkerCommand::LoadCategories {
                        channel: self.channel.clone(),
                        generation: self.channel_generation,
                    });
                } else if self.category_items.is_empty() && !self.categories.is_empty() {
                    self.dispatch_search_for_active_view(1, false);
                }
            }
            CatalogView::Installed => {
                let need_all = matches!(self.installed_filter, InstalledFilter::All);
                let loaded = if need_all {
                    self.installed_items_all.is_some()
                } else {
                    self.installed_items_store.is_some()
                };
                if !loaded {
                    let request_id = self.alloc_request_id();
                    self.active_installed_request = request_id;
                    self.queue_command(WorkerCommand::LoadInstalled {
                        request_id,
                        channel: self.channel.clone(),
                        all: need_all,
                        local,
                    });
                }
            }
            CatalogView::Injectable => {
                if !self.loaded.injectable {
                    self.injectable_error = None;
                    self.queue_command(WorkerCommand::LoadInjectable { local });
                }
            }
        }
    }

    fn switch_view(&mut self, view: CatalogView) {
        if self.active_view == view {
            return;
        }
        self.active_view = view;
        self.pending_search_deadline = None;
        self.status_note = None;
        let len = self.current_entries().len();
        self.packages_state.select((len > 0).then_some(0));
        if view == CatalogView::Search && self.search_input.value().is_empty() {
            self.focus = FocusPane::Search;
        } else if self.focus == FocusPane::Search
            && !matches!(view, CatalogView::Search | CatalogView::Categories)
        {
            self.focus = FocusPane::Packages;
        }
        self.load_active_view_if_needed();
    }

    fn switch_channel(&mut self, channel: String) {
        if self.channel == channel {
            return;
        }
        self.channel = channel;
        self.channel_generation = self.channel_generation.wrapping_add(1);
        self.active_search_request = self.alloc_request_id();
        self.active_category_request = self.alloc_request_id();
        self.active_installed_request = self.alloc_request_id();
        self.checks.outdated = false;
        self.outdated_map.clear();
        self.status_counts.upgradable = 0;
        self.search_items.clear();
        self.search_total = 0;
        self.search_page = 0;
        self.search_error = None;
        self.popular_items.clear();
        self.loaded.popular = false;
        self.popular_error = None;
        self.categories.clear();
        self.loaded.categories = false;
        self.categories_error = None;
        self.selected_category = 0;
        self.category_items.clear();
        self.category_total = 0;
        self.category_page = 0;
        self.installed_items_store = None;
        self.installed_items_all = None;
        self.packages_state.select(None);

        if let Some(local) = self.local.as_ref().map(Arc::clone) {
            self.queue_command(WorkerCommand::LoadOutdated {
                channel: self.channel.clone(),
                generation: self.channel_generation,
                local,
            });
            if !self.search_input.value().trim().is_empty()
                && self.active_view == CatalogView::Search
            {
                self.dispatch_search_for_active_view(1, false);
            } else {
                self.load_active_view_if_needed();
            }
        }
    }

    /// Reconciles one asynchronous message from [`super::worker`].
    #[expect(
        clippy::too_many_lines,
        reason = "single exhaustive match keeps all worker state transitions centralized"
    )]
    pub(super) fn apply_worker_message(&mut self, message: WorkerMessage) {
        self.in_flight = self.in_flight.saturating_sub(1);
        match message {
            WorkerMessage::StartupLoaded { local, username } => {
                match local {
                    Ok(index) => {
                        self.status_counts.installed = index.installed_count();
                        self.local = Some(Arc::clone(&index));
                        if !self.checks.orphans {
                            self.queue_command(WorkerCommand::LoadOrphans {
                                local: Arc::clone(&index),
                            });
                        }
                        self.queue_command(WorkerCommand::LoadOutdated {
                            channel: self.channel.clone(),
                            generation: self.channel_generation,
                            local: index,
                        });
                        if !self.search_input.value().trim().is_empty()
                            && self.active_view == CatalogView::Search
                        {
                            self.dispatch_search_for_active_view(1, false);
                        } else {
                            self.load_active_view_if_needed();
                        }
                    }
                    Err(err) => {
                        self.status_note = Some(format!("加载本地应用失败: {err}"));
                    }
                }
                match username {
                    Ok(user) => self.username = user,
                    Err(err) => self.status_note = Some(format!("读取账号失败: {err}")),
                }
            }
            WorkerMessage::OutdatedLoaded { generation, result } => {
                if generation != self.channel_generation {
                    return;
                }
                self.checks.outdated = true;
                match result {
                    Ok(entries) => {
                        self.status_counts.upgradable = entries.len();
                        self.outdated_map = entries
                            .into_iter()
                            .map(|entry| (entry.bundle_id.clone(), entry))
                            .collect();
                    }
                    Err(err) => {
                        self.status_note = Some(format!("检查更新失败: {err}"));
                    }
                }
            }
            WorkerMessage::OrphansLoaded { result } => {
                self.checks.orphans = true;
                match result {
                    Ok((count, bytes)) => {
                        self.status_counts.orphans = count;
                        self.orphan_bytes = bytes;
                    }
                    Err(err) => {
                        self.status_note = Some(format!("扫描孤儿文件失败: {err}"));
                    }
                }
            }
            WorkerMessage::SearchLoaded {
                request_id,
                append,
                result,
            } => {
                if request_id != self.active_search_request {
                    return;
                }
                match result {
                    Ok(paged) => {
                        if append {
                            self.search_items.extend(paged.items);
                        } else {
                            self.search_items = paged.items;
                        }
                        self.search_total = paged.total;
                        self.search_page = paged.page;
                        self.search_error = None;
                        if self.active_view == CatalogView::Search {
                            let len = self.search_items.len();
                            self.ensure_selection(len);
                        }
                    }
                    Err(err) => {
                        self.search_error = Some(err);
                    }
                }
            }
            WorkerMessage::PopularLoaded { generation, result } => {
                if generation != self.channel_generation {
                    return;
                }
                self.loaded.popular = true;
                match result {
                    Ok(items) => {
                        self.popular_items = items;
                        self.popular_error = None;
                        if self.active_view == CatalogView::Popular {
                            let len = self.popular_items.len();
                            self.ensure_selection(len);
                        }
                    }
                    Err(err) => {
                        self.popular_error = Some(err);
                    }
                }
            }
            WorkerMessage::CategoriesLoaded { generation, result } => {
                if generation != self.channel_generation {
                    return;
                }
                self.loaded.categories = true;
                match result {
                    Ok(categories) => {
                        self.categories = categories;
                        self.selected_category = 0;
                        self.categories_error = None;
                        if self.active_view == CatalogView::Categories
                            && !self.categories.is_empty()
                        {
                            self.dispatch_search_for_active_view(1, false);
                        }
                    }
                    Err(err) => {
                        self.categories_error = Some(err);
                    }
                }
            }
            WorkerMessage::CategoryAppsLoaded {
                request_id,
                key,
                append,
                result,
            } => {
                if request_id != self.active_category_request {
                    return;
                }
                if self.active_category().is_some_and(|cat| cat.key != key) {
                    return;
                }
                match result {
                    Ok(paged) => {
                        if append {
                            self.category_items.extend(paged.items);
                        } else {
                            self.category_items = paged.items;
                        }
                        self.category_total = paged.total;
                        self.category_page = paged.page;
                        self.categories_error = None;
                        if self.active_view == CatalogView::Categories {
                            let len = self.category_items.len();
                            self.ensure_selection(len);
                        }
                    }
                    Err(err) => {
                        self.categories_error = Some(err);
                    }
                }
            }
            WorkerMessage::InstalledLoaded {
                request_id,
                all,
                result,
            } => {
                if request_id != self.active_installed_request {
                    return;
                }
                match result {
                    Ok(items) => {
                        if all {
                            self.installed_items_all = Some(items);
                        } else {
                            self.installed_items_store = Some(items);
                        }
                        if self.active_view == CatalogView::Installed {
                            let len = self.current_entries().len();
                            self.ensure_selection(len);
                        }
                    }
                    Err(err) => {
                        if all {
                            self.installed_items_all = Some(Vec::new());
                        } else {
                            self.installed_items_store = Some(Vec::new());
                        }
                        self.status_note = Some(format!("加载已装应用失败: {err}"));
                    }
                }
            }
            WorkerMessage::InjectableLoaded { result } => {
                self.loaded.injectable = true;
                match result {
                    Ok(items) => {
                        self.injectable_items = items;
                        self.injectable_error = None;
                        if self.active_view == CatalogView::Injectable {
                            let len = self.injectable_items.len();
                            self.ensure_selection(len);
                        }
                    }
                    Err(err) => {
                        self.injectable_error = Some(err);
                    }
                }
            }
            WorkerMessage::InjectUpdated { result } => match result {
                Ok(outcome) => {
                    let message = match outcome {
                        InjectUpdateOutcome::UpToDate { store_version } => {
                            format!("注入列表已是最新（QiuChenAppStore {store_version}）")
                        }
                        InjectUpdateOutcome::Updated {
                            store_version,
                            app_count,
                        } => {
                            self.loaded.injectable = false;
                            self.queue_command(WorkerCommand::ReloadLocalAndStartup);
                            format!(
                                "注入列表已更新（QiuChenAppStore {store_version}，{app_count} 个应用）"
                            )
                        }
                    };
                    self.show_info("更新注入列表", message);
                }
                Err(err) => {
                    self.show_info("更新注入列表失败", err);
                }
            },
            WorkerMessage::RulesSynced { result } => match result {
                Ok(outcome) => {
                    let message = match outcome {
                        RulesSyncOutcome::Saved { path, version } => {
                            if let Some(local) = self.local.as_ref().map(Arc::clone) {
                                self.checks.orphans = false;
                                self.queue_command(WorkerCommand::LoadOrphans { local });
                            }
                            format!("卸载规则已同步：{}\n版本：{version}", path.display())
                        }
                        RulesSyncOutcome::NoSubscribedRuleset => {
                            "云端没有已订阅的规则合集，已保留本地规则。".to_owned()
                        }
                    };
                    self.show_info("同步卸载规则", message);
                }
                Err(err) => {
                    self.show_info("同步卸载规则失败", err);
                }
            },
            WorkerMessage::DetailLoaded {
                request_id,
                target,
                result,
            } => {
                if let Modal::Detail(detail_modal) = &mut self.modal
                    && detail_modal.request_id == request_id
                    && detail_modal.target == target
                {
                    detail_modal.loading = false;
                    match result {
                        Ok(detail) => {
                            detail_modal.display_name.clone_from(&detail.item.name);
                            detail_modal.is_installed = detail.item.installed_version.is_some();
                            detail_modal
                                .installed_version
                                .clone_from(&detail.item.installed_version);
                            detail_modal.upgrade_version = self
                                .outdated_map
                                .get(&detail.item.bundle_id)
                                .map(|entry| entry.latest_version.clone())
                                .or_else(|| detail.item.upgrade_version.clone());
                            detail_modal.can_inject = detail
                                .item
                                .inject_method
                                .or_else(|| {
                                    self.local
                                        .as_ref()
                                        .and_then(|idx| idx.inject_method(&detail.item.bundle_id))
                                })
                                .is_some_and(|method| method != InjectMethod::Keygen);
                            let mut version_items = vec![VersionChoice::LatestStable];
                            version_items.extend(
                                detail
                                    .official_versions
                                    .iter()
                                    .cloned()
                                    .map(VersionChoice::Official),
                            );
                            detail_modal.version_items = version_items;
                            detail_modal.version_state.select(Some(0));
                            detail_modal.detail = Some(detail);
                            detail_modal.error = None;
                        }
                        Err(err) => {
                            detail_modal.error = Some(err);
                        }
                    }
                }
            }
            WorkerMessage::LoginFinished { username, result } => {
                let mut login_ok = false;
                if let Modal::Account(modal) = &mut self.modal {
                    modal.submitting = false;
                    match result {
                        Ok(()) => {
                            login_ok = true;
                            modal.password_input.reset();
                            modal.status_message = Some((format!("已登录：{username}"), false));
                        }
                        Err(err) => {
                            modal.status_message = Some((format!("登录失败：{err}"), true));
                        }
                    }
                }
                if login_ok {
                    self.username = Some(username);
                }
            }
            WorkerMessage::LogoutFinished { result } => match result {
                Ok(()) => {
                    self.username = None;
                    if let Modal::Account(modal) = &mut self.modal {
                        modal.submitting = false;
                        modal.status_message = Some(("已退出登录".to_owned(), false));
                    }
                }
                Err(err) => {
                    if let Modal::Account(modal) = &mut self.modal {
                        modal.submitting = false;
                        modal.status_message = Some((format!("退出失败：{err}"), true));
                    }
                }
            },
        }
    }

    /// Processes a single keyboard press or repeat event.
    pub(super) fn handle_key_event(&mut self, key: KeyEvent) -> AppAction {
        if key_binding::is_ctrl(key, 'c') {
            return AppAction::Abort;
        }

        if !matches!(self.modal, Modal::None) {
            return self.handle_modal_key(key);
        }

        if key_binding::is_ctrl(key, 'g') || key.code == KeyCode::Esc {
            return self.apply_or_quit();
        }
        if key.code == KeyCode::F(1) {
            self.toggle_pending_pane();
            return AppAction::Continue;
        }
        if key.code == KeyCode::F(2) {
            self.open_account_modal(AccountTab::Login, None);
            return AppAction::Continue;
        }
        if key_binding::is_ctrl(key, 'u') {
            self.toggle_upgrade_all();
            return AppAction::Continue;
        }
        if key_binding::is_ctrl(key, 'a') {
            self.toggle_clean_orphans();
            return AppAction::Continue;
        }
        if let Some(digit) = key_binding::view_digit(key, true)
            && let Some(view) = CatalogView::from_index(digit)
        {
            self.switch_view(view);
            return AppAction::Continue;
        }
        match key.code {
            KeyCode::Char('[') => {
                self.switch_view(self.active_view.prev());
                return AppAction::Continue;
            }
            KeyCode::Char(']') => {
                self.switch_view(self.active_view.next());
                return AppAction::Continue;
            }
            KeyCode::Tab => {
                self.cycle_focus(true);
                return AppAction::Continue;
            }
            KeyCode::BackTab => {
                self.cycle_focus(false);
                return AppAction::Continue;
            }
            _ => {}
        }
        if key_binding::is_ctrl(key, 'n') {
            self.turn_page(true);
            return AppAction::Continue;
        }
        if key_binding::is_ctrl(key, 'p') {
            self.turn_page(false);
            return AppAction::Continue;
        }

        match self.focus {
            FocusPane::Search => {
                self.handle_search_key(key);
                AppAction::Continue
            }
            FocusPane::Packages => self.handle_packages_key(key),
            FocusPane::Pending => self.handle_pending_key(key),
        }
    }

    fn apply_or_quit(&mut self) -> AppAction {
        if self.pending_ops.is_empty() {
            AppAction::Abort
        } else {
            AppAction::Apply(mem::take(&mut self.pending_ops))
        }
    }

    const fn cycle_focus(&mut self, forward: bool) {
        self.focus = match (self.focus, self.show_pending, forward) {
            (FocusPane::Search, _, true)
            | (FocusPane::Pending, _, false)
            | (FocusPane::Search, false, false) => FocusPane::Packages,
            (FocusPane::Packages, true, true) | (FocusPane::Search, true, false) => {
                FocusPane::Pending
            }
            (FocusPane::Packages, false, _)
            | (FocusPane::Packages, true, false)
            | (FocusPane::Pending, _, true) => FocusPane::Search,
        };
    }

    fn toggle_pending_pane(&mut self) {
        self.show_pending = !self.show_pending;
        if self.show_pending {
            self.sync_pending_selection();
        } else if self.focus == FocusPane::Pending {
            self.focus = FocusPane::Packages;
        }
    }

    fn push_pending(&mut self, op: PendingOp) {
        self.pending_ops.push(op);
        self.show_pending = true;
        self.pending_state
            .select(Some(self.pending_ops.len().saturating_sub(1)));
    }

    fn sync_pending_selection(&mut self) {
        if self.pending_ops.is_empty() {
            self.pending_state.select(None);
        } else {
            let max_idx = self.pending_ops.len().saturating_sub(1);
            let next = self
                .pending_state
                .selected()
                .map_or(0, |idx| idx.min(max_idx));
            self.pending_state.select(Some(next));
        }
    }

    fn toggle_upgrade_all(&mut self) {
        if let Some(pos) = self
            .pending_ops
            .iter()
            .position(|op| matches!(op, PendingOp::UpgradeAll { .. }))
        {
            self.pending_ops.remove(pos);
            self.sync_pending_visibility();
            return;
        }
        if self.checks.outdated && self.status_counts.upgradable == 0 {
            self.show_info("更新检查", "目前没有可用更新。");
            return;
        }
        self.push_pending(PendingOp::UpgradeAll { beta: false });
    }

    fn toggle_clean_orphans(&mut self) {
        if let Some(pos) = self
            .pending_ops
            .iter()
            .position(|op| matches!(op, PendingOp::CleanOrphans))
        {
            self.pending_ops.remove(pos);
            self.sync_pending_visibility();
            return;
        }
        if self.checks.orphans && self.status_counts.orphans == 0 {
            self.show_info("孤儿清理", "目前无需清理孤儿残留。");
            return;
        }
        self.push_pending(PendingOp::CleanOrphans);
    }

    fn sync_pending_visibility(&mut self) {
        if self.pending_ops.is_empty() {
            self.show_pending = false;
            self.pending_state.select(None);
            if self.focus == FocusPane::Pending {
                self.focus = FocusPane::Packages;
            }
        } else {
            self.sync_pending_selection();
        }
    }

    fn upsert_pending_for_package(&mut self, bundle_id: &str, op: PendingOp) {
        self.pending_ops
            .retain(|existing| !existing.matches_package(bundle_id));
        self.push_pending(op);
    }

    fn turn_page(&mut self, next: bool) {
        match self.active_view {
            CatalogView::Search => {
                if self.search_input.value().trim().is_empty() {
                    return;
                }
                if next && self.has_more_pages() {
                    self.dispatch_search_for_active_view(self.search_page + 1, false);
                } else if !next && self.search_page > 1 {
                    self.dispatch_search_for_active_view(self.search_page - 1, false);
                }
            }
            CatalogView::Categories => {
                if next && self.has_more_pages() {
                    self.dispatch_search_for_active_view(self.category_page + 1, false);
                } else if !next && self.category_page > 1 {
                    self.dispatch_search_for_active_view(self.category_page - 1, false);
                }
            }
            CatalogView::Popular | CatalogView::Installed | CatalogView::Injectable => {}
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Down => {
                self.focus = FocusPane::Packages;
                let len = self.current_entries().len();
                self.ensure_selection(len);
            }
            KeyCode::Enter => {
                self.pending_search_deadline = None;
                self.dispatch_search_for_active_view(1, false);
                self.focus = FocusPane::Packages;
            }
            _ => {
                if let Some(request) = key_binding::key_to_input_request(key)
                    && let Some(changed) = self.search_input.handle(request)
                    && changed.value
                {
                    if self.active_view == CatalogView::Search
                        && self.search_input.value().trim().is_empty()
                    {
                        self.pending_search_deadline = None;
                        self.search_items.clear();
                        self.search_total = 0;
                        self.search_page = 0;
                        self.search_error = None;
                        self.packages_state.select(None);
                    } else if matches!(
                        self.active_view,
                        CatalogView::Search | CatalogView::Categories
                    ) {
                        self.pending_search_deadline = Some(Instant::now() + SEARCH_DEBOUNCE);
                    }
                }
            }
        }
    }

    fn handle_packages_key(&mut self, key: KeyEvent) -> AppAction {
        if let Some(digit) = key_binding::view_digit(key, false)
            && let Some(view) = CatalogView::from_index(digit)
        {
            self.switch_view(view);
            return AppAction::Continue;
        }
        match key.code {
            KeyCode::Char('q') => {
                if self.pending_ops.is_empty() {
                    return AppAction::Abort;
                }
                self.modal = Modal::QuitConfirm;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let len = self.current_entries().len();
                match self.packages_state.selected() {
                    None | Some(0) => self.focus = FocusPane::Search,
                    Some(idx) => self
                        .packages_state
                        .select(Some(idx.saturating_sub(1).min(len.saturating_sub(1)))),
                }
            }
            KeyCode::Down | KeyCode::Char('j') => self.move_packages_down(1),
            KeyCode::PageDown => self.move_packages_down(PAGE_STEP),
            KeyCode::PageUp => {
                if let Some(idx) = self.packages_state.selected() {
                    self.packages_state
                        .select(Some(idx.saturating_sub(PAGE_STEP)));
                }
            }
            KeyCode::Left | KeyCode::Right => {
                if self.show_pending {
                    self.focus = FocusPane::Pending;
                    self.sync_pending_selection();
                } else if self.active_view == CatalogView::Categories {
                    self.shift_category(key.code == KeyCode::Right);
                }
            }
            KeyCode::Char('h' | '<') if self.active_view == CatalogView::Categories => {
                self.shift_category(false);
            }
            KeyCode::Char('l' | '>') if self.active_view == CatalogView::Categories => {
                self.shift_category(true);
            }
            KeyCode::Char('o') if self.active_view == CatalogView::Installed => {
                self.installed_filter = self.installed_filter.next();
                self.load_active_view_if_needed();
                let len = self.current_entries().len();
                self.ensure_selection(len);
            }
            KeyCode::Char('r') if self.active_view == CatalogView::Injectable => {
                self.queue_command(WorkerCommand::UpdateInjectList {
                    aria2c: self.aria2c.clone(),
                });
            }
            KeyCode::Char('s') if self.active_view == CatalogView::Injectable => {
                self.queue_command(WorkerCommand::SyncUninstallRules);
            }
            KeyCode::Char(' ') => self.toggle_selected_package(),
            KeyCode::Enter => self.open_selected_detail(),
            _ => {}
        }
        AppAction::Continue
    }

    fn move_packages_down(&mut self, step: usize) {
        let len = self.current_entries().len();
        if len == 0 {
            return;
        }
        let idx = self.packages_state.selected().unwrap_or(0);
        if idx + 1 >= len && self.has_more_pages() {
            let next_page = match self.active_view {
                CatalogView::Search => self.search_page + 1,
                CatalogView::Categories => self.category_page + 1,
                CatalogView::Popular | CatalogView::Installed | CatalogView::Injectable => return,
            };
            self.dispatch_search_for_active_view(next_page, true);
        } else {
            self.packages_state
                .select(Some(idx.saturating_add(step).min(len - 1)));
        }
    }

    fn shift_category(&mut self, forward: bool) {
        if self.categories.is_empty() {
            return;
        }
        let len = self.categories.len();
        self.selected_category = if forward {
            (self.selected_category + 1) % len
        } else {
            (self.selected_category + len - 1) % len
        };
        self.category_items.clear();
        self.category_total = 0;
        self.category_page = 0;
        self.packages_state.select(None);
        self.dispatch_search_for_active_view(1, false);
    }

    fn handle_pending_key(&mut self, key: KeyEvent) -> AppAction {
        if let Some(digit) = key_binding::view_digit(key, false)
            && let Some(view) = CatalogView::from_index(digit)
        {
            self.switch_view(view);
            return AppAction::Continue;
        }
        match key.code {
            KeyCode::Char('q') => {
                if self.pending_ops.is_empty() {
                    return AppAction::Abort;
                }
                self.modal = Modal::QuitConfirm;
            }
            KeyCode::Up | KeyCode::Char('k') => match self.pending_state.selected() {
                None | Some(0) => self.focus = FocusPane::Search,
                Some(idx) => self.pending_state.select(Some(idx.saturating_sub(1))),
            },
            KeyCode::Down | KeyCode::Char('j') => {
                if !self.pending_ops.is_empty() {
                    let max_idx = self.pending_ops.len().saturating_sub(1);
                    let next = self
                        .pending_state
                        .selected()
                        .map_or(0, |idx| idx.saturating_add(1).min(max_idx));
                    self.pending_state.select(Some(next));
                }
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l') => {
                self.focus = FocusPane::Packages;
            }
            KeyCode::Char(' ') | KeyCode::Delete | KeyCode::Backspace => {
                if let Some(idx) = self.pending_state.selected()
                    && idx < self.pending_ops.len()
                {
                    self.pending_ops.remove(idx);
                    self.sync_pending_visibility();
                }
            }
            _ => {}
        }
        AppAction::Continue
    }

    fn toggle_selected_package(&mut self) {
        let Some(selected) = self.packages_state.selected() else {
            return;
        };
        let entries = self.current_entries();
        let Some(entry) = entries.get(selected).copied() else {
            return;
        };
        let bundle_id = entry.bundle_id().to_owned();
        if let Some(pos) = self
            .pending_ops
            .iter()
            .position(|op| op.matches_package(&bundle_id))
        {
            self.pending_ops.remove(pos);
            self.sync_pending_visibility();
            return;
        }

        let op = match entry {
            ListEntryRef::Package(item) => match entry.status_badge(&self.outdated_map) {
                PackageStatusBadge::Upgrade => {
                    let outdated = self.outdated_map.get(&bundle_id);
                    let from_version = outdated
                        .map(|u| u.installed_version.clone())
                        .or_else(|| item.installed_version.clone())
                        .unwrap_or_default();
                    let to_version = outdated
                        .map(|u| u.latest_version.clone())
                        .or_else(|| item.upgrade_version.clone())
                        .unwrap_or_default();
                    PendingOp::Upgrade {
                        bundle_id: bundle_id.clone(),
                        display_name: item.name.clone(),
                        from_version,
                        to_version,
                        beta: false,
                        precracked: false,
                    }
                }
                PackageStatusBadge::Installed => PendingOp::Uninstall {
                    bundle_id,
                    display_name: item.name.clone(),
                },
                PackageStatusBadge::Available => PendingOp::Install {
                    target: bundle_id,
                    display_name: item.name.clone(),
                    version: None,
                    beta: false,
                    precracked: false,
                    language: None,
                    inject_after: false,
                },
            },
            ListEntryRef::Injectable(app) => {
                if !app.installed {
                    self.show_info("无法注入", "该应用尚未安装，无法直接注入。");
                    return;
                }
                if app.method == InjectMethod::Keygen {
                    self.show_info("无法注入", "该应用使用 keygen 方式，暂不支持自动注入。");
                    return;
                }
                PendingOp::Inject {
                    display_name: bundle_id.clone(),
                    bundle_id,
                    restore: false,
                }
            }
        };

        self.push_pending(op);
    }

    fn open_selected_detail(&mut self) {
        let Some(selected) = self.packages_state.selected() else {
            return;
        };
        let entries = self.current_entries();
        let Some(entry) = entries.get(selected).copied() else {
            return;
        };
        let target = entry.bundle_id().to_owned();
        let display_name = entry.display_name().to_owned();
        let can_inject = entry
            .inject_method(self.local.as_deref())
            .is_some_and(|method| method != InjectMethod::Keygen);
        let (is_installed, installed_version, upgrade_version) = match entry {
            ListEntryRef::Package(item) => (
                item.installed_version.is_some(),
                item.installed_version.clone(),
                self.outdated_map
                    .get(&target)
                    .map(|u| u.latest_version.clone())
                    .or_else(|| item.upgrade_version.clone()),
            ),
            ListEntryRef::Injectable(app) => (
                app.installed,
                self.local
                    .as_deref()
                    .and_then(|idx| idx.find_installed(&target))
                    .map(|inst| inst.version.clone()),
                self.outdated_map
                    .get(&target)
                    .map(|u| u.latest_version.clone()),
            ),
        };
        let request_id = self.alloc_request_id();
        let mut version_state = ListState::default();
        version_state.select(Some(0));

        let local = self.local.as_ref().map(Arc::clone);
        self.modal = Modal::Detail(Box::new(AppDetailModal {
            request_id,
            target: target.clone(),
            display_name,
            loading: local.is_some(),
            error: local
                .is_none()
                .then(|| "本地应用索引尚未就绪，请稍后重试。".to_owned()),
            detail: None,
            version_items: vec![VersionChoice::LatestStable],
            version_state,
            options: DetailOptions::default(),
            language_idx: 0,
            can_inject,
            is_installed,
            installed_version,
            upgrade_version,
        }));

        if let Some(local) = local {
            self.queue_command(WorkerCommand::LoadDetail {
                request_id,
                channel: self.channel.clone(),
                target,
                local,
            });
        }
    }

    fn open_account_modal(&mut self, tab: AccountTab, status_message: Option<(String, bool)>) {
        let channels = account::list_channels().unwrap_or_default();
        self.modal = Modal::Account(Box::new(AccountModal::new(tab, channels, status_message)));
    }

    fn handle_modal_key(&mut self, key: KeyEvent) -> AppAction {
        match &mut self.modal {
            Modal::None => AppAction::Continue,
            Modal::Info { .. } => {
                if matches!(
                    key.code,
                    KeyCode::Char('c' | 'C') | KeyCode::Esc | KeyCode::Enter
                ) {
                    self.modal = Modal::None;
                }
                AppAction::Continue
            }
            Modal::QuitConfirm => match key.code {
                KeyCode::Enter | KeyCode::Char('y' | 'Y') => self.apply_or_quit(),
                KeyCode::Char('d' | 'D') => AppAction::Abort,
                KeyCode::Esc => {
                    self.modal = Modal::None;
                    AppAction::Continue
                }
                _ => AppAction::Continue,
            },
            Modal::Detail(_) => self.handle_detail_modal_key(key),
            Modal::Account(_) => self.handle_account_modal_key(key),
        }
    }

    fn handle_detail_modal_key(&mut self, key: KeyEvent) -> AppAction {
        enum DetailOutcome {
            Stay,
            Close,
            OpenLogin,
            Queue(String, PendingOp),
        }

        let is_logged_in = self.username.is_some();
        let outcome = {
            let Modal::Detail(modal) = &mut self.modal else {
                return AppAction::Continue;
            };
            match key.code {
                KeyCode::Esc => DetailOutcome::Close,
                KeyCode::Up | KeyCode::Char('k') => {
                    modal.select_version_delta(-1);
                    DetailOutcome::Stay
                }
                KeyCode::Down => {
                    modal.select_version_delta(1);
                    DetailOutcome::Stay
                }
                KeyCode::Char('p') => {
                    if !modal.options.precracked && !is_logged_in {
                        DetailOutcome::OpenLogin
                    } else {
                        modal.options.precracked = !modal.options.precracked;
                        DetailOutcome::Stay
                    }
                }
                KeyCode::Char('b') => {
                    modal.options.beta = !modal.options.beta;
                    DetailOutcome::Stay
                }
                KeyCode::Char('l') => {
                    if modal.is_adobe() {
                        modal.language_idx = (modal.language_idx + 1) % ADOBE_LANGUAGES.len();
                    }
                    DetailOutcome::Stay
                }
                KeyCode::Char('j') => {
                    if modal.can_inject {
                        modal.options.inject_after = !modal.options.inject_after;
                    }
                    DetailOutcome::Stay
                }
                KeyCode::Char(' ') | KeyCode::Enter => {
                    DetailOutcome::Queue(modal.target.clone(), modal.build_queue_op())
                }
                KeyCode::Char('x') if modal.is_installed => DetailOutcome::Queue(
                    modal.target.clone(),
                    PendingOp::Uninstall {
                        bundle_id: modal.target.clone(),
                        display_name: modal.display_name.clone(),
                    },
                ),
                KeyCode::Char('i') if modal.is_installed && modal.can_inject => {
                    DetailOutcome::Queue(
                        modal.target.clone(),
                        PendingOp::Inject {
                            bundle_id: modal.target.clone(),
                            display_name: modal.display_name.clone(),
                            restore: false,
                        },
                    )
                }
                KeyCode::Char('R' | 'r')
                    if modal.is_installed
                        && modal.can_inject
                        && (matches!(key.code, KeyCode::Char('R'))
                            || key.modifiers.contains(KeyModifiers::SHIFT)) =>
                {
                    DetailOutcome::Queue(
                        modal.target.clone(),
                        PendingOp::Inject {
                            bundle_id: modal.target.clone(),
                            display_name: modal.display_name.clone(),
                            restore: true,
                        },
                    )
                }
                _ => DetailOutcome::Stay,
            }
        };

        match outcome {
            DetailOutcome::Stay => {}
            DetailOutcome::Close => self.modal = Modal::None,
            DetailOutcome::OpenLogin => self.open_account_modal(
                AccountTab::Login,
                Some(("预破解包需要先登录商店账号。".to_owned(), true)),
            ),
            DetailOutcome::Queue(target, op) => {
                self.modal = Modal::None;
                self.upsert_pending_for_package(&target, op);
            }
        }
        AppAction::Continue
    }

    fn handle_account_modal_key(&mut self, key: KeyEvent) -> AppAction {
        if key.code == KeyCode::Esc {
            let Modal::Account(modal) = &mut self.modal else {
                return AppAction::Continue;
            };
            if modal.adding_channel {
                modal.adding_channel = false;
                modal.channel_name_input.reset();
                modal.channel_url_input.reset();
                modal.channel_field = ChannelFormField::Name;
            } else {
                self.modal = Modal::None;
            }
            return AppAction::Continue;
        }

        let tab = match &self.modal {
            Modal::Account(modal) => modal.tab,
            _ => return AppAction::Continue,
        };
        if key.code == KeyCode::Tab {
            if let Modal::Account(modal) = &mut self.modal
                && !modal.adding_channel
            {
                modal.tab = match modal.tab {
                    AccountTab::Login => AccountTab::Channels,
                    AccountTab::Channels => AccountTab::Login,
                };
                modal.status_message = None;
            }
            return AppAction::Continue;
        }

        match tab {
            AccountTab::Login => self.handle_login_tab_key(key),
            AccountTab::Channels => self.handle_channels_tab_key(key),
        }
        AppAction::Continue
    }

    fn handle_login_tab_key(&mut self, key: KeyEvent) {
        if key_binding::is_ctrl(key, 'd') {
            if let Modal::Account(modal) = &mut self.modal {
                if modal.submitting {
                    return;
                }
                modal.submitting = true;
                modal.status_message = Some(("正在退出登录...".to_owned(), false));
            }
            self.queue_command(WorkerCommand::Logout);
            return;
        }

        let mut submit_creds = None;
        if let Modal::Account(modal) = &mut self.modal {
            if modal.submitting {
                return;
            }
            match key.code {
                KeyCode::Up | KeyCode::Down => {
                    modal.active_field = match modal.active_field {
                        AccountField::Username => AccountField::Password,
                        AccountField::Password => AccountField::Username,
                    };
                }
                KeyCode::Enter => {
                    if modal.active_field == AccountField::Username {
                        modal.active_field = AccountField::Password;
                    } else {
                        let username = modal.username_input.value().trim().to_owned();
                        let password = modal.password_input.value().to_owned();
                        if username.is_empty() || password.is_empty() {
                            modal.status_message =
                                Some(("用户名和密码均不能为空。".to_owned(), true));
                        } else {
                            modal.submitting = true;
                            modal.status_message = Some(("正在登录...".to_owned(), false));
                            submit_creds = Some((username, password));
                        }
                    }
                }
                _ => {
                    if let Some(request) = key_binding::key_to_input_request(key) {
                        match modal.active_field {
                            AccountField::Username => {
                                modal.username_input.handle(request);
                            }
                            AccountField::Password => {
                                modal.password_input.handle(request);
                            }
                        }
                    }
                }
            }
        }
        if let Some((username, password)) = submit_creds {
            self.queue_command(WorkerCommand::Login { username, password });
        }
    }

    fn handle_channels_tab_key(&mut self, key: KeyEvent) {
        let mut switched_to = None;
        if let Modal::Account(modal) = &mut self.modal {
            if modal.adding_channel {
                handle_add_channel_form_key(modal, key);
                return;
            }
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    if let Some(idx) = modal.channel_state.selected() {
                        modal.channel_state.select(Some(idx.saturating_sub(1)));
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if !modal.channels.is_empty() {
                        let max_idx = modal.channels.len().saturating_sub(1);
                        let next = modal
                            .channel_state
                            .selected()
                            .map_or(0, |idx| idx.saturating_add(1).min(max_idx));
                        modal.channel_state.select(Some(next));
                    }
                }
                KeyCode::Char('a') => {
                    modal.adding_channel = true;
                    modal.channel_field = ChannelFormField::Name;
                    modal.status_message = None;
                }
                KeyCode::Char('d') => switched_to = remove_selected_channel(modal),
                KeyCode::Enter | KeyCode::Char(' ') => {
                    switched_to = activate_selected_channel(modal);
                }
                _ => {}
            }
        }
        if let Some(channel) = switched_to {
            self.switch_channel(channel);
        }
    }
}

fn handle_add_channel_form_key(modal: &mut AccountModal, key: KeyEvent) {
    match key.code {
        KeyCode::Up | KeyCode::Down | KeyCode::Tab => {
            modal.channel_field = match modal.channel_field {
                ChannelFormField::Name => ChannelFormField::BaseUrl,
                ChannelFormField::BaseUrl => ChannelFormField::Name,
            };
        }
        KeyCode::Enter => {
            if modal.channel_field == ChannelFormField::Name {
                modal.channel_field = ChannelFormField::BaseUrl;
                return;
            }
            let name = modal.channel_name_input.value().trim().to_owned();
            let url = modal.channel_url_input.value().trim().to_owned();
            match account::add_channel(&name, &url) {
                Ok(()) => {
                    modal.channels = account::list_channels().unwrap_or_default();
                    let idx = modal
                        .channels
                        .iter()
                        .position(|ch| ch.name == name)
                        .unwrap_or(0);
                    modal.channel_state.select(Some(idx));
                    modal.adding_channel = false;
                    modal.channel_name_input.reset();
                    modal.channel_url_input.reset();
                    modal.channel_field = ChannelFormField::Name;
                    modal.status_message = Some((format!("已添加渠道：{name}"), false));
                }
                Err(err) => {
                    modal.status_message = Some((format!("添加渠道失败：{err:#}"), true));
                }
            }
        }
        _ => {
            if let Some(request) = key_binding::key_to_input_request(key) {
                match modal.channel_field {
                    ChannelFormField::Name => {
                        modal.channel_name_input.handle(request);
                    }
                    ChannelFormField::BaseUrl => {
                        modal.channel_url_input.handle(request);
                    }
                }
            }
        }
    }
}

fn remove_selected_channel(modal: &mut AccountModal) -> Option<String> {
    let idx = modal.channel_state.selected()?;
    let entry = modal.channels.get(idx)?;
    if entry.builtin {
        modal.status_message = Some(("内置默认渠道不能删除。".to_owned(), true));
        return None;
    }
    let name = entry.name.clone();
    match account::remove_channel(&name) {
        Ok(()) => {
            modal.channels = account::list_channels().unwrap_or_default();
            let active = modal
                .channels
                .iter()
                .find(|ch| ch.active)
                .map(|ch| ch.name.clone());
            if modal.channels.is_empty() {
                modal.channel_state.select(None);
            } else {
                modal
                    .channel_state
                    .select(Some(idx.min(modal.channels.len() - 1)));
            }
            modal.status_message = Some((format!("已删除渠道：{name}"), false));
            active
        }
        Err(err) => {
            modal.status_message = Some((format!("删除渠道失败：{err:#}"), true));
            None
        }
    }
}

fn activate_selected_channel(modal: &mut AccountModal) -> Option<String> {
    let idx = modal.channel_state.selected()?;
    let name = modal.channels.get(idx)?.name.clone();
    match account::set_active_channel(&name) {
        Ok(()) => {
            modal.channels = account::list_channels().unwrap_or_default();
            modal.status_message = Some((format!("已切换至渠道：{name}"), false));
            Some(name)
        }
        Err(err) => {
            modal.status_message = Some((format!("切换渠道失败：{err:#}"), true));
            None
        }
    }
}
