//! 3-channel wakeup transport coordinator:
//! 1. Standalone ACP (`agy acp --sandbox`, `Semaphore(3)`, 90s / 128KB output cap, isolated `0o700` dir,
//!    13 stripped env vars, Stdio JSON-RPC 2.0, `acp-server-*-<pid>.log` audit rejecting `"Using keyring"`
//!    & verifying `email=`, rejecting server RPC requests and `tool_call` / `tool_call_update`)
//! 2. Wakeup Gateway (official standalone `language_server` + `lsof` port probe 15s + self-signed loopback
//!    HTTPS Connect-RPC `StartCascade`/`SendUserCascadeMessage`/`GetCascadeTrajectory`/`DeleteCascadeTrajectory`,
//!    propagating structured `AG_WAKEUP_ERROR_JSON:` without Clientless fallback)
//! 3. Clientless SSE (`POST {base}/v1internal:streamGenerateContent?alt=sse`, 25s timeout, skipping
//!    `data: [DONE]` & `part["thought"] == true`)
//!
//! Matches `Sources/AntigravityServices/Wakeup/WakeupTransports.swift`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use antigravity_core::crypto::{to_compact_sorted_json, write_atomic};
use antigravity_core::models::{Account, TokenData, WakeupTransportMode};
use antigravity_core::paths::DataPaths;
use antigravity_core::storage::ConfigStore;
use chrono::Utc;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::auth::GoogleOAuthService;
use crate::client::{ClientDetector, MacOSProcessController, SharedCredentialPayload};
use crate::error::{ServiceError, ServiceResult};
use crate::quota::CloudCodeHttpClient;
use crate::wakeup::WakeupErrorClassifier;

/// Successful prompt result returned by any of the 3 wakeup transport channels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeupPromptResult {
    pub reply_text: String,
    pub transport: WakeupTransportMode,
    pub duration_ms: i64,
}

/// Environment variables stripped before launching isolated `agy acp --sandbox`.
pub const ACP_STRIPPED_ENV_VARS: &[&str] = &[
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_GENAI_USE_VERTEXAI",
    "GCLOUD_PROJECT",
    "CLOUDSDK_CORE_PROJECT",
    "AGY_ACP_CCPA_PROJECT",
    "AGY_ACP_ENABLE_OAUTH",
    "BROWSER",
    "NODE_OPTIONS",
];

const CLIENTLESS_SYSTEM_INSTRUCTION: &str = "You are Antigravity, a powerful agentic AI coding assistant designed by the Google Deepmind team working on Advanced Agentic Coding.You are pair programming with a USER to solve their coding task. The task may require creating a new codebase, modifying or debugging an existing codebase, or simply answering a question.**Absolute paths only****Proactiveness**";

/// Orchestrates all 3 wakeup transport channels (`Send + Sync`, cheaply cloneable via `Arc`).
#[derive(Clone)]
pub struct WakeupTransportCoordinator {
    config_store: Arc<ConfigStore>,
    acp_semaphore: Arc<Semaphore>,
    clientless_base_url_override: Option<String>,
}

impl std::fmt::Debug for WakeupTransportCoordinator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WakeupTransportCoordinator")
            .field("root_dir", &self.config_store.paths().root_dir)
            .finish()
    }
}

impl WakeupTransportCoordinator {
    pub const MAX_ACP_CONCURRENCY: usize = 3;
    pub const MAX_REPLY_BYTES: usize = 128 * 1024;
    pub const CLIENTLESS_TIMEOUT_SECS: u64 = 25;
    pub const GATEWAY_PORT_PROBE_SECS: u64 = 15;
    pub const GATEWAY_POLL_ROUNDS: usize = 240;
    pub const GATEWAY_POLL_INTERVAL_MS: u64 = 250;

    pub fn new(config_store: Arc<ConfigStore>) -> Self {
        Self {
            config_store,
            acp_semaphore: Arc::new(Semaphore::new(Self::MAX_ACP_CONCURRENCY)),
            clientless_base_url_override: None,
        }
    }

