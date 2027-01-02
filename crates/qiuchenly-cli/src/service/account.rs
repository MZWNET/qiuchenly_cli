//! Account session and named API channel management services.

use anyhow::{Result, bail};
use qiuchenly_core::config::{self, DEFAULT_BASE, DEFAULT_CHANNEL};
use qiuchenly_store::account as store_account;
use reqwest::Url;

/// Configured store API channel together with active and built-in flags.
#[derive(Debug, Clone)]
pub(crate) struct ChannelEntry {
    /// Channel identifier passed via `--channel` or saved as `active_channel`.
    pub(crate) name: String,
    /// Normalized HTTP(S) base URL without a trailing slash.
    pub(crate) base_url: String,
    /// Whether this channel is currently selected as the default active channel.
    pub(crate) active: bool,
    /// Whether this entry is the built-in official channel.
    pub(crate) builtin: bool,
}

fn normalize_base_url(raw: &str) -> Result<String> {
    let url = Url::parse(raw)?;
    match url.scheme() {
        "http" | "https" => {}
        scheme => bail!("渠道地址仅支持 http 或 https：{scheme}"),
    }
    if url.query().is_some() || url.fragment().is_some() {
        bail!("渠道地址不能包含查询参数或片段");
    }

    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// Returns the username cached in local configuration without contacting the server.
///
/// # Errors
///
/// Returns an error if loading the configuration file fails.
pub(crate) fn current_username() -> Result<Option<String>> {
    Ok(config::load()?.username)
}

/// Authenticates against the store API and persists the returned credentials.
///
/// # Errors
///
/// Returns an error if authentication fails or persisting configuration fails.
pub(crate) async fn login(username: &str, password: &str) -> Result<()> {
    store_account::login(username, password)
        .await
        .map_err(Into::into)
}

/// Clears saved store account credentials from local configuration.
///
/// # Errors
///
/// Returns an error if loading or saving the configuration file fails.
pub(crate) fn logout() -> Result<()> {
    store_account::logout().map_err(Into::into)
}

/// Resolves the effective channel name using an optional CLI override.
///
/// # Errors
///
/// Returns an error if loading the configuration file fails.
pub(crate) fn active_channel(override_channel: Option<&str>) -> Result<String> {
    let cfg = config::load()?;
    Ok(cfg.effective_channel(override_channel).to_owned())
}

/// Lists the built-in official channel followed by configured custom channels.
///
/// # Errors
///
/// Returns an error if loading the configuration file fails.
pub(crate) fn list_channels() -> Result<Vec<ChannelEntry>> {
    let cfg = config::load()?;
    let active = cfg.effective_channel(None);
    let mut entries = Vec::with_capacity(1 + cfg.channels.len());
    entries.push(ChannelEntry {
        name: DEFAULT_CHANNEL.to_owned(),
        base_url: DEFAULT_BASE.to_owned(),
        active: active == DEFAULT_CHANNEL,
        builtin: true,
    });
    for (name, base_url) in &cfg.channels {
        entries.push(ChannelEntry {
            name: name.clone(),
            base_url: base_url.clone(),
            active: active == name,
            builtin: false,
        });
    }

    Ok(entries)
}

/// Registers a new custom API channel in local configuration.
///
/// # Errors
///
/// Returns an error if `name` is built-in or already exists, `base_url` is invalid, or loading or
/// saving configuration fails.
pub(crate) fn add_channel(name: &str, base_url: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        bail!("渠道名称不能为空且不能包含控制字符");
    }
    if name == DEFAULT_CHANNEL {
        bail!("{DEFAULT_CHANNEL} 为内置渠道，不能添加");
    }
    let mut cfg = config::load()?;
    if cfg.channels.contains_key(name) {
        bail!("渠道 {name} 已存在");
    }
    let base = normalize_base_url(base_url)?;
    cfg.channels.insert(name.to_owned(), base);
    config::save(&cfg)?;

    Ok(())
}

/// Removes a custom API channel, clearing `active_channel` if it pointed to that channel.
///
/// # Errors
///
/// Returns an error if `name` is built-in or unknown, or if loading or saving configuration fails.
pub(crate) fn remove_channel(name: &str) -> Result<()> {
    if name == DEFAULT_CHANNEL {
        bail!("{DEFAULT_CHANNEL} 为内置渠道，不能移除");
    }
    let mut cfg = config::load()?;
    if cfg.channels.remove(name).is_none() {
        bail!("未知渠道：{name}");
    }
    if cfg.active_channel.as_deref() == Some(name) {
        cfg.active_channel = None;
    }
    config::save(&cfg)?;

    Ok(())
}

/// Persists `name` as the default active store API channel.
///
/// # Errors
///
/// Returns an error if `name` is unknown or if loading or saving configuration fails.
pub(crate) fn set_active_channel(name: &str) -> Result<()> {
    let mut cfg = config::load()?;
    cfg.channel_base(name)?;
    cfg.active_channel = if name == DEFAULT_CHANNEL {
        None
    } else {
        Some(name.to_owned())
    };
    config::save(&cfg)?;

    Ok(())
}
