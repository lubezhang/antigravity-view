//! Safe `agy` CLI launcher, verified one-click `agy` CLI installer (HTTPS allowlist,
//! streaming 64KB SHA-512, `flate2`+`tar` path-traversal guard, quarantine stripping,
//! pre-run version >= 1.5.22 probe, atomic install), and Desktop/IDE multi-instance
//! manager with Fail-Closed orphan directory cleanup.
//!
//! Matches `Sources/AntigravityServices/Client/AgyCliInstallerAndInstanceManager.swift`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use antigravity_core::crypto::{ensure_not_symlink, with_file_lock, write_atomic};
use antigravity_core::models::{
    InstanceInitMode, InstanceProfile, InstanceRegistryKind, InstanceViewItem,
};
use antigravity_core::paths::{expand_tilde, DataPaths};
use antigravity_core::storage::{ConfigStore, InstanceRegistryStore};
use antigravity_core::CoreError;
use chrono::Utc;
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha512};
use tar::Archive;
use tokio::sync::Mutex;
use url::Url;
use uuid::Uuid;

use crate::client::detector::{ClientDetector, SemVer};
use crate::client::process_controller::{normalize_path_string, MacOSProcessController};
use crate::client::vscdb_injector::StateVscdbInjector;
use crate::error::{ServiceError, ServiceResult};

/// Safe `agy` CLI terminal command builder & launcher (POSIX single-quote escaping, zero injection).
pub struct AgyCliLauncher;

impl AgyCliLauncher {
    pub fn shell_single_quote(raw: &str) -> String {
        format!("'{}'", raw.replace('\'', "'\\''"))
    }

    pub fn build_safe_launch_command(
        agy_path: &str,
        working_dir: &str,
        proxy_env: &BTreeMap<String, String>,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !working_dir.trim().is_empty() {
            parts.push(format!("cd {}", Self::shell_single_quote(working_dir)));
        }
        let mut env_prefix: Vec<String> = Vec::new();
        for (k, v) in proxy_env {
            if is_valid_posix_env_name(k) {
                env_prefix.push(format!("{k}={}", Self::shell_single_quote(v)));
            }
        }
        env_prefix.push(Self::shell_single_quote(agy_path));
        parts.push(env_prefix.join(" "));
        parts.join(" && ")
    }