    /// Override Clientless SSE base URL (for deterministic tests against local mock HTTP servers).
    pub fn with_clientless_base_url_override(mut self, base_url: impl Into<String>) -> Self {
        let trimmed = base_url.into().trim().trim_end_matches('/').to_string();
        self.clientless_base_url_override = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    /// Execute a wakeup prompt on the preferred transport channel with Swift-matching fallback rules.
    pub async fn execute(
        &self,
        account: &Account,
        model: &str,
        prompt: &str,
        max_output_tokens: i32,
        preferred_transport: WakeupTransportMode,
        proxy_env: &HashMap<String, String>,
    ) -> ServiceResult<WakeupPromptResult> {
        match preferred_transport {
            WakeupTransportMode::Acp => {
                if self.supports_acp().await {
                    return self.run_acp(account, model, prompt, proxy_env).await;
                }
                self.run_clientless(account, model, prompt, max_output_tokens, proxy_env)
                    .await
            }
            WakeupTransportMode::ClientGateway => {
                if self.locate_official_language_server().is_some() {
                    match self
                        .run_gateway(account, model, prompt, max_output_tokens, proxy_env)
                        .await
                    {
                        Ok(res) => return Ok(res),
                        Err(err) => {
                            // Preserve structured risk errors from official LS without falling back
                            if err
                                .to_string()
                                .starts_with(WakeupErrorClassifier::STRUCTURED_PREFIX)
                            {
                                return Err(err);
                            }
                            return self
                                .run_clientless(
                                    account,
                                    model,
                                    prompt,
                                    max_output_tokens,
                                    proxy_env,
                                )
                                .await;
                        }
                    }
                }
                self.run_clientless(account, model, prompt, max_output_tokens, proxy_env)
                    .await
            }
            WakeupTransportMode::Clientless => {
                self.run_clientless(account, model, prompt, max_output_tokens, proxy_env)
                    .await
            }
        }
    }

    // MARK: - Channel 1: Standalone ACP (`agy acp --sandbox`)

    /// Probe whether the configured/installed `agy` CLI supports isolated sandbox ACP flags.
    pub async fn supports_acp(&self) -> bool {
        let configured = self.config_store.load().antigravity_cli_path;
        tokio::task::spawn_blocking(move || {
            let Some(agy) = ClientDetector::resolve_agy_executable_path(Some(&configured)) else {
                return false;
            };
            let Some(out) = MacOSProcessController::run_capture(
                &agy,
                &["acp", "--help"],
                Some(Duration::from_secs(3)),
            ) else {
                return false;
            };
            [
                "--gemini-dir",
                "--app-data-dir",
                "--include-default-customizations",
                "--sandbox",
            ]
            .iter()
            .all(|flag| out.contains(flag))
        })
        .await
        .unwrap_or(false)
    }

    async fn run_acp(
        &self,
        account: &Account,
        model: &str,
        prompt: &str,
        proxy_env: &HashMap<String, String>,
    ) -> ServiceResult<WakeupPromptResult> {
        let _permit = self
            .acp_semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ServiceError::Cancelled("ACP semaphore closed".to_string()))?;

        let start = Instant::now();
        let configured_cli = self.config_store.load().antigravity_cli_path;
        let Some(agy_path) = ClientDetector::resolve_agy_executable_path(Some(&configured_cli))
        else {
            return Err(ServiceError::Message(
                "未找到 agy 可执行文件".to_string(),
            ));
        };

        let temp_root = DataPaths::darwin_user_temp_directory()
            .join(format!("agv-acp-{}", Uuid::new_v4()));
        let profile_dir = temp_root.join("profile");
        let acp_dir = profile_dir.join("antigravity-acp");
        let acp_tmp = acp_dir.join("tmp");
        let workspace_dir = temp_root.join("workspace");

        create_dir_0700(&acp_tmp)?;
        create_dir_0700(&workspace_dir)?;
        let _temp_guard = TempDirGuard(temp_root.clone());

        // Write 3 isolated profile files (0o600)
        write_atomic(
            br#"{"auth":{"type":"oauth-personal"}}"#,
            &acp_dir.join("settings.json"),
            0o600,
            false,
        )?;

        let mut acp_token_obj = Map::new();
        acp_token_obj.insert("client_id".to_string(), json!(GoogleOAuthService::CLIENT_ID));
        acp_token_obj.insert(
            "client_secret".to_string(),
            json!(GoogleOAuthService::CLIENT_SECRET),
        );
        acp_token_obj.insert(
            "refresh_token".to_string(),
            json!(account.token.refresh_token),
        );
        acp_token_obj.insert("token_uri".to_string(), json!(GoogleOAuthService::TOKEN_URL));
        acp_token_obj.insert(
            "scopes".to_string(),
            json!([
                "https://www.googleapis.com/auth/cloud-platform",
                "https://www.googleapis.com/auth/userinfo.email",
                TokenData::AICODE_SCOPE
            ]),
        );
        if let Some(pid) = TokenData::sanitize_project_id(account.token.project_id.as_deref()) {
            acp_token_obj.insert("project_id".to_string(), json!(pid));
        }
        let acp_token_bytes = serde_json::to_vec(&Value::Object(acp_token_obj))?;
        write_atomic(&acp_token_bytes, &acp_dir.join("acp_token.json"), 0o600, false)?;

        let shared_payload =
            SharedCredentialPayload::from_token_data(&account.token, Some(&account.email));
        let oauth_bytes = to_compact_sorted_json(&shared_payload)?;
        write_atomic(
            &oauth_bytes,
            &acp_dir.join("antigravity-oauth-token"),
            0o600,
            false,
        )?;

        let mut env: HashMap<String, String> = std::env::vars().collect();
        for bad in ACP_STRIPPED_ENV_VARS {
            env.remove(*bad);
        }
        env.insert(
            "GEMINI_HOME".to_string(),
            profile_dir.to_string_lossy().into_owned(),
        );
        env.insert(
            "SSH_CONNECTION".to_string(),
            "127.0.0.1 0 127.0.0.1 0".to_string(),
        );
        env.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string());
        env.insert("AGY_ACP_FORCE_FILE_STORAGE".to_string(), "1".to_string());
        env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), "true".to_string());
        env.insert("TMPDIR".to_string(), acp_tmp.to_string_lossy().into_owned());
        for (k, v) in proxy_env {
            env.insert(k.clone(), v.clone());
        }

        let mut child = Command::new(&agy_path)
            .args([
                "acp",
                "--gemini-dir",
                &profile_dir.to_string_lossy(),
                "--app-data-dir",
                "antigravity-acp",
                "--include-default-customizations=false",
                "--sandbox",
            ])
            .current_dir(&workspace_dir)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;

        let pid = child.id().unwrap_or(0) as i32;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| ServiceError::Message("ACP stdin unavailable".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ServiceError::Message("ACP stdout unavailable".to_string()))?;

        let mut rpc = AcpJsonRpcClient::new(stdin, stdout);

        let res = async {
            // 1. initialize
            let _ = rpc
                .request(
                    1,
                    "initialize",
                    json!({
                        "protocolVersion": 1,
                        "clientCapabilities": {
                            "fs": { "readTextFile": false, "writeTextFile": false },
                            "terminal": false
                        },
                        "clientInfo": {
                            "name": "antigravity-view",
                            "title": "Antigravity View",
                            "version": "1.0.0"
                        }
                    }),
                    Duration::from_secs(20),
                    |_, _| None,
                )
                .await?;

            // 2. authenticate
            let _ = rpc
                .request(
                    2,
                    "authenticate",
                    json!({ "methodId": "oauth-personal" }),
                    Duration::from_secs(20),
                    |_, _| None,
                )
                .await?;

            // 3. session/new
            let session_resp = rpc
                .request(
                    3,
                    "session/new",
                    json!({
                        "cwd": workspace_dir.to_string_lossy(),
                        "mcpServers": []
                    }),
                    Duration::from_secs(25),
                    |_, _| None,
                )
                .await?;
            let Some(session_id) = session_resp
                .get("sessionId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
            else {
                return Err(ServiceError::Message("WAKEUP_ACP_NO_SESSION".to_string()));
            };

            // Audit acp-server-*-<pid>.log identity (rejects "Using keyring" & mismatched email)
            if pid > 0 {
                if let Some(log_email) = Self::inspect_acp_server_log_email(&acp_dir, pid) {
                    if !log_email.eq_ignore_ascii_case(&account.email) {
                        return Err(ServiceError::Message(
                            "WAKEUP_ACP_AUTH_REQUIRED".to_string(),
                        ));
                    }
                }
            }

            // 4. Select model via set_config_option or set_model
            let has_model_select = session_resp
                .get("configOptions")
                .and_then(Value::as_array)
                .is_some_and(|opts| {
                    opts.iter().any(|o| {
                        o.get("id").and_then(Value::as_str) == Some("model")
                            && o.get("type").and_then(Value::as_str) == Some("select")
                    })
                });

            if has_model_select {
                let _ = rpc
                    .request(
                        4,
                        "session/set_config_option",
                        json!({
                            "sessionId": session_id,
                            "configId": "model",
                            "value": model
                        }),
                        Duration::from_secs(15),
                        |_, _| None,
                    )
                    .await;
            } else {
                let _ = rpc
                    .request(
                        4,
                        "session/set_model",
                        json!({
                            "sessionId": session_id,
                            "modelId": model
                        }),
                        Duration::from_secs(15),
                        |_, _| None,
                    )
                    .await;
            }

            // 5. session/prompt (up to 90s, 128KB cap, rejecting interactive tool_call)
            let mut collected = String::new();
            let sid_for_cb = session_id.clone();
            let prompt_resp = rpc
                .request(
                    5,
                    "session/prompt",
                    json!({
                        "sessionId": session_id,
                        "prompt": [{ "type": "text", "text": prompt }]
                    }),
                    Duration::from_secs(90),
                    |method, params| {
                        if method != "session/update" {
                            return None;
                        }
                        if params.get("sessionId").and_then(Value::as_str) != Some(sid_for_cb.as_str()) {
                            return None;
                        }
                        let upd = params.get("update")?.as_object()?;
                        let kind = upd.get("sessionUpdate").and_then(Value::as_str)?;
                        if kind == "tool_call" || kind == "tool_call_update" {
                            return Some("WAKEUP_ACP_INTERACTIVE".to_string());
                        }
                        if kind == "agent_message_chunk" {
                            if let Some(text) = upd
                                .get("content")
                                .and_then(Value::as_object)
                                .and_then(|c| c.get("text"))
                                .and_then(Value::as_str)
                            {
                                append_capped(&mut collected, text, Self::MAX_REPLY_BYTES);
                            }
                        }
                        None
                    },
                )
                .await?;

            let stop_reason = prompt_resp
                .get("stopReason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let trimmed = collected.trim();
            if !(stop_reason == "end_turn" || stop_reason == "max_tokens") || trimmed.is_empty() {
                return Err(ServiceError::Message("WAKEUP_ACP_NO_REPLY".to_string()));
            }

            Ok(WakeupPromptResult {
                reply_text: trimmed.to_string(),
                transport: WakeupTransportMode::Acp,
                duration_ms: start.elapsed().as_millis() as i64,
            })
        }
        .await;

        drop(rpc);
        terminate_child(&mut child).await;
        res
    }

    /// Inspect `acp-server-*-<pid>.log` under `<acp_dir>/log`.
    /// Returns `Some("__keyring_forbidden__")` if `"Using keyring"` appears, or the latest `email=...` value.
    pub fn inspect_acp_server_log_email(acp_dir: &Path, pid: i32) -> Option<String> {
        let log_dir = acp_dir.join("log");
        let suffix = format!("-{pid}.log");
        let entries = fs::read_dir(&log_dir).ok()?;
        let mut match_path: Option<PathBuf> = None;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with("acp-server-") && name_str.ends_with(&suffix) {
                match_path = Some(entry.path());
                break;
            }
        }
        let path = match_path?;
        let raw = fs::read(&path).ok()?;
        let cap = raw.len().min(64 * 1024);
        let text = String::from_utf8_lossy(&raw[..cap]);
        if text.contains("Using keyring") {
            return Some("__keyring_forbidden__".to_string());
        }
        for line in text.lines().rev() {
            if let Some(pos) = line.find("email=") {
                let rest = &line[pos + "email=".len()..];
                let tok = rest.split_whitespace().next().unwrap_or("");
                let clean = tok.trim_matches(|c| matches!(c, '"' | ',' | ';'));
                if clean.contains('@') {
                    return Some(clean.to_string());
                }
            }
        }
        None
    }

    // MARK: - Channel 2: Wakeup Gateway (Official language_server + Cascade RPC)

    pub fn locate_official_language_server(&self) -> Option<(PathBuf, bool)> {
        let cfg = self.config_store.load();
        let ide_root = PathBuf::from(&cfg.antigravity_app_path);
        #[cfg(target_arch = "aarch64")]
        let ide_names = [
            "language_server_macos_arm",
            "language_server_macos_arm64",
            "language_server",
        ];
        #[cfg(not(target_arch = "aarch64"))]
        let ide_names = [
            "language_server_macos_x64",
            "language_server_macos_amd64",
            "language_server",
        ];

        for name in ide_names {
            let p = ide_root
                .join("Contents/Resources/app/extensions/antigravity/bin")
                .join(name);
            if is_executable_file(&p) {
                return Some((p, false));
            }
        }

        let desk_root = PathBuf::from(&cfg.antigravity_legacy_app_path);
        let standalone_path = desk_root.join("Contents/Resources/bin/language_server");
        if is_executable_file(&standalone_path) {
            return Some((standalone_path, true));
        }
        None
    }

    async fn run_gateway(
        &self,
        account: &Account,
        model: &str,
        prompt: &str,
        max_output_tokens: i32,
        proxy_env: &HashMap<String, String>,
    ) -> ServiceResult<WakeupPromptResult> {
        let Some((ls_path, standalone)) = self.locate_official_language_server() else {
            return self
                .run_clientless(account, model, prompt, max_output_tokens, proxy_env)
                .await;
        };
        if !standalone {
            return self
                .run_clientless(account, model, prompt, max_output_tokens, proxy_env)
                .await;
        }

        let start = Instant::now();
        let temp_root =
            DataPaths::darwin_user_temp_directory().join(format!("agv-ls-{}", Uuid::new_v4()));
        create_dir_0700(&temp_root)?;
        let _temp_guard = TempDirGuard(temp_root.clone());

        let csrf = Uuid::new_v4().to_string();
        let endpoint = CloudCodeHttpClient::resolve_base_url(
            account.token.is_gcp_tos,
            account.token.project_id.as_deref(),
        );
        let legacy_path = self.config_store.load().antigravity_legacy_app_path;
        let ide_ver = CloudCodeHttpClient::effective_ide_version(Some(&legacy_path));

        let mut env: HashMap<String, String> = std::env::vars().collect();
        for k in [
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_QUOTA_PROJECT",
            "AGY_ACP_CCPA_PROJECT",
        ] {
            env.remove(k);
        }
        env.insert(
            "GEMINI_HOME".to_string(),
            temp_root.to_string_lossy().into_owned(),
        );
        env.insert(
            "JETSKI_OAUTH_TOKEN".to_string(),
            account.token.access_token.clone(),
        );
        for (k, v) in proxy_env {
            env.insert(k.clone(), v.clone());
        }

        let mut child = Command::new(&ls_path)
            .args([
                "--standalone",
                "--csrf_token",
                &csrf,
                "--cloud_code_endpoint",
                &endpoint,
                "--gemini_dir",
                &temp_root.to_string_lossy(),
                "--app_data_dir",
                "cockpit-antigravity-wakeup",
                "--override_ide_name",
                "antigravity",
                "--override_ide_version",
                &ide_ver,
                "--override_user_agent_name",
                "antigravity",
            ])
            .env_clear()
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;

        let pid = child.id().unwrap_or(0) as i32;
        let ls_port =
            Self::detect_listening_port(pid, Duration::from_secs(Self::GATEWAY_PORT_PROBE_SECS))
                .await;
        let Some(ls_port) = ls_port else {
            terminate_child(&mut child).await;
            return self
                .run_clientless(account, model, prompt, max_output_tokens, proxy_env)
                .await;
        };

        let loopback_client = Self::make_loopback_self_signed_client()?;
        let base_rpc = format!(
            "https://127.0.0.1:{ls_port}/exa.language_server_pb.LanguageServerService"
        );

        let start_resp = Self::gateway_rpc(
            &loopback_client,
            &base_rpc,
            &csrf,
            "StartCascade",
            &json!({ "source": "CORTEX_TRAJECTORY_SOURCE_INTERACTIVE_CASCADE" }),
            Duration::from_secs(20),
        )
        .await;

        let cascade_id = match start_resp {
            Ok(v) => v
                .get("cascadeId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            Err(_) => None,
        };

        let Some(cascade_id) = cascade_id else {
            terminate_child(&mut child).await;
            return self
                .run_clientless(account, model, prompt, max_output_tokens, proxy_env)
                .await;
        };

        let outcome: ServiceResult<WakeupPromptResult> = async {
            let model_enum = Self::map_model_name_to_enum(model);
            let effective_max = max_output_tokens.max(128);
            let _ = Self::gateway_rpc(
                &loopback_client,
                &base_rpc,
                &csrf,
                "SendUserCascadeMessage",
                &json!({
                    "cascadeId": cascade_id,
                    "items": [{ "text": prompt }],
                    "cascadeConfig": {
                        "plannerConfig": {
                            "requestedModel": { "model": model_enum },
                            "maxOutputTokens": effective_max
                        },
                        "checkpointConfig": {
                            "maxOutputTokens": effective_max
                        }
                    }
                }),
                Duration::from_secs(20),
            )
            .await?;

            // Poll GetCascadeTrajectory every 250ms up to 240 rounds (60s)
            let mut last_running_error: Option<String> = None;
            let get_body = json!({ "cascadeId": cascade_id });
            for _ in 0..Self::GATEWAY_POLL_ROUNDS {
                tokio::time::sleep(Duration::from_millis(Self::GATEWAY_POLL_INTERVAL_MS)).await;
                let traj_resp = Self::gateway_rpc(
                    &loopback_client,
                    &base_rpc,
                    &csrf,
                    "GetCascadeTrajectory",
                    &get_body,
                    Duration::from_secs(20),
                )
                .await?;

                let trajectory = traj_resp.get("trajectory").and_then(Value::as_object);
                let traj_id = trajectory
                    .and_then(|t| t.get("trajectoryId"))
                    .and_then(Value::as_str);
                let status_str = traj_resp
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let steps = trajectory
                    .and_then(|t| t.get("steps"))
                    .and_then(Value::as_array);

                if let Some(steps) = steps {
                    for step in steps.iter().rev() {
                        if let Some(pr) = step.get("plannerResponse").and_then(Value::as_object) {
                            let text = pr
                                .get("modifiedResponse")
                                .and_then(Value::as_str)
                                .or_else(|| pr.get("response").and_then(Value::as_str))
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            if let Some(reply) = text {
                                return Ok(WakeupPromptResult {
                                    reply_text: reply.to_string(),
                                    transport: WakeupTransportMode::ClientGateway,
                                    duration_ms: start.elapsed().as_millis() as i64,
                                });
                            }
                        }
                        if let Some(err_msg) = step.get("errorMessage").and_then(Value::as_object) {
                            let encoded = Self::build_structured_ls_error(
                                err_msg,
                                traj_id,
                                &account.email,
                            );
                            if status_str.contains("RUNNING") {
                                last_running_error = Some(encoded);
                            } else {
                                return Err(ServiceError::Message(encoded));
                            }
                        }
                    }
                }

                if !status_str.contains("RUNNING") {
                    if let Some(err) = last_running_error.take() {
                        return Err(ServiceError::Message(err));
                    }
                }
            }

            Err(ServiceError::Timeout(
                "Wakeup Gateway 轮询超时 (60s)".to_string(),
            ))
        }
        .await;

        // Best-effort DeleteCascadeTrajectory before killing language_server
        let _ = Self::gateway_rpc(
            &loopback_client,
            &base_rpc,
            &csrf,
            "DeleteCascadeTrajectory",
            &json!({ "cascadeId": cascade_id }),
            Duration::from_secs(2),
        )
        .await;

        terminate_child(&mut child).await;
        outcome
    }

    async fn gateway_rpc(
        client: &Client,
        base_rpc: &str,
        csrf: &str,
        method: &str,
        body: &Value,
        timeout: Duration,
    ) -> ServiceResult<Value> {
        let resp = client
            .post(format!("{base_rpc}/{method}"))
            .timeout(timeout)
            .header(CONTENT_TYPE, "application/json")
            .header("Connect-Protocol-Version", "1")
            .header("x-codeium-csrf-token", csrf)
            .json(body)
            .send()
            .await
            .map_err(|e| ServiceError::Transient(format!("Gateway RPC {method} failed: {e}")))?;

        let data = resp
            .bytes()
            .await
            .map_err(|e| ServiceError::Transient(format!("Gateway RPC {method} read failed: {e}")))?;

        Ok(serde_json::from_slice::<Value>(&data).unwrap_or_else(|_| json!({})))
    }

    async fn detect_listening_port(pid: i32, timeout: Duration) -> Option<u16> {
        if pid <= 0 {
            return None;
        }
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !MacOSProcessController::is_process_alive(pid) {
                return None;
            }
            let pid_str = pid.to_string();
            let lsof_out = tokio::task::spawn_blocking(move || {
                MacOSProcessController::run_capture(
                    "/usr/sbin/lsof",
                    &["-nP", "-a", "-p", &pid_str, "-iTCP", "-sTCP:LISTEN", "-Fn"],
                    Some(Duration::from_millis(500)),
                )
            })
            .await
            .ok()
            .flatten();

            if let Some(out) = lsof_out {
                for line in out.lines() {
                    if line.starts_with('n') {
                        if let Some(colon) = line.rfind(':') {
                            if let Ok(port) = line[colon + 1..].trim().parse::<u16>() {
                                if port > 0 {
                                    return Some(port);
                                }
                            }
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        None
    }

    pub fn map_model_name_to_enum(model: &str) -> i32 {
        let lower = model.to_ascii_lowercase();
        if lower.contains("3.8-flash") {
            return 1318;
        }
        if lower.contains("4-carbon") {
            return 1427;
        }
        if lower.contains("4-hydrogen") {
            return 1525;
        }
        if lower.contains("4-neon") {
            return 1600;
        }
        if lower.contains("3.1-pro-high") {
            return 1037;
        }
        if lower.contains("3.1-pro-low") {
            return 1036;
        }
        if lower.contains("sonnet-4-6") {
            return 1035;
        }
        if lower.contains("gpt-oss-120b") {
            return 342;
        }
        1318
    }

    pub fn build_structured_ls_error(
        err_msg: &Map<String, Value>,
        trajectory_id: Option<&str>,
        email: &str,
    ) -> String {
        let msg = err_msg
            .get("userErrorMessage")
            .and_then(Value::as_str)
            .or_else(|| err_msg.get("shortError").and_then(Value::as_str))
            .unwrap_or("Cascade error");
        let raw_str = serde_json::to_string(err_msg).unwrap_or_else(|_| msg.to_string());
        let classified = WakeupErrorClassifier::classify(&raw_str, Some(email));
        WakeupErrorClassifier::encode_structured(
            &classified.kind,
            msg,
            classified.error_code,
            classified.validation_url.as_deref(),
            classified.appeal_url.as_deref(),
            trajectory_id,
        )
    }

    fn make_loopback_self_signed_client() -> ServiceResult<Client> {
        Client::builder()
            .no_proxy()
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(ServiceError::Http)
    }

    // MARK: - Channel 3: Clientless SSE (`POST {base}/v1internal:streamGenerateContent?alt=sse`)

    pub async fn run_clientless(
        &self,
        account: &Account,
        model: &str,
        prompt: &str,
        max_output_tokens: i32,
        proxy_env: &HashMap<String, String>,
    ) -> ServiceResult<WakeupPromptResult> {
        let start = Instant::now();
        let base_url = self
            .clientless_base_url_override
            .clone()
            .unwrap_or_else(|| {
                CloudCodeHttpClient::resolve_base_url(
                    account.token.is_gcp_tos,
                    account.token.project_id.as_deref(),
                )
            });
        let ide_ver = CloudCodeHttpClient::effective_ide_version(None);
        let ts_ms = Utc::now().timestamp_millis();
        let rand6: String = Uuid::new_v4().simple().to_string().chars().take(6).collect();

        let mut inner_request = Map::new();
        inner_request.insert(
            "contents".to_string(),
            json!([{ "role": "user", "parts": [{ "text": prompt }] }]),
        );
        inner_request.insert(
            "session_id".to_string(),
            json!(format!("sess_{ts_ms}_{rand6}")),
        );
        inner_request.insert(
            "systemInstruction".to_string(),
            json!({ "parts": [{ "text": CLIENTLESS_SYSTEM_INSTRUCTION }] }),
        );
        if max_output_tokens > 0 {
            inner_request.insert(
                "generationConfig".to_string(),
                json!({ "temperature": 0, "maxOutputTokens": max_output_tokens }),
            );
        }

        let mut body = Map::new();
        body.insert("requestId".to_string(), json!(format!("req_{ts_ms}_{rand6}")));
        body.insert("model".to_string(), json!(model));
        body.insert("userAgent".to_string(), json!("antigravity"));
        body.insert("requestType".to_string(), json!("agent"));
        body.insert("request".to_string(), Value::Object(inner_request));
        if let Some(pid) = TokenData::sanitize_project_id(account.token.project_id.as_deref()) {
            body.insert("project".to_string(), json!(pid));
        }

        let client = CloudCodeHttpClient::build_http_client(
            proxy_env,
            Duration::from_secs(Self::CLIENTLESS_TIMEOUT_SECS),
        );
        let resp = client
            .post(format!(
                "{base_url}/v1internal:streamGenerateContent?alt=sse"
            ))
            .timeout(Duration::from_secs(Self::CLIENTLESS_TIMEOUT_SECS))
            .header(AUTHORIZATION, format!("Bearer {}", account.token.access_token))
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, CloudCodeHttpClient::cloud_code_user_agent(&ide_ver))
            .json(&Value::Object(body))
            .send()
            .await
            .map_err(|e| ServiceError::Transient(format!("Clientless SSE network error: {e}")))?;

        let status = resp.status().as_u16();
        let data = resp
            .bytes()
            .await
            .map_err(|e| ServiceError::Transient(format!("Clientless SSE read error: {e}")))?;

        if status == 401 {
            return Err(ServiceError::Message("Authorization expired".to_string()));
        }
        if !(200..300).contains(&status) {
            let cap = data.len().min(1500);
            let err_text = String::from_utf8_lossy(&data[..cap]).into_owned();
            return Err(ServiceError::Message(err_text));
        }

        let text = Self::parse_sse_response_text(&data);
        if text.is_empty() {
            return Err(ServiceError::Message("WAKEUP_DIRECT_NO_REPLY".to_string()));
        }

        Ok(WakeupPromptResult {
            reply_text: text,
            transport: WakeupTransportMode::Clientless,
            duration_ms: start.elapsed().as_millis() as i64,
        })
    }

    /// Parse SSE frames from `streamGenerateContent?alt=sse`, skipping `data: [DONE]`
    /// and any part where `part["thought"] == true`.
    pub fn parse_sse_response_text(data: &[u8]) -> String {
        let raw = String::from_utf8_lossy(data);
        let mut collected = String::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed == "data: [DONE]" {
                continue;
            }
            let json_str = trimmed
                .strip_prefix("data:")
                .map(str::trim)
                .unwrap_or(trimmed);
            if !json_str.starts_with('{') {
                continue;
            }
            let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(json_str) else {
                continue;
            };
            let container = obj
                .get("response")
                .and_then(Value::as_object)
                .unwrap_or(&obj);
            let Some(parts) = container
                .get("candidates")
                .and_then(Value::as_array)
                .and_then(|c| c.first())
                .and_then(|c| c.get("content"))
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            else {
                continue;
            };
            for part in parts {
                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if let Some(t) = part.get("text").and_then(Value::as_str) {
                    collected.push_str(t);
                }
            }
        }
        collected.trim().to_string()
    }
}

struct AcpJsonRpcClient {
    writer: ChildStdin,
    reader: BufReader<ChildStdout>,
}

impl AcpJsonRpcClient {
    fn new(writer: ChildStdin, stdout: ChildStdout) -> Self {
        Self {
            writer,
            reader: BufReader::new(stdout),
        }
    }

    async fn request<F>(
        &mut self,
        id: i64,
        method: &str,
        params: Value,
        timeout: Duration,
        mut on_notification: F,
    ) -> ServiceResult<Value>
    where
        F: FnMut(&str, &Value) -> Option<String>,
    {
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        let mut bytes = serde_json::to_vec(&frame)?;
        bytes.push(b'\n');
        self.writer.write_all(&bytes).await?;
        self.writer.flush().await?;

        let deadline = tokio::time::Instant::now() + timeout;
        let mut line = String::new();
        loop {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(ServiceError::Timeout(format!("ACP {method} 超时")));
            }
            line.clear();
            let remaining = deadline - now;
            let read_res = tokio::time::timeout(remaining, self.reader.read_line(&mut line)).await;
            let n = match read_res {
                Ok(Ok(n)) => n,
                Ok(Err(e)) => return Err(ServiceError::Io(e)),
                Err(_) => return Err(ServiceError::Timeout(format!("ACP {method} 超时"))),
            };
            if n == 0 {
                return Err(ServiceError::Message(format!(
                    "ACP {method} 提前关闭 stdout"
                )));
            }

            let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };

            // Reject any bidirectional RPC request from server (has both method and id)
            if obj.contains_key("method") && obj.contains_key("id") {
                return Err(ServiceError::Message("WAKEUP_ACP_INTERACTIVE".to_string()));
            }
            if let Some(notif_method) = obj.get("method").and_then(Value::as_str) {
                if let Some(notif_params) = obj.get("params") {
                    if let Some(abort_reason) = on_notification(notif_method, notif_params) {
                        return Err(ServiceError::Message(abort_reason));
                    }
                }
                continue;
            }
            if obj.get("id").and_then(Value::as_i64) == Some(id) {
                if let Some(err) = obj.get("error").and_then(Value::as_object) {
                    let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
                    let msg = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("ACP RPC error");
                    if code == -32000 {
                        return Err(ServiceError::Message(format!(
                            "WAKEUP_ACP_AUTH_REQUIRED: {msg}"
                        )));
                    }
                    return Err(ServiceError::Message(msg.to_string()));
                }
                return Ok(obj.get("result").cloned().unwrap_or_else(|| json!({})));
            }
        }
    }
}

