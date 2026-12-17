//! Dual-stack (`[::1]:0` with `only_v6(true)` + `127.0.0.1:<port>`) local HTTP server for
//! `/oauth-callback`, manual callback URL parser, and browser detection/launcher.
//!
//! Matches `Sources/AntigravityServices/Auth/OAuthCallbackServer.swift`.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

use crate::error::{ServiceError, ServiceResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledBrowser {
    pub id: String,
    pub name: String,
    pub app_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthCallbackResult {
    pub code: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthCallbackStartInfo {
    pub redirect_uri: String,
    pub state: String,
}

const SUCCESS_HTML: &str = concat!(
    "<!doctype html><html><head><meta charset=\"utf-8\"><title>Antigravity View</title>",
    "<style>body{font-family:-apple-system,BlinkMacSystemFont,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh;margin:0;background:#f5f5f7;color:#1d1d1f;}",
    ".card{background:#fff;padding:32px 40px;border-radius:16px;box-shadow:0 8px 30px rgba(0,0,0,.08);text-align:center;}",
    "h2{margin:0 0 8px;color:#16a34a;}p{margin:0;color:#6e6e73;}</style></head>",
    "<body><div class=\"card\"><h2>授权成功</h2><p>可以关闭此页面并返回 Antigravity View。</p></div></body></html>"
);

struct ActiveSession {
    state: String,
    redirect_uri: String,
    result_tx: Arc<Mutex<Option<oneshot::Sender<ServiceResult<OAuthCallbackResult>>>>>,
    result_rx: Option<oneshot::Receiver<ServiceResult<OAuthCallbackResult>>>,
    cancel_token: CancellationToken,
    accept_tasks: Vec<JoinHandle<()>>,
}

/// Dual-stack local HTTP server listening on `/oauth-callback`, plus manual callback parser
/// and installed browser detection/launching.
pub struct OAuthCallbackServer {
    session: Mutex<Option<ActiveSession>>,
}

impl std::fmt::Debug for OAuthCallbackServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthCallbackServer").finish()
    }
}

impl Default for OAuthCallbackServer {
    fn default() -> Self {
        Self::new()
    }
}

impl OAuthCallbackServer {
    pub const CALLBACK_PATH: &'static str = "/oauth-callback";
    pub const MAX_REQUEST_BYTES: usize = 32 * 1024;
    pub const DEFAULT_TIMEOUT_SECS: u64 = 600;

    pub fn new() -> Self {
        Self {
            session: Mutex::new(None),
        }
    }

    /// Start listening on an ephemeral loopback port (`[::1]:0` + `127.0.0.1:<port>`).
    /// Cancels any previously active session.
    pub async fn start(&self) -> ServiceResult<OAuthCallbackStartInfo> {
        self.stop_with(ServiceError::Cancelled("OAuth flow cancelled".to_string()))
            .await;

        let state = Uuid::new_v4().to_string().to_lowercase();
        let (v6, v4, port) = bind_dual_stack()?;

        let redirect_uri = match (v6.is_some(), v4.is_some()) {
            (true, true) => format!("http://localhost:{port}{}", Self::CALLBACK_PATH),
            (false, true) => format!("http://127.0.0.1:{port}{}", Self::CALLBACK_PATH),
            (true, false) => format!("http://[::1]:{port}{}", Self::CALLBACK_PATH),
            (false, false) => {
                return Err(ServiceError::coded(
                    "OAUTH_BIND_FAILED",
                    "Failed to bind OAuth callback server: Neither IPv6 [::1] nor IPv4 127.0.0.1 could bind",
                ));
            }
        };

        let (tx, rx) = oneshot::channel();
        let result_tx = Arc::new(Mutex::new(Some(tx)));
        let cancel_token = CancellationToken::new();
        let mut accept_tasks = Vec::new();

        for listener in [v6, v4].into_iter().flatten() {
            let expected_state = state.clone();
            let tx_shared = Arc::clone(&result_tx);
            let token = cancel_token.clone();
            accept_tasks.push(tokio::spawn(async move {
                accept_loop(listener, expected_state, tx_shared, token).await;
            }));
        }

        let start_info = OAuthCallbackStartInfo {
            redirect_uri: redirect_uri.clone(),
            state: state.clone(),
        };

        let mut guard = self.session.lock().await;
        *guard = Some(ActiveSession {
            state,
            redirect_uri,
            result_tx,
            result_rx: Some(rx),
            cancel_token,
            accept_tasks,
        });

        Ok(start_info)
    }

    /// Return the currently active redirect URI, if a session has been started.
    pub async fn active_redirect_uri(&self) -> Option<String> {
        self.session
            .lock()
            .await
            .as_ref()
            .map(|s| s.redirect_uri.clone())
    }

    /// Wait for the OAuth callback (from browser redirect or manual submission) up to `timeout_secs`
    /// (defaults to 600s).
    pub async fn wait_for_callback(
        &self,
        timeout_secs: Option<u64>,
    ) -> ServiceResult<OAuthCallbackResult> {
        let rx = {
            let mut guard = self.session.lock().await;
            let session = guard.as_mut().ok_or_else(|| {
                ServiceError::Cancelled("OAuth callback server is not running".to_string())
            })?;
            session.result_rx.take().ok_or_else(|| {
                ServiceError::Cancelled("OAuth callback is already being awaited".to_string())
            })?
        };

        let timeout_duration = Duration::from_secs(timeout_secs.unwrap_or(Self::DEFAULT_TIMEOUT_SECS));
        let outcome = match tokio::time::timeout(timeout_duration, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(ServiceError::Cancelled("OAuth flow cancelled".to_string())),
            Err(_) => Err(ServiceError::Timeout(
                "OAuth callback timed out after 10 minutes".to_string(),
            )),
        };

        self.cleanup_session().await;
        outcome
    }

    /// Manually submit a callback URL/path/query string to complete an active OAuth flow.
    pub async fn submit_manual_callback(&self, input: &str) -> ServiceResult<OAuthCallbackResult> {
        let (expected_state, tx_shared, has_unclaimed_rx) = {
            let guard = self.session.lock().await;
            match guard.as_ref() {
                Some(s) => (
                    if s.state.is_empty() {
                        None
                    } else {
                        Some(s.state.clone())
                    },
                    Some(Arc::clone(&s.result_tx)),
                    s.result_rx.is_some(),
                ),
                None => (None, None, false),
            }
        };

        let parsed = Self::parse_manual_callback_url(input, expected_state.as_deref())?;

        if let Some(tx_shared) = tx_shared {
            if let Some(tx) = tx_shared.lock().await.take() {
                let _ = tx.send(Ok(parsed.clone()));
            }
            // Stop listeners immediately; if `wait_for_callback` has not yet claimed `result_rx`,
            // preserve the session entry so the waiter receives the buffered manual callback.
            if has_unclaimed_rx {
                let guard = self.session.lock().await;
                if let Some(sess) = guard.as_ref() {
                    sess.cancel_token.cancel();
                }
            } else {
                self.cleanup_session().await;
            }
        }

        Ok(parsed)
    }

    /// Cancel any active OAuth callback wait and close listening sockets.
    pub async fn cancel(&self) {
        self.stop_with(ServiceError::Cancelled("OAuth flow cancelled".to_string()))
            .await;
    }

    async fn stop_with(&self, err: ServiceError) {
        let old = self.session.lock().await.take();
        if let Some(sess) = old {
            sess.cancel_token.cancel();
            for handle in sess.accept_tasks {
                handle.abort();
            }
            if let Some(tx) = sess.result_tx.lock().await.take() {
                let _ = tx.send(Err(err));
            }
        }
    }

    async fn cleanup_session(&self) {
        let old = self.session.lock().await.take();
        if let Some(sess) = old {
            sess.cancel_token.cancel();
            for handle in sess.accept_tasks {
                handle.abort();
            }
        }
    }

    /// Parse full `http(s)://...`, host-relative `localhost:<port>/oauth-callback?...`,
    /// relative `/oauth-callback?...`, or raw query string `code=...&state=...`.
    pub fn parse_manual_callback_url(
        raw: &str,
        expected_state: Option<&str>,
    ) -> ServiceResult<OAuthCallbackResult> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ServiceError::coded(
                "INVALID_CALLBACK_URL",
                "Invalid callback URL: Empty input",
            ));
        }

        let normalized = if has_leading_url_scheme(trimmed) {
            trimmed.to_string()
        } else if trimmed.starts_with('/') {
            format!("http://localhost{trimmed}")
        } else if let Some(rest) = trimmed.strip_prefix('?') {
            format!("http://localhost{}?{rest}", Self::CALLBACK_PATH)
        } else if trimmed
            .split_once('?')
            .is_some_and(|(before_q, _)| !before_q.contains('='))
        {
            format!("http://{trimmed}")
        } else {
            format!("http://localhost{}?{trimmed}", Self::CALLBACK_PATH)
        };

        let url = Url::parse(&normalized).map_err(|e| {
            ServiceError::coded(
                "INVALID_CALLBACK_URL",
                format!("Invalid callback URL: Could not parse query parameters ({e})"),
            )
        })?;

        if url.query().is_none() {
            return Err(ServiceError::coded(
                "INVALID_CALLBACK_URL",
                "Invalid callback URL: Could not parse query parameters",
            ));
        }

        let mut code = String::new();
        let mut state = String::new();
        for (k, v) in url.query_pairs() {
            if k == "code" && code.is_empty() {
                code = v.trim().to_string();
            } else if k == "state" && state.is_empty() {
                state = v.trim().to_string();
            }
        }

        if code.is_empty() {
            return Err(ServiceError::coded(
                "MISSING_CODE",
                "OAuth callback missing code parameter",
            ));
        }

        if let Some(expected) = expected_state.filter(|s| !s.is_empty()) {
            if state != expected {
                return Err(ServiceError::coded(
                    "STATE_MISMATCH",
                    "OAuth state mismatch",
                ));
            }
        }

        Ok(OAuthCallbackResult { code, state })
    }

    /// Detect installed browsers on the current host.
    pub fn detect_browsers() -> Vec<InstalledBrowser> {
        #[cfg(target_os = "macos")]
        {
            const CANDIDATES: &[(&str, &str, &str)] = &[
                ("chrome", "Google Chrome", "/Applications/Google Chrome.app"),
                ("edge", "Microsoft Edge", "/Applications/Microsoft Edge.app"),
                ("safari", "Safari", "/Applications/Safari.app"),
                ("firefox", "Firefox", "/Applications/Firefox.app"),
                ("brave", "Brave Browser", "/Applications/Brave Browser.app"),
                ("chromium", "Chromium", "/Applications/Chromium.app"),
                ("vivaldi", "Vivaldi", "/Applications/Vivaldi.app"),
                ("opera", "Opera", "/Applications/Opera.app"),
            ];
            CANDIDATES
                .iter()
                .filter(|(_, _, path)| Path::new(path).exists())
                .map(|(id, name, path)| InstalledBrowser {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                    app_path: (*path).to_string(),
                })
                .collect()
        }

        #[cfg(target_os = "windows")]
        {
            let candidates: &[(&str, &str, &str)] = &[
                (
                    "chrome",
                    "Google Chrome",
                    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                ),
                (
                    "edge",
                    "Microsoft Edge",
                    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                ),
                (
                    "firefox",
                    "Firefox",
                    r"C:\Program Files\Mozilla Firefox\firefox.exe",
                ),
                (
                    "brave",
                    "Brave Browser",
                    r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
                ),
            ];
            candidates
                .iter()
                .filter(|(_, _, path)| Path::new(path).exists())
                .map(|(id, name, path)| InstalledBrowser {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                    app_path: (*path).to_string(),
                })
                .collect()
        }

        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            const CANDIDATES: &[(&str, &str, &str)] = &[
                ("chrome", "Google Chrome", "/usr/bin/google-chrome"),
                ("chromium", "Chromium", "/usr/bin/chromium"),
                ("firefox", "Firefox", "/usr/bin/firefox"),
                ("brave", "Brave Browser", "/usr/bin/brave-browser"),
                ("edge", "Microsoft Edge", "/usr/bin/microsoft-edge"),
            ];
            CANDIDATES
                .iter()
                .filter(|(_, _, path)| Path::new(path).exists())
                .map(|(id, name, path)| InstalledBrowser {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                    app_path: (*path).to_string(),
                })
                .collect()
        }
    }

    /// Alias matching Swift `detectInstalledBrowsers()`.
    pub fn detect_installed_browsers() -> Vec<InstalledBrowser> {
        Self::detect_browsers()
    }

    /// Open a URL in the preferred browser (`"system"`, `"custom"`, or browser id).
    pub fn open_in_browser(
        url: &str,
        preferred_browser: &str,
        custom_browser_path: &str,
    ) -> ServiceResult<()> {
        let parsed = Url::parse(url)?;
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return Err(ServiceError::coded(
                "INVALID_BROWSER_URL",
                format!("Refusing to open non-http(s) URL scheme: {scheme}"),
            ));
        }

        #[cfg(target_os = "macos")]
        {
            let trimmed_custom = custom_browser_path.trim();
            if preferred_browser == "custom"
                && !trimmed_custom.is_empty()
                && trimmed_custom.starts_with('/')
                && Path::new(trimmed_custom).exists()
            {
                Command::new("/usr/bin/open")
                    .args(["-a", trimmed_custom, parsed.as_str()])
                    .spawn()?;
                return Ok(());
            }

            if preferred_browser != "system" {
                if let Some(hit) = Self::detect_browsers()
                    .into_iter()
                    .find(|b| b.id == preferred_browser)
                {
                    Command::new("/usr/bin/open")
                        .args(["-a", &hit.app_path, parsed.as_str()])
                        .spawn()?;
                    return Ok(());
                }
            }

            Command::new("/usr/bin/open")
                .arg(parsed.as_str())
                .spawn()?;
            Ok(())
        }

        #[cfg(target_os = "windows")]
        {
            let trimmed_custom = custom_browser_path.trim();
            if preferred_browser == "custom"
                && !trimmed_custom.is_empty()
                && Path::new(trimmed_custom).exists()
            {
                Command::new(trimmed_custom).arg(parsed.as_str()).spawn()?;
                return Ok(());
            }
            if preferred_browser != "system" {
                if let Some(hit) = Self::detect_browsers()
                    .into_iter()
                    .find(|b| b.id == preferred_browser)
                {
                    Command::new(&hit.app_path).arg(parsed.as_str()).spawn()?;
                    return Ok(());
                }
            }
            Command::new("cmd")
                .args(["/C", "start", "", parsed.as_str()])
                .spawn()?;
            Ok(())
        }

        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            let trimmed_custom = custom_browser_path.trim();
            if preferred_browser == "custom"
                && !trimmed_custom.is_empty()
                && Path::new(trimmed_custom).exists()
            {
                Command::new(trimmed_custom).arg(parsed.as_str()).spawn()?;
                return Ok(());
            }
            if preferred_browser != "system" {
                if let Some(hit) = Self::detect_browsers()
                    .into_iter()
                    .find(|b| b.id == preferred_browser)
                {
                    Command::new(&hit.app_path).arg(parsed.as_str()).spawn()?;
                    return Ok(());
                }
            }
            Command::new("xdg-open").arg(parsed.as_str()).spawn()?;
            Ok(())
        }
    }
}

