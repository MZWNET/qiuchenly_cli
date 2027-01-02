//! Installation orchestration for downloaded Adobe DMG and PIMX ZIP packages.

mod dmg;
mod payload;

use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use qiuchenly_core::macos::{self, apps, process};
use serde::Serialize;

use crate::model::{Application, DownloadedProduct};
use crate::pimx::InstallContext;
use crate::{AdobeError, Result, database, system};

pub(crate) fn install_products(
    products: &[DownloadedProduct],
    destination: &Path,
    language: &str,
) -> Result<(PathBuf, Vec<String>)> {
    let mut warnings = Vec::new();
    match install_products_inner(products, destination, language, &mut warnings) {
        Ok(main_path) => Ok((main_path, warnings)),
        Err(error) if warnings.is_empty() => Err(error),
        Err(error) => Err(error.context(format!(
            "安装失败（期间产生 {} 条警告: {}）",
            warnings.len(),
            warnings.join("；")
        ))),
    }
}

fn install_products_inner(
    products: &[DownloadedProduct],
    destination: &Path,
    language: &str,
    warnings: &mut Vec<String>,
) -> Result<PathBuf> {
    if products.is_empty() {
        return Err(AdobeError::InvalidData(
            "没有待安装的 Adobe 产品".to_owned(),
        ));
    }
    let architecture = current_architecture().map_err(|error| error.context("获取系统架构"))?;
    let home = home_path().map_err(|error| error.context("获取用户主目录"))?;
    let mut application_xml = None;
    let mut main_path = None;
    for (index, product) in products.iter().enumerate() {
        let application = &product.application;
        if application.is_dmg {
            dmg::install_dmg_package(product)?;
            continue;
        }
        let mut context = InstallContext::new(
            &application.install_dir,
            destination,
            &home,
            &product.directory,
            &application.base_version,
            language,
            &architecture,
        )
        .map_err(|error| error.context(format!("解析安装目录 {}", application.install_dir)))?;
        if system::is_system_path(&context.install_dir) {
            process::run(Command::new("sudo").arg("-v"), "缓存管理员授权")?;
        }
        for downloaded in &product.packages {
            let package = &downloaded.package;
            let extension = downloaded
                .path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if extension == "dmg" {
                dmg::install_dmg_package(product)
                    .map_err(|error| error.context(format!("安装 {}", package.name)))?;
                continue;
            }
            if let Some(xml) = payload::install_zip_package(downloaded, &mut context, warnings)? {
                application_xml = Some(xml);
            }
        }
        if index == products.len() - 1 {
            main_path = Some(main_app_path(application, &context.install_dir)?);
        }
    }
    let main = products.last().expect("products was checked non-empty");
    if main.application.is_dmg {
        // DMG/PKG installers register themselves, so skip the ZIP config and DB steps.
        let main_path = acrobat_main_path()?;
        apps::clear_extended_attributes(&main_path)?;
        return Ok(main_path);
    }
    let main_path = main_path.expect("loop sets main_path for the last product");
    let username =
        env::var("USER").map_err(|error| AdobeError::env_var("获取当前用户名", error))?;
    save_config(main, &main_path, &username, application_xml.as_deref())?;
    let main_xml = application_xml.as_deref();
    if macos::is_root() {
        database::register(products, language, main_xml)
            .map_err(|error| error.context("写入 Adobe 安装数据库"))?;
    } else if let Err(error) = database::register(products, language, main_xml) {
        // Non-root database registration requires elevation; do not fail a completed install.
        system::push_warning(
            warnings,
            format!("Adobe 数据库注册失败，安装仍已完成: {error}"),
        );
    }
    apps::clear_extended_attributes(&main_path)?;

    Ok(main_path)
}

fn map_architecture(uname: &str) -> &'static str {
    if uname.contains("arm") || uname == "aarch64" {
        "arm64"
    } else {
        "x64"
    }
}

fn current_architecture() -> Result<String> {
    let output = process::output(Command::new("uname").arg("-m"), "uname")?;

    Ok(map_architecture(String::from_utf8_lossy(&output.stdout).trim()).to_owned())
}

fn home_path() -> Result<PathBuf> {
    if macos::is_root() {
        Ok(PathBuf::from("/var/root"))
    } else {
        env::var("HOME")
            .map(PathBuf::from)
            .map_err(|error| AdobeError::env_var("获取 HOME 环境变量", error))
    }
}

// The first .app path component of app_launch relative to INSTALLDIR is the main bundle.
fn main_app_path(application: &Application, install_dir: &Path) -> Result<PathBuf> {
    let relative = application
        .app_launch
        .replace("[INSTALLDIR]/", "")
        .replace("[InstallDir]/", "");
    let Some(first) = Path::new(&relative).components().next() else {
        return Err(AdobeError::InvalidData(format!(
            "app_launch 未提供相对路径: {}",
            application.app_launch
        )));
    };
    let Component::Normal(name) = first else {
        return Err(AdobeError::InvalidData(format!(
            "app_launch 相对路径无效: {}",
            application.app_launch
        )));
    };
    let app = install_dir.join(name);
    if app.extension().is_none_or(|ext| ext != "app") {
        return Err(AdobeError::InvalidData(format!(
            "app_launch 首个组件不是 .app: {}",
            app.display()
        )));
    }
    if !app.exists() {
        return Err(AdobeError::InvalidData(format!(
            "主应用不存在: {}",
            app.display()
        )));
    }
    Ok(app)
}

