//! Disk-image mounting and installation from `.zip` or `.dmg` archives.

pub mod image;
mod publish;

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;
use walkdir::WalkDir;

use crate::macos::archive::image::MountedImage;
use crate::macos::{apps, process};
use crate::{CoreError, Result};

#[derive(Debug, PartialEq, Eq)]
enum InstallAction {
    CopyApp(PathBuf),
    RunInstaller(PathBuf),
}

enum PreparedInstall {
    Staged(TempDir, PathBuf),
    Installed(PathBuf),
}

fn select_install_action(root: &Path, bundle_id: &str) -> Result<InstallAction> {
    let mut found_any = false;
    let mut target_app = None;
    let mut installer = None;
    let mut unmarked_app = None;
    let mut multiple_unmarked_apps = false;
    let mut found_sfx = false;
    let mut entries = WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .into_iter();
    while let Some(entry) = entries.next() {
        let entry = entry?;
        if apps::is_app_bundle(&entry) {
            entries.skip_current_dir();
            found_any = true;
            let app_bundle_id = apps::parse_app_bundle(entry.path())?.bundle_id;
            let name = entry.file_name();
            if app_bundle_id == bundle_id {
                if target_app.is_some() {
                    return Err(CoreError::InvalidArchive(format!(
                        "安装包中包含多个标识为 {bundle_id} 的 .app"
                    )));
                }
                target_app = Some(entry.into_path());
            } else if name != "Uninstall.app"
                && (name.as_encoded_bytes().starts_with(b"Install")
                    || app_bundle_id.ends_with(".installer"))
            {
                if installer.is_some() {
                    return Err(CoreError::InvalidArchive(
                        "安装包中包含多个厂商安装器，无法确定要运行的应用".to_owned(),
                    ));
                }
                installer = Some(entry.into_path());
            } else if name != "Uninstall.app" {
                if unmarked_app.is_none() {
                    unmarked_app = Some(entry.into_path());
                } else {
                    multiple_unmarked_apps = true;
                }
            }
        } else if entry.file_type().is_file()
            && entry.path().extension().is_some_and(|ext| ext == "sfx")
        {
            found_sfx = true;
        }
    }

    if !found_any {
        return Err(CoreError::InvalidArchive("安装包中未找到 .app".to_owned()));
    }
    if let Some(installer) = installer {
        return Ok(InstallAction::RunInstaller(installer));
    }
    if target_app.is_none()
        && found_sfx
        && !multiple_unmarked_apps
        && let Some(app) = unmarked_app
    {
        return Ok(InstallAction::RunInstaller(app));
    }

    target_app.map(InstallAction::CopyApp).ok_or_else(|| {
        CoreError::InvalidArchive(format!("安装包中未找到标识为 {bundle_id} 的 .app"))
    })
}

fn copy_app(source: &Path, stage: &Path) -> Result<PathBuf> {
    let staged = stage.join(
        source
            .file_name()
            .expect("app bundle path returned by directory walk must have a file name"),
    );
    process::run(
        Command::new("ditto").arg(source).arg(&staged),
        &format!("复制 {}", source.display()),
    )?;

    Ok(staged)
}

fn run_installer(path: &Path, bundle_id: &str) -> Result<PathBuf> {
    process::run(
        Command::new("open").arg("-W").arg(path),
        &format!("安装器 {}", path.display()),
    )?;

    apps::find_installed_app(bundle_id)
        .map(|app| app.path)
        .map_err(|source| CoreError::InstallerMissingTarget {
            bundle_id: bundle_id.to_owned(),
            source: Box::new(source),
        })
}

fn prepare_install(root: &Path, destination: &Path, bundle_id: &str) -> Result<PreparedInstall> {
    match select_install_action(root, bundle_id)? {
        InstallAction::CopyApp(app) => {
            let stage = tempfile::tempdir_in(destination).map_err(|error| {
                CoreError::io(format!("在 {} 创建暂存目录", destination.display()), error)
            })?;
            let staged = copy_app(&app, stage.path())?;

            Ok(PreparedInstall::Staged(stage, staged))
        }
        InstallAction::RunInstaller(installer) => Ok(PreparedInstall::Installed(run_installer(
            &installer, bundle_id,
        )?)),
    }
}

