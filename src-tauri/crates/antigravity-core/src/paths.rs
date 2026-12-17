use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};

/// Custom data root preference stored in `~/.antigravity_view-data-root.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct DataRootPreference {
    pub data_dir: String,
    #[serde(default = "current_unix_timestamp")]
    pub updated_at: i64,
}

impl DataRootPreference {
    pub fn new(data_dir: impl Into<String>) -> Self {
        Self {
            data_dir: data_dir.into(),
            updated_at: current_unix_timestamp(),
        }
    }
}

fn current_unix_timestamp() -> i64 {
    Utc::now().timestamp()
}

/// Resolves and provides all filesystem locations used by Antigravity View.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DataPaths {
    pub root_dir: PathBuf,
    pub backup_dir: PathBuf,
}

impl DataPaths {
    pub fn new(root_dir: impl Into<PathBuf>, backup_dir: Option<PathBuf>) -> Self {
        let root_dir = clean_path(root_dir.into());
        let backup_dir = match backup_dir {
            Some(dir) => clean_path(dir),
            None => root_dir.join("backups"),
        };
        Self {
            root_dir,
            backup_dir,
        }
    }

    /// Resolve active data root using current process environment:
    /// 1. `ANTIGRAVITY_VIEW_TEST_DATA_DIR` / `ANTIGRAVITY_VIEW_DATA_DIR`
    /// 2. `~/.antigravity_view-data-root.json`
    /// 3. `~/.antigravity_view`
    pub fn resolve() -> Self {
        let env: HashMap<String, String> = std::env::vars().collect();
        Self::resolve_with_env(&env, dirs::home_dir())
    }

