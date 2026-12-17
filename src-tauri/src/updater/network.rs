//! Network resolution for auto-updater:
//! 1. Respects `AppConfig.global_outbound_enabled`.
//! 2. 4-level proxy priority: custom updater proxy -> app global proxy -> system proxy -> direct.
//! 3. Two-phase mirror rewriting: manifest endpoints AND in-memory `Update.download_url` rewriting
//!    with automatic fallback to official GitHub Releases.

use antigravity_core::models::AppConfig;
use antigravity_services::network::GeminiSpeedTestService;
use url::Url;

use crate::updater::models::{GITHUB_DOWNLOAD_PREFIX, GITHUB_LATEST_MANIFEST_URL};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProxy {
    pub url: Option<Url>,
    pub summary: String,
}

/// Normalize a user-supplied proxy URL (e.g. `127.0.0.1:7897` -> `http://127.0.0.1:7897`).
pub fn parse_proxy_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("代理地址为空".to_string());
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = Url::parse(&with_scheme).map_err(|e| format!("代理地址格式无效: {e}"))?;
    match parsed.scheme() {
        "http" | "https" | "socks5" | "socks5h" => {}
        other => {
            return Err(format!(
                "不支持的代理协议 '{other}'（仅支持 http / https / socks5 / socks5h）"
            ))
        }
    }
    if parsed.host_str().is_none() {
        return Err("代理地址缺少主机名".to_string());
    }
    Ok(parsed)
}

/// Resolve outbound proxy following strict 4-tier precedence:
/// 1. `config.updater.custom_proxy_url`
/// 2. `config.global_proxy_enabled` + `config.global_proxy_url`
/// 3. OS system proxy (`scutil --proxy` on macOS, WinINET on Windows, or env vars)
/// 4. Direct connection
pub fn resolve_effective_proxy(config: &AppConfig) -> Result<ResolvedProxy, String> {
    // Tier 1: updater-specific custom proxy
    let custom = config.updater.custom_proxy_url.trim();
    if !custom.is_empty() {
        let url = parse_proxy_url(custom)?;
        let host_port = format_host_port(&url);
        return Ok(ResolvedProxy {
            url: Some(url),
            summary: format!("更新专用代理 {host_port}"),
        });
    }

    // Tier 2: app global proxy
    if config.global_proxy_enabled {
        let global = config.global_proxy_url.trim();
        if !global.is_empty() {
            let url = parse_proxy_url(global)?;
            let host_port = format_host_port(&url);
            return Ok(ResolvedProxy {
                url: Some(url),
                summary: format!("继承应用全局代理 {host_port}"),
            });
        }
    }

    // Tier 3: system proxy detection (macOS scutil / env / Windows WinINET)
    if let Some(sys_url) = detect_system_proxy_url() {
        let host_port = format_host_port(&sys_url);
        return Ok(ResolvedProxy {
            url: Some(sys_url),
            summary: format!("系统代理 {host_port}"),
        });
    }

    // Tier 4: direct
    Ok(ResolvedProxy {
        url: None,
        summary: "直连".to_string(),
    })
}

/// Best-effort proxy summary string for UI display (never fails).
pub fn describe_effective_proxy(config: &AppConfig) -> String {
    if !config.global_outbound_enabled {
        return "已关闭全局外连".to_string();
    }
    match resolve_effective_proxy(config) {
        Ok(res) => res.summary,
        Err(err) => format!("代理配置无效 ({err})"),
    }
}

