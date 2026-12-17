//! Install preflight checks, platform-specific Sidecar lock handling, and post-update migration markers.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::time::Duration;

use antigravity_core::paths::DataPaths;
use chrono::Utc;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::updater::models::{
    current_app_version, UpdateError, UpdateErrorCode, UpdaterInstallMarker,
};

/// Minimum free space required in temp directory before downloading (300 MiB).
pub const MIN_REQUIRED_FREE_BYTES: u64 = 300 * 1024 * 1024;

/// Check whether a macOS executable path lives inside a read-only DMG mount or App Translocation volume.
pub fn is_macos_read_only_location(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with("/Volumes/") || s.contains("/AppTranslocation/")
}

/// Locate the enclosing `.app` bundle directory on macOS from `current_exe()`.
pub fn macos_enclosing_app_bundle(exe_path: &Path) -> Option<PathBuf> {
    // Expected: <dir>/<Name>.app/Contents/MacOS/<binary>
    let macos_dir = exe_path.parent()?;
    let contents_dir = macos_dir.parent()?;
    let app_dir = contents_dir.parent()?;
    if app_dir.extension().and_then(|e| e.to_str()) == Some("app") {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

/// Verify the directory is writable by atomically creating and removing a tiny probe file.
fn probe_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".agy-update-write-probe-{}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Run platform preflight checks before installing an update.
/// On macOS: checks for read-only `/Volumes/` mount, `AppTranslocation`, and `.app` parent writability.
/// On Windows: checks for running `antigravity-view-cli.exe` inside the current install directory;
/// if `force_close_sidecar` is false and any is running, returns `SidecarFileLocked` so the UI can ask the user.
pub async fn run_install_preflight(force_close_sidecar: bool) -> Result<(), UpdateError> {
    let exe = std::env::current_exe().map_err(|e| {
        UpdateError::new(
            UpdateErrorCode::InstallFailed,
            "无法解析当前应用程序安装路径",
            Some(e.to_string()),
            true,
            Some("open_release_page"),
        )
    })?;

    #[cfg(target_os = "macos")]
    {
        let _ = force_close_sidecar;
        if is_macos_read_only_location(&exe) {
            return Err(UpdateError::new(
                UpdateErrorCode::ReadOnlyInstallLocation,
                "当前应用运行在只读磁盘镜像（DMG）或临时只读路径中，无法原地自动更新。请先将应用拖入「应用程序」文件夹，或使用终端一键升级命令。",
                Some(exe.display().to_string()),
                false,
                Some("copy_install_sh"),
            ));
        }

        if let Some(app_bundle) = macos_enclosing_app_bundle(&exe) {
            if let Some(parent_dir) = app_bundle.parent() {
                if !probe_dir_writable(parent_dir) {
                    return Err(UpdateError::new(
                        UpdateErrorCode::ReadOnlyInstallLocation,
                        format!(
                            "当前安装目录（{}）缺少写入权限，无法原地自动更新。请使用终端命令或手动下载覆盖安装。",
                            parent_dir.display()
                        ),
                        Some(app_bundle.display().to_string()),
                        false,
                        Some("copy_install_sh"),
                    ));
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(install_dir) = exe.parent() {
            if !probe_dir_writable(install_dir) {
                return Err(UpdateError::new(
                    UpdateErrorCode::InstallFailed,
                    format!(
                        "当前安装目录（{}）缺少写入权限，无法自动覆盖安装。请改用手动下载安装。",
                        install_dir.display()
                    ),
                    Some(install_dir.display().to_string()),
                    false,
                    Some("open_release_page"),
                ));
            }

            let locking_pids = find_locking_sidecar_pids(install_dir);
            if !locking_pids.is_empty() {
                if !force_close_sidecar {
                    return Err(UpdateError::new(
                        UpdateErrorCode::SidecarFileLocked,
                        format!(
                            "检测到 {} 个后台 CLI / MCP 服务进程正在使用当前安装目录，需先关闭后才能完成更新。",
                            locking_pids.len()
                        ),
                        Some(format!("locking_pids={locking_pids:?}")),
                        true,
                        Some("close_sidecar"),
                    ));
                }

                terminate_sidecar_pids(&locking_pids);
                // Wait up to 2s for OS file handles to release
                for _ in 0..10 {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    if find_locking_sidecar_pids(install_dir).is_empty() {
                        break;
                    }
                }
                let remaining = find_locking_sidecar_pids(install_dir);
                if !remaining.is_empty() {
                    return Err(UpdateError::new(
                        UpdateErrorCode::SidecarFileLocked,
                        "无法自动释放正在运行的 CLI / MCP 进程句柄，请先关闭相关 AI 客户端后重试。",
                        Some(format!("remaining_pids={remaining:?}")),
                        true,
                        Some("open_release_page"),
                    ));
                }
            }
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (&exe, force_close_sidecar);
    }

    Ok(())
}

/// Find PIDs of `antigravity-view-cli` processes whose executable resides inside `install_dir`.
#[allow(dead_code)]
pub fn find_locking_sidecar_pids(install_dir: &Path) -> Vec<u32> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_exe(UpdateKind::Always),
    );

    let norm_dir = normalize_dir_for_compare(install_dir);
    let mut pids = Vec::new();
    for (pid, proc_info) in sys.processes() {
        let name = proc_info.name().to_string_lossy().to_ascii_lowercase();
        if !name.contains("antigravity-view-cli") {
            continue;
        }
        if let Some(proc_exe) = proc_info.exe() {
            let norm_exe = normalize_dir_for_compare(proc_exe);
            if norm_exe.starts_with(&norm_dir) {
                pids.push(pid.as_u32());
            }
        }
    }
    pids
}

#[allow(dead_code)]
fn terminate_sidecar_pids(pids: &[u32]) {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
    for &raw_pid in pids {
        if let Some(proc_info) = sys.process(Pid::from_u32(raw_pid)) {
            let _ = proc_info.kill();
        }
    }
}

#[allow(dead_code)]
fn normalize_dir_for_compare(p: &Path) -> String {
    let raw = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = raw.to_string_lossy().replace('\\', "/");
    #[cfg(target_os = "windows")]
    {
        s.to_ascii_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        s
    }
}

/// Check available disk space in `dir` (best-effort; returns `Ok(())` when platform API is unavailable).
pub fn check_temp_disk_space(dir: &Path) -> Result<(), UpdateError> {
    let _ = fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        if let Ok(c_path) = CString::new(dir.as_os_str().as_bytes()) {
            let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
            if rc == 0 {
                #[allow(clippy::unnecessary_cast)]
                let avail = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
                if avail < MIN_REQUIRED_FREE_BYTES {
                    return Err(UpdateError::new(
                        UpdateErrorCode::DiskSpaceInsufficient,
                        format!(
                            "临时目录磁盘剩余空间不足（当前可用约 {} MB，至少需要 300 MB），请清理空间后重试。",
                            avail / (1024 * 1024)
                        ),
                        Some(format!("path={} available_bytes={avail}", dir.display())),
                        true,
                        None,
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Atomically persist the pre-install marker file (`0o600` on Unix).
pub fn write_install_marker(
    paths: &DataPaths,
    target_version: &str,
    staged_installer_path: Option<String>,
) -> Result<(), String> {
    let marker = UpdaterInstallMarker {
        from_version: current_app_version().to_string(),
        target_version: target_version.to_string(),
        installed_at_ms: Utc::now().timestamp_millis(),
        staged_installer_path,
    };
    let payload = serde_json::to_vec_pretty(&marker).map_err(|e| e.to_string())?;
    let dest = paths.updater_state_file();
    let parent = dest
        .parent()
        .ok_or_else(|| "updater_state_file 缺少父目录".to_string())?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(".updater_state.tmp-{}", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp).map_err(|e| e.to_string())?;
    file.write_all(&payload)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(&tmp, &dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Remove the transient install marker file if present.
pub fn clear_install_marker(paths: &DataPaths) {
    let _ = fs::remove_file(paths.updater_state_file());
}

/// Inspect `updater_state.json` on first boot after an update.
/// Returns `Some(target_version)` if the app successfully upgraded to `target_version`.
pub fn consume_post_update_marker(paths: &DataPaths) -> Option<String> {
    let marker_path = paths.updater_state_file();
    let bytes = fs::read(&marker_path).ok()?;
    let marker: UpdaterInstallMarker = serde_json::from_slice(&bytes).ok()?;
    let _ = fs::remove_file(&marker_path);

    // Best-effort cleanup of staged temp installers from previous update attempt
    let _ = fs::remove_dir_all(DataPaths::updater_temp_dir());

    let current = current_app_version().trim_start_matches('v');
    let target = marker.target_version.trim_start_matches('v');
    if current == target && current != marker.from_version.trim_start_matches('v') {
        tracing::info!(
            "Auto-update completed successfully: {} -> {}",
            marker.from_version,
            current
        );
        Some(current.to_string())
    } else {
        tracing::info!(
            "Updater marker found on boot but version unchanged (current={}, expected={}); cleared stale marker",
            current,
            target
        );
        None
    }
}

/// Stage downloaded Windows installer bytes to a discoverable temp directory so the user
/// can open it manually if NSIS launch is blocked by antivirus.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn stage_fallback_installer_file(version: &str, bytes: &[u8]) -> Option<PathBuf> {
    let dir = DataPaths::updater_temp_dir();
    fs::create_dir_all(&dir).ok()?;
    let file_path = dir.join(format!("AntigravityView-v{version}-setup.exe"));
    fs::write(&file_path, bytes).ok()?;
    Some(file_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_macos_read_only_paths() {
        assert!(is_macos_read_only_location(Path::new(
            "/Volumes/Antigravity View 0.7.0/Antigravity View.app/Contents/MacOS/antigravity-view"
        )));
        assert!(is_macos_read_only_location(Path::new(
            "/private/var/folders/xx/yy/T/AppTranslocation/1234/d/Antigravity View.app/Contents/MacOS/antigravity-view"
        )));
        assert!(!is_macos_read_only_location(Path::new(
            "/Applications/Antigravity View.app/Contents/MacOS/antigravity-view"
        )));
    }

    #[test]
    fn extracts_macos_enclosing_app_bundle() {
        let exe = Path::new("/Applications/Antigravity View.app/Contents/MacOS/antigravity-view");
        assert_eq!(
            macos_enclosing_app_bundle(exe),
            Some(PathBuf::from("/Applications/Antigravity View.app"))
        );
        let dev_exe = Path::new("/Users/dev/project/target/debug/antigravity-view");
        assert_eq!(macos_enclosing_app_bundle(dev_exe), None);
    }

    #[test]
    fn install_marker_roundtrip_and_cleanup() {
        let tmp_root =
            std::env::temp_dir().join(format!("agy-updater-marker-test-{}", uuid::Uuid::new_v4()));
        let paths = DataPaths::new(&tmp_root, None);
        paths.ensure_directories_exist().unwrap();

        write_install_marker(&paths, "99.0.0", None).expect("write marker");
        assert!(paths.updater_state_file().exists());
        // Current version != 99.0.0, so consume clears marker and returns None
        assert_eq!(consume_post_update_marker(&paths), None);
        assert!(!paths.updater_state_file().exists());

        let _ = fs::remove_dir_all(&tmp_root);
    }
}
