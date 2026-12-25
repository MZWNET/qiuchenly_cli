//! Account login, status check, and logout helpers backed by the store auth API.

mod models;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
pub use models::{LoginResponse, PublicKey, User};
use qiuchenly_core::config;
use rsa::pkcs8::DecodePublicKey;
use rsa::{Oaep, PublicKey as RsaPublicKey};
use sha2::Sha256;

use crate::client::Client;
use crate::{Result, StoreError};

impl Client {
    /// Fetches the server RSA public key used to encrypt login passwords.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn public_key(&self) -> Result<PublicKey> {
        self.get("/auth/public-key", &[]).await
    }

    /// Submits a username and base64-encoded RSA-OAEP encrypted password to `/auth/login`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Unauthorized`] on HTTP 401, or another error if the request fails or
    /// the API envelope reports failure.
    pub async fn login(&self, username: &str, encrypted_password: &str) -> Result<LoginResponse> {
        self.post(
            "/auth/login",
            &serde_json::json!({ "username": username, "password": encrypted_password }),
        )
        .await
    }

    /// Fetches the authenticated user profile from `/auth/user`.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn user(&self) -> Result<User> {
        self.get("/auth/user", &[]).await
    }
}

/// Encrypts `password` with the store public key, signs in, and saves the returned credentials.
///
/// # Errors
///
/// Returns an error if fetching the public key fails, parsing or encrypting with the RSA key
/// fails, authentication is rejected, or reading/saving configuration fails.
pub async fn login(username: &str, password: &str) -> Result<()> {
    let client = Client::new(None)?;
    let public_key = client.public_key().await?;
    let key = RsaPublicKey::from_public_key_pem(&public_key.public_key)
        .map_err(StoreError::InvalidPublicKey)?;
    let encrypted = key
        .encrypt(&mut rand::rng(), Oaep::<Sha256>::new(), password.as_bytes())
        .map_err(StoreError::PasswordEncryption)?;
    let password = STANDARD.encode(encrypted);
    let response = client.login(username, &password).await?;
    let mut cfg = config::load()?;
    cfg.token = Some(response.token);
    cfg.refresh_token = response.refresh_token;
    cfg.username = Some(username.to_owned());

    config::save(&cfg)?;
    Ok(())
}

/// Returns the signed-in username from `/auth/user`, or `None` if no token is saved.
///
/// # Errors
///
/// Returns an error if reading configuration fails, creating the client fails, or `/auth/user`
/// returns an error.
pub async fn status() -> Result<Option<String>> {
    let cfg = config::load()?;
    let Some(token) = cfg.token.as_deref() else {
        return Ok(None);
    };
    Ok(Some(Client::new(Some(token))?.user().await?.username))
}

/// Clears saved authentication credentials from local configuration.
///
/// # Errors
///
/// Returns an error if loading or saving the configuration file fails.
pub fn logout() -> Result<()> {
    let mut cfg = config::load()?;
    cfg.token = None;
    cfg.refresh_token = None;
    cfg.username = None;

    config::save(&cfg)?;
    Ok(())
}