fn append_capped(target: &mut String, chunk: &str, max_bytes: usize) {
    if target.len() >= max_bytes {
        return;
    }
    let remaining = max_bytes - target.len();
    if chunk.len() <= remaining {
        target.push_str(chunk);
    } else {
        let mut cut = remaining;
        while cut > 0 && !chunk.is_char_boundary(cut) {
            cut -= 1;
        }
        target.push_str(&chunk[..cut]);
    }
}

async fn terminate_child(child: &mut Child) {
    if let Ok(Some(_)) = child.try_wait() {
        return;
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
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

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn parse_sse_response_filters_thought_parts_and_done_marker() {
        assert_send_sync::<WakeupPromptResult>();
        assert_send_sync::<WakeupTransportCoordinator>();

        // Ported from testWakeupAndCron
        let sse = concat!(
            "data: {\"response\":{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"internal thinking\",\"thought\":true},{\"text\":\"Hello \"}]}}]}}\n",
            "data: {\"response\":{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"world!\"}]}}]}}\n",
            "data: [DONE]\n"
        );
        assert_eq!(
            WakeupTransportCoordinator::parse_sse_response_text(sse.as_bytes()),
            "Hello world!"
        );
    }

    #[test]
    fn acp_server_log_audit_rejects_keyring_and_extracts_latest_email() {
        let root = std::env::temp_dir().join(format!("agv-acp-log-{}", Uuid::new_v4()));
        let log_dir = root.join("log");
        fs::create_dir_all(&log_dir).unwrap();

        let pid = 42424;
        let log_path = log_dir.join(format!("acp-server-2026-{pid}.log"));
        fs::write(
            &log_path,
            "info auth email=old@example.com\ninfo auth email=\"real@example.com\",\n",
        )
        .unwrap();
        assert_eq!(
            WakeupTransportCoordinator::inspect_acp_server_log_email(&root, pid).as_deref(),
            Some("real@example.com")
        );

        fs::write(&log_path, "warn Using keyring fallback\ninfo email=real@example.com\n").unwrap();
        assert_eq!(
            WakeupTransportCoordinator::inspect_acp_server_log_email(&root, pid).as_deref(),
            Some("__keyring_forbidden__")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn clientless_sse_round_trip_against_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let body = concat!(
                    "data: {\"response\":{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hidden\",\"thought\":true},{\"text\":\"pong\"}]}}]}}\n",
                    "data: [DONE]\n"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let root = std::env::temp_dir().join(format!("agv-tr-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        let cfg_store = Arc::new(ConfigStore::new(paths));
        let coord = WakeupTransportCoordinator::new(cfg_store)
            .with_clientless_base_url_override(format!("http://{addr}"));

        let mut acc = Account::new("sse@example.com");
        acc.token.access_token = "ya29.test".to_string();

        let res = coord
            .execute(
                &acc,
                "gemini-3.8-flash",
                "hi",
                64,
                WakeupTransportMode::Clientless,
                &HashMap::new(),
            )
            .await
            .unwrap();
        assert_eq!(res.reply_text, "pong");
        assert_eq!(res.transport, WakeupTransportMode::Clientless);

        let _ = server.await;
        let _ = fs::remove_dir_all(&root);
    }
}