fn acrobat_candidates() -> [PathBuf; 2] {
    [
        PathBuf::from("/Applications/Adobe Acrobat DC/Adobe Acrobat.app"),
        PathBuf::from("/Applications/Adobe Acrobat Reader DC.app"),
    ]
}

fn acrobat_main_path() -> Result<PathBuf> {
    acrobat_candidates()
        .into_iter()
        .find(|path| path.is_dir())
        .ok_or_else(|| {
            AdobeError::InvalidData("installer 已退出，但未找到 Adobe Acrobat 主应用".to_owned())
        })
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProductConfig {
    application_xml_path: String,
    supported_languages: Vec<String>,
    username: String,
    global_support_paths: Vec<String>,
    user_paths: Vec<String>,
}

fn save_config(
    product: &DownloadedProduct,
    main_path: &Path,
    username: &str,
    application_xml: Option<&Path>,
) -> Result<()> {
    let application = &product.application;
    let Some(xml_path) = application_xml else {
        return Err(AdobeError::InvalidData(
            "缺少 application.xml，无法保存产品配置".to_owned(),
        ));
    };
    let config = ProductConfig {
        application_xml_path: xml_path.display().to_string(),
        supported_languages: application.supported_languages.clone(),
        username: username.to_owned(),
        global_support_paths: vec![
            "/Library/Application Support/Adobe".to_owned(),
            "/Library/Preferences".to_owned(),
        ],
        user_paths: vec![format!(
            "{}/Library/Application Support/Adobe",
            home_path()?.display()
        )],
    };
    let target = main_path
        .join("Contents")
        .join("Resources")
        .join("qiuchen_config.json");
    let content = serde_json::to_string_pretty(&config)
        .map_err(|error| AdobeError::json("序列化产品配置", error))?;
    let staging = tempfile::tempdir().map_err(|error| AdobeError::io("创建配置暂存目录", error))?;
    let staged = staging.path().join("qiuchen_config.json");
    fs::write(&staged, content)
        .map_err(|error| AdobeError::io(format!("写入 {}", staged.display()), error))?;
    system::install_file(&staged, &target).map_err(|error| error.context("保存产品配置"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::model::fixtures;

    fn application() -> Application {
        Application {
            family_name: Some("Photoshop".to_owned()),
            product_version: "28.0.0.20".to_owned(),
            base_version: "28.0".to_owned(),
            install_dir: "[AdobeProgramFiles]/Adobe Photoshop 2027".to_owned(),
            app_launch: "[INSTALLDIR]/Adobe Photoshop 2027.app/Contents/MacOS/Adobe Photoshop 2027"
                .to_owned(),
            supported_languages: vec!["en_US".to_owned(), "zh_CN".to_owned()],
            cdn: "https://ccmdls.adobe.com".to_owned(),
            ..fixtures::application("PHSP", "Photoshop")
        }
    }

    #[test]
    fn maps_uname_to_adobe_architecture() {
        assert_eq!(map_architecture("arm64"), "arm64");
        assert_eq!(map_architecture("aarch64"), "arm64");
        assert_eq!(map_architecture("x86_64"), "x64");
        assert_eq!(map_architecture("amd64"), "x64");
    }

    #[test]
    fn derives_main_app_from_app_launch() {
        let dir = tempfile::tempdir().unwrap();
        let install_dir = dir.path().join("Adobe Photoshop 2027");
        let app = install_dir.join("Adobe Photoshop 2027.app");
        fs::create_dir_all(&app).unwrap();
        let path = main_app_path(&application(), &install_dir).unwrap();
        assert_eq!(path, app);
    }

    #[test]
    fn rejects_non_app_launch_prefix() {
        let expected = application();
        main_app_path(&expected, Path::new("/tmp/x")).unwrap_err();
        let mut renamed = expected;
        renamed.app_launch = "[INSTALLDIR]/bin/tool".to_owned();
        main_app_path(&renamed, Path::new("/tmp/x")).unwrap_err();
    }

    #[test]
    fn saves_product_config() {
        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir.path().join("App.app");
        let resources = app_dir.join("Contents/Resources");
        fs::create_dir_all(&resources).unwrap();
        let main_xml = dir.path().join("application.xml");
        fs::write(&main_xml, "<Configuration/>").unwrap();
        let product = DownloadedProduct {
            application: application(),
            directory: dir.path().to_path_buf(),
            packages: Vec::new(),
        };
        save_config(&product, &app_dir, "tester", Some(&main_xml)).unwrap();
        let config: Value = serde_json::from_str(
            &fs::read_to_string(resources.join("qiuchen_config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(config["applicationXmlPath"], main_xml.display().to_string());
        assert_eq!(config["supportedLanguages"][0], "en_US");
        assert_eq!(config["supportedLanguages"][1], "zh_CN");
        assert_eq!(config["username"], "tester");
        assert_eq!(
            config["globalSupportPaths"][0],
            "/Library/Application Support/Adobe"
        );
        assert!(
            config["userPaths"][0]
                .as_str()
                .unwrap()
                .ends_with("/Library/Application Support/Adobe")
        );
    }
}
