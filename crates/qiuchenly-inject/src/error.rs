//! Error types returned by `qiuchenly-inject`.

use std::path::PathBuf;
use std::process::ExitStatus;
use std::{io, result, str};

use qiuchenly_core::CoreError;
use qiuchenly_store::StoreError;
use thiserror::Error;

/// Convenience result alias using [`InjectError`].
pub type Result<T> = result::Result<T, InjectError>;

/// Errors returned by injection list updates, Mach-O patching, signing, and elevation.
#[derive(Debug, Error)]
pub enum InjectError {
    /// Error propagated from shared configuration, bundle discovery, image mounting, or transfer
    /// helpers.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// Error propagated from store API requests.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Filesystem or subprocess I/O failure with localized operation context.
    #[error("{context}: {source}")]
    Io {
        /// Localized description of the failed operation.
        context: String,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// JSON parsing failure for an injection configuration file.
    #[error("解析 {} 失败: {source}", path.display())]
    JsonParse {
        /// Path to the JSON file that failed to parse.
        path: PathBuf,
        /// Underlying JSON parser error.
        #[source]
        source: serde_json::Error,
    },
    /// JSON serialization failure while saving the cached injection list.
    #[error("序列化注入列表失败: {0}")]
    JsonSerialize(#[source] serde_json::Error),
    /// No Hayaku `config.json` could be located from `HAYAKU_CONFIG` or default paths.
    #[error("找不到注入配置；用 HAYAKU_CONFIG 指定 config.json 路径")]
    ConfigNotFound,
    /// No `CoreInject.dylib` could be located from `HAYAKU_INJECT_DYLIB` or default paths.
    #[error("找不到 CoreInject.dylib；用 HAYAKU_INJECT_DYLIB 指定注入库路径")]
    DylibNotFound,
    /// Requested bundle identifier was absent from the loaded injection configuration.
    #[error("注入配置中没有 {bundle_id}")]
    AppNotConfigured {
        /// Bundle identifier that was not matched.
        bundle_id: String,
    },
    /// Bundle `Info.plist` omitted a non-empty `CFBundleExecutable`.
    #[error("{} 缺少 CFBundleExecutable，无法确定注入目标", plist_path.display())]
    MissingExecutable {
        /// Path to the incomplete `Info.plist` file.
        plist_path: PathBuf,
    },
    /// Computed payload directory or library path escaped the target application bundle.
    #[error("{label} {} 不在应用 {} 内", target.display(), app.display())]
    PayloadOutsideApp {
        /// Localized label identifying the path kind.
        label: &'static str,
        /// Computed path that fell outside `app`.
        target: PathBuf,
        /// Target `.app` bundle root.
        app: PathBuf,
    },
    /// Target bundle contains a Mac App Store receipt and cannot be patched or restored.
    #[error(
        "App Store 版本受 macOS 防篡改保护，无法注入或还原: {}\n请先移除该应用并通过商店 precracked 包安装后再试",
        app.display()
    )]
    AppStoreProtected {
        /// Target `.app` bundle root.
        app: PathBuf,
    },
    /// Local `inject-list.json` cache has not been downloaded yet.
    #[error("没有本地注入列表，请先运行 qiuchenly inject --update")]
    NoCachedInjectList,
    /// Store update response omitted `latestPackage`.
    #[error("商店没有返回最新 GUI 安装包")]
    MissingGuiPackage,
    /// Downloaded GUI package version differed from the version reported by update check.
    #[error("下载响应版本不匹配: 期望 {expected}，实际 {actual}")]
    UpdateVersionMismatch {
        /// Expected version string from update check.
        expected: String,
        /// Version string returned by the download endpoint.
        actual: String,
    },
    /// Installed application version failed `supportVersion`/`supportSubVersion` checks.
    #[error("版本 {version} 不在 supportVersion/supportSubVersion 允许范围")]
    UnsupportedVersion {
        /// Installed bundle version string.
        version: String,
    },
    /// Target configuration entry uses `keygen` mode instead of dylib injection.
    #[error("keygen 模式的应用不支持注入（原版走 keygen 通道）")]
    KeygenUnsupported,
    /// Privilege elevation was attempted while already running as root.
    #[error("提权重试时已是 root")]
    AlreadyRoot,
    /// `osascript` administrator elevation exited with a non-zero status.
    #[error("提权执行失败: {stderr}")]
    ElevationFailed {
        /// Trimmed stderr output emitted by `osascript`.
        stderr: String,
    },
    /// External signing or TCC reset command exited with a non-zero status.
    #[error("{description} 失败: {status}")]
    CommandFailed {
        /// Localized description of the invoked command.
        description: String,
        /// Exit status reported by the subprocess.
        status: ExitStatus,
    },
    /// Mach-O container or load-command parsing failed in `goblin`.
    #[error("解析 Mach-O 失败: {0}")]
    Goblin(#[from] goblin::error::Error),
    /// Mach-O validation or load-command patching failed.
    #[error("{0}")]
    InvalidMachO(String),
    /// Mach-O load-command string was not valid UTF-8.
    #[error("Mach-O load command 字符串不是 UTF-8: {0}")]
    MachOStringUtf8(#[source] str::Utf8Error),
    /// Patching a slice inside a universal (fat) Mach-O binary failed.
    #[error("处理 fat 切片 0x{offset:x}: {source}")]
    FatSlice {
        /// File offset of the failing architecture slice.
        offset: u32,
        /// Underlying slice patching error.
        #[source]
        source: Box<Self>,
    },
}

impl InjectError {
    pub(crate) fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn json_parse(path: impl Into<PathBuf>, source: serde_json::Error) -> Self {
        Self::JsonParse {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn invalid_macho(message: impl Into<String>) -> Self {
        Self::InvalidMachO(message.into())
    }
}
