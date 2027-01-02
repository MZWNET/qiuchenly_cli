//! Hayaku injection configuration loading, caching, and dylib discovery.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::{env, fs, slice};

use qiuchenly_core::config as core_config;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{InjectError, Result};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct AppConfig {
    #[serde(rename = "packageName")]
    pub(super) package_name: StringList,
    #[serde(default, rename = "helperFile")]
    pub(super) helper_file: Option<StringList>,
    #[serde(default, rename = "appBaseLocate")]
    pub(super) app_base_locate: Option<String>,
    #[serde(default, rename = "bridgeFile")]
    pub(super) bridge_file: Option<String>,
    #[serde(default, rename = "injectFile")]
    pub(super) inject_file: Option<String>,
    #[serde(default, rename = "supportVersion")]
    support_version: Option<Vec<String>>,
    #[serde(default, rename = "supportSubVersion")]
    support_sub_version: Option<Vec<String>>,
    #[serde(default, rename = "needCopyToAppDir")]
    pub(super) need_copy_to_app_dir: Option<bool>,
    #[serde(default, rename = "deepSignApp")]
    pub(super) deep_sign_app: Option<bool>,
    #[serde(default, rename = "noSignTarget")]
    pub(super) no_sign_target: Option<bool>,
    #[serde(default, rename = "disableLibraryValidate")]
    pub(super) disable_library_validate: Option<bool>,
    #[serde(default)]
    pub(super) entitlements: Option<String>,
    #[serde(default, rename = "dylibSelect")]
    pub(super) dylib_select: Option<String>,
    #[serde(default, rename = "linkAbility")]
    pub(super) link_ability: Option<String>,
    #[serde(default)]
    pub(super) tccutil: Option<Value>,
    #[serde(default, rename = "keygen")]
    pub(super) keygen: Option<bool>,
}

impl AppConfig {
    #[must_use]
    pub(super) fn matches(&self, bundle_id: &str) -> bool {
        self.package_name.values().iter().any(|pattern| {
            pattern.strip_suffix('*').map_or_else(
                || bundle_id == pattern,
                |prefix| bundle_id.starts_with(prefix),
            )
        })
    }

    #[must_use]
    pub(super) fn allows_version(&self, version: &str) -> bool {
        let prefix_allowed = self.support_version.as_ref().is_none_or(|versions| {
            versions.is_empty() || versions.iter().any(|prefix| version.starts_with(prefix))
        });
        let suffix_allowed = self.support_sub_version.as_ref().is_none_or(|versions| {
            versions.is_empty() || versions.iter().any(|suffix| version.ends_with(suffix))
        });

        prefix_allowed && suffix_allowed
    }

    pub(super) const fn method(&self) -> crate::InjectMethod {
        if matches!(self.keygen, Some(true)) {
            crate::InjectMethod::Keygen
        } else if self.link_ability.is_some() {
            crate::InjectMethod::LinkAbility
        } else {
            crate::InjectMethod::Dylib
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum StringList {
    One(String),
    Many(Vec<String>),
}

impl StringList {
    #[must_use]
    pub(super) const fn values(&self) -> &[String] {
        match self {
            Self::One(value) => slice::from_ref(value),
            Self::Many(values) => values.as_slice(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct InjectConfig {
    #[serde(default, rename = "AppList")]
    pub(super) app_list: Vec<AppConfig>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct CachedInjectList {
    #[serde(rename = "storeVersion")]
    pub(super) store_version: String,
    pub(super) config: InjectConfig,
}

fn cached_path() -> Result<PathBuf> {
    Ok(core_config::config_dir()?.join("inject-list.json"))
}

pub(super) fn load_cached() -> Result<Option<CachedInjectList>> {
    let path = cached_path()?;
    let data = match fs::read(&path) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(InjectError::io(format!("读取 {}", path.display()), error)),
    };

    serde_json::from_slice(&data)
        .map(Some)
        .map_err(|source| InjectError::json_parse(path, source))
}

pub(super) fn save_cached(cached: &CachedInjectList) -> Result<()> {
    let path = cached_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| InjectError::io(format!("创建 {}", parent.display()), error))?;
    }
    let data = serde_json::to_string_pretty(cached).map_err(InjectError::JsonSerialize)?;
    fs::write(&path, data)
        .map_err(|error| InjectError::io(format!("写入 {}", path.display()), error))
}

pub(super) fn load() -> Result<InjectConfig> {
    let override_path = env::var_os("HAYAKU_CONFIG").map(PathBuf::from);
    let default_paths = [
        Path::new("/Library/Application Support/Hayaku/config.json"),
        Path::new("/Library/Application Support/Hayaku/active/config.json"),
        Path::new(
            "/Library/Application Support/Hayaku/HayakuDaemon.app/Contents/Resources/config.json",
        ),
        Path::new(
            "/Applications/QiuChenAppStore.app/Contents/Resources/HayakuDaemon.app/Contents/Resources/config.json",
        ),
    ];
    for path in override_path.as_deref().into_iter().chain(default_paths) {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(InjectError::io(format!("读取 {}", path.display()), error)),
        };

        return serde_json::from_slice(&data)
            .map_err(|source| InjectError::json_parse(path, source));
    }

    Err(InjectError::ConfigNotFound)
}

pub(super) fn find_dylib_source() -> Result<PathBuf> {
    if let Some(path) = env::var_os("HAYAKU_INJECT_DYLIB") {
        let path = PathBuf::from(path);
        if path.exists() {
            return Ok(path);
        }
    }
    for base in [
        "/Library/Application Support/Hayaku",
        "/Applications/QiuChenAppStore.app/Contents/Resources",
    ] {
        let path =
            PathBuf::from(base).join("HayakuDaemon.app/Contents/Resources/tool/CoreInject.dylib");
        if path.exists() {
            return Ok(path);
        }
    }

    Err(InjectError::DylibNotFound)
}
