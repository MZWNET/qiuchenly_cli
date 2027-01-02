//! Shared state models, modal states, and message types for the interactive TUI.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use qiuchenly_inject::{InjectMethod, InjectUpdateOutcome, InjectableApp};
use qiuchenly_store::catalog::{AppVersion, Category};
use qiuchenly_uninstall::rules::RulesSyncOutcome;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::ListState;
use tui_input::Input;

use crate::service::account::ChannelEntry;
use crate::service::catalog::{
    AppDetail, CatalogItem, LocalIndex, PackageStatusBadge, PagedItems, UpgradeEntry,
};
use crate::service::transaction::PendingOp;

/// Supported Adobe installer language codes cycled in the detail modal.
pub(super) const ADOBE_LANGUAGES: [&str; 6] =
    ["zh_CN", "en_US", "ja_JP", "ko_KR", "de_DE", "fr_FR"];

/// Default number of items requested per catalog search or category page.
pub(super) const PAGE_LIMIT: u32 = 20;

/// Highlight color matching `oma`'s slate selection bar when terminal colors are enabled.
const SELECTION_BG: Color = Color::Rgb(59, 64, 70);

/// Background rendering strategy adapting selection and bar highlights for `NO_COLOR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BgRenderMode {
    /// Renders highlights with an explicit RGB background color.
    Color(Color),
    /// Renders highlights using reverse video attributes without color codes.
    Reverse,
}

impl BgRenderMode {
    /// Selects color or reverse-video highlighting based on whether terminal colors are enabled.
    pub(super) const fn from_colors_enabled(enabled: bool) -> Self {
        if enabled {
            Self::Color(SELECTION_BG)
        } else {
            Self::Reverse
        }
    }

    /// Returns the style applied to the active row in list widgets.
    pub(super) const fn highlight_style(self) -> Style {
        match self {
            Self::Color(color) => Style::new().bg(color),
            Self::Reverse => Style::new().add_modifier(Modifier::REVERSED),
        }
    }

    /// Returns the style applied to the top header status bar.
    pub(super) const fn bar_style(self) -> Style {
        match self {
            Self::Color(_) => Style::new().fg(Color::Black).bg(Color::White),
            Self::Reverse => Style::new().add_modifier(Modifier::REVERSED),
        }
    }

    /// Returns a foreground color when colors are enabled, otherwise [`Color::Reset`].
    pub(super) const fn fg(self, color: Color) -> Color {
        match self {
            Self::Color(_) => color,
            Self::Reverse => Color::Reset,
        }
    }
}

/// Active keyboard focus pane in the main layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FocusPane {
    /// Search input bar above the package list.
    Search,
    /// Primary catalog or installed package list.
    Packages,
    /// Side queue listing staged transaction operations.
    Pending,
}

/// Top-level catalog views selectable via number keys, `Alt+1..5`, or `[`/`]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CatalogView {
    /// Store-wide search view with welcome screen when empty.
    Search,
    /// Popular downloads ranking.
    Popular,
    /// Category dictionary and filtered app listing.
    Categories,
    /// Locally installed applications enriched with update state.
    Installed,
    /// Applications listed in the cached Hayaku injection config.
    Injectable,
}

impl CatalogView {
    /// All views in tab display order.
    pub(super) const ALL: [Self; 5] = [
        Self::Search,
        Self::Popular,
        Self::Categories,
        Self::Installed,
        Self::Injectable,
    ];

    /// Short Chinese label displayed in the view tab bar.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Search => "搜索",
            Self::Popular => "热门排行",
            Self::Categories => "分类浏览",
            Self::Installed => "已装/更新",
            Self::Injectable => "可注入",
        }
    }

    /// Compact tab label used on narrow terminals.
    pub(super) const fn short_label(self) -> &'static str {
        match self {
            Self::Search => "搜索",
            Self::Popular => "热门",
            Self::Categories => "分类",
            Self::Installed => "已装",
            Self::Injectable => "注入",
        }
    }

    /// Zero-based index matching [`Self::ALL`].
    pub(super) const fn index(self) -> usize {
        match self {
            Self::Search => 0,
            Self::Popular => 1,
            Self::Categories => 2,
            Self::Installed => 3,
            Self::Injectable => 4,
        }
    }

    /// Converts a zero-based digit index into a view, if in range.
    pub(super) const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Search),
            1 => Some(Self::Popular),
            2 => Some(Self::Categories),
            3 => Some(Self::Installed),
            4 => Some(Self::Injectable),
            _ => None,
        }
    }

    /// Returns the next view, wrapping around to [`Self::Search`].
    pub(super) const fn next(self) -> Self {
        match self {
            Self::Search => Self::Popular,
            Self::Popular => Self::Categories,
            Self::Categories => Self::Installed,
            Self::Installed => Self::Injectable,
            Self::Injectable => Self::Search,
        }
    }

    /// Returns the previous view, wrapping around to [`Self::Injectable`].
    pub(super) const fn prev(self) -> Self {
        match self {
            Self::Search => Self::Injectable,
            Self::Popular => Self::Search,
            Self::Categories => Self::Popular,
            Self::Installed => Self::Categories,
            Self::Injectable => Self::Installed,
        }
    }
}

