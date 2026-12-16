use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use antigravity_core::crypto::{to_pretty_sorted_json, write_atomic};
use antigravity_core::domain::{QuotaProjection, TierNormalizer};
use antigravity_core::models::{Account, AntigravityLaunchClient};
use antigravity_core::storage::{AccountStore, ConfigStore};
use antigravity_core::{CoreError, DataPaths};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::client::{AccountSwitchCoordinator, SwitchErrorCode, SwitchRequest};
use crate::error::{ServiceError, ServiceResult};
use crate::integrations::deep_link_and_ecosystem::T3CodeIntegrator;
use crate::quota::QuotaRefreshScheduler;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStatusFile {
    pub ws_port: i64,
    pub version: String,
    pub pid: i32,
    pub started_at: i64,
    pub auth_token: String,
    pub automation_version: i32,
    pub automation_switch_targets: Vec<String>,
    pub automation_query_targets: Vec<String>,
    pub automation_features: Vec<String>,
}

struct ServerState {
    active_port: Option<u16>,
    auth_token: String,
    cancel_token: Option<CancellationToken>,
    accept_task: Option<JoinHandle<()>>,
    connections: HashMap<Uuid, mpsc::UnboundedSender<Message>>,
    pending_plugin_switches: HashMap<String, oneshot::Sender<bool>>,
}

impl Default for ServerState {
    fn default() -> Self {
        Self {
            active_port: None,
            auth_token: String::new(),
            cancel_token: None,
            accept_task: None,
            connections: HashMap::new(),
            pending_plugin_switches: HashMap::new(),
        }
    }
}

struct ServerInner {
    paths: DataPaths,
    config_store: Arc<ConfigStore>,
    account_store: Arc<AccountStore>,
    switch_coordinator: Arc<AccountSwitchCoordinator>,
    quota_scheduler: Arc<QuotaRefreshScheduler>,
    t3_code_integrator: Arc<T3CodeIntegrator>,
    state: Mutex<ServerState>,
}

/// Local loopback WebSocket server (`19528..19627`) writing `<dataDir>/server.json`
/// (`0o600` + 32B random `auth_token`), handling IDE extension sync (`event.*`,
/// `event.plugin_switch_account`) and `request.automation` v1 for CLI/MCP.
#[derive(Clone)]
pub struct LocalWebSocketServer {
    inner: Arc<ServerInner>,
}

impl std::fmt::Debug for LocalWebSocketServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalWebSocketServer")
            .field("root_dir", &self.inner.paths.root_dir)
            .finish()
    }
}

impl LocalWebSocketServer {
    pub const DEFAULT_PORT: u16 = 19528;
    pub const PORT_RANGE: u16 = 100;
    pub const PLUGIN_SWITCH_TIMEOUT_SECS: u64 = 12;

    pub fn new(
        paths: DataPaths,
        config_store: Arc<ConfigStore>,
        account_store: Arc<AccountStore>,
        switch_coordinator: Arc<AccountSwitchCoordinator>,
        quota_scheduler: Arc<QuotaRefreshScheduler>,
        t3_code_integrator: Arc<T3CodeIntegrator>,
    ) -> Self {
        Self {
            inner: Arc::new(ServerInner {
                paths,
                config_store,
                account_store,
                switch_coordinator,
                quota_scheduler,
                t3_code_integrator,
                state: Mutex::new(ServerState::default()),
            }),
        }
    }

    pub async fn current_port(&self) -> Option<u16> {
        self.inner.state.lock().await.active_port
    }

    pub async fn auth_token(&self) -> String {
        self.inner.state.lock().await.auth_token.clone()
    }

    pub async fn start(&self) -> ServiceResult<u16> {
        self.stop().await;

        let cfg = self.inner.config_store.load();
        if !cfg.ws_enabled {
            return Ok(0);
        }

        let mut token_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut token_bytes);
        let auth_token = URL_SAFE_NO_PAD.encode(token_bytes);