fn format_host_port(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

fn detect_system_proxy_url() -> Option<Url> {
    if let Some(parsed) = GeminiSpeedTestService::detect_system_proxy_config() {
        let raw = format!("{}://{}:{}", parsed.scheme, parsed.host, parsed.port);
        if let Ok(url) = Url::parse(&raw) {
            return Some(url);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(url) = detect_windows_wininet_proxy() {
            return Some(url);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn detect_windows_wininet_proxy() -> Option<Url> {
    use std::process::Command;
    let out = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut enabled = false;
    let mut server: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("ProxyEnable") && trimmed.ends_with("0x1") {
            enabled = true;
        } else if trimmed.starts_with("ProxyServer") {
            if let Some(val) = trimmed.split_whitespace().last() {
                server = Some(val.to_string());
            }
        }
    }
    if !enabled {
        return None;
    }
    let raw_server = server?;
    // Handle `http=127.0.0.1:7890;https=127.0.0.1:7890` or plain `127.0.0.1:7890`
    let candidate = if raw_server.contains('=') {
        raw_server
            .split(';')
            .find_map(|part| part.strip_prefix("https=").or_else(|| part.strip_prefix("http=")))
            .unwrap_or(&raw_server)
    } else {
        raw_server.as_str()
    };
    parse_proxy_url(candidate).ok()
}

/// Validate and normalize an optional custom mirror prefix.
/// Only HTTPS prefixes are accepted (except localhost/127.0.0.1 in debug builds for mock testing).
pub fn normalize_mirror_prefix(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("镜像加速前缀格式无效: {e}"))?;
    let scheme = parsed.scheme();
    let is_local_debug = cfg!(debug_assertions)
        && scheme == "http"
        && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
    if scheme != "https" && !is_local_debug {
        return Err("镜像加速前缀仅支持 HTTPS 协议".to_string());
    }
    if parsed.host_str().is_none() {
        return Err("镜像加速前缀缺少主机名".to_string());
    }
    let normalized = trimmed.trim_end_matches('/').to_string();
    Ok(Some(normalized))
}

/// Rewrite a GitHub Releases URL through a validated mirror prefix:
/// e.g. `https://mirror.example.com` + `https://github.com/lubezhang/antigravity-view/releases/...`
///   -> `https://mirror.example.com/https://github.com/lubezhang/antigravity-view/releases/...`
///
/// Only rewrites URLs matching the whitelisted `lubezhang/antigravity-view` GitHub Releases base.
pub fn rewrite_github_url_with_mirror(original: &Url, mirror_prefix: &str) -> Option<Url> {
    let orig_str = original.as_str();
    let allowed = orig_str == GITHUB_LATEST_MANIFEST_URL
        || orig_str.starts_with(GITHUB_DOWNLOAD_PREFIX);
    if !allowed {
        return None;
    }
    let prefix = normalize_mirror_prefix(mirror_prefix).ok().flatten()?;
    let combined = format!("{prefix}/{orig_str}");
    Url::parse(&combined).ok()
}

/// Build ordered manifest endpoint candidates:
/// - If `ANTIGRAVITY_VIEW_UPDATER_ENDPOINT` is set in debug builds, use it exclusively for local mock server testing.
/// - Otherwise, if a valid `custom_mirror_prefix` is configured, try `[mirror_manifest_url, github_manifest_url]`.
/// - Otherwise, use `[github_manifest_url]`.
pub fn build_manifest_endpoints(config: &AppConfig) -> Result<Vec<Url>, String> {
    #[cfg(debug_assertions)]
    if let Ok(override_ep) = std::env::var("ANTIGRAVITY_VIEW_UPDATER_ENDPOINT") {
        let trimmed = override_ep.trim();
        if !trimmed.is_empty() {
            let parsed =
                Url::parse(trimmed).map_err(|e| format!("调试更新端点 URL 无效: {e}"))?;
            return Ok(vec![parsed]);
        }
    }

    let official = Url::parse(GITHUB_LATEST_MANIFEST_URL)
        .map_err(|e| format!("内置官方更新清单地址无效: {e}"))?;
    let mut endpoints = Vec::with_capacity(2);

    if let Some(prefix) = normalize_mirror_prefix(&config.updater.custom_mirror_prefix)? {
        if let Some(mirrored) = rewrite_github_url_with_mirror(&official, &prefix) {
            endpoints.push(mirrored);
        }
    }
    endpoints.push(official);
    Ok(endpoints)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_priority_prefers_custom_over_global() {
        let mut cfg = AppConfig::default();
        cfg.global_proxy_enabled = true;
        cfg.global_proxy_url = "http://127.0.0.1:7890".into();
        cfg.updater.custom_proxy_url = "socks5://127.0.0.1:10808".into();

        let resolved = resolve_effective_proxy(&cfg).expect("resolve proxy");
        assert_eq!(
            resolved.url.as_ref().map(Url::as_str),
            Some("socks5://127.0.0.1:10808")
        );
        assert!(resolved.summary.contains("更新专用代理"));
    }

    #[test]
    fn proxy_inherits_global_when_custom_empty() {
        let mut cfg = AppConfig::default();
        cfg.global_proxy_enabled = true;
        cfg.global_proxy_url = "127.0.0.1:7897".into();

        let resolved = resolve_effective_proxy(&cfg).expect("resolve proxy");
        assert_eq!(
            resolved.url.as_ref().map(Url::as_str),
            Some("http://127.0.0.1:7897/")
        );
        assert!(resolved.summary.contains("继承应用全局代理"));
    }

    #[test]
    fn mirror_prefix_rejects_plain_http_in_non_localhost() {
        let err = normalize_mirror_prefix("http://evil.example.com").unwrap_err();
        assert!(err.contains("HTTPS"));
    }

    #[test]
    fn two_phase_mirror_rewrites_manifest_and_download_url() {
        let mut cfg = AppConfig::default();
        cfg.updater.custom_mirror_prefix = "https://ghproxy.example.com/".into();

        let endpoints = build_manifest_endpoints(&cfg).expect("build endpoints");
        assert_eq!(endpoints.len(), 2);
        assert_eq!(
            endpoints[0].as_str(),
            "https://ghproxy.example.com/https://github.com/lubezhang/antigravity-view/releases/latest/download/latest.json"
        );
        assert_eq!(endpoints[1].as_str(), GITHUB_LATEST_MANIFEST_URL);

        let pkg = Url::parse(
            "https://github.com/lubezhang/antigravity-view/releases/download/v0.8.0/AntigravityView-v0.8.0-macos-arm64.app.tar.gz",
        )
        .unwrap();
        let rewritten = rewrite_github_url_with_mirror(&pkg, &cfg.updater.custom_mirror_prefix)
            .expect("rewrite download url");
        assert_eq!(
            rewritten.as_str(),
            "https://ghproxy.example.com/https://github.com/lubezhang/antigravity-view/releases/download/v0.8.0/AntigravityView-v0.8.0-macos-arm64.app.tar.gz"
        );

        // Non-whitelisted arbitrary URL must NOT be rewritten
        let external = Url::parse("https://other.example.com/file.tar.gz").unwrap();
        assert!(rewrite_github_url_with_mirror(&external, "https://ghproxy.example.com").is_none());
    }
}
