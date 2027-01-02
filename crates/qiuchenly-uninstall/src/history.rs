//! Persistence and queries for `uninstall-history.json`.

use std::path::Path;
use std::{fs, io};

use chrono::Utc;
use qiuchenly_core::config;
use serde::{Deserialize, Serialize};

use crate::error::{Result, UninstallError};

const HISTORY_FILE: &str = "uninstall-history.json";
const MAX_HISTORY_ENTRIES: usize = 100;

/// Recorded summary of a completed uninstall deletion run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// UTC timestamp recorded when the history entry was created.
    pub created_at: String,
    /// Target bundle identifier, or `None` for orphan scans.
    pub app: Option<String>,
    /// Number of items deleted successfully.
    pub deleted_count: usize,
    /// Number of items that failed deletion.
    pub failed_count: usize,
    /// Number of items skipped during deletion.
    pub skipped_count: usize,
    /// Total known bytes reclaimed across deleted items.
    pub freed_bytes: u64,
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

fn load_from(path: &Path) -> Result<Vec<HistoryEntry>> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(serde_json::from_str(&raw)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(UninstallError::io(
            format!("读取 {} 失败", path.display()),
            error,
        )),
    }
}

fn load() -> Result<Vec<HistoryEntry>> {
    load_from(&config::config_dir()?.join(HISTORY_FILE))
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

/// Returns recorded uninstall history entries sliced by `offset` and `limit`.
///
/// # Errors
///
/// Returns an error if the configuration directory cannot be resolved or `uninstall-history.json`
/// cannot be read or parsed.
pub fn list(offset: usize, limit: usize) -> Result<Vec<HistoryEntry>> {
    Ok(load()?.into_iter().skip(offset).take(limit).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_existing_history_json_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        assert!(load_from(&path).unwrap().is_empty());

        let entry = HistoryEntry::new(Some("com.example.App"), 3, 1, 2048);
        let serialized = serde_json::to_string(&[entry]).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert!(raw[0].get("created_at").is_some());
        assert_eq!(raw[0]["app"], "com.example.App");
        assert_eq!(raw[0]["deleted_count"], 3);
        assert_eq!(raw[0]["failed_count"], 1);
        assert_eq!(raw[0]["skipped_count"], 0);
        assert_eq!(raw[0]["freed_bytes"], 2048);

        fs::write(&path, serialized).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].app.as_deref(), Some("com.example.App"));
        assert_eq!(loaded[0].deleted_count, 3);
        assert_eq!(loaded[0].failed_count, 1);
        assert_eq!(loaded[0].freed_bytes, 2048);
    }
}
