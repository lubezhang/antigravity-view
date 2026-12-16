//! Manages local loopback CDP attachment for Antigravity Desktop App:
//! - Allocates ephemeral `127.0.0.1:<port>` pairs (`--remote-debugging-address=127.0.0.1`, `--remote-debugging-port=<port>`)
//! - Discovers `https://127.0.0.1:<ls_port>` Chat Targets via strict `no_proxy` `GET /json/list`
//! - Strict loopback + expected-port WebSocket URL guard (`validate_cdp_ws_url`)
//! - Injects & polls (2s): Composer Quota Capsule (reverse-syncing live quota into `QuotaRefreshScheduler`),
//!   Chinese i18n hot-toggle (dict + templates), Default Layout & Permission Preset (React Fiber, within first 45s),
//!   and login readiness probe
//! - Cleanly disposes all targets within 550ms on app exit (`stop_all_and_dispose`)
//!
//! Matches `Sources/AntigravityServices/CDP/DesktopCdpManager.swift`.

use std::collections::HashMap;
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use antigravity_core::domain::TierNormalizer;
use antigravity_core::models::{DesktopLayoutPreset, DesktopPermissionPreset, QuotaData};
use antigravity_core::storage::ConfigStore;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

use crate::error::{ServiceError, ServiceResult};
use crate::quota::{CloudCodeHttpClient, QuotaRefreshScheduler};

// Embedded fallbacks for all 9 `src-tauri/resources/cdp/*` assets.
const EMBED_COMPOSER_DATA_JS: &str =
    include_str!("../../../../resources/cdp/antigravity_composer_data.js");
const EMBED_COMPOSER_CONTEXT_USAGE_JS: &str =
    include_str!("../../../../resources/cdp/composer_context_usage.js");
const EMBED_COMPOSER_STATUS_JS: &str =
    include_str!("../../../../resources/cdp/antigravity_composer_status.js");
const EMBED_COMPOSER_STATUS_CSS: &str =
    include_str!("../../../../resources/cdp/antigravity_composer_status.css");
const EMBED_DESKTOP_LOCALIZATION_JS: &str =
    include_str!("../../../../resources/cdp/antigravity_desktop_localization.js");
const EMBED_DESKTOP_ZH_CN_JSON: &str =
    include_str!("../../../../resources/cdp/antigravity_desktop_zh_cn.json");
const EMBED_DESKTOP_ZH_CN_TEMPLATES_JSON: &str =
    include_str!("../../../../resources/cdp/antigravity_desktop_zh_cn_templates.json");
const EMBED_LAUNCH_PREFERENCES_JS: &str =
    include_str!("../../../../resources/cdp/antigravity_launch_preferences.js");
const EMBED_DESKTOP_READINESS_JS: &str =
    include_str!("../../../../resources/cdp/antigravity_desktop_readiness.js");

/// Canonical list of all 9 CDP asset filenames under `resources/cdp/`.
pub const CDP_RESOURCE_FILES: &[&str] = &[
    "antigravity_composer_data.js",
    "composer_context_usage.js",
    "antigravity_composer_status.js",
    "antigravity_composer_status.css",
    "antigravity_desktop_localization.js",
    "antigravity_desktop_zh_cn.json",
    "antigravity_desktop_zh_cn_templates.json",
    "antigravity_launch_preferences.js",
    "antigravity_desktop_readiness.js",
];

struct AttachedSession {
    #[allow(dead_code)]
    port: u16,
    #[allow(dead_code)]
    user_data_dir: String,
    #[allow(dead_code)]
    expected_email: Option<String>,
    last_quota_snapshot_at: f64,
    launch_prefs_done: bool,
    cancel: CancellationToken,
    poll_task: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct CdpState {
    sessions: HashMap<u16, AttachedSession>,
    shutdown_started: bool,
}

struct DesktopCdpInner {
    config_store: Arc<ConfigStore>,
    quota_scheduler: QuotaRefreshScheduler,
    resources_dir: Option<PathBuf>,
    state: Mutex<CdpState>,
}

/// Manages local loopback CDP attachment & runtime injections for Antigravity Desktop.
///
/// `Send + Sync` and cheaply cloneable (`Arc`-backed).
#[derive(Clone)]
pub struct DesktopCdpManager {
    inner: Arc<DesktopCdpInner>,
}

impl std::fmt::Debug for DesktopCdpManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopCdpManager")
            .field("resources_dir", &self.inner.resources_dir)
            .finish()
    }
}

