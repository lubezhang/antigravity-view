//! Client detector for Antigravity Desktop (`app.asar` Chromium Pickle priority),
//! Antigravity IDE (`product.json` `ideVersion >= 2.6`), and `agy` CLI (`--version >= 1.5.22`).
//!
//! Matches `Sources/AntigravityServices/Client/ClientDetector.swift`.

use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use antigravity_core::models::AntigravityLaunchClient;
use antigravity_core::paths::{expand_tilde, DataPaths};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl SemVer {
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let mut s = raw.trim();
        if s.len() >= 4 && s[..4].eq_ignore_ascii_case("agy ") {
            s = s[4..].trim();
        }
        if let Some(rest) = s.strip_prefix('v').or_else(|| s.strip_prefix('V')) {
            s = rest;
        }
        if let Some(cut) = s.find(['-', '+', ' ', '\n', '\r', '\t']) {
            s = &s[..cut];
        }
        let parts: Vec<u64> = s
            .split('.')
            .filter_map(|p| p.parse::<u64>().ok())
            .collect();
        if parts.len() < 2 {
            return None;
        }
        Some(Self {
            major: parts[0],
            minor: parts[1],
            patch: parts.get(2).copied().unwrap_or(0),
        })
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClientAuthMode {
    SystemCredential,
    LegacyStateDb,
}

/// Alias matching Swift `ClientAuthStorageMode`.
pub type ClientAuthStorageMode = ClientAuthMode;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledClientInfo {
    pub client: AntigravityLaunchClient,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sem_ver: Option<SemVer>,
    pub auth_mode: ClientAuthMode,
    pub source: String,
}

/// Detects installed Antigravity Desktop (`app.asar` Chromium Pickle priority),
/// Antigravity IDE (`product.json` `ideVersion >= 2.6`), and `agy` CLI (`--version >= 1.5.22`).
pub struct ClientDetector;

impl ClientDetector {
    pub const MIN_AGY_CLI_VERSION: SemVer = SemVer::new(1, 5, 22);
    pub const DESKTOP_SHARED_CREDENTIAL_THRESHOLD: SemVer = SemVer::new(2, 0, 0);
    pub const IDE_SHARED_CREDENTIAL_THRESHOLD: SemVer = SemVer::new(2, 6, 0);

    pub fn detect_desktop(configured_path: Option<&str>) -> InstalledClientInfo {
        let home = home_dir_string();
        let defaults = [
            "/Applications/Antigravity.app".to_string(),
            format!("{home}/Applications/Antigravity.app"),
        ];
        let Some(root) = resolve_app_bundle(configured_path, &defaults) else {
            return InstalledClientInfo {
                client: AntigravityLaunchClient::Antigravity,
                installed: false,
                path: None,
                version: None,
                sem_ver: None,
                auth_mode: ClientAuthMode::SystemCredential,
                source: "none".to_string(),
            };
        };

        let root_str = root.to_string_lossy().into_owned();

        // Priority 1: Electron app.asar Chromium Pickle header (avoids stale product.json from 1.x upgrades)
        for asar_rel in ["Contents/Resources/app.asar", "resources/app.asar"] {
            let asar_path = root.join(asar_rel);
            if let Some(ver) = Self::read_antigravity_version_from_asar(&asar_path) {
                let sv = SemVer::parse(&ver);
                let mode = if sv.is_some_and(|v| v < Self::DESKTOP_SHARED_CREDENTIAL_THRESHOLD) {
                    ClientAuthMode::LegacyStateDb
                } else {
                    ClientAuthMode::SystemCredential
                };
                return InstalledClientInfo {
                    client: AntigravityLaunchClient::Antigravity,
                    installed: true,
                    path: Some(root_str),
                    version: Some(ver),
                    sem_ver: sv,
                    auth_mode: mode,
                    source: "app.asar".to_string(),
                };
            }
        }

        // Priority 2: product.json
        if let Some(ver) = Self::read_product_json_version(&root, false) {
            let sv = SemVer::parse(&ver);
            let mode = if sv.is_some_and(|v| v < Self::DESKTOP_SHARED_CREDENTIAL_THRESHOLD) {
                ClientAuthMode::LegacyStateDb
            } else {
                ClientAuthMode::SystemCredential
            };
            return InstalledClientInfo {
                client: AntigravityLaunchClient::Antigravity,
                installed: true,
                path: Some(root_str),
                version: Some(ver),
                sem_ver: sv,
                auth_mode: mode,
                source: "product.json".to_string(),
            };
        }

        // Priority 3: Info.plist
        if let Some(ver) = Self::read_info_plist_version(&root) {
            let sv = SemVer::parse(&ver);
            let mode = if sv.is_some_and(|v| v < Self::DESKTOP_SHARED_CREDENTIAL_THRESHOLD) {
                ClientAuthMode::LegacyStateDb
            } else {
                ClientAuthMode::SystemCredential
            };
            return InstalledClientInfo {
                client: AntigravityLaunchClient::Antigravity,
                installed: true,
                path: Some(root_str),
                version: Some(ver),
                sem_ver: sv,
                auth_mode: mode,
                source: "Info.plist".to_string(),
            };
        }

        // Unknown version defaults safely to systemCredential (>= 2.0)
        InstalledClientInfo {
            client: AntigravityLaunchClient::Antigravity,
            installed: true,
            path: Some(root_str),
            version: None,
            sem_ver: None,
            auth_mode: ClientAuthMode::SystemCredential,
            source: "bundle".to_string(),
        }
    }

    pub fn detect_ide(configured_path: Option<&str>) -> InstalledClientInfo {
        let home = home_dir_string();
        let defaults = [
            "/Applications/Antigravity IDE.app".to_string(),
            format!("{home}/Applications/Antigravity IDE.app"),
        ];
        let Some(root) = resolve_app_bundle(configured_path, &defaults) else {
            return InstalledClientInfo {
                client: AntigravityLaunchClient::AntigravityIde,
                installed: false,
                path: None,
                version: None,
                sem_ver: None,
                auth_mode: ClientAuthMode::LegacyStateDb,
                source: "none".to_string(),
            };
        };

        let root_str = root.to_string_lossy().into_owned();

        if let Some(ver) = Self::read_product_json_version(&root, true) {
            let sv = SemVer::parse(&ver);
            let mode = if sv.is_some_and(|v| v >= Self::IDE_SHARED_CREDENTIAL_THRESHOLD) {
                ClientAuthMode::SystemCredential
            } else {
                ClientAuthMode::LegacyStateDb
            };
            return InstalledClientInfo {
                client: AntigravityLaunchClient::AntigravityIde,
                installed: true,
                path: Some(root_str),
                version: Some(ver),
                sem_ver: sv,
                auth_mode: mode,
                source: "product.json".to_string(),
            };
        }

        let ver = Self::read_info_plist_version(&root);
        let sv = ver.as_deref().and_then(SemVer::parse);
        let mode = if sv.is_some_and(|v| v >= Self::IDE_SHARED_CREDENTIAL_THRESHOLD) {
            ClientAuthMode::SystemCredential
        } else {
            ClientAuthMode::LegacyStateDb
        };
        InstalledClientInfo {
            client: AntigravityLaunchClient::AntigravityIde,
            installed: true,
            path: Some(root_str),
            version: ver,
            sem_ver: sv,
            auth_mode: mode,
            source: "Info.plist".to_string(),
        }
    }

    pub fn resolve_agy_executable_path(configured_path: Option<&str>) -> Option<String> {
        let home = home_dir_string();
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(c) = configured_path.map(str::trim).filter(|s| !s.is_empty()) {
            candidates.push(expand_tilde(c));
        }
        candidates.push(PathBuf::from(format!("{home}/.local/bin/agy")));
        candidates.push(PathBuf::from(format!("{home}/.gemini/bin/agy")));
        candidates.push(PathBuf::from("/usr/local/bin/agy"));
        candidates.push(PathBuf::from("/opt/homebrew/bin/agy"));

        for path in candidates {
            if is_executable_file(&path) {
                return Some(path.to_string_lossy().into_owned());
            }
        }

        if let Ok(path_env) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_env) {
                let candidate = dir.join("agy");
                if is_executable_file(&candidate) {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
        }
        None
    }

    pub fn detect_agy_cli(configured_path: Option<&str>) -> InstalledClientInfo {
        let Some(exe) = Self::resolve_agy_executable_path(configured_path) else {
            return InstalledClientInfo {
                client: AntigravityLaunchClient::Cli,
                installed: false,
                path: None,
                version: None,
                sem_ver: None,
                auth_mode: ClientAuthMode::SystemCredential,
                source: "none".to_string(),
            };
        };
        let ver = Self::probe_agy_version(&exe, None);
        let sv = ver.as_deref().and_then(SemVer::parse);
        InstalledClientInfo {
            client: AntigravityLaunchClient::Cli,
            installed: true,
            path: Some(exe),
            version: ver,
            sem_ver: sv,
            auth_mode: ClientAuthMode::SystemCredential,
            source: "cli".to_string(),
        }
    }

    pub fn probe_agy_version(executable_path: &str, timeout: Option<Duration>) -> Option<String> {
        let timeout = timeout.unwrap_or_else(|| Duration::from_secs(4));
        let tmp = DataPaths::darwin_user_temp_directory()
            .join(format!("agv-ver-{}", Uuid::new_v4()));
        create_dir_0700(&tmp);
        let _cleanup = TempDirGuard(tmp.clone());

        let mut cmd = Command::new(executable_path);
        cmd.arg("--version")
            .current_dir(&tmp)
            .env("HOME", &tmp)
            .env("GEMINI_HOME", tmp.join(".gemini"))
            .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
            .env("AGY_CLI_NONINTERACTIVE_HEADLESS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().ok()?;
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let (tx_out, rx_out) = mpsc::channel();
        if let Some(mut out) = stdout_pipe {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = out.read_to_end(&mut buf);
                let _ = tx_out.send(buf);
            });
        } else {
            let _ = tx_out.send(Vec::new());
        }

        let (tx_err, rx_err) = mpsc::channel();
        if let Some(mut err) = stderr_pipe {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = err.read_to_end(&mut buf);
                let _ = tx_err.send(buf);
            });
        } else {
            let _ = tx_err.send(Vec::new());
        }

        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };

        if !status.success() {
            return None;
        }

        let out_bytes = rx_out
            .recv_timeout(Duration::from_millis(500))
            .unwrap_or_default();
        let err_bytes = rx_err
            .recv_timeout(Duration::from_millis(500))
            .unwrap_or_default();

        let out_str = String::from_utf8_lossy(&out_bytes);
        let primary = out_str
            .trim()
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty());
        if let Some(line) = primary {
            return Some(line.to_string());
        }

        let err_str = String::from_utf8_lossy(&err_bytes);
        err_str
            .trim()
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_string)
    }

    /// Zero-dependency Chromium Pickle parser for Electron `app.asar` (`package.json` version extraction).
    pub fn read_antigravity_version_from_asar(asar_path: &Path) -> Option<String> {
        let mut file = File::open(asar_path).ok()?;
        let file_len = file.metadata().ok()?.len();
        if file_len < 16 {
            return None;
        }

        let mut head = [0u8; 16];
        file.read_exact(&mut head).ok()?;
        let w0 = read_u32_le(&head, 0);
        let header_size = read_u32_le(&head, 4);
        let header_payload_size = read_u32_le(&head, 8);
        let json_size = read_u32_le(&head, 12);

        if w0 != 4
            || header_size > 4 * 1024 * 1024
            || header_payload_size.checked_add(4) != Some(header_size)
            || json_size.checked_add(4).is_none_or(|v| v > header_payload_size)
        {
            return None;
        }

        let data_start = 8u64.checked_add(u64::from(header_size))?;
        if data_start > file_len {
            return None;
        }

        let mut header_json_data = vec![0u8; json_size as usize];
        file.read_exact(&mut header_json_data).ok()?;
        let header_obj: Value = serde_json::from_slice(&header_json_data).ok()?;
        let pkg = header_obj.get("files")?.get("package.json")?;
        let pkg_size = pkg.get("size")?.as_u64()?;
        let offset = match pkg.get("offset")? {
            Value::String(s) => s.parse::<u64>().ok()?,
            Value::Number(n) => n.as_u64()?,
            _ => return None,
        };

        if pkg_size == 0 || pkg_size > 64 * 1024 {
            return None;
        }
        let pkg_start = data_start.checked_add(offset)?;
        let pkg_end = pkg_start.checked_add(pkg_size)?;
        if pkg_end > file_len {
            return None;
        }

        file.seek(SeekFrom::Start(pkg_start)).ok()?;
        let mut pkg_data = vec![0u8; pkg_size as usize];
        file.read_exact(&mut pkg_data).ok()?;
        let pkg_obj: Value = serde_json::from_slice(&pkg_data).ok()?;

        let product_name = pkg_obj
            .get("productName")
            .and_then(Value::as_str)
            .or_else(|| pkg_obj.get("name").and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        if !product_name.eq_ignore_ascii_case("Antigravity") {
            return None;
        }

        let version = pkg_obj
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if version.is_empty() {
            None
        } else {
            Some(version.to_string())
        }
    }

    pub fn read_product_json_version(app_root: &Path, prefer_ide_version: bool) -> Option<String> {
        for rel in [
            "Contents/Resources/app/product.json",
            "resources/app/product.json",
            "app/product.json",
        ] {
            let path = app_root.join(rel);
            let Ok(data) = fs::read(&path) else {
                continue;
            };
            let Ok(obj) = serde_json::from_slice::<Value>(&data) else {
                continue;
            };
            if prefer_ide_version {
                if let Some(iv) = obj
                    .get("ideVersion")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Some(iv.to_string());
                }
            }
            if let Some(v) = obj
                .get("version")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(v.to_string());
            }
        }
        None
    }

    pub fn read_info_plist_version(app_root: &Path) -> Option<String> {
        let plist_path = app_root.join("Contents/Info.plist");
        read_plist_string_keys(
            &plist_path,
            &["CFBundleShortVersionString", "CFBundleVersion"],
        )
    }

    pub fn resolve_executable_inside_bundle(app_root: &Path, is_ide: bool) -> Option<PathBuf> {
        let plist_path = app_root.join("Contents/Info.plist");
        let mut candidates: Vec<String> = Vec::new();
        if let Some(exec) = read_plist_string_keys(&plist_path, &["CFBundleExecutable"]) {
            candidates.push(exec);
        }
        if is_ide {
            candidates.push("Electron".to_string());
            candidates.push("Antigravity IDE".to_string());
        } else {
            candidates.push("Antigravity".to_string());
            candidates.push("Electron".to_string());
        }
        for name in candidates {
            let path = app_root.join("Contents/MacOS").join(&name);
            if is_executable_file(&path) {
                return Some(path);
            }
        }
        None
    }
}