/// Returns `true` only when `s` starts with a valid RFC 3986 scheme followed by `://`
/// (e.g. `http://` or `https://`), avoiding false positives when `://` appears inside
/// query parameters such as `iss=https://accounts.google.com`.
fn has_leading_url_scheme(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once("://") else {
        return false;
    };
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

async fn accept_loop(
    listener: TcpListener,
    expected_state: String,
    result_tx: Arc<Mutex<Option<oneshot::Sender<ServiceResult<OAuthCallbackResult>>>>>,
    cancel_token: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            _ = cancel_token.cancelled() => break,
            res = listener.accept() => res,
        };

        let Ok((stream, _)) = accepted else {
            break;
        };

        let completed = handle_client(stream, &expected_state, &result_tx).await;
        if completed {
            cancel_token.cancel();
            break;
        }
    }
}

async fn handle_client(
    mut stream: TcpStream,
    expected_state: &str,
    result_tx: &Arc<Mutex<Option<oneshot::Sender<ServiceResult<OAuthCallbackResult>>>>>,
) -> bool {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];

    let read_res = tokio::time::timeout(Duration::from_secs(5), async {
        while buf.len() < OAuthCallbackServer::MAX_REQUEST_BYTES {
            let remaining = OAuthCallbackServer::MAX_REQUEST_BYTES - buf.len();
            let to_read = remaining.min(chunk.len());
            let n = stream.read(&mut chunk[..to_read]).await?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        Ok::<(), std::io::Error>(())
    })
    .await;

    if read_res.is_err() || buf.is_empty() {
        return false;
    }

    let req_text = String::from_utf8_lossy(&buf);
    let Some(first_line) = req_text.split("\r\n").next() else {
        return false;
    };
    let mut parts = first_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return false;
    };

    if method.eq_ignore_ascii_case("OPTIONS") {
        let _ = send_http(&mut stream, "200 OK", "text/plain", "").await;
        return false;
    }

    let path_matches = target == OAuthCallbackServer::CALLBACK_PATH
        || target.starts_with("/oauth-callback?");
    if !path_matches {
        let _ = send_http(
            &mut stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            "Not Found",
        )
        .await;
        return false;
    }

    match OAuthCallbackServer::parse_manual_callback_url(target, Some(expected_state)) {
        Ok(result) => {
            let _ = send_http(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                SUCCESS_HTML,
            )
            .await;
            if let Some(tx) = result_tx.lock().await.take() {
                let _ = tx.send(Ok(result));
            }
            true
        }
        Err(err) => {
            let body = format!("Authorization failed: {err}");
            let _ = send_http(
                &mut stream,
                "400 Bad Request",
                "text/plain; charset=utf-8",
                &body,
            )
            .await;
            false
        }
    }
}