/// Filter cycle applied in [`CatalogView::Installed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InstalledFilter {
    /// Only installed apps matching the active store catalog.
    Store,
    /// All locally installed `.app` bundles.
    All,
    /// Only locally installed apps with a newer store release.
    Upgradable,
}

impl InstalledFilter {
    /// Display label for the pane title.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Store => "商店应用",
            Self::All => "全部本地",
            Self::Upgradable => "仅可更新",
        }
    }

    /// Advances to the next filter state.
    pub(super) const fn next(self) -> Self {
        match self {
            Self::Store => Self::All,
            Self::All => Self::Upgradable,
            Self::Upgradable => Self::Store,
        }
    }
}

/// Borrowed entry reference shown in the main packages list without cloning per frame.
#[derive(Debug, Clone, Copy)]
pub(super) enum ListEntryRef<'a> {
    /// Store or installed application metadata.
    Package(&'a CatalogItem),
    /// Entry from the cached Hayaku injection list.
    Injectable(&'a InjectableApp),
}

impl ListEntryRef<'_> {
    /// Returns the bundle identifier or package target identifier.
    pub(super) fn bundle_id(&self) -> &str {
        match self {
            Self::Package(item) => &item.bundle_id,
            Self::Injectable(app) => &app.bundle_id,
        }
    }

    /// Returns the display name for labels and pending queue entries.
    pub(super) fn display_name(&self) -> &str {
        match self {
            Self::Package(item) => &item.name,
            Self::Injectable(app) => &app.bundle_id,
        }
    }

    /// Computes the effective status badge, folding in background update checks.
    pub(super) fn status_badge(
        self,
        outdated: &HashMap<String, UpgradeEntry>,
    ) -> PackageStatusBadge {
        match self {
            Self::Package(item) => {
                if outdated.contains_key(&item.bundle_id) || item.upgrade_version.is_some() {
                    PackageStatusBadge::Upgrade
                } else {
                    item.status_badge()
                }
            }
            Self::Injectable(app) => {
                if outdated.contains_key(&app.bundle_id) {
                    PackageStatusBadge::Upgrade
                } else if app.installed {
                    PackageStatusBadge::Installed
                } else {
                    PackageStatusBadge::Available
                }
            }
        }
    }

    /// Returns the known injection method when available.
    pub(super) fn inject_method(self, local: Option<&LocalIndex>) -> Option<InjectMethod> {
        match self {
            Self::Package(item) => item
                .inject_method
                .or_else(|| local.and_then(|idx| idx.inject_method(&item.bundle_id))),
            Self::Injectable(app) => Some(app.method),
        }
    }
}

/// Selectable version entry inside [`AppDetailModal`].
#[derive(Debug, Clone)]
pub(super) enum VersionChoice {
    /// Automatic latest release selection (respecting the beta toggle).
    LatestStable,
    /// Specific official release from the store version list.
    Official(AppVersion),
}

/// Completion flags for startup background scans.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct StartupChecks {
    /// Whether the outdated check has completed for the active channel.
    pub(super) outdated: bool,
    /// Whether the orphan leftover scan has completed.
    pub(super) orphans: bool,
}

/// Completion flags for lazy-loaded catalog views.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct LoadedViews {
    /// Whether popular downloads have finished loading for the current channel.
    pub(super) popular: bool,
    /// Whether categories have finished loading for the current channel.
    pub(super) categories: bool,
    /// Whether the cached injectable list has been queried.
    pub(super) injectable: bool,
}

