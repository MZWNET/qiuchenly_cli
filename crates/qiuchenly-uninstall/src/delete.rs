//! Safe fd-relative deletion with protected-path checks, symlink-parent rejection, and inode
//! verification.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use rustix::fd::OwnedFd;
use rustix::fs::{self as rustix_fs, AtFlags, Dir, Mode, OFlags};
use rustix::io::Errno;

use crate::error::{Result, UninstallError};
use crate::scan::{EntryKind, Identity, ScanItem};

pub(crate) fn delete(item: &ScanItem, protected: &[PathBuf]) -> Result<()> {
    let path = &item.path;
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err(UninstallError::InvalidDeletePath { path: path.clone() });
    }
    for blocked in protected
        .iter()
        .map(PathBuf::as_path)
        .chain([Path::new("/System"), Path::new("/private/var/db")])
    {
        if path.starts_with(blocked) || blocked.starts_with(path) {
            return Err(UninstallError::ProtectedPath { path: path.clone() });
        }
    }
    let Some(parent_dir) = path.parent() else {
        return Err(UninstallError::MissingParent { path: path.clone() });
    };
    let Some(leaf) = path.file_name() else {
        return Err(UninstallError::InvalidDeletePath { path: path.clone() });
    };
    let parent_fd = open_parent_dir(parent_dir)?;
    let stat = rustix_fs::statat(&parent_fd, leaf, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|err| UninstallError::io(format!("检查 {} 失败", path.display()), err.into()))?;
    let identity = Identity::from_stat(&stat);
    if identity != item.identity {
        return Err(UninstallError::TargetChanged { path: path.clone() });
    }
    if identity.kind() == EntryKind::Dir {
        let dir_fd = open_dir_nofollow(&parent_fd, leaf, |err| {
            if matches!(err, Errno::LOOP | Errno::MLINK) {
                UninstallError::TargetChanged { path: path.clone() }
            } else {
                UninstallError::io(format!("打开目录 {} 失败", path.display()), err.into())
            }
        })?;
        let opened_stat = rustix_fs::fstat(&dir_fd).map_err(|err| {
            UninstallError::io(format!("检查目录 {} 失败", path.display()), err.into())
        })?;
        if Identity::from_stat(&opened_stat) != identity {
            return Err(UninstallError::TargetChanged { path: path.clone() });
        }
        remove_dir_contents(&dir_fd, path)?;
        drop(dir_fd);
        rustix_fs::unlinkat(&parent_fd, leaf, AtFlags::REMOVEDIR).map_err(|err| {
            UninstallError::io(format!("删除目录 {} 失败", path.display()), err.into())
        })?;
    } else {
        rustix_fs::unlinkat(&parent_fd, leaf, AtFlags::empty()).map_err(|err| {
            UninstallError::io(format!("删除文件 {} 失败", path.display()), err.into())
        })?;
    }
    Ok(())
}

fn open_parent_dir(parent_dir: &Path) -> Result<OwnedFd> {
    let mut dir_fd = rustix_fs::open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|err| UninstallError::io("打开根目录 / 失败", err.into()))?;
    let mut current = PathBuf::from("/");
    for component in parent_dir.components() {
        let Component::Normal(part) = component else {
            continue;
        };
        current.push(part);
        let stat = rustix_fs::statat(&dir_fd, part, AtFlags::SYMLINK_NOFOLLOW).map_err(|err| {
            UninstallError::io(format!("检查父目录 {} 失败", current.display()), err.into())
        })?;
        let identity = Identity::from_stat(&stat);
        if identity.kind() == EntryKind::Symlink {
            return Err(UninstallError::SymlinkParent { path: current });
        }
        let next_fd = open_dir_nofollow(&dir_fd, part, |err| {
            if matches!(err, Errno::LOOP | Errno::MLINK) {
                UninstallError::SymlinkParent {
                    path: current.clone(),
                }
            } else {
                UninstallError::io(format!("打开父目录 {} 失败", current.display()), err.into())
            }
        })?;
        let opened_stat = rustix_fs::fstat(&next_fd).map_err(|err| {
            UninstallError::io(format!("检查父目录 {} 失败", current.display()), err.into())
        })?;
        if Identity::from_stat(&opened_stat) != identity {
            return Err(UninstallError::TargetChanged { path: current });
        }
        dir_fd = next_fd;
    }
    Ok(dir_fd)
}

