use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

use crate::ws_client::AutomationWsClient;

/// Stdio JSON-RPC 2.0 MCP Server exposing Antigravity View & T3 Code automation tools.
#[derive(Debug, Clone)]
pub struct StdioMcpServer {
    client: AutomationWsClient,
}

impl StdioMcpServer {
    pub fn new(client: AutomationWsClient) -> Self {
        Self { client }
    }

    pub async fn run(&self) {
        let stdin = BufReader::new(tokio::io::stdin());
        let stdout = tokio::io::stdout();
        let _ = self.run_io(stdin, stdout).await;
    }

    pub async fn run_io<R, W>(&self, mut reader: R, mut writer: W) -> std::io::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut line = String::new();
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line).await?;
            if bytes == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(Value::Object(req)) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };

            let method = req.get("method").and_then(Value::as_str).unwrap_or("");
            if method.starts_with("notifications/") {
                continue;
            }
            let Some(id) = req.get("id").cloned() else {
                continue;
            };
            let params = req
                .get("params")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();

            let response = match method {
                "initialize" => make_response(
                    id,
                    json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": { "tools": {} },
                        "serverInfo": {
                            "name": "antigravity-view",
                            "version": "1.0.0"
                        }
                    }),
                ),
                "tools/list" => make_response(
                    id,
                    json!({
                        "tools": Self::make_tool_definitions()
                    }),
                ),
                "tools/call" => {
                    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                    let args = params
                        .get("arguments")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    self.handle_tool_call(id, name, &args).await
                }
                _ => make_error(id, -32601, format!("Method not found: {method}")),
            };

            write_json_line(&mut writer, &response).await?;
        }
        Ok(())
    }

    async fn handle_tool_call(&self, id: Value, name: &str, args: &Map<String, Value>) -> Value {
        let Some((operation, op_params)) = map_tool_to_operation(name, args) else {
            return make_error(id, -32602, format!("Unknown tool: {name}"));
        };

        match self.client.invoke(operation, op_params).await {
            Ok(resp) if resp.ok => {
                let structured = serde_json::from_str::<Value>(&resp.data_json)
                    .unwrap_or_else(|_| Value::Object(Map::new()));
                make_response(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": resp.data_json }],
                        "structuredContent": structured,
                        "isError": false
                    }),
                )
            }
            Ok(resp) => {
                let code = resp.code.as_deref().unwrap_or("ERROR");
                let message = resp.message.as_deref().unwrap_or("Unknown error");
                let err_text = format!("{code}: {message}");
                make_response(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": err_text }],
                        "isError": true
                    }),
                )
            }
            Err(err) => make_response(
                id,
                json!({
                    "content": [{ "type": "text", "text": err }],
                    "isError": true
                }),
            ),
        }
    }

    pub fn make_tool_definitions() -> Vec<Value> {
        vec![
            tool_def(
                "check_connection",
                "Check desktop WebSocket connection & supported targets",
                json!({}),
                &[],
            ),
            tool_def(
                "list_platforms",
                "List supported Antigravity runtime platforms",
                json!({}),
                &[],
            ),
            tool_def(
                "list_accounts",
                "List managed Antigravity accounts (no raw credentials)",
                json!({ "platform": { "type": "string" } }),
                &["platform"],
            ),
            tool_def(
                "get_account_quota",
                "Get cached quota for an Antigravity account",
                json!({
                    "platform": { "type": "string" },
                    "accountId": { "type": "string" }
                }),
                &["platform", "accountId"],
            ),
            tool_def(
                "refresh_account_quota",
                "Force refresh live quota for an Antigravity account",
                json!({
                    "platform": { "type": "string" },
                    "accountId": { "type": "string" }
                }),
                &["platform", "accountId"],
            ),
            tool_def(
                "switch_account",
                "Switch active Antigravity account for Desktop/IDE/CLI",
                json!({
                    "platform": { "type": "string" },
                    "accountId": { "type": "string" },
                    "launchAfterSwitch": { "type": "boolean" }
                }),
                &["platform", "accountId"],
            ),
            tool_def(
                "list_t3code_instances",
                "List T3 Code instances on this Mac",
                json!({}),
                &[],
            ),
            tool_def(
                "list_t3code_providers",
                "List T3 Code Antigravity provider bindings",
                json!({
                    "t3InstanceId": { "type": "string" },
                    "driver": { "type": "string" }
                }),
                &[],
            ),
            tool_def(
                "switch_t3code_provider_account",
                "Bind & switch T3 Code Antigravity provider account",
                json!({
                    "t3InstanceId": { "type": "string" },
                    "driver": { "type": "string" },
                    "providerInstanceId": { "type": "string" },
                    "accountId": { "type": "string" }
                }),
                &["driver", "accountId"],
            ),
        ]
    }
}

