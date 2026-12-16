use std::time::Duration;

use antigravity_core::DataPaths;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// Local automation WebSocket server status persisted in `<dataDir>/server.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStatusFile {
    pub ws_port: i64,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub pid: i32,
    #[serde(default)]
    pub started_at: i64,
    pub auth_token: String,
    #[serde(default)]
    pub automation_version: i32,
    #[serde(default)]
    pub automation_switch_targets: Vec<String>,
    #[serde(default)]
    pub automation_query_targets: Vec<String>,
    #[serde(default)]
    pub automation_features: Vec<String>,
}

/// Decoded response returned from `response.automation` v1 frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationWsResponse {
    pub ok: bool,
    pub code: Option<String>,
    pub message: Option<String>,
    pub data_json: String,
}

/// Client speaking `request.automation` v1 over `ws://127.0.0.1:<ws_port>` authenticated by `<dataDir>/server.json`.
#[derive(Debug, Clone)]
pub struct AutomationWsClient {
    paths: DataPaths,
}

impl Default for AutomationWsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationWsClient {
    pub fn new() -> Self {
        Self::with_paths(DataPaths::resolve())
    }

    pub fn with_paths(paths: DataPaths) -> Self {
        Self { paths }
    }

    pub fn read_server_status(&self) -> Result<ServerStatusFile, String> {
        let status_path = self.paths.server_status_file();
        if !status_path.exists() {
            return Err(format!(
                "Antigravity View 桌面端未运行（未找到 {}）",
                status_path.display()
            ));
        }
        let data = std::fs::read(&status_path)
            .map_err(|e| format!("读取 {} 失败: {e}", status_path.display()))?;
        serde_json::from_slice(&data)
            .map_err(|e| format!("解析 {} 失败: {e}", status_path.display()))
    }

    pub async fn invoke(
        &self,
        operation: &str,
        params: Map<String, Value>,
    ) -> Result<AutomationWsResponse, String> {
        self.invoke_with_timeout(operation, params, DEFAULT_REQUEST_TIMEOUT)
            .await
    }

    pub async fn invoke_with_timeout(
        &self,
        operation: &str,
        mut params: Map<String, Value>,
        timeout: Duration,
    ) -> Result<AutomationWsResponse, String> {
        let status = self.read_server_status()?;
        let port = u16::try_from(status.ws_port)
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| "无效的 WebSocket 端口".to_string())?;

        // Connect directly to loopback TCP bypassing any system HTTP/SOCKS proxies.
        let connect_timeout = DEFAULT_CONNECT_TIMEOUT.min(timeout);
        let ws_url = format!("ws://127.0.0.1:{port}");
        let mut ws_stream = tokio::time::timeout(connect_timeout, async {
            let tcp = TcpStream::connect(("127.0.0.1", port))
                .await
                .map_err(|e| format!("无法连接本地自动化服务 (127.0.0.1:{port}): {e}"))?;
            let (stream, _) = tokio_tungstenite::client_async(&ws_url, tcp)
                .await
                .map_err(|e| format!("WebSocket 握手失败 ({ws_url}): {e}"))?;
            Ok::<_, String>(stream)
        })
        .await
        .map_err(|_| {
            format!(
                "连接本地自动化服务超时 ({}s)",
                connect_timeout.as_secs().max(1)
            )
        })??;

        let req_id = Uuid::new_v4().to_string();
        params.insert("operation".to_string(), Value::String(operation.to_string()));
        let frame = serde_json::json!({
            "type": "request.automation",
            "payload": {
                "version": 1,
                "requestId": req_id,
                "authToken": status.auth_token,
                "command": Value::Object(params),
            }
        });
        let req_text = serde_json::to_string(&frame).map_err(|e| e.to_string())?;

        let deadline = Instant::now() + timeout;
        tokio::time::timeout_at(deadline, ws_stream.send(Message::Text(req_text)))
            .await
            .map_err(|_| format!("自动化请求超时 ({}s)", timeout.as_secs()))?
            .map_err(|e| format!("发送自动化请求失败: {e}"))?;

