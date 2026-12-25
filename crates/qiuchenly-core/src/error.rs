//! Error types returned by `qiuchenly-core`.

use std::path::PathBuf;
use std::{io, result, str};

use thiserror::Error;

/// Convenience result alias using [`CoreError`].
pub type Result<T> = result::Result<T, CoreError>;

/// Errors returned by shared configuration, macOS, and transfer utilities.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Requested API channel is missing from the configuration.
    #[error("未知渠道：{name}，请先运行 qiuchenly channel add")]
    UnknownChannel {
        /// Channel name that could not be resolved.
        name: String,
    },
    /// User home directory could not be determined from the environment.
    #[error("无法确定用户主目录")]
    HomeDirUnavailable,
    /// Filesystem or subprocess I/O failure with localized operation context.
    #[error("{context}: {source}")]
    Io {
        /// Localized description of the failed operation.
        context: String,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// JSON serialization or deserialization failure for configuration data.
    #[error("处理配置文件 JSON 失败: {0}")]
    Json(#[from] serde_json::Error),
    /// Property list parsing failure for an application bundle.
    #[error("读取 {}: {source}", path.display())]
    PlistRead {
        /// Path to the `Info.plist` file that failed to parse.
        path: PathBuf,
        /// Underlying property list error.
        #[source]
        source: plist::Error,
    },
    /// Property list root value was not a dictionary.
    #[error("{} 不是字典结构", path.display())]
    PlistNotDictionary {
        /// Path to the malformed `Info.plist` file.
        path: PathBuf,
    },
    /// Application bundle `Info.plist` lacked a non-empty bundle identifier.
    #[error("{} 缺少应用标识", path.display())]
    MissingBundleId {
        /// Path to the incomplete `Info.plist` file.
        path: PathBuf,
    },
    /// Directory traversal failure while scanning applications or archives.
    #[error("遍历目录失败: {0}")]
    WalkDir(#[from] walkdir::Error),
    /// No local application bundle matched the requested bundle identifier.
    #[error("本地未安装 {bundle_id}")]
    AppNotInstalled {
        /// Bundle identifier that was not found.
        bundle_id: String,
    },
    /// External command returned a non-zero exit status.
    #[error("{description}失败: {stderr}")]
    CommandFailed {
        /// Localized description of the invoked command.
        description: String,
        /// Trimmed stderr output emitted by the command.
        stderr: String,
    },
    /// Archive layout could not be mapped unambiguously to a single install action.
    #[error("{0}")]
    InvalidArchive(String),
    /// Archive file extension is neither `.zip` nor `.dmg`.
    #[error("不支持的安装包格式: {}（仅支持 .zip / .dmg）", path.display())]
    UnsupportedArchiveFormat {
        /// Path to the unsupported archive.
        path: PathBuf,
    },
    /// Vendor installer exited without installing the expected bundle identifier.
    #[error("安装器已退出，但未找到目标应用 {bundle_id}")]
    InstallerMissingTarget {
        /// Expected target bundle identifier.
        bundle_id: String,
        /// Lookup error from scanning installed applications.
        #[source]
        source: Box<Self>,
    },
    /// Replacing an existing bundle failed and restoring the backup also failed.
    #[error(
        "安装 {} 失败: {install_error}；恢复旧应用失败: {restore_error}，旧应用保存在 {}",
        target.display(),
        backup.display()
    )]
    PublishRestoreFailed {
        /// Target application bundle path.
        target: PathBuf,
        /// Backup path where the previous bundle was preserved.
        backup: PathBuf,
        /// Error encountered when moving the staged bundle into place.
        #[source]
        install_error: io::Error,
        /// Error encountered when attempting to restore the backup.
        restore_error: io::Error,
    },
    /// Download URL could not be parsed.
    #[error("无效的下载地址: {url}: {reason}")]
    InvalidDownloadUrl {
        /// Raw URL string passed to the downloader.
        url: String,
        /// Parser error detail.
        reason: String,
    },
    /// Percent-decoded download filename was not valid UTF-8.
    #[error("下载文件名不是有效的 UTF-8: {0}")]
    InvalidDownloadUtf8(#[from] str::Utf8Error),
    /// Download filename failed single-component validation.
    #[error("无效的下载文件名: {name}")]
    InvalidDownloadFileName {
        /// Rejected file name.
        name: String,
    },
    /// HTTP header name or value passed to `aria2c` was invalid.
    #[error("无效的下载 header: {header}")]
    InvalidDownloadHeader {
        /// Rejected header name.
        header: String,
    },
    /// `aria2c` exited with a non-zero exit status.
    #[error("aria2c 退出码 {code:?}")]
    Aria2Exit {
        /// Exit code reported by `aria2c`, if terminated normally.
        code: Option<i32>,
    },
    /// SHA256 verification failed for a downloaded file.
    #[error("{label} SHA256 校验失败: 期望 {expected}，实际 {actual}")]
    ChecksumMismatch {
        /// Human-readable label for the verified file.
        label: String,
        /// Expected hexadecimal digest.
        expected: String,
        /// Computed hexadecimal digest.
        actual: String,
    },
}

impl CoreError {
    pub(crate) fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }
}
