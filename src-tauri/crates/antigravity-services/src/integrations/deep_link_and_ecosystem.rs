use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use antigravity_core::crypto::ensure_not_symlink;
use antigravity_core::crypto::{
    sha256_hex, to_compact_sorted_json, to_pretty_sorted_json, write_atomic,
    SecureAccountCrypto,
};
use antigravity_core::models::{AntigravityLaunchClient, LaunchProxy, TokenData};
use antigravity_core::storage::AccountStore;
use antigravity_core::{CoreError, DataPaths};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use url::Url;
#[cfg(any(unix, test))]
use uuid::Uuid;

use crate::auth::GoogleOAuthService;
use crate::client::{
    AgyCliLauncher, ClientDetector, MacOSProcessController, SharedCredentialPayload,
};
use crate::error::ServiceResult;
use crate::proxy::ProxyManagementService;

// MARK: - Deep Link Router (`antigravity-view://` + compatible `cockpit-tools://` / `cockpittools://`)

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalImportDeepLink {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_url: Option<String>,
    pub auto_submit: bool,
    pub auto_activate: bool,
}

pub struct DeepLinkRouter;

impl DeepLinkRouter {
    const ALLOWED_SCHEMES: &'static [&'static str] =
        &["antigravity-view", "cockpit-tools", "cockpittools"];
    const ALLOWED_ACTIONS: &'static [&'static str] =
        &["import", "provider-import", "account-import"];
    const TRUTHY_VALUES: &'static [&'static str] = &["1", "true", "yes", "on"];

    /// Parse an external import deep link URL.
    ///
    /// - Schemes: `antigravity-view://`, `cockpit-tools://`, `cockpittools://`
    /// - Actions: `import`, `provider-import`, `account-import`
    /// - Parameter keys normalize `-` -> `_` (case-insensitive)
    /// - Enforces strict XOR between inline `token`/`payload` and remote `import_url`
    pub fn parse(url_string: &str) -> Option<ExternalImportDeepLink> {
        let trimmed = url_string.trim();
        let parsed = Url::parse(trimmed).ok()?;

        let scheme = parsed.scheme().to_ascii_lowercase();
        if !Self::ALLOWED_SCHEMES.contains(&scheme.as_str()) {
            return None;
        }

        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        let path = parsed.path().trim_matches('/').to_ascii_lowercase();
        let action = if host.is_empty() { path } else { host };
        if !Self::ALLOWED_ACTIONS.contains(&action.as_str()) {
            return None;
        }

        let mut params: HashMap<String, String> = HashMap::new();
        if let Some(raw_query) = parsed.query() {
            for (k, v) in parse_rfc3986_query_items(raw_query) {
                let normalized_key = k.to_ascii_lowercase().replace('-', "_");
                params.insert(normalized_key, v);
            }
        }

        let provider = ["provider", "provider_id", "platform", "target", "page"]
            .into_iter()
            .find_map(|k| params.get(k).cloned())
            .unwrap_or_else(|| "antigravity".to_string());

        let payload = ["token", "import_token", "payload", "import_payload"]
            .into_iter()
            .find_map(|k| params.get(k).cloned());

        let import_url = params.get("import_url").cloned();

        // Mutually exclusive payload vs import_url (strict XOR)
        if payload.is_some() == import_url.is_some() {
            return None;
        }

        let auto_submit_raw = params
            .get("auto_import")
            .or_else(|| params.get("auto_submit"))
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let auto_activate_raw = params
            .get("activate")
            .or_else(|| params.get("auto_activate"))
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let auto_submit = Self::TRUTHY_VALUES.contains(&auto_submit_raw.as_str());
        let auto_activate = Self::TRUTHY_VALUES.contains(&auto_activate_raw.as_str());

        Some(ExternalImportDeepLink {
            provider,
            payload,
            import_url,
            auto_submit,
            auto_activate,
        })
    }
}