    pub fn open_in_terminal(
        agy_path: &str,
        working_dir: &str,
        proxy_env: &BTreeMap<String, String>,
        terminal_app: &str,
    ) -> ServiceResult<()> {
        let script_command = Self::build_safe_launch_command(agy_path, working_dir, proxy_env);
        let escaped_for_applescript = script_command
            .replace('\\', "\\\\")
            .replace('"', "\\\"");

        let apple_script = if terminal_app.to_lowercase().contains("iterm") {
            format!(
                "tell application \"iTerm\"\n\
                 \tactivate\n\
                 \tcreate window with default profile command \"{escaped_for_applescript}\"\n\
                 end tell"
            )
        } else {
            format!(
                "tell application \"Terminal\"\n\
                 \tactivate\n\
                 \tdo script \"{escaped_for_applescript}\"\n\
                 end tell"
            )
        };

        Command::new("/usr/bin/osascript")
            .args(["-e", &apple_script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }
}

fn is_valid_posix_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyInstallProgress {
    pub stage: String,
    pub fraction: f64,
    pub message: String,
}

/// Secure one-click `agy` CLI installer (HTTPS host allowlist, 64KB streaming SHA-512,
/// `flate2`+`tar` traversal guard, macOS quarantine removal, pre-run `--version >= 1.5.22`,
/// atomic lock-guarded replacement to `~/.local/bin/agy`).
pub struct AgyCliInstaller {
    paths: DataPaths,
    config_store: Arc<ConfigStore>,
    client: Client,
    cancelled: Arc<AtomicBool>,
}

impl std::fmt::Debug for AgyCliInstaller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgyCliInstaller")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl AgyCliInstaller {
    pub fn new(paths: DataPaths, config_store: Arc<ConfigStore>) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            paths,
            config_store,
            client,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_allowed_download_host(url: &Url) -> bool {
        if !url.scheme().eq_ignore_ascii_case("https") {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let lower = host.to_lowercase();
        if lower == "storage.googleapis.com" {
            return true;
        }
        lower.starts_with("antigravity-cli-auto-updater-") && lower.ends_with(".run.app")
    }

    pub async fn install_from_verified_archive<F>(
        &self,
        download_url: &Url,
        expected_sha512_hex: &str,
        on_progress: F,
    ) -> ServiceResult<String>
    where
        F: Fn(AgyInstallProgress) + Send + Sync,
    {
        self.cancelled.store(false, Ordering::SeqCst);
        if !Self::is_allowed_download_host(download_url) {
            return Err(ServiceError::Message(format!(
                "下载域名不在安全白名单中: {}",
                download_url.host_str().unwrap_or("")
            )));
        }

        let lock_path = self.paths.root_dir.join("antigravity-cli-install.lock");
        on_progress(AgyInstallProgress {
            stage: "downloading".to_string(),
            fraction: 0.1,
            message: "正在安全下载 agy CLI...".to_string(),
        });

        let resp = self.client.get(download_url.clone()).send().await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(ServiceError::Message(format!(
                "下载失败 (HTTP {})",
                status.as_u16()
            )));
        }
        let expected_len = resp.content_length().unwrap_or(1).max(1);

        let tmp_dir = DataPaths::darwin_user_temp_directory()
            .join(format!("agv-install-{}", Uuid::new_v4()));
        create_dir_0700(&tmp_dir)?;
        let _cleanup = TempDirCleanup(tmp_dir.clone());

        let archive_path = tmp_dir.join("agy.tar.gz");
        let mut archive_file = create_file_0600(&archive_path)?;

        let mut hasher = Sha512::new();
        let mut received: u64 = 0;
        let mut buf: Vec<u8> = Vec::with_capacity(65_536);
        let mut stream = resp.bytes_stream();

        while let Some(chunk_res) = stream.next().await {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(ServiceError::Cancelled("用户取消了 agy CLI 安装".to_string()));
            }
            let bytes = chunk_res?;
            buf.extend_from_slice(&bytes);
            if buf.len() >= 65_536 {
                hasher.update(&buf);
                archive_file.write_all(&buf)?;
                received = received.saturating_add(buf.len() as u64);
                buf.clear();
                let frac = (0.1 + 0.55 * (received as f64 / expected_len as f64)).min(0.65);
                on_progress(AgyInstallProgress {
                    stage: "downloading".to_string(),
                    fraction: frac,
                    message: "下载中...".to_string(),
                });
            }
        }
        if !buf.is_empty() {
            hasher.update(&buf);
            archive_file.write_all(&buf)?;
        }
        archive_file.flush()?;
        drop(archive_file);

        // Verify SHA-512
        let actual_hex = hex::encode(hasher.finalize());
        if !actual_hex.eq_ignore_ascii_case(expected_sha512_hex.trim()) {
            return Err(ServiceError::Message(
                "SHA-512 校验不匹配，已中止安装".to_string(),
            ));
        }

        // Inspect & extract tar.gz with flate2 + tar path-traversal guard
        on_progress(AgyInstallProgress {
            stage: "extracting".to_string(),
            fraction: 0.72,
            message: "校验并解包归档...".to_string(),
        });
        let unpack_dir = tmp_dir.join("unpack");
        fs::create_dir_all(&unpack_dir)?;
        extract_verified_tar_gz(&archive_path, &unpack_dir)?;

        // Locate agy binary
        let candidate_bin = find_agy_binary(&unpack_dir).ok_or_else(|| {
            ServiceError::Message("归档中未找到 agy 可执行文件".to_string())
        })?;
        set_mode_0755(&candidate_bin);

        // Strip macOS quarantine attribute
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("/usr/bin/xattr")
                .args(["-dr", "com.apple.quarantine"])
                .arg(&candidate_bin)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }

