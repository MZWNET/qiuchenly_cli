//! Extraction and PIMX execution for Adobe ZIP payload packages.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::model::DownloadedPackage;
use crate::pimx::{self, InstallContext};
use crate::{AdobeError, Result};

fn extract_zip(archive: &Path) -> Result<TempDir> {
    let staging = tempfile::tempdir().map_err(|error| AdobeError::io("创建包解压目录", error))?;
    let file = File::open(archive)
        .map_err(|error| AdobeError::io(format!("打开 {}", archive.display()), error))?;
    let mut zip = ZipArchive::new(file)
        .map_err(|error| AdobeError::zip(format!("读取 ZIP {}", archive.display()), error))?;
    zip.extract(staging.path())
        .map_err(|error| AdobeError::zip(format!("解压 {}", archive.display()), error))?;
    Ok(staging)
}

pub(super) fn install_zip_package(
    downloaded: &DownloadedPackage,
    context: &mut InstallContext,
    warnings: &mut Vec<String>,
) -> Result<Option<PathBuf>> {
    let package = &downloaded.package;
    let staging = extract_zip(&downloaded.path)
        .map_err(|error| error.context(format!("解压 {}", package.full_name)))?;
    context.staging_folder = staging.path().to_path_buf();
    install_pimx_package(downloaded, staging.path(), context, warnings)
        .map_err(|error| error.context(format!("安装包 {}", package.full_name)))
}

fn install_pimx_package(
    downloaded: &DownloadedPackage,
    staging: &Path,
    context: &InstallContext,
    warnings: &mut Vec<String>,
) -> Result<Option<PathBuf>> {
    let package = &downloaded.package;
    let pimx_path = find_pimx(staging, &package.name)
        .map_err(|error| error.context(format!("在包 {} 中查找 PIMX", package.full_name)))?;
    let bytes = fs::read(&pimx_path)
        .map_err(|error| AdobeError::io(format!("读取 {}", pimx_path.display()), error))?;
    let xml = pimx::decode_pimx(&bytes)?;
    pimx::install_pimx(&xml, context, warnings)
        .map_err(|error| error.context(format!("安装 PIMX {}", package.full_name)))
}

fn find_pimx(root: &Path, package_name: &str) -> Result<PathBuf> {
    let expected = format!("{package_name}.pimx");
    let mut candidates = Vec::new();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry
            .map_err(|error| AdobeError::walk_dir(format!("遍历 {}", root.display()), error))?;
        if entry.file_type().is_file()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(&expected))
        {
            candidates.push(entry.into_path());
        }
    }
    let mut iter = candidates.into_iter();
    match (iter.next(), iter.next()) {
        (None, _) => Err(AdobeError::InvalidData(format!("未找到 {expected}"))),
        (Some(path), None) => Ok(path),
        (Some(_), Some(_)) => Err(AdobeError::InvalidData(format!("找到多个 {expected}"))),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;

    #[test]
    fn finds_pimx_in_extraction() {
        let staging = tempfile::tempdir().unwrap();
        let package_dir = staging.path().join("AdobePhotoshop28-Core");
        fs::create_dir_all(&package_dir).unwrap();
        fs::write(package_dir.join("AdobePhotoshop28-Core.pimx"), b"x").unwrap();
        let found = find_pimx(staging.path(), "AdobePhotoshop28-Core").unwrap();
        assert_eq!(found, package_dir.join("AdobePhotoshop28-Core.pimx"));
        find_pimx(staging.path(), "Missing").unwrap_err();
    }

    #[test]
    fn extracts_zip_with_traversal_rejection() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("pkg.zip");
        let mut writer = ZipWriter::new(File::create(&archive).unwrap());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("payload/payload.txt", options).unwrap();
        writer.write_all(b"data").unwrap();
        writer.finish().unwrap();
        let staging = extract_zip(&archive).unwrap();
        assert_eq!(
            fs::read_to_string(staging.path().join("payload/payload.txt")).unwrap(),
            "data"
        );

        let evil = dir.path().join("evil.zip");
        fs::write(&evil, stored_zip(b"../evil.txt", b"evil")).unwrap();
        extract_zip(&evil).unwrap_err();
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    // Build a raw stored ZIP manually to bypass ZipWriter's path traversal checks.
    fn stored_zip(name: &[u8], content: &[u8]) -> Vec<u8> {
        let crc = crc32(content).to_le_bytes();
        let size = u32::try_from(content.len()).unwrap().to_le_bytes();
        let name_len = u16::try_from(name.len()).unwrap().to_le_bytes();
        let mut out = Vec::new();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&crc);
        out.extend_from_slice(&size);
        out.extend_from_slice(&size);
        out.extend_from_slice(&name_len);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name);
        out.extend_from_slice(content);
        let cd_offset = u32::try_from(out.len()).unwrap().to_le_bytes();
        out.extend_from_slice(b"PK\x01\x02");
        out.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&crc);
        out.extend_from_slice(&size);
        out.extend_from_slice(&size);
        out.extend_from_slice(&name_len);
        // Zeroed extra/comment lengths, disk, attributes, and local header offset.
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(name);
        let cd_size =
            (u32::try_from(out.len()).unwrap() - u32::from_le_bytes(cd_offset)).to_le_bytes();
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&[1, 0, 1, 0]);
        out.extend_from_slice(&cd_size);
        out.extend_from_slice(&cd_offset);
        out.extend_from_slice(&[0, 0]);
        out
    }
}
