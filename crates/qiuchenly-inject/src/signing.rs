//! Ad-hoc `codesign` re-signing and `tccutil` permission resets.

use std::io::Write as _;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::NamedTempFile;

use crate::config::AppConfig;
use crate::{InjectError, Result};

const ENTITLEMENTS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>com.apple.security.cs.allow-jit</key><true/>
	<key>com.apple.security.cs.allow-unsigned-executable-memory</key><true/>
	<key>com.apple.security.cs.disable-library-validation</key><true/>
	<key>com.apple.security.get-task-allow</key><true/>
</dict>
</plist>
"#;

pub(super) fn codesign(target: &Path, deep: bool, with_entitlements: bool) -> Result<()> {
    let mut command = Command::new("codesign");
    command.args(["--force", "--sign", "-"]);
    if deep {
        command.arg("--deep");
    }
    let entitlements = if with_entitlements {
        let mut file =
            NamedTempFile::new().map_err(|error| InjectError::io("创建注入签名权限文件", error))?;
        file.write_all(ENTITLEMENTS.as_bytes())
            .map_err(|error| InjectError::io("写入注入签名权限", error))?;
        command.arg("--entitlements").arg(file.path());
        Some(file)
    } else {
        None
    };
    let description = format!("codesign 重签 {}", target.display());
    let status = command
        .arg(target)
        .status()
        .map_err(|error| InjectError::io(format!("运行 {description}"), error))?;
    drop(entitlements);
    if !status.success() {
        return Err(InjectError::CommandFailed {
            description,
            status,
        });
    }

    Ok(())
}

pub(super) fn reset_tcc(config: &AppConfig, bundle_id: &str) -> Result<()> {
    match &config.tccutil {
        Some(Value::Bool(true)) => reset_service("All", bundle_id)?,
        Some(Value::Array(services)) => {
            for service in services.iter().filter_map(Value::as_str) {
                reset_service(service, bundle_id)?;
            }
        }
        _ => {}
    }

    Ok(())
}

fn reset_service(service: &str, bundle_id: &str) -> Result<()> {
    let description = format!("tccutil reset {service} {bundle_id}");
    let status = Command::new("tccutil")
        .args(["reset", service, bundle_id])
        .status()
        .map_err(|error| InjectError::io(format!("运行 {description}"), error))?;
    if !status.success() {
        return Err(InjectError::CommandFailed {
            description,
            status,
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use plist::Value;

    use super::*;

    #[test]
    fn entitlements_xml_enables_expected_keys() {
        let value = Value::from_reader_xml(Cursor::new(ENTITLEMENTS.as_bytes())).unwrap();
        let dict = value.as_dictionary().unwrap();
        assert_eq!(dict.len(), 4);
        for key in [
            "com.apple.security.cs.allow-jit",
            "com.apple.security.cs.allow-unsigned-executable-memory",
            "com.apple.security.cs.disable-library-validation",
            "com.apple.security.get-task-allow",
        ] {
            assert_eq!(dict.get(key), Some(&Value::Boolean(true)), "{key}");
        }
    }
}
