//! Privilege-elevation detection and re-execution through `osascript`.

use std::env;
use std::error::Error;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{self, ErrorKind};
use std::process::Command;

use qiuchenly_core::macos;

use crate::{InjectError, Result};

pub(super) fn is_permission_denied(error: &InjectError) -> bool {
    let mut current: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(cause) = current {
        if cause
            .downcast_ref::<io::Error>()
            .is_some_and(|io_error| io_error.kind() == ErrorKind::PermissionDenied)
        {
            return true;
        }
        current = cause.source();
    }

    false
}

fn shell_quote(value: &OsStr) -> String {
    let escaped = value.to_string_lossy().replace('\'', r"'\''");
    format!("'{escaped}'")
}

pub(super) fn run_elevated() -> Result<()> {
    if macos::is_root() {
        return Err(InjectError::AlreadyRoot);
    }
    let exe =
        env::current_exe().map_err(|error| InjectError::io("获取当前可执行文件路径失败", error))?;
    let cwd = env::current_dir().map_err(|error| InjectError::io("获取当前目录失败", error))?;
    let mut command = format!("cd {} && ", shell_quote(cwd.as_os_str()));
    for key in ["HAYAKU_CONFIG", "HAYAKU_INJECT_DYLIB"] {
        if let Some(value) = env::var_os(key) {
            write!(command, "{key}={} ", shell_quote(&value))
                .expect("writing to a String cannot fail");
        }
    }
    command.push_str(&shell_quote(exe.as_os_str()));
    for arg in env::args_os().skip(1) {
        command.push(' ');
        command.push_str(&shell_quote(&arg));
    }
    println!("请求管理员权限...");
    let output = Command::new("osascript")
        .arg("-e")
        .arg("on run argv")
        .arg("-e")
        .arg("do shell script (item 1 of argv) with administrator privileges")
        .arg("--")
        .arg(&command)
        .output()
        .map_err(|error| InjectError::io("运行 osascript 请求管理员权限失败", error))?;
    if !output.status.success() {
        return Err(InjectError::ElevationFailed {
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    print!("{}", String::from_utf8_lossy(&output.stdout));

    Ok(())
}