/// Parse URL query items following RFC 3986 percent-decoding (matching Swift `URLComponents.queryItems`):
/// preserves literal `+` characters (important for base64/tokens) and skips items without `=`.
pub(crate) fn parse_rfc3986_query_items(raw_query: &str) -> Vec<(String, String)> {
    let mut items = Vec::new();
    for segment in raw_query.split('&') {
        if segment.is_empty() {
            continue;
        }
        let Some((raw_k, raw_v)) = segment.split_once('=') else {
            continue;
        };
        let key = percent_decode_rfc3986(raw_k);
        let value = percent_decode_rfc3986(raw_v);
        items.push((key, value));
    }
    items
}

fn percent_decode_rfc3986(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// MARK: - T3 Code macOS Integrator

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3CodeInstanceSummary {
    pub id: String,
    pub name: String,
    pub state_dir: String,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3CodeProviderBindingView {
    pub instance_id: String,
    pub driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_email: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3CodeBindResult {
    pub live_updated: bool,
    pub running: bool,
}

pub struct T3CodeIntegrator {
    paths: DataPaths,
    crypto: SecureAccountCrypto,
    account_store: Arc<AccountStore>,
    proxy_service: Arc<ProxyManagementService>,
    state_dir_override: Option<PathBuf>,
}

impl std::fmt::Debug for T3CodeIntegrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("T3CodeIntegrator")
            .field("root_dir", &self.paths.root_dir)
            .field("state_dir_override", &self.state_dir_override)
            .finish()
    }
}

impl T3CodeIntegrator {
    pub const DEFAULT_PROVIDER_INSTANCE_ID: &'static str = "antigravity-default";

    pub fn new(
        paths: DataPaths,
        crypto: SecureAccountCrypto,
        account_store: Arc<AccountStore>,
        proxy_service: Arc<ProxyManagementService>,
    ) -> Self {
        Self {
            paths,
            crypto,
            account_store,
            proxy_service,
            state_dir_override: None,
        }
    }

    pub fn with_state_dir_override(mut self, dir: impl Into<PathBuf>) -> Self {
        self.state_dir_override = Some(dir.into());
        self
    }

    pub fn crypto(&self) -> &SecureAccountCrypto {
        &self.crypto
    }

    pub fn default_state_dir(&self) -> PathBuf {
        if let Some(override_dir) = &self.state_dir_override {
            return override_dir.clone();
        }
        if let Ok(custom) = std::env::var("T3CODE_HOME") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("userdata");
            }
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".t3/userdata")
    }

    pub fn list_instances(&self) -> Vec<T3CodeInstanceSummary> {
        let state = self.default_state_dir();
        let exists = state.exists() || Path::new("/Applications/T3 Code (Beta).app").exists();
        if !exists {
            return Vec::new();
        }
        let ps = MacOSProcessController::run_capture("/bin/ps", &["-axww", "-o", "command="], None)
            .unwrap_or_default();
        let running = ps.to_lowercase().contains("t3 code");
        vec![T3CodeInstanceSummary {
            id: "default".to_string(),
            name: "T3 Code (默认实例)".to_string(),
            state_dir: state.to_string_lossy().into_owned(),
            running,
        }]
    }

    pub fn list_providers(&self) -> Vec<T3CodeProviderBindingView> {
        let bindings = self.load_bindings();
        let accounts = self.account_store.list_accounts(false).unwrap_or_default();
        let email_by_id: HashMap<String, String> =
            accounts.into_iter().map(|a| (a.id, a.email)).collect();
        if bindings.is_empty() {
            return vec![T3CodeProviderBindingView {
                instance_id: Self::DEFAULT_PROVIDER_INSTANCE_ID.to_string(),
                driver: "antigravity".to_string(),
                bound_account_id: None,
                bound_email: None,
            }];
        }
        bindings
            .into_iter()
            .map(|(pid, acc_id)| {
                let bound_email = email_by_id.get(&acc_id).cloned();
                T3CodeProviderBindingView {
                    instance_id: pid,
                    driver: "antigravity".to_string(),
                    bound_account_id: Some(acc_id),
                    bound_email,
                }
            })
            .collect()
    }

    /// Bind an Antigravity account to T3 Code:
    /// 1. Write isolated ACP credentials under `<stateDir>/providers/antigravity/<sha256(providerId)>/antigravity-acp/`
    /// 2. Patch `<stateDir>/settings.json` with `authMethod = "oauth-personal"`, `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`,
    ///    and non-credential loopback HTTP CONNECT proxy env.
    pub async fn bind_account(
        &self,
        account_id: &str,
        provider_instance_id: Option<&str>,
    ) -> ServiceResult<T3CodeBindResult> {
        let provider_id = provider_instance_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(Self::DEFAULT_PROVIDER_INSTANCE_ID);

        let account = self.account_store.load_account(account_id)?;
        let state_dir = self.default_state_dir();
        let hashed = sha256_hex(provider_id.as_bytes());
        let acp_dir = state_dir
            .join("providers/antigravity")
            .join(hashed)
            .join("antigravity-acp");

        write_isolated_acp_credentials(&acp_dir, &account.token, &account.email)?;

        // Project non-credential HTTP CONNECT loopback proxy environment
        let launch_proxy = self.proxy_service.resolve_launch_proxy(account_id).await.ok();
        let mut env_entries: Vec<Value> = vec![json!({
            "name": "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
            "value": "1"
        })];
        match launch_proxy {
            Some(LaunchProxy::Direct) => {
                for k in [
                    "http_proxy",
                    "https_proxy",
                    "HTTP_PROXY",
                    "HTTPS_PROXY",
                    "all_proxy",
                    "ALL_PROXY",
                ] {
                    env_entries.push(json!({ "name": k, "value": "" }));
                }
                env_entries.push(json!({ "name": "NO_PROXY", "value": "*" }));
                env_entries.push(json!({ "name": "no_proxy", "value": "*" }));
            }
            Some(LaunchProxy::Entry { port }) => {
                let http_url = format!("http://127.0.0.1:{port}");
                for k in [
                    "http_proxy",
                    "https_proxy",
                    "HTTP_PROXY",
                    "HTTPS_PROXY",
                    "all_proxy",
                    "ALL_PROXY",
                ] {
                    env_entries.push(json!({ "name": k, "value": http_url }));
                }
                env_entries.push(json!({ "name": "NO_PROXY", "value": "localhost,127.0.0.1,::1" }));
                env_entries.push(json!({ "name": "no_proxy", "value": "localhost,127.0.0.1,::1" }));
            }
            _ => {
                // Never write credentialed legacy URL into T3 settings.json
            }
        }

        // Atomically patch <stateDir>/settings.json
        let settings_path = state_dir.join("settings.json");
        let mut settings_root: Map<String, Value> = fs::read(&settings_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();

        let mut instances = settings_root
            .get("providerInstances")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut inst = instances
            .get(provider_id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut cfg = inst
            .get("config")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        cfg.insert(
            "authMethod".to_string(),
            Value::String("oauth-personal".to_string()),
        );
        inst.insert("config".to_string(), Value::Object(cfg));
        inst.insert("environment".to_string(), Value::Array(env_entries));
        instances.insert(provider_id.to_string(), Value::Object(inst));
        settings_root.insert("providerInstances".to_string(), Value::Object(instances));

        let out_data =
            to_pretty_sorted_json(&Value::Object(settings_root)).map_err(CoreError::from)?;
        write_atomic(&out_data, &settings_path, 0o600, true).map_err(CoreError::from)?;

        let mut bindings = self.load_bindings();
        bindings.insert(provider_id.to_string(), account_id.to_string());
        self.save_bindings(&bindings);

        let running = self.list_instances().first().map(|i| i.running).unwrap_or(false);
        Ok(T3CodeBindResult {
            live_updated: false,
            running,
        })
    }

    fn load_bindings(&self) -> BTreeMap<String, String> {
        fs::read(self.paths.t3_code_bindings_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, String>>(&bytes).ok())
            .unwrap_or_default()
    }

    fn save_bindings(&self, dict: &BTreeMap<String, String>) {
        if let Ok(data) = to_pretty_sorted_json(dict) {
            let _ = write_atomic(&data, &self.paths.t3_code_bindings_file(), 0o600, false);
        }
    }
}

// MARK: - Orca macOS Integrator

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrcaStatusSummary {
    pub installed: bool,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_email: Option<String>,
}

pub struct OrcaIntegrator {
    paths: DataPaths,
    account_store: Arc<AccountStore>,
    proxy_service: Arc<ProxyManagementService>,
    user_data_dir_override: Option<PathBuf>,
}

impl std::fmt::Debug for OrcaIntegrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrcaIntegrator")
            .field("root_dir", &self.paths.root_dir)
            .field("user_data_dir_override", &self.user_data_dir_override)
            .finish()
    }
}

