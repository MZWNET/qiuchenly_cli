//! macOS application bundle discovery, archive installation, and process helpers.

pub mod apps;
pub mod archive;
pub mod process;

/// Returns whether the current effective user ID is root.
#[cfg(unix)]
#[must_use]
pub fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}
