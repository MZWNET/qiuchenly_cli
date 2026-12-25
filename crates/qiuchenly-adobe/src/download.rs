//! Product download orchestration, package verification, and `driver.xml` generation.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use qiuchenly_core::transfer::aria2::Downloader;
use qiuchenly_core::transfer::checksum;

use crate::model::{
    self, Application, Dependency, DownloadedPackage, DownloadedProduct, Package, Product,
};
use crate::{AdobeError, Result, application, catalog};

pub(crate) async fn download_product(
    downloader: &Downloader,
    product: &Product,
    root: &Path,
    language: &str,
) -> Result<DownloadedProduct> {
    model::validate_path_segment(&product.sap_code, "SAPCode")?;
    let directory = root.join(&product.sap_code);
    fs::create_dir_all(&directory)
        .map_err(|error| AdobeError::io(format!("创建目录 {} 失败", directory.display()), error))?;

    let (application, application_json) = if product.build_guid.is_empty() {
        let Some(manifest_url) = product.manifest_url.as_deref() else {
            return Err(AdobeError::InvalidData(
                "缺少必需参数: buildGuid 或 manifestURL".to_owned(),
            ));
        };
        (fetch_apro_manifest(product, manifest_url).await?, None)
    } else {
        let (application, raw) = catalog::fetch_application(product).await?;
        (application, Some(raw))
    };
    application::ensure_language(&application, product, language)?;

    let arch = model::architecture(&product.platform);
    let os_version = system_os_version()?;
    let headers = catalog::download_headers();
    let mut packages = Vec::new();
    for package in application::select_packages(&application, language, arch, &os_version)? {
        let url = package_url(&application.cdn, &package.path)?;
        let path = downloader
            .download_with_headers(&url, &directory, Some(&package.full_name), &headers)
            .await
            .map_err(|error| {
                AdobeError::from(error).context(format!("下载 {} 失败", package.full_name))
            })?;
        verify_package(&path, package)
            .map_err(|error| error.context(format!("校验 {} 失败", package.full_name)))?;
        packages.push(DownloadedPackage {
            package: package.clone(),
            path,
        });
    }
    if packages.is_empty() {
        return Err(AdobeError::InvalidData(format!(
            "{} 没有匹配当前语言/架构的安装包",
            product.sap_code
        )));
    }
    if let Some(json) = application_json {
        fs::write(directory.join("application.json"), json).map_err(|error| {
            AdobeError::io(
                format!("写入 {} application.json 失败", product.sap_code),
                error,
            )
        })?;
    }
    write_driver(root, language, &application, &product.dependencies).map_err(|error| {
        error.context(format!("更新 {} 失败", root.join("driver.xml").display()))
    })?;
    Ok(DownloadedProduct {
        application,
        directory,
        packages,
    })
}

#[cfg(target_os = "macos")]
fn system_os_version() -> Result<String> {
    use std::process::Command;

    use qiuchenly_core::macos::process;

    let output = process::output(
        Command::new("/usr/bin/sw_vers").arg("-productVersion"),
        "获取系统版本",
    )?;
    let version = String::from_utf8(output.stdout)
        .map_err(|error| AdobeError::utf8("系统版本不是有效的 UTF-8", error))?;
    Ok(version.trim().to_owned())
}

#[cfg(not(target_os = "macos"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "matches the fallible macOS system_os_version signature"
)]
fn system_os_version() -> Result<String> {
    Ok("0.0".to_owned())
}

fn package_url(cdn: &str, path: &str) -> Result<String> {
    if path.starts_with("http://") || path.starts_with("https://") {
        return Ok(path.to_owned());
    }
    if path.is_empty() {
        return Err(AdobeError::InvalidData("安装包路径为空".to_owned()));
    }
    Ok(format!(
        "{}/{}",
        cdn.trim_end_matches('/'),
        path.trim_start_matches('/')
    ))
}

