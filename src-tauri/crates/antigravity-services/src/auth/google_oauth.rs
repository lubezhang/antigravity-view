//! Google OAuth 2.0 service for `antigravity_enterprise`.
//!
//! Matches `Sources/AntigravityServices/Auth/GoogleOAuthService.swift`:
//! - 7 scopes, `vscode/1.X.X (Antigravity/4.3.0)` User-Agent, 15s request timeouts
//! - `refresh_skew_seconds = 900`
//! - `invalid_grant` 500ms retry confirmation before failing
//! - `ensure_fresh_token` reusing existing `access_token` on transient error when >30s left

use std::time::Duration;

use antigravity_core::models::{Account, TokenData};
use chrono::Utc;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{ServiceError, ServiceResult};

/// Response returned by Google's OAuth 2.0 `/token` endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokenExchangeResponse {
    pub access_token: String,
    pub expires_in: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// Google OAuth2 v2 userinfo payload (accepts Google snake_case and emits camelCase for UI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleUserInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, alias = "given_name", skip_serializing_if = "Option::is_none")]
    pub given_name: Option<String>,
    #[serde(default, alias = "family_name", skip_serializing_if = "Option::is_none")]
    pub family_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

impl GoogleUserInfo {
    pub fn resolved_display_name(&self) -> Option<String> {
        if let Some(name) = self.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(name.to_string());
        }
        let parts: Vec<&str> = [self.given_name.as_deref(), self.family_name.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        }
    }
}

/// Google OAuth 2.0 service for `antigravity_enterprise`.
#[derive(Debug, Clone)]
pub struct GoogleOAuthService {
    client: Client,
    auth_url: String,
    token_url: String,
    user_info_url: String,
    invalid_grant_retry_delay: Duration,
}

impl Default for GoogleOAuthService {
    fn default() -> Self {
        Self::new()
    }
}

impl GoogleOAuthService {
    pub const CLIENT_KEY: &'static str = "antigravity_enterprise";
    pub const CLIENT_ID: &'static str =
        "1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com";
    pub const CLIENT_SECRET: &'static str = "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";
    pub const AUTH_URL: &'static str = "https://accounts.google.com/o/oauth2/v2/auth";
    pub const TOKEN_URL: &'static str = "https://oauth2.googleapis.com/token";
    pub const USER_INFO_URL: &'static str = "https://www.googleapis.com/oauth2/v2/userinfo";
    pub const USER_AGENT: &'static str = "vscode/1.X.X (Antigravity/4.3.0)";
    pub const REFRESH_SKEW_SECONDS: i64 = 900;
    pub const REQUEST_TIMEOUT_SECS: u64 = 15;
    pub const INVALID_GRANT_RETRY_MS: u64 = 500;
    pub const TRANSIENT_REUSE_MIN_REMAINING_SECONDS: i64 = 30;