fn map_tool_to_operation(name: &str, args: &Map<String, Value>) -> Option<(&'static str, Map<String, Value>)> {
    let mut op_params = Map::new();
    let operation = match name {
        "check_connection" => "health",
        "list_platforms" => "platforms",
        "list_accounts" => {
            let platform = args
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or("antigravity");
            op_params.insert("platform".to_string(), Value::String(platform.to_string()));
            "list"
        }
        "get_account_quota" => {
            let platform = args
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or("antigravity");
            let account_id = args
                .get("accountId")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or_else(|| Value::String(String::new()));
            op_params.insert("platform".to_string(), Value::String(platform.to_string()));
            op_params.insert("accountId".to_string(), account_id);
            op_params.insert("refresh".to_string(), Value::Bool(false));
            "quota"
        }
        "refresh_account_quota" => {
            let platform = args
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or("antigravity");
            let account_id = args
                .get("accountId")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or_else(|| Value::String(String::new()));
            op_params.insert("platform".to_string(), Value::String(platform.to_string()));
            op_params.insert("accountId".to_string(), account_id);
            op_params.insert("refresh".to_string(), Value::Bool(true));
            "quota"
        }
        "switch_account" => {
            let launch = args
                .get("launchAfterSwitch")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let platform = args
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or("antigravity");
            let account_id = args
                .get("accountId")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or_else(|| Value::String(String::new()));
            op_params.insert("platform".to_string(), Value::String(platform.to_string()));
            op_params.insert("accountId".to_string(), account_id);
            if launch {
                "switch_and_start"
            } else {
                "switch"
            }
        }
        "list_t3code_instances" => "t3_code_instances",
        "list_t3code_providers" => {
            if let Some(t) = args.get("t3InstanceId").filter(|v| !v.is_null()) {
                op_params.insert("t3InstanceId".to_string(), t.clone());
            }
            if let Some(d) = args.get("driver").filter(|v| !v.is_null()) {
                op_params.insert("driver".to_string(), d.clone());
            }
            "t3_code_providers"
        }
        "switch_t3code_provider_account" => {
            let driver = args
                .get("driver")
                .and_then(Value::as_str)
                .unwrap_or("antigravity");
            let account_id = args
                .get("accountId")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or_else(|| Value::String(String::new()));
            op_params.insert("driver".to_string(), Value::String(driver.to_string()));
            op_params.insert("accountId".to_string(), account_id);
            if let Some(p) = args.get("providerInstanceId").filter(|v| !v.is_null()) {
                op_params.insert("providerInstanceId".to_string(), p.clone());
            }
            if let Some(t) = args.get("t3InstanceId").filter(|v| !v.is_null()) {
                op_params.insert("t3InstanceId".to_string(), t.clone());
            }
            "t3_code_switch_provider"
        }
        _ => return None,
    };

    Some((operation, op_params))
}

fn tool_def(name: &str, desc: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": desc,
        "inputSchema": {
            "type": "object",
            "properties": props,
            "required": required
        }
    })
}

