//! Error types returned by `qiuchenly-uninstall`.

use std::path::PathBuf;
use std::{io, result};

use qiuchenly_core::CoreError;
use qiuchenly_store::StoreError;
use thiserror::Error;

/// Convenience result alias using [`UninstallError`].
pub type Result<T> = result::Result<T, UninstallError>;

/// Errors returned by uninstall rule loading, scanning, deletion, and history I/O.
#[derive(Debug, Error)]
pub enum UninstallError {
    /// Error propagated from shared configuration or local application discovery.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// Error propagated from store rule subscription or composition endpoints.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Filesystem I/O failure with localized context.
    #[error("{context}: {source}")]
    Io {
        /// Localized description of the failed operation.
        context: String,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// JSON serialization or deserialization failure.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// Parsing a local uninstall-rules JSON file failed.
    #[error("解析 {} 失败: {source}", path.display())]
    ParseRulesFile {
        /// Path to the unreadable or malformed rules file.
        path: PathBuf,
        /// Underlying JSON parser error.
        #[source]
        source: serde_json::Error,
    },
    /// Parsing a composed rule document returned by the server failed.
    #[error("解析合成的规则文档失败: {source}")]
    ParseComposedRules {
        /// Underlying JSON parser error.
        #[source]
        source: serde_json::Error,
    },
    /// Rule schema or semantic validation failure.
    #[error("{0}")]
    InvalidRule(String),
    /// Nested context wrapper attached to a rule validation error.
    #[error("{context}: {source}")]
    RuleContext {
        /// Rule title, field name, or validation stage.
        context: String,
        /// Underlying validation error.
        #[source]
        source: Box<Self>,
    },
    /// Invalid glob pattern compiled into a regular expression.
    #[error("无效通配符 {pattern}: {source}")]
    InvalidGlob {
        /// Rejected glob pattern.
        pattern: String,
        /// Underlying regex compilation error.
        #[source]
        source: regex::Error,
    },
    /// Invalid regular expression in a source rule.
    #[error("无效正则 {pattern}: {source}")]
    InvalidRegex {
        /// Rejected regular expression.
        pattern: String,
        /// Underlying regex compilation error.
        #[source]
        source: regex::Error,
    },
    /// Invalid path glob pattern in a source rule.
    #[error("无效路径通配 {pattern}: {source}")]
    InvalidPathGlob {
        /// Rejected path glob pattern.
        pattern: String,
        /// Underlying globset compilation error.
        #[source]
        source: globset::Error,
    },
    /// User home directory could not be determined when expanding `~`.
    #[error("无法确定用户主目录")]
    HomeDirUnavailable,
    /// Server returned more than the allowed 50 subscribed rule collections.
    #[error("订阅合集超过 50 个上限（{count}）")]
    TooManySubscriptions {
        /// Number of subscriptions returned by the store.
        count: usize,
    },
    /// Requested bundle identifier was not found locally.
    #[error("本地未安装 {target}，或直接传 .app 路径")]
    AppNotInstalled {
        /// Requested target identifier or path.
        target: String,
    },
    /// Explicit `.app` path passed by the user does not exist.
    #[error("应用路径不存在: {}", path.display())]
    AppPathMissing {
        /// Missing application path.
        path: PathBuf,
    },
    /// Rule requires running the vendor's official uninstaller first.
    #[error("{0}")]
    OfficialUninstallerRequired(String),
    /// A selected item index was out of range for the supplied scan plan.
    #[error("无效的选择索引: {index}（共 {len} 项）")]
    InvalidSelectionIndex {
        /// Out-of-bounds index supplied by the caller.
        index: usize,
        /// Number of items in the scan plan.
        len: usize,
    },
    /// A selected item in the scan plan is marked non-deletable.
    #[error("所选项目不可删除: {}", path.display())]
    ItemNotDeletable {
        /// Path of the non-deletable item.
        path: PathBuf,
    },
    /// Candidate deletion path was relative or contained traversal components.
    #[error("无效的删除路径: {}", path.display())]
    InvalidDeletePath {
        /// Rejected candidate path.
        path: PathBuf,
    },
    /// Candidate deletion path overlaps a protected path.
    #[error("保护路径: {}", path.display())]
    ProtectedPath {
        /// Rejected protected path.
        path: PathBuf,
    },
    /// Candidate deletion path has no parent directory.
    #[error("删除路径没有父目录: {}", path.display())]
    MissingParent {
        /// Rejected candidate path.
        path: PathBuf,
    },
    /// An ancestor directory of a candidate deletion path is a symlink.
    #[error("父目录包含符号链接: {}", path.display())]
    SymlinkParent {
        /// Ancestor path that resolved to a symlink.
        path: PathBuf,
    },
    /// Candidate metadata identity changed between scanning and deletion.
    #[error("扫描后目标已改变: {}", path.display())]
    TargetChanged {
        /// Path whose device, inode, or file type changed.
        path: PathBuf,
    },
    /// Persisting uninstall history failed after deletion attempts finished.
    #[error("保存卸载历史失败，删除操作可能已经完成: {source}")]
    HistorySave {
        /// Underlying history persistence error.
        #[source]
        source: Box<Self>,
    },
    /// One or more selected items failed to delete.
    #[error("{count} 项删除失败")]
    DeletePartialFailure {
        /// Number of items that failed deletion.
        count: usize,
    },
}

impl UninstallError {
    pub(crate) fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn with_rule_context(self, context: impl Into<String>) -> Self {
        Self::RuleContext {
            context: context.into(),
            source: Box::new(self),
        }
    }
}
