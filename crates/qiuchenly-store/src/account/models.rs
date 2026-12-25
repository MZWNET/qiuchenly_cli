//! Wire response models for account authentication endpoints.

use serde::Deserialize;

/// Payload returned by `/auth/login`.
#[derive(Debug, Deserialize)]
pub struct LoginResponse {
    /// Bearer access token issued for the session.
    pub token: String,
    /// Optional refresh token persisted in local configuration.
    #[serde(rename = "refreshToken")]
    pub refresh_token: Option<String>,
}

/// Payload returned by `/auth/public-key`.
#[derive(Debug, Deserialize)]
pub struct PublicKey {
    /// PEM-encoded RSA public key used to encrypt login passwords.
    #[serde(rename = "publicKey")]
    pub public_key: String,
}

/// Payload returned by `/auth/user`.
#[derive(Debug, Deserialize)]
pub struct User {
    /// Authenticated account username.
    pub username: String,
}
