//! Handlers for store catalog search, browsing, listing, and update checks.

use std::collections::HashSet;
use std::iter;
use std::sync::Arc;

use anyhow::{Result, bail};
use qiuchenly_core::config::DEFAULT_CHANNEL;
use qiuchenly_core::macos::apps;
use qiuchenly_store::catalog::{self, GuiUpdate};
use qiuchenly_store::client::Client;
use tokio::task::JoinSet;

use super::super::args::PageArgs;

const GUI_BUNDLE_ID: &str = "com.qiuchenly.hayaku.gui";
const MAX_CONCURRENT_REQUESTS: usize = 8;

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

fn truncate(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        truncated.push('…');
    }

    truncated
}

pub(crate) async fn search(query: &str, page: PageArgs, channel: &str) -> Result<()> {
    let client = Client::from_channel(channel)?;
    let result = client.search(query, page.page, page.limit).await?;
    println!("共 {} 条结果（第 {} 页）", result.total, page.page);
    for entry in result.list {
        println!(
            "{:<45} {:<30} {}",
            entry.bundle_id,
            truncate(&entry.name, 28),
            entry.category.first().map_or("-", String::as_str)
        );
    }

    Ok(())
}

pub(crate) async fn categories(
    key: Option<&str>,
    query: Option<&str>,
    page: PageArgs,
    channel: &str,
) -> Result<()> {
    let client = Client::from_channel(channel)?;
    if let Some(key) = key {
        let result = client
            .category_apps(key, page.page, page.limit, query)
            .await?;
        println!("共 {} 个应用（第 {} 页）", result.total, page.page);
        for app in result.list {
            println!(
                "{:<45} {:<30} ★{:.1} ({})",
                app.bundle_id,
                truncate(&app.app_name, 28),
                app.rating,
                app.rating_count
            );
        }
    } else {
        for category in client.categories().await? {
            println!("{:<45} {}", category.key, category.name);
        }
    }

    Ok(())
}

pub(crate) async fn info(app: &str, all_versions: bool, channel: &str) -> Result<()> {
    let client = Client::from_channel(channel)?;
    let bundle_id = catalog::resolve_bundle_id(&client, app).await?;
    let result = client.search(&bundle_id, 1, 20).await?;
    if let Some(entry) = result
        .list
        .into_iter()
        .find(|entry| entry.bundle_id == bundle_id)
    {
        println!("名称:      {}", entry.name);
        println!("bundleId:  {}", entry.bundle_id);
        println!("seriesId:  {}", entry.series_id);
        if !entry.developer.is_empty() {
            println!("开发者:    {}", entry.developer.join(", "));
        }
        if !entry.category.is_empty() {
            println!("分类:      {}", entry.category.join(", "));
        }
        if !entry.architecture.is_empty() {
            println!("架构:      {}", entry.architecture.join(", "));
        }
        if !entry.introduction.is_empty() {
            println!("简介:");
            for line in entry.introduction.lines() {
                println!("  {line}");
            }
        }
    } else {
        println!("云端目录中未找到 {bundle_id}");
    }
    if let Some(local) = apps::scan_installed_apps()?
        .into_iter()
        .find(|local| local.bundle_id == bundle_id)
    {
        println!("\n本地安装:  {}", local.path.display());
        println!("本地版本:  {}", local.version);
    }
    let versions = client.app_versions(&bundle_id).await?;
    if !versions.is_empty() {
        println!("\n官方版本:");
        let count = if all_versions { versions.len() } else { 5 };
        for version in versions.iter().take(count) {
            println!(
                "  {:<12} {}{}",
                version.version,
                if version.beta { "(beta) " } else { "" },
                version.url
            );
        }
    }

    Ok(())
}

pub(crate) async fn list(all: bool, channel: &str) -> Result<()> {
    let installed = apps::scan_installed_apps()?;
    let matches = if all {
        None
    } else {
        let client = Arc::new(Client::from_channel(channel)?);
        let bundle_ids: Vec<String> = installed.iter().map(|app| app.bundle_id.clone()).collect();
        Some(
            fetch_in_order(bundle_ids.len(), |index| {
                let client = Arc::clone(&client);
                let bundle_id = bundle_ids[index].clone();
                async move {
                    let result = client.search(&bundle_id, 1, 20).await?;
                    Ok(result.list.iter().any(|entry| entry.bundle_id == bundle_id))
                }
            })
            .await?,
        )
    };
    let mut shown = 0;
    if let Some(matches) = matches {
        for (app, found) in installed.iter().zip(matches) {
            if !found? {
                continue;
            }
            println!(
                "{:<45} {:<28} {}",
                app.bundle_id,
                truncate(&app.name, 26),
                app.version
            );
            shown += 1;
        }
    } else {
        for app in &installed {
            println!(
                "{:<45} {:<28} {}",
                app.bundle_id,
                truncate(&app.name, 26),
                app.version
            );
            shown += 1;
        }
    }
    if shown == 0 {
        println!("没有匹配的应用");
    } else {
        println!("共 {shown} 个");
    }

    Ok(())
}

pub(crate) async fn outdated(targets: &[String], beta: bool, channel: &str) -> Result<()> {
    let installed = apps::scan_installed_apps()?;
    let client = Client::from_channel(channel)?;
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
    let filtered: Vec<_> = installed
        .iter()
        .filter(|app| !selected || selected_bundle_ids.contains(app.bundle_id.as_str()))
        .collect();
    let client = Arc::new(client);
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
    let mut shown = 0;
    for (app, outcome) in filtered.into_iter().zip(outcomes) {
        match outcome? {
            OutdatedCheck::Gui(update) => {
                if update.has_update {
                    match update.latest_package {
                        Some(package) => {
                            println!("{}  {} -> {}", app.bundle_id, app.version, package.version);
                        }
                        None => println!("{}  {} -> 有新版本可用", app.bundle_id, app.version),
                    }
                    shown += 1;
                }
            }
            OutdatedCheck::Versions(versions) => {
                let Some(latest) = catalog::select_release(&versions, None, beta) else {
                    if selected {
                        if versions.is_empty() {
                            bail!("{} 没有官方版本信息", app.bundle_id);
                        }
                        bail!("{} 没有稳定版本，使用 --beta 可包含测试版", app.bundle_id);
                    }
                    continue;
                };
                if catalog::is_newer(&app.version, &latest.version)? {
                    println!(
                        "{}  {} -> {}  {}",
                        app.bundle_id, app.version, latest.version, latest.url
                    );
                    shown += 1;
                }
            }
        }
    }
    if shown == 0 {
        println!("没有可用更新");
    }

    Ok(())
}

enum OutdatedCheck {
    Gui(GuiUpdate),
    Versions(Vec<catalog::AppVersion>),
}

pub(crate) async fn popular(channel: &str) -> Result<()> {
    let client = Client::from_channel(channel)?;
    for app in client.popular().await? {
        println!(
            "{:<6} {:<40} {:<30} {}",
            app.download_count,
            app.bundle_id,
            truncate(&app.app_name, 28),
            app.version
        );
    }

    Ok(())
}
