import Foundation

/// Stdio JSON-RPC 2.0 MCP Server exposing Antigravity View & T3 Code automation tools.
public final class StdioMcpServer {
    private let client: AutomationWsClient

    public init(client: AutomationWsClient = AutomationWsClient()) {
        self.client = client
    }

    public func run() async {
        while let line = readLine(strippingNewline: true) {
            let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty,
                  let data = trimmed.data(using: .utf8),
                  let req = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                continue
            }
            let id = req["id"]
            let method = (req["method"] as? String) ?? ""
            let params = (req["params"] as? [String: Any]) ?? [:]

            if method.hasPrefix("notifications/") { continue }
            guard let id else { continue }

            switch method {
            case "initialize":
                emitResponse(id: id, result: [
                    "protocolVersion": "2024-11-05",
                    "capabilities": ["tools": [:]],
                    "serverInfo": ["name": "antigravity-view", "version": "1.0.0"]
                ])

            case "tools/list":
                emitResponse(id: id, result: ["tools": Self.makeToolDefinitions()])

            case "tools/call":
                let name = (params["name"] as? String) ?? ""
                let args = (params["arguments"] as? [String: Any]) ?? [:]
                await handleToolCall(id: id, name: name, args: args)

            default:
                emitError(id: id, code: -32601, message: "Method not found: \(method)")
            }
        }
    }

    private func handleToolCall(id: Any, name: String, args: [String: Any]) async {
        let operation: String
        var opParams: [String: Any] = [:]

        switch name {
        case "check_connection": operation = "health"
        case "list_platforms": operation = "platforms"
        case "list_accounts":
            operation = "list"
            opParams["platform"] = (args["platform"] as? String) ?? "antigravity"
        case "get_account_quota":
            operation = "quota"
            opParams["platform"] = (args["platform"] as? String) ?? "antigravity"
            opParams["accountId"] = args["accountId"] ?? ""
            opParams["refresh"] = false
        case "refresh_account_quota":
            operation = "quota"
            opParams["platform"] = (args["platform"] as? String) ?? "antigravity"
            opParams["accountId"] = args["accountId"] ?? ""
            opParams["refresh"] = true
        case "switch_account":
            let launch = (args["launchAfterSwitch"] as? Bool) ?? false
            operation = launch ? "switch_and_start" : "switch"
            opParams["platform"] = (args["platform"] as? String) ?? "antigravity"
            opParams["accountId"] = args["accountId"] ?? ""
        case "list_t3code_instances": operation = "t3_code_instances"
        case "list_t3code_providers":
            operation = "t3_code_providers"
            if let t = args["t3InstanceId"] { opParams["t3InstanceId"] = t }
            if let d = args["driver"] { opParams["driver"] = d }
        case "switch_t3code_provider_account":
            operation = "t3_code_switch_provider"
            opParams["driver"] = (args["driver"] as? String) ?? "antigravity"
            opParams["accountId"] = args["accountId"] ?? ""
            if let p = args["providerInstanceId"] { opParams["providerInstanceId"] = p }
            if let t = args["t3InstanceId"] { opParams["t3InstanceId"] = t }
        default:
            emitError(id: id, code: -32602, message: "Unknown tool: \(name)")
            return
        }

        do {
            let resp = try await client.invoke(operation: operation, params: opParams)
            if resp.ok {
                let text = String(decoding: resp.dataJSON, as: UTF8.self)
                let structured = (try? JSONSerialization.jsonObject(with: resp.dataJSON)) ?? [:]
                emitResponse(id: id, result: [
                    "content": [["type": "text", "text": text]],
                    "structuredContent": structured,
                    "isError": false
                ])
            } else {
                let errText = "\(resp.code ?? "ERROR"): \(resp.message ?? "Unknown error")"
                emitResponse(id: id, result: [
                    "content": [["type": "text", "text": errText]],
                    "isError": true
                ])
            }
        } catch {
            emitResponse(id: id, result: [
                "content": [["type": "text", "text": error.localizedDescription]],
                "isError": true
            ])
        }
    }

    private func emitResponse(id: Any, result: [String: Any]) {
        let obj: [String: Any] = ["jsonrpc": "2.0", "id": id, "result": result]
        if let data = try? JSONSerialization.data(withJSONObject: obj) {
            print(String(decoding: data, as: UTF8.self))
            fflush(stdout)
        }
    }

    private func emitError(id: Any, code: Int, message: String) {
        let obj: [String: Any] = ["jsonrpc": "2.0", "id": id, "error": ["code": code, "message": message]]
        if let data = try? JSONSerialization.data(withJSONObject: obj) {
            print(String(decoding: data, as: UTF8.self))
            fflush(stdout)
        }
    }

    private static func makeToolDefinitions() -> [[String: Any]] {
        [
            tool("check_connection", "Check desktop WebSocket connection & supported targets", props: [:], req: []),
            tool("list_platforms", "List supported Antigravity runtime platforms", props: [:], req: []),
            tool("list_accounts", "List managed Antigravity accounts (no raw credentials)", props: ["platform": ["type": "string"]], req: ["platform"]),
            tool("get_account_quota", "Get cached quota for an Antigravity account", props: ["platform": ["type": "string"], "accountId": ["type": "string"]], req: ["platform", "accountId"]),
            tool("refresh_account_quota", "Force refresh live quota for an Antigravity account", props: ["platform": ["type": "string"], "accountId": ["type": "string"]], req: ["platform", "accountId"]),
            tool("switch_account", "Switch active Antigravity account for Desktop/IDE/CLI", props: ["platform": ["type": "string"], "accountId": ["type": "string"], "launchAfterSwitch": ["type": "boolean"]], req: ["platform", "accountId"]),
            tool("list_t3code_instances", "List T3 Code instances on this Mac", props: [:], req: []),
            tool("list_t3code_providers", "List T3 Code Antigravity provider bindings", props: ["t3InstanceId": ["type": "string"], "driver": ["type": "string"]], req: []),
            tool("switch_t3code_provider_account", "Bind & switch T3 Code Antigravity provider account", props: ["t3InstanceId": ["type": "string"], "driver": ["type": "string"], "providerInstanceId": ["type": "string"], "accountId": ["type": "string"]], req: ["driver", "accountId"])
        ]
    }

    private static func tool(_ name: String, _ desc: String, props: [String: Any], req: [String]) -> [String: Any] {
        [
            "name": name,
            "description": desc,
            "inputSchema": [
                "type": "object",
                "properties": props,
                "required": req
            ]
        ]
    }
}
