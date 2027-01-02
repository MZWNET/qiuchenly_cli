//! Background worker tasks bridging blocking disk scans and async store calls to the TUI.

use std::path::PathBuf;
use std::sync::Arc;

use qiuchenly_core::transfer::aria2::Downloader;
use tokio::sync::mpsc::UnboundedSender;

use super::state::{PAGE_LIMIT, WorkerCommand, WorkerMessage};
use crate::service::catalog::LocalIndex;
use crate::service::{account, catalog};

/// Formats an `anyhow::Error` chain compactly for popup or status display.
fn format_error(error: &anyhow::Error) -> String {
    format!("{error:#}")
}

/// Spawns initial local app index and account username loading so frame 1 can draw immediately.
pub(super) fn spawn_startup(tx: &UnboundedSender<WorkerMessage>) {
    let tx = tx.clone();
    drop(tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(|| {
            let local = catalog::load_local_index()
                .map(Arc::new)
                .map_err(|err| format_error(&err));
            let username = account::current_username().map_err(|err| format_error(&err));
            (local, username)
        })
        .await;

        let (local, username) = match result {
            Ok(pair) => pair,
            Err(err) => (
                Err(format!("读取本地应用索引失败: {err}")),
                Err(format!("读取账号状态失败: {err}")),
            ),
        };
        drop(tx.send(WorkerMessage::StartupLoaded { local, username }));
    }));
}

/// Spawns an asynchronous worker task for one [`WorkerCommand`].
pub(super) fn spawn_command(tx: &UnboundedSender<WorkerMessage>, command: WorkerCommand) {
    let tx = tx.clone();
    match command {
        WorkerCommand::ReloadLocalAndStartup => spawn_startup(&tx),
        WorkerCommand::LoadOutdated {
            channel,
            generation,
            local,
        } => spawn_outdated(tx, channel, generation, local),
        WorkerCommand::LoadOrphans { local } => spawn_orphans(tx, local),
        WorkerCommand::Search {
            request_id,
            channel,
            query,
            page,
            append,
            local,
        } => spawn_search(tx, request_id, channel, query, page, append, local),
        WorkerCommand::LoadPopular {
            channel,
            generation,
            local,
        } => spawn_popular(tx, channel, generation, local),
        WorkerCommand::LoadCategories {
            channel,
            generation,
        } => spawn_categories(tx, channel, generation),
        WorkerCommand::LoadCategoryApps {
            request_id,
            channel,
            key,
            query,
            page,
            append,
            local,
        } => spawn_category_apps(tx, request_id, channel, key, query, page, append, local),
        WorkerCommand::LoadInstalled {
            request_id,
            channel,
            all,
            local,
        } => spawn_installed(tx, request_id, channel, all, local),
        WorkerCommand::LoadInjectable { local } => spawn_injectable(tx, local),
        WorkerCommand::UpdateInjectList { aria2c } => spawn_update_inject_list(tx, aria2c),
        WorkerCommand::SyncUninstallRules => spawn_sync_rules(tx),
        WorkerCommand::LoadDetail {
            request_id,
            channel,
            target,
            local,
        } => spawn_detail(tx, request_id, channel, target, local),
        WorkerCommand::Login { username, password } => spawn_login(tx, username, password),
        WorkerCommand::Logout => spawn_logout(tx),
    }
}

fn spawn_outdated(
    tx: UnboundedSender<WorkerMessage>,
    channel: String,
    generation: u64,
    local: Arc<LocalIndex>,
) {
    drop(tokio::spawn(async move {
        let result = catalog::check_outdated(&channel, &[], false, &local)
            .await
            .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::OutdatedLoaded { generation, result }));
    }));
}

fn spawn_orphans(tx: UnboundedSender<WorkerMessage>, local: Arc<LocalIndex>) {
    drop(tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            let plan = qiuchenly_uninstall::plan_orphans_for(local.installed_apps())?;
            let count = plan.deletable_indices().len();
            let bytes = plan.total_deletable_bytes();
            Ok::<_, anyhow::Error>((count, bytes))
        })
        .await
        .map_err(|err| format!("孤儿扫描任务失败: {err}"))
        .and_then(|inner| inner.map_err(|err| format_error(&err)));
        drop(tx.send(WorkerMessage::OrphansLoaded { result }));
    }));
}