    /// Deterministic resolver accepting an explicit environment map and optional home directory.
    pub fn resolve_with_env(
        environment: &HashMap<String, String>,
        home_override: Option<PathBuf>,
    ) -> Self {
        let home = home_override
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));

        for key in ["ANTIGRAVITY_VIEW_TEST_DATA_DIR", "ANTIGRAVITY_VIEW_DATA_DIR"] {
            if let Some(raw) = environment.get(key) {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    return Self::new(expand_tilde_with_home(trimmed, &home), None);
                }
            }
        }

        let pref_path = home.join(".antigravity_view-data-root.json");
        if let Ok(bytes) = fs::read(&pref_path) {
            if let Ok(pref) = serde_json::from_slice::<DataRootPreference>(&bytes) {
                let trimmed = pref.data_dir.trim();
                if !trimmed.is_empty() {
                    return Self::new(expand_tilde_with_home(trimmed, &home), None);
                }
            }
        }

        Self::new(home.join(".antigravity_view"), None)
    }

    /// Read-only locator for an existing Cockpit Tools data directory
    /// (`~/.cockpit_tools` or legacy `~/.antigravity_cockpit`).
    pub fn resolve_cockpit_tools_read_only() -> Option<PathBuf> {
        let env: HashMap<String, String> = std::env::vars().collect();
        Self::resolve_cockpit_tools_read_only_with_env(&env, dirs::home_dir())
    }

    pub fn resolve_cockpit_tools_read_only_with_env(
        environment: &HashMap<String, String>,
        home_override: Option<PathBuf>,
    ) -> Option<PathBuf> {
        let home = home_override.or_else(dirs::home_dir)?;

        if let Some(raw) = environment.get("COCKPIT_TOOLS_DATA_DIR") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let candidate = expand_tilde_with_home(trimmed, &home);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }

        let pref_path = home.join(".cockpit_tools-data-root.json");
        if let Ok(bytes) = fs::read(&pref_path) {
            if let Ok(serde_json::Value::Object(map)) =
                serde_json::from_slice::<serde_json::Value>(&bytes)
            {
                let dir_val = map
                    .get("data_dir")
                    .or_else(|| map.get("dataDir"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(dir) = dir_val {
                    let candidate = expand_tilde_with_home(dir, &home);
                    if candidate.exists() {
                        return Some(candidate);
                    }
                }
            }
        }

        for candidate_name in [".cockpit_tools", ".antigravity_cockpit"] {
            let candidate = home.join(candidate_name);
            if candidate.exists() {
                return Some(candidate);
            }
        }

        None
    }

    pub fn resolve_legacy_antigravity_tools_dir() -> Option<PathBuf> {
        let candidate = dirs::home_dir()?.join(".antigravity_tools");
        candidate.exists().then_some(candidate)
    }

    pub fn save_custom_data_root(new_root: &Path) -> CoreResult<()> {
        let home = dirs::home_dir()
            .ok_or_else(|| CoreError::InvalidPath("Unable to resolve user home directory".into()))?;
        let pref_path = home.join(".antigravity_view-data-root.json");
        let standardized = clean_path(new_root.to_path_buf());
        let pref = DataRootPreference::new(standardized.to_string_lossy().into_owned());
        let data = to_pretty_sorted_json(&pref)?;
        write_atomic_private(&pref_path, &data)
    }

    pub fn ensure_directories_exist(&self) -> CoreResult<()> {
        let dirs_to_create = [
            self.root_dir.clone(),
            self.accounts_dir(),
            self.recycle_bin_dir(),
            self.batch_delete_jobs_dir(),
            self.cli_quota_installations_dir(),
            self.oauth_pending_dir(),
            self.instances_dir(),
            self.desktop_instances_dir(),
            self.ide_instances_dir(),
            self.mfa_checkpoints_dir(),
            self.logs_dir(),
            self.backup_dir.clone(),
            self.token_usage_cache_dir(),
        ];

        for dir in &dirs_to_create {
            if !dir.exists() {
                create_dir_0700(dir)?;
            }
        }
        Ok(())
    }

    // Core files
    pub fn master_key_file(&self) -> PathBuf {
        self.root_dir.join("secure-account-storage.key")
    }

    pub fn master_key_lock_file(&self) -> PathBuf {
        self.root_dir.join("secure-account-storage.key.lock")
    }

    pub fn legacy_token_key_file(&self) -> PathBuf {
        self.root_dir.join("account-token.key")
    }

    pub fn accounts_dir(&self) -> PathBuf {
        self.root_dir.join("accounts")
    }

    pub fn accounts_sqlite(&self) -> PathBuf {
        self.root_dir.join("antigravity_accounts.sqlite")
    }

    pub fn account_index_lock(&self) -> PathBuf {
        self.root_dir.join("antigravity_account_index.lock")
    }

    pub fn current_account_file(&self) -> PathBuf {
        self.root_dir.join("current_account.json")
    }

    pub fn switch_history_file(&self) -> PathBuf {
        self.root_dir.join("antigravity_switch_history.json")
    }

    pub fn recycle_bin_dir(&self) -> PathBuf {
        self.root_dir.join("antigravity_account_recycle_bin")
    }

    pub fn batch_delete_jobs_dir(&self) -> PathBuf {
        self.root_dir.join("antigravity_batch_delete_jobs")
    }

    pub fn account_groups_sqlite(&self) -> PathBuf {
        self.root_dir.join("account_groups.sqlite")
    }

    pub fn group_settings_file(&self) -> PathBuf {
        self.root_dir.join("group_settings.json")
    }

    pub fn instance_registry_sqlite(&self) -> PathBuf {
        self.root_dir.join("instance_registry.sqlite")
    }

    pub fn instance_registry_lock(&self) -> PathBuf {
        self.root_dir.join("instance_registry.lock")
    }

    pub fn instances_dir(&self) -> PathBuf {
        self.root_dir.join("instances")
    }

    pub fn desktop_instances_dir(&self) -> PathBuf {
        self.instances_dir().join("antigravity-legacy")
    }

    pub fn ide_instances_dir(&self) -> PathBuf {
        self.instances_dir().join("antigravity")
    }

    pub fn mfa_vault_sqlite(&self) -> PathBuf {
        self.root_dir.join("mfa_vault.sqlite")
    }

    pub fn mfa_checkpoints_dir(&self) -> PathBuf {
        self.root_dir.join("mfa_checkpoints")
    }

    pub fn quota_history_sqlite(&self) -> PathBuf {
        self.root_dir.join("platform-quota-history-v1.sqlite")
    }

    pub fn wakeup_rules_file(&self) -> PathBuf {
        self.root_dir.join("wakeup_tasks.rules.json")
    }

    pub fn wakeup_state_sqlite(&self) -> PathBuf {
        self.root_dir.join("antigravity_wakeup_state.sqlite")
    }

    pub fn wakeup_history_file(&self) -> PathBuf {
        self.root_dir.join("antigravity_wakeup_history.json")
    }

    pub fn wakeup_verification_file(&self) -> PathBuf {
        self.root_dir.join("wakeup_verification_state.json")
    }

    pub fn proxy_routes_file(&self) -> PathBuf {
        self.root_dir.join("antigravity-proxy-routes.json")
    }

    pub fn proxy_routes_lock(&self) -> PathBuf {
        self.root_dir.join("antigravity-proxy-routes.lock")
    }

    pub fn proxy_catalog_file(&self) -> PathBuf {
        self.root_dir.join("proxy-catalog.json")
    }

    pub fn proxy_ports_file(&self) -> PathBuf {
        self.root_dir.join("codex-proxy-desktop-ports.json")
    }

    pub fn unified_proxy_file(&self) -> PathBuf {
        self.root_dir.join("codex-unified-proxy.json")
    }

    pub fn mihomo_binary_file(&self) -> PathBuf {
        self.root_dir.join("bin").join("mihomo")
    }

    pub fn cli_quota_installations_dir(&self) -> PathBuf {
        self.root_dir.join("antigravity_cli_quota_installations")
    }

    pub fn oauth_pending_dir(&self) -> PathBuf {
        self.root_dir.join("oauth_pending")
    }

    pub fn token_usage_cache_dir(&self) -> PathBuf {
        self.root_dir.join("antigravity_token_usage")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root_dir.join("logs")
    }

    pub fn config_file(&self) -> PathBuf {
        self.root_dir.join("config.json")
    }

    pub fn updater_state_file(&self) -> PathBuf {
        self.root_dir.join("updater_state.json")
    }

    /// Private temporary directory for staged updater downloads and fallback installers.
    pub fn updater_temp_dir() -> PathBuf {
        Self::darwin_user_temp_directory().join("antigravity-view-updater")
    }

    pub fn server_status_file(&self) -> PathBuf {
        self.root_dir.join("server.json")
    }

    pub fn speed_test_history_file(&self) -> PathBuf {
        self.root_dir.join("gemini_speedtest_history.json")
    }

    pub fn t3_code_bindings_file(&self) -> PathBuf {
        self.root_dir.join("t3code_cockpit_bindings.json")
    }

    pub fn orca_bindings_file(&self) -> PathBuf {
        self.root_dir.join("orca_cockpit_bindings.json")
    }

    pub fn account_file(&self, id: &str) -> PathBuf {
        self.accounts_dir().join(format!("{id}.json"))
    }

    pub fn account_backup_file(&self, id: &str) -> PathBuf {
        self.accounts_dir().join(format!("{id}.json.bak"))
    }

    pub fn account_lock_file(&self, id: &str) -> PathBuf {
        self.accounts_dir().join(format!("{id}.json.lock"))
    }

    /// macOS user-private temp dir via `confstr(_CS_DARWIN_USER_TEMP_DIR)` with fallback to `std::env::temp_dir()`.
    pub fn darwin_user_temp_directory() -> PathBuf {
        #[cfg(target_os = "macos")]
        {
            // SAFETY: Calling POSIX `confstr` with NULL buffer queries required length,
            // followed by filling a heap buffer of that exact length.
            let len = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, std::ptr::null_mut(), 0) };
            if len > 0 {
                let mut buf = vec![0u8; len];
                let written = unsafe {
                    libc::confstr(
                        libc::_CS_DARWIN_USER_TEMP_DIR,
                        buf.as_mut_ptr().cast::<libc::c_char>(),
                        len,
                    )
                };
                if written == len {
                    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                    if let Ok(path_str) = std::str::from_utf8(&buf[..end]) {
                        if !path_str.is_empty() {
                            return PathBuf::from(path_str);
                        }
                    }
                }
            }
        }
        std::env::temp_dir()
    }
}