async fn send_http(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let body_bytes = body.as_bytes();
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body_bytes).await?;
    stream.flush().await?;
    Ok(())
}

fn bind_dual_stack() -> ServiceResult<(Option<TcpListener>, Option<TcpListener>, u16)> {
    if let Some((v6, port)) = bind_ipv6(0) {
        let v4 = bind_ipv4(port).map(|(l, _)| l);
        return Ok((Some(v6), v4, port));
    }
    if let Some((v4, port)) = bind_ipv4(0) {
        let v6 = bind_ipv6(port).map(|(l, _)| l);
        return Ok((v6, Some(v4), port));
    }
    Err(ServiceError::coded(
        "OAUTH_BIND_FAILED",
        "Failed to bind OAuth callback server: Neither IPv6 [::1] nor IPv4 127.0.0.1 could bind",
    ))
}

fn bind_ipv6(port: u16) -> Option<(TcpListener, u16)> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP)).ok()?;
    let _ = socket.set_reuse_address(true);
    let _ = socket.set_only_v6(true);
    let addr = SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, port, 0, 0));
    socket.bind(&addr.into()).ok()?;
    socket.listen(8).ok()?;
    socket.set_nonblocking(true).ok()?;
    let std_listener: std::net::TcpListener = socket.into();
    let actual_port = std_listener.local_addr().ok()?.port();
    let tokio_listener = TcpListener::from_std(std_listener).ok()?;
    Some((tokio_listener, actual_port))
}