impl DesktopCdpManager {
    pub const INITIAL_GRACE_SECS: u64 = 45;
    pub const POLL_INTERVAL_SECS: u64 = 2;
    pub const DISCOVER_TIMEOUT_SECS: u64 = 2;
    pub const DISPOSE_HARD_TIMEOUT_MS: u64 = 550;
    pub const DISPOSE_PER_EVAL_TIMEOUT_MS: u64 = 450;

    /// Create a new `DesktopCdpManager`.
    ///
    /// `resources_dir` optionally points to the Tauri resource root containing `cdp/*`
    /// (falling back to `src-tauri/resources` and compile-time `include_str!` assets).
    pub fn new(
        config_store: Arc<ConfigStore>,
        quota_scheduler: QuotaRefreshScheduler,
        resources_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            inner: Arc::new(DesktopCdpInner {
                config_store,
                quota_scheduler,
                resources_dir,
                state: Mutex::new(CdpState::default()),
            }),
        }
    }

    /// Returns `true` if any Desktop enhancement or login readiness check requires CDP attachment.
    pub fn needs_cdp_attachment(&self, expected_email: Option<&str>) -> bool {
        let cfg = self.inner.config_store.load();
        cfg.desktop_chinese_enabled
            || cfg.desktop_quota_capsule_enabled
            || cfg.desktop_layout != DesktopLayoutPreset::SoftwareEngineering
            || cfg.desktop_permission != DesktopPermissionPreset::RequestReview
            || expected_email.is_some_and(|e| !e.is_empty())
    }

    /// Allocate an ephemeral loopback CDP port and start background attachment polling if needed.
    ///
    /// Returns the exact fixed pair `["--remote-debugging-address=127.0.0.1", "--remote-debugging-port=<port>"]`
    /// so `MacOSProcessController` strips it cleanly on future restarts.
    pub async fn allocate_args_and_attach_if_needed(
        &self,
        user_data_dir: &str,
        expected_email: Option<String>,
    ) -> Vec<String> {
        {
            let st = self.inner.state.lock().await;
            if st.shutdown_started {
                return Vec::new();
            }
        }
        if !self.needs_cdp_attachment(expected_email.as_deref()) {
            return Vec::new();
        }
        let Some(port) = Self::allocate_ephemeral_loopback_port() else {
            return Vec::new();
        };

        let cancel = CancellationToken::new();
        let child_cancel = cancel.clone();
        let this = self.clone();

        {
            let mut st = self.inner.state.lock().await;
            if st.shutdown_started {
                return Vec::new();
            }
            let poll_task = tokio::spawn(async move {
                this.run_attachment_loop(port, child_cancel).await;
            });
            st.sessions.insert(
                port,
                AttachedSession {
                    port,
                    user_data_dir: user_data_dir.to_string(),
                    expected_email,
                    last_quota_snapshot_at: 0.0,
                    launch_prefs_done: false,
                    cancel,
                    poll_task: Some(poll_task),
                },
            );
        }

        vec![
            "--remote-debugging-address=127.0.0.1".to_string(),
            format!("--remote-debugging-port={port}"),
        ]
    }

    /// Cleanly dispose Composer Capsule & Chinese Localization across all attached targets
    /// within a 550ms hard timeout (450ms per `Runtime.evaluate`) on app exit.
    pub async fn stop_all_and_dispose(&self) {
        let active_ports: Vec<u16> = {
            let mut st = self.inner.state.lock().await;
            st.shutdown_started = true;
            let ports: Vec<u16> = st.sessions.keys().copied().collect();
            for (_, session) in st.sessions.drain() {
                session.cancel.cancel();
                if let Some(task) = session.poll_task {
                    task.abort();
                }
            }
            ports
        };

        if active_ports.is_empty() {
            return;
        }

        let cleanup_js = "window.__cockpitAntigravityComposer?.dispose?.();window.__cockpitAntigravityLocalization?.setEnabled?.(false);true";
        let per_eval = Duration::from_millis(Self::DISPOSE_PER_EVAL_TIMEOUT_MS);
        let hard_budget = Duration::from_millis(Self::DISPOSE_HARD_TIMEOUT_MS);

        let _ = tokio::time::timeout(hard_budget, async move {
            for port in active_ports {
                let targets = Self::discover_chat_targets(port).await;
                for ws_url in targets {
                    let _ = Self::evaluate_js(&ws_url, cleanup_js, false, per_eval).await;
                }
            }
        })
        .await;
    }

    /// Evaluate `antigravity_desktop_readiness.js` against the first chat target on `port`.
    pub async fn check_login_readiness(&self, port: u16, expected_email: &str) -> Option<String> {
        let readiness_js = self.load_cdp_resource("antigravity_desktop_readiness.js")?;
        let email_json = serde_json::to_string(expected_email).ok()?;
        let expr = format!("({readiness_js})({email_json})");
        let targets = Self::discover_chat_targets(port).await;
        for ws_url in targets {
            if let Ok(Some(Value::String(status))) =
                Self::evaluate_js(&ws_url, &expr, true, Duration::from_secs(4)).await
            {
                return Some(status);
            }
        }
        None
    }

    /// Load one of the 9 `cdp/*` resource files from `resources_dir`, `src-tauri/resources/cdp`,
    /// or compile-time `include_str!` fallback.
    pub fn load_cdp_resource(&self, filename: &str) -> Option<String> {
        Self::load_cdp_resource_from(self.inner.resources_dir.as_deref(), filename)
    }

    /// Static resource loader usable in tests and helpers.
    pub fn load_cdp_resource_from(
        resources_dir: Option<&Path>,
        filename: &str,
    ) -> Option<String> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(dir) = resources_dir {
            candidates.push(dir.join("cdp").join(filename));
            candidates.push(dir.join(filename));
        }
        candidates.push(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../resources/cdp")
                .join(filename),
        );
        candidates.push(PathBuf::from("src-tauri/resources/cdp").join(filename));

        for path in candidates {
            if let Ok(text) = fs::read_to_string(&path) {
                return Some(text);
            }
        }

        Self::embedded_cdp_resource(filename).map(str::to_string)
    }

    fn embedded_cdp_resource(filename: &str) -> Option<&'static str> {
        match filename {
            "antigravity_composer_data.js" => Some(EMBED_COMPOSER_DATA_JS),
            "composer_context_usage.js" => Some(EMBED_COMPOSER_CONTEXT_USAGE_JS),
            "antigravity_composer_status.js" => Some(EMBED_COMPOSER_STATUS_JS),
            "antigravity_composer_status.css" => Some(EMBED_COMPOSER_STATUS_CSS),
            "antigravity_desktop_localization.js" => Some(EMBED_DESKTOP_LOCALIZATION_JS),
            "antigravity_desktop_zh_cn.json" => Some(EMBED_DESKTOP_ZH_CN_JSON),
            "antigravity_desktop_zh_cn_templates.json" => Some(EMBED_DESKTOP_ZH_CN_TEMPLATES_JSON),
            "antigravity_launch_preferences.js" => Some(EMBED_LAUNCH_PREFERENCES_JS),
            "antigravity_desktop_readiness.js" => Some(EMBED_DESKTOP_READINESS_JS),
            _ => None,
        }
    }

    async fn is_shutdown_started(&self) -> bool {
        self.inner.state.lock().await.shutdown_started
    }

    async fn run_attachment_loop(&self, port: u16, cancel: CancellationToken) {
        let start = Instant::now();
        let connection_grace = Duration::from_secs(Self::INITIAL_GRACE_SECS);
        let poll_interval = Duration::from_secs(Self::POLL_INTERVAL_SECS);
        let mut ever_connected = false;

        while !cancel.is_cancelled() && !self.is_shutdown_started().await {
            let targets = Self::discover_chat_targets(port).await;
            if targets.is_empty() {
                if !ever_connected && start.elapsed() > connection_grace {
                    break;
                }
                if ever_connected {
                    break;
                }
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(poll_interval) => continue,
                }
            }
            ever_connected = true;
            let cfg = self.inner.config_store.load();

            for ws_url in &targets {
                if cancel.is_cancelled() || self.is_shutdown_started().await {
                    break;
                }

                // 1. Composer Quota Capsule
                if cfg.desktop_quota_capsule_enabled {
                    self.sync_composer_capsule(ws_url, port, &cfg.language)
                        .await;
                } else {
                    let _ = Self::evaluate_js(
                        ws_url,
                        "window.__cockpitAntigravityComposer?.dispose?.();true",
                        false,
                        Duration::from_secs(2),
                    )
                    .await;
                }

                // 2. Chinese Localization (hot toggle)
                self.sync_chinese_localization(ws_url, cfg.desktop_chinese_enabled)
                    .await;

                // 3. Default Layout & Permission Preset via React Fiber (once within first 45s)
                let should_apply_prefs = {
                    let st = self.inner.state.lock().await;
                    st.sessions
                        .get(&port)
                        .is_some_and(|s| !s.launch_prefs_done)
                };
                if should_apply_prefs
                    && start.elapsed() <= connection_grace
                    && (cfg.desktop_layout != DesktopLayoutPreset::SoftwareEngineering
                        || cfg.desktop_permission != DesktopPermissionPreset::RequestReview)
                {
                    if let Some(res) = self
                        .apply_launch_preferences(
                            ws_url,
                            cfg.desktop_layout,
                            cfg.desktop_permission,
                        )
                        .await
                    {
                        if matches!(
                            res.as_str(),
                            "applied"
                                | "restricted"
                                | "layout_restricted"
                                | "permission_restricted"
                                | "unsupported"
                                | "failed"
                        ) {
                            let mut st = self.inner.state.lock().await;
                            if let Some(s) = st.sessions.get_mut(&port) {
                                s.launch_prefs_done = true;
                            }
                        }
                    }
                }
            }

            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(poll_interval) => {}
            }
        }

        let mut st = self.inner.state.lock().await;
        st.sessions.remove(&port);
    }

    async fn sync_composer_capsule(&self, ws_url: &Url, port: u16, language: &str) {
        let check_js = "Boolean(window.__cockpitAntigravityComposer)";
        let installed = Self::evaluate_js(ws_url, check_js, false, Duration::from_secs(2))
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if !installed {
            if let Some(bootstrap) = self.build_composer_bootstrap_js(language) {
                let _ = Self::evaluate_js(ws_url, &bootstrap, false, Duration::from_secs(3)).await;
            } else {
                return;
            }
        }

        // Poll back live quota snapshot
        let since = {
            let st = self.inner.state.lock().await;
            st.sessions
                .get(&port)
                .map(|s| s.last_quota_snapshot_at)
                .unwrap_or(0.0)
        };
        let poll_js = format!("window.__cockpitAntigravityComposer?.quotaSnapshot?.({since}) ?? null");
        if let Ok(Some(snap @ Value::Object(_))) =
            Self::evaluate_js(ws_url, &poll_js, false, Duration::from_secs(2)).await
        {
            if let Some(updated_at) = snap.get("updatedAt").and_then(Value::as_f64) {
                if updated_at > since {
                    {
                        let mut st = self.inner.state.lock().await;
                        if let Some(s) = st.sessions.get_mut(&port) {
                            s.last_quota_snapshot_at = updated_at;
                        }
                    }
                    self.ingest_snapshot_value(&snap).await;
                }
            }
        }
    }

    /// Build the Composer Capsule bootstrap IIFE.
    /// Passes `[css_str]` as a JSON string array so `styles.join('\n')` in `antigravity_composer_status.js` works cleanly.
    pub fn build_composer_bootstrap_js(&self, language: &str) -> Option<String> {
        let status_js = self.load_cdp_resource("antigravity_composer_status.js")?;
        let data_js = self.load_cdp_resource("antigravity_composer_data.js")?;
        let ctx_js = self.load_cdp_resource("composer_context_usage.js")?;
        let css = self.load_cdp_resource("antigravity_composer_status.css")?;
        let styles_json = serde_json::to_string(&[css]).ok()?;
        let lang_json = serde_json::to_string(language).ok()?;

        Some(format!(
            "(() => {{\n  const dataHelpers = ({data_js});\n  const contextHelpers = ({ctx_js});\n  const init = ({status_js});\n  if (typeof init === 'function') {{\n    init({{ enabled: true, language: {lang_json} }}, dataHelpers, {styles_json}, contextHelpers);\n  }}\n  return Boolean(window.__cockpitAntigravityComposer);\n}})()"
        ))
    }

    pub async fn ingest_snapshot_value(&self, snap: &Value) {
        let fresh = snap
            .get("quotaResponsesFresh")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let Some(user_status) = snap
            .get("status")
            .and_then(Value::as_object)
            .and_then(|s| s.get("userStatus"))
            .and_then(Value::as_object)
        else {
            return;
        };
        let Some(email) = user_status
            .get("email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let Some(summary_obj) = snap.get("summary").filter(|v| v.is_object()) else {
            return;
        };
        let Ok(summary_bytes) = serde_json::to_vec(summary_obj) else {
            return;
        };
        let Some((groups, bucket_models)) =
            CloudCodeHttpClient::parse_quota_summary_json(&summary_bytes)
        else {
            return;
        };

        let user_tier = user_status.get("userTier").and_then(Value::as_object);
        let tier_id = user_tier
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let tier_name = user_tier
            .and_then(|t| t.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let subscription_tier = if TierNormalizer::is_valid_tier_string(tier_id.as_deref()) {
            tier_id.clone()
        } else {
            tier_name
        };

        let now_sec = Utc::now().timestamp();
        let quota = QuotaData {
            models: bucket_models,
            quota_summary_groups: Some(groups),
            credits: Vec::new(),
            subscription_tier,
            tier_id,
            is_gcp_tos: false,
            project_id: None,
            is_forbidden: false,
            queried_with_agy: Some(false),
            quota_data_stale: false,
            quota_summary_stale: false,
            quota_summary_updated_at: Some(now_sec),
            last_updated: now_sec,
        };

        self.inner
            .quota_scheduler
            .ingest_composer_live_snapshot(email, quota, fresh)
            .await;
    }

    async fn sync_chinese_localization(&self, ws_url: &Url, enabled: bool) {
        let check_js = "Boolean(window.__cockpitAntigravityLocalization)";
        let installed = Self::evaluate_js(ws_url, check_js, false, Duration::from_secs(2))
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if !installed {
            if !enabled {
                return;
            }
            let Some(loc_js) = self.load_cdp_resource("antigravity_desktop_localization.js") else {
                return;
            };
            let Some(dict_json) = self.load_cdp_resource("antigravity_desktop_zh_cn.json") else {
                return;
            };
            let Some(tpl_json) =
                self.load_cdp_resource("antigravity_desktop_zh_cn_templates.json")
            else {
                return;
            };
            let bootstrap = format!(
                "({loc_js})({dict_json}, {tpl_json}); window.__cockpitAntigravityLocalization?.setEnabled?.(true); true"
            );
            let _ = Self::evaluate_js(ws_url, &bootstrap, false, Duration::from_secs(3)).await;
        } else {
            let flag = if enabled { "true" } else { "false" };
            let toggle_js =
                format!("window.__cockpitAntigravityLocalization?.setEnabled?.({flag}); true");
            let _ = Self::evaluate_js(ws_url, &toggle_js, false, Duration::from_secs(2)).await;
        }
    }

    async fn apply_launch_preferences(
        &self,
        ws_url: &Url,
        layout: DesktopLayoutPreset,
        permission: DesktopPermissionPreset,
    ) -> Option<String> {
        let pref_js = self.load_cdp_resource("antigravity_launch_preferences.js")?;
        let layout_str = match layout {
            DesktopLayoutPreset::SoftwareEngineering => "software_engineering",
            DesktopLayoutPreset::KnowledgeWork => "knowledge_work",
        };
        let perm_str = match permission {
            DesktopPermissionPreset::RequestReview => "request_review",
            DesktopPermissionPreset::Default => "default",
            DesktopPermissionPreset::Auto => "auto",
            DesktopPermissionPreset::Turbo => "turbo",
        };
        let layout_json = serde_json::to_string(layout_str).ok()?;
        let perm_json = serde_json::to_string(perm_str).ok()?;
        let expr = format!("({pref_js})({{ layout: {layout_json}, permission: {perm_json} }})");

        match Self::evaluate_js(ws_url, &expr, true, Duration::from_secs(4)).await {
            Ok(Some(Value::String(s))) => Some(s),
            _ => None,
        }
    }

    // MARK: - Loopback CDP Target Discovery & WebSocket Runtime.evaluate

    /// Discover `https://127.0.0.1:<ls_port>` chat targets via strict `no_proxy()` `GET /json/list`.
    pub async fn discover_chat_targets(port: u16) -> Vec<Url> {
        let Ok(client) = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(Self::DISCOVER_TIMEOUT_SECS))
            .build()
        else {
            return Vec::new();
        };

        let list_url = format!("http://127.0.0.1:{port}/json/list");
        let Ok(resp) = client.get(&list_url).send().await else {
            return Vec::new();
        };
        let Ok(data) = resp.bytes().await else {
            return Vec::new();
        };
        let Ok(Value::Array(targets)) = serde_json::from_slice::<Value>(&data) else {
            return Vec::new();
        };

        let mut ws_urls = Vec::new();
        for t in targets {
            let Some(obj) = t.as_object() else {
                continue;
            };
            if obj.get("type").and_then(Value::as_str) != Some("page") {
                continue;
            }
            let Some(page_str) = obj.get("url").and_then(Value::as_str) else {
                continue;
            };
            let Ok(page_url) = Url::parse(page_str) else {
                continue;
            };
            if !page_url.scheme().eq_ignore_ascii_case("https")
                || page_url.host_str() != Some("127.0.0.1")
                || page_url.port().is_none()
            {
                continue;
            }
            let Some(ws_str) = obj.get("webSocketDebuggerUrl").and_then(Value::as_str) else {
                continue;
            };
            let Ok(ws_url) = Url::parse(ws_str) else {
                continue;
            };
            if !Self::validate_cdp_ws_url(&ws_url, port) {
                continue;
            }
            ws_urls.push(ws_url);
        }
        ws_urls
    }

    /// Strict loopback + expected-port WebSocket URL guard (`ws://` only, `127.0.0.1`/`localhost`/`::1`, exact port).
    pub fn validate_cdp_ws_url(url: &Url, expected_port: u16) -> bool {
        if !url.scheme().eq_ignore_ascii_case("ws") {
            return false;
        }
        if url.port() != Some(expected_port) {
            return false;
        }
        match url.host() {
            Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
            Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
            Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            None => false,
        }
    }

    /// Alias matching Swift `isSafeCdpWebSocketURL(_:expectedPort:)`.
    pub fn is_safe_cdp_ws_url(url: &Url, expected_port: u16) -> bool {
        Self::validate_cdp_ws_url(url, expected_port)
    }

    /// Execute `Runtime.evaluate` over a loopback CDP WebSocket connection with hard timeout.
    pub async fn evaluate_js(
        ws_url: &Url,
        expression: &str,
        await_promise: bool,
        timeout: Duration,
    ) -> ServiceResult<Option<Value>> {
        let req_str = serde_json::to_string(&json!({
            "id": 3,
            "method": "Runtime.evaluate",
            "params": {
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": await_promise
            }
        }))?;

        let result = tokio::time::timeout(timeout, async move {
            let (mut ws_stream, _) = tokio_tungstenite::connect_async(ws_url.as_str())
                .await
                .map_err(|e| ServiceError::Transient(format!("CDP WebSocket connect failed: {e}")))?;

            ws_stream
                .send(Message::Text(req_str))
                .await
                .map_err(|e| ServiceError::Transient(format!("CDP WebSocket send failed: {e}")))?;

            let mut output: Option<Value> = None;
            while let Some(next_msg) = ws_stream.next().await {
                let msg = match next_msg {
                    Ok(m) => m,
                    Err(e) => {
                        return Err(ServiceError::Transient(format!(
                            "CDP WebSocket read failed: {e}"
                        )));
                    }
                };
                let text = match msg {
                    Message::Text(s) => s,
                    Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                    Message::Ping(p) => {
                        let _ = ws_stream.send(Message::Pong(p)).await;
                        continue;
                    }
                    Message::Close(_) => break,
                    _ => continue,
                };

                let Ok(obj) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if obj.get("id").and_then(Value::as_i64) != Some(3) {
                    continue;
                }
                if let Some(val) = obj
                    .get("result")
                    .and_then(|r| r.get("result"))
                    .and_then(|inner| inner.get("value"))
                {
                    if !val.is_null() {
                        output = Some(val.clone());
                    }
                }
                break;
            }

            let _ = ws_stream.close(None).await;
            Ok(output)
        })
        .await;

        match result {
            Ok(inner) => inner,
            Err(_) => Err(ServiceError::Timeout(
                "CDP Runtime.evaluate timed out".to_string(),
            )),
        }
    }

    pub fn allocate_ephemeral_loopback_port() -> Option<u16> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let port = listener.local_addr().ok()?.port();
        drop(listener);
        (port > 0).then_some(port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::GoogleOAuthService;
    use crate::quota::AgyCliQuotaFetcher;
    use antigravity_core::models::Account;
    use antigravity_core::paths::DataPaths;
    use antigravity_core::storage::{
        AccountGroupStore, AccountStore, GroupSettingsStore, QuotaHistoryStore,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener as AsyncTcpListener;
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    fn make_test_cdp_manager() -> (PathBuf, Arc<AccountStore>, Arc<ConfigStore>, QuotaRefreshScheduler, DesktopCdpManager) {
        let root = std::env::temp_dir().join(format!("agv-cdp-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let group_settings_store = Arc::new(GroupSettingsStore::new(paths.clone()));
        let account_group_store = Arc::new(AccountGroupStore::new(&paths).unwrap());
        let quota_history_store = Arc::new(QuotaHistoryStore::new(&paths).unwrap());
        let oauth = GoogleOAuthService::new();
        let cloud_code = CloudCodeHttpClient::new();
        let agy_fetcher = Arc::new(AgyCliQuotaFetcher::new(
            paths,
            Arc::clone(&config_store),
            cloud_code.clone(),
        ));
        let scheduler = QuotaRefreshScheduler::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            group_settings_store,
            account_group_store,
            quota_history_store,
            oauth,
            agy_fetcher,
            cloud_code,
        );
        let mgr = DesktopCdpManager::new(Arc::clone(&config_store), scheduler.clone(), None);
        (root, account_store, config_store, scheduler, mgr)
    }

    #[test]
    fn test_cdp_websocket_guard() {
        assert_send_sync::<DesktopCdpManager>();

        assert!(DesktopCdpManager::validate_cdp_ws_url(
            &Url::parse("ws://127.0.0.1:9222/devtools/page/1").unwrap(),
            9222
        ));
        assert!(DesktopCdpManager::validate_cdp_ws_url(
            &Url::parse("ws://localhost:9222/devtools/page/1").unwrap(),
            9222
        ));
        assert!(DesktopCdpManager::validate_cdp_ws_url(
            &Url::parse("ws://[::1]:9222/devtools/page/1").unwrap(),
            9222
        ));
        assert!(!DesktopCdpManager::validate_cdp_ws_url(
            &Url::parse("ws://192.168.1.5:9222/devtools/page/1").unwrap(),
            9222
        ));
        assert!(!DesktopCdpManager::validate_cdp_ws_url(
            &Url::parse("ws://127.0.0.1:9999/devtools/page/1").unwrap(),
            9222
        ));
        assert!(!DesktopCdpManager::validate_cdp_ws_url(
            &Url::parse("wss://127.0.0.1:9222/devtools/page/1").unwrap(),
            9222
        ));
    }

    #[test]
    fn loads_all_9_cdp_resources_and_wraps_css_in_json_array() {
        let (root, _, config_store, _, mgr) = make_test_cdp_manager();

        for name in CDP_RESOURCE_FILES {
            let content = mgr
                .load_cdp_resource(name)
                .unwrap_or_else(|| panic!("missing CDP resource {name}"));
            assert!(!content.is_empty(), "empty CDP resource {name}");
        }

        // Composer bootstrap must pass `[css_str]` JSON array so `styles.join('\n')` works.
        let bootstrap = mgr.build_composer_bootstrap_js("zh-Hans").unwrap();
        let css = mgr
            .load_cdp_resource("antigravity_composer_status.css")
            .unwrap();
        let expected_styles_arg = serde_json::to_string(&[css]).unwrap();
        assert!(
            bootstrap.contains(&expected_styles_arg),
            "bootstrap must pass CSS wrapped in a JSON array"
        );

        // Trigger conditions
        assert!(!mgr.needs_cdp_attachment(None));
        assert!(mgr.needs_cdp_attachment(Some("a@b.com")));
        config_store
            .update(|c| c.desktop_chinese_enabled = true)
            .unwrap();
        assert!(mgr.needs_cdp_attachment(None));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn discover_targets_and_evaluate_js_and_ingest_live_snapshot() {
        let (root, account_store, _, scheduler, mgr) = make_test_cdp_manager();
        let acc = account_store
            .upsert_account(Account::new("cdp@example.com"), false)
            .unwrap();

        // Spawn mock WebSocket CDP endpoint
        let ws_listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_port = ws_listener.local_addr().unwrap().port();
        let ws_task = tokio::spawn(async move {
            if let Ok((stream, _)) = ws_listener.accept().await {
                if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
                    if let Some(Ok(Message::Text(req))) = ws.next().await {
                        let parsed: Value = serde_json::from_str(&req).unwrap();
                        assert_eq!(parsed["method"], "Runtime.evaluate");
                        let resp = json!({
                            "id": parsed["id"],
                            "result": {
                                "result": {
                                    "type": "boolean",
                                    "value": true
                                }
                            }
                        });
                        let _ = ws.send(Message::Text(resp.to_string())).await;
                    }
                }
            }
        });

        let ws_url = Url::parse(&format!("ws://127.0.0.1:{ws_port}/devtools/page/1")).unwrap();
        let eval_res =
            DesktopCdpManager::evaluate_js(&ws_url, "Boolean(1)", false, Duration::from_secs(2))
                .await
                .unwrap();
        assert_eq!(eval_res, Some(Value::Bool(true)));
        let _ = ws_task.await;

        // Spawn mock HTTP /json/list returning one valid target and one unsafe remote WS target
        let http_listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_port = http_listener.local_addr().unwrap().port();
        let http_task = tokio::spawn(async move {
            if let Ok((mut stream, _)) = http_listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let body = json!([
                    {
                        "type": "page",
                        "url": "https://127.0.0.1:44444/chat",
                        "webSocketDebuggerUrl": format!("ws://127.0.0.1:{http_port}/devtools/page/ok")
                    },
                    {
                        "type": "page",
                        "url": "https://127.0.0.1:44444/chat",
                        "webSocketDebuggerUrl": format!("ws://evil.example.com:{http_port}/devtools/page/bad")
                    }
                ])
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let discovered = DesktopCdpManager::discover_chat_targets(http_port).await;
        assert_eq!(discovered.len(), 1);
        assert_eq!(
            discovered[0].as_str(),
            format!("ws://127.0.0.1:{http_port}/devtools/page/ok")
        );
        let _ = http_task.await;

        // Verify live snapshot ingestion feeds QuotaRefreshScheduler and sets 90s exemption window
        let snap = json!({
            "updatedAt": 12345.0,
            "quotaResponsesFresh": true,
            "status": {
                "userStatus": {
                    "email": "cdp@example.com",
                    "userTier": { "id": "g1-pro-tier", "name": "Google AI Pro" }
                }
            },
            "summary": {
                "groups": [
                    {
                        "displayName": "Gemini",
                        "buckets": [
                            {
                                "bucketId": "gemini-5h",
                                "window": "5h",
                                "remainingFraction": 0.85,
                                "resetTime": "2026-12-20T00:00:00Z"
                            }
                        ]
                    }
                ]
            }
        });
        mgr.ingest_snapshot_value(&snap).await;
        assert!(scheduler.is_in_cdp_live_sync_window(&acc.id).await);
        let updated = account_store.load_account(&acc.id).unwrap();
        assert_eq!(
            updated.quota.as_ref().and_then(|q| q.subscription_tier.as_deref()),
            Some("g1-pro-tier")
        );

        mgr.stop_all_and_dispose().await;
        let _ = fs::remove_dir_all(&root);
    }
}
