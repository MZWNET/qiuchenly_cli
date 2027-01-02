//! Handlers for managing named store API channels.

use anyhow::Result;

use crate::console::{style, table};
use crate::service::account;

pub(crate) fn list() -> Result<()> {
    let entries = account::list_channels()?;
    table::print_channels(&entries);

    Ok(())
}

pub(crate) fn add(name: &str, base_url: &str) -> Result<()> {
    account::add_channel(name, base_url)?;
    println!("已添加渠道 {}", style::sanitize_single_line(name));

    Ok(())
}

pub(crate) fn remove(name: &str) -> Result<()> {
    account::remove_channel(name)?;
    println!("已移除渠道 {}", style::sanitize_single_line(name));

    Ok(())
}

pub(crate) fn use_channel(name: &str) -> Result<()> {
    account::set_active_channel(name)?;
    println!("已切换默认渠道至 {}", style::sanitize_single_line(name));

    Ok(())
}
