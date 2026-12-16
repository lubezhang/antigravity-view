mod mcp_server;
mod ws_client;

use std::io::Write;
use std::process::ExitCode;

use serde_json::{json, Map, Value};

use crate::mcp_server::StdioMcpServer;
use crate::ws_client::AutomationWsClient;

const SKILL_TEXT: &str = "\
# Antigravity View CLI & MCP Skill
- Run `antigravity-view-cli doctor --json` to verify connection to Antigravity View.app.
- Run `antigravity-view-cli account list antigravity --json` to inspect accounts.
- Run `antigravity-view-cli account quota antigravity <account_id> --refresh --json` to refresh quota.
- Run `antigravity-view-cli account switch antigravity <account_id> --launch --json` to switch accounts.
- Run `antigravity-view-cli mcp` to expose stdio MCP tools to AI agents.";

const USAGE_TEXT: &str = "\
Usage: antigravity-view-cli [--json] <command>
  doctor
  account platforms
  account list <antigravity|antigravity_ide|cli>
  account quota <target> <account_id> [--refresh]
  account switch <target> <account_id> [--launch]
  t3code instances | providers | switch <driver> <account_id>
  mcp
  skill";

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedCommand {
    Usage,
    Mcp,
    Skill,
    Invoke {
        operation: &'static str,
        params: Map<String, Value>,
    },
}

fn parse_args(raw_args: &[String]) -> (bool, ParsedCommand) {
    let json_output = raw_args.iter().any(|a| a == "--json");
    let args: Vec<&str> = raw_args
        .iter()
        .map(String::as_str)
        .filter(|&a| a != "--json")
        .collect();

    let Some(&cmd) = args.first() else {
        return (json_output, ParsedCommand::Usage);
    };

    let parsed = match cmd {
        "mcp" => ParsedCommand::Mcp,
        "skill" => ParsedCommand::Skill,
        "doctor" => ParsedCommand::Invoke {
            operation: "health",
            params: Map::new(),
        },
        "account" => {
            if args.len() < 2 {
                ParsedCommand::Usage
            } else {
                match args[1] {
                    "platforms" => ParsedCommand::Invoke {
                        operation: "platforms",
                        params: Map::new(),
                    },
                    "list" => {
                        let platform = args.get(2).copied().unwrap_or("antigravity");
                        let mut params = Map::new();
                        params.insert(
                            "platform".to_string(),
                            Value::String(platform.to_string()),
                        );
                        ParsedCommand::Invoke {
                            operation: "list",
                            params,
                        }
                    }
                    "quota" => {
                        let refresh = args[2..].contains(&"--refresh");
                        let pos: Vec<&str> = args[2..]
                            .iter()
                            .copied()
                            .filter(|&a| a != "--refresh")
                            .collect();
                        if pos.len() < 2 {
                            ParsedCommand::Usage
                        } else {
                            let mut params = Map::new();
                            params.insert(
                                "platform".to_string(),
                                Value::String(pos[0].to_string()),
                            );
                            params.insert(
                                "accountId".to_string(),
                                Value::String(pos[1].to_string()),
                            );
                            params.insert("refresh".to_string(), Value::Bool(refresh));
                            ParsedCommand::Invoke {
                                operation: "quota",
                                params,
                            }
                        }
                    }
                    "switch" => {
                        let launch = args[2..].contains(&"--launch");
                        let pos: Vec<&str> = args[2..]
                            .iter()
                            .copied()
                            .filter(|&a| a != "--launch")
                            .collect();
                        if pos.len() < 2 {
                            ParsedCommand::Usage
                        } else {
                            let op = if launch { "switch_and_start" } else { "switch" };
                            let mut params = Map::new();
                            params.insert(
                                "platform".to_string(),
                                Value::String(pos[0].to_string()),
                            );
                            params.insert(
                                "accountId".to_string(),
                                Value::String(pos[1].to_string()),
                            );
                            ParsedCommand::Invoke {
                                operation: op,
                                params,
                            }
                        }
                    }
                    _ => ParsedCommand::Usage,
                }
            }
        }
        "t3code" => {
            if args.len() < 2 {
                ParsedCommand::Usage
            } else {
                match args[1] {
                    "instances" => ParsedCommand::Invoke {
                        operation: "t3_code_instances",
                        params: Map::new(),
                    },
                    "providers" => ParsedCommand::Invoke {
                        operation: "t3_code_providers",
                        params: Map::new(),
                    },
                    "switch" => {
                        if args.len() < 4 {
                            ParsedCommand::Usage
                        } else {
                            let mut params = Map::new();
                            params.insert(
                                "driver".to_string(),
                                Value::String(args[2].to_string()),
                            );
                            params.insert(
                                "accountId".to_string(),
                                Value::String(args[3].to_string()),
                            );
                            ParsedCommand::Invoke {
                                operation: "t3_code_switch_provider",
                                params,
                            }
                        }
                    }
                    _ => ParsedCommand::Usage,
                }
            }
        }
        _ => ParsedCommand::Usage,
    };

    (json_output, parsed)
}