/// User-togglable install options inside [`AppDetailModal`].
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct DetailOptions {
    /// Whether beta releases are included during automatic version selection.
    pub(super) beta: bool,
    /// Whether to download the pre-cracked package instead of the official one.
    pub(super) precracked: bool,
    /// Whether to run Hayaku injection after installing.
    pub(super) inject_after: bool,
}

/// State for the app detail and install-options modal.
#[derive(Debug)]
pub(super) struct AppDetailModal {
    /// Request identifier used to ignore stale async detail responses.
    pub(super) request_id: u64,
    /// Bundle ID or Adobe SAP code being inspected.
    pub(super) target: String,
    /// Initial or fetched display name.
    pub(super) display_name: String,
    /// Whether the background `app_detail` call is still running.
    pub(super) loading: bool,
    /// Error message when detail loading fails.
    pub(super) error: Option<String>,
    /// Loaded detail payload from the store and Adobe resolvers.
    pub(super) detail: Option<Box<AppDetail>>,
    /// Selectable versions shown in the modal list.
    pub(super) version_items: Vec<VersionChoice>,
    /// Active selection state for [`Self::version_items`].
    pub(super) version_state: ListState,
    /// Install options toggled in the modal.
    pub(super) options: DetailOptions,
    /// Index into [`ADOBE_LANGUAGES`].
    pub(super) language_idx: usize,
    /// Whether the target is locally injectable via a supported non-keygen method.
    pub(super) can_inject: bool,
    /// Whether the target is already installed locally.
    pub(super) is_installed: bool,
    /// Installed version string when known.
    pub(super) installed_version: Option<String>,
    /// Latest available upgrade version when known.
    pub(super) upgrade_version: Option<String>,
}

impl AppDetailModal {
    /// Returns whether the loaded detail resolves to an Adobe Creative Cloud product.
    pub(super) fn is_adobe(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|detail| detail.adobe.is_some())
    }

    /// Returns the currently selected Adobe language code.
    pub(super) const fn selected_language(&self) -> &'static str {
        ADOBE_LANGUAGES[self.language_idx]
    }

    /// Returns the currently selected version entry.
    pub(super) fn selected_version(&self) -> Option<&VersionChoice> {
        self.version_state
            .selected()
            .and_then(|idx| self.version_items.get(idx))
    }

    /// Updates `self.version_state` within bounds.
    pub(super) fn select_version_delta(&mut self, delta: isize) {
        if self.version_items.is_empty() {
            self.version_state.select(None);
            return;
        }
        let current = self.version_state.selected().unwrap_or(0);
        let max_idx = self.version_items.len().saturating_sub(1);
        let next = if delta.is_negative() {
            current.saturating_sub(delta.unsigned_abs())
        } else {
            current.saturating_add(delta.cast_unsigned()).min(max_idx)
        };
        self.version_state.select(Some(next));
    }

    /// Builds the [`PendingOp`] corresponding to the current modal options.
    pub(super) fn build_queue_op(&self) -> PendingOp {
        let explicit_version = match self.selected_version() {
            Some(VersionChoice::Official(ver)) => Some(ver.version.clone()),
            Some(VersionChoice::LatestStable) | None => None,
        };
        let is_adobe = self.is_adobe();
        let language = is_adobe.then(|| self.selected_language().to_owned());
        let inject_after = self.can_inject && self.options.inject_after;

        // Emit Upgrade only when no option would be dropped that only Install carries.
        if explicit_version.is_none()
            && !inject_after
            && !is_adobe
            && let (Some(from_version), Some(to_version)) =
                (&self.installed_version, &self.upgrade_version)
        {
            return PendingOp::Upgrade {
                bundle_id: self.target.clone(),
                display_name: self.display_name.clone(),
                from_version: from_version.clone(),
                to_version: to_version.clone(),
                beta: self.options.beta,
                precracked: self.options.precracked,
            };
        }

        PendingOp::Install {
            target: self.target.clone(),
            display_name: self.display_name.clone(),
            version: explicit_version,
            beta: self.options.beta,
            precracked: self.options.precracked,
            language,
            inject_after,
        }
    }
}

/// Active tab inside [`AccountModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AccountTab {
    /// Username/password sign-in and logout controls.
    Login,
    /// Store API channel selection and management.
    Channels,
}

/// Focused text field inside the login tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AccountField {
    /// Username text input.
    Username,
    /// Masked password text input.
    Password,
}

/// Focused text field inside the inline channel-add form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChannelFormField {
    /// Channel short name.
    Name,
    /// Compatible API base URL.
    BaseUrl,
}

