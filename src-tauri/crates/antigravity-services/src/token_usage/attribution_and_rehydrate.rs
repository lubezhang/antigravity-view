//! Background account attribution sampler (`attribution_spans.json`, `0o600`, 30s poll,
//! 8-day retention, 45s merge gap, force-cut on account switch) and lossless Post-Compact
//! Context Rehydration Hook manager (`~/.gemini/config/hooks.json` `PreInvocation`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use antigravity_core::crypto::{to_compact_sorted_json, to_pretty_sorted_json, write_atomic};
use antigravity_core::models::AttributionSpan;
use antigravity_core::paths::DataPaths;
use antigravity_core::storage::AccountStore;

use crate::error::{ServiceError, ServiceResult};

const ATTRIBUTION_RETENTION_MS: i64 = 8 * 24 * 3600 * 1000;
const ATTRIBUTION_MAX_GAP_MS: i64 = 45_000;
const ATTRIBUTION_POLL_INTERVAL: Duration = Duration::from_secs(30);

#[cfg(unix)]
const HELPER_MARKERS: &[&str] = &[
    "--type=",
    "helper",
    "plugin",
    "renderer",
    "gpu",
    "crashpad",
    "utility",
    "audio",
    "sandbox",
    "--node-ipc",
    "--clientprocessid=",
    "/resources/app/extensions/",
    "\\resources\\app\\extensions\\",
];

/// Bundled Post-Compact Context Rehydration Python hook script.
const BUNDLED_REHYDRATE_SCRIPT: &str =
    include_str!("../../../../resources/cockpit_rehydrate_after_compact.py");

// MARK: - AccountAttributionSampler

struct SamplerTaskHandle {
    cancel: CancellationToken,
    handle: JoinHandle<()>,
}

/// 30s background account attribution sampler (8-day retention, 45s merge gap, immediate cut on switch).
pub struct AccountAttributionSampler {
    paths: DataPaths,
    account_store: Arc<AccountStore>,
    spans: Arc<Mutex<Vec<AttributionSpan>>>,
    task: Mutex<Option<SamplerTaskHandle>>,
}

impl std::fmt::Debug for AccountAttributionSampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountAttributionSampler")
            .field("file", &self.file_path())
            .finish()
    }
}

impl AccountAttributionSampler {
    pub fn new(paths: DataPaths, account_store: Arc<AccountStore>) -> Self {
        let file = paths.token_usage_cache_dir().join("attribution_spans.json");
        let loaded = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<AttributionSpan>>(&bytes).ok())
            .unwrap_or_default();