fn bind_ipv4(port: u16) -> Option<(TcpListener, u16)> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).ok()?;
    let _ = socket.set_reuse_address(true);
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    socket.bind(&addr.into()).ok()?;
    socket.listen(8).ok()?;
    socket.set_nonblocking(true).ok()?;
    let std_listener: std::net::TcpListener = socket.into();
    let actual_port = std_listener.local_addr().ok()?.port();
    let tokio_listener = TcpListener::from_std(std_listener).ok()?;
    Some((tokio_listener, actual_port))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn test_oauth_manual_callback_parsing() {
        assert_send_sync::<OAuthCallbackServer>();
        assert_send_sync::<InstalledBrowser>();
        assert_send_sync::<OAuthCallbackResult>();

        let state = "state-123";
        let r1 = OAuthCallbackServer::parse_manual_callback_url(
            "http://localhost:5555/oauth-callback?code=abc&state=state-123",
            Some(state),
        )
        .unwrap();
        assert_eq!(r1.code, "abc");
        assert_eq!(r1.state, state);

        let r2 = OAuthCallbackServer::parse_manual_callback_url(
            "/oauth-callback?code=xyz&state=state-123",
            Some(state),
        )
        .unwrap();
        assert_eq!(r2.code, "xyz");

        let r3 = OAuthCallbackServer::parse_manual_callback_url(
            "code=raw99&state=state-123",
            Some(state),
        )
        .unwrap();
        assert_eq!(r3.code, "raw99");

        let r4 = OAuthCallbackServer::parse_manual_callback_url(
            "?code=qmark&state=state-123",
            Some(state),
        )
        .unwrap();
        assert_eq!(r4.code, "qmark");

        // Google OAuth callbacks include `iss=https://accounts.google.com` and URL scopes containing `://`
        let r5 = OAuthCallbackServer::parse_manual_callback_url(
            "/oauth-callback?state=state-123&iss=https://accounts.google.com&code=4/0Abco6Uk&scope=email%20https://www.googleapis.com/auth/userinfo.email",
            Some(state),
        )
        .unwrap();
        assert_eq!(r5.code, "4/0Abco6Uk");
        assert_eq!(r5.state, state);

        // Chrome address bar copy without `http://` scheme
        let r6 = OAuthCallbackServer::parse_manual_callback_url(
            "localhost:53234/oauth-callback?state=state-123&iss=https://accounts.google.com&code=4/0Chrome",
            Some(state),
        )
        .unwrap();
        assert_eq!(r6.code, "4/0Chrome");
        assert_eq!(r6.state, state);

        // Raw query string containing `://` in `iss`
        let r7 = OAuthCallbackServer::parse_manual_callback_url(
            "state=state-123&iss=https://accounts.google.com&code=4/0RawQuery",
            Some(state),
        )
        .unwrap();
        assert_eq!(r7.code, "4/0RawQuery");
        assert_eq!(r7.state, state);

        // State mismatch rejected
        let mismatch = OAuthCallbackServer::parse_manual_callback_url(
            "code=abc&state=wrong",
            Some(state),
        )
        .unwrap_err();
        assert_eq!(mismatch.code(), Some("STATE_MISMATCH"));

        // Missing code rejected
        let missing = OAuthCallbackServer::parse_manual_callback_url(
            "state=state-123",
            Some(state),
        )
        .unwrap_err();
        assert_eq!(missing.code(), Some("MISSING_CODE"));
    }

    #[tokio::test]
    async fn live_callback_server_accepts_http_callback_and_returns_chinese_html() {
        let server = Arc::new(OAuthCallbackServer::new());
        let start = server.start().await.unwrap();
        assert!(start.redirect_uri.ends_with("/oauth-callback"));

        let waiter = {
            let s = Arc::clone(&server);
            tokio::spawn(async move { s.wait_for_callback(Some(5)).await })
        };

        let callback_url = format!(
            "{}?state={}&iss=https://accounts.google.com&code=live_code_77&scope=https://www.googleapis.com/auth/userinfo.email",
            start.redirect_uri, start.state
        );
        let resp = reqwest::get(&callback_url).await.unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let html = resp.text().await.unwrap();
        assert!(html.contains("授权成功"));

        let result = waiter.await.unwrap().unwrap();
        assert_eq!(result.code, "live_code_77");
        assert_eq!(result.state, start.state);
    }

    #[tokio::test]
    async fn manual_callback_unblocks_waiter() {
        let server = Arc::new(OAuthCallbackServer::new());
        let start = server.start().await.unwrap();

        let waiter = {
            let s = Arc::clone(&server);
            tokio::spawn(async move { s.wait_for_callback(Some(5)).await })
        };

        let submitted = server
            .submit_manual_callback(&format!("code=manual_ok&state={}", start.state))
            .await
            .unwrap();
        assert_eq!(submitted.code, "manual_ok");

        let waited = waiter.await.unwrap().unwrap();
        assert_eq!(waited.code, "manual_ok");
    }
}
