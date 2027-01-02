//! Scanned candidate metadata and filesystem identity snapshots.

use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{FileType, Stat};

/// Candidate file, directory, or application bundle discovered during an uninstall scan.
#[derive(Debug, Clone)]
pub struct ScanItem {
    /// Filesystem path of the scanned candidate.
    pub path: PathBuf,
    /// Whether the candidate may be deleted according to rule and protection policies.
    pub deletable: bool,
    /// Confidence label assigned by the scanner (for example, `"high"` or `"medium"`).
    pub confidence: &'static str,
    /// Computed size in bytes, if metadata traversal succeeded.
    pub size_bytes: Option<u64>,
    /// Optional explanation for protection or rule match.
    pub reason: Option<String>,
    /// Bundle identifiers inferred to share this candidate's directory hierarchy.
    pub shared_with: Vec<String>,
    pub(crate) identity: Identity,
    pub(crate) from_source: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Dir,
    Symlink,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identity {
    dev: u64,
    ino: u64,
    kind: EntryKind,
}

#[cfg(target_os = "macos")]
#[expect(
    clippy::cast_sign_loss,
    reason = "matches std::os::darwin::fs::MetadataExt::dev"
)]
const fn stat_dev(stat: &Stat) -> u64 {
    stat.st_dev as u64
}

#[cfg(not(target_os = "macos"))]
const fn stat_dev(stat: &Stat) -> u64 {
    stat.st_dev
}

impl Identity {
    pub(crate) fn from_metadata(metadata: &Metadata) -> Self {
        let file_type = metadata.file_type();
        let kind = if file_type.is_dir() {
            EntryKind::Dir
        } else if file_type.is_symlink() {
            EntryKind::Symlink
        } else {
            EntryKind::Other
        };
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            kind,
        }
    }

    pub(crate) const fn from_stat(stat: &Stat) -> Self {
        let kind = match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory => EntryKind::Dir,
            FileType::Symlink => EntryKind::Symlink,
            _ => EntryKind::Other,
        };
        Self {
            dev: stat_dev(stat),
            ino: stat.st_ino,
            kind,
        }
    }

    pub(crate) const fn kind(self) -> EntryKind {
        self.kind
    }
}

impl ScanItem {
    pub(crate) fn app(path: &Path) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            deletable: true,
            confidence: "high",
            size_bytes: None,
            reason: None,
            shared_with: Vec::new(),
            identity: Identity::from_metadata(&metadata),
            from_source: false,
        })
    }
}