fn resolve_app_bundle(configured: Option<&str>, defaults: &[String]) -> Option<PathBuf> {
    let mut list: Vec<PathBuf> = Vec::new();
    if let Some(c) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        list.push(expand_tilde(c));
    }
    for d in defaults {
        list.push(PathBuf::from(d));
    }
    for p in list {
        let mut cur = p;
        if !has_app_extension(&cur) {
            while let Some(parent) = cur.parent() {
                if parent == cur {
                    break;
                }
                cur = parent.to_path_buf();
                if has_app_extension(&cur) {
                    break;
                }
            }
        }
        if has_app_extension(&cur) && cur.exists() {
            return Some(cur);
        }
    }
    None
}

fn has_app_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

fn read_u32_le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn read_plist_string_keys(plist_path: &Path, keys: &[&str]) -> Option<String> {
    let bytes = fs::read(plist_path).ok()?;
    if bytes.starts_with(b"bplist") {
        return read_plist_via_plutil(plist_path, keys);
    }
    if let Ok(text) = std::str::from_utf8(&bytes) {
        for key in keys {
            let pattern = format!(
                r"<key>\s*{}\s*</key>\s*<string>([^<]+)</string>",
                regex::escape(key)
            );
            if let Ok(re) = Regex::new(&pattern) {
                if let Some(caps) = re.captures(text) {
                    if let Some(m) = caps.get(1) {
                        let val = m.as_str().trim();
                        if !val.is_empty() {
                            return Some(val.to_string());
                        }
                    }
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        read_plist_via_plutil(plist_path, keys)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn read_plist_via_plutil(plist_path: &Path, keys: &[&str]) -> Option<String> {
    let output = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(plist_path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let obj: Value = serde_json::from_slice(&output.stdout).ok()?;
    for key in keys {
        if let Some(v) = obj
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(v.to_string());
        }
    }
    None
}

fn home_dir_string() -> String {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn create_dir_0700(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        let _ = builder.create(dir);
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = fs::create_dir_all(dir);
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn types_are_send_sync_and_semver_parses_correctly() {
        assert_send_sync::<SemVer>();
        assert_send_sync::<ClientAuthMode>();
        assert_send_sync::<InstalledClientInfo>();

        assert_eq!(SemVer::parse("agy 1.5.22"), Some(SemVer::new(1, 5, 22)));
        assert_eq!(SemVer::parse("v2.36.1-beta.1"), Some(SemVer::new(2, 36, 1)));
        assert_eq!(SemVer::parse("2.6"), Some(SemVer::new(2, 6, 0)));
        assert_eq!(SemVer::parse("invalid"), None);
        assert!(SemVer::new(1, 9, 9) < SemVer::new(2, 0, 0));
        assert!(SemVer::new(2, 6, 0) >= ClientDetector::IDE_SHARED_CREDENTIAL_THRESHOLD);
        assert_eq!(SemVer::new(2, 36, 1).to_string(), "2.36.1");
    }

    #[test]
    fn test_asar_pickle_parser() {
        let tmp = std::env::temp_dir().join(format!("agv-asar-{}.asar", Uuid::new_v4()));

        let pkg_json = br#"{"productName":"Antigravity","version":"2.36.1"}"#;
        let header_json = format!(
            r#"{{"files":{{"package.json":{{"size":{},"offset":"0"}}}}}}"#,
            pkg_json.len()
        );
        let header_json_bytes = header_json.as_bytes();
        let json_size = header_json_bytes.len() as u32;
        let header_payload_size = json_size + 4;
        let header_size = header_payload_size + 4;

        let mut data = Vec::new();
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&header_size.to_le_bytes());
        data.extend_from_slice(&header_payload_size.to_le_bytes());
        data.extend_from_slice(&json_size.to_le_bytes());
        data.extend_from_slice(header_json_bytes);
        data.extend_from_slice(pkg_json);
        fs::write(&tmp, &data).unwrap();

        let version = ClientDetector::read_antigravity_version_from_asar(&tmp);
        assert_eq!(version.as_deref(), Some("2.36.1"));

        // Corrupt w0 != 4 must return None
        let mut bad = data.clone();
        bad[0] = 5;
        fs::write(&tmp, &bad).unwrap();
        assert_eq!(ClientDetector::read_antigravity_version_from_asar(&tmp), None);

        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn detect_desktop_and_ide_from_mock_bundles() {
        let root = std::env::temp_dir().join(format!("agv-bundles-{}", Uuid::new_v4()));
        let desktop_app = root.join("Antigravity.app");
        let ide_app = root.join("Antigravity IDE.app");
        fs::create_dir_all(desktop_app.join("Contents/Resources")).unwrap();
        fs::create_dir_all(ide_app.join("Contents/Resources/app")).unwrap();

        // Write app.asar for Desktop 1.9.0 -> LegacyStateDb
        let pkg_json = br#"{"productName":"Antigravity","version":"1.9.0"}"#;
        let header_json = format!(
            r#"{{"files":{{"package.json":{{"size":{},"offset":"0"}}}}}}"#,
            pkg_json.len()
        );
        let json_size = header_json.len() as u32;
        let payload_size = json_size + 4;
        let header_size = payload_size + 4;
        let mut asar = Vec::new();
        asar.extend_from_slice(&4u32.to_le_bytes());
        asar.extend_from_slice(&header_size.to_le_bytes());
        asar.extend_from_slice(&payload_size.to_le_bytes());
        asar.extend_from_slice(&json_size.to_le_bytes());
        asar.extend_from_slice(header_json.as_bytes());
        asar.extend_from_slice(pkg_json);
        fs::write(desktop_app.join("Contents/Resources/app.asar"), asar).unwrap();

        let d_info = ClientDetector::detect_desktop(Some(desktop_app.to_str().unwrap()));
        assert!(d_info.installed);
        assert_eq!(d_info.version.as_deref(), Some("1.9.0"));
        assert_eq!(d_info.auth_mode, ClientAuthMode::LegacyStateDb);
        assert_eq!(d_info.source, "app.asar");

        // Write product.json for IDE 2.6.1 -> SystemCredential
        fs::write(
            ide_app.join("Contents/Resources/app/product.json"),
            r#"{"version":"1.99.0","ideVersion":"2.6.1"}"#,
        )
        .unwrap();
        let i_info = ClientDetector::detect_ide(Some(ide_app.to_str().unwrap()));
        assert!(i_info.installed);
        assert_eq!(i_info.version.as_deref(), Some("2.6.1"));
        assert_eq!(i_info.auth_mode, ClientAuthMode::SystemCredential);
        assert_eq!(i_info.source, "product.json");

        let _ = fs::remove_dir_all(&root);
    }
}