impl OrcaIntegrator {
    pub const DEFAULT_BINDING_ID: &'static str = "antigravity-view-default";

    pub fn new(
        paths: DataPaths,
        account_store: Arc<AccountStore>,
        proxy_service: Arc<ProxyManagementService>,
    ) -> Self {
        Self {
            paths,
            account_store,
            proxy_service,
            user_data_dir_override: None,
        }
    }

    pub fn with_user_data_dir_override(mut self, dir: impl Into<PathBuf>) -> Self {
        self.user_data_dir_override = Some(dir.into());
        self
    }

    pub fn user_data_dir(&self) -> PathBuf {
        if let Some(override_dir) = &self.user_data_dir_override {
            return override_dir.clone();
        }
        if let Ok(env) = std::env::var("ORCA_USER_DATA_PATH") {
            let trimmed = env.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let app_support = home.join("Library/Application Support");
        let lower = app_support.join("orca");
        if lower.exists() {
            return lower;
        }
        app_support.join("Orca")
    }

    pub fn status(&self) -> OrcaStatusSummary {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let installed =
            Path::new("/Applications/Orca.app").exists() || home.join("Applications/Orca.app").exists();
        let running = self.read_runtime_descriptor().is_some();
        let bound_account_id = self.load_bound_account_id();
        let bound_email = bound_account_id
            .as_deref()
            .and_then(|id| self.account_store.load_account(id).ok())
            .map(|a| a.email);
        OrcaStatusSummary {
            installed,
            running,
            bound_account_id,
            bound_email,
        }
    }

    /// Bind an Antigravity account to Orca by staging an isolated ACP profile + `run-agy` wrapper script with proxy env,
    /// then syncing via Orca's local Unix Socket JSONL RPC (or patching `orca-data.json` offline).
    pub async fn bind_account(&self, account_id: &str) -> ServiceResult<bool> {
        let account = self.account_store.load_account(account_id)?;
        let user_data = self.user_data_dir();
        let binding_root = user_data
            .join("cockpit-providers")
            .join("antigravity")
            .join(Self::DEFAULT_BINDING_ID);
        let acp_dir = binding_root.join("profile").join("antigravity-acp");

        write_isolated_acp_credentials(&acp_dir, &account.token, &account.email)?;

        // Build `run-agy` isolated wrapper with proxy env
        let agy_bin =
            ClientDetector::resolve_agy_executable_path(None).unwrap_or_else(|| "agy".to_string());
        let proxy_inj = self
            .proxy_service
            .build_launch_injection(account_id, AntigravityLaunchClient::Cli)
            .await;

        let mut proxy_exports = String::new();
        for (k, v) in &proxy_inj.env {
            proxy_exports.push_str(&format!(
                "export {}={}\n",
                k,
                AgyCliLauncher::shell_single_quote(v)
            ));
        }

        let quoted_agy = AgyCliLauncher::shell_single_quote(&agy_bin);
        let wrapper_script = format!(
            "#!/bin/sh\n\
DIR=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\n\
export AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1\n\
unset GEMINI_API_KEY GOOGLE_API_KEY GOOGLE_APPLICATION_CREDENTIALS GOOGLE_CLOUD_PROJECT GOOGLE_CLOUD_QUOTA_PROJECT AGY_ACP_CCPA_PROJECT\n\
{proxy_exports}\n\
if [ \"$1\" = \"acp\" ]; then\n\
  shift\n\
  exec {quoted_agy} acp --gemini-dir \"$DIR/profile\" --app-data-dir antigravity-acp \"$@\"\n\
fi\n\
exec {quoted_agy} \"$@\""
        );

        let wrapper_path = binding_root.join("run-agy");
        write_atomic(wrapper_script.as_bytes(), &wrapper_path, 0o700, false)
            .map_err(CoreError::from)?;
        let wrapper_path_str = wrapper_path.to_string_lossy().into_owned();

        // Sync via Unix Socket RPC if Orca is running
        let mut applied_live = false;
        if let Some((socket_path, auth_token)) = self.read_runtime_descriptor() {
            applied_live = send_unix_socket_rpc(
                &socket_path,
                &auth_token,
                "settings.mutateAgentLaunch",
                json!({
                    "agent": "antigravity",
                    "command": wrapper_path_str
                }),
            )
            .await;
        }

        if !applied_live {
            // Offline fallback patch to orca-data.json
            let legacy_json = user_data.join("orca-data.json");
            if legacy_json.exists() {
                if let Ok(bytes) = fs::read(&legacy_json) {
                    if let Ok(Value::Object(mut root)) = serde_json::from_slice::<Value>(&bytes) {
                        let mut settings = root
                            .get("settings")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        let mut overrides = settings
                            .get("agentCmdOverrides")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        overrides.insert(
                            "antigravity".to_string(),
                            Value::String(wrapper_path_str.clone()),
                        );
                        settings.insert("agentCmdOverrides".to_string(), Value::Object(overrides));
                        root.insert("settings".to_string(), Value::Object(settings));
                        if let Ok(out) = serde_json::to_vec_pretty(&Value::Object(root)) {
                            let _ = write_atomic(&out, &legacy_json, 0o600, true);
                        }
                    }
                }
            }
        }

        if let Ok(binding_bytes) = serde_json::to_vec(&json!({ "account_id": account_id })) {
            let _ = write_atomic(&binding_bytes, &self.paths.orca_bindings_file(), 0o600, false);
        }

        Ok(applied_live)
    }

    fn load_bound_account_id(&self) -> Option<String> {
        let bytes = fs::read(self.paths.orca_bindings_file()).ok()?;
        let val: Value = serde_json::from_slice(&bytes).ok()?;
        val.get("account_id")
            .and_then(Value::as_str)
            .map(ToString::to_string)
    }

    fn read_runtime_descriptor(&self) -> Option<(String, String)> {
        let rt_path = self.user_data_dir().join("orca-runtime.json");
        let bytes = fs::read(&rt_path).ok()?;
        let obj = serde_json::from_slice::<Value>(&bytes).ok()?;
        let token = obj.get("authToken").and_then(Value::as_str)?.to_string();
        let transports = obj.get("transports").and_then(Value::as_array)?;
        let unix = transports
            .iter()
            .find(|t| t.get("kind").and_then(Value::as_str) == Some("unix"))?;
        let endpoint = unix.get("endpoint").and_then(Value::as_str)?.to_string();
        Some((endpoint, token))
    }
}

// MARK: - Shared Helpers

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

fn write_isolated_acp_credentials(
    acp_dir: &Path,
    token: &TokenData,
    email: &str,
) -> ServiceResult<()> {
    create_dir_0700(acp_dir)?;

    write_atomic(
        br#"{"auth":{"type":"oauth-personal"}}"#,
        &acp_dir.join("settings.json"),
        0o600,
        false,
    )
    .map_err(CoreError::from)?;

    let mut acp_tok = Map::new();
    acp_tok.insert(
        "client_id".to_string(),
        Value::String(GoogleOAuthService::CLIENT_ID.to_string()),
    );
    acp_tok.insert(
        "client_secret".to_string(),
        Value::String(GoogleOAuthService::CLIENT_SECRET.to_string()),
    );
    acp_tok.insert(
        "refresh_token".to_string(),
        Value::String(token.refresh_token.clone()),
    );
    if let Some(pid) = TokenData::sanitize_project_id(token.project_id.as_deref()) {
        acp_tok.insert("project_id".to_string(), Value::String(pid));
    }
    let acp_tok_bytes = serde_json::to_vec(&Value::Object(acp_tok))?;
    write_atomic(&acp_tok_bytes, &acp_dir.join("acp_token.json"), 0o600, false)
        .map_err(CoreError::from)?;

    let payload = SharedCredentialPayload::from_token_data(token, Some(email));
    let mut oauth_val = serde_json::to_value(&payload)?;
    if let Value::Object(ref mut map) = oauth_val {
        map.insert(
            "id_token_email".to_string(),
            Value::String(email.to_string()),
        );
    }
    let oauth_bytes = to_compact_sorted_json(&oauth_val).map_err(CoreError::from)?;
    write_atomic(
        &oauth_bytes,
        &acp_dir.join("antigravity-oauth-token"),
        0o600,
        false,
    )
    .map_err(CoreError::from)?;

    Ok(())
}

#[cfg(unix)]
async fn send_unix_socket_rpc(
    socket_path: &str,
    auth_token: &str,
    method: &str,
    params: Value,
) -> bool {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    let sock_path = Path::new(socket_path);
    let Some(parent) = sock_path.parent() else {
        return false;
    };
    if ensure_not_symlink(parent).is_err() || ensure_not_symlink(sock_path).is_err() {
        return false;
    }

    let io_future = async {
        let mut stream = UnixStream::connect(sock_path).await.ok()?;
        let frame = json!({
            "id": Uuid::new_v4().to_string(),
            "authToken": auth_token,
            "method": method,
            "params": params
        });
        let mut payload = serde_json::to_vec(&frame).ok()?;
        payload.push(b'\n');
        stream.write_all(&payload).await.ok()?;
        stream.flush().await.ok()?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let n = reader.read_line(&mut line).await.ok()?;
        if n == 0 {
            return None;
        }
        let resp: Value = serde_json::from_str(line.trim()).ok()?;
        Some(resp.get("ok").and_then(Value::as_bool) == Some(true))
    };

    tokio::time::timeout(Duration::from_secs(5), io_future)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

#[cfg(not(unix))]
async fn send_unix_socket_rpc(
    _socket_path: &str,
    _auth_token: &str,
    _method: &str,
    _params: Value,
) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::Account;
    use antigravity_core::storage::ConfigStore;

    #[test]
    fn test_deep_link_router() {
        let ok = DeepLinkRouter::parse(
            "antigravity-view://import?provider=antigravity&token=1//abc+def&auto_submit=1",
        )
        .expect("should parse valid import link");
        assert_eq!(ok.provider, "antigravity");
        assert_eq!(ok.payload.as_deref(), Some("1//abc+def"));
        assert_eq!(ok.import_url, None);
        assert!(ok.auto_submit);
        assert!(!ok.auto_activate);

        let compat = DeepLinkRouter::parse(
            "cockpit-tools://account-import?platform=antigravity&import-url=https%3A%2F%2Fexample.com%2Fa.json&auto-activate=yes",
        )
        .expect("should parse cockpit-tools compat link");
        assert_eq!(compat.provider, "antigravity");
        assert_eq!(compat.payload, None);
        assert_eq!(
            compat.import_url.as_deref(),
            Some("https://example.com/a.json")
        );
        assert!(!compat.auto_submit);
        assert!(compat.auto_activate);

        let compat2 = DeepLinkRouter::parse(
            "cockpittools:///provider-import?import-payload=my-tok&auto_import=ON&activate=true",
        )
        .expect("should parse cockpittools path action");
        assert_eq!(compat2.provider, "antigravity");
        assert_eq!(compat2.payload.as_deref(), Some("my-tok"));
        assert!(compat2.auto_submit);
        assert!(compat2.auto_activate);

        // Mutually exclusive violation rejected (both present)
        assert!(
            DeepLinkRouter::parse("antigravity-view://import?token=a&import_url=https://example.com")
                .is_none()
        );
        // Neither present rejected
        assert!(DeepLinkRouter::parse("antigravity-view://import?provider=antigravity").is_none());
        // Unknown scheme / action rejected
        assert!(DeepLinkRouter::parse("https://import?token=a").is_none());
        assert!(DeepLinkRouter::parse("antigravity-view://unknown?token=a").is_none());
    }

    #[tokio::test]
    async fn test_t3_code_integrator_bind_and_list() {
        let root = std::env::temp_dir().join(format!("agv-t3-{}", Uuid::new_v4()));
        let t3_state = root.join("t3_userdata");
        fs::create_dir_all(&t3_state).unwrap();

        let paths = DataPaths::new(root.join("data"), None);
        paths.ensure_directories_exist().unwrap();
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let proxy_service = Arc::new(ProxyManagementService::new(
            paths.clone(),
            account_store.crypto().clone(),
            Arc::clone(&config_store),
            Arc::clone(&account_store),
        ));

        let mut acc = Account::new("t3user@example.com");
        acc.token.refresh_token = "1//t3-refresh".to_string();
        acc.token.access_token = "ya29.t3-access".to_string();
        acc.token.project_id = Some("proj-t3".to_string());
        let saved = account_store.upsert_account(acc, true).unwrap();

        // Force direct mode so proxy env projection is tested
        proxy_service.set_account_force_direct(&saved.id).await.unwrap();

        let integrator = T3CodeIntegrator::new(
            paths.clone(),
            account_store.crypto().clone(),
            Arc::clone(&account_store),
            Arc::clone(&proxy_service),
        )
        .with_state_dir_override(&t3_state);

        // Before binding: default placeholder provider
        let providers_before = integrator.list_providers();
        assert_eq!(providers_before.len(), 1);
        assert_eq!(providers_before[0].instance_id, "antigravity-default");
        assert!(providers_before[0].bound_account_id.is_none());

        let instances = integrator.list_instances();
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].id, "default");

