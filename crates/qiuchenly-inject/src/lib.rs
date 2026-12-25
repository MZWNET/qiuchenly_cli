//! Hayaku dylib injection, restoration, configuration updates, and Mach-O patching.

mod config;
mod elevate;
pub mod error;
mod macho;
mod signing;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs as unix_fs;
use std::path::{Component, Path, PathBuf};

use qiuchenly_core::macos::apps::{self, InstalledApp};
use qiuchenly_core::macos::archive::image::MountedImage;
use qiuchenly_core::transfer::aria2::Downloader;
use qiuchenly_core::transfer::checksum;
use qiuchenly_core::{config as core_config, macos};
use qiuchenly_store::client::Client;

use crate::config::{AppConfig, CachedInjectList, InjectConfig};
pub use crate::error::{InjectError, Result};

const DEFAULT_BRIDGE: &str = "/Contents/Frameworks/";
const INJECT_REF: &str = "@executable_path/q";

#[derive(Debug)]
struct InjectionTarget {
    binary: PathBuf,
    executable_dir: PathBuf,
}

#[derive(Debug)]
struct Payload {
    q: PathBuf,
    destination: PathBuf,
    link_target: PathBuf,
}

fn locate(bundle_id: &str) -> Result<(AppConfig, InstalledApp)> {
    let entry = config::load()?
        .app_list
        .into_iter()
        .find(|entry| entry.matches(bundle_id))
        .ok_or_else(|| InjectError::AppNotConfigured {
            bundle_id: bundle_id.to_owned(),
        })?;
    let app = match &entry.app_base_locate {
        Some(path) => apps::parse_app_bundle(Path::new(path))?,
        None => apps::find_installed_app(bundle_id)?,
    };

    Ok((entry, app))
}

fn injection_targets(config: &AppConfig, app: &InstalledApp) -> Result<Vec<InjectionTarget>> {
    let executable_dir = app.path.join("Contents/MacOS");
    let mut targets = Vec::new();
    if let Some(file) = config.inject_file.as_deref() {
        let binary = app
            .path
            .join(
                config
                    .bridge_file
                    .as_deref()
                    .unwrap_or(DEFAULT_BRIDGE)
                    .trim_matches('/'),
            )
            .join(file);
        targets.push(InjectionTarget {
            binary,
            executable_dir,
        });
    } else {
        let executable = app
            .executable
            .as_deref()
            .filter(|executable| !executable.is_empty())
            .ok_or_else(|| InjectError::MissingExecutable {
                plist_path: app.path.join("Contents/Info.plist"),
            })?;
        targets.push(InjectionTarget {
            binary: executable_dir.join(executable),
            executable_dir,
        });
    }
    for helper in config
        .helper_file
        .as_ref()
        .into_iter()
        .flat_map(config::StringList::values)
    {
        let binary = app.path.join(helper.trim_matches('/'));
        let executable_dir = binary
            .parent()
            .expect("helper injection target has a parent directory")
            .to_path_buf();
        targets.push(InjectionTarget {
            binary,
            executable_dir,
        });
    }
    for target in &targets {
        ensure_within_app(&app.path, &target.binary, "注入目标")?;
    }
    targets.sort_by(|left, right| left.binary.cmp(&right.binary));
    targets.dedup_by(|left, right| left.binary == right.binary);

    Ok(targets)
}

fn payload_plan(
    config: &AppConfig,
    app: &InstalledApp,
    targets: &[InjectionTarget],
    dylib_name: &str,
) -> Result<Vec<Payload>> {
    let copy_to_target = config.need_copy_to_app_dir.unwrap_or(false);
    let mut payloads = BTreeMap::new();
    for target in targets {
        let payload_dir = if copy_to_target {
            target
                .binary
                .parent()
                .expect("injection target has a parent directory")
        } else {
            &target.executable_dir
        };
        let destination = payload_dir.join(dylib_name);
        let q = target.executable_dir.join("q");
        let link_target = payload_link_target(&app.path, &target.executable_dir, &destination)?;
        payloads.entry((q, destination)).or_insert(link_target);
    }

    Ok(payloads
        .into_iter()
        .map(|((q, destination), link_target)| Payload {
            q,
            destination,
            link_target,
        })
        .collect())
}

