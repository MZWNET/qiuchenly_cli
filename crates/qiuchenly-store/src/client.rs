//! HTTP client wrapper and response envelope handling for the Qiuchenly store API.

use std::time::Duration;

use percent_encoding::{AsciiSet, CONTROLS};
use qiuchenly_core::config::{self, DEFAULT_BASE, DEFAULT_CHANNEL};
use reqwest::StatusCode;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{Result, StoreError};

// Matches desktop `encodeURIComponent` for single URL path segments.
const ENCODE_SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

pub(crate) fn encode_segment(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, ENCODE_SEGMENT).to_string()
}

#[derive(Deserialize)]
struct Envelope<T> {
    success: bool,
    message: Option<String>,
    data: Option<T>,
}

impl<T> Envelope<T> {
    fn into_result(self) -> Result<T> {
        if self.success {
            self.data.ok_or(StoreError::MissingResponseData)
        } else {
            Err(StoreError::Api {
                message: self.message.unwrap_or_else(|| "请求失败".to_owned()),
            })
        }
    }
}

/// Async HTTP client bound to a store API base URL and optional bearer token.
#[derive(Debug)]
pub struct Client {
    http: reqwest::Client,
    base: String,
}

impl Client {
    fn with_base(token: Option<&str>, base: &str) -> Result<Self> {
        let mut headers = HeaderMap::new();
        if let Some(token) = token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}"))?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        let http = reqwest::Client::builder()
            .user_agent(concat!("qiuchenly-cli/", env!("CARGO_PKG_VERSION")))
            .default_headers(headers)
            .timeout(Duration::from_secs(120))
            .build()?;

        Ok(Self {
            http,
            base: base.to_owned(),
        })
    }

    /// Creates a client pointing at [`DEFAULT_BASE`] with an optional bearer token.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidAuthHeader`] if `token` produces an invalid header value, or
    /// [`StoreError::Http`] if the HTTP client fails to build.
    pub fn new(token: Option<&str>) -> Result<Self> {
        Self::with_base(token, DEFAULT_BASE)
    }

    /// Creates a client using the configured base URL for `name` and any saved bearer token.
    ///
    /// # Errors
    ///
    /// Returns an error if configuration loading fails, `name` is unknown, the saved token is not
    /// valid in an HTTP header, or the HTTP client fails to build.
    pub fn from_channel(name: &str) -> Result<Self> {
        let cfg = config::load()?;
        Self::with_base(cfg.token.as_deref(), cfg.channel_base(name)?)
    }

    /// Creates an authenticated client targeting [`DEFAULT_CHANNEL`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotLoggedIn`] if no token is saved, or any error from
    /// [`Self::authenticated_channel`].
    pub fn authenticated() -> Result<Self> {
        Self::authenticated_channel(DEFAULT_CHANNEL)
    }

    /// Creates an authenticated client using the configured base URL for `name`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotLoggedIn`] if no token is saved, or an error if configuration
    /// loading fails, `name` is unknown, the token is invalid, or the HTTP client fails to build.
    pub fn authenticated_channel(name: &str) -> Result<Self> {
        let cfg = config::load()?;
        let token = cfg.token.as_deref().ok_or(StoreError::NotLoggedIn)?;
        Self::with_base(Some(token), cfg.channel_base(name)?)
    }

    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T> {
        let resp: Envelope<T> = self
            .http
            .get(format!("{}{path}", self.base))
            .query(query)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        resp.into_result()
    }

    pub(crate) async fn post<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let raw = self
            .http
            .post(format!("{}{path}", self.base))
            .json(body)
            .send()
            .await?;
        if raw.status() == StatusCode::UNAUTHORIZED {
            return Err(StoreError::Unauthorized);
        }
        let resp: Envelope<T> = raw.error_for_status()?.json().await?;

        resp.into_result()
    }
}
