//! Queued transaction operations and execution context shared by the CLI and TUI.

use std::path::PathBuf;

/// Single operation staged in a transaction queue before confirmation and execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingOp {
    /// Downloads and installs a store or Adobe package.
    Install {
        /// Bundle identifier, display name, or Adobe SAP code to install.
        target: String,
        /// Human-readable name displayed in summaries and review tables.
        display_name: String,
        /// Optional explicit version override.
        version: Option<String>,
        /// Whether automatic selection includes beta builds.
        beta: bool,
        /// Whether to download the precracked variant instead of the official package.
        precracked: bool,
        /// Optional Adobe installation language override.
        language: Option<String>,
        /// Whether to run Hayaku injection after installing the application.
        inject_after: bool,
    },
    /// Upgrades an already installed store or GUI package.
    Upgrade {
        /// macOS bundle identifier to upgrade.
        bundle_id: String,
        /// Human-readable application name.
        display_name: String,
        /// Currently installed version string.
        from_version: String,
        /// Target newer version string.
        to_version: String,
        /// Whether beta builds are allowed during selection.
        beta: bool,
        /// Whether to download the precracked variant.
        precracked: bool,
    },
    /// Uninstalls an installed application and selected leftover paths.
    Uninstall {
        /// macOS bundle identifier or `.app` path target.
        bundle_id: String,
        /// Human-readable application name.
        display_name: String,
    },
    /// Applies or restores Hayaku injection for an installed application.
    Inject {
        /// macOS bundle identifier to inject or restore.
        bundle_id: String,
        /// Human-readable application name.
        display_name: String,
        /// Whether to restore original `.backup` binaries instead of injecting.
        restore: bool,
    },
    /// Expands to upgrade all outdated installed applications when executed.
    UpgradeAll {
        /// Whether automatic selection includes beta builds.
        beta: bool,
    },
    /// Scans and removes orphaned leftover files from previously uninstalled applications.
    CleanOrphans,
}

impl PendingOp {
    /// Returns `true` when this operation directly targets the package identified by `id`.
    #[must_use]
    pub(crate) fn matches_package(&self, id: &str) -> bool {
        match self {
            Self::Install { target, .. } => target.eq_ignore_ascii_case(id),
            Self::Upgrade { bundle_id, .. }
            | Self::Uninstall { bundle_id, .. }
            | Self::Inject { bundle_id, .. } => bundle_id.eq_ignore_ascii_case(id),
            Self::UpgradeAll { .. } | Self::CleanOrphans => false,
        }
    }

    /// Formats a compact one-line summary for the TUI pending-operations pane.
    #[must_use]
    pub(crate) fn summary_line(&self) -> String {
        match self {
            Self::Install {
                display_name,
                version,
                ..
            } => version.as_deref().map_or_else(
                || format!("+ {display_name}"),
                |ver| format!("+ {display_name} ({ver})"),
            ),
            Self::Upgrade {
                display_name,
                from_version,
                to_version,
                ..
            } => format!("↑ {display_name} ({from_version} -> {to_version})"),
            Self::Uninstall { display_name, .. } => format!("- {display_name}"),
            Self::Inject {
                display_name,
                restore: false,
                ..
            } => format!("⚡ 注入 {display_name}"),
            Self::Inject {
                display_name,
                restore: true,
                ..
            } => format!("↩ 还原 {display_name}"),
            Self::UpgradeAll { .. } => "↑ 更新全部应用".to_owned(),
            Self::CleanOrphans => "🧹 清理孤儿残留".to_owned(),
        }
    }
}

/// Runtime options governing how queued transactions are resolved and applied.
#[derive(Debug, Clone)]
pub(crate) struct ExecutionContext {
    /// Effective store API channel name.
    pub(crate) channel: String,
    /// Destination directory where `.app` bundles are installed.
    pub(crate) appdir: PathBuf,
    /// Path to the `aria2c` executable.
    pub(crate) aria2c: PathBuf,
    /// Whether downloaded archives or Adobe staging directories are retained after installation.
    pub(crate) keep_download: bool,
    /// Whether interactive confirmation prompts are skipped.
    pub(crate) yes: bool,
    /// Whether execution stops after printing the transaction review table.
    pub(crate) dry_run: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_package_is_case_insensitive_and_ignores_bulk_ops() {
        let install = PendingOp::Install {
            target: "com.example.App".to_owned(),
            display_name: "App".to_owned(),
            version: Some("2.0".to_owned()),
            beta: false,
            precracked: false,
            language: None,
            inject_after: false,
        };
        assert!(install.matches_package("COM.EXAMPLE.APP"));
        assert!(!install.matches_package("com.other.App"));
        assert!(!PendingOp::UpgradeAll { beta: false }.matches_package("com.example.App"));
        assert!(!PendingOp::CleanOrphans.matches_package("com.example.App"));
    }

    #[test]
    fn summary_line_formats_every_operation_variant() {
        let install = PendingOp::Install {
            target: "com.example.App".to_owned(),
            display_name: "App".to_owned(),
            version: Some("1.2".to_owned()),
            beta: false,
            precracked: false,
            language: None,
            inject_after: false,
        };
        assert_eq!(install.summary_line(), "+ App (1.2)");

        let install_latest = PendingOp::Install {
            target: "com.example.App".to_owned(),
            display_name: "App".to_owned(),
            version: None,
            beta: false,
            precracked: false,
            language: None,
            inject_after: false,
        };
        assert_eq!(install_latest.summary_line(), "+ App");

        let upgrade = PendingOp::Upgrade {
            bundle_id: "com.example.App".to_owned(),
            display_name: "App".to_owned(),
            from_version: "1.0".to_owned(),
            to_version: "2.0".to_owned(),
            beta: false,
            precracked: false,
        };
        assert_eq!(upgrade.summary_line(), "↑ App (1.0 -> 2.0)");

        let uninstall = PendingOp::Uninstall {
            bundle_id: "com.example.App".to_owned(),
            display_name: "App".to_owned(),
        };
        assert_eq!(uninstall.summary_line(), "- App");

        let inject = PendingOp::Inject {
            bundle_id: "com.example.App".to_owned(),
            display_name: "App".to_owned(),
            restore: false,
        };
        assert_eq!(inject.summary_line(), "⚡ 注入 App");

        let restore = PendingOp::Inject {
            bundle_id: "com.example.App".to_owned(),
            display_name: "App".to_owned(),
            restore: true,
        };
        assert_eq!(restore.summary_line(), "↩ 还原 App");

        assert_eq!(
            PendingOp::UpgradeAll { beta: false }.summary_line(),
            "↑ 更新全部应用"
        );
        assert_eq!(PendingOp::CleanOrphans.summary_line(), "🧹 清理孤儿残留");
    }
}