fn verify_package(path: &Path, package: &Package) -> Result<()> {
    let metadata = fs::metadata(path)
        .map_err(|error| AdobeError::io(format!("读取 {} 元数据失败", path.display()), error))?;
    if let Some(expected) = package.download_size.filter(|size| *size > 0)
        && metadata.len() != expected
    {
        return Err(AdobeError::PackageSizeMismatch {
            name: package.full_name.clone(),
            expected,
            actual: metadata.len(),
        });
    }
    if let Some(expected) = package
        .sha256
        .as_deref()
        .filter(|hash| hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
    {
        checksum::verify_sha256(path, expected, &package.full_name)?;
    }
    Ok(())
}

async fn fetch_apro_manifest(product: &Product, manifest_url: &str) -> Result<Application> {
    let url = package_url(&product.cdn, manifest_url)?;
    let xml = catalog::get_text(&url)
        .await
        .map_err(|error| error.context(format!("获取 {} manifest 失败", product.sap_code)))?;
    application::parse_apro_manifest(&xml, product)
}

// Original driver.xml layout: DriverInfo -> ProductInfo and RequestInfo.
// The main product call runs last and overwrites the complete file.
fn write_driver(
    root: &Path,
    language: &str,
    application: &Application,
    dependencies: &[Dependency],
) -> Result<()> {
    let mut entries = String::new();
    for dependency in dependencies {
        write!(
            entries,
            "      <Dependency>\n\
             \x20       <SAPCode>{}</SAPCode>\n\
             \x20       <BaseVersion>{}</BaseVersion>\n\
             \x20       <EsdDirectory>{}</EsdDirectory>\n\
             \x20     </Dependency>\n",
            escape_xml(&dependency.sap_code),
            escape_xml(&dependency.base_version),
            escape_xml(&dependency.sap_code),
        )
        .expect("formatting XML into a String cannot fail");
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <DriverInfo>\n\
         \x20 <ProductInfo>\n\
         \x20   <Name>{name}</Name>\n\
         \x20   <SAPCode>{sap}</SAPCode>\n\
         \x20   <CodexVersion>{version}</CodexVersion>\n\
         \x20   <Platform>{platform}</Platform>\n\
         \x20   <EsdDirectory>{esd}</EsdDirectory>\n\
         \x20   <Dependencies>\n{entries}    </Dependencies>\n\
         \x20 </ProductInfo>\n\
         \x20 <RequestInfo>\n\
         \x20   <InstallDir>{install_dir}</InstallDir>\n\
         \x20   <InstallLanguage>{language}</InstallLanguage>\n\
         \x20 </RequestInfo>\n\
         </DriverInfo>\n",
        name = escape_xml(&application.name),
        sap = escape_xml(&application.sap_code),
        version = escape_xml(&application.base_version),
        platform = escape_xml(&application.platform),
        esd = escape_xml(&application.sap_code),
        install_dir = escape_xml(&application.install_dir),
        language = escape_xml(language),
    );
    let path = root.join("driver.xml");
    fs::write(&path, xml)
        .map_err(|error| AdobeError::io(format!("写入 {} 失败", path.display()), error))
}

fn escape_xml(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use sha2::{Digest as _, Sha256};

    use super::*;
    use crate::model::fixtures;

    #[test]
    fn package_url_joins_cdn_or_uses_absolute() {
        assert_eq!(
            package_url("https://cdn.example.com", "/AdobeProducts/a.zip").unwrap(),
            "https://cdn.example.com/AdobeProducts/a.zip"
        );
        assert_eq!(
            package_url(
                "https://cdn.example.com/",
                "https://other.example.com/a.zip"
            )
            .unwrap(),
            "https://other.example.com/a.zip"
        );
        package_url("https://cdn.example.com", "").unwrap_err();
    }

    #[test]
    fn verifies_download_size_and_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hello.zip");
        fs::write(&file, b"hello").unwrap();
        let mut pkg = fixtures::package("hello", 1, None);
        pkg.download_size = Some(5);
        verify_package(&file, &pkg).unwrap();
        pkg.download_size = Some(4);
        verify_package(&file, &pkg).unwrap_err();
        pkg.download_size = None;
        pkg.sha256 =
            Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".to_owned());
        verify_package(&file, &pkg).unwrap();
        pkg.sha256 = Some("a".repeat(64));
        verify_package(&file, &pkg).unwrap_err();
        // Legacy catalogs store 32-hex MD5 digests, which cannot be checked with SHA256.
        pkg.sha256 = Some("a1a3139a60dcf12638d4b5f0b38aa7b6".to_owned());
        verify_package(&file, &pkg).unwrap();
    }

    #[test]
    fn verifies_sha256_of_large_file_incrementally() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("big.zip");
        let contents = vec![7_u8; 1024 * 1024 + 1];
        fs::write(&file, &contents).unwrap();
        let digest = Sha256::digest(&contents)
            .iter()
            .fold(String::new(), |mut acc, byte| {
                write!(acc, "{byte:02x}").unwrap();
                acc
            });
        let mut pkg = fixtures::package("big", 1, None);
        pkg.sha256 = Some(digest);
        verify_package(&file, &pkg).unwrap();
    }

    #[test]
    fn driver_xml_matches_original_layout() {
        let root = tempfile::tempdir().unwrap();
        let app = fixtures::application("PHSP", "Photoshop \"26\"");
        write_driver(root.path(), "zh_CN", &app, &[]).unwrap();
        let xml = fs::read_to_string(root.path().join("driver.xml")).unwrap();
        assert!(xml.contains("<SAPCode>PHSP</SAPCode>"));
        assert!(xml.contains("<CodexVersion>1.0</CodexVersion>"));
        assert!(xml.contains("<InstallLanguage>zh_CN</InstallLanguage>"));
        assert!(xml.contains("Photoshop &quot;26&quot;"));
        assert!(xml.contains("<Dependencies>\n    </Dependencies>"));
    }

    #[test]
    fn driver_xml_lists_dependencies() {
        let root = tempfile::tempdir().unwrap();
        let app = fixtures::application("PHSP", "Photoshop");
        let dependencies = vec![Dependency {
            sap_code: "CORE & Co".into(),
            base_version: "1.0".into(),
        }];
        write_driver(root.path(), "en_US", &app, &dependencies).unwrap();
        let xml = fs::read_to_string(root.path().join("driver.xml")).unwrap();
        assert!(xml.contains("<SAPCode>CORE &amp; Co</SAPCode>"));
        assert!(xml.contains("<BaseVersion>1.0</BaseVersion>"));
        assert!(xml.contains("<EsdDirectory>CORE &amp; Co</EsdDirectory>"));
    }
}
