//! 面向 Gemini / Antigravity 大模型流量特征的三层递进测速引擎。
//!
//! Matches `Sources/AntigravityServices/Network/GeminiSpeedTestService.swift`:
//! - System proxy detection (`scutil --proxy` on macOS + env fallback) & proxy process CPU check (>= 15% warning)
//! - Layer 1: 3-round short-connection IPv4 + dual-stack exit IP gate
//! - Layer 2: 1 or 2 rounds using `hyper` + `tokio-rustls` (with HTTP CONNECT / SOCKS5 proxy tunnel support)
//!   measuring DNS / TCP / TLS / TTFB, ALPN `protocol_name` (`h2` / `http/1.1`), and `reused_connection`,
//!   executing cold warmup GET + 150KB / 500KB / 1.5MB POST + 4x300KB concurrent burst + optional 512KB downlink
//! - Layer 3: `run_idle_keep_alive_probe` (`h2_pool_reuse` or `custom_delayed_endpoint`) with per-second tick & cancellation

use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
#[cfg(unix)]
use std::process::Stdio;
use std::sync::{Arc, Once, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use antigravity_core::models::{
    ConcurrencyBurstResult, EnvironmentGateResult, ExitIPStatus, GeminiSpeedTestConfig,
    GeminiSpeedTestPayloadBuilder, GeminiSpeedTestReport, GeminiSpeedTestScorer,
    IdleKeepAliveMode, IdleKeepAliveResult, ProxyProcessHealth, SpeedProbeMetrics,
    SpeedTestNetworkMode, SpeedTestProgressSnapshot, SpeedTestRoundResult, SpeedTestStage,
};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use bytes::Bytes;
use chrono::Utc;
use futures_util::future::join_all;
use http_body_util::{BodyExt, Full};
use hyper::client::conn::{http1, http2};
use hyper::header::{HeaderValue, ACCEPT, CONTENT_TYPE, HOST, USER_AGENT};
use hyper::{Method, Request, Uri};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_rustls::TlsConnector;
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

use crate::error::{ServiceError, ServiceResult};

const SPEEDTEST_USER_AGENT: &str = "AntigravityView-SpeedTest/1.0";
const KEEPALIVE_USER_AGENT: &str = "AntigravityView-KeepAlive/1.0";
const PROXY_PROCESS_KEYWORDS: &[&str] = &[
    "mihomo",
    "clash",
    "sing-box",
    "xray",
    "v2ray",
    "surge",
    "shadowrocket",
    "hysteria",
];

// MARK: - Proxy Configuration & macOS System Proxy Parsing

/// Parsed proxy endpoint used by the speed test HTTP/HTTPS/SOCKS5 dialer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedProxyConfig {
    /// `"http"` | `"https"` | `"socks5"` | `"socks5h"` | `"socks4"`
    pub scheme: String,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl ParsedProxyConfig {
    pub fn is_socks(&self) -> bool {
        self.scheme.to_ascii_lowercase().starts_with("socks")
    }

    pub fn to_proxy_url(&self) -> String {
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        match (&self.username, &self.password) {
            (Some(u), Some(p)) => format!("{}://{u}:{p}@{host}:{}", self.scheme, self.port),
            (Some(u), None) => format!("{}://{u}@{host}:{}", self.scheme, self.port),
            _ => format!("{}://{host}:{}", self.scheme, self.port),
        }
    }
}

/// Decoded macOS `scutil --proxy` settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemProxySettings {
    pub https: Option<(String, u16)>,
    pub http: Option<(String, u16)>,
    pub socks: Option<(String, u16)>,
}

