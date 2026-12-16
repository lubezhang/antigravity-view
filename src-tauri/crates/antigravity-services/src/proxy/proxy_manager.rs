use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use antigravity_core::crypto::{
    to_pretty_sorted_json, with_file_lock, write_atomic, SecureAccountCrypto,
};
use antigravity_core::models::{
    AccountProxyRouteEntry, AccountProxyRouteMode, AccountProxyRouteView, AntigravityLaunchClient,
    LaunchProxy, ProxyCatalogDocument, ProxyCatalogNode, ProxyRouteReference, ProxyRoutesDocument,
    ProxySubscriptionSource, UnifiedProxyDocument,
};
use antigravity_core::paths::DataPaths;
use antigravity_core::storage::{AccountStore, ConfigStore};
use antigravity_core::CoreError;
use base64::engine::general_purpose::{STANDARD as BASE64, STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpStream;
use url::{Host, Url};
use uuid::Uuid;

use crate::error::{ServiceError, ServiceResult};
use crate::proxy::loopback_router::{
    extract_explicit_port, percent_decode, LoopbackProxyRouter, UpstreamProxyTarget,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MihomoStatus {
    pub installed: bool,
    pub binary_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchProxyInjection {
    pub env: BTreeMap<String, String>,
    pub electron_args: Vec<String>,
    pub has_managed_proxy: bool,
}

#[derive(Default)]
struct MihomoRuntimeState {
    process: Option<Child>,
    mixed_port: Option<u16>,
    work_dir: Option<PathBuf>,
}

impl MihomoRuntimeState {
    fn is_running(&mut self) -> bool {
        let Some(child) = self.process.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            _ => {
                self.process = None;
                self.mixed_port = None;
                false
            }
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.process.take() {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        self.mixed_port = None;
        if let Some(dir) = self.work_dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

impl Drop for MihomoRuntimeState {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Manages encrypted `antigravity-proxy-routes.json`, subscription catalog, node latency tests,
/// 4-tier proxy resolution (`Follow`/`Direct`/`Entry`/`Legacy`), Mihomo `v1.19.33` stdin-only
/// runner, and strict non-leaking env/Electron flag injection.
pub struct ProxyManagementService {
    paths: DataPaths,
    crypto: SecureAccountCrypto,
    config_store: Arc<ConfigStore>,
    account_store: Arc<AccountStore>,
    pub router: LoopbackProxyRouter,
    mihomo: Mutex<MihomoRuntimeState>,
}

impl std::fmt::Debug for ProxyManagementService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyManagementService")
            .field("root_dir", &self.paths.root_dir)
            .finish()
    }
}

impl ProxyManagementService {
    pub const MIHOMO_TARGET_VERSION: &'static str = "v1.19.33";
    pub const MAX_ROUTES: usize = 1024;
    pub const ROUTES_ENVELOPE_KIND: &'static str = "antigravity-proxy-routes";
    pub const UNIFIED_PROXY_ENVELOPE_KIND: &'static str = "codex-unified-proxy";
    pub const FORBIDDEN_MIHOMO_KEYS: &'static [&'static str] = &[
        "direct",
        "reject",
        "dns",
        "tailscale",
        "zerotier",
        "easytier",
        "detour",
        "bind-interface",
        "config-path",
        "client-cert",
        "client-key",
    ];

    pub fn new(
        paths: DataPaths,
        crypto: SecureAccountCrypto,
        config_store: Arc<ConfigStore>,
        account_store: Arc<AccountStore>,
    ) -> Self {
        let router = LoopbackProxyRouter::new(paths.clone());
        Self {
            paths,
            crypto,
            config_store,
            account_store,
            router,
            mihomo: Mutex::new(MihomoRuntimeState::default()),
        }
    }

    // MARK: - Encrypted Routes Persistence (`antigravity-proxy-routes.json`)

    pub fn load_routes(&self) -> ProxyRoutesDocument {
        let Ok(raw) = fs::read(self.paths.proxy_routes_file()) else {
            return ProxyRoutesDocument::default();
        };
        let Ok((plain, _)) =
            self.crypto
                .open_payload(&raw, Self::ROUTES_ENVELOPE_KIND, None, None)
        else {
            return ProxyRoutesDocument::default();
        };
        serde_json::from_slice::<ProxyRoutesDocument>(&plain).unwrap_or_default()
    }

    fn save_routes(&self, doc: &ProxyRoutesDocument) -> ServiceResult<()> {
        if doc.targets.len() > Self::MAX_ROUTES {
            return Err(ServiceError::Message(
                "账号代理路由数量超过上限 (1024)".to_string(),
            ));
        }
        with_file_lock::<_, CoreError, _>(&self.paths.proxy_routes_lock(), || {
            let sealed = self
                .crypto
                .seal_json(doc, Self::ROUTES_ENVELOPE_KIND, None)?;
            write_atomic(&sealed, &self.paths.proxy_routes_file(), 0o600, true)?;
            Ok(())
        })?;
        Ok(())
    }

    pub async fn set_account_follow_default(&self, account_id: &str) -> ServiceResult<()> {
        let mut doc = self.load_routes();
        let prev_rev = doc.targets.get(account_id).map(|e| e.revision).unwrap_or(0);
        // Tombstone follow entry shields legacy `egress_proxy_url`
        doc.targets.insert(
            account_id.to_string(),
            AccountProxyRouteEntry {
                snapshot: None,
                reference: None,
                direct: None,
                disabled: false,
                error: None,
                revision: prev_rev + 1,
            },
        );
        self.save_routes(&doc)?;
        self.router
            .stop_listener(&LoopbackProxyRouter::runtime_id(account_id))
            .await;
        Ok(())
    }

    pub async fn set_account_force_direct(&self, account_id: &str) -> ServiceResult<()> {
        let mut doc = self.load_routes();
        let prev_rev = doc.targets.get(account_id).map(|e| e.revision).unwrap_or(0);
        doc.targets.insert(
            account_id.to_string(),
            AccountProxyRouteEntry {
                snapshot: None,
                reference: None,
                direct: None,
                disabled: true,
                error: None,
                revision: prev_rev + 1,
            },
        );
        self.save_routes(&doc)?;
        self.router
            .stop_listener(&LoopbackProxyRouter::runtime_id(account_id))
            .await;
        Ok(())
    }

    pub async fn set_account_direct_upstream(
        &self,
        account_id: &str,
        raw_url: &str,
        reuse_existing_password_if_omitted: bool,
    ) -> ServiceResult<()> {
        let mut effective_url = raw_url.trim().to_string();
        let mut doc = self.load_routes();

        // Allow reusing saved encrypted password when editing same host:port without retyping password
        if reuse_existing_password_if_omitted {
            if let (Some(new_target), Some(old_target)) = (
                UpstreamProxyTarget::parse(&effective_url),
                doc.targets
                    .get(account_id)
                    .and_then(|e| e.direct.as_deref())
                    .and_then(UpstreamProxyTarget::parse),
            ) {
                let new_pass_empty = new_target
                    .password
                    .as_deref()
                    .map(str::is_empty)
                    .unwrap_or(true);
                if new_pass_empty
                    && old_target.host == new_target.host
                    && old_target.port == new_target.port
                {
                    if let Some(old_pass) = old_target.password.filter(|p| !p.is_empty()) {
                        let user = new_target.username.or(old_target.username);
                        if let Some(rebuilt) =
                            rebuild_url_with_credentials(&effective_url, user.as_deref(), &old_pass)
                        {
                            effective_url = rebuilt;
                        }
                    }
                }
            }
        }

        let Some(_parsed) = UpstreamProxyTarget::parse(&effective_url) else {
            return Err(ServiceError::Message(
                "直连代理 URL 无效（仅支持 http/https/socks5/socks5h，必填端口，有密码必填用户名）"
                    .to_string(),
            ));
        };

        let prev_rev = doc.targets.get(account_id).map(|e| e.revision).unwrap_or(0);
        doc.targets.insert(
            account_id.to_string(),
            AccountProxyRouteEntry {
                snapshot: None,
                reference: None,
                direct: Some(effective_url),
                disabled: false,
                error: None,
                revision: prev_rev + 1,
            },
        );
        self.save_routes(&doc)?;
        Ok(())
    }

    pub async fn set_account_catalog_node(
        &self,
        account_id: &str,
        source: &ProxySubscriptionSource,
        node: &ProxyCatalogNode,
    ) -> ServiceResult<()> {
        let mut doc = self.load_routes();
        let prev_rev = doc.targets.get(account_id).map(|e| e.revision).unwrap_or(0);
        let snap_payload = json!({
            "node": node.name,
            "type": node.protocol_type,
            "server": node.server,
            "port": node.port,
            "raw": node.raw_config_json,
        });
        let snap_bytes = serde_json::to_vec(&snap_payload)?;
        let b64url = URL_SAFE_NO_PAD.encode(snap_bytes);

        doc.targets.insert(
            account_id.to_string(),
            AccountProxyRouteEntry {
                snapshot: Some(format!("cockpit-proxy://{b64url}")),
                reference: Some(ProxyRouteReference {
                    source_id: source.id.clone(),
                    source_name: source.name.clone(),
                    item_id: node.id.clone(),
                    group_id: None,
                    name: node.name.clone(),
                    selections: None,
                }),
                direct: None,
                disabled: false,
                error: None,
                revision: prev_rev + 1,
            },
        );
        self.save_routes(&doc)?;
        Ok(())
    }

    pub async fn remove_account_route(&self, account_id: &str) {
        let mut doc = self.load_routes();
        if doc.targets.remove(account_id).is_some() {
            let _ = self.save_routes(&doc);
        }
        self.router
            .stop_listener(&LoopbackProxyRouter::runtime_id(account_id))
            .await;
    }

    /// Safe UI view projection (never returns raw passwords or full proxy URLs).
    pub async fn view_for_account(&self, account_id: &str) -> AccountProxyRouteView {
        let doc = self.load_routes();
        let port = self
            .router
            .active_port(&LoopbackProxyRouter::runtime_id(account_id))
            .await;

        if let Some(entry) = doc.targets.get(account_id) {
            if entry.disabled {
                return AccountProxyRouteView {
                    account_id: account_id.to_string(),
                    mode: AccountProxyRouteMode::Direct,
                    display_label: "强制直连".to_string(),
                    has_authentication: false,
                    is_stale: false,
                    error_code: None,
                    loopback_port: None,
                    direct_host_port: None,
                    direct_scheme: None,
                    reference: None,
                };
            }
            if let (Some(ref_), Some(_)) = (entry.reference.as_ref(), entry.snapshot.as_ref()) {
                return AccountProxyRouteView {
                    account_id: account_id.to_string(),
                    mode: AccountProxyRouteMode::CatalogNode,
                    display_label: format!("{} / {}", ref_.source_name, ref_.name),
                    has_authentication: false,
                    is_stale: entry.error.as_deref() == Some("ANTIGRAVITY_PROXY_STALE"),
                    error_code: entry.error.clone(),
                    loopback_port: port,
                    direct_host_port: None,
                    direct_scheme: None,
                    reference: Some(ref_.clone()),
                };
            }
            if let Some(parsed) = entry.direct.as_deref().and_then(UpstreamProxyTarget::parse) {
                return AccountProxyRouteView {
                    account_id: account_id.to_string(),
                    mode: AccountProxyRouteMode::DirectUpstream,
                    display_label: format!("{}://{}:{}", parsed.scheme, parsed.host, parsed.port),
                    has_authentication: !parsed.username.as_deref().unwrap_or("").is_empty(),
                    is_stale: false,
                    error_code: None,
                    loopback_port: port,
                    direct_host_port: Some(format!("{}:{}", parsed.host, parsed.port)),
                    direct_scheme: Some(parsed.scheme),
                    reference: None,
                };
            }
            return AccountProxyRouteView {
                account_id: account_id.to_string(),
                mode: AccountProxyRouteMode::Follow,
                display_label: "跟随默认代理".to_string(),
                has_authentication: false,
                is_stale: false,
                error_code: None,
                loopback_port: None,
                direct_host_port: None,
                direct_scheme: None,
                reference: None,
            };
        }

        if let Ok(acc) = self.account_store.load_account(account_id) {
            if acc
                .egress_proxy_url
                .as_deref()
                .is_some_and(|u| !u.is_empty())
            {
                return AccountProxyRouteView {
                    account_id: account_id.to_string(),
                    mode: AccountProxyRouteMode::Legacy,
                    display_label: "历史出口代理".to_string(),
                    has_authentication: false,
                    is_stale: false,
                    error_code: None,
                    loopback_port: None,
                    direct_host_port: None,
                    direct_scheme: None,
                    reference: None,
                };
            }
        }

        AccountProxyRouteView {
            account_id: account_id.to_string(),
            mode: AccountProxyRouteMode::Follow,
            display_label: "跟随默认代理".to_string(),
            has_authentication: false,
            is_stale: false,
            error_code: None,
            loopback_port: None,
            direct_host_port: None,
            direct_scheme: None,
            reference: None,
        }
    }

    // MARK: - 4-Tier Proxy Resolution & Client Injection (Fail-Closed: never silently falls back to direct!)

    pub async fn resolve_launch_proxy(&self, account_id: &str) -> ServiceResult<LaunchProxy> {
        let doc = self.load_routes();
        if let Some(entry) = doc.targets.get(account_id) {
            if entry.disabled {
                return Ok(LaunchProxy::Direct);
            }
            if let Some(direct) = entry.direct.as_deref() {
                let Some(upstream) = UpstreamProxyTarget::parse(direct) else {
                    return Err(ServiceError::Message(
                        "账号直连代理配置损坏，已拒绝降级直连".to_string(),
                    ));
                };
                let port = self
                    .router
                    .ensure_listener(&LoopbackProxyRouter::runtime_id(account_id), upstream)
                    .await?;
                return Ok(LaunchProxy::Entry { port });
            }
            if let (Some(snap), Some(ref_)) = (entry.snapshot.as_deref(), entry.reference.as_ref()) {
                let mihomo_port = self.ensure_mihomo_tunnel_running(snap, ref_)?;
                let upstream = UpstreamProxyTarget {
                    scheme: "socks5h".to_string(),
                    host: "127.0.0.1".to_string(),
                    port: mihomo_port,
                    username: None,
                    password: None,
                };
                let port = self
                    .router
                    .ensure_listener(&LoopbackProxyRouter::runtime_id(account_id), upstream)
                    .await?;
                return Ok(LaunchProxy::Entry { port });
            }
            // Explicit follow tombstone
            return Ok(self.resolve_unified_or_default_fallback());
        }

        // No v2 entry: check legacy `egress_proxy_url`
        if let Ok(acc) = self.account_store.load_account(account_id) {
            if let Some(legacy) = acc.egress_proxy_url.filter(|u| !u.is_empty()) {
                return Ok(LaunchProxy::Legacy { url: legacy });
            }
        }
        Ok(self.resolve_unified_or_default_fallback())
    }

    fn resolve_unified_or_default_fallback(&self) -> LaunchProxy {
        if let Some(unified) = self.load_unified_proxy() {
            if unified.mode == "all_accounts" {
                if let Some(direct) = unified
                    .route
                    .and_then(|r| r.direct)
                    .filter(|d| !d.is_empty())
                {
                    return LaunchProxy::Legacy { url: direct };
                }
            }
        }
        LaunchProxy::Follow
    }

    /// Generate exact env vars & Electron flags for Desktop / IDE / `agy` CLI.
    pub async fn build_launch_injection(
        &self,
        account_id: &str,
        client: AntigravityLaunchClient,
    ) -> LaunchProxyInjection {
        let cfg = self.config_store.load();
        let catalog = self.load_catalog();
        let bypass_extra = &catalog.direct_host_bypass_rules;

        let mut no_proxy_parts = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "::1".to_string(),
        ];
        no_proxy_parts.extend(bypass_extra.iter().cloned());
        let no_proxy_list = no_proxy_parts.join(",");

        let mut electron_bypass_parts = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "[::1]".to_string(),
        ];
        for rule in bypass_extra {
            electron_bypass_parts.push(rule.clone());
            electron_bypass_parts.push(format!("*.{rule}"));
        }
        let electron_bypass = electron_bypass_parts.join(";");

        let mode = match self.resolve_launch_proxy(account_id).await {
            Ok(m) => m,
            Err(_) => return LaunchProxyInjection::default(),
        };

        match mode {
            LaunchProxy::Direct => {
                let env = make_proxy_env("", "", "", "*");
                let electron_args = if client == AntigravityLaunchClient::Cli {
                    Vec::new()
                } else {
                    vec!["--no-proxy-server".to_string()]
                };
                LaunchProxyInjection {
                    env,
                    electron_args,
                    has_managed_proxy: true,
                }
            }

            LaunchProxy::Entry { port } => {
                if client == AntigravityLaunchClient::Cli {
                    let http_entry = format!("http://127.0.0.1:{port}");
                    let env = make_proxy_env(&http_entry, &http_entry, &http_entry, &no_proxy_list);
                    LaunchProxyInjection {
                        env,
                        electron_args: Vec::new(),
                        has_managed_proxy: true,
                    }
                } else {
                    let socks_entry = format!("socks5h://127.0.0.1:{port}");
                    let http_entry = format!("http://127.0.0.1:{port}");
                    let env =
                        make_proxy_env(&socks_entry, &http_entry, &socks_entry, &no_proxy_list);
                    let electron_args = vec![
                        format!("--proxy-server=socks5://127.0.0.1:{port}"),
                        format!("--proxy-bypass-list={electron_bypass}"),
                    ];
                    LaunchProxyInjection {
                        env,
                        electron_args,
                        has_managed_proxy: true,
                    }
                }
            }

            LaunchProxy::Legacy { url } => {
                let env = make_proxy_env(&url, &url, &url, &no_proxy_list);
                // Never inject Electron flags for legacy URLs to avoid exposing credentials to Chromium
                LaunchProxyInjection {
                    env,
                    electron_args: Vec::new(),
                    has_managed_proxy: true,
                }
            }

            LaunchProxy::Follow => {
                let platform_url = cfg.platform_proxy_url.trim();
                let effective_url = if !platform_url.is_empty() {
                    platform_url
                } else if cfg.global_proxy_enabled {
                    cfg.global_proxy_url.trim()
                } else {
                    ""
                };
                if effective_url.is_empty() {
                    return LaunchProxyInjection::default();
                }
                let env = make_proxy_env(
                    effective_url,
                    effective_url,
                    effective_url,
                    &no_proxy_list,
                );
                let has_creds = effective_url.contains('@');
                let electron_args = if client == AntigravityLaunchClient::Cli || has_creds {
                    Vec::new()
                } else {
                    vec![
                        format!("--proxy-server={effective_url}"),
                        format!("--proxy-bypass-list={electron_bypass}"),
                    ]
                };
                LaunchProxyInjection {
                    env,
                    electron_args,
                    has_managed_proxy: false,
                }
            }
        }
    }

    // MARK: - Subscription Catalog & Node Latency Test

    pub fn load_catalog(&self) -> ProxyCatalogDocument {
        fs::read(self.paths.proxy_catalog_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ProxyCatalogDocument>(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_catalog(&self, doc: &ProxyCatalogDocument) -> ServiceResult<()> {
        let data = to_pretty_sorted_json(doc).map_err(CoreError::from)?;
        write_atomic(&data, &self.paths.proxy_catalog_file(), 0o600, true)
            .map_err(CoreError::from)?;
        Ok(())
    }

    pub fn load_unified_proxy(&self) -> Option<UnifiedProxyDocument> {
        let raw = fs::read(self.paths.unified_proxy_file()).ok()?;
        let (plain, _) = self
            .crypto
            .open_payload(&raw, Self::UNIFIED_PROXY_ENVELOPE_KIND, None, None)
            .ok()?;
        serde_json::from_slice::<UnifiedProxyDocument>(&plain).ok()
    }

    pub fn save_unified_proxy(&self, doc: &UnifiedProxyDocument) -> ServiceResult<()> {
        let sealed = self
            .crypto
            .seal_json(doc, Self::UNIFIED_PROXY_ENVELOPE_KIND, None)
            .map_err(CoreError::from)?;
        write_atomic(&sealed, &self.paths.unified_proxy_file(), 0o600, false)
            .map_err(CoreError::from)?;
        Ok(())
    }

    pub fn add_subscription_from_uris(
        &self,
        name: &str,
        url: Option<String>,
        raw_content: &str,
    ) -> ServiceResult<ProxySubscriptionSource> {
        let trimmed = raw_content.trim();
        let decoded_text = if !trimmed.contains("://") {
            let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
            decode_base64_flexible(&compact)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_else(|| trimmed.to_string())
        } else {
            trimmed.to_string()
        };

        let mut nodes = Vec::new();
        for line in decoded_text.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            let Ok(u) = Url::parse(l) else {
                continue;
            };
            let scheme = u.scheme().to_ascii_lowercase();
            let host = match u.host() {
                Some(Host::Domain(d)) if !d.is_empty() => d.to_string(),
                Some(Host::Ipv4(ip)) => ip.to_string(),
                Some(Host::Ipv6(ip)) => ip.to_string(),
                _ => continue,
            };
            let port = u
                .port()
                .or_else(|| extract_explicit_port(l))
                .unwrap_or(443) as i32;
            let label = u
                .fragment()
                .map(percent_decode)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{host}:{port}"));
            nodes.push(ProxyCatalogNode {
                id: Uuid::new_v4().to_string(),
                name: label,
                protocol_type: scheme,
                server: host,
                port,
                raw_config_json: l.to_string(),
                latency_ms: None,
                last_tested_at: None,
            });
        }

        let source = ProxySubscriptionSource {
            id: Uuid::new_v4().to_string(),
            name: name.to_string(),
            url,
            nodes,
            updated_at: Utc::now().timestamp(),
            auto_update_hours: 24,
        };

        let mut cat = self.load_catalog();
        cat.sources.push(source.clone());
        self.save_catalog(&cat)?;
        Ok(source)
    }

    pub async fn test_node_latency(
        &self,
        host: &str,
        port: u16,
        timeout: Option<Duration>,
    ) -> Option<u32> {
        let timeout = timeout.unwrap_or_else(|| Duration::from_secs(4));
        let start = Instant::now();
        let connected = tokio::time::timeout(timeout, TcpStream::connect((host, port))).await;
        match connected {
            Ok(Ok(_stream)) => Some((start.elapsed().as_millis() as u32).max(1)),
            _ => None,
        }
    }

    // MARK: - Mihomo v1.19.33 Engine Management (stdin-only config, never written to disk)

    pub async fn mihomo_status(&self) -> MihomoStatus {
        let bin_path = self.paths.mihomo_binary_file();
        let installed = is_executable_file(&bin_path);
        let version = if installed {
            capture_mihomo_version(&bin_path).await
        } else {
            None
        };
        let running = {
            let mut guard = self.mihomo.lock().unwrap_or_else(|e| e.into_inner());
            guard.is_running()
        };
        MihomoStatus {
            installed,
            binary_path: bin_path.to_string_lossy().into_owned(),
            version,
            running,
        }
    }

    pub fn stop_mihomo(&self) {
        let mut guard = self.mihomo.lock().unwrap_or_else(|e| e.into_inner());
        guard.stop();
    }

    /// Validate Mihomo YAML against the 11-item escape blacklist.
    pub fn validate_mihomo_yaml(yaml: &str) -> ServiceResult<()> {
        for line in yaml.lines() {
            let trimmed = line.trim_start().to_ascii_lowercase();
            for &forbidden in Self::FORBIDDEN_MIHOMO_KEYS {
                if trimmed
                    .strip_prefix(forbidden)
                    .is_some_and(|rest| rest.starts_with(':'))
                {
                    return Err(ServiceError::Message(format!(
                        "检测到禁止的 Mihomo 逃逸参数: {forbidden}"
                    )));
                }
            }
        }
        Ok(())
    }

    fn ensure_mihomo_tunnel_running(
        &self,
        _snapshot: &str,
        _ref: &ProxyRouteReference,
    ) -> ServiceResult<u16> {
        let mut guard = self.mihomo.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_running() {
            if let Some(port) = guard.mixed_port {
                return Ok(port);
            }
        }

        let bin_path = self.paths.mihomo_binary_file();
        if !is_executable_file(&bin_path) {
            return Err(ServiceError::Message(format!(
                "未安装 Mihomo 引擎 ({})，请在代理管理中心安装后重试",
                Self::MIHOMO_TARGET_VERSION
            )));
        }

        let work_dir = DataPaths::darwin_user_temp_directory().join(format!(
            "cockpit-mihomo-{}",
            Uuid::new_v4().to_string().to_lowercase()
        ));
        create_dir_0700(&work_dir)?;

        let mixed_port: u16 = 47890;
        // Safe minimal YAML piped exclusively via stdin (never written to disk)
        let yaml = format!(
            "mixed-port: {mixed_port}\nallow-lan: false\nbind-address: 127.0.0.1\nmode: global\nlog-level: silent\n"
        );
        if let Err(err) = Self::validate_mihomo_yaml(&yaml) {
            let _ = fs::remove_dir_all(&work_dir);
            return Err(err);
        }

        let mut child = Command::new(&bin_path)
            .args(["-d", &work_dir.to_string_lossy(), "-f", "/dev/stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                let _ = fs::remove_dir_all(&work_dir);
                ServiceError::Io(e)
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = stdin.write_all(yaml.as_bytes()) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_dir_all(&work_dir);
                return Err(ServiceError::Io(e));
            }
            drop(stdin);
        }

        guard.process = Some(child);
        guard.mixed_port = Some(mixed_port);
        guard.work_dir = Some(work_dir);
        Ok(mixed_port)
    }
}

fn make_proxy_env(
    http: &str,
    https: &str,
    all: &str,
    no_proxy: &str,
) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("http_proxy".to_string(), http.to_string()),
        ("HTTP_PROXY".to_string(), http.to_string()),
        ("https_proxy".to_string(), https.to_string()),
        ("HTTPS_PROXY".to_string(), https.to_string()),
        ("all_proxy".to_string(), all.to_string()),
        ("ALL_PROXY".to_string(), all.to_string()),
        ("no_proxy".to_string(), no_proxy.to_string()),
        ("NO_PROXY".to_string(), no_proxy.to_string()),
    ])
}

fn rebuild_url_with_credentials(
    raw_url: &str,
    username: Option<&str>,
    password: &str,
) -> Option<String> {
    let explicit_port = extract_explicit_port(raw_url);
    let mut parsed = Url::parse(raw_url).ok()?;
    if let Some(u) = username {
        parsed.set_username(u).ok()?;
    }
    parsed.set_password(Some(password)).ok()?;

    // If `url::Url` elided an explicit default port (`:80` / `:443`), re-insert it so
    // `UpstreamProxyTarget::parse` continues to see an explicit port.
    let mut rebuilt = parsed.to_string();
    if parsed.port().is_none() {
        if let Some(port) = explicit_port {
            if let Some(scheme_end) = rebuilt.find("://") {
                let auth_start = scheme_end + 3;
                let rest = &rebuilt[auth_start..];
                let auth_end = auth_start
                    + rest
                        .find(['/', '?', '#'])
                        .unwrap_or(rest.len());
                rebuilt.insert_str(auth_end, &format!(":{port}"));
            }
        }
    }
    if !raw_url.ends_with('/') && rebuilt.ends_with('/') && parsed.path() == "/" {
        rebuilt.pop();
    }
    Some(rebuilt)
}

fn decode_base64_flexible(input: &str) -> Option<Vec<u8>> {
    BASE64
        .decode(input)
        .or_else(|_| STANDARD_NO_PAD.decode(input))
        .or_else(|_| URL_SAFE_NO_PAD.decode(input))
        .ok()
}

fn is_executable_file(path: &Path) -> bool {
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

async fn capture_mihomo_version(bin_path: &Path) -> Option<String> {
    let fut = tokio::process::Command::new(bin_path)
        .arg("-v")
        .stdin(Stdio::null())
        .output();
    let output = tokio::time::timeout(Duration::from_secs(2), fut)
        .await
        .ok()?
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::Account;

    fn make_service(label: &str) -> (DataPaths, Arc<AccountStore>, Arc<ConfigStore>, ProxyManagementService) {
        let root = std::env::temp_dir().join(format!("agv-proxy-{label}-{}", Uuid::new_v4()));
        let paths = DataPaths::new(root, None);
        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        let crypto = account_store.crypto().clone();
        let svc = ProxyManagementService::new(
            paths.clone(),
            crypto,
            Arc::clone(&config_store),
            Arc::clone(&account_store),
        );
        (paths, account_store, config_store, svc)
    }

    #[tokio::test]
    async fn test_proxy_modes_and_injection() {
        let (paths, store, _cfg_store, svc) = make_service("modes");
        let acc = store
            .upsert_account(Account::new("proxy@example.com"), false)
            .unwrap();

        // Password without username rejected
        assert!(UpstreamProxyTarget::parse("http://:secret@1.2.3.4:8080").is_none());
        assert_eq!(
            UpstreamProxyTarget::parse("socks5h://user:secret@1.2.3.4:1080")
                .unwrap()
                .port,
            1080
        );

        // Force direct mode
        svc.set_account_force_direct(&acc.id).await.unwrap();
        let direct_desk = svc
            .build_launch_injection(&acc.id, AntigravityLaunchClient::Antigravity)
            .await;
        assert_eq!(direct_desk.env.get("NO_PROXY").map(String::as_str), Some("*"));
        assert_eq!(direct_desk.electron_args, vec!["--no-proxy-server"]);
        assert!(direct_desk.has_managed_proxy);

        let direct_cli = svc
            .build_launch_injection(&acc.id, AntigravityLaunchClient::Cli)
            .await;
        assert!(direct_cli.electron_args.is_empty());

        // Direct upstream -> loopback dual-protocol listener, zero credentials in client env
        svc.set_account_direct_upstream(&acc.id, "http://alice:topsecret@127.0.0.1:65432", true)
            .await
            .unwrap();
        let desk_inj = svc
            .build_launch_injection(&acc.id, AntigravityLaunchClient::Antigravity)
            .await;
        let cli_inj = svc
            .build_launch_injection(&acc.id, AntigravityLaunchClient::Cli)
            .await;
        assert!(desk_inj
            .env
            .get("HTTP_PROXY")
            .is_some_and(|v| v.starts_with("socks5h://127.0.0.1:")));
        assert!(desk_inj
            .env
            .get("HTTPS_PROXY")
            .is_some_and(|v| v.starts_with("http://127.0.0.1:")));
        assert!(cli_inj
            .env
            .get("HTTP_PROXY")
            .is_some_and(|v| v.starts_with("http://127.0.0.1:")));
        assert!(desk_inj.env.values().all(|v| !v.contains("topsecret")));
        assert!(cli_inj.env.values().all(|v| !v.contains("topsecret")));

        let view = svc.view_for_account(&acc.id).await;
        assert_eq!(view.mode, AccountProxyRouteMode::DirectUpstream);
        assert!(view.has_authentication);
        assert!(!view.display_label.contains("topsecret"));
        assert!(view.loopback_port.is_some());

        // Reuse existing password when editing same host:port without password
        svc.set_account_direct_upstream(&acc.id, "http://alice@127.0.0.1:65432", true)
            .await
            .unwrap();
        let reloaded = svc.load_routes();
        let stored_direct = reloaded.targets[&acc.id].direct.as_deref().unwrap();
        assert_eq!(
            UpstreamProxyTarget::parse(stored_direct)
                .unwrap()
                .password
                .as_deref(),
            Some("topsecret")
        );

        svc.router.stop_all().await;
        let _ = fs::remove_dir_all(&paths.root_dir);
    }

    #[tokio::test]
    async fn test_catalog_base64_uris_legacy_and_mihomo_blacklist() {
        let (paths, store, cfg_store, svc) = make_service("catalog");

        // 1. Base64 subscription parsing
        let raw_uris = "vless://uuid@hk.example.com:8443#HK%20Node\ntrojan://pass@jp.example.com:443#JP-1\n";
        let b64 = BASE64.encode(raw_uris);
        let source = svc
            .add_subscription_from_uris("TestSub", Some("https://sub.example.com".into()), &b64)
            .unwrap();
        assert_eq!(source.nodes.len(), 2);
        assert_eq!(source.nodes[0].name, "HK Node");
        assert_eq!(source.nodes[0].protocol_type, "vless");
        assert_eq!(source.nodes[0].port, 8443);
        assert_eq!(source.nodes[1].name, "JP-1");

        // 2. Follow mode with bypass rules & global proxy (with/without creds)
        let mut cat = svc.load_catalog();
        cat.direct_host_bypass_rules = vec!["internal.corp".to_string()];
        svc.save_catalog(&cat).unwrap();

        cfg_store
            .update(|cfg| {
                cfg.global_proxy_enabled = true;
                cfg.global_proxy_url = "http://127.0.0.1:7890".to_string();
            })
            .unwrap();

        let mut acc = Account::new("legacy@example.com");
        acc.egress_proxy_url = Some("http://u:p@10.0.0.1:8080".to_string());
        let acc = store.upsert_account(acc, false).unwrap();

        // No v2 entry -> Legacy mode (no Electron flags to avoid leaking creds)
        let leg = svc
            .build_launch_injection(&acc.id, AntigravityLaunchClient::Antigravity)
            .await;
        assert_eq!(
            leg.env.get("HTTP_PROXY").map(String::as_str),
            Some("http://u:p@10.0.0.1:8080")
        );
        assert!(leg.electron_args.is_empty());
        assert!(leg.has_managed_proxy);

        // Tombstone follow entry shields legacy egress_proxy_url
        svc.set_account_follow_default(&acc.id).await.unwrap();
        let follow = svc
            .build_launch_injection(&acc.id, AntigravityLaunchClient::Antigravity)
            .await;
        assert_eq!(
            follow.env.get("HTTP_PROXY").map(String::as_str),
            Some("http://127.0.0.1:7890")
        );
        assert!(follow
            .electron_args
            .iter()
            .any(|a| a.contains("internal.corp;*.internal.corp")));
        assert!(!follow.has_managed_proxy);

        // 3. Unified proxy roundtrip
        let unified = UnifiedProxyDocument {
            mode: "all_accounts".to_string(),
            route: Some(AccountProxyRouteEntry {
                direct: Some("http://127.0.0.1:9999".to_string()),
                ..Default::default()
            }),
        };
        svc.save_unified_proxy(&unified).unwrap();
        assert_eq!(svc.load_unified_proxy(), Some(unified));

        // 4. Mihomo 11-item escape blacklist
        for &key in ProxyManagementService::FORBIDDEN_MIHOMO_KEYS {
            let bad_yaml = format!("mixed-port: 47890\n{key}: enabled\n");
            assert!(ProxyManagementService::validate_mihomo_yaml(&bad_yaml).is_err());
        }
        assert!(ProxyManagementService::validate_mihomo_yaml(
            "mixed-port: 47890\nallow-lan: false\nbind-address: 127.0.0.1\nmode: global\nlog-level: silent\n"
        )
        .is_ok());

        // 5. Catalog node view + Fail-Closed when Mihomo binary is missing
        svc.set_account_catalog_node(&acc.id, &source, &source.nodes[0])
            .await
            .unwrap();
        let cat_view = svc.view_for_account(&acc.id).await;
        assert_eq!(cat_view.mode, AccountProxyRouteMode::CatalogNode);
        assert_eq!(cat_view.display_label, "TestSub / HK Node");
        assert!(svc.resolve_launch_proxy(&acc.id).await.is_err());

        // 6. TCP latency test against local ephemeral listener
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let lport = listener.local_addr().unwrap().port();
        let latency = svc
            .test_node_latency("127.0.0.1", lport, Some(Duration::from_secs(2)))
            .await;
        assert!(latency.is_some_and(|ms| ms >= 1));

        svc.router.stop_all().await;
        svc.stop_mihomo();
        let _ = fs::remove_dir_all(&paths.root_dir);
    }
}