        let res = integrator
            .bind_account(&saved.id, Some("custom-inst"))
            .await
            .unwrap();
        assert!(!res.live_updated);

        // Verify isolated ACP files
        let hashed = sha256_hex(b"custom-inst");
        let acp_dir = t3_state
            .join("providers/antigravity")
            .join(hashed)
            .join("antigravity-acp");
        assert!(acp_dir.join("settings.json").is_file());
        let acp_tok: Value =
            serde_json::from_slice(&fs::read(acp_dir.join("acp_token.json")).unwrap()).unwrap();
        assert_eq!(acp_tok["refresh_token"], "1//t3-refresh");
        assert_eq!(acp_tok["project_id"], "proj-t3");

        let oauth_tok: Value = serde_json::from_slice(
            &fs::read(acp_dir.join("antigravity-oauth-token")).unwrap(),
        )
        .unwrap();
        assert_eq!(oauth_tok["id_token_email"], "t3user@example.com");

        // Verify settings.json atomic patch
        let settings: Value =
            serde_json::from_slice(&fs::read(t3_state.join("settings.json")).unwrap()).unwrap();
        assert_eq!(
            settings["providerInstances"]["custom-inst"]["config"]["authMethod"],
            "oauth-personal"
        );
        let env_arr = settings["providerInstances"]["custom-inst"]["environment"]
            .as_array()
            .unwrap();
        assert!(env_arr
            .iter()
            .any(|e| e["name"] == "AGY_CLI_FORCE_FILE_TOKEN_STORAGE" && e["value"] == "1"));
        assert!(env_arr
            .iter()
            .any(|e| e["name"] == "NO_PROXY" && e["value"] == "*"));

