//! macOS `.app` bundle parsing, scanning, and extended-attribute cleanup.

use std::path::{Path, PathBuf};
use std::process::Command;

use plist::Value;
use walkdir::{DirEntry, WalkDir};

use crate::macos::process;
use crate::{CoreError, Result};

/// Metadata extracted from an installed macOS `.app` bundle.
#[derive(Debug)]
pub struct InstalledApp {
    /// Value of `CFBundleIdentifier`.
    pub bundle_id: String,
    /// Display name from `CFBundleName`, `CFBundleDisplayName`, or the bundle stem.
    pub name: String,
    /// Short marketing version from `CFBundleShortVersionString`.
    pub version: String,
    /// Executable name from `CFBundleExecutable`, when present.
    pub executable: Option<String>,
    /// Filesystem path to the `.app` bundle root.
    pub path: PathBuf,
}

/// Parses `Contents/Info.plist` inside the `.app` bundle at `path`.
///
/// # Errors
///
/// Returns an error if the property list cannot be read, its root is not a dictionary, or
/// `CFBundleIdentifier` is missing or blank.
pub fn parse_app_bundle(path: &Path) -> Result<InstalledApp> {
    let plist_path = path.join("Contents/Info.plist");
    // Cracked app Info.plist files often contain duplicate keys, which fail serde
    // deserialization; Value retains the last entry.
    let info = Value::from_file(&plist_path).map_err(|source| CoreError::PlistRead {
        path: plist_path.clone(),
        source,
    })?;
    let dict = info
        .as_dictionary()
        .ok_or_else(|| CoreError::PlistNotDictionary {
            path: plist_path.clone(),
        })?;
    let field = |key: &str| {
        dict.get(key)
            .and_then(Value::as_string)
            .map(str::trim)
            .map(str::to_owned)
    };
    let bundle_id = field("CFBundleIdentifier").unwrap_or_default();
    if bundle_id.is_empty() {
        return Err(CoreError::MissingBundleId { path: plist_path });
    }

    Ok(InstalledApp {
        bundle_id,
        name: field("CFBundleName")
            .or_else(|| field("CFBundleDisplayName"))
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default(),
        version: field("CFBundleShortVersionString").unwrap_or_default(),
        executable: field("CFBundleExecutable"),
        path: path.to_path_buf(),
    })
}

pub(crate) fn is_app_bundle(entry: &DirEntry) -> bool {
    entry.file_type().is_dir() && entry.path().extension().is_some_and(|ext| ext == "app")
}

/// Scans `/Applications` and `~/Applications` up to depth 2, deduplicating by bundle identifier.
///
/// # Errors
///
/// Returns [`CoreError::WalkDir`] if traversing an applications directory fails.
pub fn scan_installed_apps() -> Result<Vec<InstalledApp>> {
    let mut roots = vec![PathBuf::from("/Applications")];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }
    let mut apps = Vec::new();
    for root in roots.into_iter().filter(|root| root.is_dir()) {
        let mut entries = WalkDir::new(root)
            .min_depth(1)
            .max_depth(2)
            .follow_links(false)
            .follow_root_links(false)
            .sort_by_file_name()
            .into_iter();
        while let Some(entry) = entries.next() {
            let entry = entry?;
            if is_app_bundle(&entry) {
                entries.skip_current_dir();
                if let Ok(app) = parse_app_bundle(entry.path()) {
                    apps.push(app);
                }
            }
        }
    }
    apps.sort_by(|a, b| {
        a.bundle_id
            .cmp(&b.bundle_id)
            .then_with(|| a.path.cmp(&b.path))
    });
    apps.dedup_by(|a, b| a.bundle_id == b.bundle_id);

    Ok(apps)
}

/// Finds the first installed application bundle matching `bundle_id`.
///
/// # Errors
///
/// Returns [`CoreError::WalkDir`] if scanning fails or [`CoreError::AppNotInstalled`] if no
/// installed bundle matches `bundle_id`.
pub fn find_installed_app(bundle_id: &str) -> Result<InstalledApp> {
    scan_installed_apps()?
        .into_iter()
        .find(|app| app.bundle_id == bundle_id)
        .ok_or_else(|| CoreError::AppNotInstalled {
            bundle_id: bundle_id.to_owned(),
        })
}

/// Recursively strips extended attributes (including quarantine flags) via `/usr/bin/xattr`.
///
/// # Errors
///
/// Returns [`CoreError::Io`] if `xattr` cannot be spawned or [`CoreError::CommandFailed`] if it
/// exits with a non-zero status.
pub fn clear_extended_attributes(path: &Path) -> Result<()> {
    process::run(
        Command::new("/usr/bin/xattr").arg("-cr").arg(path),
        &format!("清理 {} 扩展属性", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use plist::Dictionary;

    use super::*;

    #[test]
    fn parses_binary_plist_and_requires_bundle_id() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Example.app");
        let contents = app.join("Contents");
        fs::create_dir_all(&contents).unwrap();
        let path = contents.join("Info.plist");
        let mut info = Dictionary::new();
        info.insert(
            "CFBundleIdentifier".into(),
            Value::String("org.example.app".into()),
        );
        info.insert(
            "CFBundleDisplayName".into(),
            Value::String("Example".into()),
        );
        info.insert(
            "CFBundleShortVersionString".into(),
            Value::String("1.2".into()),
        );
        info.insert(
            "CFBundleExecutable".into(),
            Value::String(" Example ".into()),
        );
        plist::to_file_binary(&path, &info).unwrap();
        let parsed = parse_app_bundle(&app).unwrap();
        assert_eq!(parsed.bundle_id, "org.example.app");
        assert_eq!(parsed.name, "Example");
        assert_eq!(parsed.version, "1.2");
        assert_eq!(parsed.executable.as_deref(), Some("Example"));
        info.remove("CFBundleIdentifier");
        plist::to_file_binary(&path, &info).unwrap();
        parse_app_bundle(&app).unwrap_err();
        info.insert("CFBundleIdentifier".into(), Value::String(String::new()));
        plist::to_file_binary(&path, &info).unwrap();
        parse_app_bundle(&app).unwrap_err();
    }

    #[test]
    fn tolerates_duplicate_plist_keys() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Example.app");
        let contents = app.join("Contents");
        fs::create_dir_all(&contents).unwrap();
        fs::write(
            contents.join("Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>com.parallels.desktop.console</string>
    <key>CFBundleShortVersionString</key>
    <string>26.4.1</string>
    <key>CFBundleShortVersionString</key>
    <string>26.4.1</string>
</dict>
</plist>"#,
        )
        .unwrap();
        let parsed = parse_app_bundle(&app).unwrap();
        assert_eq!(parsed.bundle_id, "com.parallels.desktop.console");
        assert_eq!(parsed.version, "26.4.1");
    }
}