fn open_dir_nofollow(
    parent_fd: &OwnedFd,
    name: impl rustix::path::Arg,
    map_err: impl FnOnce(Errno) -> UninstallError,
) -> Result<OwnedFd> {
    rustix_fs::openat(
        parent_fd,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(map_err)
}

fn remove_dir_contents(dir_fd: &OwnedFd, dir_path: &Path) -> Result<()> {
    let mut names = Vec::new();
    let dir = Dir::read_from(dir_fd).map_err(|err| {
        UninstallError::io(format!("读取目录 {} 失败", dir_path.display()), err.into())
    })?;
    for entry in dir {
        let entry = entry.map_err(|err| {
            UninstallError::io(format!("读取目录 {} 失败", dir_path.display()), err.into())
        })?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        names.push(name.to_owned());
    }
    for name in names {
        let child_path = dir_path.join(OsStr::from_bytes(name.to_bytes()));
        let stat = rustix_fs::statat(dir_fd, &name, AtFlags::SYMLINK_NOFOLLOW).map_err(|err| {
            UninstallError::io(format!("检查 {} 失败", child_path.display()), err.into())
        })?;
        let identity = Identity::from_stat(&stat);
        if identity.kind() == EntryKind::Dir {
            let child_fd = open_dir_nofollow(dir_fd, &name, |err| {
                if matches!(err, Errno::LOOP | Errno::MLINK) {
                    UninstallError::TargetChanged {
                        path: child_path.clone(),
                    }
                } else {
                    UninstallError::io(
                        format!("打开目录 {} 失败", child_path.display()),
                        err.into(),
                    )
                }
            })?;
            let child_stat = rustix_fs::fstat(&child_fd).map_err(|err| {
                UninstallError::io(
                    format!("检查目录 {} 失败", child_path.display()),
                    err.into(),
                )
            })?;
            if Identity::from_stat(&child_stat) != identity {
                return Err(UninstallError::TargetChanged { path: child_path });
            }
            remove_dir_contents(&child_fd, &child_path)?;
            drop(child_fd);
            rustix_fs::unlinkat(dir_fd, &name, AtFlags::REMOVEDIR).map_err(|err| {
                UninstallError::io(
                    format!("删除目录 {} 失败", child_path.display()),
                    err.into(),
                )
            })?;
        } else {
            rustix_fs::unlinkat(dir_fd, &name, AtFlags::empty()).map_err(|err| {
                UninstallError::io(
                    format!("删除文件 {} 失败", child_path.display()),
                    err.into(),
                )
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::{fs, slice};

    use super::*;

    #[test]
    fn rejects_replaced_candidate_and_parent_symlink() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let parent = root.join("parent");
        let outside = root.join("outside");
        fs::create_dir(&parent).unwrap();
        fs::create_dir(&outside).unwrap();
        let path = parent.join("item");
        fs::write(&path, "original").unwrap();
        let item = ScanItem::app(&path).unwrap();
        fs::rename(&path, parent.join("original")).unwrap();
        fs::write(&path, "replacement").unwrap();
        assert!(matches!(
            delete(&item, &[]).unwrap_err(),
            UninstallError::TargetChanged { .. }
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
        fs::write(outside.join("item"), "outside").unwrap();
        fs::rename(&parent, root.join("old-parent")).unwrap();
        symlink(&outside, &parent).unwrap();
        assert!(matches!(
            delete(&item, &[]).unwrap_err(),
            UninstallError::SymlinkParent { .. }
        ));
        assert_eq!(fs::read_to_string(outside.join("item")).unwrap(), "outside");
    }

    #[test]
    fn blocks_protected_paths_but_deletes_symlink_itself() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let protected = root.join("protected");
        fs::create_dir(&protected).unwrap();
        let target = protected.join("data");
        fs::write(&target, "safe").unwrap();
        let item = ScanItem::app(&target).unwrap();
        assert!(matches!(
            delete(&item, slice::from_ref(&protected)).unwrap_err(),
            UninstallError::ProtectedPath { .. }
        ));
        let link = root.join("link");
        symlink(&target, &link).unwrap();
        delete(&ScanItem::app(&link).unwrap(), &[protected]).unwrap();
        fs::symlink_metadata(link).unwrap_err();
        assert_eq!(fs::read_to_string(target).unwrap(), "safe");
    }

    #[test]
    fn recursive_directory_delete_unlinks_inner_symlinks_without_following() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let outside = root.join("outside");
        let target = root.join("target");
        fs::create_dir_all(outside.join("sub")).unwrap();
        fs::write(outside.join("sub/keep.txt"), "safe").unwrap();
        fs::create_dir_all(target.join("nested")).unwrap();
        fs::write(target.join("nested/file.txt"), "remove").unwrap();
        symlink(&outside, target.join("dir_link")).unwrap();
        symlink(outside.join("sub/keep.txt"), target.join("file_link")).unwrap();

        let item = ScanItem::app(&target).unwrap();
        delete(&item, slice::from_ref(&outside)).unwrap();
        fs::symlink_metadata(&target).unwrap_err();
        assert_eq!(
            fs::read_to_string(outside.join("sub/keep.txt")).unwrap(),
            "safe"
        );
    }
}
