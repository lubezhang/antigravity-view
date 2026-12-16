//! Background local client auto-import watcher and restricted Mail Pickup OTP extractor.
//!
//! Matches `Sources/AntigravityServices/Auth/LocalAutoImportAndMailOtp.swift`:
//! - `LocalAutoImportWatcher`: 10s initial delay, 30s poll of 2 `state.vscdb` paths only (never touches Keychain),
//!   baseline tracking, cancellation via `CancellationToken`.
//! - `MailPickupOtpService`: http/https only, 12s timeout, max 5 same-scheme redirects, 512KB cap,
//!   HTML/script/style strip, 6-digit OTP extraction + 40-char context, `initial`/`changed`/`unchanged`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use antigravity_core::models::Account;
use antigravity_core::storage::{AccountStore, ConfigStore};
use chrono::Utc;
use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::redirect::Policy;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::auth::account_import::AccountImportService;
use crate::auth::google_oauth::GoogleOAuthService;
use crate::error::{ServiceError, ServiceResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OtpChangeStatus {
    Initial,
    Changed,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailPickupOtpResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub context_snippet: String,
    pub change_status: OtpChangeStatus,
    pub fetched_at: i64,
}

static RE_SCRIPT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)<script[^>]*>.*?</script>").unwrap());
static RE_STYLE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)<style[^>]*>.*?</style>").unwrap());
static RE_HTML_TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>").unwrap());
static RE_NBSP: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)&nbsp;").unwrap());
static RE_WHITESPACE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());

/// Restricted HTTP fetcher for account mail pickup URLs
/// (http/https only, 12s timeout, max 5 same-scheme redirects, 512KB cap, 6-digit OTP extraction).
#[derive(Debug, Default)]
pub struct MailPickupOtpService {
    last_code_by_account: StdMutex<HashMap<String, String>>,
}

impl MailPickupOtpService {
    pub const REQUEST_TIMEOUT_SECS: u64 = 12;
    pub const MAX_REDIRECTS: usize = 5;
    pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;

    pub fn new() -> Self {
        Self {
            last_code_by_account: StdMutex::new(HashMap::new()),
        }
    }

    /// Fetch the pickup URL, strip HTML/script/style, extract the first standalone 6-digit OTP
    /// with 40-char surrounding context, and track `initial`/`changed`/`unchanged` per account.
    pub async fn fetch_otp(
        &self,
        account_id: &str,
        url_string: &str,
    ) -> ServiceResult<MailPickupOtpResult> {
        let trimmed = url_string.trim();
        let parsed = Url::parse(trimmed).map_err(|_| {
            ServiceError::coded("INVALID_MAIL_URL", "仅支持 http / https 取件链接")
        })?;
        let initial_scheme = parsed.scheme().to_lowercase();
        if initial_scheme != "http" && initial_scheme != "https" {
            return Err(ServiceError::coded(
                "INVALID_MAIL_URL",
                "仅支持 http / https 取件链接",
            ));
        }

        let allowed_scheme = initial_scheme.clone();
        let policy = Policy::custom(move |attempt| {
            if attempt.previous().len() >= Self::MAX_REDIRECTS {
                return attempt.stop();
            }
            let next_scheme = attempt.url().scheme().to_lowercase();
            if next_scheme == allowed_scheme
                && (next_scheme == "http" || next_scheme == "https")
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });

        let client = Client::builder()
            .timeout(Duration::from_secs(Self::REQUEST_TIMEOUT_SECS))
            .redirect(policy)
            .build()?;

        let mut resp = client.get(parsed).send().await?;

        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            let remaining = Self::MAX_RESPONSE_BYTES.saturating_sub(buf.len());
            if remaining == 0 {
                break;
            }
            let take = remaining.min(chunk.len());
            buf.extend_from_slice(&chunk[..take]);
            if buf.len() >= Self::MAX_RESPONSE_BYTES {
                break;
            }
        }

        let html = String::from_utf8_lossy(&buf);
        let cleaned = Self::strip_html(&html);
        let (code, snippet) = Self::extract_six_digit_code(&cleaned);

        let change_status = {
            let mut map = self
                .last_code_by_account
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let status = match map.get(account_id) {
                Some(prev) => {
                    if let Some(ref c) = code {
                        if c != prev {
                            OtpChangeStatus::Changed
                        } else {
                            OtpChangeStatus::Unchanged
                        }
                    } else {
                        OtpChangeStatus::Unchanged
                    }
                }
                None => OtpChangeStatus::Initial,
            };
            if let Some(ref c) = code {
                map.insert(account_id.to_string(), c.clone());
            }
            status
        };

