import AntigravityCore
import AntigravityServices
import Foundation

public struct AutomationWsResponse: Sendable {
    public let ok: Bool
    public let code: String?
    public let message: String?
    public let dataJSON: Data
}

/// Client speaking `request.automation` v1 over `ws://127.0.0.1:<ws_port>` authenticated by `<dataDir>/server.json`.
public final class AutomationWsClient: Sendable {
    private let paths: DataPaths

    public init(paths: DataPaths = DataPaths.resolve()) {
        self.paths = paths
    }

    public func readServerStatus() throws -> ServerStatusFile {
        guard FileManager.default.fileExists(atPath: paths.serverStatusFile.path) else {
            throw NSError(domain: "AutomationWsClient", code: 1, userInfo: [NSLocalizedDescriptionKey: "Antigravity View 桌面端未运行（未找到 \(paths.serverStatusFile.path)）"])
        }
        let data = try Data(contentsOf: paths.serverStatusFile)
        return try JSONDecoder().decode(ServerStatusFile.self, from: data)
    }

    public func invoke(operation: String, params: [String: Any] = [:], timeoutSeconds: TimeInterval = 120) async throws -> AutomationWsResponse {
        let status = try readServerStatus()
        guard let wsURL = URL(string: "ws://127.0.0.1:\(status.wsPort)") else {
            throw NSError(domain: "AutomationWsClient", code: 2, userInfo: [NSLocalizedDescriptionKey: "无效的 WebSocket 端口"])
        }
        let cfg = URLSessionConfiguration.ephemeral
        cfg.connectionProxyDictionary = [:]
        cfg.timeoutIntervalForRequest = 5
        let session = URLSession(configuration: cfg)
        defer { session.invalidateAndCancel() }

        let task = session.webSocketTask(with: wsURL)
        task.resume()
        defer { task.cancel(with: .normalClosure, reason: nil) }

        let reqId = UUID().uuidString.lowercased()
        var cmd = params
        cmd["operation"] = operation
        let frame: [String: Any] = [
            "type": "request.automation",
            "payload": [
                "version": 1,
                "requestId": reqId,
                "authToken": status.authToken,
                "command": cmd
            ]
        ]
        let reqData = try JSONSerialization.data(withJSONObject: frame)
        try await task.send(.string(String(decoding: reqData, as: UTF8.self)))

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            let msg = try await task.receive()
            let text: String
            switch msg {
            case .string(let s): text = s
            case .data(let d): text = String(decoding: d, as: UTF8.self)
            @unknown default: continue
            }
            guard let obj = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any],
                  (obj["type"] as? String) == "response.automation",
                  let payload = obj["payload"] as? [String: Any],
                  (payload["requestId"] as? String) == reqId else {
                continue
            }
            let st = (payload["status"] as? String) ?? "error"
            if st == "ok" {
                let dObj = payload["data"] ?? [:]
                let dBytes = (try? JSONSerialization.data(withJSONObject: dObj, options: [.prettyPrinted, .sortedKeys])) ?? Data("{}".utf8)
                return AutomationWsResponse(ok: true, code: nil, message: nil, dataJSON: dBytes)
            } else {
                return AutomationWsResponse(
                    ok: false,
                    code: payload["code"] as? String,
                    message: payload["message"] as? String,
                    dataJSON: Data("{}".utf8)
                )
            }
        }
        throw NSError(domain: "AutomationWsClient", code: -1001, userInfo: [NSLocalizedDescriptionKey: "自动化请求超时 (\(Int(timeoutSeconds))s)"])
    }
}