/// Installs the `.zip` or `.dmg` archive at `archive` into `destination` for `bundle_id`.
///
/// # Errors
///
/// Returns an error if creating `destination` fails, `archive` has an unsupported extension,
/// extraction or mounting fails, the archive layout is invalid or ambiguous, installation fails,
/// or clearing extended attributes on the installed bundle fails.
pub fn install(archive: &Path, destination: &Path, bundle_id: &str) -> Result<PathBuf> {
    fs::create_dir_all(destination)
        .map_err(|error| CoreError::io(format!("创建安装目录 {}", destination.display()), error))?;
    let extension = archive
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    let prepared = if extension.eq_ignore_ascii_case("zip") {
        let extraction =
            tempfile::tempdir().map_err(|error| CoreError::io("创建解压目录", error))?;
        process::run(
            Command::new("ditto")
                .args(["-x", "-k"])
                .arg(archive)
                .arg(extraction.path()),
            &format!("解压 {}", archive.display()),
        )?;
        prepare_install(extraction.path(), destination, bundle_id)?
    } else if extension.eq_ignore_ascii_case("dmg") {
        let mut image = MountedImage::attach(archive)?;
        let prepared = prepare_install(image.path(), destination, bundle_id)?;
        image.detach()?;
        prepared
    } else {
        return Err(CoreError::UnsupportedArchiveFormat {
            path: archive.to_path_buf(),
        });
    };
    let installed = match prepared {
        PreparedInstall::Staged(stage, staged) => publish::publish(stage, &staged, destination)?,
        PreparedInstall::Installed(path) => path,
    };
    apps::clear_extended_attributes(&installed)?;

    Ok(installed)
}

#[cfg(test)]
mod tests {
    use plist::{Dictionary, Value};

    use super::*;

    fn create_app(root: &Path, name: &str, bundle_id: &str) {
        let contents = root.join(name).join("Contents");
        fs::create_dir_all(&contents).unwrap();
        let mut info = Dictionary::new();
        info.insert("CFBundleIdentifier".into(), Value::String(bundle_id.into()));
        plist::to_file_binary(contents.join("Info.plist"), &info).unwrap();
    }

    #[test]
    fn selects_vendor_installer_over_target_app() {
        let dir = tempfile::tempdir().unwrap();
        create_app(dir.path(), "Install.app", "com.parallels.desktop.installer");
        create_app(
            dir.path(),
            "Parallels Desktop.app",
            "com.parallels.desktop.console",
        );
        assert_eq!(
            select_install_action(dir.path(), "com.parallels.desktop.console").unwrap(),
            InstallAction::RunInstaller(dir.path().join("Install.app"))
        );
    }

    #[test]
    fn selects_single_marked_installer() {
        let dir = tempfile::tempdir().unwrap();
        create_app(dir.path(), "Install.app", "com.example.setup");
        assert_eq!(
            select_install_action(dir.path(), "com.example.app").unwrap(),
            InstallAction::RunInstaller(dir.path().join("Install.app"))
        );
    }

    #[test]
    fn selects_single_matching_app_for_copy() {
        let dir = tempfile::tempdir().unwrap();
        create_app(dir.path(), "Example.app", "com.example.app");
        assert_eq!(
            select_install_action(dir.path(), "com.example.app").unwrap(),
            InstallAction::CopyApp(dir.path().join("Example.app"))
        );
    }

    #[test]
    fn selects_single_sfx_launcher_as_installer() {
        let dir = tempfile::tempdir().unwrap();
        create_app(
            dir.path(),
            "MuMuLauncher.app",
            "com.netease.mumu.nemux.launcher",
        );
        fs::create_dir_all(dir.path().join(".mumu")).unwrap();
        fs::write(dir.path().join(".mumu/MuMuPlayer.sfx"), b"").unwrap();
        assert_eq!(
            select_install_action(dir.path(), "com.netease.mumu.nemux").unwrap(),
            InstallAction::RunInstaller(dir.path().join("MuMuLauncher.app"))
        );
    }

    #[test]
    fn selects_matching_app_over_sfx_launcher() {
        let dir = tempfile::tempdir().unwrap();
        create_app(dir.path(), "Example.app", "com.example.app");
        create_app(
            dir.path(),
            "MuMuLauncher.app",
            "com.netease.mumu.nemux.launcher",
        );
        fs::create_dir_all(dir.path().join(".mumu")).unwrap();
        fs::write(dir.path().join(".mumu/MuMuPlayer.sfx"), b"").unwrap();
        assert_eq!(
            select_install_action(dir.path(), "com.example.app").unwrap(),
            InstallAction::CopyApp(dir.path().join("Example.app"))
        );
    }
}