        // Pre-run verify version >= 1.5.22 before atomic replacement
        on_progress(AgyInstallProgress {
            stage: "verifying".to_string(),
            fraction: 0.88,
            message: "预运行验证 agy 版本...".to_string(),
        });
        let candidate_str = candidate_bin.to_string_lossy().into_owned();
        let ver_str = tokio::task::spawn_blocking(move || {
            ClientDetector::probe_agy_version(&candidate_str, None)
        })
        .await
        .ok()
        .flatten();
        let Some(sv) = ver_str.as_deref().and_then(SemVer::parse) else {
            return Err(ServiceError::Message(
                "预运行版本校验失败（要求 >= 1.5.22）".to_string(),
            ));
        };
        if sv < ClientDetector::MIN_AGY_CLI_VERSION {
            return Err(ServiceError::Message(
                "预运行版本校验失败（要求 >= 1.5.22）".to_string(),
            ));
        }

        let install_dir = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/bin");
        fs::create_dir_all(&install_dir)?;
        let final_dest = install_dir.join("agy");

        let bin_data = fs::read(&candidate_bin)?;
        with_file_lock::<_, CoreError, _>(&lock_path, || {
            write_atomic(&bin_data, &final_dest, 0o755, false)?;
            Ok(())
        })?;

        let final_dest_str = final_dest.to_string_lossy().into_owned();
        let _ = self.config_store.update(|cfg| {
            cfg.antigravity_cli_path = final_dest_str.clone();
        });

        on_progress(AgyInstallProgress {
            stage: "completed".to_string(),
            fraction: 1.0,
            message: format!("agy {sv} 安装完成"),
        });
        Ok(final_dest_str)
    }
}

/// Validate every tar entry against path traversal (`/` or `..` or escaping link targets)
/// before unpacking into `unpack_dir` using `flate2` + `tar`.
pub(crate) fn extract_verified_tar_gz(archive_path: &Path, unpack_dir: &Path) -> ServiceResult<()> {
    // Pass 1: Strict inspection before touching the filesystem
    {
        let file = File::open(archive_path)?;
        let gz = GzDecoder::new(file);
        let mut archive = Archive::new(gz);
        for entry_res in archive.entries()? {
            let entry = entry_res?;
            let path = entry.path()?;
            validate_safe_tar_rel_path(&path)?;

            if let Some(link) = entry.link_name()? {
                validate_safe_tar_rel_path(&link)?;
            }
            let et = entry.header().entry_type();
            if !(et.is_file() || et.is_dir() || et.is_symlink() || et.is_hard_link()) {
                return Err(ServiceError::Message(format!(
                    "归档包含不受支持的条目类型: {}",
                    path.display()
                )));
            }
        }
    }

    // Pass 2: Extract validated archive into `unpack_dir`
    {
        let file = File::open(archive_path)?;
        let gz = GzDecoder::new(file);
        let mut archive = Archive::new(gz);
        archive.set_preserve_permissions(true);
        archive.set_unpack_xattrs(false);
        for entry_res in archive.entries()? {
            let mut entry = entry_res?;
            let path = entry.path()?.into_owned();
            validate_safe_tar_rel_path(&path)?;
            entry.unpack_in(unpack_dir)?;
        }
    }
    Ok(())
}

fn validate_safe_tar_rel_path(path: &Path) -> ServiceResult<()> {
    let raw = path.to_string_lossy();
    if raw.starts_with('/') || raw.starts_with('\\') || raw.contains("..") {
        return Err(ServiceError::Message(format!(
            "归档包含非法路径穿越条目: {raw}"
        )));
    }
    for comp in path.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                return Err(ServiceError::Message(format!(
                    "归档包含非法路径穿越条目: {raw}"
                )));
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    Ok(())
}