impl SystemProxySettings {
    /// Format human-readable summary matching Swift `detectSystemProxySummary()`.
    pub fn summary(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some((host, port)) = &self.https {
            parts.push(format!("HTTPS {host}:{port}"));
        } else if let Some((host, port)) = &self.http {
            parts.push(format!("HTTP {host}:{port}"));
        }
        if let Some((host, port)) = &self.socks {
            let suffix = format!("{host}:{port}");
            if !parts.iter().any(|p| p.ends_with(&suffix)) {
                parts.push(format!("SOCKS5 {host}:{port}"));
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }

    /// Pick the preferred proxy endpoint for HTTPS/TLS probing.
    pub fn preferred_proxy(&self) -> Option<ParsedProxyConfig> {
        if let Some((host, port)) = &self.https {
            return Some(ParsedProxyConfig {
                scheme: "http".to_string(),
                host: host.clone(),
                port: *port,
                username: None,
                password: None,
            });
        }
        if let Some((host, port)) = &self.http {
            return Some(ParsedProxyConfig {
                scheme: "http".to_string(),
                host: host.clone(),
                port: *port,
                username: None,
                password: None,
            });
        }
        if let Some((host, port)) = &self.socks {
            return Some(ParsedProxyConfig {
                scheme: "socks5h".to_string(),
                host: host.clone(),
                port: *port,
                username: None,
                password: None,
            });
        }
        None
    }
}

/// 面向 Gemini / Antigravity 大模型流量特征的三层递进测速引擎。
#[derive(Debug, Clone, Default)]
pub struct GeminiSpeedTestService;

impl GeminiSpeedTestService {
    pub fn new() -> Self {
        Self
    }

    // MARK: - System Proxy & Process Inspection

    /// Parse `scutil --proxy` stdout into structured HTTPS / HTTP / SOCKS5 settings.
    pub fn parse_scutil_proxy_output(output: &str) -> SystemProxySettings {
        let mut map: HashMap<String, String> = HashMap::new();
        for line in output.lines() {
            let trimmed = line.trim();
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                if !key.is_empty() && !val.is_empty() && val != "{" && val != "}" {
                    map.insert(key.to_string(), val.to_string());
                }
            }
        }

        let extract = |enable_key: &str, host_key: &str, port_key: &str| -> Option<(String, u16)> {
            let enabled = map.get(enable_key)?.parse::<i32>().ok()?;
            if enabled != 1 {
                return None;
            }
            let host = map.get(host_key)?.trim().to_string();
            if host.is_empty() {
                return None;
            }
            let port = map.get(port_key)?.parse::<u16>().ok()?;
            (port > 0).then_some((host, port))
        };

        SystemProxySettings {
            https: extract("HTTPSEnable", "HTTPSProxy", "HTTPSPort"),
            http: extract("HTTPEnable", "HTTPProxy", "HTTPPort"),
            socks: extract("SOCKSEnable", "SOCKSProxy", "SOCKSPort"),
        }
    }

    /// Detect system proxy summary (`scutil --proxy` on macOS, falling back to proxy env vars).
    pub fn detect_system_proxy_summary() -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            if let Some(output) = run_fast_capture_sync("/usr/sbin/scutil", &["--proxy"], Duration::from_secs(3)) {
                let settings = Self::parse_scutil_proxy_output(&output);
                if let Some(summary) = settings.summary() {
                    return Some(summary);
                }
            }
        }
        let env: HashMap<String, String> = std::env::vars().collect();
        Self::detect_env_proxy_summary(&env)
    }

    /// Detect effective system proxy endpoint for outbound connections.
    pub fn detect_system_proxy_config() -> Option<ParsedProxyConfig> {
        #[cfg(target_os = "macos")]
        {
            if let Some(output) = run_fast_capture_sync("/usr/sbin/scutil", &["--proxy"], Duration::from_secs(3)) {
                let settings = Self::parse_scutil_proxy_output(&output);
                if let Some(cfg) = settings.preferred_proxy() {
                    return Some(cfg);
                }
            }
        }
        let env: HashMap<String, String> = std::env::vars().collect();
        Self::detect_env_proxy_config(&env)
    }

    pub fn detect_env_proxy_summary(env: &HashMap<String, String>) -> Option<String> {
        for key in [
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
            "HTTP_PROXY",
            "http_proxy",
        ] {
            if let Some(val) = env.get(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(format!("ENV({key}) {trimmed}"));
                }
            }
        }
        None
    }

    pub fn detect_env_proxy_config(env: &HashMap<String, String>) -> Option<ParsedProxyConfig> {
        for key in [
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
            "HTTP_PROXY",
            "http_proxy",
        ] {
            if let Some(val) = env.get(key) {
                if let Some(parsed) = Self::parse_custom_proxy(val) {
                    return Some(parsed);
                }
            }
        }
        None
    }

    /// Parse a user-supplied proxy URL (accepting bare `host:port`, `http://`, `https://`, `socks5://`, `socks5h://`).
    pub fn parse_custom_proxy(raw: &str) -> Option<ParsedProxyConfig> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let normalized = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("http://{trimmed}")
        };
        let url = Url::parse(&normalized).ok()?;
        let scheme = url.scheme().to_ascii_lowercase();
        let host = match url.host()? {
            Host::Domain(d) if !d.is_empty() => d.to_string(),
            Host::Ipv4(ip) => ip.to_string(),
            Host::Ipv6(ip) => ip.to_string(),
            _ => return None,
        };
        let port = url
            .port()
            .or_else(|| extract_explicit_port(&normalized))?;
        if port == 0 {
            return None;
        }
        let username = if url.username().is_empty() {
            None
        } else {
            Some(percent_decode(url.username()))
        };
        let password = url.password().map(percent_decode);
        Some(ParsedProxyConfig {
            scheme,
            host,
            port,
            username,
            password,
        })
    }

    /// Parse `/bin/ps -axo pid=,pcpu=,pmem=,comm=` output for local proxy kernel processes.
    pub fn parse_ps_proxy_processes(output: &str) -> Vec<ProxyProcessHealth> {
        let mut results = Vec::new();
        for raw_line in output.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split_whitespace();
            let Some(pid_str) = fields.next() else { continue };
            let Some(cpu_str) = fields.next() else { continue };
            let Some(mem_str) = fields.next() else { continue };
            let comm_rest: Vec<&str> = fields.collect();
            if comm_rest.is_empty() {
                continue;
            }
            let comm_path = comm_rest.join(" ");
            let (Ok(pid), Ok(cpu), Ok(mem)) = (
                pid_str.parse::<i32>(),
                cpu_str.parse::<f64>(),
                mem_str.parse::<f64>(),
            ) else {
                continue;
            };
            let base_name = std::path::Path::new(&comm_path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or(comm_path);
            let lower = base_name.to_ascii_lowercase();
            if PROXY_PROCESS_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
                results.push(ProxyProcessHealth {
                    process_name: base_name,
                    pid,
                    cpu_percent: cpu,
                    memory_percent: mem,
                });
            }
        }
        results.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        results
    }

    /// Inspect running local proxy kernel processes (`mihomo`, `clash`, `sing-box`, `xray`, `v2ray`, `surge`, `shadowrocket`, `hysteria`).
    pub fn inspect_local_proxy_processes() -> Vec<ProxyProcessHealth> {
        #[cfg(unix)]
        {
            if let Some(output) =
                run_fast_capture_sync("/bin/ps", &["-axo", "pid=,pcpu=,pmem=,comm="], Duration::from_secs(3))
            {
                return Self::parse_ps_proxy_processes(&output);
            }
        }
        // Fallback via sysinfo
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let total_mem = sys.total_memory().max(1) as f64;
        let mut results = Vec::new();
        for (pid, proc_) in sys.processes() {
            let name = proc_.name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            if PROXY_PROCESS_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
                results.push(ProxyProcessHealth {
                    process_name: name,
                    pid: pid.as_u32() as i32,
                    cpu_percent: proc_.cpu_usage() as f64,
                    memory_percent: (proc_.memory() as f64 / total_mem) * 100.0,
                });
            }
        }
        results.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        results
    }

    /// Resolve the active proxy endpoint for the given speed test configuration.
    pub fn resolve_effective_proxy(config: &GeminiSpeedTestConfig) -> Option<ParsedProxyConfig> {
        match config.network_mode {
            SpeedTestNetworkMode::Direct => None,
            SpeedTestNetworkMode::CustomProxy => Self::parse_custom_proxy(&config.custom_proxy_url),
            SpeedTestNetworkMode::SystemProxy => Self::detect_system_proxy_config(),
        }
    }

    // MARK: - Full Layer 1 + Layer 2 Speed Test

    /// 执行完整的第 1 层（出口安全门禁）+ 第 2 层（HTTP/2 热连接梯度上行 + 4 路并发 + 下行验证）测速。
    pub async fn run_full_test<F>(
        &self,
        config: GeminiSpeedTestConfig,
        cancel: CancellationToken,
        on_progress: F,
    ) -> ServiceResult<GeminiSpeedTestReport>
    where
        F: Fn(SpeedTestProgressSnapshot) + Send + Sync,
    {
        let started_at = Instant::now();
        let total_rounds: i32 = if config.stability_double_round { 2 } else { 1 };

        // Pre-build high-entropy JSON payloads once (not counted in network time)
        let payload_150kb = Bytes::from(GeminiSpeedTestPayloadBuilder::make_json_payload(
            153_600,
            0x150A_0001,
        ));
        let payload_500kb = Bytes::from(GeminiSpeedTestPayloadBuilder::make_json_payload(
            512_000,
            0x500B_0002,
        ));
        let payload_1500kb = Bytes::from(GeminiSpeedTestPayloadBuilder::make_json_payload(
            1_572_864,
            0x150C_0003,
        ));
        let concurrent_payloads: Vec<Bytes> = (0..4u64)
            .map(|idx| {
                Bytes::from(GeminiSpeedTestPayloadBuilder::make_json_payload(
                    307_200,
                    0x300D_0010 + idx,
                ))
            })
            .collect();

        // Layer 1: Environment & Exit IP Gate
        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::EnvironmentGate,
            round_index: 1,
            total_rounds,
            fraction_completed: 0.05,
            status_message: "正在检查本机代理内核与出口 IP 零漂移（IPv4 + 双栈）…".to_string(),
            partial_environment: None,
            partial_cold: None,
            partial_upload_150kb: None,
            partial_upload_500kb: None,
            partial_upload_1500kb: None,
            partial_concurrency: None,
            partial_downlink: None,
        });

        let env_result = self.run_environment_gate(&config, &cancel).await;
        check_cancelled(&cancel)?;

        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::ColdHandshake,
            round_index: 1,
            total_rounds,
            fraction_completed: 0.16,
            status_message: format!(
                "出口门禁完成（{} · {}），开始冷启动握手…",
                env_result.primary_exit_ip.as_deref().unwrap_or("未知"),
                env_result.ip_status.label()
            ),
            partial_environment: Some(env_result.clone()),
            partial_cold: None,
            partial_upload_150kb: None,
            partial_upload_500kb: None,
            partial_upload_1500kb: None,
            partial_concurrency: None,
            partial_downlink: None,
        });

        let effective_proxy = Self::resolve_effective_proxy(&config);
        let mut rounds = Vec::with_capacity(total_rounds as usize);
        for round_idx in 1..=total_rounds {
            check_cancelled(&cancel)?;
            let round_base_progress =
                0.16 + ((round_idx - 1) as f64) * (0.80 / (total_rounds as f64));
            let round_span = 0.80 / (total_rounds as f64);

            let round_result = self
                .run_single_core_round(
                    round_idx,
                    total_rounds,
                    &config,
                    effective_proxy.clone(),
                    &env_result,
                    payload_150kb.clone(),
                    payload_500kb.clone(),
                    payload_1500kb.clone(),
                    &concurrent_payloads,
                    round_base_progress,
                    round_span,
                    &cancel,
                    &on_progress,
                )
                .await?;
            rounds.push(round_result);
        }

        let last_round = rounds.last();
        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::Scoring,
            round_index: total_rounds,
            total_rounds,
            fraction_completed: 0.98,
            status_message: "正在汇总大模型体感评分与诊断结论…".to_string(),
            partial_environment: Some(env_result.clone()),
            partial_cold: last_round.map(|r| r.cold_handshake.clone()),
            partial_upload_150kb: last_round.map(|r| r.upload_150kb.clone()),
            partial_upload_500kb: last_round.map(|r| r.upload_500kb.clone()),
            partial_upload_1500kb: last_round.map(|r| r.upload_1500kb.clone()),
            partial_concurrency: last_round.map(|r| r.concurrency_burst.clone()),
            partial_downlink: last_round.and_then(|r| r.downlink_check.clone()),
        });

        let duration = started_at.elapsed().as_secs_f64();
        Ok(GeminiSpeedTestScorer::evaluate(
            config,
            env_result,
            rounds,
            duration,
        ))
    }

    // MARK: - Layer 3: Long Thinking Idle Keep-Alive Probe

    /// 第 3 层：长思考静默保活探测（排查 60s/90s 空闲断流）。
    pub async fn run_idle_keep_alive_probe<F>(
        &self,
        config: GeminiSpeedTestConfig,
        idle_duration_seconds: i32,
        custom_delayed_url: &str,
        cancel: CancellationToken,
        on_tick: F,
    ) -> ServiceResult<IdleKeepAliveResult>
    where
        F: Fn(i32, i32, String) + Send + Sync + 'static,
    {
        let clamped_idle = idle_duration_seconds.clamp(10, 180);
        let trimmed_custom = custom_delayed_url.trim();
        let effective_proxy = Self::resolve_effective_proxy(&config);
        let on_tick = Arc::new(on_tick);

        if !trimmed_custom.is_empty() {
            if let Ok(parsed_url) = Url::parse(trimmed_custom) {
                if parsed_url.scheme().starts_with("http") {
                    // 模式 B：自定义服务端延迟回包端点
                    let timeout = Duration::from_secs((clamped_idle + 30) as u64);
                    let probe_session = SpeedProbeSession::new(effective_proxy, timeout, 2);

                    on_tick(
                        0,
                        clamped_idle,
                        "已发起长等待请求，等待服务端静默回包…".to_string(),
                    );

                    let tick_cancel = cancel.child_token();
                    let tick_cb = Arc::clone(&on_tick);
                    let ticker = tokio::spawn(async move {
                        for sec in 1..=clamped_idle {
                            tokio::select! {
                                _ = tick_cancel.cancelled() => break,
                                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                                    tick_cb(
                                        sec,
                                        clamped_idle,
                                        format!("等待服务端延迟回包（已静默 {sec}s / {clamped_idle}s）…"),
                                    );
                                }
                            }
                        }
                    });

                    let probe = probe_session
                        .execute(
                            ProbeRequest {
                                url: parsed_url.as_str().to_string(),
                                method: Method::GET,
                                body: None,
                                content_type: None,
                                accept: None,
                                user_agent: KEEPALIVE_USER_AGENT.to_string(),
                                timeout,
                                payload_bytes: 0,
                                label: "自定义静默回包".to_string(),
                                estimated_tokens_label: None,
                                is_download: true,
                                force_close: false,
                            },
                            &cancel,
                        )
                        .await;
                    ticker.abort();
                    check_cancelled(&cancel)?;

                    let survived =
                        probe.succeeded && probe.total_seconds >= (clamped_idle as f64) * 0.5;
                    let detail = if probe.succeeded {
                        format!(
                            "长等待 {:.1}s 后完整收到 HTTP {} 响应，整条代理链保活正常。",
                            probe.total_seconds,
                            probe.http_status.unwrap_or(200)
                        )
                    } else {
                        format!(
                            "长等待中途连接异常中断（{}），代理链可能存在空闲超时掐断。",
                            probe.error_message.as_deref().unwrap_or("超时/断连")
                        )
                    };

                    return Ok(IdleKeepAliveResult {
                        mode: IdleKeepAliveMode::CustomDelayedEndpoint,
                        target_description: parsed_url.to_string(),
                        idle_duration_seconds: clamped_idle,
                        survived,
                        reused_connection: probe.reused_connection,
                        probe_latency_seconds: probe.total_seconds,
                        http_status: probe.http_status,
                        detail,
                        tested_at: Utc::now().timestamp(),
                    });
                }
            }
        }

        // 模式 A：零配置内置 HTTP/2 长连接池静默复用探测
        let req_timeout = Duration::from_secs_f64(config.request_timeout_seconds.max(15.0));
        let probe_session = SpeedProbeSession::new(effective_proxy, req_timeout, 1);

        on_tick(
            0,
            clamped_idle,
            format!("正在向 {} 建立 HTTP/2 长连接…", config.endpoint.host()),
        );

        let warm_timeout = Duration::from_secs_f64(config.request_timeout_seconds.max(12.0));
        let first_probe = probe_session
            .execute(
                ProbeRequest {
                    url: config.endpoint.warmup_url().to_string(),
                    method: Method::GET,
                    body: None,
                    content_type: None,
                    accept: None,
                    user_agent: KEEPALIVE_USER_AGENT.to_string(),
                    timeout: warm_timeout,
                    payload_bytes: 0,
                    label: "保活建连".to_string(),
                    estimated_tokens_label: None,
                    is_download: false,
                    force_close: false,
                },
                &cancel,
            )
            .await;
        check_cancelled(&cancel)?;

        if !first_probe.succeeded {
            return Ok(IdleKeepAliveResult {
                mode: IdleKeepAliveMode::Http2PoolReuse,
                target_description: config.endpoint.host().to_string(),
                idle_duration_seconds: clamped_idle,
                survived: false,
                reused_connection: false,
                probe_latency_seconds: first_probe.total_seconds,
                http_status: first_probe.http_status,
                detail: format!(
                    "初始建连失败：{}",
                    first_probe
                        .error_message
                        .as_deref()
                        .unwrap_or("无法连接到目标域名")
                ),
                tested_at: Utc::now().timestamp(),
            });
        }

        for sec in 1..=clamped_idle {
            tokio::select! {
                _ = cancel.cancelled() => {
                    return Err(ServiceError::Cancelled("长思考静默保活探测已取消".to_string()));
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    on_tick(
                        sec,
                        clamped_idle,
                        format!("保持连接静默不发包（{sec}s / {clamped_idle}s），模拟模型深度思考等待…"),
                    );
                }
            }
        }

        on_tick(
            clamped_idle,
            clamped_idle,
            "静默期结束，正在检测原连接是否仍存活可复用…".to_string(),
        );

        let follow_up = probe_session
            .execute(
                ProbeRequest {
                    url: config.endpoint.warmup_url().to_string(),
                    method: Method::GET,
                    body: None,
                    content_type: None,
                    accept: None,
                    user_agent: KEEPALIVE_USER_AGENT.to_string(),
                    timeout: warm_timeout,
                    payload_bytes: 0,
                    label: "静默后复用验证".to_string(),
                    estimated_tokens_label: None,
                    is_download: false,
                    force_close: false,
                },
                &cancel,
            )
            .await;
        check_cancelled(&cancel)?;

        let survived = follow_up.succeeded && follow_up.reused_connection;
        let detail = if survived {
            format!(
                "静默 {}s 后原 {} 长连接依然存活（复用响应 {:.2}s，无重建握手），长思考阶段不易发生静默断流。",
                clamped_idle,
                follow_up.protocol_name.as_deref().unwrap_or("HTTP/2"),
                follow_up.total_seconds
            )
        } else if follow_up.succeeded {
            format!(
                "静默 {}s 后原连接已被中转节点/NAT 静默回收（被迫重新握手 {:.2}s），超过 {}s 的长思考存在 EOF 断流风险。",
                clamped_idle,
                follow_up.handshake_seconds,
                clamped_idle
            )
        } else {
            format!(
                "静默 {}s 后发送探测报错（{}），确认存在静默断流阈值。",
                clamped_idle,
                follow_up.error_message.as_deref().unwrap_or("连接断开")
            )
        };

        Ok(IdleKeepAliveResult {
            mode: IdleKeepAliveMode::Http2PoolReuse,
            target_description: config.endpoint.host().to_string(),
            idle_duration_seconds: clamped_idle,
            survived,
            reused_connection: follow_up.reused_connection,
            probe_latency_seconds: follow_up.total_seconds,
            http_status: follow_up.http_status,
            detail,
            tested_at: Utc::now().timestamp(),
        })
    }

    // MARK: - Private Layer Implementations

    async fn run_environment_gate(
        &self,
        config: &GeminiSpeedTestConfig,
        cancel: &CancellationToken,
    ) -> EnvironmentGateResult {
        let detected_proxy = Self::detect_system_proxy_summary();
        let effective_summary = match config.network_mode {
            SpeedTestNetworkMode::SystemProxy => detected_proxy
                .as_ref()
                .map(|p| format!("系统代理 · {p}"))
                .unwrap_or_else(|| "系统代理（未检测到全局代理，当前直连）".to_string()),
            SpeedTestNetworkMode::CustomProxy => {
                let p = config.custom_proxy_url.trim();
                if p.is_empty() {
                    "自定义代理（未填写，回退直连）".to_string()
                } else {
                    format!("自定义代理 · {p}")
                }
            }
            SpeedTestNetworkMode::Direct => "强制直连（绕过系统代理）".to_string(),
        };

        let procs = tokio::task::spawn_blocking(Self::inspect_local_proxy_processes)
            .await
            .unwrap_or_default();
        let high_cpu = procs.iter().any(|p| p.cpu_percent >= 15.0);

        let effective_proxy = Self::resolve_effective_proxy(config);
        let mut ipv4_list: Vec<String> = Vec::new();
        let mut dual_list: Vec<String> = Vec::new();

        for _ in 0..3 {
            if cancel.is_cancelled() {
                break;
            }
            let (v4, v64) = tokio::join!(
                fetch_exit_ip(
                    &[
                        "https://api.ipify.org?format=json",
                        "https://ipv4.icanhazip.com",
                    ],
                    effective_proxy.as_ref(),
                    cancel,
                ),
                fetch_exit_ip(
                    &[
                        "https://api64.ipify.org?format=json",
                        "https://icanhazip.com",
                    ],
                    effective_proxy.as_ref(),
                    cancel,
                )
            );
            if let Some(ip) = v4 {
                ipv4_list.push(ip);
            }
            if let Some(ip) = v64 {
                dual_list.push(ip);
            }
        }

        let expected_trimmed = config.expected_exit_ip.trim();
        let expected_opt = (!expected_trimmed.is_empty()).then(|| expected_trimmed.to_string());

        let v4_set: BTreeSet<String> = ipv4_list.iter().cloned().collect();
        let dual_set: BTreeSet<String> = dual_list.iter().cloned().collect();
        let primary_ip = ipv4_list
            .first()
            .cloned()
            .or_else(|| dual_list.first().cloned());
        let has_ipv6_in_dual = dual_list.iter().any(|ip| ip.contains(':'));

        let (status, detail) = if ipv4_list.is_empty() && dual_list.is_empty() {
            (
                ExitIPStatus::FailUnreachable,
                "连续 3 次出口 IP 探测均超时或失败，请检查代理连通性。".to_string(),
            )
        } else if v4_set.len() > 1 {
            let joined = v4_set.iter().cloned().collect::<Vec<_>>().join(", ");
            (
                ExitIPStatus::FailDrift,
                format!("3 次 IPv4 探测出现多个出口 IP：{joined}"),
            )
        } else if let Some(exp) = expected_opt.as_deref() {
            if let Some(p) = primary_ip.as_deref() {
                if p != exp {
                    (
                        ExitIPStatus::FailDrift,
                        format!("当前出口 {p} 与预期固定 IP（{exp}）不一致"),
                    )
                } else if has_ipv6_in_dual || dual_set.iter().any(|ip| ip != exp) {
                    let joined = dual_set.iter().cloned().collect::<Vec<_>>().join(", ");
                    (
                        ExitIPStatus::FailDualStackLeak,
                        format!("双栈探测出现非预期地址：{joined}（预期 {exp}）"),
                    )
                } else {
                    (
                        ExitIPStatus::Pass,
                        format!("3 次 IPv4 与双栈探测均精准锁死预期出口 {exp}"),
                    )
                }
            } else {
                (
                    ExitIPStatus::FailUnreachable,
                    "无法获取有效出口 IP。".to_string(),
                )
            }
        } else if has_ipv6_in_dual {
            let v6_sample = dual_list
                .iter()
                .find(|ip| ip.contains(':'))
                .map(String::as_str)
                .unwrap_or("");
            (
                ExitIPStatus::WarningDualStack,
                format!(
                    "IPv4 固定为 {}，但双栈返回 IPv6（{v6_sample}）",
                    primary_ip.as_deref().unwrap_or("-")
                ),
            )
        } else if dual_set.len() > 1
            || (!v4_set.is_empty() && !dual_set.is_empty() && v4_set != dual_set)
        {
            let combined: BTreeSet<String> = v4_set.union(&dual_set).cloned().collect();
            let joined = combined.into_iter().collect::<Vec<_>>().join(", ");
            (
                ExitIPStatus::FailDrift,
                format!("多次短连接探测出现 IP 跳变：{joined}"),
            )
        } else {
            (
                ExitIPStatus::Pass,
                format!(
                    "连续 3 次短连接（IPv4 + 双栈）均稳定为单一出口 {}",
                    primary_ip.as_deref().unwrap_or("-")
                ),
            )
        };

        EnvironmentGateResult {
            detected_system_proxy: detected_proxy,
            effective_network_summary: effective_summary,
            proxy_processes: procs,
            high_cpu_warning: high_cpu,
            ipv4_samples: ipv4_list,
            dual_stack_samples: dual_list,
            primary_exit_ip: primary_ip,
            expected_exit_ip: expected_opt,
            ip_status: status,
            ip_detail: detail,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_single_core_round<F>(
        &self,
        round_index: i32,
        total_rounds: i32,
        config: &GeminiSpeedTestConfig,
        effective_proxy: Option<ParsedProxyConfig>,
        environment: &EnvironmentGateResult,
        payload_150kb: Bytes,
        payload_500kb: Bytes,
        payload_1500kb: Bytes,
        concurrent_payloads: &[Bytes],
        base_progress: f64,
        span_progress: f64,
        cancel: &CancellationToken,
        on_progress: &F,
    ) -> ServiceResult<SpeedTestRoundResult>
    where
        F: Fn(SpeedTestProgressSnapshot) + Send + Sync,
    {
        let timeout = Duration::from_secs_f64(config.request_timeout_seconds.max(3.0));
        // 整轮共用同一个连接池，真实测量 HTTP/2 长连接复用表现
        let probe_session = Arc::new(SpeedProbeSession::new(effective_proxy, timeout, 6));
        let round_prefix = if total_rounds > 1 {
            format!("[第 {round_index}/{total_rounds} 轮] ")
        } else {
            String::new()
        };

        // Step A: 冷启动握手 GET
        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::ColdHandshake,
            round_index,
            total_rounds,
            fraction_completed: base_progress + span_progress * 0.05,
            status_message: format!(
                "{round_prefix}正在测试 {} 冷启动 TCP + TLS 握手…",
                config.endpoint.host()
            ),
            partial_environment: Some(environment.clone()),
            partial_cold: None,
            partial_upload_150kb: None,
            partial_upload_500kb: None,
            partial_upload_1500kb: None,
            partial_concurrency: None,
            partial_downlink: None,
        });

        let cold = probe_session
            .execute(
                ProbeRequest {
                    url: config.endpoint.warmup_url().to_string(),
                    method: Method::GET,
                    body: None,
                    content_type: None,
                    accept: None,
                    user_agent: SPEEDTEST_USER_AGENT.to_string(),
                    timeout,
                    payload_bytes: 0,
                    label: "冷启动握手".to_string(),
                    estimated_tokens_label: None,
                    is_download: false,
                    force_close: false,
                },
                cancel,
            )
            .await;
        check_cancelled(cancel)?;

        // Step B1: 150KB (~40K token)
        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::WarmUpload150KB,
            round_index,
            total_rounds,
            fraction_completed: base_progress + span_progress * 0.20,
            status_message: format!(
                "{round_prefix}冷握手 {:.2}s，正在复用连接上传 150KB（~40K token）…",
                cold.total_seconds
            ),
            partial_environment: Some(environment.clone()),
            partial_cold: Some(cold.clone()),
            partial_upload_150kb: None,
            partial_upload_500kb: None,
            partial_upload_1500kb: None,
            partial_concurrency: None,
            partial_downlink: None,
        });

        let up150 = probe_session
            .execute(
                make_upload_probe_request(
                    config.endpoint.upload_probe_url(),
                    payload_150kb,
                    timeout,
                    "150KB 上行",
                    "~40K token",
                ),
                cancel,
            )
            .await;
        check_cancelled(cancel)?;

        // Step B2: 500KB (~120K token)
        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::WarmUpload500KB,
            round_index,
            total_rounds,
            fraction_completed: base_progress + span_progress * 0.38,
            status_message: format!(
                "{round_prefix}正在复用连接上传 500KB（~120K token 日常对话体积）…"
            ),
            partial_environment: Some(environment.clone()),
            partial_cold: Some(cold.clone()),
            partial_upload_150kb: Some(up150.clone()),
            partial_upload_500kb: None,
            partial_upload_1500kb: None,
            partial_concurrency: None,
            partial_downlink: None,
        });

        let up500 = probe_session
            .execute(
                make_upload_probe_request(
                    config.endpoint.upload_probe_url(),
                    payload_500kb,
                    timeout,
                    "500KB 上行",
                    "~120K token",
                ),
                cancel,
            )
            .await;
        check_cancelled(cancel)?;

        // Step B3: 1.5MB (~350K token)
        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::WarmUpload1500KB,
            round_index,
            total_rounds,
            fraction_completed: base_progress + span_progress * 0.56,
            status_message: format!(
                "{round_prefix}正在复用连接上传 1.5MB（~350K token 超长上下文）…"
            ),
            partial_environment: Some(environment.clone()),
            partial_cold: Some(cold.clone()),
            partial_upload_150kb: Some(up150.clone()),
            partial_upload_500kb: Some(up500.clone()),
            partial_upload_1500kb: None,
            partial_concurrency: None,
            partial_downlink: None,
        });

        let up1500 = probe_session
            .execute(
                make_upload_probe_request(
                    config.endpoint.upload_probe_url(),
                    payload_1500kb,
                    timeout,
                    "1.5MB 上行",
                    "~350K token",
                ),
                cancel,
            )
            .await;
        check_cancelled(cancel)?;

        // Step C: 4 × 300KB 多智能体并发抢占压测
        on_progress(SpeedTestProgressSnapshot {
            stage: SpeedTestStage::ConcurrencyBurst,
            round_index,
            total_rounds,
            fraction_completed: base_progress + span_progress * 0.74,
            status_message: format!(
                "{round_prefix}正在发起 4 × 300KB 并发上行，模拟多子智能体同时请求…"
            ),
            partial_environment: Some(environment.clone()),
            partial_cold: Some(cold.clone()),
            partial_upload_150kb: Some(up150.clone()),
            partial_upload_500kb: Some(up500.clone()),
            partial_upload_1500kb: Some(up1500.clone()),
            partial_concurrency: None,
            partial_downlink: None,
        });

        let conc_start = Instant::now();
        let conc_futs = concurrent_payloads.iter().enumerate().map(|(idx, body)| {
            let session = Arc::clone(&probe_session);
            let req = make_upload_probe_request(
                config.endpoint.upload_probe_url(),
                body.clone(),
                timeout,
                &format!("并发 #{} (300KB)", idx + 1),
                "~80K token",
            );
            let cancel_ref = cancel.clone();
            async move { session.execute(req, &cancel_ref).await }
        });
        let conc_probes: Vec<SpeedProbeMetrics> = join_all(conc_futs).await;
        let conc_wall = conc_start.elapsed().as_secs_f64().max(0.01);
        check_cancelled(cancel)?;

        let succeeded_probes: Vec<&SpeedProbeMetrics> =
            conc_probes.iter().filter(|p| p.succeeded).collect();
        let mut sorted_warm: Vec<f64> = succeeded_probes
            .iter()
            .map(|p| p.warm_transfer_seconds)
            .collect();
        sorted_warm.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

        let min_sec = sorted_warm.first().copied().unwrap_or(0.0);
        let max_sec = sorted_warm.last().copied().unwrap_or_else(|| {
            conc_probes
                .iter()
                .map(|p| p.total_seconds)
                .fold(0.0f64, f64::max)
                .max(config.request_timeout_seconds)
        });
        let median_sec = if sorted_warm.is_empty() {
            0.0
        } else if sorted_warm.len() % 2 == 1 {
            sorted_warm[sorted_warm.len() / 2]
        } else {
            (sorted_warm[sorted_warm.len() / 2 - 1] + sorted_warm[sorted_warm.len() / 2]) / 2.0
        };
        let total_succ_bytes: usize = succeeded_probes.iter().map(|p| p.payload_bytes).sum();
        let agg_kbps = (total_succ_bytes as f64 / 1024.0) / conc_wall;

        let burst = ConcurrencyBurstResult {
            concurrency: concurrent_payloads.len() as i32,
            payload_bytes_each: concurrent_payloads
                .first()
                .map(|b| b.len())
                .unwrap_or(307_200),
            succeeded_count: succeeded_probes.len() as i32,
            failed_count: (conc_probes.len() - succeeded_probes.len()) as i32,
            min_seconds: min_sec,
            median_seconds: median_sec,
            max_seconds: max_sec,
            wall_seconds: conc_wall,
            aggregate_throughput_kbps: agg_kbps,
            probes: conc_probes,
        };

        // Step D: 下行非阻塞验证（512KB）
        let downlink = if config.include_downlink_check {
            on_progress(SpeedTestProgressSnapshot {
                stage: SpeedTestStage::DownlinkCheck,
                round_index,
                total_rounds,
                fraction_completed: base_progress + span_progress * 0.90,
                status_message: format!(
                    "{round_prefix}正在验证 512KB 下行流畅度（模拟流式代码吐字）…"
                ),
                partial_environment: Some(environment.clone()),
                partial_cold: Some(cold.clone()),
                partial_upload_150kb: Some(up150.clone()),
                partial_upload_500kb: Some(up500.clone()),
                partial_upload_1500kb: Some(up1500.clone()),
                partial_concurrency: Some(burst.clone()),
                partial_downlink: None,
            });

            let metric = probe_session
                .execute(
                    ProbeRequest {
                        url: "https://speed.cloudflare.com/__down?bytes=524288".to_string(),
                        method: Method::GET,
                        body: None,
                        content_type: None,
                        accept: None,
                        user_agent: SPEEDTEST_USER_AGENT.to_string(),
                        timeout,
                        payload_bytes: 524_288,
                        label: "512KB 下行验证".to_string(),
                        estimated_tokens_label: None,
                        is_download: true,
                        force_close: false,
                    },
                    cancel,
                )
                .await;
            check_cancelled(cancel)?;
            Some(metric)
        } else {
            None
        };

        // 计算单轮综合体感耗时分
        let cold_metric = if cold.succeeded {
            if cold.handshake_seconds > 0.0 {
                cold.handshake_seconds
            } else {
                cold.total_seconds
            }
        } else {
            config.request_timeout_seconds
        };
        let u500_metric = if up500.succeeded {
            up500.warm_transfer_seconds
        } else {
            config.request_timeout_seconds
        };
        let u1500_metric = if up1500.succeeded {
            up1500.warm_transfer_seconds
        } else {
            config.request_timeout_seconds
        };
        let conc_max_metric = if burst.failed_count == 0 {
            burst.max_seconds
        } else {
            config.request_timeout_seconds
        };

        let round_score = GeminiSpeedTestScorer::compute_round_score(
            cold_metric,
            u500_metric,
            u1500_metric,
            conc_max_metric,
        );

        Ok(SpeedTestRoundResult {
            round_index,
            cold_handshake: cold,
            upload_150kb: up150,
            upload_500kb: up500,
            upload_1500kb: up1500,
            concurrency_burst: burst,
            downlink_check: downlink,
            round_score,
        })
    }
}