        while Instant::now() < deadline {
            let next_msg = match tokio::time::timeout_at(deadline, ws_stream.next()).await {
                Ok(msg) => msg,
                Err(_) => return Err(format!("自动化请求超时 ({}s)", timeout.as_secs())),
            };

            let msg = match next_msg {
                Some(Ok(m)) => m,
                Some(Err(e)) => return Err(format!("WebSocket 接收失败: {e}")),
                None => return Err("WebSocket 连接已关闭".to_string()),
            };

            let text = match msg {
                Message::Text(s) => s,
                Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                Message::Ping(payload) => {
                    let _ = ws_stream.send(Message::Pong(payload)).await;
                    continue;
                }
                Message::Pong(_) | Message::Frame(_) => continue,
                Message::Close(_) => return Err("WebSocket 连接已关闭".to_string()),
            };

            let Ok(obj) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if obj.get("type").and_then(Value::as_str) != Some("response.automation") {
                continue;
            }
            let Some(payload) = obj.get("payload").and_then(Value::as_object) else {
                continue;
            };
            if payload.get("requestId").and_then(Value::as_str) != Some(req_id.as_str()) {
                continue;
            }

            let _ = ws_stream.close(None).await;

            let st = payload
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("error");
            if st == "ok" {
                let data_val = payload
                    .get("data")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                let data_json =
                    serde_json::to_string_pretty(&data_val).unwrap_or_else(|_| "{}".to_string());
                return Ok(AutomationWsResponse {
                    ok: true,
                    code: None,
                    message: None,
                    data_json,
                });
            }

            return Ok(AutomationWsResponse {
                ok: false,
                code: payload
                    .get("code")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                message: payload
                    .get("message")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                data_json: "{}".to_string(),
            });
        }

