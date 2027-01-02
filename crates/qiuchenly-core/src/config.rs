//! Persistent CLI configuration stored under `~/.config/qiuchenly/config.json`.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::{CoreError, Result};

/// Built-in default API channel name.
pub const DEFAULT_CHANNEL: &str = "default";

/// Base URL for [`DEFAULT_CHANNEL`].
pub const DEFAULT_BASE: &str = "https://api1.xkji.com/api/v1";

/// User configuration persisted in `config.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    /// Active access token for authenticated requests.
    #[serde(default)]
    pub token: Option<String>,
    /// Refresh token used to renew expired access tokens.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Signed-in account username.
    #[serde(default)]
    pub username: Option<String>,
    /// Optional override directory for downloaded packages.
    #[serde(default)]
    pub download_dir: Option<String>,
    /// Custom API channels mapped from name to base URL.
    #[serde(default)]
    pub channels: BTreeMap<String, String>,
    /// Active API channel name selected for default requests.
    #[serde(default)]
    pub active_channel: Option<String>,
}

impl Config {
    /// Returns `override_channel` if provided, [`Self::active_channel`] when it equals
    /// [`DEFAULT_CHANNEL`] or exists in [`Self::channels`], or [`DEFAULT_CHANNEL`].
    #[must_use]
    pub fn effective_channel<'a>(&'a self, override_channel: Option<&'a str>) -> &'a str {
        if let Some(channel) = override_channel {
            return channel;
        }
        self.active_channel
            .as_deref()
            .filter(|name| *name == DEFAULT_CHANNEL || self.channels.contains_key(*name))
            .unwrap_or(DEFAULT_CHANNEL)
    }

    /// Resolves the base URL for `name`, returning [`DEFAULT_BASE`] for [`DEFAULT_CHANNEL`].
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::UnknownChannel`] when `name` is neither [`DEFAULT_CHANNEL`] nor
    /// present in [`Self::channels`].
    pub fn channel_base(&self, name: &str) -> Result<&str> {
        if name == DEFAULT_CHANNEL {
            return Ok(DEFAULT_BASE);
        }
        self.channels
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| CoreError::UnknownChannel {
                name: name.to_owned(),
            })
    }
}

/// Returns the Qiuchenly configuration directory (`~/.config/qiuchenly`).
///
/// # Errors
///
/// Returns [`CoreError::HomeDirUnavailable`] if the user home directory cannot be resolved.
pub fn config_dir() -> Result<PathBuf> {
    Ok(dirs::home_dir()
        .ok_or(CoreError::HomeDirUnavailable)?
        .join(".config")
        .join("qiuchenly"))
}

/// Returns the path to `config.json` inside [`config_dir`].
///
/// # Errors
///
/// Returns [`CoreError::HomeDirUnavailable`] if the user home directory cannot be resolved.
pub fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.json"))
}

/// Loads [`Config`] from disk, returning [`Config::default`] when `config.json` does not exist.
///
/// # Errors
///
/// Returns an error if the config path cannot be resolved, reading fails for a reason other than
/// `NotFound`, or the JSON content is invalid.
pub fn load() -> Result<Config> {
    let path = config_path()?;
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(error) => return Err(CoreError::io(format!("读取 {}", path.display()), error)),
    };
    Ok(serde_json::from_str(&raw)?)
}

/// Serializes and atomically writes `cfg` to [`config_path`] with restricted file permissions,
/// creating parent directories as needed.
///
/// # Errors
///
/// Returns an error if the config path cannot be resolved, serialization fails, or creating the
/// directory or writing the file fails.
pub fn save(cfg: &Config) -> Result<()> {
    let path = config_path()?;
    write_config(&path, cfg)
}

fn write_config(path: &Path, cfg: &Config) -> Result<()> {
    let serialized = serde_json::to_string_pretty(cfg)?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| CoreError::io(format!("创建目录 {}", parent.display()), error))?;
    // NamedTempFile uses mode 0600 on Unix so credentials are never briefly world-readable.
    let mut temp = NamedTempFile::new_in(parent)
        .map_err(|error| CoreError::io(format!("创建临时文件 {}", parent.display()), error))?;
    temp.write_all(serialized.as_bytes())
        .map_err(|error| CoreError::io(format!("写入 {}", path.display()), error))?;
    temp.persist(path)
        .map_err(|error| CoreError::io(format!("写入 {}", path.display()), error.error))?;
    Ok(())
}

/// Returns the effective download directory from `cfg` or falls back to the user's Downloads
/// directory.
#[must_use]
pub fn download_dir(cfg: &Config) -> PathBuf {
    if let Some(dir) = &cfg.download_dir {
        return PathBuf::from(dir);
    }
    dirs::download_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Downloads")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_default_custom_and_unknown_channels() {
        let mut cfg = Config::default();
        cfg.channels
            .insert("mirror".to_owned(), "https://mirror.example/api".to_owned());

        assert_eq!(cfg.channel_base(DEFAULT_CHANNEL).unwrap(), DEFAULT_BASE);
        assert_eq!(
            cfg.channel_base("mirror").unwrap(),
            "https://mirror.example/api"
        );
        let err = cfg.channel_base("missing").unwrap_err();
        assert_eq!(
            err.to_string(),
            "未知渠道：missing，请先运行 qiuchenly channel add"
        );
    }

    #[test]
    fn prefers_configured_download_dir() {
        let cfg = Config {
            download_dir: Some("/tmp/custom-downloads".to_owned()),
            ..Config::default()
        };
        assert_eq!(download_dir(&cfg), PathBuf::from("/tmp/custom-downloads"));
    }

    #[cfg(unix)]
    #[test]
    fn writes_config_atomically_with_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let cfg = Config {
            token: Some("secret-token".to_owned()),
            ..Config::default()
        };
        write_config(&path, &cfg).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let parsed: Config = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(parsed.token.as_deref(), Some("secret-token"));
    }

    #[test]
    fn effective_channel_prefers_override_then_valid_active_then_default() {
        let mut cfg = Config {
            active_channel: Some("mirror".to_owned()),
            ..Config::default()
        };
        assert_eq!(cfg.effective_channel(Some("custom")), "custom");
        assert_eq!(cfg.effective_channel(None), DEFAULT_CHANNEL);

        cfg.channels
            .insert("mirror".to_owned(), "https://mirror.example/api".to_owned());
        assert_eq!(cfg.effective_channel(None), "mirror");
        assert_eq!(
            cfg.effective_channel(Some(DEFAULT_CHANNEL)),
            DEFAULT_CHANNEL
        );

        cfg.active_channel = Some(DEFAULT_CHANNEL.to_owned());
        assert_eq!(cfg.effective_channel(None), DEFAULT_CHANNEL);

        cfg.active_channel = None;
        assert_eq!(cfg.effective_channel(None), DEFAULT_CHANNEL);
    }

    #[test]
    fn active_channel_round_trips_and_defaults_to_none() {
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.active_channel, None);

        let cfg = Config {
            active_channel: Some("mirror".to_owned()),
            ..Config::default()
        };
        let encoded = serde_json::to_string(&cfg).unwrap();
        let decoded: Config = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.active_channel.as_deref(), Some("mirror"));
    }
}