/// State for the `F2` account and channel modal.
#[derive(Debug)]
pub(super) struct AccountModal {
    /// Currently visible modal tab.
    pub(super) tab: AccountTab,
    /// Username input state.
    pub(super) username_input: Input,
    /// Password input state (masked on render).
    pub(super) password_input: Input,
    /// Active login field.
    pub(super) active_field: AccountField,
    /// Whether a login or logout request is currently running.
    pub(super) submitting: bool,
    /// Feedback message paired with whether it represents an error.
    pub(super) status_message: Option<(String, bool)>,
    /// Loaded store channel entries.
    pub(super) channels: Vec<ChannelEntry>,
    /// Active selection state inside [`Self::channels`].
    pub(super) channel_state: ListState,
    /// Whether the inline add-channel form is active.
    pub(super) adding_channel: bool,
    /// Channel name input for the add form.
    pub(super) channel_name_input: Input,
    /// Channel base URL input for the add form.
    pub(super) channel_url_input: Input,
    /// Active field inside the add-channel form.
    pub(super) channel_field: ChannelFormField,
}

impl AccountModal {
    /// Constructs a modal pre-populated with `channels` and an optional feedback message.
    pub(super) fn new(
        tab: AccountTab,
        channels: Vec<ChannelEntry>,
        status_message: Option<(String, bool)>,
    ) -> Self {
        let mut channel_state = ListState::default();
        if !channels.is_empty() {
            let active_idx = channels.iter().position(|ch| ch.active).unwrap_or(0);
            channel_state.select(Some(active_idx));
        }
        Self {
            tab,
            username_input: Input::default(),
            password_input: Input::default(),
            active_field: AccountField::Username,
            submitting: false,
            status_message,
            channels,
            channel_state,
            adding_channel: false,
            channel_name_input: Input::default(),
            channel_url_input: Input::default(),
            channel_field: ChannelFormField::Name,
        }
    }
}

/// Active overlay modal rendered above the main layout.
#[derive(Debug)]
pub(super) enum Modal {
    /// No modal overlay is open.
    None,
    /// Application detail and install options modal.
    Detail(Box<AppDetailModal>),
    /// Account login and channel management modal.
    Account(Box<AccountModal>),
    /// Single-message confirmation popup dismissed with `c` or `Esc`.
    Info {
        /// Popup header title.
        title: String,
        /// Popup message body.
        message: String,
    },
    /// Confirmation popup shown when pressing `q` with staged operations.
    QuitConfirm,
}

/// Outcome returned by [`super::app::App::handle_key_event`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AppAction {
    /// Keep running the TUI loop.
    Continue,
    /// Exit the TUI and execute the staged transaction operations.
    Apply(Vec<PendingOp>),
    /// Exit the TUI without applying any staged operations.
    Abort,
}

