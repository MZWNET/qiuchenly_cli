//! Shared configuration, macOS bundle and archive helpers, and transfer utilities.

pub mod config;
pub mod error;
pub mod macos;
pub mod transfer;

pub use error::{CoreError, Result};
