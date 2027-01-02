//! Privileged and unprivileged filesystem helpers for Adobe installation assets.

use std::fs::{self, File, Permissions};
use std::io;
use std::os::unix::fs::{self as unix_fs, PermissionsExt as _};
use std::path::Path;
use std::process::Command;

use qiuchenly_core::macos::{self, process};
use walkdir::WalkDir;

use crate::{AdobeError, Result};

pub(crate) fn privileged_command(program: &str) -> Command {
    if macos::is_root() {
        Command::new(program)
    } else {
        let mut command = Command::new("sudo");
        command.arg(program);
        command
    }
}

pub(crate) fn is_system_path(path: &Path) -> bool {
    path.starts_with("/Library") || path.starts_with("/Applications")
}

pub(crate) fn install_file(source: &Path, target: &Path) -> Result<()> {
    ensure_parent(target)?;
    if is_system_path(target) {
        process::run(
            privileged_command("ditto").arg(source).arg(target),
            &format!("复制 {} 到 {}", source.display(), target.display()),
        )?;
    } else {
        fs::copy(source, target).map_err(|error| {
            AdobeError::io(
                format!("复制 {} 到 {}", source.display(), target.display()),
                error,
            )
        })?;
    }
    Ok(())
}

fn ensure_parent(target: &Path) -> Result<()> {
    let Some(parent) = target.parent() else {
        return Ok(());
    };
    if is_system_path(parent) {
        process::run(
            privileged_command("mkdir").args(["-p", "--"]).arg(parent),
            &format!("创建目录 {}", parent.display()),
        )?;
        Ok(())
    } else {
        fs::create_dir_all(parent)
            .map_err(|error| AdobeError::io(format!("创建目录 {}", parent.display()), error))
    }
}

const MAX_WARNINGS: usize = 64;

pub(crate) fn push_warning(warnings: &mut Vec<String>, message: String) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(message);
    } else if warnings.len() == MAX_WARNINGS {
        warnings.push(format!("其余警告已省略（最多保留 {MAX_WARNINGS} 条）"));
    }
}

pub(crate) fn copy_asset(
    source: &Path,
    target: &Path,
    recursive: bool,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let metadata = match fs::symlink_metadata(source) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            push_warning(
                warnings,
                format!("PIMX 资源源路径不存在，跳过: {}", source.display()),
            );
            return Ok(());
        }
        Err(error) => {
            return Err(AdobeError::io(format!("读取 {}", source.display()), error));
        }
    };
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        copy_symlink(source, target)
    } else if file_type.is_dir() {
        if !recursive {
            return Err(AdobeError::InvalidData(format!(
                "目录资产未标记 recursive: {}",
                source.display()
            )));
        }
        copy_tree(source, target)
    } else {
        copy_file(source, target)
    }
}

fn copy_file(source: &Path, target: &Path) -> Result<()> {
    if let Ok(metadata) = fs::symlink_metadata(target) {
        let file_type = metadata.file_type();
        if file_type.is_dir() || file_type.is_symlink() {
            remove_path(target)?;
        }
    }
    install_file(source, target)
}

fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    if let Ok(metadata) = fs::symlink_metadata(target) {
        let file_type = metadata.file_type();
        if file_type.is_file() || file_type.is_symlink() {
            remove_path(target)?;
        }
    }
    if is_system_path(target) {
        ensure_parent(target)?;
        process::run(
            privileged_command("ditto").arg(source).arg(target),
            &format!("复制 {} 到 {}", source.display(), target.display()),
        )?;
        Ok(())
    } else {
        copy_tree_unprivileged(source, target)
    }
}