fn find_agy_binary(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file()
                && path.file_name().and_then(|n| n.to_str()) == Some("agy")
            {
                return Some(path);
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanDirectoryCandidate {
    pub id: String,
    pub path: String,
    pub name: String,
    pub size_bytes: i64,
    pub kind: InstanceRegistryKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanCleanupResult {
    pub deleted_count: usize,
    pub freed_bytes: i64,
}

/// Manages Desktop & IDE multi-instance isolation plus Fail-Closed Orphan Directory Cleanup.
pub struct InstanceManagerService {
    paths: DataPaths,
    instance_store: Arc<InstanceRegistryStore>,
    #[allow(dead_code)]
    config_store: Arc<ConfigStore>,
    gate: Mutex<()>,
}

impl std::fmt::Debug for InstanceManagerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstanceManagerService")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl InstanceManagerService {
    pub const DEFAULT_INSTANCE_ID: &'static str = "__default__";
    pub const ORPHAN_CLEANUP_MAX_ENTRIES: usize = 250_000;
    pub const ORPHAN_CLEANUP_TIMEOUT_SECS: u64 = 30;

    pub fn new(
        paths: DataPaths,
        instance_store: Arc<InstanceRegistryStore>,
        config_store: Arc<ConfigStore>,
    ) -> Self {
        Self {
            paths,
            instance_store,
            config_store,
            gate: Mutex::new(()),
        }
    }

    pub async fn list_instances(
        &self,
        kind: InstanceRegistryKind,
    ) -> ServiceResult<Vec<InstanceViewItem>> {
        let _guard = self.gate.lock().await;
        self.list_instances_locked(kind)
    }

    fn list_instances_locked(
        &self,
        kind: InstanceRegistryKind,
    ) -> ServiceResult<Vec<InstanceViewItem>> {
        let snap = self.instance_store.load(kind)?;
        let running = MacOSProcessController::list_main_processes(kind);
        let default_dir = MacOSProcessController::default_user_data_dir(kind);
        let std_default = normalize_path_string(&default_dir);

        let default_proc = running.iter().find(|p| {
            let pd = p.user_data_dir.as_deref().map(normalize_path_string);
            pd.is_none() || pd.as_deref() == Some(std_default.as_str())
        });

        let mut items = vec![InstanceViewItem {
            id: Self::DEFAULT_INSTANCE_ID.to_string(),
            kind,
            is_default: true,
            name: "默认实例".to_string(),
            user_data_dir: default_dir.clone(),
            working_dir: None,
            extra_args: snap.default_instance.extra_args,
            bind_account_id: snap.default_instance.bind_account_id,
            launch_mode: snap.default_instance.launch_mode,
            managed_directory: false,
            running: default_proc.is_some(),
            initialized: StateVscdbInjector::is_initialized(&default_dir),
            active_pid: default_proc.map(|p| p.pid),
        }];

        for profile in snap.profiles {
            let std_dir = normalize_path_string(&profile.user_data_dir);
            let matched = running.iter().find(|p| {
                p.user_data_dir.as_deref().map(normalize_path_string).as_deref()
                    == Some(std_dir.as_str())
            });
            items.push(InstanceViewItem {
                id: profile.id,
                kind,
                is_default: false,
                name: profile.name,
                user_data_dir: profile.user_data_dir.clone(),
                working_dir: profile.working_dir,
                extra_args: profile.extra_args,
                bind_account_id: profile.bind_account_id,
                launch_mode: profile.launch_mode,
                managed_directory: profile.managed_directory,
                running: matched.is_some(),
                initialized: StateVscdbInjector::is_initialized(&profile.user_data_dir),
                active_pid: matched.map(|p| p.pid),
            });
        }
        Ok(items)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_instance(
        &self,
        kind: InstanceRegistryKind,
        name: &str,
        init_mode: InstanceInitMode,
        source_user_data_dir: Option<&str>,
        existing_dir_path: Option<&str>,
        extra_args: &str,
        bind_account_id: Option<String>,
    ) -> ServiceResult<InstanceProfile> {
        let _guard = self.gate.lock().await;
        let mut snap = self.instance_store.load(kind)?;
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err(ServiceError::Message("实例名称不能为空".to_string()));
        }
        if snap
            .profiles
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(clean_name))
        {
            return Err(ServiceError::Message("实例名称已存在".to_string()));
        }

        let id = Uuid::new_v4().to_string();
        let base_root = match kind {
            InstanceRegistryKind::Desktop => self.paths.desktop_instances_dir(),
            InstanceRegistryKind::Ide => self.paths.ide_instances_dir(),
        };

        let (target_dir, managed) = match init_mode {
            InstanceInitMode::Empty => {
                let dir = base_root.join(&id);
                create_dir_0700(&dir)?;
                (dir, true)
            }
            InstanceInitMode::Copy => {
                let dir = base_root.join(&id);
                let default_src = MacOSProcessController::default_user_data_dir(kind);
                let src_path = PathBuf::from(source_user_data_dir.unwrap_or(&default_src));
                if src_path.exists() {
                    copy_dir_recursive(&src_path, &dir)?;
                } else {
                    create_dir_0700(&dir)?;
                }
                (dir, true)
            }
            InstanceInitMode::ExistingDir => {
                let ext = existing_dir_path
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| ServiceError::Message("请选择已存在的目录".to_string()))?;
                (expand_tilde(ext), false)
            }
        };

        let std_path = normalize_path_string(&target_dir.to_string_lossy());
        if snap
            .profiles
            .iter()
            .any(|p| normalize_path_string(&p.user_data_dir).eq_ignore_ascii_case(&std_path))
        {
            return Err(ServiceError::Message(
                "实例目录路径已被其他实例使用".to_string(),
            ));
        }

        let mut profile = InstanceProfile::new(clean_name, std_path);
        profile.id = id;
        profile.extra_args = extra_args.to_string();
        profile.bind_account_id = bind_account_id;
        profile.managed_directory = managed;

        snap.profiles.push(profile.clone());
        let _ = self.instance_store.save(&snap, kind)?;
        Ok(profile)
    }

    pub async fn update_instance(
        &self,
        kind: InstanceRegistryKind,
        id: &str,
        name: Option<&str>,
        extra_args: &str,
        bind_account_id: Option<String>,
    ) -> ServiceResult<()> {
        let _guard = self.gate.lock().await;
        let mut snap = self.instance_store.load(kind)?;
        if id == Self::DEFAULT_INSTANCE_ID {
            snap.default_instance.extra_args = extra_args.to_string();
            snap.default_instance.bind_account_id = bind_account_id;
        } else if let Some(prof) = snap.profiles.iter_mut().find(|p| p.id == id) {
            if let Some(n) = name.map(str::trim).filter(|s| !s.is_empty()) {
                prof.name = n.to_string();
            }
            prof.extra_args = extra_args.to_string();
            prof.bind_account_id = bind_account_id;
        }
        let _ = self.instance_store.save(&snap, kind)?;
        Ok(())
    }

    pub async fn stop_instance(&self, kind: InstanceRegistryKind, id: &str) -> ServiceResult<()> {
        let _guard = self.gate.lock().await;
        let items = self.list_instances_locked(kind)?;
        let Some(item) = items.into_iter().find(|i| i.id == id) else {
            return Ok(());
        };
        let procs = MacOSProcessController::matching_processes(
            kind,
            Some(&item.user_data_dir),
            item.is_default,
        );
        let pids: Vec<i32> = procs.into_iter().map(|p| p.pid).collect();
        let _ = MacOSProcessController::stop_processes(&pids, false);
        Ok(())
    }

    pub async fn stop_all(&self, kind: InstanceRegistryKind) {
        let _guard = self.gate.lock().await;
        let procs = MacOSProcessController::list_main_processes(kind);
        let pids: Vec<i32> = procs.into_iter().map(|p| p.pid).collect();
        let _ = MacOSProcessController::stop_processes(&pids, false);
    }

    pub async fn focus_instance(
        &self,
        kind: InstanceRegistryKind,
        id: &str,
    ) -> ServiceResult<bool> {
        let _guard = self.gate.lock().await;
        let items = self.list_instances_locked(kind)?;
        let Some(pid) = items.into_iter().find(|i| i.id == id).and_then(|i| i.active_pid) else {
            return Ok(false);
        };
        Ok(MacOSProcessController::focus_process(pid))
    }

    /// Delete a named instance (default instance forbidden).
    /// Managed dirs inside our managed root (non-symlink) are moved to macOS Trash via `trash::delete`.
    pub async fn delete_instance(
        &self,
        kind: InstanceRegistryKind,
        id: &str,
    ) -> ServiceResult<()> {
        let _guard = self.gate.lock().await;
        if id == Self::DEFAULT_INSTANCE_ID {
            return Err(ServiceError::Message("禁止删除默认实例".to_string()));
        }
        let mut snap = self.instance_store.load(kind)?;
        let Some(idx) = snap.profiles.iter().position(|p| p.id == id) else {
            return Ok(());
        };
        let profile = snap.profiles.remove(idx);

        let procs =
            MacOSProcessController::matching_processes(kind, Some(&profile.user_data_dir), false);
        let pids: Vec<i32> = procs.into_iter().map(|p| p.pid).collect();
        let _ = MacOSProcessController::stop_processes(&pids, false);

        let _ = self.instance_store.save(&snap, kind)?;

        if profile.managed_directory {
            let managed_root = match kind {
                InstanceRegistryKind::Desktop => self.paths.desktop_instances_dir(),
                InstanceRegistryKind::Ide => self.paths.ide_instances_dir(),
            };
            let managed_root_norm = normalize_path_string(&managed_root.to_string_lossy());
            let target = PathBuf::from(normalize_path_string(&profile.user_data_dir));
            ensure_not_symlink(&target)?;
            if target
                .parent()
                .map(|p| normalize_path_string(&p.to_string_lossy()))
                .as_deref()
                == Some(managed_root_norm.as_str())
            {
                let _ = trash::delete(&target);
            }
        }
        Ok(())
    }

    /// Fail-Closed Orphan Directory Scanner: returns unregistered subdirectories under managed
    /// instance roots sorted by size DESC.
    pub async fn scan_orphan_directories(&self) -> ServiceResult<Vec<OrphanDirectoryCandidate>> {
        let _guard = self.gate.lock().await;
        self.scan_orphan_directories_locked()
    }

    fn scan_orphan_directories_locked(&self) -> ServiceResult<Vec<OrphanDirectoryCandidate>> {
        let registered = self.instance_store.all_registered_directories();
        let mut active_process_dirs: HashSet<String> = HashSet::new();
        for &kind in InstanceRegistryKind::ALL {
            active_process_dirs.insert(normalize_path_string(
                &MacOSProcessController::default_user_data_dir(kind),
            ));
            for proc in MacOSProcessController::list_main_processes(kind) {
                if let Some(ud) = proc.user_data_dir {
                    active_process_dirs.insert(normalize_path_string(&ud));
                }
            }
        }

        let mut results = Vec::new();
        let roots = [
            (
                InstanceRegistryKind::Desktop,
                self.paths.desktop_instances_dir(),
            ),
            (InstanceRegistryKind::Ide, self.paths.ide_instances_dir()),
        ];

        for (kind, root) in roots {
            let Ok(children) = fs::read_dir(&root) else {
                continue;
            };
            for entry in children.flatten() {
                let child = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with(".cleanup-") {
                    continue;
                }
                let Ok(meta) = fs::symlink_metadata(&child) else {
                    continue;
                };
                if !meta.is_dir() || meta.file_type().is_symlink() {
                    continue;
                }
                let std_path = normalize_path_string(&child.to_string_lossy());
                if registered.contains(&std_path) || active_process_dirs.contains(&std_path) {
                    continue;
                }
                let size = directory_size_bytes(&child);
                results.push(OrphanDirectoryCandidate {
                    id: std_path.clone(),
                    path: std_path,
                    name,
                    size_bytes: size,
                    kind,
                });
            }
        }

        results.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
        Ok(results)
    }

    /// Fail-Closed Orphan Cleanup: secondary re-check -> `.cleanup.json` recovery log ->
    /// atomic quarantine rename -> bounded deletion (30s / 250,000 entries cap).
    pub async fn cleanup_orphan_directories(
        &self,
        paths_to_delete: &[String],
    ) -> ServiceResult<OrphanCleanupResult> {
        let _guard = self.gate.lock().await;
        let fresh_candidates = self.scan_orphan_directories_locked()?;
        let allowed: HashMap<String, OrphanDirectoryCandidate> = fresh_candidates
            .into_iter()
            .map(|c| (c.path.clone(), c))
            .collect();

        let mut deleted_count = 0usize;
        let mut freed_bytes: i64 = 0;
        let start = Instant::now();
        let mut entries_visited = 0usize;
        let time_cap = Duration::from_secs(Self::ORPHAN_CLEANUP_TIMEOUT_SECS);

        for raw_path in paths_to_delete {
            let norm = normalize_path_string(raw_path);
            let Some(cand) = allowed.get(&norm) else {
                continue;
            };
            let target_path = PathBuf::from(&cand.path);
            ensure_not_symlink(&target_path)?;

            let quarantine_id = Uuid::new_v4().to_string();
            let Some(parent) = target_path.parent() else {
                continue;
            };
            let log_path = parent.join(format!(".cleanup-{quarantine_id}.cleanup.json"));
            let quarantined_path = parent.join(format!(".cleanup-{quarantine_id}-dir"));

            let log_payload = json!({
                "id": quarantine_id,
                "original_path": cand.path,
                "quarantined_path": quarantined_path.to_string_lossy(),
                "size_bytes": cand.size_bytes,
                "started_at": Utc::now().timestamp(),
            });
            let log_data = serde_json::to_vec_pretty(&log_payload)?;
            write_atomic(&log_data, &log_path, 0o600, false)?;

            fs::rename(&target_path, &quarantined_path)?;

            // Iterative bounded deletion (30s / 250,000 entries cap)
            let mut to_visit = vec![quarantined_path.clone()];
            let mut post_order: Vec<(PathBuf, bool)> = Vec::new();
            'walk: while let Some(dir) = to_visit.pop() {
                let Ok(rd) = fs::read_dir(&dir) else {
                    continue;
                };
                for entry in rd.flatten() {
                    entries_visited += 1;
                    let p = entry.path();
                    let is_dir = fs::symlink_metadata(&p)
                        .map(|m| m.is_dir() && !m.file_type().is_symlink())
                        .unwrap_or(false);
                    if is_dir {
                        to_visit.push(p.clone());
                    }
                    post_order.push((p, is_dir));
                    if entries_visited >= Self::ORPHAN_CLEANUP_MAX_ENTRIES
                        || start.elapsed() >= time_cap
                    {
                        break 'walk;
                    }
                }
            }

            for (item, is_dir) in post_order.into_iter().rev() {
                if is_dir {
                    let _ = fs::remove_dir(&item);
                } else {
                    let _ = fs::remove_file(&item);
                }
            }

            if fs::remove_dir(&quarantined_path).is_ok() || !quarantined_path.exists() {
                let _ = fs::remove_file(&log_path);
                deleted_count += 1;
                freed_bytes = freed_bytes.saturating_add(cand.size_bytes);
            }
        }

        Ok(OrphanCleanupResult {
            deleted_count,
            freed_bytes,
        })
    }
}

