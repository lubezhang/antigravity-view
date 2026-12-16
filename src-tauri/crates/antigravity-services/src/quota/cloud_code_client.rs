//! Cloud Code HTTP API client (`loadCodeAssist`, `onboardUser` 500ms polling,
//! `fetchAvailableModels`, `retrieveUserQuotaSummary`).
//!
//! Matches `Sources/AntigravityServices/Quota/CloudCodeHttpClient.swift`.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use antigravity_core::domain::{AutoSwitchEngine, TierNormalizer};
use antigravity_core::models::{
    Account, CreditInfo, ModelGroupSettings, ModelQuota, QuotaData, QuotaErrorInfo,
    QuotaSummaryGroup, QuotaSummaryWindow, TokenData,
};
use antigravity_core::paths::expand_tilde;
use chrono::Utc;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use url::{Host, Url};

use crate::error::{ServiceError, ServiceResult};

/// Parsed response from `/v1internal:loadCodeAssist`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadCodeAssistResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier_id: Option<String>,
    #[serde(default)]
    pub is_gcp_tos: bool,
    #[serde(default)]
    pub credits: Vec<CreditInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onboard_tier_candidate: Option<String>,
}

/// Output of `CloudCodeHttpClient::fetch_quota`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudCodeQuotaFetchResult {
    pub quota: QuotaData,
    pub updated_project_id: Option<String>,
    pub updated_is_gcp_tos: bool,
    pub quota_error: Option<QuotaErrorInfo>,
}

/// Cloud Code HTTP API client with Prod/Daily/Sandbox URL resolution, daily<->prod fallback,
/// proxy env support, and 4-step quota fetch pipeline.
#[derive(Debug, Clone)]
pub struct CloudCodeHttpClient {
    base_url_override: Option<String>,
    configured_ide_path: Option<String>,
    retry_delay: Duration,
    onboard_poll_delay: Duration,
}

impl Default for CloudCodeHttpClient {
    fn default() -> Self {
        Self::new()
    }
}

impl CloudCodeHttpClient {
    pub const PROD_BASE_URL: &'static str = "https://cloudcode-pa.googleapis.com";
    pub const DAILY_BASE_URL: &'static str = "https://daily-cloudcode-pa.googleapis.com";
    pub const SANDBOX_BASE_URL: &'static str = "https://autopush-cloudcode-pa.sandbox.googleapis.com";
    pub const DEFAULT_CL: &'static str = "1003475615";

    pub fn new() -> Self {
        Self {
            base_url_override: None,
            configured_ide_path: None,
            retry_delay: Duration::from_secs(1),
            onboard_poll_delay: Duration::from_millis(500),
        }
    }

    pub fn with_configured_ide_path(mut self, path: Option<String>) -> Self {
        self.configured_ide_path = path;
        self
    }

    /// Override base URL (primarily for deterministic integration tests without mutating env).
    pub fn with_base_url_override(mut self, base_url: impl Into<String>) -> Self {
        let trimmed = base_url.into().trim().trim_end_matches('/').to_string();
        self.base_url_override = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    pub fn with_delays(mut self, retry_delay: Duration, onboard_poll_delay: Duration) -> Self {
        self.retry_delay = retry_delay;
        self.onboard_poll_delay = onboard_poll_delay;
        self
    }

    pub fn resolve_base_url(is_gcp_tos: bool, project_id: Option<&str>) -> String {
        let env: HashMap<String, String> = std::env::vars().collect();
        Self::resolve_base_url_with_env(is_gcp_tos, project_id, &env)
    }

    pub fn resolve_base_url_with_env(
        is_gcp_tos: bool,
        project_id: Option<&str>,
        env: &HashMap<String, String>,
    ) -> String {
        if let Some(ov) = env
            .get("ANTIGRAVITY_CLOUD_CODE_URL_OVERRIDE")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            return ov.trim_end_matches('/').to_string();
        }
        if is_gcp_tos && TokenData::sanitize_project_id(project_id).is_some() {
            return Self::PROD_BASE_URL.to_string();
        }
        let is_internal = env
            .get("ANTIGRAVITY_IS_GOOGLE_INTERNAL")
            .map(|s| s.to_ascii_lowercase())
            .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes"));
        let is_insider_or_dev = env
            .get("ANTIGRAVITY_APP_QUALITY")
            .map(|s| s.to_ascii_lowercase())
            .is_some_and(|v| matches!(v.as_str(), "insider" | "dev"));
        if is_internal && is_insider_or_dev {
            return Self::SANDBOX_BASE_URL.to_string();
        }
        Self::DAILY_BASE_URL.to_string()
    }