        // Verify providers list reflects binding
        let providers_after = integrator.list_providers();
        assert_eq!(providers_after.len(), 1);
        assert_eq!(providers_after[0].instance_id, "custom-inst");
        assert_eq!(
            providers_after[0].bound_account_id.as_deref(),
            Some(saved.id.as_str())
        );
        assert_eq!(
            providers_after[0].bound_email.as_deref(),
            Some("t3user@example.com")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn test_orca_integrator_offline_and_unix_rpc() {
        let root = std::env::temp_dir().join(format!("agv-orca-{}", Uuid::new_v4()));
        let orca_dir = root.join("orca_data");
        fs::create_dir_all(&orca_dir).unwrap();

        let paths = DataPaths::new(root.join("data"), None);
        paths.ensure_directories_exist().unwrap();
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let proxy_service = Arc::new(ProxyManagementService::new(
            paths.clone(),
            account_store.crypto().clone(),
            Arc::clone(&config_store),
            Arc::clone(&account_store),
        ));

        let mut acc = Account::new("orca@example.com");
        acc.token.refresh_token = "1//orca-rt".to_string();
        let saved = account_store.upsert_account(acc, true).unwrap();

        // 1. Offline fallback patches orca-data.json
        let orca_json = orca_dir.join("orca-data.json");
        fs::write(&orca_json, r#"{"settings":{"theme":"dark"}}"#).unwrap();

        let integrator = OrcaIntegrator::new(
            paths.clone(),
            Arc::clone(&account_store),
            Arc::clone(&proxy_service),
        )
        .with_user_data_dir_override(&orca_dir);

        let applied_live = integrator.bind_account(&saved.id).await.unwrap();
        assert!(!applied_live);

        let wrapper = orca_dir
            .join("cockpit-providers")
            .join("antigravity")
            .join("antigravity-view-default")
            .join("run-agy");
        assert!(wrapper.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&wrapper).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
        let patched: Value = serde_json::from_slice(&fs::read(&orca_json).unwrap()).unwrap();
        assert_eq!(patched["settings"]["theme"], "dark");
        assert_eq!(
            patched["settings"]["agentCmdOverrides"]["antigravity"],
            wrapper.to_string_lossy().as_ref()
        );

        let status = integrator.status();
        assert!(!status.running);
        assert_eq!(status.bound_account_id.as_deref(), Some(saved.id.as_str()));
        assert_eq!(status.bound_email.as_deref(), Some("orca@example.com"));

        // 2. Live Unix Domain Socket RPC (use short /tmp path to stay under macOS 104-byte SUN_LEN)
        #[cfg(unix)]
        {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
            use tokio::net::UnixListener;

            let short_id = &Uuid::new_v4().simple().to_string()[..8];
            let sock_dir = PathBuf::from(format!("/tmp/agv-o-{short_id}"));
            fs::create_dir_all(&sock_dir).unwrap();
            let sock_path = sock_dir.join("o.sock");
            let listener = UnixListener::bind(&sock_path).unwrap();
            let runtime_json = json!({
                "authToken": "orca-secret-tok",
                "transports": [{
                    "kind": "unix",
                    "endpoint": sock_path.to_string_lossy()
                }]
            });
            fs::write(
                orca_dir.join("orca-runtime.json"),
                serde_json::to_vec(&runtime_json).unwrap(),
            )
            .unwrap();

            let rpc_task = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let req: Value = serde_json::from_str(line.trim()).unwrap();
                assert_eq!(req["authToken"], "orca-secret-tok");
                assert_eq!(req["method"], "settings.mutateAgentLaunch");
                assert_eq!(req["params"]["agent"], "antigravity");
                let mut stream = reader.into_inner();
                stream.write_all(b"{\"ok\":true}\n").await.unwrap();
            });

            assert!(integrator.status().running);
            let live_ok = integrator.bind_account(&saved.id).await.unwrap();
            assert!(live_ok);
            rpc_task.await.unwrap();

            // Symlink guard: symlinked socket parent must be rejected
            let sym_dir = PathBuf::from(format!("/tmp/agv-s-{short_id}"));
            std::os::unix::fs::symlink(&sock_dir, &sym_dir).unwrap();
            let sym_sock = sym_dir.join("o.sock");
            let sym_runtime = json!({
                "authToken": "orca-secret-tok",
                "transports": [{
                    "kind": "unix",
                    "endpoint": sym_sock.to_string_lossy()
                }]
            });
            fs::write(
                orca_dir.join("orca-runtime.json"),
                serde_json::to_vec(&sym_runtime).unwrap(),
            )
            .unwrap();
            let sym_ok = integrator.bind_account(&saved.id).await.unwrap();
            assert!(!sym_ok);

            let _ = fs::remove_file(&sym_dir);
            let _ = fs::remove_dir_all(&sock_dir);
        }

        let _ = fs::remove_dir_all(&root);
    }
}