/// Expand leading `~` or `~/` using the current user's home directory.
pub fn expand_tilde(raw: &str) -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    expand_tilde_with_home(raw, &home)
}

fn expand_tilde_with_home(raw: &str, home: &Path) -> PathBuf {
    if raw == "~" {
        return clean_path(home.to_path_buf());
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return clean_path(home.join(rest));
    }
    clean_path(PathBuf::from(raw))
}

/// Lexically normalize `.` and `..` components without touching the filesystem.
fn clean_path(path: PathBuf) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn create_dir_0700(dir: &Path) -> CoreResult<()> {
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

fn write_atomic_private(dest: &Path, data: &[u8]) -> CoreResult<()> {
    if let Ok(meta) = fs::symlink_metadata(dest) {
        if meta.file_type().is_symlink() {
            return Err(CoreError::SymlinkRejected(dest.display().to_string()));
        }
    }

    let parent = dest
        .parent()
        .ok_or_else(|| CoreError::InvalidPath(dest.display().to_string()))?;
    if !parent.exists() {
        create_dir_0700(parent)?;
    }

    let base_name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let short_uuid = &Uuid::new_v4().simple().to_string()[..8];
    let tmp_path = parent.join(format!(".{base_name}.tmp-{}-{short_uuid}", std::process::id()));

    let mut open_opts = OpenOptions::new();
    open_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }

    let mut file = open_opts.open(&tmp_path)?;
    if let Err(err) = file
        .write_all(data)
        .and_then(|_| file.sync_all())
    {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    drop(file);

    if let Err(err) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

/// Encode a serializable value as pretty-printed JSON with recursively sorted object keys.
pub fn to_pretty_sorted_json<T: Serialize>(value: &T) -> CoreResult<Vec<u8>> {
    let val = serde_json::to_value(value)?;
    Ok(serde_json::to_vec_pretty(&val)?)
}

/// Encode a serializable value as compact JSON with recursively sorted object keys.
pub fn to_compact_sorted_json<T: Serialize>(value: &T) -> CoreResult<Vec<u8>> {
    let val = serde_json::to_value(value)?;
    Ok(serde_json::to_vec(&val)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_prefers_test_env_then_data_env_then_pref_then_default() {
        let tmp_home = std::env::temp_dir().join(format!("agy-paths-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp_home).expect("create temp home");

        // 4. Default
        let env = HashMap::new();
        let p = DataPaths::resolve_with_env(&env, Some(tmp_home.clone()));
        assert_eq!(p.root_dir, clean_path(tmp_home.join(".antigravity_view")));

        // 3. Preference JSON
        let custom_pref = tmp_home.join("custom_pref_root");
        let pref = DataRootPreference {
            data_dir: custom_pref.to_string_lossy().into_owned(),
            updated_at: 1_700_000_000,
        };
        let pref_json = serde_json::to_string(&pref).expect("serialize pref");
        assert!(pref_json.contains("\"data_dir\""));
        assert!(pref_json.contains("\"updated_at\""));
        fs::write(tmp_home.join(".antigravity_view-data-root.json"), pref_json)
            .expect("write pref");
        let p = DataPaths::resolve_with_env(&env, Some(tmp_home.clone()));
        assert_eq!(p.root_dir, clean_path(custom_pref));

        // 2. ANTIGRAVITY_VIEW_DATA_DIR
        let mut env2 = HashMap::new();
        env2.insert("ANTIGRAVITY_VIEW_DATA_DIR".to_string(), "~/env_data".to_string());
        let p = DataPaths::resolve_with_env(&env2, Some(tmp_home.clone()));
        assert_eq!(p.root_dir, clean_path(tmp_home.join("env_data")));

        // 1. ANTIGRAVITY_VIEW_TEST_DATA_DIR overrides DATA_DIR
        env2.insert(
            "ANTIGRAVITY_VIEW_TEST_DATA_DIR".to_string(),
            "~/test_data".to_string(),
        );
        let p = DataPaths::resolve_with_env(&env2, Some(tmp_home.clone()));
        assert_eq!(p.root_dir, clean_path(tmp_home.join("test_data")));

        let _ = fs::remove_dir_all(&tmp_home);
    }

    #[test]
    fn ensure_directories_exist_creates_all_dirs_with_0700() {
        let root = std::env::temp_dir().join(format!("agy-ensure-dirs-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        paths.ensure_directories_exist().expect("ensure dirs");

        assert!(paths.accounts_dir().is_dir());
        assert!(paths.recycle_bin_dir().is_dir());
        assert!(paths.mfa_checkpoints_dir().is_dir());
        assert!(paths.desktop_instances_dir().is_dir());
        assert!(paths.ide_instances_dir().is_dir());
        assert!(paths.token_usage_cache_dir().is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&paths.root_dir)
                .expect("meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn darwin_user_temp_directory_is_non_empty() {
        let dir = DataPaths::darwin_user_temp_directory();
        assert!(!dir.as_os_str().is_empty());
    }
}