fn copy_tree_unprivileged(source: &Path, target: &Path) -> Result<()> {
    let mut dir_modes = Vec::new();
    for entry in WalkDir::new(source).follow_links(false) {
        let entry = entry
            .map_err(|error| AdobeError::walk_dir(format!("遍历 {}", source.display()), error))?;
        let relative = entry
            .path()
            .strip_prefix(source)
            .expect("walkdir entries remain under source");
        let destination = target.join(relative);
        let file_type = entry.file_type();
        if file_type.is_symlink() {
            let pointee = fs::read_link(entry.path()).map_err(|error| {
                AdobeError::io(format!("读取符号链接 {}", entry.path().display()), error)
            })?;
            create_symlink(&pointee, &destination)?;
        } else if file_type.is_dir() {
            fs::create_dir_all(&destination).map_err(|error| {
                AdobeError::io(format!("创建目录 {}", destination.display()), error)
            })?;
            let mode = fs::metadata(entry.path())
                .map_err(|error| AdobeError::io(format!("读取 {}", entry.path().display()), error))?
                .permissions()
                .mode();
            dir_modes.push((destination, mode));
        } else {
            if fs::symlink_metadata(&destination)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                remove_path(&destination)?;
            }
            fs::copy(entry.path(), &destination).map_err(|error| {
                AdobeError::io(
                    format!(
                        "复制 {} 到 {}",
                        entry.path().display(),
                        destination.display()
                    ),
                    error,
                )
            })?;
        }
    }
    // Apply directory modes in reverse order so read-only parents do not block child writes.
    for (directory, mode) in dir_modes.iter().rev() {
        fs::set_permissions(directory, Permissions::from_mode(*mode))
            .map_err(|error| AdobeError::io(format!("设置权限 {}", directory.display()), error))?;
    }
    Ok(())
}

fn copy_symlink(source: &Path, target: &Path) -> Result<()> {
    let pointee = fs::read_link(source)
        .map_err(|error| AdobeError::io(format!("读取符号链接 {}", source.display()), error))?;
    create_symlink(&pointee, target)
}

pub(crate) fn create_symlink(pointee: &Path, link: &Path) -> Result<()> {
    if let Ok(existing) = fs::read_link(link)
        && existing == pointee
    {
        return Ok(());
    }
    if fs::symlink_metadata(link).is_ok() {
        remove_path(link)?;
    }
    ensure_parent(link)?;
    if is_system_path(link) {
        process::run(
            privileged_command("ln")
                .args(["-s", "--"])
                .arg(pointee)
                .arg(link),
            &format!("创建符号链接 {}", link.display()),
        )?;
        Ok(())
    } else {
        unix_fs::symlink(pointee, link).map_err(|error| {
            AdobeError::io(
                format!("创建符号链接 {} -> {}", link.display(), pointee.display()),
                error,
            )
        })
    }
}

pub(crate) fn remove_path(target: &Path) -> Result<()> {
    if is_system_path(target) {
        process::run(
            privileged_command("rm").args(["-rf", "--"]).arg(target),
            &format!("删除 {}", target.display()),
        )?;
        Ok(())
    } else {
        let file_type = fs::symlink_metadata(target)
            .map_err(|error| AdobeError::io(format!("读取 {}", target.display()), error))?
            .file_type();
        if file_type.is_symlink() || file_type.is_file() {
            fs::remove_file(target)
                .map_err(|error| AdobeError::io(format!("删除 {}", target.display()), error))
        } else {
            fs::remove_dir_all(target)
                .map_err(|error| AdobeError::io(format!("删除目录 {}", target.display()), error))
        }
    }
}

pub(crate) fn create_directory(path: &Path) -> Result<()> {
    if is_system_path(path) {
        process::run(
            privileged_command("mkdir").args(["-p", "--"]).arg(path),
            &format!("创建目录 {}", path.display()),
        )?;
        Ok(())
    } else {
        fs::create_dir_all(path)
            .map_err(|error| AdobeError::io(format!("创建目录 {}", path.display()), error))
    }
}

pub(crate) fn create_user_pref(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| AdobeError::io(format!("创建目录 {}", parent.display()), error))?;
    }
    if !path.exists() {
        File::create(path).map_err(|error| {
            AdobeError::io(format!("创建用户偏好文件 {}", path.display()), error)
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_warning_caps_retained_messages_with_overflow_notice() {
        let mut warnings = Vec::new();
        for index in 0..MAX_WARNINGS + 10 {
            push_warning(&mut warnings, format!("warning-{index}"));
        }
        assert_eq!(warnings.len(), MAX_WARNINGS + 1);
        assert_eq!(warnings[0], "warning-0");
        assert!(warnings[MAX_WARNINGS].contains("其余警告已省略"));
    }
}