fn ensure_within_app<'a>(app: &Path, path: &'a Path, label: &'static str) -> Result<&'a Path> {
    let relative = path
        .strip_prefix(app)
        .map_err(|_| InjectError::PayloadOutsideApp {
            label,
            target: path.to_path_buf(),
            app: app.to_path_buf(),
        })?;
    if relative
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(InjectError::PayloadOutsideApp {
            label,
            target: path.to_path_buf(),
            app: app.to_path_buf(),
        });
    }

    Ok(relative)
}

fn payload_link_target(app: &Path, executable_dir: &Path, destination: &Path) -> Result<PathBuf> {
    let from = ensure_within_app(app, executable_dir, "注入目录")?;
    let to = ensure_within_app(app, destination, "注入库")?;
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();
    for _ in from.components().skip(shared) {
        relative.push("..");
    }
    for component in to.components().skip(shared) {
        relative.push(component.as_os_str());
    }

    Ok(relative)
}

fn prepare_payloads(source: &Path, payloads: &[Payload]) -> Result<()> {
    for payload in payloads {
        if fs::symlink_metadata(&payload.destination)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            fs::remove_file(&payload.destination).map_err(|error| {
                InjectError::io(
                    format!("删除旧注入库符号链接 {}", payload.destination.display()),
                    error,
                )
            })?;
        }
        fs::copy(source, &payload.destination).map_err(|error| {
            InjectError::io(
                format!("复制注入库到 {}", payload.destination.display()),
                error,
            )
        })?;
        match fs::symlink_metadata(&payload.q) {
            Ok(_) => fs::remove_file(&payload.q).map_err(|error| {
                InjectError::io(format!("删除旧注入链接 {}", payload.q.display()), error)
            })?,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(InjectError::io(
                    format!("检查注入链接 {}", payload.q.display()),
                    error,
                ));
            }
        }
        unix_fs::symlink(&payload.link_target, &payload.q).map_err(|error| {
            InjectError::io(
                format!(
                    "创建注入链接 {} -> {}",
                    payload.q.display(),
                    payload.link_target.display()
                ),
                error,
            )
        })?;
    }

    Ok(())
}

fn ensure_not_mas(app: &InstalledApp) -> Result<()> {
    if app.path.join("Contents/_MASReceipt/receipt").is_file() {
        return Err(InjectError::AppStoreProtected {
            app: app.path.clone(),
        });
    }

    Ok(())
}

fn requires_elevation(app: &InstalledApp, files: &[PathBuf]) -> bool {
    files.iter().any(|file| !file_writable(file))
        || files
            .iter()
            .filter_map(|file| file.parent())
            .any(|dir| !dir_creatable(dir))
        || !dir_creatable(&app.path.join("Contents"))
}

fn file_writable(file: &Path) -> bool {
    if !file.exists() {
        return true;
    }
    fs::OpenOptions::new().write(true).open(file).is_ok()
}

fn dir_creatable(dir: &Path) -> bool {
    if !dir.exists() {
        return true;
    }
    let probe = dir.join(".qiuchenly-probe");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            if let Err(error) = fs::remove_file(&probe) {
                eprintln!("清理探测文件 {} 失败: {error}", probe.display());
            }
            true
        }
        Err(_) => false,
    }
}

/// Lists non-wildcard bundle identifiers from the cached injection configuration and whether each
/// is installed locally.
///
/// # Errors
///
/// Returns [`InjectError::NoCachedInjectList`] if no local cache exists, or an error if reading
/// the cache or scanning installed applications fails.
pub fn list() -> Result<()> {
    let Some(cached) = config::load_cached()? else {
        return Err(InjectError::NoCachedInjectList);
    };
    let installed = apps::scan_installed_apps()?;
    println!("{:<45} {:<10} 注入方式", "bundleId", "已装");
    for entry in &cached.config.app_list {
        for pattern in entry.package_name.values() {
            if !pattern.contains('*') && !pattern.contains('-') {
                let is_installed = installed.iter().any(|app| app.bundle_id == *pattern);
                let method = if entry.keygen == Some(true) {
                    "keygen"
                } else if entry.link_ability.is_some() {
                    "linkAbility"
                } else {
                    "dylib"
                };
                println!(
                    "{:<45} {:<10} {}",
                    pattern,
                    if is_installed { "是" } else { "否" },
                    method
                );
            }
        }
    }

    Ok(())
}

