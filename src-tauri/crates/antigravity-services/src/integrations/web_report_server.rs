use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use antigravity_core::domain::{QuotaProjection, TierNormalizer};
use antigravity_core::models::Account;
use antigravity_core::storage::{AccountStore, ConfigStore};
use chrono::{DateTime, NaiveDate, Utc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::error::{ServiceError, ServiceResult};
use crate::integrations::deep_link_and_ecosystem::parse_rfc3986_query_items;
use crate::integrations::local_ws_server::constant_time_eq;
use crate::quota::QuotaRefreshScheduler;

struct ReportServerState {
    active_port: Option<u16>,
    cancel_token: Option<CancellationToken>,
    accept_task: Option<JoinHandle<()>>,
    last_collected_at: Option<DateTime<Utc>>,
    refresh_in_flight: bool,
}

impl Default for ReportServerState {
    fn default() -> Self {
        Self {
            active_port: None,
            cancel_token: None,
            accept_task: None,
            last_collected_at: None,
            refresh_in_flight: false,
        }
    }
}

struct ReportServerInner {
    config_store: Arc<ConfigStore>,
    account_store: Arc<AccountStore>,
    quota_scheduler: Arc<QuotaRefreshScheduler>,
    state: Mutex<ReportServerState>,
}

/// HTTP Web Report Server (`18081..18180`, bound to `0.0.0.0`, mandatory `token` auth,
/// `Cache-Control: no-store`, `Connection: close`, `format=md|yaml` & `render=1` HTML,
/// 10-minute on-demand quota refresh).
#[derive(Clone)]
pub struct WebReportHttpServer {
    inner: Arc<ReportServerInner>,
}

impl std::fmt::Debug for WebReportHttpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebReportHttpServer").finish()
    }
}

impl WebReportHttpServer {
    pub const DEFAULT_PORT: u16 = 18081;
    pub const PORT_RANGE: u16 = 100;
    pub const STALE_REFRESH_SECONDS: i64 = 600;

    pub fn new(
        config_store: Arc<ConfigStore>,
        account_store: Arc<AccountStore>,
        quota_scheduler: Arc<QuotaRefreshScheduler>,
    ) -> Self {
        Self {
            inner: Arc::new(ReportServerInner {
                config_store,
                account_store,
                quota_scheduler,
                state: Mutex::new(ReportServerState::default()),
            }),
        }
    }

    pub async fn current_port(&self) -> Option<u16> {
        self.inner.state.lock().await.active_port
    }

    pub async fn start(&self) -> ServiceResult<u16> {
        self.stop().await;

        let cfg = self.inner.config_store.load();
        if !cfg.report_enabled || cfg.report_token.trim().is_empty() {
            return Ok(0);
        }

        let base_port = cfg.report_port.clamp(1024, u16::MAX as i32) as u16;
        let mut bound: Option<(u16, TcpListener)> = None;
        for offset in 0..Self::PORT_RANGE {
            let Some(port) = base_port.checked_add(offset) else {
                break;
            };
            if let Ok(listener) = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
                bound = Some((port, listener));
                break;
            }
        }

        let Some((port, listener)) = bound else {
            return Err(ServiceError::Message(format!(
                "Web Report 端口 {}..{} 不可用",
                base_port,
                u32::from(base_port) + u32::from(Self::PORT_RANGE) - 1
            )));
        };

        let cancel_token = CancellationToken::new();
        let loop_cancel = cancel_token.clone();
        let server_clone = self.clone();
        let accept_task = tokio::spawn(async move {
            server_clone.accept_loop(listener, loop_cancel).await;
        });

        let mut st = self.inner.state.lock().await;
        st.active_port = Some(port);
        st.cancel_token = Some(cancel_token);
        st.accept_task = Some(accept_task);

