//! Transactional replacement of a destination `.app` bundle with backup rollback.

use std::path::{Path, PathBuf};
use std::{fs, io};

use tempfile::TempDir;

use crate::{CoreError, Result};

pub(super) fn publish(stage: TempDir, staged: &Path, destination: &Path) -> Result<PathBuf> {
    let target = destination.join(
        staged
            .file_name()
            .expect("staged app bundle path must have a file name"),
    );
    let backup = stage.path().join("backup");
    let existing = match fs::symlink_metadata(&target) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(CoreError::io(format!("读取 {}", target.display()), error)),
    };
    if existing {
        fs::rename(&target, &backup)
            .map_err(|error| CoreError::io(format!("备份 {}", target.display()), error))?;
    }
    if let Err(error) = fs::rename(staged, &target) {
        if existing && let Err(restore_error) = fs::rename(&backup, &target) {
            let saved = stage.keep();
            return Err(CoreError::PublishRestoreFailed {
                target,
                backup: saved.join("backup"),
                install_error: error,
                restore_error,
            });
        }
        return Err(CoreError::io(format!("安装 {}", target.display()), error));
    }

    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_replaces_app_and_restores_it_after_rename_failure() {
        let destination = tempfile::tempdir().unwrap();
        let target = destination.path().join("Example.app");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("obsolete"), "old").unwrap();

        let stage = tempfile::tempdir_in(destination.path()).unwrap();
        let staged = stage.path().join("Example.app");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("current"), "new").unwrap();
        assert_eq!(publish(stage, &staged, destination.path()).unwrap(), target);
        assert!(!target.join("obsolete").exists());
        assert_eq!(fs::read_to_string(target.join("current")).unwrap(), "new");

        let stage = tempfile::tempdir_in(destination.path()).unwrap();
        let missing = stage.path().join("Example.app");
        publish(stage, &missing, destination.path()).unwrap_err();
        assert_eq!(fs::read_to_string(target.join("current")).unwrap(), "new");
    }
}
