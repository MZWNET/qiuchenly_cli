//! RAII guard for read-only mounted `.dmg` disk images.

use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use crate::macos::process;
use crate::{CoreError, Result};

/// Mounted macOS disk image detached automatically when dropped.
#[derive(Debug)]
pub struct MountedImage {
    mountpoint: Option<TempDir>,
}

impl MountedImage {
    /// Attaches `archive` read-only at a temporary mountpoint via `hdiutil`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] if creating the mountpoint or spawning `hdiutil` fails, or
    /// [`CoreError::CommandFailed`] if `hdiutil attach` exits with a non-zero status.
    pub fn attach(archive: &Path) -> Result<Self> {
        let mountpoint =
            tempfile::tempdir().map_err(|error| CoreError::io("创建磁盘映像挂载点", error))?;
        process::run(
            Command::new("hdiutil")
                .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
                .arg(mountpoint.path())
                .arg(archive),
            &format!("挂载 {}", archive.display()),
        )?;

        Ok(Self {
            mountpoint: Some(mountpoint),
        })
    }

    /// Detaches the mounted image cleanly so [`Drop`] does not force-detach it.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] if spawning `hdiutil` fails or [`CoreError::CommandFailed`] if
    /// `hdiutil detach` exits with a non-zero status.
    ///
    /// # Panics
    ///
    /// Panics if the image has already been detached.
    pub fn detach(&mut self) -> Result<()> {
        let mountpoint = self
            .mountpoint
            .as_ref()
            .expect("disk image must be mounted");
        process::run(
            Command::new("hdiutil").arg("detach").arg(mountpoint.path()),
            &format!("卸载 {}", mountpoint.path().display()),
        )?;
        self.mountpoint = None;

        Ok(())
    }

    /// Returns the filesystem path of the temporary mountpoint.
    ///
    /// # Panics
    ///
    /// Panics if the image has already been detached.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.mountpoint
            .as_ref()
            .expect("disk image must be mounted")
            .path()
    }
}

impl Drop for MountedImage {
    fn drop(&mut self) {
        if let Some(mountpoint) = self.mountpoint.take() {
            let result = Command::new("hdiutil")
                .args(["detach", "-force"])
                .arg(mountpoint.path())
                .output();
            match result {
                Ok(output) if output.status.success() => {}
                Ok(output) => {
                    let path = mountpoint.keep();
                    eprintln!(
                        "强制卸载失败，挂载点保留在 {}: {}",
                        path.display(),
                        String::from_utf8_lossy(&output.stderr)
                    );
                }
                Err(error) => {
                    let path = mountpoint.keep();
                    eprintln!(
                        "运行 hdiutil detach 失败，挂载点保留在 {}: {error}",
                        path.display()
                    );
                }
            }
        }
    }
}