        Ok(MailPickupOtpResult {
            code,
            context_snippet: snippet,
            change_status,
            fetched_at: Utc::now().timestamp(),
        })
    }

    /// Strip `<script>`, `<style>`, HTML tags, `&nbsp;`, and collapse whitespace.
    pub fn strip_html(html: &str) -> String {
        let no_script = RE_SCRIPT.replace_all(html, " ");
        let no_style = RE_STYLE.replace_all(&no_script, " ");
        let no_tags = RE_HTML_TAG.replace_all(&no_style, " ");
        let no_nbsp = RE_NBSP.replace_all(&no_tags, " ");
        let collapsed = RE_WHITESPACE.replace_all(&no_nbsp, " ");
        collapsed.trim().to_string()
    }

    /// Extract the first standalone 6-digit OTP (`(?<![0-9])([0-9]{6})(?![0-9])`)
    /// along with up to 40 characters of context on each side.
    pub fn extract_six_digit_code(text: &str) -> (Option<String>, String) {
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let mut i = 0;

        while i < len {
            if chars[i].is_ascii_digit() {
                let start = i;
                while i < len && chars[i].is_ascii_digit() {
                    i += 1;
                }
                let run_len = i - start;
                if run_len == 6 {
                    let code: String = chars[start..i].iter().collect();
                    let ctx_start = start.saturating_sub(40);
                    let ctx_end = (i + 40).min(len);
                    let snippet: String = chars[ctx_start..ctx_end].iter().collect();
                    return (Some(code), snippet);
                }
            } else {
                i += 1;
            }
        }

        let fallback: String = chars.iter().take(160).collect();
        (None, fallback)
    }
}

/// Callback invoked whenever `LocalAutoImportWatcher` imports a newly observed local account.
pub type OnAutoImportedCallback = Arc<dyn Fn(Account) + Send + Sync>;

#[derive(Debug, Default)]
struct WatcherBaseline {
    baseline_token: Option<String>,
    baseline_established: bool,
}

struct WatcherTaskState {
    cancel_token: CancellationToken,
    handle: JoinHandle<()>,
}

/// Background local client watcher:
/// - Waits 10s after start, then polls every 30s
/// - Reads ONLY the 2 `state.vscdb` paths (never touches macOS Keychain)
/// - Establishes a baseline on first observation so pre-existing sessions are not spuriously re-imported
/// - Cancellable via `CancellationToken`
pub struct LocalAutoImportWatcher {
    config_store: Arc<ConfigStore>,
    oauth_service: GoogleOAuthService,
    account_store: Arc<AccountStore>,
    on_imported: Option<OnAutoImportedCallback>,
    candidate_paths: Vec<PathBuf>,
    initial_delay: Duration,
    poll_interval: Duration,
    baseline: Arc<Mutex<WatcherBaseline>>,
    task_state: Mutex<Option<WatcherTaskState>>,
}

impl std::fmt::Debug for LocalAutoImportWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalAutoImportWatcher")
            .field("candidate_paths", &self.candidate_paths)
            .finish()
    }
}

impl LocalAutoImportWatcher {
    pub const INITIAL_DELAY_SECS: u64 = 10;
    pub const POLL_INTERVAL_SECS: u64 = 30;

    pub fn new(
        config_store: Arc<ConfigStore>,
        oauth_service: GoogleOAuthService,
        account_store: Arc<AccountStore>,
        on_imported: Option<OnAutoImportedCallback>,
    ) -> Self {
        Self {
            config_store,
            oauth_service,
            account_store,
            on_imported,
            candidate_paths: Self::default_state_vscdb_candidates(),
            initial_delay: Duration::from_secs(Self::INITIAL_DELAY_SECS),
            poll_interval: Duration::from_secs(Self::POLL_INTERVAL_SECS),
            baseline: Arc::new(Mutex::new(WatcherBaseline::default())),
            task_state: Mutex::new(None),
        }
    }

    pub fn with_candidates(mut self, paths: Vec<PathBuf>) -> Self {
        self.candidate_paths = paths;
        self
    }

    pub fn with_intervals(mut self, initial_delay: Duration, poll_interval: Duration) -> Self {
        self.initial_delay = initial_delay;
        self.poll_interval = poll_interval;
        self
    }