        Self {
            paths,
            account_store,
            spans: Arc::new(Mutex::new(loaded)),
            task: Mutex::new(None),
        }
    }

    pub fn file_path(&self) -> PathBuf {
        self.paths
            .token_usage_cache_dir()
            .join("attribution_spans.json")
    }

    /// Start the 30-second background polling loop (replaces any existing loop).
    pub fn start(&self) {
        self.stop();
        let cancel = CancellationToken::new();
        let child_cancel = cancel.clone();
        let paths = self.paths.clone();
        let account_store = Arc::clone(&self.account_store);
        let spans = Arc::clone(&self.spans);

        let handle = tokio::spawn(async move {
            loop {
                let paths_c = paths.clone();
                let store_c = Arc::clone(&account_store);
                let spans_c = Arc::clone(&spans);
                let _ = tokio::task::spawn_blocking(move || {
                    sample_once_inner(&paths_c, &store_c, &spans_c, false, None, None);
                })
                .await;

                tokio::select! {
                    _ = child_cancel.cancelled() => break,
                    _ = tokio::time::sleep(ATTRIBUTION_POLL_INTERVAL) => {}
                }
            }
        });

        let mut guard = self.task.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(SamplerTaskHandle { cancel, handle });
    }

    /// Stop the background polling loop.
    pub fn stop(&self) {
        let existing = {
            let mut guard = self.task.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(t) = existing {
            t.cancel.cancel();
            t.handle.abort();
        }
    }

    /// Return a snapshot of all currently retained attribution spans.
    pub fn current_spans(&self) -> Vec<AttributionSpan> {
        self.spans
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Immediately cut the active span on account switch to prevent cross-account contamination.
    pub fn notify_account_switched(&self) {
        self.sample_once(true);
    }

    /// Perform one sampling tick right now.
    pub fn sample_once(&self, force_cut: bool) {
        sample_once_inner(
            &self.paths,
            &self.account_store,
            &self.spans,
            force_cut,
            None,
            None,
        );
    }

    /// Deterministic sampling entrypoint for unit tests (explicit `active_pid` and `now_ms`).
    pub fn sample_once_at(&self, force_cut: bool, active_pid: Option<i32>, now_ms: i64) {
        sample_once_inner(
            &self.paths,
            &self.account_store,
            &self.spans,
            force_cut,
            Some(active_pid),
            Some(now_ms),
        );
    }
}

impl Drop for AccountAttributionSampler {
    fn drop(&mut self) {
        self.stop();
    }
}

fn sample_once_inner(
    paths: &DataPaths,
    account_store: &AccountStore,
    spans_mutex: &Mutex<Vec<AttributionSpan>>,
    force_cut: bool,
    pid_override: Option<Option<i32>>,
    now_override_ms: Option<i64>,
) {
    let now_ms = now_override_ms.unwrap_or_else(|| Utc::now().timestamp_millis());
    let file_path = paths.token_usage_cache_dir().join("attribution_spans.json");

    let mut spans = spans_mutex.lock().unwrap_or_else(|e| e.into_inner());
    spans.retain(|s| now_ms - s.end_ms <= ATTRIBUTION_RETENTION_MS);

    if force_cut {
        // Force-cut: shift the trailing span's end_ms boundary logically sealed by not extending;
        // also record a zero-extension boundary (if last span's end_ms is within maxGap, backdate
        // or seal via a cut sentinel? Wait: in Swift, `forceCut` returns early without extending,
        // and because the account changes on switch, `spans[lastIdx].accountId == curAcc.id`
        // will naturally mismatch on the next tick and start a brand-new span!).
        persist_spans(&file_path, &spans);
        return;
    }

    let Some(cur_id) = account_store.current_account_id() else {
        persist_spans(&file_path, &spans);
        return;
    };
    let Ok(cur_acc) = account_store.load_account(&cur_id) else {
        persist_spans(&file_path, &spans);
        return;
    };

    let active_pid = match pid_override {
        Some(opt) => opt,
        None => detect_active_antigravity_pid(),
    };
    let Some(pid) = active_pid else {
        persist_spans(&file_path, &spans);
        return;
    };

    if let Some(last) = spans.last_mut() {
        if last.account_id == cur_acc.id
            && last.pid == pid
            && now_ms >= last.end_ms
            && (now_ms - last.end_ms) <= ATTRIBUTION_MAX_GAP_MS
        {
            last.end_ms = now_ms;
            persist_spans(&file_path, &spans);
            return;
        }
    }

    spans.push(AttributionSpan {
        account_id: cur_acc.id,
        email: cur_acc.email,
        pid,
        start_ms: now_ms,
        end_ms: now_ms,
    });
    persist_spans(&file_path, &spans);
}

fn persist_spans(file_path: &Path, spans: &[AttributionSpan]) {
    if let Ok(data) = to_compact_sorted_json(&spans) {
        let _ = write_atomic(&data, file_path, 0o600, false);
    }
}

/// Detect a running Antigravity Desktop or IDE main process PID owned by current user.
fn detect_active_antigravity_pid() -> Option<i32> {
    #[cfg(unix)]
    {
        let euid = unsafe { libc::geteuid() };
        let output = run_command_capture(
            "/bin/ps",
            &["-axww", "-o", "uid=,pid=,command="],
            Duration::from_secs(3),
        )?;
        let mut desktop_pids = Vec::new();
        let mut ide_pids = Vec::new();
        let ide_marker = "antigravity ide.app/contents/";
        let desktop_marker = "antigravity.app/contents/macos/";

        for line in output.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.splitn(3, |c: char| c.is_ascii_whitespace());
            let Some(uid_s) = parts.next() else {
                continue;
            };
            let rest = parts.next().map(|s| s.trim_start()).unwrap_or("");
            let third = parts.next().map(|s| s.trim_start()).unwrap_or("");
            // Re-parse robustly when multiple spaces separate columns
            let tokens: Vec<&str> = trimmed.split_whitespace().collect();
            if tokens.len() < 3 {
                continue;
            }
            let _ = (uid_s, rest, third);
            let Ok(uid) = tokens[0].parse::<u32>() else {
                continue;
            };
            if uid != euid {
                continue;
            }
            let Ok(pid) = tokens[1].parse::<i32>() else {
                continue;
            };
            let cmd_lower = tokens[2..].join(" ").to_lowercase();

            if cmd_lower.contains("antigravity tools.app/contents/")
                || cmd_lower.contains("antigravity view.app/contents/")
            {
                continue;
            }
            if HELPER_MARKERS.iter().any(|m| cmd_lower.contains(m)) {
                continue;
            }
            if cmd_lower.contains(desktop_marker) && !cmd_lower.contains(ide_marker) {
                desktop_pids.push(pid);
            } else if cmd_lower.contains(ide_marker) {
                ide_pids.push(pid);
            }
        }
        desktop_pids.into_iter().next().or_else(|| ide_pids.into_iter().next())
    }

    #[cfg(not(unix))]
    {
        use sysinfo::{ProcessRefreshKind, RefreshKind, System};
        let sys = System::new_with_specifics(
            RefreshKind::new().with_processes(ProcessRefreshKind::everything()),
        );
        for (pid, proc_) in sys.processes() {
            let name = proc_.name().to_string_lossy().to_lowercase();
            if name.contains("antigravity")
                && !name.contains("view")
                && !name.contains("tools")
                && !name.contains("helper")
            {
                return Some(pid.as_u32() as i32);
            }
        }
        None
    }
}