fn directory_size_bytes(dir: &Path) -> i64 {
    let mut total: i64 = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len() as i64);
            }
        }
    }
    total
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> ServiceResult<()> {
    fs::create_dir_all(dst)?;
    let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((cur_src, cur_dst)) = stack.pop() {
        fs::create_dir_all(&cur_dst)?;
        let entries = fs::read_dir(&cur_src)?;
        for entry in entries.flatten() {
            let from = entry.path();
            let to = cur_dst.join(entry.file_name());
            let Ok(meta) = fs::symlink_metadata(&from) else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                #[cfg(unix)]
                if let Ok(target) = fs::read_link(&from) {
                    let _ = std::os::unix::fs::symlink(target, &to);
                }
            } else if ft.is_dir() {
                stack.push((from, to));
            } else if ft.is_file() {
                fs::copy(&from, &to)?;
            }
            // Intentionally skip Unix domain sockets / FIFOs (e.g., Chromium SingletonSocket)
        }
    }
    Ok(())
}

fn create_dir_0700(dir: &Path) -> ServiceResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir)?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

fn create_file_0600(path: &Path) -> ServiceResult<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(path)?)
}

fn set_mode_0755(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    let _ = path;
}

struct TempDirCleanup(PathBuf);

impl Drop for TempDirCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn cli_launcher_quoting_and_host_allowlist() {
        assert_send_sync::<AgyInstallProgress>();
        assert_send_sync::<AgyCliInstaller>();
        assert_send_sync::<OrphanDirectoryCandidate>();
        assert_send_sync::<OrphanCleanupResult>();
        assert_send_sync::<InstanceManagerService>();

