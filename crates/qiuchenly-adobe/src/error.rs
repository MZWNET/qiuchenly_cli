//! Error types returned by `qiuchenly-adobe`.

use std::{env, io, num, result, string};

use qiuchenly_core::CoreError;
use thiserror::Error;

/// Convenience result alias using [`AdobeError`].
pub type Result<T> = result::Result<T, AdobeError>;

/// Errors returned while resolving, downloading, or installing Adobe products.
#[derive(Debug, Error)]
pub enum AdobeError {
    /// Error propagated from `qiuchenly-core`.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// Nested error annotated with localized operation context.
    #[error("{context}: {source}")]
    Context {
        /// Localized description of the failed operation.
        context: String,
        /// Underlying Adobe error.
        #[source]
        source: Box<Self>,
    },
    /// Filesystem or subprocess I/O failure with localized context.
    #[error("{context}: {source}")]
    Io {
        /// Localized description of the failed operation.
        context: String,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// JSON parsing or serialization failure with localized context.
    #[error("{context}: {source}")]
    Json {
        /// Localized description of the JSON operation.
        context: String,
        /// Underlying `serde_json` error.
        #[source]
        source: serde_json::Error,
    },
    /// XML parsing failure with localized context.
    #[error("{context}: {source}")]
    Xml {
        /// Localized description of the XML operation.
        context: String,
        /// Underlying `roxmltree` error.
        #[source]
        source: roxmltree::Error,
    },
    /// SQLite database operation failure with localized context.
    #[error("{context}: {source}")]
    Sqlite {
        /// Localized description of the database operation.
        context: String,
        /// Underlying `rusqlite` error.
        #[source]
        source: rusqlite::Error,
    },
    /// Directory traversal failure with localized context.
    #[error("{context}: {source}")]
    WalkDir {
        /// Localized description of the traversal.
        context: String,
        /// Underlying `walkdir` error.
        #[source]
        source: walkdir::Error,
    },
    /// ZIP archive reading or extraction failure with localized context.
    #[error("{context}: {source}")]
    Zip {
        /// Localized description of the archive operation.
        context: String,
        /// Underlying `zip` error.
        #[source]
        source: zip::result::ZipError,
    },
    /// LZMA2 decompression failure while decoding a PIMX file.
    #[error("{context}: {source}")]
    Lzma {
        /// Localized description of the decompression step.
        context: String,
        /// Underlying `lzma_rs` error.
        #[source]
        source: lzma_rs::error::Error,
    },
    /// Invalid UTF-8 bytes encountered in command output or PIMX payloads.
    #[error("{context}: {source}")]
    Utf8 {
        /// Localized description of the decoded data.
        context: String,
        /// Underlying UTF-8 decoding error.
        #[source]
        source: string::FromUtf8Error,
    },
    /// Integer parsing failure in a PIMX `SuccessExitCodes` list.
    #[error("{context}: {source}")]
    ParseInt {
        /// Localized description of the parsed field.
        context: String,
        /// Underlying integer parse error.
        #[source]
        source: num::ParseIntError,
    },
    /// Required environment variable could not be read.
    #[error("{context}: {source}")]
    EnvVar {
        /// Localized description of the environment lookup.
        context: String,
        /// Underlying environment variable error.
        #[source]
        source: env::VarError,
    },
    /// Adobe request URL could not be parsed.
    #[error("无效的 Adobe 请求地址: {url}: {reason}")]
    InvalidUrl {
        /// Raw URL string that failed to parse.
        url: String,
        /// Parser error message.
        reason: String,
    },
    /// `curl` returned a non-zero exit status for an Adobe HTTP request.
    #[error("Adobe HTTP 请求失败: {url} {stderr}")]
    HttpFailed {
        /// Requested URL.
        url: String,
        /// Trimmed stderr output emitted by `curl`.
        stderr: String,
    },
    /// Adobe HTTP endpoint returned an empty body.
    #[error("Adobe 响应为空: {url}")]
    EmptyResponse {
        /// Requested URL.
        url: String,
    },
    /// No matching version was available for the requested product.
    #[error("{}", format_missing_version(app, version.as_deref()))]
    VersionNotFound {
        /// Product query string.
        app: String,
        /// Explicit version requested by the caller, if any.
        version: Option<String>,
    },
    /// Product dependencies contain a cycle.
    #[error("Adobe 依赖循环: {chain}")]
    DependencyCycle {
        /// Joined SAP code chain exhibiting the cycle.
        chain: String,
    },
    /// Two dependencies require conflicting base versions of the same SAP code.
    #[error("Adobe 依赖 {sap_code} 版本冲突: {required} 与 {requested}")]
    DependencyVersionConflict {
        /// Conflicting dependency SAP code.
        sap_code: String,
        /// Previously required base version.
        required: String,
        /// Newly requested base version.
        requested: String,
    },
    /// Referenced dependency does not exist in the catalog.
    #[error("Adobe 依赖 {sap_code} 在目录中不存在")]
    DependencyMissing {
        /// Missing dependency SAP code.
        sap_code: String,
    },
    /// Referenced dependency has no entry matching the required base version.
    #[error("Adobe 依赖 {sap_code} 没有版本 {version}")]
    DependencyVersionMissing {
        /// Dependency SAP code.
        sap_code: String,
        /// Required base version.
        version: String,
    },
    /// Requested install language is not supported by the product.
    #[error("{sap_code} 不支持语言 {language}，支持: {supported}")]
    UnsupportedLanguage {
        /// Product SAP code.
        sap_code: String,
        /// Requested language locale.
        language: String,
        /// Comma-separated supported locales.
        supported: String,
    },
    /// Downloaded package byte length did not match metadata.
    #[error("{name} 大小校验失败: 期望 {expected} 字节，实际 {actual} 字节")]
    PackageSizeMismatch {
        /// Package file name.
        name: String,
        /// Expected byte length from catalog metadata.
        expected: u64,
        /// Actual byte length on disk.
        actual: u64,
    },
    /// PIMX `RunProgram` exited with an unexpected status code.
    #[error("运行 {program} 退出码 {code}，不在期望值 {expected:?} 中")]
    CommandExit {
        /// Executed program path.
        program: String,
        /// Exit code returned by the subprocess, or `-1` if terminated by signal.
        code: i32,
        /// Accepted exit codes declared by the PIMX command.
        expected: Vec<i32>,
    },
    /// Package condition expression could not be parsed or evaluated.
    #[error("{0}")]
    InvalidCondition(String),
    /// Malformed or unsupported catalog, manifest, PIMX, or install state.
    #[error("{0}")]
    InvalidData(String),
}

fn format_missing_version(app: &str, version: Option<&str>) -> String {
    version.map_or_else(
        || format!("Adobe 产品 {app} 没有可用版本"),
        |version| format!("Adobe 产品 {app} 没有版本 {version}"),
    )
}

impl AdobeError {
    pub(crate) fn context(self, context: impl Into<String>) -> Self {
        Self::Context {
            context: context.into(),
            source: Box::new(self),
        }
    }

    pub(crate) fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn xml(context: impl Into<String>, source: roxmltree::Error) -> Self {
        Self::Xml {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn sqlite(context: impl Into<String>, source: rusqlite::Error) -> Self {
        Self::Sqlite {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn walk_dir(context: impl Into<String>, source: walkdir::Error) -> Self {
        Self::WalkDir {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn zip(context: impl Into<String>, source: zip::result::ZipError) -> Self {
        Self::Zip {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn lzma(context: impl Into<String>, source: lzma_rs::error::Error) -> Self {
        Self::Lzma {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn utf8(context: impl Into<String>, source: string::FromUtf8Error) -> Self {
        Self::Utf8 {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn parse_int(context: impl Into<String>, source: num::ParseIntError) -> Self {
        Self::ParseInt {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn env_var(context: impl Into<String>, source: env::VarError) -> Self {
        Self::EnvVar {
            context: context.into(),
            source,
        }
    }
}