fn format_error_stderr(code: Option<&str>, message: Option<&str>, json_output: bool) -> String {
    if json_output {
        json!({
            "error": code.unwrap_or("ERROR"),
            "message": message.unwrap_or("")
        })
        .to_string()
    } else {
        format!("Error: {}", message.or(code).unwrap_or("failed"))
    }
}

async fn execute_invoke<W1: Write, W2: Write>(
    client: &AutomationWsClient,
    operation: &str,
    params: Map<String, Value>,
    json_output: bool,
    stdout: &mut W1,
    stderr: &mut W2,
) -> u8 {
    match client.invoke(operation, params).await {
        Ok(res) if res.ok => {
            let _ = writeln!(stdout, "{}", res.data_json);
            0
        }
        Ok(res) => {
            let line = format_error_stderr(res.code.as_deref(), res.message.as_deref(), json_output);
            let _ = writeln!(stderr, "{line}");
            1
        }
        Err(err) => {
            let line = format_error_stderr(Some("ERROR"), Some(&err), json_output);
            let _ = writeln!(stderr, "{line}");
            1
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let (json_output, command) = parse_args(&raw_args);
    let client = AutomationWsClient::new();

    match command {
        ParsedCommand::Usage => {
            println!("{USAGE_TEXT}");
            ExitCode::SUCCESS
        }
        ParsedCommand::Skill => {
            println!("{SKILL_TEXT}");
            ExitCode::SUCCESS
        }
        ParsedCommand::Mcp => {
            let mcp = StdioMcpServer::new(client);
            mcp.run().await;
            ExitCode::SUCCESS
        }
        ParsedCommand::Invoke { operation, params } => {
            let mut stdout = std::io::stdout().lock();
            let mut stderr = std::io::stderr().lock();
            let code =
                execute_invoke(&client, operation, params, json_output, &mut stdout, &mut stderr)
                    .await;
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::DataPaths;
    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;
    use uuid::Uuid;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_global_json_flag_anywhere() {
        let (j1, c1) = parse_args(&vec_s(&["--json", "doctor"]));
        let (j2, c2) = parse_args(&vec_s(&["doctor", "--json"]));
        let (j3, c3) = parse_args(&vec_s(&["account", "--json", "list", "cli"]));
        assert!(j1 && j2 && j3);
        assert_eq!(c1, c2);
        assert_eq!(
            c1,
            ParsedCommand::Invoke {
                operation: "health",
                params: Map::new(),
            }
        );

        let mut expected_list = Map::new();
        expected_list.insert("platform".to_string(), json!("cli"));
        assert_eq!(
            c3,
            ParsedCommand::Invoke {
                operation: "list",
                params: expected_list,
            }
        );
    }

    #[test]
    fn parses_all_subcommands_and_flags() {
        assert_eq!(parse_args(&vec_s(&[])), (false, ParsedCommand::Usage));
        assert_eq!(parse_args(&vec_s(&["mcp"])), (false, ParsedCommand::Mcp));
        assert_eq!(parse_args(&vec_s(&["skill"])), (false, ParsedCommand::Skill));

        assert_eq!(
            parse_args(&vec_s(&["account", "platforms"])).1,
            ParsedCommand::Invoke {
                operation: "platforms",
                params: Map::new(),
            }
        );

        // account list defaults to antigravity
        let mut list_default = Map::new();
        list_default.insert("platform".to_string(), json!("antigravity"));
        assert_eq!(
            parse_args(&vec_s(&["account", "list"])).1,
            ParsedCommand::Invoke {
                operation: "list",
                params: list_default,
            }
        );

        // account quota with and without --refresh
        let mut q1 = Map::new();
        q1.insert("platform".to_string(), json!("antigravity"));
        q1.insert("accountId".to_string(), json!("acc-1"));
        q1.insert("refresh".to_string(), json!(false));
        assert_eq!(
            parse_args(&vec_s(&["account", "quota", "antigravity", "acc-1"])).1,
            ParsedCommand::Invoke {
                operation: "quota",
                params: q1,
            }
        );

        let mut q2 = Map::new();
        q2.insert("platform".to_string(), json!("antigravity_ide"));
        q2.insert("accountId".to_string(), json!("acc-2"));
        q2.insert("refresh".to_string(), json!(true));
        assert_eq!(
            parse_args(&vec_s(&[
                "account",
                "quota",
                "antigravity_ide",
                "acc-2",
                "--refresh",
                "--json"
            ])),
            (
                true,
                ParsedCommand::Invoke {
                    operation: "quota",
                    params: q2,
                }
            )
        );

        // account switch with and without --launch
        let mut sw = Map::new();
        sw.insert("platform".to_string(), json!("cli"));
        sw.insert("accountId".to_string(), json!("acc-3"));
        assert_eq!(
            parse_args(&vec_s(&["account", "switch", "cli", "acc-3"])).1,
            ParsedCommand::Invoke {
                operation: "switch",
                params: sw.clone(),
            }
        );
        assert_eq!(
            parse_args(&vec_s(&["account", "switch", "cli", "acc-3", "--launch"])).1,
            ParsedCommand::Invoke {
                operation: "switch_and_start",
                params: sw,
            }
        );

        // t3code commands
        assert_eq!(
            parse_args(&vec_s(&["t3code", "instances"])).1,
            ParsedCommand::Invoke {
                operation: "t3_code_instances",
                params: Map::new(),
            }
        );
        assert_eq!(
            parse_args(&vec_s(&["t3code", "providers"])).1,
            ParsedCommand::Invoke {
                operation: "t3_code_providers",
                params: Map::new(),
            }
        );
        let mut t3sw = Map::new();
        t3sw.insert("driver".to_string(), json!("antigravity"));
        t3sw.insert("accountId".to_string(), json!("acc-9"));
        assert_eq!(
            parse_args(&vec_s(&["t3code", "switch", "antigravity", "acc-9"])).1,
            ParsedCommand::Invoke {
                operation: "t3_code_switch_provider",
                params: t3sw,
            }
        );

        // Missing required args -> Usage
        assert_eq!(
            parse_args(&vec_s(&["account", "quota", "antigravity", "--refresh"])).1,
            ParsedCommand::Usage
        );
        assert_eq!(
            parse_args(&vec_s(&["t3code", "switch", "antigravity"])).1,
            ParsedCommand::Usage
        );
        assert_eq!(parse_args(&vec_s(&["unknown"])).1, ParsedCommand::Usage);
    }

    #[test]
    fn formats_stderr_errors_for_plain_and_json_modes() {
        let json_err = format_error_stderr(Some("SWITCH_FAILED"), Some("bad \"quote\""), true);
        let parsed: Value = serde_json::from_str(&json_err).expect("valid json");
        assert_eq!(parsed["error"], "SWITCH_FAILED");
        assert_eq!(parsed["message"], "bad \"quote\"");

        assert_eq!(
            format_error_stderr(Some("SWITCH_FAILED"), Some("boom"), false),
            "Error: boom"
        );
        assert_eq!(
            format_error_stderr(Some("SWITCH_FAILED"), None, false),
            "Error: SWITCH_FAILED"
        );
        assert_eq!(format_error_stderr(None, None, false), "Error: failed");
    }

    #[tokio::test]
    async fn execute_invoke_writes_stdout_on_ok_and_json_stderr_on_error() {
        let dir = std::env::temp_dir().join(format!("agy-cli-exec-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = DataPaths::new(&dir, None);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(
            paths.server_status_file(),
            serde_json::to_vec(&json!({ "ws_port": port, "auth_token": "cli-tok" })).unwrap(),
        )
        .unwrap();

        let server = tokio::spawn(async move {
            for ok_mode in [true, false] {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                let raw = ws.next().await.unwrap().unwrap().into_text().unwrap();
                let req: Value = serde_json::from_str(&raw).unwrap();
                let req_id = req["payload"]["requestId"].as_str().unwrap();

                let reply = if ok_mode {
                    json!({
                        "type": "response.automation",
                        "payload": {
                            "version": 1,
                            "requestId": req_id,
                            "status": "ok",
                            "data": { "connected": true }
                        }
                    })
                } else {
                    json!({
                        "type": "response.automation",
                        "payload": {
                            "version": 1,
                            "requestId": req_id,
                            "status": "error",
                            "code": "NOT_FOUND",
                            "message": "Account missing"
                        }
                    })
                };
                ws.send(Message::Text(reply.to_string())).await.unwrap();
            }
        });

        let client = AutomationWsClient::with_paths(paths);

        let mut out1 = Vec::new();
        let mut err1 = Vec::new();
        let code1 = execute_invoke(&client, "health", Map::new(), true, &mut out1, &mut err1).await;
        assert_eq!(code1, 0);
        assert!(err1.is_empty());
        let parsed_out: Value = serde_json::from_slice(&out1).unwrap();
        assert_eq!(parsed_out["connected"], true);

        let mut out2 = Vec::new();
        let mut err2 = Vec::new();
        let code2 = execute_invoke(&client, "health", Map::new(), true, &mut out2, &mut err2).await;
        assert_eq!(code2, 1);
        assert!(out2.is_empty());
        let parsed_err: Value = serde_json::from_slice(&err2).unwrap();
        assert_eq!(parsed_err["error"], "NOT_FOUND");
        assert_eq!(parsed_err["message"], "Account missing");

        server.await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
