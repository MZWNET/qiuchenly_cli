//! Error types returned by `qiuchenly-store`.

use std::result;

use qiuchenly_core::CoreError;
use reqwest::header::InvalidHeaderValue;
use rsa::pkcs8::spki;
use thiserror::Error;

/// Convenience result alias using [`StoreError`].
pub type Result<T> = result::Result<T, StoreError>;

/// Errors returned by store API requests, authentication, catalog lookup, and downloads.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Error propagated from shared configuration or local app discovery helpers.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// Bearer authorization header contained bytes invalid for HTTP headers.
    #[error("无效的认证请求头: {0}")]
    InvalidAuthHeader(#[from] InvalidHeaderValue),
    /// HTTP client construction, network transport, status check, or JSON decoding failure.
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    /// Successful API envelope omitted its `data` payload.
    #[error("响应缺少 data")]
    MissingResponseData,
    /// Unsuccessful API envelope returned by the store backend.
    #[error("{message}")]
    Api {
        /// Server-supplied message, or a default localized failure message.
        message: String,
    },
    /// Authenticated endpoint was requested without a saved access token.
    #[error("未登录，请先运行 qiuchenly login")]
    NotLoggedIn,
    /// POST request received HTTP 401 Unauthorized.
    #[error("用户名或密码错误（或 token 已失效）")]
    Unauthorized,
    /// Store login RSA public key could not be parsed from PEM.
    #[error("解析登录公钥失败: {0}")]
    InvalidPublicKey(#[source] spki::Error),
    /// Encrypting the login password with RSA-OAEP failed.
    #[error("密码加密失败: {0}")]
    PasswordEncryption(#[source] rsa::Error),
    /// App name matched multiple local or catalog entries.
    #[error("应用名称 {app} 不明确，请指定 bundle ID：{bundle_ids}")]
    AmbiguousApp {
        /// Ambiguous application name supplied by the caller.
        app: String,
        /// Comma-separated matching bundle identifiers.
        bundle_ids: String,
    },
    /// No local or catalog application matched the requested name.
    #[error("找不到应用：{app}")]
    AppNotFound {
        /// Application name that could not be resolved.
        app: String,
    },
    /// Requested official version did not exist for the bundle identifier.
    #[error("{bundle_id} 没有版本 {version}")]
    VersionNotFound {
        /// Target bundle identifier.
        bundle_id: String,
        /// Requested version string.
        version: String,
    },
    /// Store returned no official versions for the bundle identifier.
    #[error("{bundle_id} 没有可用版本")]
    NoVersions {
        /// Target bundle identifier.
        bundle_id: String,
    },
    /// Store returned only beta versions while beta releases were not allowed.
    #[error("{bundle_id} 没有稳定版本，使用 --beta 可选择测试版")]
    NoStableVersion {
        /// Target bundle identifier.
        bundle_id: String,
    },
    /// Version strings could not be ordered by `version_compare`.
    #[error("无法比较版本：{installed} 和 {available}")]
    InvalidVersionComparison {
        /// Currently installed version string.
        installed: String,
        /// Candidate available version string.
        available: String,
    },
    /// Store returned no precracked binds for the bundle identifier.
    #[error("{bundle_id} 没有预破解版本")]
    NoPreCrackedVersions {
        /// Target bundle identifier.
        bundle_id: String,
    },
    /// Store returned only beta precracked binds while beta releases were not allowed.
    #[error("{bundle_id} 没有稳定的预破解版本，使用 --beta 可选择测试版")]
    NoStablePreCrackedVersion {
        /// Target bundle identifier.
        bundle_id: String,
    },
    /// Requested precracked version did not exist for the bundle identifier.
    #[error("{bundle_id} 没有预破解版本 {version}")]
    PreCrackedVersionNotFound {
        /// Target bundle identifier.
        bundle_id: String,
        /// Requested version string.
        version: String,
    },
    /// Selected precracked bind had no usable package for the current architecture.
    #[error("该预破解版本没有适合当前架构的安装包")]
    NoMatchingPreCrackedPackage,
    /// Download response did not match the requested package identifier or kind.
    #[error("预破解下载响应与所选安装包不一致")]
    PreCrackedResponseMismatch,
    /// Composed uninstall-rules response omitted its `document` string field.
    #[error("合成结果缺少 document")]
    MissingComposedRulesDocument,
}