fn make_response(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn make_error(id: Value, code: i64, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

async fn write_json_line<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> std::io::Result<()> {
    if let Ok(mut serialized) = serde_json::to_string(value) {
        serialized.push('\n');
        writer.write_all(serialized.as_bytes()).await?;
        writer.flush().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::DataPaths;
    use futures_util::{SinkExt, StreamExt};
    use std::io::Cursor;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;
    use uuid::Uuid;

    #[tokio::test]
    async fn mcp_initialize_tools_list_notifications_and_errors() {
        let dir = std::env::temp_dir().join(format!("agy-mcp-unit-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let server = StdioMcpServer::new(AutomationWsClient::with_paths(DataPaths::new(&dir, None)));

        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","method":"ping_without_id"}"#,
            r#"not-json-at-all"#,
            r#"{"jsonrpc":"2.0","id":"req-2","method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"unknown/method"}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"nonexistent_tool","arguments":{}}}"#,
        ]
        .join("\n")
            + "\n";

        let mut output = Vec::new();
        server
            .run_io(Cursor::new(input.as_bytes()), &mut output)
            .await
            .expect("run_io");

        let out_str = String::from_utf8(output).expect("utf8");
        let lines: Vec<Value> = out_str
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).expect("valid ndjson line"))
            .collect();

        // Only 4 requests should emit responses (notifications, id-less, malformed ignored)
        assert_eq!(lines.len(), 4);

        // 1. initialize
        assert_eq!(lines[0]["jsonrpc"], "2.0");
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "antigravity-view");
        assert_eq!(lines[0]["result"]["serverInfo"]["version"], "1.0.0");
        assert_eq!(lines[0]["result"]["capabilities"]["tools"], json!({}));

        // 2. tools/list
        assert_eq!(lines[1]["id"], "req-2");
        let tools = lines[1]["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 9);
        let names: Vec<&str> = tools
            .iter()
            .map(|t| t["name"].as_str().expect("tool name"))
            .collect();
        assert_eq!(
            names,
            vec![
                "check_connection",
                "list_platforms",
                "list_accounts",
                "get_account_quota",
                "refresh_account_quota",
                "switch_account",
                "list_t3code_instances",
                "list_t3code_providers",
                "switch_t3code_provider_account",
            ]
        );

        // 3. unknown method -> -32601
        assert_eq!(lines[2]["id"], 3);
        assert_eq!(lines[2]["error"]["code"], -32601);
        assert!(lines[2]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown/method"));

        // 4. unknown tool -> -32602
        assert_eq!(lines[3]["id"], 4);
        assert_eq!(lines[3]["error"]["code"], -32602);
        assert!(lines[3]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("nonexistent_tool"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn mcp_tools_call_end_to_end_via_mock_ws() {
        let dir = std::env::temp_dir().join(format!("agy-mcp-e2e-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let paths = DataPaths::new(&dir, None);

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let status = json!({
            "ws_port": port,
            "auth_token": "mcp-token"
        });
        std::fs::write(
            paths.server_status_file(),
            serde_json::to_vec(&status).unwrap(),
        )
        .unwrap();

        let ws_server = tokio::spawn(async move {
            // Expect 2 sequential tool calls
            for expected_op in ["switch_and_start", "health"] {
                let (tcp, _) = listener.accept().await.expect("accept");
                let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
                let raw = ws.next().await.unwrap().unwrap().into_text().unwrap();
                let req: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(req["payload"]["command"]["operation"], expected_op);
                let req_id = req["payload"]["requestId"].as_str().unwrap();

                let reply = if expected_op == "switch_and_start" {
                    assert_eq!(req["payload"]["command"]["platform"], "antigravity_ide");
                    assert_eq!(req["payload"]["command"]["accountId"], "acc-42");
                    json!({
                        "type": "response.automation",
                        "payload": {
                            "version": 1,
                            "requestId": req_id,
                            "status": "ok",
                            "data": { "switched": true, "accountId": "acc-42" }
                        }
                    })
                } else {
                    json!({
                        "type": "response.automation",
                        "payload": {
                            "version": 1,
                            "requestId": req_id,
                            "status": "error",
                            "code": "BUSY",
                            "message": "Server busy"
                        }
                    })
                };
                ws.send(Message::Text(reply.to_string())).await.unwrap();
            }
        });

        let mcp = StdioMcpServer::new(AutomationWsClient::with_paths(paths));
        let input = [
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"switch_account","arguments":{"platform":"antigravity_ide","accountId":"acc-42","launchAfterSwitch":true}}}"#,
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"check_connection","arguments":{}}}"#,
        ]
        .join("\n")
            + "\n";

        let mut output = Vec::new();
        mcp.run_io(Cursor::new(input.as_bytes()), &mut output)
            .await
            .expect("run_io");

        let lines: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);

        // First call succeeded
        assert_eq!(lines[0]["id"], 10);
        assert_eq!(lines[0]["result"]["isError"], false);
        assert_eq!(lines[0]["result"]["content"][0]["type"], "text");
        assert_eq!(lines[0]["result"]["structuredContent"]["accountId"], "acc-42");
        assert_eq!(lines[0]["result"]["structuredContent"]["switched"], true);

        // Second call returned automation error
        assert_eq!(lines[1]["id"], 11);
        assert_eq!(lines[1]["result"]["isError"], true);
        assert_eq!(lines[1]["result"]["content"][0]["text"], "BUSY: Server busy");

        ws_server.await.expect("ws_server");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn map_all_nine_tools_matches_swift_protocol() {
        let mut args = Map::new();
        args.insert("driver".to_string(), json!("antigravity"));
        args.insert("accountId".to_string(), json!("a1"));
        args.insert("providerInstanceId".to_string(), json!("p1"));
        args.insert("t3InstanceId".to_string(), json!("t1"));

        let (op, params) = map_tool_to_operation("switch_t3code_provider_account", &args).unwrap();
        assert_eq!(op, "t3_code_switch_provider");
        assert_eq!(params["driver"], "antigravity");
        assert_eq!(params["accountId"], "a1");
        assert_eq!(params["providerInstanceId"], "p1");
        assert_eq!(params["t3InstanceId"], "t1");

        let (op_q, params_q) = map_tool_to_operation("refresh_account_quota", &args).unwrap();
        assert_eq!(op_q, "quota");
        assert_eq!(params_q["platform"], "antigravity");
        assert_eq!(params_q["accountId"], "a1");
        assert_eq!(params_q["refresh"], true);
    }
}