// MARK: - RehydrateHookService

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RehydrateHookStatus {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_version: Option<String>,
    pub script_installed: bool,
    pub hooks_json_path: String,
}

/// Zero-intrusion one-click installer for Post-Compact Rehydrate Hook
/// (`~/.gemini/config/hooks.json` `PreInvocation`).
pub struct RehydrateHookService;

impl RehydrateHookService {
    pub const HOOK_NAME: &'static str = "cockpit-post-compact-rehydrate";
    pub const LEGACY_HOOK_NAME: &'static str = "post-compact-rehydrate";
    pub const SCRIPT_FILENAME: &'static str = "cockpit_rehydrate_after_compact.py";

    pub fn hooks_config_path(gemini_config_dir: Option<&Path>) -> PathBuf {
        Self::base_dir(gemini_config_dir).join("hooks.json")
    }

    pub fn script_path(gemini_config_dir: Option<&Path>) -> PathBuf {
        Self::base_dir(gemini_config_dir)
            .join("hooks")
            .join(Self::SCRIPT_FILENAME)
    }

    fn base_dir(gemini_config_dir: Option<&Path>) -> PathBuf {
        match gemini_config_dir {
            Some(dir) => dir.to_path_buf(),
            None => dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".gemini")
                .join("config"),
        }
    }

    /// Probe system Python installations for Python 3.10+.
    pub fn detect_python_310_plus() -> Option<(String, String)> {
        let snippet = "import sys; print(sys.executable); print(f'{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}')";

        #[cfg(unix)]
        let candidates: &[(&str, &[&str])] = &[
            ("/usr/bin/env", &["python3", "-c", snippet]),
            ("/opt/homebrew/bin/python3", &["-c", snippet]),
            ("/usr/local/bin/python3", &["-c", snippet]),
            ("/usr/bin/python3", &["-c", snippet]),
        ];

        #[cfg(not(unix))]
        let candidates: &[(&str, &[&str])] = &[
            ("python3", &["-c", snippet]),
            ("python", &["-c", snippet]),
        ];

        for &(cmd, args) in candidates {
            #[cfg(unix)]
            if cmd != "/usr/bin/env" && !is_executable_file(Path::new(cmd)) {
                continue;
            }
            let Some(out) = run_command_capture(cmd, args, Duration::from_secs(3)) else {
                continue;
            };
            let lines: Vec<&str> = out
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if lines.len() < 2 {
                continue;
            }
            if let Some(ver) = parse_semver_tuple(lines[1]) {
                if ver >= (3, 10, 0) {
                    return Some((lines[0].to_string(), lines[1].to_string()));
                }
            }
        }
        None
    }

    /// Inspect current Rehydrate Hook installation & activation status.
    pub fn status(gemini_config_dir: Option<&Path>) -> RehydrateHookStatus {
        let py = Self::detect_python_310_plus();
        let hooks_path = Self::hooks_config_path(gemini_config_dir);
        let script_path = Self::script_path(gemini_config_dir);
        let script_exists = script_path.exists();

        let mut hook_enabled = false;
        if let Ok(bytes) = fs::read(&hooks_path) {
            if let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(Value::Array(pre_inv)) = root.get("PreInvocation") {
                    for item in pre_inv {
                        if let Some(obj) = item.as_object() {
                            if Self::is_rehydrate_hook_entry(obj) {
                                let disabled = obj
                                    .get("disabled")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let explicit_false =
                                    obj.get("enabled").and_then(Value::as_bool) == Some(false);
                                if !disabled && !explicit_false {
                                    hook_enabled = true;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }

        RehydrateHookStatus {
            enabled: hook_enabled && script_exists,
            python_path: py.as_ref().map(|(p, _)| p.clone()),
            python_version: py.map(|(_, v)| v),
            script_installed: script_exists,
            hooks_json_path: hooks_path.to_string_lossy().into_owned(),
        }
    }

    /// Losslessly toggle the Post-Compact Rehydrate Hook in `hooks.json`, preserving all other
    /// top-level sections and `PreInvocation` hook entries.
    pub fn set_enabled(
        enable: bool,
        gemini_config_dir: Option<&Path>,
        bundled_script_path: Option<&Path>,
    ) -> ServiceResult<RehydrateHookStatus> {
        let hooks_path = Self::hooks_config_path(gemini_config_dir);
        let script_path = Self::script_path(gemini_config_dir);

        let mut root: Map<String, Value> = fs::read(&hooks_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        let mut pre_inv: Vec<Value> = root
            .get("PreInvocation")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        pre_inv.retain(|item| {
            item.as_object()
                .map(|obj| !Self::is_rehydrate_hook_entry(obj))
                .unwrap_or(true)
        });

        if enable {
            let Some((py_exe, _)) = Self::detect_python_310_plus() else {
                return Err(ServiceError::coded(
                    "PYTHON_NOT_FOUND",
                    "未检测到 Python 3.10+ 环境",
                ));
            };
            let script_source = Self::load_bundled_script_source(bundled_script_path);
            write_atomic(script_source.as_bytes(), &script_path, 0o700, false)
                .map_err(|e| ServiceError::Message(format!("Failed to write rehydrate script: {e}")))?;

            let py_cmd = if py_exe.contains(' ') {
                format!("\"{py_exe}\"")
            } else {
                py_exe
            };
            let mut entry = Map::new();
            entry.insert("name".to_string(), Value::String(Self::HOOK_NAME.to_string()));
            entry.insert(
                "command".to_string(),
                Value::String(format!("{py_cmd} \"{}\"", script_path.to_string_lossy())),
            );
            entry.insert("timeoutMs".to_string(), Value::Number(7500_u64.into()));
            pre_inv.push(Value::Object(entry));
        }

        root.insert("PreInvocation".to_string(), Value::Array(pre_inv));
        let out_bytes = to_pretty_sorted_json(&Value::Object(root))?;
        write_atomic(&out_bytes, &hooks_path, 0o600, true)
            .map_err(|e| ServiceError::Message(format!("Failed to write hooks.json: {e}")))?;

        Ok(Self::status(gemini_config_dir))
    }

    fn is_rehydrate_hook_entry(obj: &Map<String, Value>) -> bool {
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if name == Self::HOOK_NAME || name == Self::LEGACY_HOOK_NAME {
            return true;
        }
        let cmd = obj.get("command").and_then(Value::as_str).unwrap_or("");
        cmd.contains(Self::SCRIPT_FILENAME)
    }

    fn load_bundled_script_source(bundled_script_path: Option<&Path>) -> String {
        if let Some(path) = bundled_script_path {
            if let Ok(text) = fs::read_to_string(path) {
                if !text.trim().is_empty() {
                    return text;
                }
            }
        }
        BUNDLED_REHYDRATE_SCRIPT.to_string()
    }
}

// MARK: - Helpers

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
        .unwrap_or(false)
}

fn parse_semver_tuple(raw: &str) -> Option<(u32, u32, u32)> {
    let clean = raw.trim().trim_start_matches('v');
    let mut parts = clean.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().unwrap_or("0").parse().ok()?;
    let patch_str = parts.next().unwrap_or("0");
    let patch_digits: String = patch_str
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let patch: u32 = if patch_digits.is_empty() {
        0
    } else {
        patch_digits.parse().ok()?
    };
    Some((major, minor, patch))
}

/// Pipe-deadlock-safe bounded command stdout capture.
fn run_command_capture(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                return None;
            }
        }
    }

    let bytes = reader.join().ok()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::Account;
    use uuid::Uuid;

    fn make_temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("agv-{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_rehydrate_hook_toggle() {
        let tmp_cfg = make_temp_dir("rehyd");
        let hooks_path = tmp_cfg.join("hooks.json");
        fs::write(
            &hooks_path,
            r#"{"PreInvocation":[{"name":"user-custom-hook","command":"/bin/true"}],"OtherSection":{"k":1}}"#,
        )
        .unwrap();

        // Skip toggle-on assertion only if test environment lacks Python 3.10+
        if RehydrateHookService::detect_python_310_plus().is_none() {
            let _ = fs::remove_dir_all(&tmp_cfg);
            return;
        }

        let enabled_status = RehydrateHookService::set_enabled(true, Some(&tmp_cfg), None).unwrap();
        assert!(enabled_status.enabled);
        assert!(enabled_status.script_installed);

        let script_path = RehydrateHookService::script_path(Some(&tmp_cfg));
        assert!(script_path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&script_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        let after_on: Value = serde_json::from_slice(&fs::read(&hooks_path).unwrap()).unwrap();
        let pre_inv = after_on["PreInvocation"].as_array().unwrap();
        assert_eq!(pre_inv.len(), 2);
        assert!(pre_inv
            .iter()
            .any(|v| v.get("name").and_then(Value::as_str) == Some("user-custom-hook")));
        assert_eq!(after_on["OtherSection"]["k"].as_i64(), Some(1));

        let off_status = RehydrateHookService::set_enabled(false, Some(&tmp_cfg), None).unwrap();
        assert!(!off_status.enabled);
        let after_off: Value = serde_json::from_slice(&fs::read(&hooks_path).unwrap()).unwrap();
        let pre_inv_off = after_off["PreInvocation"].as_array().unwrap();
        assert_eq!(pre_inv_off.len(), 1);
        assert_eq!(
            pre_inv_off[0].get("name").and_then(Value::as_str),
            Some("user-custom-hook")
        );
        assert_eq!(after_off["OtherSection"]["k"].as_i64(), Some(1));

        let _ = fs::remove_dir_all(&tmp_cfg);
    }

    #[test]
    fn attribution_sampler_merges_within_45s_splits_on_gap_and_prunes_8d() {
        let root = make_temp_dir("attr-sampler");
        let paths = DataPaths::new(&root, None);
        let store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let acc1 = store
            .upsert_account(Account::new("alice@example.com"), true)
            .unwrap();
        let acc2 = store
            .upsert_account(Account::new("bob@example.com"), true)
            .unwrap();
        store.set_current_account(Some(&acc1.id)).unwrap();

        let sampler = AccountAttributionSampler::new(paths.clone(), Arc::clone(&store));
        let base_ms: i64 = 1_790_000_000_000;

        // Tick 1 at t=0
        sampler.sample_once_at(false, Some(1001), base_ms);
        // Tick 2 at t=30s (<= 45s gap) -> merges into same span
        sampler.sample_once_at(false, Some(1001), base_ms + 30_000);
        assert_eq!(sampler.current_spans().len(), 1);
        assert_eq!(sampler.current_spans()[0].start_ms, base_ms);
        assert_eq!(sampler.current_spans()[0].end_ms, base_ms + 30_000);

        // Tick 3 at t=90s (> 45s gap from 30s) -> starts new span
        sampler.sample_once_at(false, Some(1001), base_ms + 90_000);
        assert_eq!(sampler.current_spans().len(), 2);

        // Switch account -> force cut, then sample acc2
        sampler.sample_once_at(true, Some(1001), base_ms + 95_000);
        store.set_current_account(Some(&acc2.id)).unwrap();
        sampler.sample_once_at(false, Some(1001), base_ms + 100_000);
        assert_eq!(sampler.current_spans().len(), 3);
        assert_eq!(sampler.current_spans()[2].account_id, acc2.id);

        // Verify 0o600 persistence
        let file = sampler.file_path();
        assert!(file.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Advance > 8 days -> old spans pruned
        let after_9d = base_ms + 9 * 24 * 3600 * 1000;
        sampler.sample_once_at(false, Some(1001), after_9d);
        assert_eq!(sampler.current_spans().len(), 1);
        assert_eq!(sampler.current_spans()[0].start_ms, after_9d);

        let _ = fs::remove_dir_all(&root);
    }
}
