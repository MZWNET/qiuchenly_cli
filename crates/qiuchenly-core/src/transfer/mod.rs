//! Download transport, checksum verification, and shared installation options.

pub mod aria2;
pub mod checksum;

use std::path::Path;

/// Options controlling how a package is installed on disk.
#[derive(Clone, Copy, Debug)]
pub struct InstallOptions<'a> {
    /// Destination directory where the installed application bundle is placed.
    pub destination: &'a Path,
    /// Optional language override for installers that support localization selection.
    pub language: Option<&'a str>,
    /// Whether to retain the downloaded archive after installation completes.
    pub keep: bool,
}