/// Background request emitted by [`crate::tui::app::App`] and dispatched by [`crate::tui::worker`].
#[derive(Debug)]
pub(super) enum WorkerCommand {
    /// Loads the local app index and active account username.
    ReloadLocalAndStartup,
    /// Checks all locally installed apps for available store updates.
    LoadOutdated {
        /// Active API channel name.
        channel: String,
        /// Channel generation to drop stale results after a channel switch.
        generation: u64,
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Scans for orphaned leftover files against a previously loaded local index.
    LoadOrphans {
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Queries store search results for the active query and page.
    Search {
        /// Monotonic request ID to discard stale results.
        request_id: u64,
        /// Active API channel name.
        channel: String,
        /// Search query string.
        query: String,
        /// One-based page index.
        page: u32,
        /// Whether to append results to the existing list.
        append: bool,
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Loads the popular downloads ranking.
    LoadPopular {
        /// Active API channel name.
        channel: String,
        /// Channel generation guard.
        generation: u64,
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Loads the store category dictionary.
    LoadCategories {
        /// Active API channel name.
        channel: String,
        /// Channel generation guard.
        generation: u64,
    },
    /// Loads paginated apps for one category and optional filter query.
    LoadCategoryApps {
        /// Monotonic request ID to discard stale results.
        request_id: u64,
        /// Active API channel name.
        channel: String,
        /// Selected category key.
        key: String,
        /// Optional in-category filter query.
        query: Option<String>,
        /// One-based page index.
        page: u32,
        /// Whether to append results to the existing list.
        append: bool,
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Loads installed apps filtered either to the store catalog or all local bundles.
    LoadInstalled {
        /// Monotonic request ID to discard stale results.
        request_id: u64,
        /// Active API channel name.
        channel: String,
        /// Whether to include apps outside the store catalog.
        all: bool,
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Lists applications in the cached Hayaku injection configuration.
    LoadInjectable {
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Downloads and updates the cached Hayaku injection list via `aria2c`.
    UpdateInjectList {
        /// Path to the `aria2c` executable.
        aria2c: PathBuf,
    },
    /// Syncs subscribed uninstall rules from the store.
    SyncUninstallRules,
    /// Loads store metadata, official versions, and optional Adobe summary for one app.
    LoadDetail {
        /// Monotonic request ID matching [`AppDetailModal::request_id`].
        request_id: u64,
        /// Active API channel name.
        channel: String,
        /// Bundle identifier or Adobe SAP code.
        target: String,
        /// Shared local app index snapshot.
        local: Arc<LocalIndex>,
    },
    /// Authenticates against the store account API.
    Login {
        /// Account username.
        username: String,
        /// Account password.
        password: String,
    },
    /// Logs out of the stored account session.
    Logout,
}

/// Asynchronous results streamed back from [`crate::tui::worker`] to the UI thread.
#[derive(Debug)]
pub(super) enum WorkerMessage {
    /// Result of initial or refreshed local index and username loading.
    StartupLoaded {
        /// Scanned local application index or error description.
        local: Result<Arc<LocalIndex>, String>,
        /// Active signed-in username or error description.
        username: Result<Option<String>, String>,
    },
    /// Result of background update checking across installed apps.
    OutdatedLoaded {
        /// Channel generation from the originating command.
        generation: u64,
        /// Discovered upgrades or error description.
        result: Result<Vec<UpgradeEntry>, String>,
    },
    /// Result of background orphan leftover scanning.
    OrphansLoaded {
        /// Pair of `(deletable_count, reclaimable_bytes)` or error description.
        result: Result<(usize, u64), String>,
    },
    /// Result of a store catalog search request.
    SearchLoaded {
        /// Originating request ID.
        request_id: u64,
        /// Whether items should be appended instead of replacing existing items.
        append: bool,
        /// Returned page or error description.
        result: Result<PagedItems, String>,
    },
    /// Result of loading popular apps.
    PopularLoaded {
        /// Channel generation guard.
        generation: u64,
        /// Popular catalog items or error description.
        result: Result<Vec<CatalogItem>, String>,
    },
    /// Result of loading categories.
    CategoriesLoaded {
        /// Channel generation guard.
        generation: u64,
        /// Category entries or error description.
        result: Result<Vec<Category>, String>,
    },
    /// Result of loading apps in a category.
    CategoryAppsLoaded {
        /// Originating request ID.
        request_id: u64,
        /// Category key the response belongs to.
        key: String,
        /// Whether items should be appended.
        append: bool,
        /// Returned page or error description.
        result: Result<PagedItems, String>,
    },
    /// Result of loading installed apps.
    InstalledLoaded {
        /// Originating request ID.
        request_id: u64,
        /// Whether the result contains all local apps or store matches only.
        all: bool,
        /// Installed catalog entries or error description.
        result: Result<Vec<CatalogItem>, String>,
    },
    /// Result of listing cached injectable apps.
    InjectableLoaded {
        /// Injectable entries or error description.
        result: Result<Vec<InjectableApp>, String>,
    },
    /// Result of updating the cached Hayaku injection list.
    InjectUpdated {
        /// Update outcome or error description.
        result: Result<InjectUpdateOutcome, String>,
    },
    /// Result of syncing subscribed uninstall rules.
    RulesSynced {
        /// Sync outcome or error description.
        result: Result<RulesSyncOutcome, String>,
    },
    /// Result of loading app detail metadata for the detail modal.
    DetailLoaded {
        /// Originating request ID.
        request_id: u64,
        /// Target identifier requested.
        target: String,
        /// Loaded detail or error description.
        result: Result<Box<AppDetail>, String>,
    },
    /// Result of an account login attempt.
    LoginFinished {
        /// Submitted username.
        username: String,
        /// Success or formatted error description.
        result: Result<(), String>,
    },
    /// Result of an account logout attempt.
    LogoutFinished {
        /// Success or formatted error description.
        result: Result<(), String>,
    },
}