fn spawn_search(
    tx: UnboundedSender<WorkerMessage>,
    request_id: u64,
    channel: String,
    query: String,
    page: u32,
    append: bool,
    local: Arc<LocalIndex>,
) {
    drop(tokio::spawn(async move {
        let result = catalog::search(&channel, &query, page, PAGE_LIMIT, &local)
            .await
            .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::SearchLoaded {
            request_id,
            append,
            result,
        }));
    }));
}

fn spawn_popular(
    tx: UnboundedSender<WorkerMessage>,
    channel: String,
    generation: u64,
    local: Arc<LocalIndex>,
) {
    drop(tokio::spawn(async move {
        let result = catalog::popular(&channel, &local)
            .await
            .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::PopularLoaded { generation, result }));
    }));
}

fn spawn_categories(tx: UnboundedSender<WorkerMessage>, channel: String, generation: u64) {
    drop(tokio::spawn(async move {
        let result = catalog::categories(&channel)
            .await
            .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::CategoriesLoaded { generation, result }));
    }));
}

#[expect(
    clippy::too_many_arguments,
    reason = "matches the paginated category request parameters without adding a wrapper struct"
)]
fn spawn_category_apps(
    tx: UnboundedSender<WorkerMessage>,
    request_id: u64,
    channel: String,
    key: String,
    query: Option<String>,
    page: u32,
    append: bool,
    local: Arc<LocalIndex>,
) {
    drop(tokio::spawn(async move {
        let result =
            catalog::category_apps(&channel, &key, query.as_deref(), page, PAGE_LIMIT, &local)
                .await
                .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::CategoryAppsLoaded {
            request_id,
            key,
            append,
            result,
        }));
    }));
}

fn spawn_installed(
    tx: UnboundedSender<WorkerMessage>,
    request_id: u64,
    channel: String,
    all: bool,
    local: Arc<LocalIndex>,
) {
    drop(tokio::spawn(async move {
        let result = catalog::list_installed(&channel, all, &local)
            .await
            .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::InstalledLoaded {
            request_id,
            all,
            result,
        }));
    }));
}

fn spawn_injectable(tx: UnboundedSender<WorkerMessage>, local: Arc<LocalIndex>) {
    drop(tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            qiuchenly_inject::list_supported(local.installed_apps()).map_err(|err| err.to_string())
        })
        .await
        .map_err(|err| format!("加载可注入列表失败: {err}"))
        .and_then(|inner| inner);
        drop(tx.send(WorkerMessage::InjectableLoaded { result }));
    }));
}

fn spawn_update_inject_list(tx: UnboundedSender<WorkerMessage>, aria2c: PathBuf) {
    drop(tokio::spawn(async move {
        let downloader = Downloader::new(aria2c);
        let result = qiuchenly_inject::update(&downloader)
            .await
            .map_err(|err| err.to_string());
        drop(tx.send(WorkerMessage::InjectUpdated { result }));
    }));
}

fn spawn_sync_rules(tx: UnboundedSender<WorkerMessage>) {
    drop(tokio::spawn(async move {
        let result = qiuchenly_uninstall::rules::sync()
            .await
            .map_err(|err| err.to_string());
        drop(tx.send(WorkerMessage::RulesSynced { result }));
    }));
}

fn spawn_detail(
    tx: UnboundedSender<WorkerMessage>,
    request_id: u64,
    channel: String,
    target: String,
    local: Arc<LocalIndex>,
) {
    drop(tokio::spawn(async move {
        let result = catalog::app_detail(&channel, &target, &local)
            .await
            .map(Box::new)
            .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::DetailLoaded {
            request_id,
            target,
            result,
        }));
    }));
}

fn spawn_login(tx: UnboundedSender<WorkerMessage>, username: String, password: String) {
    drop(tokio::spawn(async move {
        let result = account::login(&username, &password)
            .await
            .map_err(|err| format_error(&err));
        drop(tx.send(WorkerMessage::LoginFinished { username, result }));
    }));
}

fn spawn_logout(tx: UnboundedSender<WorkerMessage>) {
    drop(tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(account::logout)
            .await
            .map_err(|err| format!("退出登录失败: {err}"))
            .and_then(|inner| inner.map_err(|err| format_error(&err)));
        drop(tx.send(WorkerMessage::LogoutFinished { result }));
    }));
}
