//! Installation of `.pkg` installers shipped inside Adobe `.dmg` disk images.

use std::fs;
use std::path::Path;

use plist::{Dictionary, Value};
use qiuchenly_core::macos::archive::image::MountedImage;
use qiuchenly_core::macos::process;
use roxmltree::Document;
use walkdir::WalkDir;

use crate::model::DownloadedProduct;
use crate::{AdobeError, Result, system};

pub(super) fn install_dmg_package(product: &DownloadedProduct) -> Result<()> {
    let mut dmgs = Vec::new();
    for downloaded in &product.packages {
        if downloaded
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dmg"))
        {
            dmgs.push(downloaded);
        }
    }
    let [downloaded] = dmgs.as_slice() else {
        return Err(AdobeError::InvalidData(if dmgs.is_empty() {
            "DMG 产品未提供 DMG 包".to_owned()
        } else {
            "产品包含多个 DMG 包，无法确定安装介质".to_owned()
        }));
    };
    let mut image = MountedImage::attach(&downloaded.path).map_err(|error| {
        AdobeError::from(error).context(format!("挂载 {}", downloaded.path.display()))
    })?;
    let result = install_pkgs(image.path());
    let detach = image.detach();
    result?;
    detach.map_err(|error| AdobeError::from(error).context("卸载 DMG"))?;
    Ok(())
}

fn install_pkgs(root: &Path) -> Result<()> {
    let mut pkgs = Vec::new();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry
            .map_err(|error| AdobeError::walk_dir(format!("遍历 {}", root.display()), error))?;
        if entry.file_type().is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pkg"))
        {
            pkgs.push(entry.into_path());
        }
    }
    if pkgs.is_empty() {
        return Err(AdobeError::InvalidData("DMG 中未找到 .pkg".to_owned()));
    }
    for pkg in pkgs {
        let choices = arma_deselected_choices(&pkg)?;
        let choices_file = if choices.is_empty() {
            None
        } else {
            let xml = build_choices_xml(&choices);
            // Keep the tempdir guard alive until the installer command returns.
            let staging = tempfile::tempdir()
                .map_err(|error| AdobeError::io("创建 choices 暂存目录", error))?;
            let path = staging.path().join("choices.xml");
            fs::write(&path, xml).map_err(|error| AdobeError::io("写入 choices XML", error))?;
            Some((staging, path))
        };
        let mut command = system::privileged_command("/usr/sbin/installer");
        command
            .arg("-pkg")
            .arg(&pkg)
            .arg("-target")
            .arg("/")
            .arg("-verboseR");
        if let Some((_, path)) = &choices_file {
            command.arg("-applyChoiceChangesXML").arg(path);
        }
        process::run(&mut command, &format!("安装 {}", pkg.display()))?;
    }
    Ok(())
}

fn extract_choice_identifiers(choices_xml: &str) -> Vec<String> {
    let Ok(document) = Document::parse(choices_xml) else {
        return Vec::new();
    };
    let mut identifiers = Vec::new();
    for dict in document
        .descendants()
        .filter(|node| node.tag_name().name() == "dict")
    {
        let mut key = None;
        for child in dict.children().filter(roxmltree::Node::is_element) {
            match child.tag_name().name() {
                "key" => key = child.text(),
                "string" => {
                    if key.is_some_and(|key| key == "choiceIdentifier")
                        && let Some(text) = child.text()
                    {
                        identifiers.push(text.to_owned());
                    }
                    key = None;
                }
                _ => {}
            }
        }
    }
    identifiers
}

// ARMAgent is Adobe's background telemetry agent; deselect it during installation.
fn arma_deselected_choices(pkg: &Path) -> Result<Vec<String>> {
    let output = process::output(
        system::privileged_command("/usr/sbin/installer")
            .args(["-showChoicesXML", "-pkg"])
            .arg(pkg)
            .arg("-target")
            .arg("/"),
        &format!("查询 {} 的安装选项", pkg.display()),
    )?;
    let xml = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(extract_choice_identifiers(&xml)
        .into_iter()
        .filter(|identifier| identifier.contains("ARMAgent"))
        .collect())
}

fn build_choices_xml(identifiers: &[String]) -> String {
    let value = Value::Array(
        identifiers
            .iter()
            .map(|identifier| {
                let mut dict = Dictionary::new();
                dict.insert(
                    "choiceAttribute".to_owned(),
                    Value::String("selected".to_owned()),
                );
                dict.insert(
                    "choiceIdentifier".to_owned(),
                    Value::String(identifier.clone()),
                );
                dict.insert("attributeSetting".to_owned(), Value::Integer(0.into()));
                Value::Dictionary(dict)
            })
            .collect(),
    );
    let mut buffer = Vec::new();
    plist::to_writer_xml(&mut buffer, &value)
        .expect("serializing a plist dictionary array to a Vec cannot fail");
    String::from_utf8(buffer).expect("plist XML output is valid UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_arma_choice_identifiers() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array>
<dict><key>choiceIdentifier</key><string>com.adobe.armsvc</string><key>choiceAttribute</key><string>selected</string></dict>
<dict><key>choiceIdentifier</key><string>com.adobe.ARMAgent</string></dict>
<dict><key>otherKey</key><string>not-a-choice</string></dict>
</array></plist>"#;
        let identifiers = extract_choice_identifiers(xml);
        assert_eq!(identifiers, vec!["com.adobe.armsvc", "com.adobe.ARMAgent"]);
    }

    #[test]
    fn builds_choices_xml_with_deselection() {
        let xml = build_choices_xml(&["com.adobe.ARMA&gent<x>".to_owned()]);
        assert!(xml.contains("<string>com.adobe.ARMA&amp;gent&lt;x&gt;</string>"));
        assert!(xml.contains("<integer>0</integer>"));
    }
}