        let mut env = BTreeMap::new();
        env.insert("HTTP_PROXY".into(), "http://127.0.0.1:41234".into());
        env.insert("BAD;KEY".into(), "ignored".into());

        let safe_cmd = AgyCliLauncher::build_safe_launch_command(
            "/usr/local/bin/agy",
            "/tmp/dir'with;quote",
            &env,
        );
        assert!(safe_cmd.contains("'\\''"));
        assert!(safe_cmd.contains("HTTP_PROXY='http://127.0.0.1:41234'"));
        assert!(!safe_cmd.contains("BAD;KEY"));

        assert!(AgyCliInstaller::is_allowed_download_host(
            &Url::parse("https://storage.googleapis.com/bucket/agy.tar.gz").unwrap()
        ));
        assert!(AgyCliInstaller::is_allowed_download_host(
            &Url::parse("https://antigravity-cli-auto-updater-prod.run.app/agy.tar.gz").unwrap()
        ));
        assert!(!AgyCliInstaller::is_allowed_download_host(
            &Url::parse("http://storage.googleapis.com/bucket/agy.tar.gz").unwrap()
        ));
        assert!(!AgyCliInstaller::is_allowed_download_host(
            &Url::parse("https://evil.example.com/agy.tar.gz").unwrap()
        ));
    }

    #[test]
    fn tar_path_traversal_is_rejected() {
        let dir = std::env::temp_dir().join(format!("agv-tar-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let tar_gz_path = dir.join("evil.tar.gz");
        let unpack_dir = dir.join("unpack");
        fs::create_dir_all(&unpack_dir).unwrap();

        // Build a tar.gz containing an unsafe `../escape.txt` header manually
        {
            let file = File::create(&tar_gz_path).unwrap();
            let enc = GzEncoder::new(file, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let payload = b"evil";
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            // Set raw path bytes containing "../escape.txt"
            let path_bytes = b"../escape.txt";
            header.as_gnu_mut().unwrap().name[..path_bytes.len()].copy_from_slice(path_bytes);
            header.set_cksum();
            builder.append(&header, &payload[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }

        let err = extract_verified_tar_gz(&tar_gz_path, &unpack_dir).unwrap_err();
        assert!(err.to_string().contains("路径穿越"));
        assert!(!dir.join("escape.txt").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_orphan_directory_cleanup() {
        let root = std::env::temp_dir().join(format!("agv-inst-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        let inst_store = Arc::new(InstanceRegistryStore::new(paths.clone()).unwrap());
        let cfg_store = Arc::new(ConfigStore::new(paths.clone()));
        let mgr = InstanceManagerService::new(paths.clone(), inst_store, cfg_store);

        // Create one registered instance & one orphan directory
        let _ = mgr
            .create_instance(
                InstanceRegistryKind::Desktop,
                "Work",
                InstanceInitMode::Empty,
                None,
                None,
                "",
                None,
            )
            .await
            .unwrap();

        let orphan = paths.desktop_instances_dir().join("stale-orphan-dir");
        fs::create_dir_all(&orphan).unwrap();
        fs::write(orphan.join("blob.bin"), vec![0x41u8; 1024]).unwrap();

        let found = mgr.scan_orphan_directories().await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "stale-orphan-dir");
        assert_eq!(found[0].size_bytes, 1024);

        let res = mgr
            .cleanup_orphan_directories(&[found[0].path.clone()])
            .await
            .unwrap();
        assert_eq!(res.deleted_count, 1);
        assert_eq!(res.freed_bytes, 1024);
        assert!(!orphan.exists());

        let _ = fs::remove_dir_all(&root);
    }
}