    /// Default 2 `state.vscdb` locations (Antigravity IDE and Antigravity Desktop).
    pub fn default_state_vscdb_candidates() -> Vec<PathBuf> {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        #[cfg(target_os = "macos")]
        {
            vec![
                home.join("Library/Application Support/Antigravity IDE/User/globalStorage/state.vscdb"),
                home.join("Library/Application Support/Antigravity/User/globalStorage/state.vscdb"),
            ]
        }
        #[cfg(target_os = "windows")]
        {
            let appdata = dirs::config_dir().unwrap_or_else(|| home.join("AppData/Roaming"));
            vec![
                appdata.join("Antigravity IDE/User/globalStorage/state.vscdb"),
                appdata.join("Antigravity/User/globalStorage/state.vscdb"),
            ]
        }
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            let config = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
            vec![
                config.join("Antigravity IDE/User/globalStorage/state.vscdb"),
                config.join("Antigravity/User/globalStorage/state.vscdb"),
            ]
        }
    }

    /// Start the background watcher loop (cancels any prior loop first).
    pub async fn start(&self) {
        self.stop().await;

        let cancel_token = CancellationToken::new();
        let token_bg = cancel_token.clone();
        let config_store = Arc::clone(&self.config_store);
        let oauth_service = self.oauth_service.clone();
        let account_store = Arc::clone(&self.account_store);
        let on_imported = self.on_imported.clone();
        let candidates = self.candidate_paths.clone();
        let baseline = Arc::clone(&self.baseline);
        let initial_delay = self.initial_delay;
        let poll_interval = self.poll_interval;

        let handle = tokio::spawn(async move {
            tokio::select! {
                _ = token_bg.cancelled() => return,
                _ = tokio::time::sleep(initial_delay) => {}
            }
            loop {
                if token_bg.is_cancelled() {
                    break;
                }
                let _ = poll_once_inner(
                    &config_store,
                    &oauth_service,
                    &account_store,
                    on_imported.as_ref(),
                    &candidates,
                    &baseline,
                )
                .await;
                tokio::select! {
                    _ = token_bg.cancelled() => break,
                    _ = tokio::time::sleep(poll_interval) => {}
                }
            }
        });

        let mut guard = self.task_state.lock().await;
        *guard = Some(WatcherTaskState {
            cancel_token,
            handle,
        });
    }

    /// Stop the background watcher loop cleanly via its `CancellationToken`.
    pub async fn stop(&self) {
        let old = self.task_state.lock().await.take();
        if let Some(state) = old {
            state.cancel_token.cancel();
            state.handle.abort();
        }
    }

    /// Execute a single poll cycle (also useful for deterministic testing).
    pub async fn poll_once(&self) -> Option<Account> {
        poll_once_inner(
            &self.config_store,
            &self.oauth_service,
            &self.account_store,
            self.on_imported.as_ref(),
            &self.candidate_paths,
            &self.baseline,
        )
        .await
    }
}

async fn poll_once_inner(
    config_store: &ConfigStore,
    oauth_service: &GoogleOAuthService,
    account_store: &AccountStore,
    on_imported: Option<&OnAutoImportedCallback>,
    candidates: &[PathBuf],
    baseline: &Mutex<WatcherBaseline>,
) -> Option<Account> {
    if !config_store.load().auto_import_from_local_enabled {
        return None;
    }

    let mut detected: Option<String> = None;
    for path in candidates {
        if let Some(rt) = AccountImportService::read_refresh_token_from_state_vscdb(path) {
            detected = Some(rt);
            break;
        }
    }
    let rt = detected?;

    {
        let mut guard = baseline.lock().await;
        if !guard.baseline_established {
            guard.baseline_token = Some(rt);
            guard.baseline_established = true;
            return None;
        }
        if guard.baseline_token.as_deref() == Some(rt.as_str()) {
            return None;
        }
        guard.baseline_token = Some(rt.clone());
    }

    if let Ok(acc) = oauth_service.authenticate_from_refresh_token(&rt).await {
        if let Ok(saved) = account_store.upsert_account(acc, true) {
            if let Some(cb) = on_imported {
                cb(saved.clone());
            }
            return Some(saved);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn test_mail_pickup_html_extraction() {
        assert_send_sync::<MailPickupOtpService>();
        assert_send_sync::<LocalAutoImportWatcher>();
        assert_send_sync::<MailPickupOtpResult>();

        let html = "<html><style>.a{color:#123456}</style><script>const x = 654321;</script><body><p>Your verification code is <b>847291</b>. Valid for 5 minutes.</p></body></html>";
        let cleaned = MailPickupOtpService::strip_html(html);
        let (code, snippet) = MailPickupOtpService::extract_six_digit_code(&cleaned);
        assert_eq!(code.as_deref(), Some("847291"));
        assert!(snippet.contains("847291"));

        // 7-digit number must not match as 6-digit OTP
        let (none_code, _) = MailPickupOtpService::extract_six_digit_code("Order #1234567 confirmed");
        assert!(none_code.is_none());
    }

    #[tokio::test]
    async fn mail_pickup_tracks_initial_unchanged_changed_and_rejects_bad_scheme() {
        let svc = MailPickupOtpService::new();

        // Reject file://
        let err = svc.fetch_otp("acc-1", "file:///etc/passwd").await.unwrap_err();
        assert_eq!(err.code(), Some("INVALID_MAIL_URL"));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let bodies = [
                "<p>Code: 112233</p>",
                "<p>Code: 112233</p>",
                "<p>Code: 998877</p>",
            ];
            for body in bodies {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let url = format!("http://{addr}/pickup");
        let r1 = svc.fetch_otp("acc-1", &url).await.unwrap();
        assert_eq!(r1.code.as_deref(), Some("112233"));
        assert_eq!(r1.change_status, OtpChangeStatus::Initial);

        let r2 = svc.fetch_otp("acc-1", &url).await.unwrap();
        assert_eq!(r2.code.as_deref(), Some("112233"));
        assert_eq!(r2.change_status, OtpChangeStatus::Unchanged);

        let r3 = svc.fetch_otp("acc-1", &url).await.unwrap();
        assert_eq!(r3.code.as_deref(), Some("998877"));
        assert_eq!(r3.change_status, OtpChangeStatus::Changed);
    }
}
