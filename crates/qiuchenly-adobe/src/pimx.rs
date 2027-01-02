//! Decoding, placeholder expansion, asset deployment, and command execution for PIMX files.

use std::fs;
use std::io::{self, Cursor, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use qiuchenly_core::macos::process;
use roxmltree::{Document, Node};

use crate::{AdobeError, Result, system};

const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

#[derive(Debug)]
pub(crate) struct InstallContext {
    pub(crate) staging_folder: PathBuf,
    pub(crate) destination: PathBuf,
    pub(crate) install_dir: PathBuf,
    pub(crate) base_version: String,
    pub(crate) language: String,
    pub(crate) architecture: String,
    pub(crate) home: PathBuf,
}

pub(crate) fn lzma2_dict_size(prop: u8) -> u64 {
    let base = (u64::from(prop) & 1) | 2;
    let shift = (u32::from(prop) >> 1) + 11;
    base.checked_shl(shift).unwrap_or(u64::MAX)
}

const MAX_PIMX_BYTES: usize = 64 * 1024 * 1024;

struct LimitedWriter {
    inner: Vec<u8>,
    limit: usize,
}

impl Write for LimitedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let remaining = self.limit.saturating_sub(self.inner.len());
        if buf.len() > remaining {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "PIMX 解压后大小超过上限",
            ));
        }
        self.inner.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn decode_pimx(bytes: &[u8]) -> Result<String> {
    let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if body.first() == Some(&b'<') {
        return String::from_utf8(body.to_vec())
            .map_err(|error| AdobeError::utf8("PIMX 不是有效的 UTF-8 文本", error));
    }
    let Some((prop, compressed)) = body.split_first() else {
        return Err(AdobeError::InvalidData("PIMX 文件为空".to_owned()));
    };
    if *prop > 40 || lzma2_dict_size(*prop) > 1 << 32 {
        return Err(AdobeError::InvalidData(format!(
            "PIMX 属性字节 {prop} 无效，字典大小超过 4GiB"
        )));
    }
    let mut output = LimitedWriter {
        inner: Vec::new(),
        limit: MAX_PIMX_BYTES,
    };
    lzma_rs::lzma2_decompress(&mut Cursor::new(compressed), &mut output)
        .map_err(|error| AdobeError::lzma("解压 PIMX LZMA2 数据", error))?;
    String::from_utf8(output.inner)
        .map_err(|error| AdobeError::utf8("解压后的 PIMX 不是有效的 UTF-8 文本", error))
}

impl InstallContext {
    pub(crate) fn new(
        template: &str,
        destination: &Path,
        home: &Path,
        staging_folder: &Path,
        base_version: &str,
        language: &str,
        architecture: &str,
    ) -> Result<Self> {
        let mut context = Self {
            staging_folder: destination.to_path_buf(),
            destination: destination.to_path_buf(),
            install_dir: destination.to_path_buf(),
            base_version: String::new(),
            language: String::new(),
            architecture: String::new(),
            home: home.to_path_buf(),
        };
        context.install_dir = PathBuf::from(context.expand(template)?);
        context.staging_folder = staging_folder.to_path_buf();
        base_version.clone_into(&mut context.base_version);
        language.clone_into(&mut context.language);
        architecture.clone_into(&mut context.architecture);
        Ok(context)
    }

    pub(crate) fn expand(&self, text: &str) -> Result<String> {
        let home = self.home.display().to_string();
        let replacements = [
            ("[StagingFolder]", self.staging_folder.display().to_string()),
            ("[INSTALLDIR]", self.install_dir.display().to_string()),
            ("[InstallDir]", self.install_dir.display().to_string()),
            (
                "[AdobeProgramFiles]",
                self.destination.display().to_string(),
            ),
            (
                "[AdobeCommon]",
                "/Library/Application Support/Adobe".to_owned(),
            ),
            (
                "[GLOBAL_SUPPORT]",
                "/Library/Application Support".to_owned(),
            ),
            (
                "[SharedApplicationData]",
                "/Library/Application Support".to_owned(),
            ),
            ("[UserPreferences]", format!("{home}/Library/Preferences")),
            (
                "[UserCommon]",
                format!("{home}/Library/Application Support"),
            ),
            ("[UserLibrary]", format!("{home}/Library")),
            ("[USER]", home.clone()),
            ("[UserHome]", home.clone()),
            ("[UserDocuments]", format!("{home}/Documents")),
            ("[SharedDocuments]", "/Users/Shared".to_owned()),
            ("[installLanguage]", self.language.clone()),
            ("[OSArchitecture]", self.architecture.clone()),
            ("$APPBASEVERSION", self.base_version.clone()),
            ("[prefMigration]", "1".to_owned()),
        ];
        let mut expanded = text.to_owned();
        for (token, value) in replacements {
            expanded = expanded.replace(token, &value);
        }
        if let Some(unknown) = unknown_placeholder(&expanded) {
            return Err(AdobeError::InvalidData(format!(
                "不支持的占位符: {unknown}"
            )));
        }
        Ok(expanded)
    }
}