    pub const SCOPES: &'static [&'static str] = &[
        "openid",
        "https://www.googleapis.com/auth/cloud-platform",
        "https://www.googleapis.com/auth/userinfo.email",
        "https://www.googleapis.com/auth/userinfo.profile",
        "https://www.googleapis.com/auth/cclog",
        "https://www.googleapis.com/auth/experimentsandconfigs",
        "https://www.googleapis.com/auth/aicode",
    ];

    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(Self::REQUEST_TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self::with_client(client)
    }

    pub fn with_client(client: Client) -> Self {
        Self {
            client,
            auth_url: Self::AUTH_URL.to_string(),
            token_url: Self::TOKEN_URL.to_string(),
            user_info_url: Self::USER_INFO_URL.to_string(),
            invalid_grant_retry_delay: Duration::from_millis(Self::INVALID_GRANT_RETRY_MS),
        }
    }

    pub fn with_endpoints(
        client: Client,
        token_url: impl Into<String>,
        user_info_url: impl Into<String>,
    ) -> Self {
        Self {
            client,
            auth_url: Self::AUTH_URL.to_string(),
            token_url: token_url.into(),
            user_info_url: user_info_url.into(),
            invalid_grant_retry_delay: Duration::from_millis(Self::INVALID_GRANT_RETRY_MS),
        }
    }

    pub fn with_invalid_grant_retry_delay(mut self, delay: Duration) -> Self {
        self.invalid_grant_retry_delay = delay;
        self
    }

    /// Build the Google OAuth 2.0 authorization URL with all 7 enterprise scopes.
    pub fn build_auth_url(&self, redirect_uri: &str, state: &str) -> ServiceResult<Url> {
        let mut url = Url::parse(&self.auth_url)?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs
                .append_pair("client_id", Self::CLIENT_ID)
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("response_type", "code")
                .append_pair("scope", &Self::SCOPES.join(" "))
                .append_pair("access_type", "offline")
                .append_pair("prompt", "consent")
                .append_pair("include_granted_scopes", "true");
            if !state.is_empty() {
                pairs.append_pair("state", state);
            }
        }
        Ok(url)
    }

    /// Alias matching Swift `buildAuthorizationURL(redirectURI:state:)`.
    pub fn build_authorization_url(&self, redirect_uri: &str, state: &str) -> ServiceResult<Url> {
        self.build_auth_url(redirect_uri, state)
    }

    /// Exchange an authorization code for access + refresh tokens.
    pub async fn exchange_code(
        &self,
        code: &str,
        redirect_uri: &str,
    ) -> ServiceResult<OAuthTokenExchangeResponse> {
        let body = form_encode(&[
            ("client_id", Self::CLIENT_ID),
            ("client_secret", Self::CLIENT_SECRET),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
        ]);

        let resp = self
            .client
            .post(&self.token_url)
            .timeout(Duration::from_secs(Self::REQUEST_TIMEOUT_SECS))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(USER_AGENT, Self::USER_AGENT)
            .body(body)
            .send()
            .await
            .map_err(|e| ServiceError::Transient(format!("Transient OAuth error (network): {e}")))?;

        let status = resp.status();
        let data = resp
            .bytes()
            .await
            .map_err(|e| ServiceError::Transient(format!("Transient OAuth error (network): {e}")))?;

        decode_token_response(status, &data)
    }

    /// Refresh an access token using a refresh token.
    ///
    /// On `invalid_grant`, backs off 500ms and re-confirms once before failing.
    pub async fn refresh_token(
        &self,
        refresh_token: &str,
    ) -> ServiceResult<OAuthTokenExchangeResponse> {
        match self.perform_refresh_request(refresh_token).await {
            Ok(resp) => Ok(resp),
            Err(ServiceError::InvalidGrant(_)) => {
                // Backoff 500ms and re-confirm once before marking account disabled
                tokio::time::sleep(self.invalid_grant_retry_delay).await;
                self.perform_refresh_request(refresh_token).await
            }
            Err(err) => Err(err),
        }
    }

    /// Ensure token is fresh (refreshing when `<= 900s` to expiry).
    /// On transient errors, reuses the existing `access_token` if `> 30s` remain.
    pub async fn ensure_fresh_token(&self, token: &TokenData) -> ServiceResult<TokenData> {
        self.ensure_fresh_token_at(token, Utc::now().timestamp()).await
    }

    /// Deterministic version of [`Self::ensure_fresh_token`] accepting explicit Unix timestamp `now`.
    pub async fn ensure_fresh_token_at(
        &self,
        token: &TokenData,
        now: i64,
    ) -> ServiceResult<TokenData> {
        if !token.access_token.is_empty()
            && token.expiry_timestamp > now + Self::REFRESH_SKEW_SECONDS
        {
            return Ok(token.clone());
        }
        if token.refresh_token.trim().is_empty() {
            return Err(ServiceError::coded(
                "MISSING_REFRESH_TOKEN",
                "Google OAuth response did not include a refresh_token",
            ));
        }

        match self.refresh_token(&token.refresh_token).await {
            Ok(refreshed) => {
                let mut updated = token.clone();
                updated.access_token = refreshed.access_token;
                updated.expires_in = refreshed.expires_in;
                updated.expiry_timestamp = now + refreshed.expires_in;
                if let Some(rt) = refreshed.refresh_token.filter(|s| !s.is_empty()) {
                    updated.refresh_token = rt;
                }
                if let Some(idt) = refreshed.id_token.filter(|s| !s.is_empty()) {
                    updated.id_token = Some(idt);
                }
                if let Some(sc) = refreshed.scope.filter(|s| !s.is_empty()) {
                    updated.granted_scopes = Some(sc);
                }
                updated.oauth_client_key = Some(Self::CLIENT_KEY.to_string());
                Ok(updated)
            }
            Err(ServiceError::Transient(_)) => {
                if !token.access_token.is_empty()
                    && token.expiry_timestamp > now + Self::TRANSIENT_REUSE_MIN_REMAINING_SECONDS
                {
                    return Ok(token.clone());
                }
                Err(ServiceError::Transient(
                    "Refresh failed and access token expired".to_string(),
                ))
            }
            Err(err) => Err(err),
        }
    }

    /// Fetch authenticated Google user profile using a valid OAuth access token.
    pub async fn fetch_user_info(&self, access_token: &str) -> ServiceResult<GoogleUserInfo> {
        let resp = self
            .client
            .get(&self.user_info_url)
            .timeout(Duration::from_secs(Self::REQUEST_TIMEOUT_SECS))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .send()
            .await
            .map_err(|e| {
                ServiceError::Transient(format!("Transient userinfo error (network): {e}"))
            })?;

        let status = resp.status();
        let data = resp.bytes().await.map_err(|e| {
            ServiceError::Transient(format!("Transient userinfo error (network): {e}"))
        })?;

        if !status.is_success() {
            let preview_len = data.len().min(512);
            let body = String::from_utf8_lossy(&data[..preview_len]);
            return Err(ServiceError::Transient(format!(
                "Transient OAuth error ({}): {body}",
                status.as_u16()
            )));
        }

        let user_info: GoogleUserInfo = serde_json::from_slice(&data)?;
        Ok(user_info)
    }

    /// Build a complete `Account` from a `refresh_token` by refreshing and fetching UserInfo.
    pub async fn authenticate_from_refresh_token(
        &self,
        refresh_token: &str,
    ) -> ServiceResult<Account> {
        let now = Utc::now().timestamp();
        let exchanged = self.refresh_token(refresh_token).await?;
        let user_info = self.fetch_user_info(&exchanged.access_token).await?;

        let token = TokenData::new(
            exchanged.access_token,
            exchanged
                .refresh_token
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| refresh_token.to_string()),
            exchanged.expires_in,
            now + exchanged.expires_in,
            exchanged
                .token_type
                .unwrap_or_else(|| "Bearer".to_string()),
            exchanged.id_token,
            Some(user_info.email.clone()),
            user_info.id.clone(),
            None,
            false,
            Some(Self::CLIENT_KEY.to_string()),
            exchanged.scope,
        );

        let mut account = Account::new(user_info.email.clone());
        account.name = user_info.resolved_display_name();
        account.created_at = now;
        account.last_used = now;
        account.pending_oauth = false;
        account.token = token;
        Ok(account)
    }

    async fn perform_refresh_request(
        &self,
        refresh_token: &str,
    ) -> ServiceResult<OAuthTokenExchangeResponse> {
        let body = form_encode(&[
            ("client_id", Self::CLIENT_ID),
            ("client_secret", Self::CLIENT_SECRET),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ]);

        let resp = self
            .client
            .post(&self.token_url)
            .timeout(Duration::from_secs(Self::REQUEST_TIMEOUT_SECS))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(USER_AGENT, Self::USER_AGENT)
            .body(body)
            .send()
            .await
            .map_err(|e| ServiceError::Transient(format!("Transient OAuth error (network): {e}")))?;

        let status = resp.status();
        let data = resp
            .bytes()
            .await
            .map_err(|e| ServiceError::Transient(format!("Transient OAuth error (network): {e}")))?;

        decode_token_response(status, &data)
    }
}