        let base_port = cfg.ws_port.clamp(1024, u16::MAX as i32) as u16;
        let mut bound: Option<(u16, TcpListener)> = None;
        for offset in 0..Self::PORT_RANGE {
            let Some(port) = base_port.checked_add(offset) else {
                break;
            };
            if let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                bound = Some((port, listener));
                break;
            }
        }

        let Some((port, listener)) = bound else {
            return Err(ServiceError::Message(format!(
                "端口 {}..{} 均不可用",
                base_port,
                u32::from(base_port) + u32::from(Self::PORT_RANGE) - 1
            )));
        };

        self.write_server_status(port, &auth_token)?;

        let cancel_token = CancellationToken::new();
        let loop_cancel = cancel_token.clone();
        let server_clone = self.clone();
        let accept_task = tokio::spawn(async move {
            server_clone.accept_loop(listener, loop_cancel).await;
        });

        let mut st = self.inner.state.lock().await;
        st.active_port = Some(port);
        st.auth_token = auth_token;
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
            st.auth_token.clear();
            st.connections.clear();
            for (_, tx) in st.pending_plugin_switches.drain() {
                let _ = tx.send(false);
            }
            task
        };

        if let Some(task) = accept_task {
            task.abort();
            let _ = task.await;
        }
        let _ = std::fs::remove_file(self.inner.paths.server_status_file());
    }

    pub async fn broadcast(&self, msg_type: &str, payload: Value) {
        let msg = json!({
            "type": msg_type,
            "payload": payload,
        });
        let Ok(text) = serde_json::to_string(&msg) else {
            return;
        };
        let senders: Vec<mpsc::UnboundedSender<Message>> = {
            let st = self.inner.state.lock().await;
            st.connections.values().cloned().collect()
        };
        for tx in senders {
            let _ = tx.send(Message::Text(text.clone()));
        }
    }

    /// Dispatch `event.plugin_switch_account` (12s timeout) for IDE `< 2.6` DualNoRestart seamless switching.
    pub async fn request_seamless_plugin_switch(
        &self,
        account: &Account,
        trigger_type: &str,
        trigger_source: &str,
    ) -> bool {
        let req_id = Uuid::new_v4().to_string();
        let rx = {
            let mut st = self.inner.state.lock().await;
            if st.connections.is_empty() {
                return false;
            }
            let (tx, rx) = oneshot::channel();
            st.pending_plugin_switches.insert(req_id.clone(), tx);
            rx
        };

        self.broadcast(
            "event.plugin_switch_account",
            json!({
                "request_id": req_id,
                "target_email": account.email,
                "switch_mode": "dual_no_restart",
                "trigger_type": trigger_type,
                "trigger_source": trigger_source,
                "reason": "antigravity_view"
            }),
        )
        .await;

        match tokio::time::timeout(Duration::from_secs(Self::PLUGIN_SWITCH_TIMEOUT_SECS), rx).await
        {
            Ok(Ok(ok)) => ok,
            _ => {
                self.resolve_pending_plugin_switch(&req_id, false).await;
                false
            }
        }
    }

    async fn resolve_pending_plugin_switch(&self, request_id: &str, success: bool) {
        let tx = {
            let mut st = self.inner.state.lock().await;
            st.pending_plugin_switches.remove(request_id)
        };
        if let Some(tx) = tx {
            let _ = tx.send(success);
        }
    }

    async fn accept_loop(self, listener: TcpListener, cancel: CancellationToken) {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                accepted = listener.accept() => {
                    let Ok((stream, peer_addr)) = accepted else {
                        continue;
                    };
                    // Strict loopback check
                    if !peer_addr.ip().is_loopback() {
                        drop(stream);
                        continue;
                    }
                    let server = self.clone();
                    let conn_cancel = cancel.clone();
                    tokio::spawn(async move {
                        server.handle_connection(stream, conn_cancel).await;
                    });
                }
            }
        }
    }

    async fn handle_connection(
        self,
        stream: tokio::net::TcpStream,
        cancel: CancellationToken,
    ) {
        let Ok(ws_stream) = tokio_tungstenite::accept_async(stream).await else {
            return;
        };

        let conn_id = Uuid::new_v4();
        let (mut ws_sink, mut ws_reader) = ws_stream.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();

        {
            let mut st = self.inner.state.lock().await;
            st.connections.insert(conn_id, tx.clone());
        }

        // Send initial `event.ready`
        let _ = tx.send(Message::Text(
            json!({
                "type": "event.ready",
                "payload": { "version": "1.0.0" }
            })
            .to_string(),
        ));

        let writer_cancel = cancel.clone();
        let writer_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = writer_cancel.cancelled() => break,
                    maybe_msg = rx.recv() => {
                        let Some(msg) = maybe_msg else { break };
                        if ws_sink.send(msg).await.is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = ws_sink.close().await;
        });

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                next_item = ws_reader.next() => {
                    let Some(Ok(msg)) = next_item else {
                        break;
                    };
                    match msg {
                        Message::Text(text) => {
                            self.handle_incoming_frame(text.as_bytes(), &tx).await;
                        }
                        Message::Binary(bin) => {
                            self.handle_incoming_frame(&bin, &tx).await;
                        }
                        Message::Ping(p) => {
                            let _ = tx.send(Message::Pong(p));
                        }
                        Message::Pong(_) | Message::Frame(_) => {}
                        Message::Close(_) => break,
                    }
                }
            }
        }

        {
            let mut st = self.inner.state.lock().await;
            st.connections.remove(&conn_id);
        }
        drop(tx);
        let _ = writer_task.await;
    }

    async fn handle_incoming_frame(&self, data: &[u8], tx: &mpsc::UnboundedSender<Message>) {
        let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(data) else {
            return;
        };
        let Some(msg_type) = obj.get("type").and_then(Value::as_str) else {
            return;
        };
        let payload = obj
            .get("payload")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        match msg_type {
            "ping" => {
                send_json(tx, json!({ "type": "pong" }));
            }

            "response.plugin_switch_account" => {
                if let Some(req_id) = payload.get("request_id").and_then(Value::as_str) {
                    let ok = payload
                        .get("success")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    self.resolve_pending_plugin_switch(req_id, ok).await;
                }
            }

            "request.get_accounts" => {
                let accounts = self
                    .inner
                    .account_store
                    .list_accounts(false)
                    .unwrap_or_default();
                let list: Vec<Value> = accounts
                    .into_iter()
                    .map(|acc| {
                        json!({
                            "id": acc.id,
                            "email": acc.email,
                            "name": acc.name.unwrap_or_default(),
                            "disabled": acc.disabled,
                            "subscription_tier": acc
                                .quota
                                .and_then(|q| q.subscription_tier)
                                .unwrap_or_default()
                        })
                    })
                    .collect();
                send_json(
                    tx,
                    json!({
                        "type": "response.accounts",
                        "payload": { "accounts": list }
                    }),
                );
            }

            "request.get_current_account" => {
                let cur_id = self.inner.account_store.current_account_id();
                let email = cur_id
                    .as_deref()
                    .and_then(|id| self.inner.account_store.load_account(id).ok())
                    .map(|a| a.email);
                send_json(
                    tx,
                    json!({
                        "type": "response.current_account",
                        "payload": {
                            "account_id": cur_id,
                            "email": email
                        }
                    }),
                );
            }

            "request.get_accounts_with_tokens" => {
                if !self.is_authorized(&payload).await {
                    send_json(
                        tx,
                        json!({
                            "type": "response.error",
                            "payload": {
                                "code": "UNAUTHORIZED",
                                "message": "Invalid auth_token"
                            }
                        }),
                    );
                    return;
                }
                let accounts = self
                    .inner
                    .account_store
                    .list_accounts(false)
                    .unwrap_or_default();
                let sanitized: Vec<Account> = accounts
                    .into_iter()
                    .map(|acc| acc.sanitized_for_export(false))
                    .collect();
                if let Ok(arr) = serde_json::to_value(&sanitized) {
                    send_json(
                        tx,
                        json!({
                            "type": "response.accounts_with_tokens",
                            "payload": { "accounts": arr }
                        }),
                    );
                }
            }

            "request.switch_account" => {
                let Some(acc_id) = payload
                    .get("account_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    send_json(
                        tx,
                        json!({
                            "type": "response.error",
                            "payload": {
                                "code": SwitchErrorCode::TargetInvalid.as_str(),
                                "message": "Missing account_id"
                            }
                        }),
                    );
                    return;
                };
                let target_raw = payload
                    .get("runtime_target")
                    .and_then(Value::as_str)
                    .unwrap_or("antigravity");
                let Some(client) = parse_launch_client(target_raw) else {
                    send_json(
                        tx,
                        json!({
                            "type": "response.error",
                            "payload": {
                                "code": SwitchErrorCode::TargetInvalid.as_str(),
                                "message": "Invalid runtime_target"
                            }
                        }),
                    );
                    return;
                };
                let launch = payload
                    .get("launch_on_switch")
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| self.inner.config_store.load().launch_on_switch);

                let req = SwitchRequest {
                    account_id: acc_id.to_string(),
                    client,
                    launch_after_switch: launch,
                    trigger_type: "manual".to_string(),
                    trigger_source: "ws".to_string(),
                    user_data_dir_override: None,
                    cli_working_dir: None,
                    auto_switch_meta: None,
                };
                match self.inner.switch_coordinator.switch_account(req).await {
                    Ok(res) => {
                        send_json(
                            tx,
                            json!({
                                "type": "response.success",
                                "payload": {
                                    "account_id": res.account.id,
                                    "email": res.account.email
                                }
                            }),
                        );
                        self.broadcast(
                            "event.account_switched",
                            json!({
                                "account_id": res.account.id,
                                "email": res.account.email
                            }),
                        )
                        .await;
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let code = err.code().map(ToString::to_string).unwrap_or_else(|| msg.clone());
                        send_json(
                            tx,
                            json!({
                                "type": "response.error",
                                "payload": {
                                    "code": code,
                                    "message": msg
                                }
                            }),
                        );
                    }
                }
            }

            "request.set_language" => {
                if let Some(lang) = payload
                    .get("language")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let lang_owned = lang.to_string();
                    let _ = self.inner.config_store.update(|c| {
                        c.language = lang_owned.clone();
                    });
                    self.broadcast(
                        "event.language_changed",
                        json!({ "language": lang_owned, "source": "ws" }),
                    )
                    .await;
                    send_json(
                        tx,
                        json!({
                            "type": "response.success",
                            "payload": { "language": lang }
                        }),
                    );
                }
            }

            "request.automation" => {
                self.handle_automation_request(&payload, tx).await;
            }

            other => {
                send_json(
                    tx,
                    json!({
                        "type": "response.error",
                        "payload": {
                            "code": "UNSUPPORTED_TYPE",
                            "message": format!("Unknown message type: {other}")
                        }
                    }),
                );
            }
        }
    }

    async fn handle_automation_request(
        &self,
        payload: &Map<String, Value>,
        tx: &mpsc::UnboundedSender<Message>,
    ) {
        let req_id = payload
            .get("requestId")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let token = payload
            .get("authToken")
            .and_then(Value::as_str)
            .unwrap_or("");
        let expected_token = self.auth_token().await;
        if expected_token.is_empty() || !constant_time_eq(token, &expected_token) {
            send_automation_error(tx, &req_id, "UNAUTHORIZED", "Invalid automation authToken");
            return;
        }

        let Some(cmd) = payload.get("command").and_then(Value::as_object) else {
            send_automation_error(tx, &req_id, "INVALID_REQUEST", "Missing command.operation");
            return;
        };
        let Some(op) = cmd.get("operation").and_then(Value::as_str) else {
            send_automation_error(tx, &req_id, "INVALID_REQUEST", "Missing command.operation");
            return;
        };

        match op {
            "health" => {
                send_automation_ok(
                    tx,
                    &req_id,
                    json!({
                        "connected": true,
                        "protocolVersion": 1,
                        "targets": [
                            { "id": "antigravity", "launch": "native" },
                            { "id": "antigravity_ide", "launch": "native" },
                            { "id": "cli", "launch": "terminal" }
                        ]
                    }),
                );
            }

            "platforms" => {
                send_automation_ok(
                    tx,
                    &req_id,
                    json!({
                        "platforms": ["antigravity", "antigravity_ide", "cli"]
                    }),
                );
            }

            "list" => {
                let accounts = self
                    .inner
                    .account_store
                    .list_accounts(false)
                    .unwrap_or_default();
                let cur_id = self.inner.account_store.current_account_id();
                let list: Vec<Value> = accounts
                    .into_iter()
                    .map(|acc| {
                        let tier = TierNormalizer::normalize(
                            acc.quota.as_ref().and_then(|q| q.subscription_tier.as_deref()),
                        );
                        let is_current = cur_id.as_deref() == Some(acc.id.as_str());
                        json!({
                            "id": acc.id,
                            "email": acc.email,
                            "name": acc.name.unwrap_or_default(),
                            "isCurrent": is_current,
                            "disabled": acc.disabled,
                            "pendingOAuth": acc.pending_oauth,
                            "tier": tier.label,
                            "lastUsed": acc.last_used
                        })
                    })
                    .collect();
                send_automation_ok(tx, &req_id, json!({ "accounts": list }));
            }

            "quota" => {
                let Some(acc_id) = cmd
                    .get("accountId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    send_automation_error(tx, &req_id, "MISSING_ACCOUNT_ID", "accountId is required");
                    return;
                };
                let do_refresh = cmd
                    .get("refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                let acc_result = if do_refresh {
                    self.inner
                        .quota_scheduler
                        .refresh_single_account(acc_id, true)
                        .await
                } else {
                    self.inner
                        .account_store
                        .load_account(acc_id)
                        .map_err(ServiceError::from)
                };

                match acc_result {
                    Ok(acc) => {
                        let projected = acc.quota.as_ref().map(QuotaProjection::effective_now);
                        let models: Vec<Value> = projected
                            .as_ref()
                            .map(|q| {
                                q.models
                                    .iter()
                                    .map(|m| {
                                        json!({
                                            "name": m.name,
                                            "percentage": m.percentage,
                                            "resetTime": m.reset_time
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let tier = TierNormalizer::normalize(
                            projected
                                .as_ref()
                                .and_then(|q| q.subscription_tier.as_deref()),
                        );
                        let is_forbidden =
                            projected.as_ref().map(|q| q.is_forbidden).unwrap_or(false);
                        let credits = projected
                            .as_ref()
                            .and_then(|q| q.total_available_credits())
                            .unwrap_or(0.0);

                        send_automation_ok(
                            tx,
                            &req_id,
                            json!({
                                "accountId": acc.id,
                                "email": acc.email,
                                "tier": tier.label,
                                "isForbidden": is_forbidden,
                                "credits": credits,
                                "models": models
                            }),
                        );
                    }
                    Err(err) => {
                        send_automation_error(tx, &req_id, "QUOTA_ERROR", &err.to_string());
                    }
                }
            }

            "switch" | "switch_and_start" => {
                let Some(acc_id) = cmd
                    .get("accountId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    send_automation_error(tx, &req_id, "MISSING_ACCOUNT_ID", "accountId is required");
                    return;
                };
                let platform_str = cmd
                    .get("platform")
                    .and_then(Value::as_str)
                    .unwrap_or("antigravity");
                let client =
                    parse_launch_client(platform_str).unwrap_or(AntigravityLaunchClient::Antigravity);
                let launch = op == "switch_and_start";

                let req = SwitchRequest {
                    account_id: acc_id.to_string(),
                    client,
                    launch_after_switch: launch,
                    trigger_type: "manual".to_string(),
                    trigger_source: "cli".to_string(),
                    user_data_dir_override: None,
                    cli_working_dir: None,
                    auto_switch_meta: None,
                };
                match self.inner.switch_coordinator.switch_account(req).await {
                    Ok(res) => {
                        let effect = if launch {
                            if client == AntigravityLaunchClient::Cli {
                                "cli_launch_dispatched"
                            } else {
                                "client_started"
                            }
                        } else {
                            "client_credentials_applied"
                        };
                        send_automation_ok(
                            tx,
                            &req_id,
                            json!({
                                "platform": launch_client_raw(client),
                                "accountId": res.account.id,
                                "email": res.account.email,
                                "effect": effect,
                                "warnings": res.warnings
                            }),
                        );
                    }
                    Err(err) => {
                        send_automation_error(tx, &req_id, "SWITCH_FAILED", &err.to_string());
                    }
                }
            }

            "t3_code_instances" => {
                let instances: Vec<Value> = self
                    .inner
                    .t3_code_integrator
                    .list_instances()
                    .into_iter()
                    .map(|i| {
                        json!({
                            "id": i.id,
                            "name": i.name,
                            "running": i.running
                        })
                    })
                    .collect();
                send_automation_ok(tx, &req_id, json!({ "instances": instances }));
            }

            "t3_code_providers" => {
                let providers: Vec<Value> = self
                    .inner
                    .t3_code_integrator
                    .list_providers()
                    .into_iter()
                    .map(|p| {
                        json!({
                            "instanceId": p.instance_id,
                            "driver": p.driver,
                            "boundAccountId": p.bound_account_id.unwrap_or_default()
                        })
                    })
                    .collect();
                send_automation_ok(tx, &req_id, json!({ "providers": providers }));
            }

            "t3_code_switch_provider" => {
                let Some(acc_id) = cmd
                    .get("accountId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    send_automation_error(tx, &req_id, "MISSING_ACCOUNT_ID", "accountId is required");
                    return;
                };
                let provider_id = cmd
                    .get("providerInstanceId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(T3CodeIntegrator::DEFAULT_PROVIDER_INSTANCE_ID);

                match self
                    .inner
                    .t3_code_integrator
                    .bind_account(acc_id, Some(provider_id))
                    .await
                {
                    Ok(applied) => {
                        let effect = if applied.live_updated {
                            "provider_account_applied_live"
                        } else {
                            "provider_binding_saved"
                        };
                        send_automation_ok(
                            tx,
                            &req_id,
                            json!({
                                "t3InstanceId": "default",
                                "driver": "antigravity",
                                "providerInstanceId": provider_id,
                                "accountId": acc_id,
                                "effect": effect,
                                "appliedLive": applied.live_updated,
                                "restartRequired": !applied.live_updated,
                                "running": applied.running
                            }),
                        );
                    }
                    Err(err) => {
                        send_automation_error(tx, &req_id, "T3_SWITCH_FAILED", &err.to_string());
                    }
                }
            }

            other => {
                send_automation_error(
                    tx,
                    &req_id,
                    "UNSUPPORTED_OPERATION",
                    &format!("Unsupported operation: {other}"),
                );
            }
        }
    }

    async fn is_authorized(&self, payload: &Map<String, Value>) -> bool {
        let token = payload
            .get("auth_token")
            .and_then(Value::as_str)
            .or_else(|| payload.get("authToken").and_then(Value::as_str));
        let Some(token) = token else {
            return false;
        };
        let expected = self.auth_token().await;
        !expected.is_empty() && constant_time_eq(token, &expected)
    }

    fn write_server_status(&self, port: u16, auth_token: &str) -> ServiceResult<()> {
        let status = ServerStatusFile {
            ws_port: i64::from(port),
            version: "1.0.0".to_string(),
            pid: std::process::id() as i32,
            started_at: Utc::now().timestamp(),
            auth_token: auth_token.to_string(),
            automation_version: 1,
            automation_switch_targets: vec![
                "antigravity".to_string(),
                "antigravity_ide".to_string(),
                "cli".to_string(),
            ],
            automation_query_targets: vec![
                "antigravity".to_string(),
                "antigravity_ide".to_string(),
                "cli".to_string(),
            ],
            automation_features: vec!["client_actions_v1".to_string()],
        };
        let data = to_pretty_sorted_json(&status).map_err(CoreError::from)?;
        write_atomic(&data, &self.inner.paths.server_status_file(), 0o600, false)
            .map_err(CoreError::from)?;
        Ok(())
    }
}

fn send_automation_ok(tx: &mpsc::UnboundedSender<Message>, req_id: &str, data: Value) {
    send_json(
        tx,
        json!({
            "type": "response.automation",
            "payload": {
                "version": 1,
                "requestId": req_id,
                "status": "ok",
                "data": data
            }
        }),
    );
}

fn send_automation_error(
    tx: &mpsc::UnboundedSender<Message>,
    req_id: &str,
    code: &str,
    message: &str,
) {
    send_json(
        tx,
        json!({
            "type": "response.automation",
            "payload": {
                "version": 1,
                "requestId": req_id,
                "status": "error",
                "code": code,
                "message": message
            }
        }),
    );
}

fn send_json(tx: &mpsc::UnboundedSender<Message>, obj: Value) {
    if let Ok(text) = serde_json::to_string(&obj) {
        let _ = tx.send(Message::Text(text));
    }
}

fn parse_launch_client(raw: &str) -> Option<AntigravityLaunchClient> {
    match raw {
        "antigravity" => Some(AntigravityLaunchClient::Antigravity),
        "antigravity_ide" => Some(AntigravityLaunchClient::AntigravityIde),
        "cli" => Some(AntigravityLaunchClient::Cli),
        _ => None,
    }
}

fn launch_client_raw(client: AntigravityLaunchClient) -> &'static str {
    match client {
        AntigravityLaunchClient::Antigravity => "antigravity",
        AntigravityLaunchClient::AntigravityIde => "antigravity_ide",
        AntigravityLaunchClient::Cli => "cli",
    }
}

pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::{ModelQuota, QuotaData};
    use antigravity_core::storage::{
        AccountGroupStore, GroupSettingsStore, InstanceRegistryStore, QuotaHistoryStore,
        WakeupAndHistoryStore,
    };
    use tokio::net::TcpStream;

    use crate::auth::GoogleOAuthService;
    use crate::proxy::ProxyManagementService;
    use crate::quota::{AgyCliQuotaFetcher, CloudCodeHttpClient};

    fn make_test_server(base_port: i32) -> (std::path::PathBuf, DataPaths, Arc<AccountStore>, LocalWebSocketServer) {
        let root = std::env::temp_dir().join(format!("agv-ws-e2e-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&root, None);
        paths.ensure_directories_exist().unwrap();

        let config_store = Arc::new(ConfigStore::new(paths.clone()));
        config_store
            .update(|c| {
                c.ws_enabled = true;
                c.ws_port = base_port;
            })
            .unwrap();

        let account_store = Arc::new(AccountStore::new(paths.clone(), None).unwrap());
        let instance_store = Arc::new(InstanceRegistryStore::new(paths.clone()).unwrap());
        let history_store = Arc::new(WakeupAndHistoryStore::new(paths.clone()).unwrap());
        let group_settings_store = Arc::new(GroupSettingsStore::new(paths.clone()));
        let account_group_store = Arc::new(AccountGroupStore::new(&paths).unwrap());
        let quota_history_store = Arc::new(QuotaHistoryStore::new(&paths).unwrap());

        let proxy_service = Arc::new(ProxyManagementService::new(
            paths.clone(),
            account_store.crypto().clone(),
            Arc::clone(&config_store),
            Arc::clone(&account_store),
        ));

        let switch_coordinator = Arc::new(AccountSwitchCoordinator::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            instance_store,
            history_store,
            Some(GoogleOAuthService::new()),
        ));

        let cloud_code = CloudCodeHttpClient::new();
        let agy_fetcher = Arc::new(AgyCliQuotaFetcher::new(
            paths.clone(),
            Arc::clone(&config_store),
            cloud_code.clone(),
        ));
        let quota_scheduler = Arc::new(QuotaRefreshScheduler::new(
            Arc::clone(&account_store),
            Arc::clone(&config_store),
            group_settings_store,
            account_group_store,
            quota_history_store,
            GoogleOAuthService::new(),
            agy_fetcher,
            cloud_code,
        ));

        let t3_integrator = Arc::new(
            T3CodeIntegrator::new(
                paths.clone(),
                account_store.crypto().clone(),
                Arc::clone(&account_store),
                proxy_service,
            )
            .with_state_dir_override(root.join("t3_userdata")),
        );

        let server = LocalWebSocketServer::new(
            paths.clone(),
            config_store,
            Arc::clone(&account_store),
            switch_coordinator,
            quota_scheduler,
            t3_integrator,
        );
        (root, paths, account_store, server)
    }

    async fn read_json_msg(
        ws: &mut tokio_tungstenite::WebSocketStream<TcpStream>,
    ) -> Value {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("ws read timeout")
            .expect("ws stream open")
            .expect("ws ok frame");
        serde_json::from_str(&msg.into_text().expect("text frame")).expect("valid json")
    }

    #[tokio::test]
    async fn test_local_ws_server_lifecycle_and_automation_e2e() {
        // Reserve an ephemeral port briefly to choose an unused base port for parallel test safety
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let base_port = probe.local_addr().unwrap().port() as i32;
        drop(probe);

        let (root, paths, account_store, server) = make_test_server(base_port);

        let mut acc = Account::new("ws-user@example.com");
        acc.name = Some("WS User".to_string());
        acc.egress_proxy_url = Some("http://secret:pass@1.2.3.4:8080".to_string());
        acc.account_password = Some("top-secret-pw".to_string());
        acc.quota = Some(QuotaData {
            models: vec![ModelQuota::new(
                "gemini-3.1-pro-high",
                None,
                85,
                "2099-01-01T00:00:00Z",
                None,
            )],
            subscription_tier: Some("G1_PRO_TIER".to_string()),
            ..QuotaData::default()
        });
        let saved = account_store.upsert_account(acc, true).unwrap();
        account_store.set_current_account(Some(&saved.id)).unwrap();

        let port = server.start().await.expect("start ws server");
        assert!(port >= 1024);
        assert_eq!(server.current_port().await, Some(port));

        // Verify server.json exists, 0o600, exact fields
        let status_path = paths.server_status_file();
        assert!(status_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&status_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let status: ServerStatusFile =
            serde_json::from_slice(&std::fs::read(&status_path).unwrap()).unwrap();
        assert_eq!(status.ws_port, i64::from(port));
        assert_eq!(status.version, "1.0.0");
        assert_eq!(status.pid, std::process::id() as i32);
        assert_eq!(status.auth_token.len(), 43); // 32 bytes base64url unpadded
        assert!(!status.auth_token.contains('='));
        assert_eq!(status.automation_version, 1);
        assert_eq!(
            status.automation_switch_targets,
            vec!["antigravity", "antigravity_ide", "cli"]
        );
        assert_eq!(
            status.automation_query_targets,
            vec!["antigravity", "antigravity_ide", "cli"]
        );
        assert_eq!(status.automation_features, vec!["client_actions_v1"]);

        // Connect WebSocket client
        let tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("tcp connect");
        let (mut ws, _) = tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}"), tcp)
            .await
            .expect("ws handshake");

        // 1. Initial event.ready
        let ready = read_json_msg(&mut ws).await;
        assert_eq!(ready["type"], "event.ready");
        assert_eq!(ready["payload"]["version"], "1.0.0");

        // 2. ping -> pong
        ws.send(Message::Text(json!({ "type": "ping" }).to_string()))
            .await
            .unwrap();
        let pong = read_json_msg(&mut ws).await;
        assert_eq!(pong["type"], "pong");

        // 3. request.automation with bad token -> UNAUTHORIZED
        ws.send(Message::Text(
            json!({
                "type": "request.automation",
                "payload": {
                    "version": 1,
                    "requestId": "req-unauth",
                    "authToken": "wrong-token",
                    "command": { "operation": "health" }
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();
        let unauth = read_json_msg(&mut ws).await;
        assert_eq!(unauth["type"], "response.automation");
        assert_eq!(unauth["payload"]["requestId"], "req-unauth");
        assert_eq!(unauth["payload"]["status"], "error");
        assert_eq!(unauth["payload"]["code"], "UNAUTHORIZED");

        // 4. request.automation: health
        ws.send(Message::Text(
            json!({
                "type": "request.automation",
                "payload": {
                    "version": 1,
                    "requestId": "req-health",
                    "authToken": status.auth_token,
                    "command": { "operation": "health" }
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();
        let health = read_json_msg(&mut ws).await;
        assert_eq!(health["type"], "response.automation");
        assert_eq!(health["payload"]["version"], 1);
        assert_eq!(health["payload"]["requestId"], "req-health");
        assert_eq!(health["payload"]["status"], "ok");
        assert_eq!(health["payload"]["data"]["connected"], true);
        assert_eq!(health["payload"]["data"]["protocolVersion"], 1);
        assert_eq!(
            health["payload"]["data"]["targets"].as_array().unwrap().len(),
            3
        );

        // 5. request.automation: platforms
        ws.send(Message::Text(
            json!({
                "type": "request.automation",
                "payload": {
                    "version": 1,
                    "requestId": "req-platforms",
                    "authToken": status.auth_token,
                    "command": { "operation": "platforms" }
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();
        let platforms = read_json_msg(&mut ws).await;
        assert_eq!(platforms["payload"]["status"], "ok");
        assert_eq!(
            platforms["payload"]["data"]["platforms"],
            json!(["antigravity", "antigravity_ide", "cli"])
        );

        // 6. request.automation: list
        ws.send(Message::Text(
            json!({
                "type": "request.automation",
                "payload": {
                    "version": 1,
                    "requestId": "req-list",
                    "authToken": status.auth_token,
                    "command": { "operation": "list", "platform": "antigravity" }
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();
        let list_resp = read_json_msg(&mut ws).await;
        assert_eq!(list_resp["payload"]["status"], "ok");
        let accs = list_resp["payload"]["data"]["accounts"].as_array().unwrap();
        assert_eq!(accs.len(), 1);
        assert_eq!(accs[0]["id"], saved.id);
        assert_eq!(accs[0]["email"], "ws-user@example.com");
        assert_eq!(accs[0]["isCurrent"], true);
        assert_eq!(accs[0]["tier"], "PRO");

        // 7. request.automation: quota (cached)
        ws.send(Message::Text(
            json!({
                "type": "request.automation",
                "payload": {
                    "version": 1,
                    "requestId": "req-quota",
                    "authToken": status.auth_token,
                    "command": { "operation": "quota", "accountId": saved.id, "refresh": false }
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();
        let quota_resp = read_json_msg(&mut ws).await;
        assert_eq!(quota_resp["payload"]["status"], "ok");
        assert_eq!(quota_resp["payload"]["data"]["tier"], "PRO");
        assert_eq!(
            quota_resp["payload"]["data"]["models"][0]["percentage"],
            85
        );

        // 8. request.get_accounts_with_tokens redacts sensitive notes & egress_proxy_url
        ws.send(Message::Text(
            json!({
                "type": "request.get_accounts_with_tokens",
                "payload": { "auth_token": status.auth_token }
            })
            .to_string(),
        ))
        .await
        .unwrap();
        let tok_resp = read_json_msg(&mut ws).await;
        assert_eq!(tok_resp["type"], "response.accounts_with_tokens");
        let exported = &tok_resp["payload"]["accounts"][0];
        assert_eq!(exported["email"], "ws-user@example.com");
        assert!(exported.get("egress_proxy_url").is_none());
        assert!(exported.get("account_password").is_none());

        // 9. Seamless plugin switch roundtrip
        let server_bg = server.clone();
        let acc_clone = saved.clone();
        let switch_task = tokio::spawn(async move {
            server_bg
                .request_seamless_plugin_switch(&acc_clone, "manual", "ui")
                .await
        });
        let plugin_evt = read_json_msg(&mut ws).await;
        assert_eq!(plugin_evt["type"], "event.plugin_switch_account");
        assert_eq!(plugin_evt["payload"]["target_email"], "ws-user@example.com");
        let plugin_req_id = plugin_evt["payload"]["request_id"]
            .as_str()
            .unwrap()
            .to_string();
        ws.send(Message::Text(
            json!({
                "type": "response.plugin_switch_account",
                "payload": { "request_id": plugin_req_id, "success": true }
            })
            .to_string(),
        ))
        .await
        .unwrap();
        assert!(switch_task.await.unwrap());

        // 10. stop() removes server.json
        server.stop().await;
        assert!(server.current_port().await.is_none());
        assert!(!status_path.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
