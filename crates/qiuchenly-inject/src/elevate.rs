//! Privilege-elevation detection and re-execution through `osascript`.

use std::env;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::{self, ErrorKind};
use std::path::Path;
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

fn build_elevated_command<'a>(
    cwd: &Path,
    exe: &Path,
    env_vars: impl IntoIterator<Item = (&'a str, OsString)>,
    args: &[&str],
) -> String {
    let mut command = format!("cd {} && ", shell_quote(cwd.as_os_str()));
    for (key, value) in env_vars {
        write!(command, "{key}={} ", shell_quote(&value)).expect("writing to a String cannot fail");
    }
    command.push_str(&shell_quote(exe.as_os_str()));
    for arg in args {
        command.push(' ');
        command.push_str(&shell_quote(OsStr::new(arg)));
    }
    command
}

pub(super) fn run_elevated(args: &[&str]) -> Result<()> {
    if macos::is_root() {
        return Err(InjectError::AlreadyRoot);
    }
    let exe =
        env::current_exe().map_err(|error| InjectError::io("获取当前可执行文件路径失败", error))?;
    let cwd = env::current_dir().map_err(|error| InjectError::io("获取当前目录失败", error))?;
    let env_vars = ["HAYAKU_CONFIG", "HAYAKU_INJECT_DYLIB"]
        .into_iter()
        .filter_map(|key| env::var_os(key).map(|value| (key, value)));
    let command = build_elevated_command(&cwd, &exe, env_vars, args);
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

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_quoted_elevated_command_with_explicit_args() {
        let command = build_elevated_command(
            Path::new("/tmp/work dir"),
            Path::new("/usr/local/bin/qiuchenly"),
            [("HAYAKU_CONFIG", OsString::from("/tmp/a'b.json"))],
            &["inject", "--restore", "--", "com.example.App"],
        );
        assert_eq!(
            command,
            "cd '/tmp/work dir' && HAYAKU_CONFIG='/tmp/a'\\''b.json' '/usr/local/bin/qiuchenly' 'inject' '--restore' '--' 'com.example.App'"
        );
    }
}
