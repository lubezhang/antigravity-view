//! macOS Keychain shared-credential service (`service="gemini", account="antigravity"`)
//! and `agy --hub --app_data_dir antigravity` process controller.
//!
//! Matches `Sources/AntigravityServices/Client/MacOSKeychainAndHubService.swift`.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use antigravity_core::crypto::{to_compact_sorted_json, write_atomic};
use antigravity_core::models::{AntigravityLaunchClient, TokenData};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::client::process_controller::MacOSProcessController;
use crate::error::{ServiceError, ServiceResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgyCliTokenSyncPolicy {
    Skip,
    IfInitialized,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedCredentialToken {
    pub access_token: String,
    pub token_type: String,
    pub refresh_token: String,
    pub expiry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedCredentialPayload {
    pub token: SharedCredentialToken,
    pub auth_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token_email: Option<String>,
}

impl SharedCredentialPayload {
    pub fn from_token_data(token_data: &TokenData, email: Option<&str>) -> Self {
        let dt = DateTime::<Utc>::from_timestamp(token_data.expiry_timestamp, 0)
            .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).unwrap());
        let expiry = dt.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();

        let token_type = if token_data.token_type.is_empty() {
            "Bearer".to_string()
        } else {
            token_data.token_type.clone()
        };

        let id_token = token_data
            .id_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let id_token_email = email
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        Self {
            token: SharedCredentialToken {
                access_token: token_data.access_token.clone(),
                token_type,
                refresh_token: token_data.refresh_token.clone(),
                expiry,
            },
            auth_method: "consumer".to_string(),
            id_token,
            id_token_email,
        }
    }
}

/// Manages macOS Keychain (`service="gemini", account="antigravity"` using `-U` WITHOUT `-A`/`-T`
/// to prevent ACL prompts) and mandatory atomic sync to `~/.gemini/jetski-standalone-oauth-token`
/// and `~/.gemini/antigravity-cli/antigravity-oauth-token`.
pub struct MacOSCredentialService;

impl MacOSCredentialService {
    pub const KEYCHAIN_SERVICE: &'static str = "gemini";
    pub const KEYCHAIN_ACCOUNT: &'static str = "antigravity";
    pub const GO_KEYRING_PREFIX: &'static str = "go-keyring-base64:";

    pub fn standalone_fallback_path() -> PathBuf {
        home_dir().join(".gemini/jetski-standalone-oauth-token")
    }

    pub fn cli_token_dir_path() -> PathBuf {
        home_dir().join(".gemini/antigravity-cli")
    }

    pub fn cli_token_file_path() -> PathBuf {
        Self::cli_token_dir_path().join("antigravity-oauth-token")
    }

    /// Write shared credentials to macOS Keychain + mandatory fallback file + optional `agy` CLI token file.
    /// Returns the exact encoded string written to macOS Keychain (useful for plugin credential fingerprints).
    pub fn write_shared_credentials(
        token: &TokenData,
        email: Option<&str>,
        cli_policy: AgyCliTokenSyncPolicy,
    ) -> ServiceResult<String> {
        let payload = SharedCredentialPayload::from_token_data(token, email);
        let json_data = to_compact_sorted_json(&payload)?;
        let encoded_keychain_value =
            format!("{}{}", Self::GO_KEYRING_PREFIX, BASE64.encode(&json_data));

        // 1. Keychain update via `/usr/bin/security add-generic-password -U` (deliberately omitting -A/-T!)
        Self::write_keychain_generic_password(
            Self::KEYCHAIN_SERVICE,
            Self::KEYCHAIN_ACCOUNT,
            &encoded_keychain_value,
        )?;

        // 2. Mandatory atomic sync to ~/.gemini/jetski-standalone-oauth-token (prevents stale fallback resurrection)
        write_atomic(&json_data, &Self::standalone_fallback_path(), 0o600, false)?;

        // 3. Optional agy CLI token sync
        Self::sync_cli_token_files(&json_data, &Self::cli_token_dir_path(), cli_policy)?;

        Ok(encoded_keychain_value)
    }

    /// Internal helper also reusable by tests with custom paths.
    pub(crate) fn sync_cli_token_files(
        json_data: &[u8],
        cli_dir: &Path,
        cli_policy: AgyCliTokenSyncPolicy,
    ) -> ServiceResult<()> {
        let cli_file = cli_dir.join("antigravity-oauth-token");
        match cli_policy {
            AgyCliTokenSyncPolicy::Skip => {}
            AgyCliTokenSyncPolicy::IfInitialized => {
                if cli_dir.exists() {
                    write_atomic(json_data, &cli_file, 0o600, false)?;
                    remove_keyring_unavailable_marker_in(cli_dir);
                }
            }
            AgyCliTokenSyncPolicy::Always => {
                create_dir_0700(cli_dir)?;
                write_atomic(json_data, &cli_file, 0o600, false)?;
                remove_keyring_unavailable_marker_in(cli_dir);
            }
        }
        Ok(())
    }

    pub fn read_keychain_shared_payload() -> Option<SharedCredentialPayload> {
        let raw = Self::read_keychain_generic_password(
            Self::KEYCHAIN_SERVICE,
            Some(Self::KEYCHAIN_ACCOUNT),
        )?;
        let json_bytes = if let Some(b64) = raw.strip_prefix(Self::GO_KEYRING_PREFIX) {
            BASE64.decode(b64).ok()?
        } else {
            raw.into_bytes()
        };
        serde_json::from_slice(&json_bytes).ok()
    }

    pub fn read_keychain_generic_password(service: &str, account: Option<&str>) -> Option<String> {
        let mut args: Vec<&str> = vec!["find-generic-password", "-s", service];
        if let Some(acc) = account {
            args.push("-a");
            args.push(acc);
        }
        args.push("-w");
        let out = run_security(&args, Duration::from_secs(15))?;
        let trimmed = out.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    fn write_keychain_generic_password(
        service: &str,
        account: &str,
        value: &str,
    ) -> ServiceResult<()> {
        // CRITICAL: Never pass -A or -T; -U updates password in place preserving existing ACL without prompting!
        let mut child = Command::new("/usr/bin/security")
            .args([
                "add-generic-password",
                "-U",
                "-s",
                service,
                "-a",
                account,
                "-w",
                value,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;

        let mut err_pipe = child.stderr.take();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(ref mut pipe) = err_pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });

        let deadline = Instant::now() + Duration::from_secs(15);
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = rx.recv_timeout(Duration::from_millis(500));
                        return Err(ServiceError::Timeout("macOS Keychain 写入超时".to_string()));
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ServiceError::Io(e));
                }
            }
        };

        let err_bytes = rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
        if !status.success() {
            let msg = String::from_utf8_lossy(&err_bytes);
            return Err(ServiceError::Message(format!(
                "macOS Keychain 写入失败: {msg}"
            )));
        }
        Ok(())
    }
}

