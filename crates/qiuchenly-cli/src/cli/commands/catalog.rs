//! Handlers for store catalog search, browsing, listing, and update checks.

use anyhow::Result;

use super::super::args::PageArgs;
use crate::console::table;
use crate::service::catalog;

pub(crate) async fn search(query: &str, page: PageArgs, channel: &str) -> Result<()> {
    let local = catalog::load_local_index()?;
    let paged = catalog::search(channel, query, page.page, page.limit, &local).await?;
    table::print_search_results(&paged);

    Ok(())
}

pub(crate) async fn categories(
    key: Option<&str>,
    query: Option<&str>,
    page: PageArgs,
    channel: &str,
) -> Result<()> {
    if let Some(key) = key {
        let local = catalog::load_local_index()?;
        let paged =
            catalog::category_apps(channel, key, query, page.page, page.limit, &local).await?;
        table::print_category_apps(&paged);
    } else {
        let list = catalog::categories(channel).await?;
        table::print_categories(&list);
    }

    Ok(())
}

pub(crate) async fn info(app: &str, all_versions: bool, channel: &str) -> Result<()> {
    let local = catalog::load_local_index()?;
    let detail = catalog::app_detail(channel, app, &local).await?;
    table::print_app_detail(&detail, all_versions);

    Ok(())
}

pub(crate) async fn list(all: bool, channel: &str) -> Result<()> {
    let local = catalog::load_local_index()?;
    let items = catalog::list_installed(channel, all, &local).await?;
    table::print_installed_list(&items);

    Ok(())
}

pub(crate) async fn outdated(targets: &[String], beta: bool, channel: &str) -> Result<()> {
    let local = catalog::load_local_index()?;
    let updates = catalog::check_outdated(channel, targets, beta, &local).await?;
    table::print_outdated(&updates);

    Ok(())
}

pub(crate) async fn popular(channel: &str) -> Result<()> {
    let local = catalog::load_local_index()?;
    let items = catalog::popular(channel, &local).await?;
    table::print_popular(&items);

    Ok(())
}