fn check_cancelled(cancel: &CancellationToken) -> ServiceResult<()> {
    if cancel.is_cancelled() {
        Err(ServiceError::Cancelled("测速任务已取消".to_string()))
    } else {
        Ok(())
    }
}

fn make_upload_probe_request(
    url: &str,
    body: Bytes,
    timeout: Duration,
    label: &str,
    estimated_tokens_label: &str,
) -> ProbeRequest {
    let payload_bytes = body.len();
    ProbeRequest {
        url: url.to_string(),
        method: Method::POST,
        body: Some(body),
        content_type: Some("application/json".to_string()),
        accept: Some("text/event-stream".to_string()),
        user_agent: SPEEDTEST_USER_AGENT.to_string(),
        timeout,
        payload_bytes,
        label: label.to_string(),
        estimated_tokens_label: Some(estimated_tokens_label.to_string()),
        is_download: false,
        force_close: false,
    }
}

// MARK: - Exit IP Short-Connection Probe

async fn fetch_exit_ip(
    urls: &[&str],
    proxy: Option<&ParsedProxyConfig>,
    cancel: &CancellationToken,
) -> Option<String> {
    for &raw_url in urls {
        if cancel.is_cancelled() {
            return None;
        }
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .pool_max_idle_per_host(0);
        if let Some(p) = proxy {
            if let Ok(req_proxy) = reqwest::Proxy::all(p.to_proxy_url()) {
                builder = builder.proxy(req_proxy);
            }
        } else {
            builder = builder.no_proxy();
        }
        let Ok(client) = builder.build() else {
            continue;
        };

        let fut = client
            .get(raw_url)
            .header("Connection", "close")
            .header(USER_AGENT, SPEEDTEST_USER_AGENT)
            .send();

        let resp = tokio::select! {
            _ = cancel.cancelled() => return None,
            r = fut => match r {
                Ok(resp) => resp,
                Err(_) => continue,
            }
        };

        if !resp.status().is_success() {
            continue;
        }
        let bytes = match resp.bytes().await {
            Ok(b) => b,
            Err(_) => continue,
        };

        if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(&bytes)
        {
            if let Some(ip) = map.get("ip").and_then(|v| v.as_str()) {
                let trimmed = ip.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
        if let Ok(text) = std::str::from_utf8(&bytes) {
            let trimmed = text.trim();
            if !trimmed.is_empty() && trimmed.len() <= 64 && !trimmed.contains(' ') {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

// MARK: - Custom hyper + tokio-rustls Timing & Pooling Probe Session

#[derive(Debug, Clone)]
struct ProbeRequest {
    url: String,
    method: Method,
    body: Option<Bytes>,
    content_type: Option<String>,
    accept: Option<String>,
    user_agent: String,
    timeout: Duration,
    payload_bytes: usize,
    label: String,
    estimated_tokens_label: Option<String>,
    is_download: bool,
    force_close: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    scheme: String,
    host: String,
    port: u16,
}

struct PooledH2 {
    sender: http2::SendRequest<Full<Bytes>>,
}

struct PooledH1 {
    sender: http1::SendRequest<Full<Bytes>>,
}

struct HostPool {
    h2: Option<PooledH2>,
    h1_idle: Vec<PooledH1>,
}

enum EstablishedConnection {
    H2 {
        sender: http2::SendRequest<Full<Bytes>>,
        protocol_name: String,
    },
    H1 {
        sender: http1::SendRequest<Full<Bytes>>,
        protocol_name: String,
    },
}

struct DialTimings {
    dns_seconds: f64,
    tcp_seconds: f64,
    tls_seconds: f64,
    handshake_seconds: f64,
}

enum DialError {
    ProxyAuthRequired,
    TimedOut,
    Message(String),
}

/// Polymorphic async transport (plain TCP or TLS over TCP/proxy tunnel) for hyper.
enum ProbeIo {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
}

impl AsyncRead for ProbeIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Self::Tls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for ProbeIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Self::Tls(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_flush(cx),
            Self::Tls(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Self::Tls(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Connection-pooling HTTP/2 + HTTP/1.1 probe session with exact DNS / TCP / TLS / TTFB timing.
struct SpeedProbeSession {
    proxy: Option<ParsedProxyConfig>,
    default_timeout: Duration,
    max_connections_per_host: usize,
    pools: Mutex<HashMap<PoolKey, HostPool>>,
}

impl SpeedProbeSession {
    fn new(
        proxy: Option<ParsedProxyConfig>,
        default_timeout: Duration,
        max_connections_per_host: usize,
    ) -> Self {
        Self {
            proxy,
            default_timeout,
            max_connections_per_host: max_connections_per_host.max(1),
            pools: Mutex::new(HashMap::new()),
        }
    }

    async fn execute(
        &self,
        req: ProbeRequest,
        cancel: &CancellationToken,
    ) -> SpeedProbeMetrics {
        let wall_start = Instant::now();
        let timeout = if req.timeout.is_zero() {
            self.default_timeout
        } else {
            req.timeout
        };

        let result = tokio::select! {
            _ = cancel.cancelled() => {
                Err(DialError::Message("任务已取消".to_string()))
            }
            r = tokio::time::timeout(timeout, self.execute_inner(&req, wall_start)) => {
                match r {
                    Ok(inner) => inner,
                    Err(_) => Err(DialError::TimedOut),
                }
            }
        };

        match result {
            Ok(metrics) => metrics,
            Err(DialError::ProxyAuthRequired) => SpeedProbeMetrics {
                label: req.label,
                payload_bytes: req.payload_bytes,
                estimated_tokens_label: req.estimated_tokens_label,
                succeeded: false,
                timed_out: false,
                http_status: Some(407),
                total_seconds: wall_start.elapsed().as_secs_f64().max(0.001),
                error_message: Some("代理认证失败 (HTTP 407)".to_string()),
                ..Default::default()
            },
            Err(DialError::TimedOut) => {
                let wall_total = wall_start.elapsed().as_secs_f64().max(0.001);
                SpeedProbeMetrics {
                    label: req.label,
                    payload_bytes: req.payload_bytes,
                    estimated_tokens_label: req.estimated_tokens_label,
                    succeeded: false,
                    timed_out: true,
                    total_seconds: wall_total,
                    error_message: Some(format!("请求超时 ({wall_total:.1}s)")),
                    ..Default::default()
                }
            }
            Err(DialError::Message(msg)) => SpeedProbeMetrics {
                label: req.label,
                payload_bytes: req.payload_bytes,
                estimated_tokens_label: req.estimated_tokens_label,
                succeeded: false,
                timed_out: false,
                total_seconds: wall_start.elapsed().as_secs_f64().max(0.001),
                error_message: Some(msg),
                ..Default::default()
            },
        }
    }

    async fn execute_inner(
        &self,
        req: &ProbeRequest,
        wall_start: Instant,
    ) -> Result<SpeedProbeMetrics, DialError> {
        let parsed = Url::parse(&req.url)
            .map_err(|e| DialError::Message(format!("无效 URL: {e}")))?;
        let scheme = parsed.scheme().to_ascii_lowercase();
        let is_https = scheme == "https";
        let host = match parsed.host() {
            Some(Host::Domain(d)) => d.to_string(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => ip.to_string(),
            None => return Err(DialError::Message("URL 缺少主机名".to_string())),
        };
        let port = parsed
            .port_or_known_default()
            .ok_or_else(|| DialError::Message("URL 缺少端口".to_string()))?;

        let key = PoolKey {
            scheme: scheme.clone(),
            host: host.clone(),
            port,
        };

        // 1. Try reusing an existing pooled H2 or H1 connection first (unless force_close)
        if !req.force_close {
            if let Some(mut h2_sender) = self.take_pooled_h2(&key).await {
                if h2_sender.ready().await.is_ok() {
                    let hyper_req = build_hyper_request(req, &parsed, &host, port, true)?;
                    let req_start = Instant::now();
                    match h2_sender.send_request(hyper_req).await {
                        Ok(resp) => {
                            let resp_start = Instant::now();
                            return finish_response(
                                req,
                                resp,
                                wall_start,
                                req_start,
                                resp_start,
                                true,
                                "h2".to_string(),
                                None,
                            )
                            .await;
                        }
                        Err(_) => {
                            // Connection died while idle (e.g., NAT/proxy idle timeout): evict and fall through to fresh dial
                            self.evict_h2(&key).await;
                        }
                    }
                } else {
                    self.evict_h2(&key).await;
                }
            }

            if let Some(mut h1_sender) = self.take_pooled_h1(&key).await {
                if h1_sender.ready().await.is_ok() {
                    let hyper_req = build_hyper_request(req, &parsed, &host, port, false)?;
                    let req_start = Instant::now();
                    match h1_sender.send_request(hyper_req).await {
                        Ok(resp) => {
                            let resp_start = Instant::now();
                            let metrics = finish_response(
                                req,
                                resp,
                                wall_start,
                                req_start,
                                resp_start,
                                true,
                                "http/1.1".to_string(),
                                None,
                            )
                            .await?;
                            if !h1_sender.is_closed() {
                                self.return_pooled_h1(&key, h1_sender).await;
                            }
                            return Ok(metrics);
                        }
                        Err(_) => {
                            // Stale idle HTTP/1.1 connection; fall through to fresh dial
                        }
                    }
                }
            }
        }

        // 2. Establish a brand-new connection and record DNS / TCP / TLS timings
        let (conn, timings) = self.dial_new_connection(&host, port, is_https).await?;
        match conn {
            EstablishedConnection::H2 {
                mut sender,
                protocol_name,
            } => {
                if !req.force_close {
                    self.store_pooled_h2(&key, sender.clone()).await;
                }
                sender
                    .ready()
                    .await
                    .map_err(|e| DialError::Message(format!("HTTP/2 连接未就绪: {e}")))?;
                let hyper_req = build_hyper_request(req, &parsed, &host, port, true)?;
                let req_start = Instant::now();
                let resp = sender
                    .send_request(hyper_req)
                    .await
                    .map_err(|e| DialError::Message(format!("HTTP/2 请求失败: {e}")))?;
                let resp_start = Instant::now();
                finish_response(
                    req,
                    resp,
                    wall_start,
                    req_start,
                    resp_start,
                    false,
                    protocol_name,
                    Some(timings),
                )
                .await
            }
            EstablishedConnection::H1 {
                mut sender,
                protocol_name,
            } => {
                sender
                    .ready()
                    .await
                    .map_err(|e| DialError::Message(format!("HTTP/1.1 连接未就绪: {e}")))?;
                let hyper_req = build_hyper_request(req, &parsed, &host, port, false)?;
                let req_start = Instant::now();
                let resp = sender
                    .send_request(hyper_req)
                    .await
                    .map_err(|e| DialError::Message(format!("HTTP/1.1 请求失败: {e}")))?;
                let resp_start = Instant::now();
                let metrics = finish_response(
                    req,
                    resp,
                    wall_start,
                    req_start,
                    resp_start,
                    false,
                    protocol_name,
                    Some(timings),
                )
                .await?;
                if !req.force_close && !sender.is_closed() {
                    self.return_pooled_h1(&key, sender).await;
                }
                Ok(metrics)
            }
        }
    }

    async fn take_pooled_h2(&self, key: &PoolKey) -> Option<http2::SendRequest<Full<Bytes>>> {
        let mut pools = self.pools.lock().await;
        let pool = pools.get_mut(key)?;
        if let Some(ref pooled) = pool.h2 {
            if !pooled.sender.is_closed() {
                return Some(pooled.sender.clone());
            }
            pool.h2 = None;
        }
        None
    }

    async fn store_pooled_h2(&self, key: &PoolKey, sender: http2::SendRequest<Full<Bytes>>) {
        let mut pools = self.pools.lock().await;
        let pool = pools.entry(key.clone()).or_insert_with(|| HostPool {
            h2: None,
            h1_idle: Vec::new(),
        });
        pool.h2 = Some(PooledH2 { sender });
    }

    async fn evict_h2(&self, key: &PoolKey) {
        let mut pools = self.pools.lock().await;
        if let Some(pool) = pools.get_mut(key) {
            pool.h2 = None;
        }
    }

    async fn take_pooled_h1(&self, key: &PoolKey) -> Option<http1::SendRequest<Full<Bytes>>> {
        let mut pools = self.pools.lock().await;
        let pool = pools.get_mut(key)?;
        while let Some(pooled) = pool.h1_idle.pop() {
            if !pooled.sender.is_closed() {
                return Some(pooled.sender);
            }
        }
        None
    }

    async fn return_pooled_h1(&self, key: &PoolKey, sender: http1::SendRequest<Full<Bytes>>) {
        let mut pools = self.pools.lock().await;
        let pool = pools.entry(key.clone()).or_insert_with(|| HostPool {
            h2: None,
            h1_idle: Vec::new(),
        });
        if pool.h1_idle.len() < self.max_connections_per_host {
            pool.h1_idle.push(PooledH1 { sender });
        }
    }

    async fn dial_new_connection(
        &self,
        target_host: &str,
        target_port: u16,
        is_https: bool,
    ) -> Result<(EstablishedConnection, DialTimings), DialError> {
        let hs_start = Instant::now();

        // Step 1: DNS + TCP (direct or via HTTP CONNECT / SOCKS5 proxy tunnel)
        let (tcp_stream, dns_seconds, tcp_seconds) = if let Some(proxy) = &self.proxy {
            dial_via_proxy(proxy, target_host, target_port).await?
        } else {
            dial_direct(target_host, target_port).await?
        };
        let _ = tcp_stream.set_nodelay(true);

        // Step 2: Optional TLS handshake with ALPN ["h2", "http/1.1"]
        if is_https {
            let tls_start = Instant::now();
            let connector = TlsConnector::from(shared_tls_client_config());
            let server_name = ServerName::try_from(target_host.to_string())
                .map_err(|_| DialError::Message(format!("无效 TLS 主机名: {target_host}")))?;
            let tls_stream = connector
                .connect(server_name, tcp_stream)
                .await
                .map_err(|e| DialError::Message(format!("TLS 握手失败: {e}")))?;
            let tls_seconds = tls_start.elapsed().as_secs_f64();
            let handshake_seconds = (dns_seconds + tcp_seconds + tls_seconds)
                .max(hs_start.elapsed().as_secs_f64());

            let negotiated_h2 = tls_stream.get_ref().1.alpn_protocol() == Some(b"h2".as_slice());
            let timings = DialTimings {
                dns_seconds,
                tcp_seconds,
                tls_seconds,
                handshake_seconds,
            };

            let io = TokioIo::new(ProbeIo::Tls(Box::new(tls_stream)));
            if negotiated_h2 {
                let (sender, conn) = http2::handshake(TokioExecutor::new(), io)
                    .await
                    .map_err(|e| DialError::Message(format!("HTTP/2 握手失败: {e}")))?;
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                Ok((
                    EstablishedConnection::H2 {
                        sender,
                        protocol_name: "h2".to_string(),
                    },
                    timings,
                ))
            } else {
                let (sender, conn) = http1::handshake(io)
                    .await
                    .map_err(|e| DialError::Message(format!("HTTP/1.1 握手失败: {e}")))?;
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                Ok((
                    EstablishedConnection::H1 {
                        sender,
                        protocol_name: "http/1.1".to_string(),
                    },
                    timings,
                ))
            }
        } else {
            let handshake_seconds =
                (dns_seconds + tcp_seconds).max(hs_start.elapsed().as_secs_f64());
            let timings = DialTimings {
                dns_seconds,
                tcp_seconds,
                tls_seconds: 0.0,
                handshake_seconds,
            };
            let io = TokioIo::new(ProbeIo::Plain(tcp_stream));
            let (sender, conn) = http1::handshake(io)
                .await
                .map_err(|e| DialError::Message(format!("HTTP/1.1 握手失败: {e}")))?;
            tokio::spawn(async move {
                let _ = conn.await;
            });
            Ok((
                EstablishedConnection::H1 {
                    sender,
                    protocol_name: "http/1.1".to_string(),
                },
                timings,
            ))
        }
    }
}

fn build_hyper_request(
    req: &ProbeRequest,
    parsed: &Url,
    host: &str,
    port: u16,
    is_h2: bool,
) -> Result<Request<Full<Bytes>>, DialError> {
    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };
    let uri: Uri = if is_h2 {
        parsed
            .as_str()
            .parse()
            .map_err(|e| DialError::Message(format!("无效 URI: {e}")))?
    } else {
        path_and_query
            .parse()
            .map_err(|e| DialError::Message(format!("无效路径: {e}")))?
    };

    let mut builder = Request::builder()
        .method(req.method.clone())
        .uri(uri)
        .header(
            USER_AGENT,
            HeaderValue::from_str(&req.user_agent)
                .unwrap_or_else(|_| HeaderValue::from_static(SPEEDTEST_USER_AGENT)),
        );

    if !is_h2 {
        let default_port = if parsed.scheme() == "https" { 443 } else { 80 };
        let host_header = if port == default_port {
            host.to_string()
        } else {
            format!("{host}:{port}")
        };
        if let Ok(hv) = HeaderValue::from_str(&host_header) {
            builder = builder.header(HOST, hv);
        }
        if req.force_close {
            builder = builder.header("connection", "close");
        }
    }

    if let Some(ct) = &req.content_type {
        if let Ok(hv) = HeaderValue::from_str(ct) {
            builder = builder.header(CONTENT_TYPE, hv);
        }
    }
    if let Some(accept) = &req.accept {
        if let Ok(hv) = HeaderValue::from_str(accept) {
            builder = builder.header(ACCEPT, hv);
        }
    }

    let body = match &req.body {
        Some(b) => Full::new(b.clone()),
        None => Full::new(Bytes::new()),
    };
    builder
        .body(body)
        .map_err(|e| DialError::Message(format!("构造 HTTP 请求失败: {e}")))
}

#[allow(clippy::too_many_arguments)]
async fn finish_response(
    req: &ProbeRequest,
    resp: hyper::Response<hyper::body::Incoming>,
    wall_start: Instant,
    req_start: Instant,
    resp_start: Instant,
    reused: bool,
    protocol_name: String,
    timings: Option<DialTimings>,
) -> Result<SpeedProbeMetrics, DialError> {
    let status = resp.status().as_u16() as i32;
    let body_bytes = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| DialError::Message(format!("读取响应体失败: {e}")))?
        .to_bytes();
    let resp_end = Instant::now();
    let wall_total = wall_start.elapsed().as_secs_f64().max(0.001);

    let (dns, tcp, tls, handshake) = match timings {
        Some(t) if !reused => (
            t.dns_seconds,
            t.tcp_seconds,
            t.tls_seconds,
            t.handshake_seconds,
        ),
        _ => (0.0, 0.0, 0.0, 0.0),
    };

    let (effective_bytes, warm_transfer) = if req.is_download {
        let bytes_len = body_bytes.len();
        let transfer = resp_end
            .saturating_duration_since(resp_start)
            .as_secs_f64()
            .max(0.005);
        (bytes_len, transfer)
    } else {
        let transfer = resp_start
            .saturating_duration_since(req_start)
            .as_secs_f64()
            .max(0.005);
        (req.payload_bytes, transfer)
    };

    let throughput_kbps = if effective_bytes > 0 {
        (effective_bytes as f64 / 1024.0) / warm_transfer
    } else {
        0.0
    };

    // 判定是否网络送达成功：
    // - 下载测速要求 2xx 且收到 >= 50% 目标字节
    // - Gemini API 无鉴权探针只要收到 200-499（非 407 代理认证失败）即说明完整送达上游
    let (succeeded, error_message) = if status == 407 {
        (false, Some("代理认证失败 (HTTP 407)".to_string()))
    } else if req.is_download {
        let ok = (200..300).contains(&status) && body_bytes.len() >= req.payload_bytes / 2;
        let msg = (!ok).then(|| format!("HTTP {status}（收到 {} B）", body_bytes.len()));
        (ok, msg)
    } else {
        let ok = (200..500).contains(&status);
        let msg = (!ok).then(|| format!("上游服务端异常 (HTTP {status})"));
        (ok, msg)
    };

    Ok(SpeedProbeMetrics {
        label: req.label.clone(),
        payload_bytes: effective_bytes,
        estimated_tokens_label: req.estimated_tokens_label.clone(),
        succeeded,
        timed_out: false,
        http_status: Some(status),
        protocol_name: Some(protocol_name),
        reused_connection: reused,
        dns_seconds: dns,
        tcp_seconds: tcp,
        tls_seconds: tls,
        handshake_seconds: handshake,
        warm_transfer_seconds: warm_transfer,
        total_seconds: wall_total,
        pure_throughput_kbps: throughput_kbps,
        error_message,
    })
}

async fn dial_direct(host: &str, port: u16) -> Result<(TcpStream, f64, f64), DialError> {
    let dns_start = Instant::now();
    let addrs: Vec<SocketAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| DialError::Message(format!("DNS 解析失败 ({host}): {e}")))?
            .collect()
    };
    let dns_seconds = dns_start.elapsed().as_secs_f64();

    if addrs.is_empty() {
        return Err(DialError::Message(format!("DNS 未返回有效地址 ({host})")));
    }

    let tcp_start = Instant::now();
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect(addr).await {
            Ok(stream) => {
                let tcp_seconds = tcp_start.elapsed().as_secs_f64();
                return Ok((stream, dns_seconds, tcp_seconds));
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(DialError::Message(format!(
        "TCP 连接失败 ({host}:{port}): {}",
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "unreachable".to_string())
    )))
}

async fn dial_via_proxy(
    proxy: &ParsedProxyConfig,
    target_host: &str,
    target_port: u16,
) -> Result<(TcpStream, f64, f64), DialError> {
    let (mut stream, dns_seconds, tcp_connect_seconds) =
        dial_direct(&proxy.host, proxy.port).await?;
    let tunnel_start = Instant::now();

    if proxy.is_socks() {
        socks5_handshake(&mut stream, proxy, target_host, target_port).await?;
    } else {
        http_connect_handshake(&mut stream, proxy, target_host, target_port).await?;
    }

    let tunnel_seconds = tunnel_start.elapsed().as_secs_f64();
    Ok((stream, dns_seconds, tcp_connect_seconds + tunnel_seconds))
}

async fn http_connect_handshake(
    stream: &mut TcpStream,
    proxy: &ParsedProxyConfig,
    target_host: &str,
    target_port: u16,
) -> Result<(), DialError> {
    let authority = if target_host.contains(':') && !target_host.starts_with('[') {
        format!("[{target_host}]:{target_port}")
    } else {
        format!("{target_host}:{target_port}")
    };

    let mut req = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(user) = proxy.username.as_deref() {
        let pass = proxy.password.as_deref().unwrap_or("");
        let cred = BASE64.encode(format!("{user}:{pass}"));
        req.push_str(&format!("Proxy-Authorization: Basic {cred}\r\n"));
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| DialError::Message(format!("代理 CONNECT 发送失败: {e}")))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .await
        .map_err(|e| DialError::Message(format!("代理 CONNECT 响应读取失败: {e}")))?;

    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    // Drain remaining headers until empty line
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| DialError::Message(format!("代理响应头读取失败: {e}")))?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
    }

    if status_code == 407 {
        return Err(DialError::ProxyAuthRequired);
    }
    if !(200..300).contains(&status_code) {
        return Err(DialError::Message(format!(
            "代理 CONNECT 隧道失败 (HTTP {status_code})"
        )));
    }
    Ok(())
}

async fn socks5_handshake(
    stream: &mut TcpStream,
    proxy: &ParsedProxyConfig,
    target_host: &str,
    target_port: u16,
) -> Result<(), DialError> {
    let has_auth = proxy
        .username
        .as_deref()
        .map(|u| !u.is_empty())
        .unwrap_or(false);

    let greeting: &[u8] = if has_auth {
        &[0x05, 0x02, 0x00, 0x02]
    } else {
        &[0x05, 0x01, 0x00]
    };
    stream
        .write_all(greeting)
        .await
        .map_err(|e| DialError::Message(format!("SOCKS5 握手发送失败: {e}")))?;

    let mut method_resp = [0u8; 2];
    stream
        .read_exact(&mut method_resp)
        .await
        .map_err(|e| DialError::Message(format!("SOCKS5 握手响应失败: {e}")))?;
    if method_resp[0] != 0x05 {
        return Err(DialError::Message("代理返回无效 SOCKS5 版本".to_string()));
    }

    match method_resp[1] {
        0x00 => {}
        0x02 => {
            let user = proxy.username.as_deref().unwrap_or("").as_bytes();
            let pass = proxy.password.as_deref().unwrap_or("").as_bytes();
            if user.len() > 255 || pass.len() > 255 {
                return Err(DialError::Message("SOCKS5 认证凭据过长".to_string()));
            }
            let mut auth_buf = Vec::with_capacity(3 + user.len() + pass.len());
            auth_buf.push(0x01);
            auth_buf.push(user.len() as u8);
            auth_buf.extend_from_slice(user);
            auth_buf.push(pass.len() as u8);
            auth_buf.extend_from_slice(pass);
            stream
                .write_all(&auth_buf)
                .await
                .map_err(|e| DialError::Message(format!("SOCKS5 认证发送失败: {e}")))?;
            let mut auth_resp = [0u8; 2];
            stream
                .read_exact(&mut auth_resp)
                .await
                .map_err(|e| DialError::Message(format!("SOCKS5 认证响应失败: {e}")))?;
            if auth_resp[1] != 0x00 {
                return Err(DialError::ProxyAuthRequired);
            }
        }
        0xFF => return Err(DialError::ProxyAuthRequired),
        other => {
            return Err(DialError::Message(format!(
                "不支持的 SOCKS5 认证方式: {other:#x}"
            )));
        }
    }

    // Build CONNECT request (ATYP: IPv4 / IPv6 / Domain)
    let mut connect_buf = Vec::with_capacity(7 + target_host.len());
    connect_buf.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Ok(v4) = target_host.parse::<Ipv4Addr>() {
        connect_buf.push(0x01);
        connect_buf.extend_from_slice(&v4.octets());
    } else if let Ok(v6) = target_host.parse::<Ipv6Addr>() {
        connect_buf.push(0x04);
        connect_buf.extend_from_slice(&v6.octets());
    } else {
        let host_bytes = target_host.as_bytes();
        if host_bytes.len() > 255 {
            return Err(DialError::Message("目标域名过长".to_string()));
        }
        connect_buf.push(0x03);
        connect_buf.push(host_bytes.len() as u8);
        connect_buf.extend_from_slice(host_bytes);
    }
    connect_buf.extend_from_slice(&target_port.to_be_bytes());

    stream
        .write_all(&connect_buf)
        .await
        .map_err(|e| DialError::Message(format!("SOCKS5 CONNECT 发送失败: {e}")))?;

    let mut head = [0u8; 4];
    stream
        .read_exact(&mut head)
        .await
        .map_err(|e| DialError::Message(format!("SOCKS5 CONNECT 响应失败: {e}")))?;
    if head[0] != 0x05 || head[1] != 0x00 {
        return Err(DialError::Message(format!(
            "SOCKS5 CONNECT 失败 (code={:#x})",
            head[1]
        )));
    }

    let skip_len: usize = match head[3] {
        0x01 => 4 + 2,
        0x04 => 16 + 2,
        0x03 => {
            let mut dlen = [0u8; 1];
            stream
                .read_exact(&mut dlen)
                .await
                .map_err(|e| DialError::Message(format!("SOCKS5 响应域名长度读取失败: {e}")))?;
            (dlen[0] as usize) + 2
        }
        other => {
            return Err(DialError::Message(format!(
                "SOCKS5 无效地址类型: {other:#x}"
            )));
        }
    };
    let mut discard = vec![0u8; skip_len];
    stream
        .read_exact(&mut discard)
        .await
        .map_err(|e| DialError::Message(format!("SOCKS5 响应尾字节读取失败: {e}")))?;
    Ok(())
}

#[allow(deprecated)]
fn shared_tls_client_config() -> Arc<ClientConfig> {
    static INIT_PROVIDER: Once = Once::new();
    INIT_PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });

    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    Arc::clone(CONFIG.get_or_init(|| {
        let mut root_store = RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut cfg = ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth();
        cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Arc::new(cfg)
    }))
}

// MARK: - Helpers

fn extract_explicit_port(raw: &str) -> Option<u16> {
    let (_, after_scheme) = raw.split_once("://")?;
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let host_port = match authority.rsplit_once('@') {
        Some((_, hp)) => hp,
        None => authority,
    };
    let port_str = if let Some(rest) = host_port.strip_prefix('[') {
        let (_, after_bracket) = rest.split_once(']')?;
        after_bracket.strip_prefix(':')?
    } else {
        let (_, p) = host_port.rsplit_once(':')?;
        p
    };
    let port: u16 = port_str.parse().ok()?;
    (port > 0).then_some(port)
}

fn percent_decode(input: &str) -> String {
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

#[cfg(unix)]
fn run_fast_capture_sync(executable: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = std::process::Command::new(executable)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut buf);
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
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                return None;
            }
        }
    }

    let data = reader.join().ok()?;
    Some(String::from_utf8_lossy(&data).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::SpeedTestGrade;
    use antigravity_core::paths::DataPaths;
    use antigravity_core::storage::SpeedTestHistoryStore;
    use uuid::Uuid;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn types_are_send_sync() {
        assert_send_sync::<GeminiSpeedTestService>();
        assert_send_sync::<ParsedProxyConfig>();
        assert_send_sync::<SystemProxySettings>();
    }

    /// Port of Swift `testSpeedTestProxyParserAndHistoryStore`.
    #[test]
    fn test_speed_test_proxy_parser_and_history_store() {
        let http_proxy = GeminiSpeedTestService::parse_custom_proxy("127.0.0.1:7897").unwrap();
        assert_eq!(http_proxy.scheme, "http");
        assert_eq!(http_proxy.host, "127.0.0.1");
        assert_eq!(http_proxy.port, 7897);
        assert!(!http_proxy.is_socks());

        let socks_proxy =
            GeminiSpeedTestService::parse_custom_proxy("socks5://127.0.0.1:1080").unwrap();
        assert_eq!(socks_proxy.scheme, "socks5");
        assert_eq!(socks_proxy.host, "127.0.0.1");
        assert_eq!(socks_proxy.port, 1080);
        assert!(socks_proxy.is_socks());

        let auth_proxy =
            GeminiSpeedTestService::parse_custom_proxy("socks5h://alice:p%40ss@10.0.0.1:1080")
                .unwrap();
        assert_eq!(auth_proxy.username.as_deref(), Some("alice"));
        assert_eq!(auth_proxy.password.as_deref(), Some("p@ss"));

        assert!(GeminiSpeedTestService::parse_custom_proxy("").is_none());
        assert!(GeminiSpeedTestService::parse_custom_proxy("not-a-proxy").is_none());

        // SpeedTestHistoryStore atomic persistence & eviction cap
        let tmp_dir =
            std::env::temp_dir().join(format!("agv-speedtest-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&tmp_dir, None);
        paths.ensure_directories_exist().unwrap();

        let store = SpeedTestHistoryStore::new(paths, 2);
        for i in 1..=3 {
            let report = GeminiSpeedTestReport {
                id: format!("rep-{i}"),
                created_at: 1_700_000_000 + i * 60,
                duration_seconds: 10.0,
                config: GeminiSpeedTestConfig {
                    route_label: format!("node-{i}"),
                    ..Default::default()
                },
                environment: EnvironmentGateResult::default(),
                rounds: Vec::new(),
                red_line_violations: Vec::new(),
                warnings: Vec::new(),
                final_score: i as f64,
                stability_variance: None,
                grade: SpeedTestGrade::A,
                diagnosis_summary: "ok".to_string(),
                recommendations: Vec::new(),
            };
            store.append(report).unwrap();
        }
        let loaded = store.load_all();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, "rep-3");
        assert_eq!(loaded[1].id, "rep-2");

        let after_del = store.delete("rep-3").unwrap();
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, "rep-2");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn parses_scutil_proxy_and_ps_output() {
        let scutil = r#"
<dictionary> {
  HTTPEnable : 1
  HTTPPort : 7897
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7897
  HTTPSProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7898
  SOCKSProxy : 127.0.0.1
}
"#;
        let parsed = GeminiSpeedTestService::parse_scutil_proxy_output(scutil);
        assert_eq!(parsed.https, Some(("127.0.0.1".to_string(), 7897)));
        assert_eq!(parsed.socks, Some(("127.0.0.1".to_string(), 7898)));
        assert_eq!(
            parsed.summary().as_deref(),
            Some("HTTPS 127.0.0.1:7897 · SOCKS5 127.0.0.1:7898")
        );

        let ps_out = "\
  101  2.5  0.8 /usr/local/bin/mihomo
  202 18.4  1.2 /Applications/Surge.app/Contents/MacOS/Surge
  303  0.1  0.3 /usr/sbin/syslogd
";
        let procs = GeminiSpeedTestService::parse_ps_proxy_processes(ps_out);
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[0].process_name, "Surge");
        assert_eq!(procs[0].pid, 202);
        assert!(procs[0].cpu_percent >= 15.0);
        assert_eq!(procs[1].process_name, "mihomo");
    }

    #[tokio::test]
    async fn speed_probe_session_reuses_http1_keep_alive_connection() {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let accepted_bg = Arc::clone(&accepted);

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                accepted_bg.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    loop {
                        let Ok(n) = stream.read(&mut buf).await else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        let body = b"ok";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                            body.len()
                        );
                        if stream.write_all(resp.as_bytes()).await.is_err() {
                            break;
                        }
                        if stream.write_all(body).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let session = SpeedProbeSession::new(None, Duration::from_secs(5), 2);
        let cancel = CancellationToken::new();
        let make_req = |label: &str| ProbeRequest {
            url: format!("http://{addr}/health"),
            method: Method::GET,
            body: None,
            content_type: None,
            accept: None,
            user_agent: SPEEDTEST_USER_AGENT.to_string(),
            timeout: Duration::from_secs(5),
            payload_bytes: 0,
            label: label.to_string(),
            estimated_tokens_label: None,
            is_download: false,
            force_close: false,
        };

        let m1 = session.execute(make_req("cold"), &cancel).await;
        assert!(m1.succeeded);
        assert!(!m1.reused_connection);
        assert_eq!(m1.protocol_name.as_deref(), Some("http/1.1"));

        let m2 = session.execute(make_req("warm"), &cancel).await;
        assert!(m2.succeeded);
        assert!(m2.reused_connection);
        assert_eq!(m2.handshake_seconds, 0.0);
        assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 1);

        server.abort();
    }
}