fn unknown_placeholder(text: &str) -> Option<String> {
    let mut start = None;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'[' => start = Some(index),
            b']' => {
                if let Some(begin) = start {
                    let token = &text[begin..=index];
                    if !token.contains('/') {
                        return Some(token.to_owned());
                    }
                    start = None;
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn install_pimx(
    xml: &str,
    context: &InstallContext,
    warnings: &mut Vec<String>,
) -> Result<Option<PathBuf>> {
    let document = Document::parse(xml).map_err(|error| AdobeError::xml("解析 PIMX XML", error))?;
    let root = document.root_element();
    if root.tag_name().name() != "Package" {
        return Err(AdobeError::InvalidData(format!(
            "PIMX 根节点不是 Package: {}",
            root.tag_name().name()
        )));
    }
    let mut application_xml = None;
    for section in root.children().filter(Node::is_element) {
        match section.tag_name().name() {
            "Assets" => {
                if let Some(xml) = install_assets(&section, context, warnings)? {
                    application_xml = Some(xml);
                }
            }
            "Commands" => run_commands(&section, context)?,
            // Package-level Condition nodes were already evaluated during download selection.
            _ => {}
        }
    }
    Ok(application_xml)
}

fn install_assets(
    assets: &Node<'_, '_>,
    context: &InstallContext,
    warnings: &mut Vec<String>,
) -> Result<Option<PathBuf>> {
    let mut application_xml = None;
    for asset in assets.children().filter(Node::is_element) {
        if asset.tag_name().name() != "Asset" {
            return Err(AdobeError::InvalidData(format!(
                "Assets 中出现未知节点: {}",
                asset.tag_name().name()
            )));
        }
        if asset
            .attribute("ignoreAsset")
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
        {
            continue;
        }
        let source = asset
            .attribute("source")
            .ok_or_else(|| AdobeError::InvalidData("Asset 缺少 source 属性".to_owned()))?;
        let target = asset
            .attribute("target")
            .ok_or_else(|| AdobeError::InvalidData("Asset 缺少 target 属性".to_owned()))?;
        let recursive = asset
            .attribute("recursive")
            .is_some_and(|value| value.eq_ignore_ascii_case("true"));
        let source = context.expand(source)?;
        let target = validate_target(&context.expand(target)?)?;
        system::copy_asset(Path::new(&source), &target, recursive, warnings)
            .map_err(|error| error.context(format!("安装资产 {source} 到 {}", target.display())))?;
        if let Some(xml) = application_xml_path(&target) {
            application_xml = Some(xml);
        }
    }
    Ok(application_xml)
}

fn application_xml_path(target: &Path) -> Option<PathBuf> {
    let in_amt = target
        .parent()
        .is_some_and(|parent| parent.file_name().is_some_and(|name| name == "AMT"));
    if target.is_dir() {
        if target.file_name().is_some_and(|name| name == "AMT") {
            let xml = target.join("application.xml");
            if xml.is_file() {
                return Some(xml);
            }
        }
    } else if in_amt
        && target
            .file_name()
            .is_some_and(|name| name == "application.xml")
    {
        return Some(target.to_path_buf());
    }
    None
}

fn validate_target(target: &str) -> Result<PathBuf> {
    let path = PathBuf::from(target);
    if !path.is_absolute() {
        return Err(AdobeError::InvalidData(format!(
            "PIMX 目标路径不是绝对路径: {target}"
        )));
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(AdobeError::InvalidData(format!(
            "PIMX 目标路径包含目录穿越: {target}"
        )));
    }
    Ok(path)
}

fn child_text<'a>(node: &Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|child| child.has_tag_name(tag))
        .and_then(|child| child.text())
}

fn expand_path(node: &Node<'_, '_>, context: &InstallContext, tag: &str) -> Result<PathBuf> {
    let text = child_text(node, tag).ok_or_else(|| {
        AdobeError::InvalidData(format!("PIMX 命令 {} 缺少 {tag}", node.tag_name().name()))
    })?;
    validate_target(&context.expand(text.trim())?)
}

fn run_commands(commands: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    for command in commands.children().filter(Node::is_element) {
        match command.tag_name().name() {
            // FolderIcon only affects Finder folder appearance.
            "FolderIcon" => {}
            "Permission" => run_permission(&command, context)?,
            "Owner" => run_owner(&command, context)?,
            "RegisterApplication" => register_application(&command, context)?,
            "InstallUserPref" => install_user_pref(&command, context)?,
            "RunProgram" => run_program(&command, context)?,
            "DeleteFile" => delete_file(&command, context)?,
            "DeleteDirectory" => delete_directory(&command, context)?,
            "CreateDirectory" | "CreateFolder" => create_directory(&command, context)?,
            "CreateSymlink" => create_symlink_command(&command, context)?,
            other => {
                return Err(AdobeError::InvalidData(format!(
                    "不支持的 PIMX 命令: {other}"
                )));
            }
        }
    }
    Ok(())
}

fn run_permission(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let path = expand_path(command, context, "Path")?;
    let value = child_text(command, "PermissionValue")
        .ok_or_else(|| AdobeError::InvalidData("Permission 缺少 PermissionValue".to_owned()))?
        .trim();
    if value.is_empty() || value.starts_with('-') {
        return Err(AdobeError::InvalidData(format!(
            "PermissionValue 无效: {value}"
        )));
    }
    let mut chmod = if system::is_system_path(&path) {
        system::privileged_command("chmod")
    } else {
        Command::new("chmod")
    };
    process::run(
        chmod.args(["-R", value, "--"]).arg(&path),
        &format!("设置 {} 权限为 {value}", path.display()),
    )?;
    Ok(())
}

fn run_owner(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let path = expand_path(command, context, "Path")?;
    let user = child_text(command, "User")
        .ok_or_else(|| AdobeError::InvalidData("Owner 缺少 User".to_owned()))?
        .trim();
    let group = child_text(command, "Group")
        .ok_or_else(|| AdobeError::InvalidData("Owner 缺少 Group".to_owned()))?
        .trim();
    if user.is_empty() || user.starts_with('-') || user.contains(':') || group.contains(':') {
        return Err(AdobeError::InvalidData(format!(
            "Owner 用户或组无效: {user}:{group}"
        )));
    }
    process::run(
        system::privileged_command("chown")
            .arg("-R")
            .arg(format!("{user}:{group}"))
            .arg("--")
            .arg(&path),
        &format!("设置 {} 所有者为 {user}:{group}", path.display()),
    )?;
    Ok(())
}

fn register_application(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let path = expand_path(command, context, "Path")?;
    if !Path::new(LSREGISTER).exists() {
        return Err(AdobeError::InvalidData("lsregister 工具不存在".to_owned()));
    }
    process::run(
        Command::new(LSREGISTER).arg("-f").arg(&path),
        &format!("注册应用 {}", path.display()),
    )?;
    Ok(())
}

fn install_user_pref(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let path = expand_path(command, context, "Path")?;
    system::create_user_pref(&path)
}

fn run_program(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let install = command
        .children()
        .find(|child| child.has_tag_name("InstallCommand"))
        .ok_or_else(|| AdobeError::InvalidData("RunProgram 缺少 InstallCommand".to_owned()))?;
    let user_mode = install
        .attribute("runInUserMode")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let program = child_text(&install, "Path")
        .ok_or_else(|| AdobeError::InvalidData("InstallCommand 缺少 Path".to_owned()))?;
    let program = context.expand(program.trim())?;
    let mut arguments = Vec::new();
    if let Some(nodes) = install
        .children()
        .find(|child| child.has_tag_name("Arguments"))
    {
        for argument in nodes
            .children()
            .filter(|child| child.has_tag_name("Argument"))
        {
            arguments.push(context.expand(argument.text().unwrap_or_default().trim())?);
        }
    }
    let success_codes = if let Some(nodes) = install
        .children()
        .find(|child| child.has_tag_name("SuccessExitCodes"))
    {
        nodes
            .children()
            .filter(|child| child.has_tag_name("ExitCode"))
            .map(|code| {
                code.text()
                    .unwrap_or_default()
                    .trim()
                    .parse::<i32>()
                    .map_err(|error| AdobeError::parse_int("解析 SuccessExitCodes", error))
            })
            .collect::<Result<Vec<i32>>>()?
    } else {
        vec![0]
    };
    let mut process = if user_mode {
        Command::new(&program)
    } else {
        system::privileged_command(&program)
    };
    process.args(&arguments);
    let status = process
        .status()
        .map_err(|error| AdobeError::io(format!("运行 {program}"), error))?;
    let code = status.code().unwrap_or(-1);
    if !success_codes.contains(&code) {
        return Err(AdobeError::CommandExit {
            program,
            code,
            expected: success_codes,
        });
    }
    Ok(())
}

fn delete_file(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let path = expand_path(command, context, "Path")?;
    if let Ok(metadata) = fs::symlink_metadata(&path)
        && !metadata.file_type().is_dir()
    {
        system::remove_path(&path)?;
    }
    Ok(())
}

fn delete_directory(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let path = expand_path(command, context, "Path")?;
    if fs::symlink_metadata(&path).is_ok() {
        system::remove_path(&path)?;
    }
    Ok(())
}

fn create_directory(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    let path = expand_path(command, context, "Path")?;
    system::create_directory(&path)
}

fn create_symlink_command(command: &Node<'_, '_>, context: &InstallContext) -> Result<()> {
    // Symlink targets may be relative, so only the link destination goes through validate_target.
    let target = child_text(command, "Target")
        .ok_or_else(|| AdobeError::InvalidData("PIMX 命令 CreateSymlink 缺少 Target".to_owned()))?;
    let pointee = PathBuf::from(context.expand(target.trim())?);
    let link = expand_path(command, context, "Path")?;
    system::create_symlink(&pointee, &link)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{self as unix_fs, PermissionsExt as _};

    use super::*;

    fn test_context(staging: &Path, home: &Path) -> InstallContext {
        InstallContext::new(
            "[AdobeProgramFiles]/Adobe Test",
            &home.join("Applications"),
            home,
            staging,
            "1.0",
            "en_US",
            "arm64",
        )
        .unwrap()
    }

    #[test]
    fn computes_lzma2_dict_size() {
        assert_eq!(lzma2_dict_size(0), 4096);
        assert_eq!(lzma2_dict_size(24), 16 * 1024 * 1024);
        assert_eq!(lzma2_dict_size(40), 1 << 32);
        assert!(lzma2_dict_size(41) > 1 << 32);
        assert!(lzma2_dict_size(u8::MAX) > 1 << 32);
    }

    #[test]
    fn resolves_install_dir_placeholders() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            InstallContext::new(
                "[AdobeProgramFiles]/Adobe Photoshop 2027",
                Path::new("/Applications"),
                home.path(),
                home.path(),
                "1.0",
                "en_US",
                "arm64"
            )
            .unwrap()
            .install_dir,
            PathBuf::from("/Applications/Adobe Photoshop 2027")
        );
        assert_eq!(
            InstallContext::new(
                "[AdobeCommon]/Shared",
                Path::new("/Applications"),
                home.path(),
                home.path(),
                "1.0",
                "en_US",
                "arm64"
            )
            .unwrap()
            .install_dir,
            PathBuf::from("/Library/Application Support/Adobe/Shared")
        );
    }

    #[test]
    fn initializes_context_before_resolving_install_dir() {
        let home = tempfile::tempdir().unwrap();
        let destination = home.path().join("Applications");
        let staging = home.path().join("staging");
        let context = InstallContext::new(
            "[StagingFolder]/[installLanguage]$APPBASEVERSION[OSArchitecture]",
            &destination,
            home.path(),
            &staging,
            "1.0",
            "en_US",
            "arm64",
        )
        .unwrap();
        assert_eq!(context.install_dir, destination.join(""));
        assert_eq!(
            context
                .expand("[StagingFolder]/[installLanguage]/$APPBASEVERSION/[OSArchitecture]")
                .unwrap(),
            format!("{}/en_US/1.0/arm64", staging.display())
        );
        InstallContext::new(
            "[Unknown]",
            &destination,
            home.path(),
            &staging,
            "1.0",
            "en_US",
            "arm64",
        )
        .unwrap_err();
    }

    #[test]
    fn decodes_plain_and_lzma2_pimx() {
        let xml = r#"<?xml version="1.0"?><Package><PackageName>Test</PackageName></Package>"#;
        assert_eq!(decode_pimx(xml.as_bytes()).unwrap(), xml);
        let mut compressed = Vec::new();
        lzma_rs::lzma2_compress(&mut xml.as_bytes(), &mut compressed).unwrap();
        let mut bytes = vec![24_u8];
        bytes.extend_from_slice(&compressed);
        assert_eq!(decode_pimx(&bytes).unwrap(), xml);
        decode_pimx(&[41, 0]).unwrap_err();
        decode_pimx(&[u8::MAX, 0]).unwrap_err();
    }

    #[test]
    fn expands_known_placeholders_and_rejects_unknown() {
        let staging = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let context = test_context(staging.path(), home.path());
        assert_eq!(context.expand("[installLanguage]").unwrap(), "en_US");
        assert_eq!(context.expand("$APPBASEVERSION").unwrap(), "1.0");
        assert_eq!(
            context.expand("[AdobeCommon]/AMT").unwrap(),
            "/Library/Application Support/Adobe/AMT"
        );
        assert_eq!(
            context.expand("[UserPreferences]/x").unwrap(),
            home.path()
                .join("Library/Preferences/x")
                .display()
                .to_string()
        );
        context.expand("[Bogus]").unwrap_err();
        context.expand("[foo]bar").unwrap_err();
    }

    #[test]
    fn installs_assets_from_plain_xml() {
        let staging = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        fs::write(staging.path().join("payload.txt"), "data").unwrap();
        fs::create_dir_all(staging.path().join("Settings")).unwrap();
        fs::write(staging.path().join("Settings").join("theme.txt"), "theme").unwrap();
        let xml = r#"<Package><Assets>
            <Asset source="[StagingFolder]/payload.txt" target="[UserPreferences]/payload.txt"/>
            <Asset source="[StagingFolder]/Settings" target="[UserCommon]/Adobe/Test/Settings" recursive="true"/>
            <Asset source="[StagingFolder]/missing.txt" target="[UserPreferences]/missing.txt"/>
            <Asset source="[StagingFolder]/payload.txt" target="[UserPreferences]/ignored.txt" ignoreAsset="true"/>
        </Assets></Package>"#;
        let context = test_context(staging.path(), home.path());
        let mut warnings = Vec::new();
        let tracked = install_pimx(xml, &context, &mut warnings).unwrap();
        let preferences = home.path().join("Library/Preferences");
        assert_eq!(
            fs::read_to_string(preferences.join("payload.txt")).unwrap(),
            "data"
        );
        assert_eq!(
            fs::read_to_string(
                home.path()
                    .join("Library/Application Support/Adobe/Test/Settings/theme.txt")
            )
            .unwrap(),
            "theme"
        );
        assert!(!preferences.join("missing.txt").exists());
        assert!(!preferences.join("ignored.txt").exists());
        assert!(tracked.is_none());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("missing.txt"));
    }

    #[test]
    fn tracks_application_xml_in_amt_directory() {
        let staging = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let amt = staging.path().join("AMT");
        fs::create_dir_all(&amt).unwrap();
        fs::write(amt.join("application.xml"), "<Configuration/>").unwrap();
        let xml = r#"<Package><Assets>
            <Asset source="[StagingFolder]/AMT" target="[UserCommon]/Adobe/Test/AMT" recursive="true"/>
            <Asset source="[StagingFolder]/AMT/application.xml" target="[UserCommon]/Adobe/Test/Alt/AMT/application.xml"/>
        </Assets></Package>"#;
        let context = test_context(staging.path(), home.path());
        let mut warnings = Vec::new();
        let mut tracked = install_pimx(xml, &context, &mut warnings).unwrap();
        let base = home.path().join("Library/Application Support/Adobe/Test");
        assert_eq!(
            tracked,
            Some(base.join("Alt").join("AMT").join("application.xml"))
        );
        assert_eq!(
            install_pimx("<Package/>", &context, &mut warnings).unwrap(),
            None
        );
        assert_eq!(
            tracked,
            Some(base.join("Alt").join("AMT").join("application.xml"))
        );
        let next_xml = r#"<Package><Assets><Asset source="[StagingFolder]/AMT/application.xml" target="[UserCommon]/Adobe/Test/Last/AMT/application.xml"/></Assets></Package>"#;
        if let Some(xml) = install_pimx(next_xml, &context, &mut warnings).unwrap() {
            tracked = Some(xml);
        }
        assert_eq!(
            tracked,
            Some(base.join("Last").join("AMT").join("application.xml"))
        );
    }

    #[test]
    fn preserves_symlink_and_executable_mode() {
        let staging = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let bundle = staging.path().join("Bundle");
        fs::create_dir_all(&bundle).unwrap();
        let bin = bundle.join("bin.sh");
        fs::write(&bin, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        unix_fs::symlink("bin.sh", bundle.join("link")).unwrap();
        let xml = r#"<Package><Assets>
            <Asset source="[StagingFolder]/Bundle" target="[UserCommon]/Adobe/Test/Bundle" recursive="true"/>
        </Assets></Package>"#;
        let context = test_context(staging.path(), home.path());
        install_pimx(xml, &context, &mut Vec::new()).unwrap();
        let target = home
            .path()
            .join("Library/Application Support/Adobe/Test/Bundle");
        assert!(
            fs::metadata(target.join("bin.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o111
                != 0
        );
        assert_eq!(
            fs::read_link(target.join("link")).unwrap(),
            PathBuf::from("bin.sh")
        );
    }

    #[test]
    fn rejects_target_traversal() {
        let staging = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let xml = r#"<Package><Assets>
            <Asset source="[StagingFolder]/x" target="[UserPreferences]/../../../evil.txt"/>
        </Assets></Package>"#;
        let context = test_context(staging.path(), home.path());
        let error = install_pimx(xml, &context, &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains("穿越"));
    }

    #[test]
    fn rejects_unknown_command() {
        let staging = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let xml = "<Package><Commands><MysteryCommand><Path>[INSTALLDIR]</Path></MysteryCommand></Commands></Package>";
        let context = test_context(staging.path(), home.path());
        let error = install_pimx(xml, &context, &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains("不支持的 PIMX 命令"));
    }

    #[test]
    fn validates_command_paths_and_permission_flags_while_allowing_relative_symlinks() {
        let staging = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let context = test_context(staging.path(), home.path());
        let traversal = "<Package><Commands><DeleteDirectory><Path>[UserPreferences]/../../../tmp/evil</Path></DeleteDirectory></Commands></Package>";
        assert!(
            install_pimx(traversal, &context, &mut Vec::new())
                .unwrap_err()
                .to_string()
                .contains("穿越")
        );
        let bad_mode = "<Package><Commands><Permission><Path>[INSTALLDIR]</Path><PermissionValue>-R</PermissionValue></Permission></Commands></Package>";
        assert!(
            install_pimx(bad_mode, &context, &mut Vec::new())
                .unwrap_err()
                .to_string()
                .contains("PermissionValue 无效")
        );
        let symlink = "<Package><Commands><CreateSymlink><Target>../Frameworks/Core</Target><Path>[UserCommon]/link</Path></CreateSymlink></Commands></Package>";
        install_pimx(symlink, &context, &mut Vec::new()).unwrap();
        assert_eq!(
            fs::read_link(home.path().join("Library/Application Support/link")).unwrap(),
            PathBuf::from("../Frameworks/Core")
        );
    }

    #[test]
    fn limited_writer_rejects_oversized_output() {
        let mut writer = LimitedWriter {
            inner: Vec::new(),
            limit: 4,
        };
        assert_eq!(writer.write(b"ab").unwrap(), 2);
        writer.write(b"cde").unwrap_err();
        assert_eq!(writer.inner, b"ab");
    }
}