/// Downloads the latest `QiuChenAppStore` disk image via `aria2c`, verifies its SHA256 digest, and
/// updates the cached `inject-list.json`.
///
/// # Errors
///
/// Returns an error if the store query fails, the response version mismatches, downloading or
/// checksum verification fails, mounting or reading the embedded `config.json` fails, or writing
/// the cache fails.
pub async fn update(aria2c: PathBuf) -> Result<()> {
    let cached = config::load_cached()?;
    let current_version = cached
        .as_ref()
        .map_or("0", |entry| entry.store_version.as_str());
    let client = Client::from_channel(core_config::DEFAULT_CHANNEL)?;
    let update = client.check_gui_update(current_version).await?;
    let package = update
        .latest_package
        .ok_or(InjectError::MissingGuiPackage)?;
    if cached
        .as_ref()
        .is_some_and(|entry| entry.store_version == package.version)
    {
        println!("注入列表已是最新（QiuChenAppStore {}）", package.version);

        return Ok(());
    }
    let response = client
        .download_gui_update(&package.version, &package)
        .await?;
    if response.version != package.version {
        return Err(InjectError::UpdateVersionMismatch {
            expected: package.version,
            actual: response.version,
        });
    }
    let temp = tempfile::tempdir().map_err(|error| InjectError::io("创建临时目录", error))?;
    let downloader = Downloader::new(aria2c);
    let dmg = downloader
        .download(
            &response.download_url,
            temp.path(),
            response.file_name.as_deref(),
        )
        .await?;
    checksum::verify_sha256(&dmg, &response.sha256, "下载文件")?;
    let mut mounted = MountedImage::attach(&dmg)?;
    let config_path = mounted.path().join(
        "QiuChenAppStore.app/Contents/Resources/HayakuDaemon.app/Contents/Resources/config.json",
    );
    let data = fs::read(&config_path)
        .map_err(|error| InjectError::io(format!("读取 {}", config_path.display()), error))?;
    let config: InjectConfig = serde_json::from_slice(&data)
        .map_err(|source| InjectError::json_parse(&config_path, source))?;
    mounted.detach()?;
    let count = config.app_list.len();
    let cached = CachedInjectList {
        store_version: package.version,
        config,
    };
    config::save_cached(&cached)?;
    println!(
        "注入列表已更新（QiuChenAppStore {}，{count} 个应用）",
        cached.store_version
    );

    Ok(())
}

/// Injects `CoreInject.dylib` into the configured targets for `bundle_id`, elevating privileges
/// through `osascript` if writing requires administrator access.
///
/// # Errors
///
/// Returns an error if locating the app or config fails, the app is protected or unsupported,
/// patching or signing fails, or privilege elevation fails.
pub fn inject_app(bundle_id: &str) -> Result<()> {
    elevate_on_permission_denied(|| inject_app_inner(bundle_id))
}

fn elevate_on_permission_denied(action: impl FnOnce() -> Result<()>) -> Result<()> {
    match action() {
        Err(error) if !macos::is_root() && elevate::is_permission_denied(&error) => {
            eprintln!("{error}");
            println!("尝试请求管理员权限重试...");
            elevate::run_elevated()
        }
        result => result,
    }
}

fn inject_app_inner(bundle_id: &str) -> Result<()> {
    let (config, app) = locate(bundle_id)?;
    ensure_not_mas(&app)?;
    if !config.allows_version(&app.version) {
        return Err(InjectError::UnsupportedVersion {
            version: app.version,
        });
    }
    if config.keygen == Some(true) {
        return Err(InjectError::KeygenUnsupported);
    }
    let dylib_source = config::find_dylib_source()?;
    let dylib_name = config.dylib_select.as_deref().unwrap_or("CoreInject.dylib");
    let targets = injection_targets(&config, &app)?;
    let payloads = payload_plan(&config, &app, &targets, dylib_name)?;
    let preflight: Vec<PathBuf> = targets
        .iter()
        .map(|target| target.binary.clone())
        .chain(
            payloads
                .iter()
                .flat_map(|payload| [payload.destination.clone(), payload.q.clone()]),
        )
        .collect();

    if !macos::is_root() && requires_elevation(&app, &preflight) {
        println!("{} 需要管理员权限才能写入", app.path.display());

        return elevate::run_elevated();
    }
    println!("注入 {} ...", app.path.display());
    prepare_payloads(&dylib_source, &payloads)?;
    for target in &targets {
        let mut backup_name = target.binary.as_os_str().to_owned();
        backup_name.push(".backup");
        let backup = PathBuf::from(backup_name);
        if !backup.exists() {
            fs::copy(&target.binary, &backup).map_err(|error| {
                InjectError::io(
                    format!("备份 {} 到 {}", target.binary.display(), backup.display()),
                    error,
                )
            })?;
        }
        macho::patch_binary(&target.binary, INJECT_REF, config.link_ability.as_deref())?;
    }
    if config.no_sign_target != Some(true) {
        let entitlements =
            config.entitlements.is_some() || config.disable_library_validate == Some(true);
        signing::codesign(
            &app.path,
            config.deep_sign_app.unwrap_or(false),
            entitlements,
        )?;
    }
    for target in targets {
        println!("已注入: {}", target.binary.display());
    }
    signing::reset_tcc(&config, bundle_id)?;
    println!("完成");

    Ok(())
}