fn decode_token_response(
    status: StatusCode,
    data: &[u8],
) -> ServiceResult<OAuthTokenExchangeResponse> {
    if status.is_success() {
        return Ok(serde_json::from_slice(data)?);
    }

    let preview_len = data.len().min(1024);
    let body_str = String::from_utf8_lossy(&data[..preview_len]).into_owned();

    if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(data) {
        if let Some(err_code) = map
            .get("error")
            .and_then(|v| v.as_str())
            .map(|s| s.to_lowercase())
        {
            let desc = map
                .get("error_description")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| body_str.clone());

            if err_code == "invalid_grant" {
                return Err(ServiceError::InvalidGrant(desc));
            }
            if matches!(
                err_code.as_str(),
                "invalid_client" | "invalid_token" | "access_denied"
            ) {
                return Err(ServiceError::PermanentOAuth {
                    code: err_code,
                    message: desc,
                });
            }
        }
    }

    let code = status.as_u16();
    if code == 408 || code == 429 || (500..=599).contains(&code) {
        return Err(ServiceError::Transient(format!(
            "Transient OAuth error ({code}): {body_str}"
        )));
    }

    Err(ServiceError::coded(
        "INVALID_OAUTH_RESPONSE",
        format!("Invalid OAuth response: HTTP {code}: {body_str}"),
    ))
}

