//! Store API client, account authentication, catalog queries, precracked downloads, and
//! uninstall-rule endpoints.

pub mod account;
pub mod catalog;
pub mod client;
pub mod error;
pub mod precracked;
mod rules;

pub use error::{Result, StoreError};