/// Restores `.backup` binaries created during injection and re-signs the application bundle,
/// elevating privileges through `osascript` if writing requires administrator access.
///
/// # Errors
///
/// Returns an error if locating the app or config fails, the app is Mac App Store protected,
/// reading or restoring backups fails, re-signing fails, or privilege elevation fails.
pub fn restore_app(bundle_id: &str) -> Result<()> {
    elevate_on_permission_denied(|| restore_app_inner(bundle_id))
}

fn restore_app_inner(bundle_id: &str) -> Result<()> {
    let (config, app) = locate(bundle_id)?;
    ensure_not_mas(&app)?;
    let mut directories = vec![
        app.path.join("Contents/Frameworks"),
        app.path.join("Contents/MacOS"),
    ];
    for target in injection_targets(&config, &app)? {
        let directory = target
            .binary
            .parent()
            .expect("injection target has a parent directory");
        if !directories.iter().any(|path| path == directory) {
            directories.push(directory.to_path_buf());
        }
    }
    let mut pairs = Vec::new();
    for directory in directories {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(InjectError::io(
                    format!("读取备份目录 {}", directory.display()),
                    error,
                ));
            }
        };
        for entry in entries {
            let entry = entry.map_err(|error| {
                InjectError::io(format!("读取备份目录 {}", directory.display()), error)
            })?;
            let backup = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_file())
                && backup.extension() == Some(OsStr::new("backup"))
            {
                let original = backup.with_extension("");
                pairs.push((backup, original));
            }
        }
    }
    let originals: Vec<PathBuf> = pairs.iter().map(|(_, original)| original.clone()).collect();
    if !macos::is_root() && requires_elevation(&app, &originals) {
        println!("{} 需要管理员权限才能写入", app.path.display());

        return elevate::run_elevated();
    }
    let mut restored = 0;
    for (backup, original) in &pairs {
        fs::copy(backup, original).map_err(|error| {
            InjectError::io(
                format!("从 {} 还原 {}", backup.display(), original.display()),
                error,
            )
        })?;
        fs::remove_file(backup).map_err(|error| {
            InjectError::io(format!("删除已还原的备份 {}", backup.display()), error)
        })?;
        restored += 1;
        println!("已还原: {}", original.display());
    }
    if restored == 0 {
        println!("{bundle_id} 没有找到备份");

        return Ok(());
    }
    signing::codesign(&app.path, true, false)?;
    println!("完成");

    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn app_config(value: Value) -> AppConfig {
        serde_json::from_value(value).unwrap()
    }

    fn installed_app(path: PathBuf, executable: Option<&str>) -> InstalledApp {
        InstalledApp {
            bundle_id: "com.proxyman.NSProxy".into(),
            name: "Proxyman".into(),
            version: "1.0".into(),
            executable: executable.map(str::to_owned),
            path,
        }
    }

    #[test]
    fn plans_main_and_configured_helper_without_scanning_directory() {
        let dir = tempfile::tempdir().unwrap();
        let app_path = dir.path().join("Proxyman.app");
        let macos = app_path.join("Contents/MacOS");
        let main = macos.join("Proxyman");
        let mcp_server = macos.join("mcp-server");
        let cli = macos.join("proxyman-cli");
        let helper =
            app_path.join("Contents/Library/LaunchServices/com.proxyman.NSProxy.HelperTool");
        fs::create_dir_all(&macos).unwrap();
        fs::create_dir_all(helper.parent().unwrap()).unwrap();
        for binary in [&main, &mcp_server, &cli, &helper] {
            fs::write(binary, b"binary").unwrap();
        }
        let config = app_config(json!({
            "packageName": "com.proxyman.NSProxy",
            "helperFile": "/Contents/Library/LaunchServices/com.proxyman.NSProxy.HelperTool"
        }));
        let app = installed_app(app_path, Some("Proxyman"));

        let targets = injection_targets(&config, &app).unwrap();
        let binaries: Vec<&Path> = targets
            .iter()
            .map(|target| target.binary.as_path())
            .collect();

        assert_eq!(binaries, vec![helper.as_path(), main.as_path()]);
    }

    #[test]
    fn prepares_default_payload_and_replaces_existing_q() {
        let dir = tempfile::tempdir().unwrap();
        let app_path = dir.path().join("Example.app");
        let macos = app_path.join("Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        let source = dir.path().join("source.dylib");
        fs::write(&source, b"CoreInject test bytes").unwrap();
        let config = app_config(json!({"packageName": "org.example.app"}));
        let app = installed_app(app_path, Some("Example"));
        let targets = injection_targets(&config, &app).unwrap();
        let payloads = payload_plan(&config, &app, &targets, "CoreInject.dylib").unwrap();

        prepare_payloads(&source, &payloads).unwrap();
        prepare_payloads(&source, &payloads).unwrap();

        assert_eq!(payloads.len(), 1);
        assert_eq!(
            fs::read(&payloads[0].destination).unwrap(),
            b"CoreInject test bytes"
        );
        assert_eq!(
            fs::read_link(&payloads[0].q).unwrap(),
            Path::new("CoreInject.dylib")
        );
    }

    #[test]
    fn plans_relative_q_for_custom_framework_payload() {
        let dir = tempfile::tempdir().unwrap();
        let app_path = dir.path().join("Example.app");
        let macos = app_path.join("Contents/MacOS");
        let frameworks = app_path.join("Contents/Frameworks");
        fs::create_dir_all(&macos).unwrap();
        fs::create_dir_all(&frameworks).unwrap();
        let source = dir.path().join("source.dylib");
        fs::write(&source, b"CoreInject test bytes").unwrap();
        let config = app_config(json!({
            "packageName": "org.example.app",
            "injectFile": "Bridge",
            "needCopyToAppDir": true
        }));
        let app = installed_app(app_path, Some("Example"));
        let targets = injection_targets(&config, &app).unwrap();
        let payloads = payload_plan(&config, &app, &targets, "CoreInject.dylib").unwrap();

        prepare_payloads(&source, &payloads).unwrap();

        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].q, macos.join("q"));
        assert_eq!(payloads[0].destination, frameworks.join("CoreInject.dylib"));
        assert_eq!(
            payloads[0].link_target,
            Path::new("../Frameworks/CoreInject.dylib")
        );
        assert_eq!(
            fs::read_link(&payloads[0].q).unwrap(),
            Path::new("../Frameworks/CoreInject.dylib")
        );
    }

    #[test]
    fn detects_permission_denied_in_error_chain() {
        let denied = InjectError::io(
            "写入目标",
            std::io::Error::from(ErrorKind::PermissionDenied),
        );
        assert!(elevate::is_permission_denied(&denied));
        let not_found = InjectError::io("读取目标", std::io::Error::from(ErrorKind::NotFound));
        assert!(!elevate::is_permission_denied(&not_found));
    }

    #[test]
    fn rejects_parent_dir_traversal_in_targets_and_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let app_path = dir.path().join("Example.app");
        let app = installed_app(app_path, Some("Example"));
        let bad_helper = app_config(json!({
            "packageName": "org.example.app",
            "helperFile": "/Contents/MacOS/../../../outside"
        }));
        assert!(matches!(
            injection_targets(&bad_helper, &app).unwrap_err(),
            InjectError::PayloadOutsideApp { .. }
        ));
        let bad_bridge = app_config(json!({
            "packageName": "org.example.app",
            "bridgeFile": "/../../outside",
            "injectFile": "Bridge"
        }));
        assert!(matches!(
            injection_targets(&bad_bridge, &app).unwrap_err(),
            InjectError::PayloadOutsideApp { .. }
        ));
        let valid = app_config(json!({"packageName": "org.example.app"}));
        let targets = injection_targets(&valid, &app).unwrap();
        assert!(matches!(
            payload_plan(&valid, &app, &targets, "../../../evil.dylib").unwrap_err(),
            InjectError::PayloadOutsideApp { .. }
        ));
    }
}