fn form_encode(pairs: &[(&str, &str)]) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        ser.append_pair(k, v);
    }
    ser.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn types_are_send_sync_and_build_auth_url_contains_all_scopes() {
        assert_send_sync::<GoogleOAuthService>();
        assert_send_sync::<OAuthTokenExchangeResponse>();
        assert_send_sync::<GoogleUserInfo>();

        let svc = GoogleOAuthService::new();
        let url = svc
            .build_auth_url("http://localhost:5555/oauth-callback", "state-abc")
            .unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("accounts.google.com"));

        let params: std::collections::HashMap<String, String> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(params.get("client_id").map(String::as_str), Some(GoogleOAuthService::CLIENT_ID));
        assert_eq!(params.get("redirect_uri").map(String::as_str), Some("http://localhost:5555/oauth-callback"));
        assert_eq!(params.get("response_type").map(String::as_str), Some("code"));
        assert_eq!(params.get("access_type").map(String::as_str), Some("offline"));
        assert_eq!(params.get("prompt").map(String::as_str), Some("consent"));
        assert_eq!(params.get("include_granted_scopes").map(String::as_str), Some("true"));
        assert_eq!(params.get("state").map(String::as_str), Some("state-abc"));

        let scope_param = params.get("scope").unwrap();
        for scope in GoogleOAuthService::SCOPES {
            assert!(scope_param.contains(scope), "missing scope {scope}");
        }
        assert_eq!(GoogleOAuthService::SCOPES.len(), 7);
    }

    #[test]
    fn google_user_info_display_name_resolution() {
        let u1: GoogleUserInfo = serde_json::from_str(
            r#"{"id":"1","email":"a@b.com","given_name":"Ada","family_name":"Lovelace"}"#,
        )
        .unwrap();
        assert_eq!(u1.resolved_display_name().as_deref(), Some("Ada Lovelace"));

        let u2: GoogleUserInfo = serde_json::from_str(
            r#"{"email":"a@b.com","name":"  Custom Name  ","given_name":"Ada"}"#,
        )
        .unwrap();
        assert_eq!(u2.resolved_display_name().as_deref(), Some("Custom Name"));
    }

    async fn spawn_mock_http(
        responses: Vec<(&'static str, &'static str)>,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&hits);

        tokio::spawn(async move {
            for (status_line, body) in responses {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                hits_bg.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        (format!("http://{}", addr), hits)
    }

    #[tokio::test]
    async fn invalid_grant_retries_once_after_backoff() {
        let (base, hits) = spawn_mock_http(vec![
            (
                "400 Bad Request",
                r#"{"error":"invalid_grant","error_description":"Token expired"}"#,
            ),
            (
                "200 OK",
                r#"{"access_token":"ya29.recovered","expires_in":3600,"token_type":"Bearer"}"#,
            ),
        ])
        .await;

        let svc = GoogleOAuthService::with_endpoints(
            Client::new(),
            format!("{base}/token"),
            format!("{base}/userinfo"),
        )
        .with_invalid_grant_retry_delay(Duration::from_millis(50));

        let resp = svc.refresh_token("1//rt-test").await.unwrap();
        assert_eq!(resp.access_token, "ya29.recovered");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn ensure_fresh_token_reuses_token_on_transient_error_when_gt_30s_left() {
        let (base, _) = spawn_mock_http(vec![
            ("503 Service Unavailable", r#"{"error":"backend_error"}"#),
            ("503 Service Unavailable", r#"{"error":"backend_error"}"#),
        ])
        .await;

        let svc = GoogleOAuthService::with_endpoints(
            Client::new(),
            format!("{base}/token"),
            format!("{base}/userinfo"),
        );

        let now = 1_700_000_000i64;
        // 120s left (<= 900s skew, so refresh attempted, but > 30s so fallback reuses existing token)
        let mut tok = TokenData::default();
        tok.access_token = "ya29.still_ok".to_string();
        tok.refresh_token = "1//rt".to_string();
        tok.expiry_timestamp = now + 120;

        let res = svc.ensure_fresh_token_at(&tok, now).await.unwrap();
        assert_eq!(res.access_token, "ya29.still_ok");

        // 10s left (<= 30s -> must fail)
        tok.expiry_timestamp = now + 10;
        let err = svc.ensure_fresh_token_at(&tok, now).await.unwrap_err();
        assert!(matches!(err, ServiceError::Transient(_)));
    }
}