fn run_security(args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new("/usr/bin/security")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let mut out_pipe = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = rx.recv_timeout(Duration::from_millis(500));
                    return None;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };

    let data = rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    if !status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&data).into_owned())
}

fn remove_keyring_unavailable_marker_in(cli_dir: &Path) {
    let marker = cli_dir.join("cache/antigravity-keyring-unavailable");
    let _ = fs::remove_file(marker);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyHubProcessSnapshot {
    pub pid: i32,
    pub executable: String,
    pub args: Vec<String>,
    pub ide_owned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HubOwner {
    Ide,
    Desktop,
    Standalone,
}

/// Discovers, stops, and restarts `~/.gemini/bin/agy --hub --app_data_dir antigravity` on macOS
/// during shared-credential switches.
pub struct AgyHubController;

impl AgyHubController {
    pub fn snapshot_hubs(
        target_client: AntigravityLaunchClient,
        restart_ide: bool,
    ) -> Vec<AgyHubProcessSnapshot> {
        let agy_hub_path = home_dir().join(".gemini/bin/agy");
        if !agy_hub_path.exists() {
            return Vec::new();
        }
        let canonical_agy = fs::canonicalize(&agy_hub_path).unwrap_or(agy_hub_path);
        let euid = current_euid();

        let Some(ps_out) =
            MacOSProcessController::run_capture("/bin/ps", &["-axww", "-o", "uid=,pid=,ppid=,command="], None)
        else {
            return Vec::new();
        };

        let mut parent_map: HashMap<i32, i32> = HashMap::new();
        let mut candidates: Vec<(i32, i32)> = Vec::new();

        for line in ps_out.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parts: Vec<&str> = trimmed.splitn(4, char::is_whitespace).collect();
            if parts.len() < 4 {
                continue;
            }
            // Handle variable whitespace between columns cleanly
            let mut iter = trimmed.split_whitespace();
            let (Some(u_s), Some(p_s), Some(pp_s)) = (iter.next(), iter.next(), iter.next()) else {
                continue;
            };
            let (Ok(uid), Ok(pid), Ok(ppid)) =
                (u_s.parse::<u32>(), p_s.parse::<i32>(), pp_s.parse::<i32>())
            else {
                continue;
            };
            parent_map.insert(pid, ppid);
            if uid == euid && trimmed.contains("--hub") {
                candidates.push((pid, ppid));
            }
        }

        let mut hubs = Vec::new();
        for (pid, _ppid) in candidates {
            let Some(exe) = MacOSProcessController::executable_path(pid) else {
                continue;
            };
            let resolved_exe = fs::canonicalize(&exe).unwrap_or_else(|_| PathBuf::from(&exe));
            if resolved_exe != canonical_agy {
                continue;
            }
            let Some(argv) = MacOSProcessController::read_exact_argv(pid) else {
                continue;
            };
            if !Self::is_app_data_hub(&argv) {
                continue;
            }

            let owner = resolve_owner(pid, &parent_map);
            let ide_owned = owner == HubOwner::Ide;
            if owner == HubOwner::Ide
                && target_client != AntigravityLaunchClient::AntigravityIde
                && !restart_ide
            {
                continue;
            }
            if owner == HubOwner::Desktop
                && target_client == AntigravityLaunchClient::AntigravityIde
            {
                continue;
            }

            hubs.push(AgyHubProcessSnapshot {
                pid,
                executable: exe,
                args: argv.into_iter().skip(1).collect(),
                ide_owned,
            });
        }
        hubs
    }

    /// Stop a hub process (5s timeout). Returns `true` if the hub should be manually restarted by us (i.e. not IDE-owned).
    pub fn stop(hub: &AgyHubProcessSnapshot) -> bool {
        if !MacOSProcessController::is_process_alive(hub.pid) {
            return !hub.ide_owned;
        }
        #[cfg(unix)]
        if hub.pid > 0 {
            unsafe {
                let _ = libc::kill(hub.pid, libc::SIGTERM);
            }
        }
        let _ = MacOSProcessController::wait_for_exit(&[hub.pid], Duration::from_secs(5));
        !hub.ide_owned
    }

    /// Restart stopped non-IDE hubs and verify TCP LISTEN readiness via `lsof` within 5s.
    pub fn restart(hubs: &[AgyHubProcessSnapshot]) -> ServiceResult<()> {
        for hub in hubs.iter().filter(|h| !h.ide_owned) {
            let mut child = Command::new(&hub.executable)
                .args(&hub.args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;

            let pid = child.id() as i32;
            let ready = wait_for_tcp_listener(pid, Duration::from_secs(5));
            if !ready {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ServiceError::Message(
                    "agy --hub 重启后 5 秒内未就绪监听".to_string(),
                ));
            }
            // Drop `child` without waiting so the daemon stays detached and running.
        }
        Ok(())
    }

    pub(crate) fn is_app_data_hub(argv: &[String]) -> bool {
        let mut hub_count = 0usize;
        let mut app_data_matches = 0usize;
        let mut i = 1;
        while i < argv.len() {
            let a = argv[i].as_str();
            if a == "--hub" {
                hub_count += 1;
            } else if a == "--app_data_dir" && i + 1 < argv.len() {
                if argv[i + 1] == "antigravity" {
                    app_data_matches += 1;
                }
                i += 2;
                continue;
            } else if a == "--app_data_dir=antigravity" {
                app_data_matches += 1;
            }
            i += 1;
        }
        hub_count == 1 && app_data_matches == 1
    }
}

fn wait_for_tcp_listener(pid: i32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let pid_str = pid.to_string();
    while Instant::now() < deadline {
        if !MacOSProcessController::is_process_alive(pid) {
            return false;
        }
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .clamp(Duration::from_millis(100), Duration::from_millis(500));
        if let Some(out) = MacOSProcessController::run_capture(
            "/usr/sbin/lsof",
            &["-nP", "-a", "-p", &pid_str, "-iTCP", "-sTCP:LISTEN", "-Fn"],
            Some(remaining),
        ) {
            if out.lines().any(|l| l.starts_with('n')) {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn resolve_owner(pid: i32, parent_map: &HashMap<i32, i32>) -> HubOwner {
    let mut cur = parent_map.get(&pid).copied().unwrap_or(0);
    for _ in 0..16 {
        if cur <= 1 {
            break;
        }
        if let Some(exe) = MacOSProcessController::executable_path(cur) {
            let lower = exe.to_lowercase();
            if lower.contains("antigravity ide.app") {
                return HubOwner::Ide;
            }
            if lower.contains("antigravity.app") {
                return HubOwner::Desktop;
            }
        }
        match parent_map.get(&cur).copied() {
            Some(next) if next != cur => cur = next,
            _ => break,
        }
    }
    HubOwner::Standalone
}

fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn current_euid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn shared_credential_payload_formatting_and_hub_argv_check() {
        assert_send_sync::<AgyCliTokenSyncPolicy>();
        assert_send_sync::<SharedCredentialPayload>();
        assert_send_sync::<AgyHubProcessSnapshot>();

        let token = TokenData::new(
            "ya29.access",
            "1//refresh",
            3600,
            1_700_000_000,
            "",
            Some("  id.tok  ".into()),
            Some("alice@example.com".into()),
            None,
            None,
            false,
            None,
            None,
        );
        let payload = SharedCredentialPayload::from_token_data(&token, Some("alice@example.com"));
        assert_eq!(payload.auth_method, "consumer");
        assert_eq!(payload.token.token_type, "Bearer");
        assert_eq!(payload.token.expiry, "2023-11-14T22:13:20.000000Z");
        assert_eq!(payload.id_token.as_deref(), Some("id.tok"));
        assert_eq!(payload.id_token_email.as_deref(), Some("alice@example.com"));

        let compact = to_compact_sorted_json(&payload).unwrap();
        let json_str = String::from_utf8(compact).unwrap();
        assert!(json_str.starts_with(r#"{"auth_method":"consumer""#));

        // Hub argv validation
        let ok1: Vec<String> = ["/x/agy", "--hub", "--app_data_dir", "antigravity"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let ok2: Vec<String> = ["/x/agy", "--hub", "--app_data_dir=antigravity"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let bad: Vec<String> = ["/x/agy", "--hub", "--app_data_dir", "other"]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert!(AgyHubController::is_app_data_hub(&ok1));
        assert!(AgyHubController::is_app_data_hub(&ok2));
        assert!(!AgyHubController::is_app_data_hub(&bad));
    }

    #[test]
    fn cli_token_sync_policies_and_marker_cleanup() {
        let root = std::env::temp_dir().join(format!("agv-cli-sync-{}", Uuid::new_v4()));
        let cli_dir = root.join("antigravity-cli");
        let cli_file = cli_dir.join("antigravity-oauth-token");
        let marker = cli_dir.join("cache/antigravity-keyring-unavailable");

        // Skip does nothing
        MacOSCredentialService::sync_cli_token_files(b"{}", &cli_dir, AgyCliTokenSyncPolicy::Skip)
            .unwrap();
        assert!(!cli_dir.exists());

        // IfInitialized skips when dir missing
        MacOSCredentialService::sync_cli_token_files(
            b"{}",
            &cli_dir,
            AgyCliTokenSyncPolicy::IfInitialized,
        )
        .unwrap();
        assert!(!cli_dir.exists());

        // Always creates dir, writes 0o600 token, and removes marker
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, b"1").unwrap();
        MacOSCredentialService::sync_cli_token_files(
            b"{\"ok\":1}",
            &cli_dir,
            AgyCliTokenSyncPolicy::Always,
        )
        .unwrap();
        assert_eq!(fs::read(&cli_file).unwrap(), b"{\"ok\":1}");
        assert!(!marker.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&cli_file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = fs::remove_dir_all(&root);
    }
}