    pub fn fallback_base_url(primary_base_url: &str) -> Option<&'static str> {
        let env: HashMap<String, String> = std::env::vars().collect();
        Self::fallback_base_url_with_env(primary_base_url, &env)
    }

    pub fn fallback_base_url_with_env(
        primary_base_url: &str,
        env: &HashMap<String, String>,
    ) -> Option<&'static str> {
        if env
            .get("ANTIGRAVITY_CLOUD_CODE_URL_OVERRIDE")
            .map(|s| s.trim())
            .is_some_and(|s| !s.is_empty())
        {
            return None;
        }
        if primary_base_url == Self::DAILY_BASE_URL {
            return Some(Self::PROD_BASE_URL);
        }
        if primary_base_url == Self::PROD_BASE_URL {
            return Some(Self::DAILY_BASE_URL);
        }
        None
    }

    pub fn macos_arch() -> &'static str {
        #[cfg(target_arch = "aarch64")]
        {
            "arm64"
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            "amd64"
        }
    }

    pub fn macos_platform_enum() -> &'static str {
        #[cfg(target_arch = "aarch64")]
        {
            "DARWIN_ARM64"
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            "DARWIN_AMD64"
        }
    }

    /// Resolve effective Antigravity Desktop version (at least `2.25.0`) without depending on `crate::client`.
    pub fn effective_ide_version(configured_ide_path: Option<&str>) -> String {
        let min_ver = (2u32, 25u32, 0u32);
        if let Some(detected) = detect_desktop_semver(configured_ide_path) {
            if detected > min_ver {
                return format!("{}.{}.{}", detected.0, detected.1, detected.2);
            }
        }
        format!("{}.{}.{}", min_ver.0, min_ver.1, min_ver.2)
    }

    pub fn load_code_assist_user_agent(ide_version: &str) -> String {
        format!(
            "antigravity/{ide_version} darwin/{} google-api-nodejs-client/10.3.0",
            Self::macos_arch()
        )
    }

    pub fn cloud_code_user_agent(ide_version: &str) -> String {
        format!(
            "antigravity/{ide_version} (aidev_client; os_type=darwin; arch={}; cl={})",
            Self::macos_arch(),
            Self::DEFAULT_CL
        )
    }

    pub fn build_metadata(ide_version: &str, project_id: Option<&str>) -> Value {
        let mut meta = Map::new();
        meta.insert("ideName".to_string(), json!("antigravity"));
        meta.insert("ideType".to_string(), json!("ANTIGRAVITY"));
        meta.insert("ideVersion".to_string(), json!(ide_version));
        meta.insert("pluginVersion".to_string(), json!("1.0.0"));
        meta.insert("platform".to_string(), json!(Self::macos_platform_enum()));
        meta.insert("updateChannel".to_string(), json!("stable"));
        meta.insert("pluginType".to_string(), json!("GEMINI"));
        if let Some(pid) = TokenData::sanitize_project_id(project_id) {
            meta.insert("duetProject".to_string(), json!(pid));
        }
        Value::Object(meta)
    }

    /// Build a `reqwest::Client` respecting `NO_PROXY=*` and `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`.
    pub fn build_http_client(
        proxy_env: &HashMap<String, String>,
        timeout: Duration,
    ) -> Client {
        let mut builder = Client::builder().timeout(timeout);
        if !proxy_env.is_empty() {
            let no_proxy = proxy_env
                .get("NO_PROXY")
                .or_else(|| proxy_env.get("no_proxy"))
                .map(|s| s.trim())
                .unwrap_or("");
            if no_proxy == "*" {
                builder = builder.no_proxy();
            } else {
                let raw_proxy = proxy_env
                    .get("HTTPS_PROXY")
                    .or_else(|| proxy_env.get("https_proxy"))
                    .or_else(|| proxy_env.get("HTTP_PROXY"))
                    .or_else(|| proxy_env.get("http_proxy"))
                    .or_else(|| proxy_env.get("ALL_PROXY"))
                    .or_else(|| proxy_env.get("all_proxy"))
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty());
                if let Some(raw) = raw_proxy {
                    let normalized = if raw.contains("://") {
                        raw.to_string()
                    } else {
                        format!("http://{raw}")
                    };
                    if let Ok(proxy) = reqwest::Proxy::all(&normalized) {
                        builder = builder.proxy(proxy);
                    }
                }
            }
        }
        builder.build().unwrap_or_else(|_| Client::new())
    }

    /// Call `/v1internal:loadCodeAssist` with automatic daily<->prod fallback on missing tier or request failure.
    pub async fn load_code_assist(
        &self,
        access_token: &str,
        project_id: Option<&str>,
        is_gcp_tos: bool,
        timeout: Duration,
        proxy_env: &HashMap<String, String>,
    ) -> ServiceResult<LoadCodeAssistResult> {
        let client = Self::build_http_client(proxy_env, timeout);
        self.load_code_assist_with_client(
            &client,
            access_token,
            project_id,
            is_gcp_tos,
            timeout,
        )
        .await
    }

    async fn load_code_assist_with_client(
        &self,
        client: &Client,
        access_token: &str,
        project_id: Option<&str>,
        is_gcp_tos: bool,
        timeout: Duration,
    ) -> ServiceResult<LoadCodeAssistResult> {
        let primary_base_url = self.resolve_effective_base_url(is_gcp_tos, project_id);
        let fallback_url = self.resolve_effective_fallback_url(&primary_base_url);

        match self
            .perform_load_code_assist(
                client,
                &primary_base_url,
                access_token,
                project_id,
                is_gcp_tos,
                timeout,
            )
            .await
        {
            Ok(primary_result) => {
                if !TierNormalizer::is_valid_tier_string(primary_result.subscription_tier.as_deref()) {
                    if let Some(alt_base) = fallback_url {
                        let alt_proj = primary_result.project_id.as_deref().or(project_id);
                        if let Ok(alt_result) = self
                            .perform_load_code_assist(
                                client,
                                alt_base,
                                access_token,
                                alt_proj,
                                primary_result.is_gcp_tos,
                                timeout,
                            )
                            .await
                        {
                            if TierNormalizer::is_valid_tier_string(
                                alt_result.subscription_tier.as_deref(),
                            ) {
                                return Ok(alt_result);
                            }
                        }
                    }
                }
                Ok(primary_result)
            }
            Err(err) => {
                if let Some(alt_base) = fallback_url {
                    return self
                        .perform_load_code_assist(
                            client,
                            alt_base,
                            access_token,
                            project_id,
                            is_gcp_tos,
                            timeout,
                        )
                        .await;
                }
                Err(err)
            }
        }
    }

    async fn perform_load_code_assist(
        &self,
        client: &Client,
        base_url: &str,
        access_token: &str,
        project_id: Option<&str>,
        is_gcp_tos: bool,
        timeout: Duration,
    ) -> ServiceResult<LoadCodeAssistResult> {
        let ide_ver = Self::effective_ide_version(self.configured_ide_path.as_deref());
        let mut body = Map::new();
        body.insert(
            "metadata".to_string(),
            Self::build_metadata(&ide_ver, project_id),
        );
        body.insert("mode".to_string(), json!("FULL_ELIGIBILITY_CHECK"));
        if let Some(pid) = TokenData::sanitize_project_id(project_id) {
            body.insert("cloudaicompanionProject".to_string(), json!(pid));
        }

        let node_ver = std::env::var("AG_LOAD_CODE_ASSIST_NODE_VERSION")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "22.21.1".to_string());

        let url = format!("{base_url}/v1internal:loadCodeAssist");
        let resp = client
            .post(&url)
            .timeout(timeout)
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, Self::load_code_assist_user_agent(&ide_ver))
            .header("x-goog-api-client", format!("gl-node/{node_ver}"))
            .header(ACCEPT, "*/*")
            .json(&Value::Object(body))
            .send()
            .await
            .map_err(|e| ServiceError::Transient(format!("loadCodeAssist network error: {e}")))?;

        let status = resp.status().as_u16();
        let data = resp
            .bytes()
            .await
            .map_err(|e| ServiceError::Transient(format!("loadCodeAssist read error: {e}")))?;

        if !(200..300).contains(&status) {
            let info = Self::parse_google_api_error_info(status, &data, None);
            return Err(ServiceError::coded(
                format!("HTTP_{status}"),
                info.message,
            ));
        }

        Ok(Self::parse_load_code_assist_response(
            &data,
            project_id,
            is_gcp_tos,
        ))
    }

    pub fn parse_load_code_assist_response(
        data: &[u8],
        fallback_project_id: Option<&str>,
        fallback_is_gcp_tos: bool,
    ) -> LoadCodeAssistResult {
        let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(data) else {
            return LoadCodeAssistResult {
                project_id: TokenData::sanitize_project_id(fallback_project_id),
                subscription_tier: None,
                tier_id: None,
                is_gcp_tos: fallback_is_gcp_tos,
                credits: Vec::new(),
                onboard_tier_candidate: None,
            };
        };

        let extracted_project = extract_project_id(obj.get("cloudaicompanionProject"))
            .or_else(|| TokenData::sanitize_project_id(fallback_project_id));
        let paid_tier = obj.get("paidTier").and_then(Value::as_object);
        let current_tier = obj.get("currentTier").and_then(Value::as_object);
        let allowed_tiers: Vec<&Map<String, Value>> = obj
            .get("allowedTiers")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_object).collect())
            .unwrap_or_default();

        let sub_tier = pick_valid_tier(paid_tier).or_else(|| pick_valid_tier(current_tier));
        let tier_id = paid_tier
            .and_then(|d| non_empty_string(d.get("id")))
            .or_else(|| current_tier.and_then(|d| non_empty_string(d.get("id"))));

        let mut resolved_gcp_tos = false;
        if let Some(u) = current_tier
            .and_then(|d| d.get("usesGcpTos"))
            .and_then(Value::as_bool)
        {
            resolved_gcp_tos = u;
        } else if let Some(cid) = current_tier
            .and_then(|d| d.get("id"))
            .and_then(Value::as_str)
        {
            if let Some(u) = allowed_tiers
                .iter()
                .find(|t| t.get("id").and_then(Value::as_str) == Some(cid))
                .and_then(|t| t.get("usesGcpTos"))
                .and_then(Value::as_bool)
            {
                resolved_gcp_tos = u;
            }
        }
        if extracted_project.is_none() {
            resolved_gcp_tos = false;
        }

        let mut credits = Vec::new();
        if let Some(avail) = paid_tier
            .and_then(|d| d.get("availableCredits"))
            .and_then(Value::as_array)
        {
            for c in avail {
                if let Some(cobj) = c.as_object() {
                    let ct = cobj
                        .get("creditType")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let ca = cobj
                        .get("creditAmount")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !ct.is_empty() && !ca.is_empty() {
                        credits.push(CreditInfo {
                            credit_type: ct.to_string(),
                            credit_amount: Some(ca.to_string()),
                            minimum_credit_amount_for_usage: cobj
                                .get("minimumCreditAmountForUsage")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        });
                    }
                }
            }
        }

        let onboard_tier = allowed_tiers
            .iter()
            .find(|t| t.get("isDefault").and_then(Value::as_bool) == Some(true))
            .and_then(|t| non_empty_string(t.get("id")))
            .or_else(|| {
                allowed_tiers
                    .iter()
                    .find_map(|t| non_empty_string(t.get("id")))
            })
            .unwrap_or_else(|| "LEGACY".to_string());

        LoadCodeAssistResult {
            project_id: extracted_project,
            subscription_tier: sub_tier,
            tier_id,
            is_gcp_tos: resolved_gcp_tos,
            credits,
            onboard_tier_candidate: Some(onboard_tier),
        }
    }

    /// Trigger `/v1internal:onboardUser` and poll the returned long-running operation up to 20 × 500ms.
    pub async fn onboard_user_if_needed(
        &self,
        client: &Client,
        access_token: &str,
        tier_id: &str,
        project_id: Option<&str>,
        is_gcp_tos: bool,
    ) -> Option<String> {
        let base_url = self.resolve_effective_base_url(is_gcp_tos, project_id);
        let ide_ver = Self::effective_ide_version(self.configured_ide_path.as_deref());
        let mut body = Map::new();
        body.insert("tierId".to_string(), json!(tier_id));
        body.insert(
            "metadata".to_string(),
            Self::build_metadata(&ide_ver, project_id),
        );
        if let Some(pid) = TokenData::sanitize_project_id(project_id) {
            body.insert("cloudaicompanionProject".to_string(), json!(pid));
        }

        let ua = Self::load_code_assist_user_agent(&ide_ver);
        let resp = client
            .post(format!("{base_url}/v1internal:onboardUser"))
            .timeout(Duration::from_secs(15))
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, &ua)
            .json(&Value::Object(body))
            .send()
            .await
            .ok()?;

        if !resp.status().is_success() {
            return None;
        }
        let mut op_obj = resp.json::<Value>().await.ok()?;

        for _ in 0..20 {
            if op_obj.get("done").and_then(Value::as_bool) == Some(true) {
                return op_obj
                    .get("response")
                    .and_then(|r| extract_project_id(r.get("cloudaicompanionProject")));
            }
            let op_name = op_obj
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())?
                .to_string();
            tokio::time::sleep(self.onboard_poll_delay).await;
            let poll_resp = client
                .get(format!("{base_url}/v1internal/{op_name}"))
                .timeout(Duration::from_secs(10))
                .header(AUTHORIZATION, format!("Bearer {access_token}"))
                .header(USER_AGENT, &ua)
                .send()
                .await
                .ok()?;
            if !poll_resp.status().is_success() {
                break;
            }
            op_obj = poll_resp.json::<Value>().await.ok()?;
        }

        None
    }

    /// Full 4-step Cloud Code HTTP quota fetch:
    /// `loadCodeAssist` -> `onboardUser` (20x500ms poll) -> `fetchAvailableModels` (3 retries + 403 handling) -> `retrieveUserQuotaSummary` (with stale fallback).
    pub async fn fetch_quota(
        &self,
        account: &Account,
        proxy_env: &HashMap<String, String>,
    ) -> ServiceResult<CloudCodeQuotaFetchResult> {
        let client = Self::build_http_client(proxy_env, Duration::from_secs(15));
        let now_sec = Utc::now().timestamp();
        let mut project_id = TokenData::sanitize_project_id(account.token.project_id.as_deref());
        let mut is_gcp_tos = account.token.is_gcp_tos;
        let mut sub_tier = account
            .quota
            .as_ref()
            .and_then(|q| q.subscription_tier.clone());
        let mut tier_id = account.quota.as_ref().and_then(|q| q.tier_id.clone());
        let mut credits = account
            .quota
            .as_ref()
            .map(|q| q.credits.clone())
            .unwrap_or_default();

        // Step 1: loadCodeAssist (+ optional onboardUser)
        if let Ok(assist) = self
            .load_code_assist_with_client(
                &client,
                &account.token.access_token,
                project_id.as_deref(),
                is_gcp_tos,
                Duration::from_secs(15),
            )
            .await
        {
            if let Some(p) = assist.project_id {
                project_id = Some(p);
            }
            is_gcp_tos = assist.is_gcp_tos;
            if TierNormalizer::is_valid_tier_string(assist.subscription_tier.as_deref()) {
                sub_tier = assist.subscription_tier;
                tier_id = assist.tier_id;
            } else if let Some(tid) = assist.tier_id.filter(|s| !s.is_empty()) {
                tier_id = Some(tid);
            }
            if !assist.credits.is_empty() {
                credits = assist.credits;
            }

            if project_id.is_none() {
                if let Some(cand_tier) = assist.onboard_tier_candidate.as_deref() {
                    if let Some(onboarded) = self
                        .onboard_user_if_needed(
                            &client,
                            &account.token.access_token,
                            cand_tier,
                            None,
                            is_gcp_tos,
                        )
                        .await
                    {
                        project_id = Some(onboarded);
                    }
                }
            }
        }

        let base_url = self.resolve_effective_base_url(is_gcp_tos, project_id.as_deref());
        let ide_ver = Self::effective_ide_version(self.configured_ide_path.as_deref());
        let ua = Self::cloud_code_user_agent(&ide_ver);
        let req_payload = match project_id.as_deref() {
            Some(pid) => json!({ "project": pid }),
            None => json!({}),
        };

        // Step 2: fetchAvailableModels (up to 3 retries, 1s delay)
        let mut models: Vec<ModelQuota> = Vec::new();
        let mut forbidden_error: Option<QuotaErrorInfo> = None;
        let mut models_succeeded = false;

        for attempt in 1..=3 {
            let send_res = client
                .post(format!("{base_url}/v1internal:fetchAvailableModels"))
                .timeout(Duration::from_secs(15))
                .header(AUTHORIZATION, format!("Bearer {}", account.token.access_token))
                .header(CONTENT_TYPE, "application/json")
                .header(USER_AGENT, &ua)
                .json(&req_payload)
                .send()
                .await;

            match send_res {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let data = match resp.bytes().await {
                        Ok(b) => b,
                        Err(e) => {
                            if attempt < 3 {
                                tokio::time::sleep(self.retry_delay).await;
                                continue;
                            }
                            return Err(ServiceError::Transient(format!(
                                "fetchAvailableModels read error: {e}"
                            )));
                        }
                    };

                    if (200..300).contains(&status) {
                        models = Self::parse_available_models(&data);
                        models_succeeded = true;
                        break;
                    } else if status == 403 {
                        let q_err = Self::parse_google_api_error_info(
                            status,
                            &data,
                            Some(account.email.as_str()),
                        );
                        if AutoSwitchEngine::is_explicit_quota_denial(&q_err) {
                            let q = QuotaData {
                                models: Vec::new(),
                                quota_summary_groups: None,
                                credits,
                                subscription_tier: sub_tier,
                                tier_id,
                                is_gcp_tos,
                                project_id: project_id.clone(),
                                is_forbidden: true,
                                queried_with_agy: Some(false),
                                quota_data_stale: false,
                                quota_summary_stale: false,
                                quota_summary_updated_at: None,
                                last_updated: now_sec,
                            };
                            return Ok(CloudCodeQuotaFetchResult {
                                quota: q,
                                updated_project_id: project_id,
                                updated_is_gcp_tos: is_gcp_tos,
                                quota_error: Some(q_err),
                            });
                        }
                        forbidden_error = Some(q_err);
                        break;
                    } else if attempt < 3 && (status == 429 || status >= 500) {
                        tokio::time::sleep(self.retry_delay).await;
                    } else {
                        let info = Self::parse_google_api_error_info(
                            status,
                            &data,
                            Some(account.email.as_str()),
                        );
                        return Err(ServiceError::coded(
                            format!("HTTP_{status}"),
                            info.message,
                        ));
                    }
                }
                Err(e) => {
                    if attempt < 3 {
                        tokio::time::sleep(self.retry_delay).await;
                    } else {
                        return Err(ServiceError::Transient(format!(
                            "fetchAvailableModels network error: {e}"
                        )));
                    }
                }
            }
        }

        // Step 3: retrieveUserQuotaSummary (with stale fallback)
        let mut summary_groups: Option<Vec<QuotaSummaryGroup>> = None;
        let mut summary_stale = false;
        let mut summary_updated_at = account
            .quota
            .as_ref()
            .and_then(|q| q.quota_summary_updated_at);

        let sum_res = client
            .post(format!("{base_url}/v1internal:retrieveUserQuotaSummary"))
            .timeout(Duration::from_secs(15))
            .header(AUTHORIZATION, format!("Bearer {}", account.token.access_token))
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, &ua)
            .json(&req_payload)
            .send()
            .await;

        let mut parsed_summary_ok = false;
        if let Ok(s_resp) = sum_res {
            if s_resp.status().is_success() {
                if let Ok(s_data) = s_resp.bytes().await {
                    if let Some((groups, bucket_models)) = Self::parse_quota_summary_json(&s_data) {
                        summary_groups = Some(groups);
                        for bm in bucket_models {
                            if !models.iter().any(|m| m.name == bm.name) {
                                models.push(bm);
                            }
                        }
                        summary_updated_at = Some(now_sec);
                        summary_stale = false;
                        parsed_summary_ok = true;
                    }
                }
            }
        }

        if !parsed_summary_ok {
            if let Some(old) = account.quota.as_ref() {
                if !old.is_forbidden
                    && old.project_id == project_id
                    && old.is_gcp_tos == is_gcp_tos
                {
                    if let Some(old_groups) = old.quota_summary_groups.clone() {
                        summary_groups = Some(old_groups);
                        summary_stale = true;
                    }
                }
            }
        }

        if !models_succeeded && summary_groups.is_none() {
            if let Some(err) = forbidden_error {
                let q = QuotaData {
                    models: Vec::new(),
                    quota_summary_groups: None,
                    credits,
                    subscription_tier: sub_tier,
                    tier_id,
                    is_gcp_tos,
                    project_id: project_id.clone(),
                    is_forbidden: true,
                    queried_with_agy: Some(false),
                    quota_data_stale: false,
                    quota_summary_stale: false,
                    quota_summary_updated_at: None,
                    last_updated: now_sec,
                };
                return Ok(CloudCodeQuotaFetchResult {
                    quota: q,
                    updated_project_id: project_id,
                    updated_is_gcp_tos: is_gcp_tos,
                    quota_error: Some(err),
                });
            }
        }

        let quota = QuotaData {
            models,
            quota_summary_groups: summary_groups,
            credits,
            subscription_tier: sub_tier,
            tier_id,
            is_gcp_tos,
            project_id: project_id.clone(),
            is_forbidden: false,
            queried_with_agy: Some(false),
            quota_data_stale: false,
            quota_summary_stale: summary_stale,
            quota_summary_updated_at: summary_updated_at,
            last_updated: now_sec,
        };

        Ok(CloudCodeQuotaFetchResult {
            quota,
            updated_project_id: project_id,
            updated_is_gcp_tos: is_gcp_tos,
            quota_error: None,
        })
    }

    /// Parse `retrieveUserQuotaSummary` or `agy usage --json` normalized summary into
    /// `QuotaSummaryGroup` + bucket `ModelQuota` entries.
    pub fn parse_quota_summary_json(
        data: &[u8],
    ) -> Option<(Vec<QuotaSummaryGroup>, Vec<ModelQuota>)> {
        let root: Value = serde_json::from_slice(data).ok()?;
        let raw_groups = root.get("groups")?.as_array()?;

        let mut groups: Vec<QuotaSummaryGroup> = Vec::new();
        let mut bucket_models: Vec<ModelQuota> = Vec::new();

        for g in raw_groups {
            let Some(g_obj) = g.as_object() else {
                continue;
            };
            let display_name = g_obj
                .get("displayName")
                .or_else(|| g_obj.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let desc = g_obj
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("");
            let Some(raw_buckets) = g_obj.get("buckets").and_then(Value::as_array) else {
                continue;
            };

            let mut windows: Vec<QuotaSummaryWindow> = Vec::new();
            for b in raw_buckets {
                let Some(b_obj) = b.as_object() else {
                    continue;
                };
                if b_obj.get("disabled").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let raw_id = b_obj
                    .get("bucketId")
                    .or_else(|| b_obj.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if raw_id.is_empty() || ModelGroupSettings::is_retired_model(raw_id) {
                    continue;
                }
                let Some(frac) = b_obj
                    .get("remainingFraction")
                    .or_else(|| b_obj.get("remaining_fraction"))
                    .and_then(Value::as_f64)
                else {
                    continue;
                };
                if !frac.is_finite() || !(0.0..=1.0).contains(&frac) {
                    continue;
                }

                let period = b_obj
                    .get("window")
                    .and_then(Value::as_str)
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_else(|| infer_period(raw_id));
                let reset_time = b_obj
                    .get("resetTime")
                    .or_else(|| b_obj.get("reset_time"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let pct = (frac * 100.0) as i32;
                let canon_id = canonical_summary_window_id(raw_id, &period);
                if ModelGroupSettings::is_retired_model(&canon_id) {
                    continue;
                }

                let exhausted = frac == 0.0;
                windows.push(QuotaSummaryWindow::new(
                    canon_id.clone(),
                    period,
                    pct,
                    reset_time.clone(),
                    Some(exhausted),
                ));
                let bucket_display = b_obj
                    .get("displayName")
                    .or_else(|| b_obj.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| canon_id.clone());
                bucket_models.push(ModelQuota::new(
                    canon_id,
                    Some(bucket_display),
                    pct,
                    reset_time,
                    Some(exhausted),
                ));
            }

            if windows.is_empty() {
                continue;
            }
            let group_id = windows
                .iter()
                .map(|w| window_group_key(&w.id))
                .min()
                .unwrap_or_else(|| display_name.to_ascii_lowercase());
            if ModelGroupSettings::is_retired_model(&group_id) {
                continue;
            }

            let listed_models = extract_models_from_description(desc);
            groups.push(QuotaSummaryGroup {
                id: group_id.clone(),
                name: if display_name.is_empty() {
                    group_id
                } else {
                    display_name
                },
                models: listed_models,
                windows,
            });
        }

        if groups.is_empty() {
            None
        } else {
            Some((groups, bucket_models))
        }
    }

    /// Enrich `*.google.com` validation URLs with `authuser`, `login_hint`, and `Email` query parameters,
    /// matching Swift `URLComponents` query formatting (preserving `@` in email addresses).
    pub fn format_google_validation_url(raw_url: &str, email: Option<&str>) -> String {
        let trimmed_url = raw_url.trim();
        let Some(clean_email) = email.map(str::trim).filter(|s| !s.is_empty()) else {
            return raw_url.to_string();
        };
        let Ok(mut parsed) = Url::parse(trimmed_url) else {
            return raw_url.to_string();
        };
        let host = match parsed.host() {
            Some(Host::Domain(d)) => d.to_ascii_lowercase(),
            _ => return raw_url.to_string(),
        };
        if host != "google.com" && !host.ends_with(".google.com") {
            return raw_url.to_string();
        }

        let mut items: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();

        if let Some((_, existing_val)) = items
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case("authuser"))
        {
            if existing_val.is_empty() || existing_val.chars().all(|c| c.is_ascii_digit()) {
                *existing_val = clean_email.to_string();
            }
        } else {
            items.push(("authuser".to_string(), clean_email.to_string()));
        }

        if !items
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("login_hint"))
        {
            items.push(("login_hint".to_string(), clean_email.to_string()));
        }
        if !items.iter().any(|(k, _)| k == "Email") {
            items.push(("Email".to_string(), clean_email.to_string()));
        }

        let encoded_query = items
            .iter()
            .map(|(k, v)| format!("{}={}", encode_query_component(k), encode_query_component(v)))
            .collect::<Vec<_>>()
            .join("&");
        parsed.set_query(Some(&encoded_query));
        parsed.to_string()
    }

    // MARK: - Internal helpers

    fn resolve_effective_base_url(&self, is_gcp_tos: bool, project_id: Option<&str>) -> String {
        if let Some(ov) = &self.base_url_override {
            return ov.clone();
        }
        Self::resolve_base_url(is_gcp_tos, project_id)
    }

    fn resolve_effective_fallback_url(&self, primary: &str) -> Option<&'static str> {
        if self.base_url_override.is_some() {
            return None;
        }
        Self::fallback_base_url(primary)
    }

    fn parse_available_models(data: &[u8]) -> Vec<ModelQuota> {
        let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(data) else {
            return Vec::new();
        };
        let Some(Value::Object(models_map)) = obj.get("models") else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for (model_id, info) in models_map {
            let lower = model_id.to_ascii_lowercase();
            if !(lower.contains("gemini") || lower.contains("claude"))
                || ModelGroupSettings::is_retired_model(model_id)
            {
                continue;
            }
            let Some(qi) = info.get("quotaInfo").and_then(Value::as_object) else {
                continue;
            };
            let Some(frac) = qi.get("remainingFraction").and_then(Value::as_f64) else {
                continue;
            };
            let pct = (frac.clamp(0.0, 1.0) * 100.0) as i32;
            let reset = qi
                .get("resetTime")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let display_name = info
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::to_string);
            out.push(ModelQuota::new(
                model_id.clone(),
                display_name,
                pct,
                reset,
                Some(frac == 0.0),
            ));
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn parse_google_api_error_info(
        status: u16,
        data: &[u8],
        email: Option<&str>,
    ) -> QuotaErrorInfo {
        let preview_len = data.len().min(1200);
        let raw = String::from_utf8_lossy(&data[..preview_len]);
        let mut message = format!("HTTP {status}: {raw}");
        let mut reason: Option<String> = None;
        let mut validation_url: Option<String> = None;
        let mut appeal_url: Option<String> = None;

        if let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(data) {
            if let Some(err) = obj.get("error").and_then(Value::as_object) {
                if let Some(m) = err.get("message").and_then(Value::as_str) {
                    if !m.is_empty() {
                        message = m.to_string();
                    }
                }
                if let Some(details) = err.get("details").and_then(Value::as_array) {
                    for d in details {
                        if let Some(d_obj) = d.as_object() {
                            if reason.is_none() {
                                if let Some(r) = d_obj
                                    .get("reason")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                {
                                    reason = Some(r.to_string());
                                }
                            }
                            if let Some(meta) = d_obj.get("metadata").and_then(Value::as_object) {
                                if validation_url.is_none() {
                                    if let Some(v) = meta
                                        .get("validation_url")
                                        .and_then(Value::as_str)
                                        .filter(|s| !s.is_empty())
                                    {
                                        validation_url =
                                            Some(Self::format_google_validation_url(v, email));
                                    }
                                }
                                if appeal_url.is_none() {
                                    if let Some(a) = meta
                                        .get("appeal_url")
                                        .and_then(Value::as_str)
                                        .filter(|s| !s.is_empty())
                                    {
                                        appeal_url = Some(a.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        QuotaErrorInfo {
            code: Some(status as i32),
            message,
            reason,
            validation_url,
            appeal_url,
            trajectory_id: None,
            timestamp: Utc::now().timestamp(),
        }
    }
}

fn extract_project_id(val: Option<&Value>) -> Option<String> {
    let v = val?;
    if let Some(s) = v.as_str() {
        return TokenData::sanitize_project_id(Some(s));
    }
    if let Some(obj) = v.as_object() {
        if let Some(id) = obj.get("id").and_then(Value::as_str) {
            return TokenData::sanitize_project_id(Some(id));
        }
    }
    None
}

fn non_empty_string(val: Option<&Value>) -> Option<String> {
    let s = val?.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn pick_valid_tier(tier_obj: Option<&Map<String, Value>>) -> Option<String> {
    let d = tier_obj?;
    let candidate_keys = ["id", "clientExperienceTag", "name", "description"];
    for key in candidate_keys {
        if let Some(v) = non_empty_string(d.get(key)) {
            if TierNormalizer::is_valid_tier_string(Some(&v))
                && TierNormalizer::normalize(Some(&v)).tier_class
                    != antigravity_core::domain::TierClass::Unknown
            {
                return Some(v);
            }
        }
    }
    for key in candidate_keys {
        if let Some(v) = non_empty_string(d.get(key)) {
            if TierNormalizer::is_valid_tier_string(Some(&v)) {
                return Some(v);
            }
        }
    }
    None
}

fn infer_period(raw_id: &str) -> String {
    let l = raw_id.to_ascii_lowercase();
    if l.contains("5h") {
        "5h".to_string()
    } else if l.contains("week") {
        "weekly".to_string()
    } else {
        "other".to_string()
    }
}

fn canonical_summary_window_id(raw_id: &str, period: &str) -> String {
    let l = raw_id.to_ascii_lowercase();
    if l.starts_with("3p-") || l.starts_with("claude:") {
        return format!("claude:{period}");
    }
    if l.contains("carbon") {
        return format!("carbon:{period}");
    }
    if l.starts_with("gemini-") || l.starts_with("gemini:") {
        return format!("gemini:{period}");
    }
    l
}

fn window_group_key(window_id: &str) -> String {
    let head = window_id.split(':').next().unwrap_or(window_id);
    if head == "3p" {
        return "claude".to_string();
    }
    if head.starts_with("gemini-carbon") {
        return "carbon".to_string();
    }
    head.to_string()
}

fn extract_models_from_description(desc: &str) -> Vec<String> {
    let needle = "models within this group:";
    let lower = desc.to_ascii_lowercase();
    let Some(idx) = lower.find(needle) else {
        return Vec::new();
    };
    let tail = &desc[idx + needle.len()..];
    tail.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Percent-encode a query key or value per RFC 3986 while keeping `@`, `.`, `-`, `_`, `~`, `:`, `/` unescaped
/// to match Foundation `URLComponents.queryItems`.
fn encode_query_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let is_safe = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'@' | b':' | b'/');
        if is_safe {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

// MARK: - Lightweight Desktop Version Detection (no dependency on `crate::client`)

fn detect_desktop_semver(configured_path: Option<&str>) -> Option<(u32, u32, u32)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(c) = configured_path.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(expand_tilde(c));
    }
    candidates.push(PathBuf::from("/Applications/Antigravity.app"));
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join("Applications/Antigravity.app"));
    }

    let app_root = candidates.into_iter().find_map(|mut p| {
        while p.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).as_deref()
            != Some("app")
        {
            if !p.pop() {
                return None;
            }
        }
        p.exists().then_some(p)
    })?;

    for asar_rel in ["Contents/Resources/app.asar", "resources/app.asar"] {
        if let Some(ver) = read_antigravity_version_from_asar(&app_root.join(asar_rel)) {
            if let Some(sv) = parse_semver_tuple(&ver) {
                return Some(sv);
            }
        }
    }
    for rel in [
        "Contents/Resources/app/product.json",
        "resources/app/product.json",
        "app/product.json",
    ] {
        if let Ok(bytes) = fs::read(app_root.join(rel)) {
            if let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(ver) = map
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Some(sv) = parse_semver_tuple(ver) {
                        return Some(sv);
                    }
                }
            }
        }
    }
    None
}

fn read_antigravity_version_from_asar(asar_path: &Path) -> Option<String> {
    let mut f = File::open(asar_path).ok()?;
    let file_len = f.metadata().ok()?.len();
    if file_len < 16 {
        return None;
    }
    let mut head = [0u8; 16];
    f.read_exact(&mut head).ok()?;
    let w0 = u32::from_le_bytes(head[0..4].try_into().ok()?);
    let header_size = u32::from_le_bytes(head[4..8].try_into().ok()?);
    let header_payload_size = u32::from_le_bytes(head[8..12].try_into().ok()?);
    let json_size = u32::from_le_bytes(head[12..16].try_into().ok()?);
    if w0 != 4
        || header_size > 4 * 1024 * 1024
        || header_payload_size.checked_add(4) != Some(header_size)
        || json_size.checked_add(4).is_none_or(|v| v > header_payload_size)
    {
        return None;
    }
    let data_start = 8u64 + u64::from(header_size);
    if data_start > file_len {
        return None;
    }
    let mut header_json_buf = vec![0u8; json_size as usize];
    f.read_exact(&mut header_json_buf).ok()?;
    let header_obj: Value = serde_json::from_slice(&header_json_buf).ok()?;
    let pkg = header_obj.get("files")?.get("package.json")?;
    let pkg_size = pkg.get("size")?.as_u64()?;
    let offset = pkg.get("offset")?.as_str()?.parse::<u64>().ok()?;
    if pkg_size == 0 || pkg_size > 64 * 1024 || data_start + offset + pkg_size > file_len {
        return None;
    }
    f.seek(SeekFrom::Start(data_start + offset)).ok()?;
    let mut pkg_buf = vec![0u8; pkg_size as usize];
    f.read_exact(&mut pkg_buf).ok()?;
    let pkg_obj: Value = serde_json::from_slice(&pkg_buf).ok()?;
    let product_name = pkg_obj
        .get("productName")
        .or_else(|| pkg_obj.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !product_name.eq_ignore_ascii_case("Antigravity") {
        return None;
    }
    let version = pkg_obj.get("version")?.as_str()?.trim();
    (!version.is_empty()).then(|| version.to_string())
}

fn parse_semver_tuple(raw: &str) -> Option<(u32, u32, u32)> {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("v").or_else(|| s.strip_prefix("V")) {
        s = rest;
    }
    if let Some(idx) = s.find(['-', '+', ' ', '\n']) {
        s = &s[..idx];
    }
    let parts: Vec<u32> = s.split('.').filter_map(|p| p.parse().ok()).collect();
    if parts.len() < 2 {
        return None;
    }
    Some((parts[0], parts[1], *parts.get(2).unwrap_or(&0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::domain::{NormalizedTier, TierClass};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn types_are_send_sync_and_url_resolution_matches_swift() {
        assert_send_sync::<CloudCodeHttpClient>();
        assert_send_sync::<LoadCodeAssistResult>();
        assert_send_sync::<CloudCodeQuotaFetchResult>();

        let empty_env = HashMap::new();
        assert_eq!(
            CloudCodeHttpClient::resolve_base_url_with_env(false, None, &empty_env),
            CloudCodeHttpClient::DAILY_BASE_URL
        );
        assert_eq!(
            CloudCodeHttpClient::resolve_base_url_with_env(true, Some("proj-1"), &empty_env),
            CloudCodeHttpClient::PROD_BASE_URL
        );
        // Placeholder project_id must not trigger prod
        assert_eq!(
            CloudCodeHttpClient::resolve_base_url_with_env(
                true,
                Some("aicode-consumers"),
                &empty_env
            ),
            CloudCodeHttpClient::DAILY_BASE_URL
        );

        let mut internal_env = HashMap::new();
        internal_env.insert("ANTIGRAVITY_IS_GOOGLE_INTERNAL".into(), "true".into());
        internal_env.insert("ANTIGRAVITY_APP_QUALITY".into(), "insider".into());
        assert_eq!(
            CloudCodeHttpClient::resolve_base_url_with_env(false, None, &internal_env),
            CloudCodeHttpClient::SANDBOX_BASE_URL
        );

        assert_eq!(
            CloudCodeHttpClient::fallback_base_url_with_env(
                CloudCodeHttpClient::DAILY_BASE_URL,
                &empty_env
            ),
            Some(CloudCodeHttpClient::PROD_BASE_URL)
        );
        assert_eq!(
            CloudCodeHttpClient::fallback_base_url_with_env(
                CloudCodeHttpClient::PROD_BASE_URL,
                &empty_env
            ),
            Some(CloudCodeHttpClient::DAILY_BASE_URL)
        );
    }

    #[test]
    fn format_google_validation_url_enriches_google_hosts_only() {
        let enriched = CloudCodeHttpClient::format_google_validation_url(
            "https://accounts.google.com/verify?authuser=0",
            Some("user@gmail.com"),
        );
        assert!(enriched.contains("authuser=user@gmail.com"), "got {enriched}");
        assert!(enriched.contains("login_hint=user@gmail.com"), "got {enriched}");
        assert!(enriched.contains("Email=user@gmail.com"), "got {enriched}");

        // Non-Google host must stay untouched
        let non_google = CloudCodeHttpClient::format_google_validation_url(
            "https://evil.example.com/verify?authuser=0",
            Some("user@gmail.com"),
        );
        assert_eq!(non_google, "https://evil.example.com/verify?authuser=0");

        // Preserves existing non-numeric authuser
        let existing_user = CloudCodeHttpClient::format_google_validation_url(
            "https://accounts.google.com/verify?authuser=other@gmail.com",
            Some("user@gmail.com"),
        );
        assert!(existing_user.contains("authuser=other@gmail.com"));
        assert!(existing_user.contains("login_hint=user@gmail.com"));
    }

    #[test]
    fn parses_load_code_assist_tiers_and_credits() {
        let pro_json = br#"{
          "cloudaicompanionProject": "proj-pro-123",
          "paidTier": {
            "id": "g1-pro-tier",
            "name": "Google AI Pro",
            "availableCredits": [{"creditType": "AI_CREDITS", "creditAmount": "120"}]
          },
          "currentTier": {
            "id": "free-tier",
            "name": "Free",
            "usesGcpTos": false
          }
        }"#;
        let pro = CloudCodeHttpClient::parse_load_code_assist_response(pro_json, None, false);
        assert_eq!(pro.subscription_tier.as_deref(), Some("g1-pro-tier"));
        assert_eq!(pro.tier_id.as_deref(), Some("g1-pro-tier"));
        assert_eq!(pro.project_id.as_deref(), Some("proj-pro-123"));
        assert_eq!(
            pro.credits.first().and_then(|c| c.credit_amount.as_deref()),
            Some("120")
        );

        let ultra_json = br#"{
          "cloudaicompanionProject": {"id": "proj-ultra-456"},
          "paidTier": {
            "id": "opaque-internal-sku-99",
            "name": "Google AI Ultra 20x"
          },
          "currentTier": {
            "id": "standard-tier",
            "usesGcpTos": true
          }
        }"#;
        let ultra = CloudCodeHttpClient::parse_load_code_assist_response(ultra_json, None, false);
        assert_eq!(
            ultra.subscription_tier.as_deref(),
            Some("Google AI Ultra 20x")
        );
        assert_eq!(
            TierNormalizer::normalize(ultra.subscription_tier.as_deref()),
            NormalizedTier::new(TierClass::Ultra, "ULTRA 20X")
        );
        assert!(ultra.is_gcp_tos);
    }

    #[tokio::test]
    async fn fetch_quota_handles_403_validation_required_and_formats_url() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);
                let (status, body) = if req_text.contains("loadCodeAssist") {
                    (
                        "200 OK",
                        r#"{"cloudaicompanionProject":"proj-1","currentTier":{"id":"g1-pro-tier","usesGcpTos":false}}"#,
                    )
                } else {
                    (
                        "403 Forbidden",
                        r#"{"error":{"message":"Verification required","details":[{"reason":"VALIDATION_REQUIRED","metadata":{"validation_url":"https://accounts.google.com/verify?authuser=0"}}]}}"#,
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let client = CloudCodeHttpClient::new()
            .with_base_url_override(format!("http://{addr}"))
            .with_delays(Duration::from_millis(10), Duration::from_millis(10));

        let mut acc = Account::new("verify@gmail.com");
        acc.token.access_token = "ya29.tok".to_string();

        let res = client.fetch_quota(&acc, &HashMap::new()).await.unwrap();
        assert!(res.quota.is_forbidden);
        let err = res.quota_error.expect("quota_error expected");
        assert_eq!(err.reason.as_deref(), Some("VALIDATION_REQUIRED"));
        let vurl = err.validation_url.expect("validation_url expected");
        assert!(vurl.contains("authuser=verify@gmail.com"));
        assert!(vurl.contains("login_hint=verify@gmail.com"));

        server.abort();
    }
}