        Ok(port)
    }

    pub async fn stop(&self) {
        let accept_task = {
            let mut st = self.inner.state.lock().await;
            if let Some(cancel) = st.cancel_token.take() {
                cancel.cancel();
            }
            let task = st.accept_task.take();
            st.active_port = None;
            task
        };

        if let Some(task) = accept_task {
            task.abort();
            let _ = task.await;
        }
    }

    async fn accept_loop(self, listener: TcpListener, cancel: CancellationToken) {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                accepted = listener.accept() => {
                    let Ok((stream, _peer)) = accepted else {
                        continue;
                    };
                    let server = self.clone();
                    tokio::spawn(async move {
                        server.handle_client(stream).await;
                    });
                }
            }
        }
    }

    async fn handle_client(&self, mut stream: TcpStream) {
        let mut buf = vec![0u8; 16 * 1024];
        let read_res = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await;
        let Ok(Ok(n)) = read_res else {
            return;
        };
        if n == 0 {
            return;
        }

        let req_text = String::from_utf8_lossy(&buf[..n]);
        let Some(first_line) = req_text.split("\r\n").next() else {
            return;
        };
        let parts: Vec<&str> = first_line.split_whitespace().collect();
        if parts.len() < 2 {
            return;
        }
        let method = parts[0].to_ascii_uppercase();
        let raw_target = parts[1];

        if method == "OPTIONS" {
            send_http_response(&mut stream, "200 OK", "text/plain", "").await;
            return;
        }
        if method != "GET" {
            send_http_response(
                &mut stream,
                "405 Method Not Allowed",
                "text/plain; charset=utf-8",
                "Method Not Allowed",
            )
            .await;
            return;
        }

        let parsed = Url::parse(&format!("http://localhost{raw_target}")).ok();
        let Some(parsed) = parsed.filter(|u| u.path() == "/report") else {
            send_http_response(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                "Not Found",
            )
            .await;
            return;
        };

        let mut query: HashMap<String, String> = HashMap::new();
        if let Some(raw_q) = parsed.query() {
            for (k, v) in parse_rfc3986_query_items(raw_q) {
                query.insert(k.to_ascii_lowercase(), v);
            }
        }

        let cfg = self.inner.config_store.load();
        let provided_token = query.get("token").map(String::as_str);
        if cfg.report_token.is_empty()
            || !provided_token.is_some_and(|t| constant_time_eq(t, &cfg.report_token))
        {
            send_http_response(
                &mut stream,
                "401 Unauthorized",
                "text/plain; charset=utf-8",
                "Unauthorized",
            )
            .await;
            return;
        }

        // On-demand refresh if > 10 minutes stale and auto-refresh is enabled
        if cfg.auto_refresh_minutes > 0 {
            let should_refresh = {
                let mut st = self.inner.state.lock().await;
                let is_stale = st
                    .last_collected_at
                    .map(|t| (Utc::now() - t).num_seconds() > Self::STALE_REFRESH_SECONDS)
                    .unwrap_or(true);
                if !st.refresh_in_flight && is_stale {
                    st.refresh_in_flight = true;
                    true
                } else {
                    false
                }
            };
            if should_refresh {
                let _ = self.inner.quota_scheduler.refresh_all_accounts(false).await;
                let mut st = self.inner.state.lock().await;
                st.last_collected_at = Some(Utc::now());
                st.refresh_in_flight = false;
            }
        }

        let collected_at = {
            let st = self.inner.state.lock().await;
            st.last_collected_at.unwrap_or_else(distant_past_utc)
        };
        let generated_at = Utc::now();
        let accounts = self
            .inner
            .account_store
            .list_accounts(false)
            .unwrap_or_default();

        let render_raw = query
            .get("render")
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let render_html = matches!(render_raw.as_str(), "1" | "true" | "yes" | "on");
        let format = query
            .get("format")
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "md".to_string());

        if render_html {
            let html = Self::render_html_report(&accounts, generated_at, collected_at);
            send_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", &html).await;
        } else if format == "yaml" || format == "yml" {
            let yaml = Self::render_yaml_report(&accounts, generated_at, collected_at);
            send_http_response(
                &mut stream,
                "200 OK",
                "application/x-yaml; charset=utf-8",
                &yaml,
            )
            .await;
        } else {
            let md = Self::render_markdown_report(&accounts, generated_at, collected_at);
            send_http_response(&mut stream, "200 OK", "text/markdown; charset=utf-8", &md).await;
        }
    }

    pub fn render_markdown_report(
        accounts: &[Account],
        generated_at: DateTime<Utc>,
        collected_at: DateTime<Utc>,
    ) -> String {
        let mut lines = vec![
            "# Antigravity Quota Report".to_string(),
            String::new(),
            format!("- generated_at: `{}`", format_iso8601(generated_at)),
            format!("- data_collected_at: `{}`", format_iso8601(collected_at)),
            format!("- total_accounts: `{}`", accounts.len()),
            String::new(),
            "| Account | Tier | Status | Models / Remaining |".to_string(),
            "| :--- | :--- | :--- | :--- |".to_string(),
        ];

        for acc in accounts {
            let q = acc.quota.as_ref().map(QuotaProjection::effective_now);
            let tier = TierNormalizer::normalize(
                q.as_ref().and_then(|q| q.subscription_tier.as_deref()),
            )
            .label;
            let status = if acc.disabled {
                format!("disabled({})", acc.disabled_reason.as_deref().unwrap_or(""))
            } else if acc.pending_oauth {
                "pending_oauth".to_string()
            } else if q.as_ref().is_some_and(|q| q.is_forbidden) {
                "forbidden".to_string()
            } else {
                "ok".to_string()
            };
            let model_str: String = q
                .as_ref()
                .map(|q| {
                    q.models
                        .iter()
                        .take(6)
                        .map(|m| format!("{}: {}%", m.name, m.percentage))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let model_col = if model_str.is_empty() {
                "—"
            } else {
                model_str.as_str()
            };
            lines.push(format!(
                "| {} | {} | {} | {} |",
                acc.email, tier, status, model_col
            ));
        }

        let mut out = lines.join("\n");
        out.push('\n');
        out
    }

    pub fn render_yaml_report(
        accounts: &[Account],
        generated_at: DateTime<Utc>,
        collected_at: DateTime<Utc>,
    ) -> String {
        let mut out = format!(
            "generated_at: \"{}\"\n\
data_collected_at: \"{}\"\n\
platform: \"Antigravity IDE\"\n\
accounts:",
            format_iso8601(generated_at),
            format_iso8601(collected_at)
        );

        for acc in accounts {
            let q = acc.quota.as_ref().map(QuotaProjection::effective_now);
            let tier = TierNormalizer::normalize(
                q.as_ref().and_then(|q| q.subscription_tier.as_deref()),
            )
            .label;
            out.push_str(&format!(
                "\n  - email: \"{}\"\n    tier: \"{}\"\n    disabled: {}\n    models:\n",
                escape_yaml_quoted(&acc.email),
                escape_yaml_quoted(&tier),
                acc.disabled
            ));
            if let Some(q) = q {
                for m in &q.models {
                    out.push_str(&format!(
                        "      - name: \"{}\"\n        remaining: {}\n        used: {}\n        reset_time: \"{}\"\n",
                        escape_yaml_quoted(&m.name),
                        m.percentage,
                        100 - m.percentage,
                        escape_yaml_quoted(&m.reset_time)
                    ));
                }
            }
        }
        out.push('\n');
        out
    }

    pub fn render_html_report(
        accounts: &[Account],
        generated_at: DateTime<Utc>,
        _collected_at: DateTime<Utc>,
    ) -> String {
        let mut rows = String::new();
        for acc in accounts {
            let q = acc.quota.as_ref().map(QuotaProjection::effective_now);
            let tier = TierNormalizer::normalize(
                q.as_ref().and_then(|q| q.subscription_tier.as_deref()),
            )
            .label;
            let status = if acc.disabled {
                "Disabled"
            } else if q.as_ref().is_some_and(|q| q.is_forbidden) {
                "Forbidden"
            } else {
                "Active"
            };
            let models: String = q
                .as_ref()
                .map(|q| {
                    q.models
                        .iter()
                        .take(6)
                        .map(|m| format!("{}: <b>{}%</b>", escape_html(&m.name), m.percentage))
                        .collect::<Vec<_>>()
                        .join(" · ")
                })
                .unwrap_or_default();
            rows.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape_html(&acc.email),
                escape_html(&tier),
                status,
                models
            ));
        }

        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Antigravity Quota Report</title>\n\
<style>body{{font-family:-apple-system,sans-serif;padding:24px;background:#f5f5f7;color:#1d1d1f}}\n\
table{{border-collapse:collapse;width:100%;background:#fff;border-radius:12px;overflow:hidden;box-shadow:0 2px 10px rgba(0,0,0,.06)}}\n\
th,td{{padding:10px 14px;border-bottom:1px solid #ececec;text-align:left;font-size:13px}}th{{background:#fafafa}}</style>\n\
</head><body><h1>Antigravity Quota Report</h1><p>Generated: {}</p>\n\
<table><thead><tr><th>Account</th><th>Tier</th><th>Status</th><th>Quota</th></tr></thead><tbody>{}</tbody></table></body></html>",
            format_iso8601(generated_at),
            rows
        )
    }
}

async fn send_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) {
    let body_bytes = body.as_bytes();
    let header = format!(
        "HTTP/1.1 {status}\r\n\
Content-Type: {content_type}\r\n\
Content-Length: {}\r\n\
Cache-Control: no-store\r\n\
Connection: close\r\n\
\r\n",
        body_bytes.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    let _ = stream.write_all(body_bytes).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

fn format_iso8601(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn distant_past_utc() -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(1, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|ndt| ndt.and_utc())
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).unwrap())
}

fn escape_yaml_quoted(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::{ModelQuota, QuotaData};
    use antigravity_core::storage::{AccountGroupStore, GroupSettingsStore, QuotaHistoryStore};
    use antigravity_core::DataPaths;
    use uuid::Uuid;

    use crate::auth::GoogleOAuthService;
    use crate::quota::{AgyCliQuotaFetcher, CloudCodeHttpClient};

    #[test]
    fn test_web_report_rendering() {
        let mut acc = Account::new("rep@example.com");
        acc.quota = Some(QuotaData {
            models: vec![ModelQuota::new(
                "gemini-3.1-pro-high",
                None,
                80,
                "2099-01-01T00:00:00Z",
                None,
            )],
            subscription_tier: Some("G1_PRO_TIER".to_string()),
            ..QuotaData::default()
        });
        let now = Utc::now();

        let md = WebReportHttpServer::render_markdown_report(&[acc.clone()], now, now);
        assert!(md.contains("rep@example.com"));
        assert!(md.contains("PRO"));
        assert!(md.contains("80%"));

        let yaml = WebReportHttpServer::render_yaml_report(&[acc.clone()], now, now);
        assert!(yaml.contains("remaining: 80"));
        assert!(yaml.contains("used: 20"));

        let html = WebReportHttpServer::render_html_report(&[acc], now, now);
        assert!(html.contains("<table>"));
        assert!(html.contains("rep@example.com"));
    }

    async fn http_raw(port: u16, req: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("connect");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).await.unwrap();
        String::from_utf8_lossy(&resp).into_owned()
    }

    #[tokio::test]
    async fn test_web_report_http_endpoints_auth_and_formats() {
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let base_port = probe.local_addr().unwrap().port() as i32;
        drop(probe);

        let root = std::env::temp_dir().join(format!("agv-report-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        paths.ensure_directories_exist().unwrap();

        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        config_store
            .update(|c| {
                c.report_enabled = true;
                c.report_port = base_port;
                c.report_token = "secret-report-tok".to_string();
                c.auto_refresh_minutes = 0; // disable live refresh during unit test
            })
            .unwrap();

        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let mut acc = Account::new("http-rep@example.com");
        acc.quota = Some(QuotaData {
            models: vec![ModelQuota::new("gemini-3.1-pro-high", None, 60, "", None)],
            subscription_tier: Some("G1_PRO_TIER".to_string()),
            ..QuotaData::default()
        });
        account_store.upsert_account(acc, true).unwrap();

        let cloud_code = CloudCodeHttpClient::new();
        let agy_fetcher = Arc::new(AgyCliQuotaFetcher::new(
            paths.clone(),
            Arc::clone(&config_store),
            cloud_code.clone(),
        ));
        let quota_scheduler = Arc::new(QuotaRefreshScheduler::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            Arc::new(GroupSettingsStore::new(paths.clone())),
            Arc::new(AccountGroupStore::new(&paths).unwrap()),
            Arc::new(QuotaHistoryStore::new(&paths).unwrap()),
            GoogleOAuthService::new(),
            agy_fetcher,
            cloud_code,
        ));

        let server = WebReportHttpServer::new(config_store, account_store, quota_scheduler);
        let port = server.start().await.unwrap();
        assert!(port >= 1024);

        // OPTIONS * -> 200
        let opt = http_raw(port, "OPTIONS * HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
        assert!(opt.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(opt.contains("Cache-Control: no-store\r\n"));
        assert!(opt.contains("Connection: close\r\n"));

        // POST /report -> 405
        let post = http_raw(port, "POST /report HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
        assert!(post.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"));

        // GET /other -> 404
        let not_found = http_raw(port, "GET /other HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
        assert!(not_found.starts_with("HTTP/1.1 404 Not Found\r\n"));

        // Missing/wrong token -> 401
        let unauth = http_raw(
            port,
            "GET /report?token=wrong HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await;
        assert!(unauth.starts_with("HTTP/1.1 401 Unauthorized\r\n"));

        // Default Markdown
        let md = http_raw(
            port,
            "GET /report?token=secret-report-tok HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await;
        assert!(md.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(md.contains("Content-Type: text/markdown; charset=utf-8\r\n"));
        assert!(md.contains("http-rep@example.com"));
        assert!(md.contains("60%"));

        // YAML
        let yaml = http_raw(
            port,
            "GET /report?token=secret-report-tok&format=yaml HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await;
        assert!(yaml.contains("Content-Type: application/x-yaml; charset=utf-8\r\n"));
        assert!(yaml.contains("remaining: 60"));
        assert!(yaml.contains("used: 40"));

        // HTML
        let html = http_raw(
            port,
            "GET /report?token=secret-report-tok&render=true HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await;
        assert!(html.contains("Content-Type: text/html; charset=utf-8\r\n"));
        assert!(html.contains("<table>"));
        assert!(html.contains("http-rep@example.com"));

        server.stop().await;
        assert!(server.current_port().await.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
