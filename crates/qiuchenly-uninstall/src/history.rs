//! Persistence and display for `uninstall-history.json`.

use std::{fs, io};

use chrono::Utc;
use qiuchenly_core::config;
use serde::{Deserialize, Serialize};

use crate::error::{Result, UninstallError};

const HISTORY_FILE: &str = "uninstall-history.json";
const MAX_HISTORY_ENTRIES: usize = 100;

#[derive(Serialize, Deserialize)]
pub(crate) struct HistoryEntry {
    pub(crate) created_at: String,
    pub(crate) app: Option<String>,
    pub(crate) deleted_count: usize,
    pub(crate) failed_count: usize,
    pub(crate) skipped_count: usize,
    pub(crate) freed_bytes: u64,
}

impl HistoryEntry {
    pub(crate) fn new(
        app: Option<&str>,
        deleted_count: usize,
        failed_count: usize,
        freed_bytes: u64,
    ) -> Self {
        Self {
            created_at: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            app: app.map(str::to_owned),
            deleted_count,
            failed_count,
            skipped_count: 0,
            freed_bytes,
        }
    }
}

fn load() -> Result<Vec<HistoryEntry>> {
    let path = config::config_dir()?.join(HISTORY_FILE);
    match fs::read_to_string(&path) {
        Ok(raw) => Ok(serde_json::from_str(&raw)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(UninstallError::io(
            format!("读取 {} 失败", path.display()),
            error,
        )),
    }
}

pub(crate) fn append(entry: HistoryEntry) -> Result<()> {
    let mut history = load()?;
    history.insert(0, entry);
    history.truncate(MAX_HISTORY_ENTRIES);
    let dir = config::config_dir()?;
    fs::create_dir_all(&dir)
        .map_err(|error| UninstallError::io(format!("创建 {} 失败", dir.display()), error))?;
    let path = dir.join(HISTORY_FILE);
    fs::write(&path, serde_json::to_string_pretty(&history)?)
        .map_err(|error| UninstallError::io(format!("写入 {} 失败", path.display()), error))?;
    Ok(())
}

/// Prints recorded uninstall history entries sliced by `offset` and `limit`.
///
/// # Errors
///
/// Returns an error if the configuration directory cannot be resolved or `uninstall-history.json`
/// cannot be read or parsed.
pub fn show_history(offset: u64, limit: u64) -> Result<()> {
    let history = load()?;
    let mut entries = history
        .iter()
        .skip(usize::try_from(offset).unwrap_or(usize::MAX))
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
        .peekable();
    if entries.peek().is_none() {
        println!("暂无卸载历史");
    }
    for entry in entries {
        println!(
            "{}  {}  删除 {}  失败 {}  释放 {}",
            entry.created_at,
            entry.app.as_deref().unwrap_or("-"),
            entry.deleted_count,
            entry.failed_count,
            crate::fmt_size(entry.freed_bytes)
        );
    }
    Ok(())
}