        Err(format!("自动化请求超时 ({}s)", timeout.as_secs()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tokio::net::TcpListener;

    fn temp_paths(prefix: &str) -> (PathBuf, DataPaths) {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let paths = DataPaths::new(&dir, None);
        (dir, paths)
    }

    fn write_status(paths: &DataPaths, port: i64, token: &str) {
        let status = serde_json::json!({
            "ws_port": port,
            "version": "1.0.0",
            "pid": 1234,
            "started_at": 1_700_000_000,
            "auth_token": token,
            "automation_version": 1,
            "automation_switch_targets": ["antigravity", "antigravity_ide", "cli"],
            "automation_query_targets": ["antigravity", "antigravity_ide", "cli"],
            "automation_features": ["client_actions_v1"]
        });
        std::fs::write(
            paths.server_status_file(),
            serde_json::to_vec_pretty(&status).expect("serialize status"),
        )
        .expect("write server.json");
    }

    #[test]
    fn missing_server_json_returns_clear_error() {
        let (dir, paths) = temp_paths("agy-cli-missing");
        let client = AutomationWsClient::with_paths(paths);
        let err = client.read_server_status().expect_err("should fail");
        assert!(err.contains("Antigravity View 桌面端未运行"));
        assert!(err.contains("server.json"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn invalid_ws_port_is_rejected() {
        let (dir, paths) = temp_paths("agy-cli-badport");
        write_status(&paths, 0, "tok");
        let client = AutomationWsClient::with_paths(paths);
        let err = client
            .invoke("health", Map::new())
            .await
            .expect_err("port 0 should fail");
        assert_eq!(err, "无效的 WebSocket 端口");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn mock_ws_roundtrip_ok_and_ignores_unrelated_frames() {
        let (dir, paths) = temp_paths("agy-cli-ws-ok");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        let expected_token = "secret-test-token";
        write_status(&paths, i64::from(port), expected_token);

        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut ws = tokio_tungstenite::accept_async(tcp)
                .await
                .expect("ws accept");
            let first = ws.next().await.expect("msg").expect("ok msg");
            let text = first.into_text().expect("text frame");
            let req: Value = serde_json::from_str(&text).expect("parse req");

            assert_eq!(req["type"], "request.automation");
            assert_eq!(req["payload"]["version"], 1);
            assert_eq!(req["payload"]["authToken"], expected_token);
            assert_eq!(req["payload"]["command"]["operation"], "list");
            assert_eq!(req["payload"]["command"]["platform"], "antigravity");

            let req_id = req["payload"]["requestId"]
                .as_str()
                .expect("requestId")
                .to_string();

            // 1. Send unrelated broadcast event
            let broadcast = serde_json::json!({
                "type": "event.account_switched",
                "payload": { "account_id": "acc-1" }
            });
            ws.send(Message::Text(broadcast.to_string()))
                .await
                .expect("send broadcast");

            // 2. Send response with wrong requestId
            let wrong = serde_json::json!({
                "type": "response.automation",
                "payload": {
                    "version": 1,
                    "requestId": "different-id",
                    "status": "ok",
                    "data": { "wrong": true }
                }
            });
            ws.send(Message::Text(wrong.to_string()))
                .await
                .expect("send wrong");

            // 3. Send matching response
            let ok = serde_json::json!({
                "type": "response.automation",
                "payload": {
                    "version": 1,
                    "requestId": req_id,
                    "status": "ok",
                    "data": { "z_key": 1, "a_key": "hello" }
                }
            });
            ws.send(Message::Text(ok.to_string()))
                .await
                .expect("send ok");
        });

        let client = AutomationWsClient::with_paths(paths);
        let mut params = Map::new();
        params.insert(
            "platform".to_string(),
            Value::String("antigravity".to_string()),
        );
        let resp = client.invoke("list", params).await.expect("invoke ok");

        assert!(resp.ok);
        assert!(resp.code.is_none());
        assert!(resp.message.is_none());
        let parsed: Value = serde_json::from_str(&resp.data_json).expect("valid json");
        assert_eq!(parsed["a_key"], "hello");
        assert_eq!(parsed["z_key"], 1);
        // Sorted keys: a_key before z_key
        assert!(resp.data_json.find("a_key").unwrap() < resp.data_json.find("z_key").unwrap());

        server.await.expect("server task");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn mock_ws_roundtrip_error_response() {
        let (dir, paths) = temp_paths("agy-cli-ws-err");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        write_status(&paths, i64::from(port), "tok-err");

        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut ws = tokio_tungstenite::accept_async(tcp)
                .await
                .expect("ws accept");
            let first = ws.next().await.expect("msg").expect("ok msg");
            let req: Value = serde_json::from_str(&first.into_text().unwrap()).unwrap();
            let req_id = req["payload"]["requestId"].as_str().unwrap();

            let err_frame = serde_json::json!({
                "type": "response.automation",
                "payload": {
                    "version": 1,
                    "requestId": req_id,
                    "status": "error",
                    "code": "UNAUTHORIZED",
                    "message": "Invalid authToken"
                }
            });
            ws.send(Message::Text(err_frame.to_string()))
                .await
                .expect("send err");
        });

        let client = AutomationWsClient::with_paths(paths);
        let resp = client
            .invoke("health", Map::new())
            .await
            .expect("invoke returned error response");
        assert!(!resp.ok);
        assert_eq!(resp.code.as_deref(), Some("UNAUTHORIZED"));
        assert_eq!(resp.message.as_deref(), Some("Invalid authToken"));
        assert_eq!(resp.data_json, "{}");

        server.await.expect("server task");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn mock_ws_request_timeout() {
        let (dir, paths) = temp_paths("agy-cli-ws-timeout");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        write_status(&paths, i64::from(port), "tok-timeout");

        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut ws = tokio_tungstenite::accept_async(tcp)
                .await
                .expect("ws accept");
            let _ = ws.next().await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        });

        let client = AutomationWsClient::with_paths(paths);
        let err = client
            .invoke_with_timeout("health", Map::new(), Duration::from_millis(120))
            .await
            .expect_err("should timeout");
        assert!(err.contains("自动化请求超时"));

        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
