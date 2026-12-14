import Foundation

@main
struct AntigravityCLIMain {
    static func main() async {
        var args = Array(CommandLine.arguments.dropFirst())
        let jsonOutput = args.contains("--json")
        args.removeAll { $0 == "--json" }

        guard let cmd = args.first else {
            printUsage()
            return
        }

        let client = AutomationWsClient()

        switch cmd {
        case "mcp":
            let mcp = StdioMcpServer(client: client)
            await mcp.run()

        case "skill":
            print("""
            # Antigravity View CLI & MCP Skill
            - Run `antigravity-view-cli doctor --json` to verify connection to Antigravity View.app.
            - Run `antigravity-view-cli account list antigravity --json` to inspect accounts.
            - Run `antigravity-view-cli account quota antigravity <account_id> --refresh --json` to refresh quota.
            - Run `antigravity-view-cli account switch antigravity <account_id> --launch --json` to switch accounts.
            - Run `antigravity-view-cli mcp` to expose stdio MCP tools to AI agents.
            """)

        case "doctor":
            await runCommand(client: client, operation: "health", params: [:], jsonOutput: jsonOutput)

        case "account":
            guard args.count >= 2 else { printUsage(); return }
            let sub = args[1]
            switch sub {
            case "platforms":
                await runCommand(client: client, operation: "platforms", params: [:], jsonOutput: jsonOutput)
            case "list":
                let platform = args.count >= 3 ? args[2] : "antigravity"
                await runCommand(client: client, operation: "list", params: ["platform": platform], jsonOutput: jsonOutput)
            case "quota":
                guard args.count >= 4 else { printUsage(); return }
                let refresh = args.contains("--refresh")
                await runCommand(client: client, operation: "quota", params: ["platform": args[2], "accountId": args[3], "refresh": refresh], jsonOutput: jsonOutput)
            case "switch":
                guard args.count >= 4 else { printUsage(); return }
                let launch = args.contains("--launch")
                let op = launch ? "switch_and_start" : "switch"
                await runCommand(client: client, operation: op, params: ["platform": args[2], "accountId": args[3]], jsonOutput: jsonOutput)
            default:
                printUsage()
            }

        case "t3code":
            guard args.count >= 2 else { printUsage(); return }
            switch args[1] {
            case "instances":
                await runCommand(client: client, operation: "t3_code_instances", params: [:], jsonOutput: jsonOutput)
            case "providers":
                await runCommand(client: client, operation: "t3_code_providers", params: [:], jsonOutput: jsonOutput)
            case "switch":
                guard args.count >= 4 else { printUsage(); return }
                await runCommand(client: client, operation: "t3_code_switch_provider", params: ["driver": args[2], "accountId": args[3]], jsonOutput: jsonOutput)
            default:
                printUsage()
            }

        default:
            printUsage()
        }
    }

    private static func runCommand(client: AutomationWsClient, operation: String, params: [String: Any], jsonOutput: Bool) async {
        do {
            let res = try await client.invoke(operation: operation, params: params)
            if res.ok {
                print(String(decoding: res.dataJSON, as: UTF8.self))
            } else {
                let err = "{\"error\":\"\(res.code ?? "ERROR")\",\"message\":\"\(res.message ?? "")\"}"
                fputs((jsonOutput ? err : "Error: \(res.message ?? res.code ?? "failed")") + "\n", stderr)
                exit(1)
            }
        } catch {
            fputs("Error: \(error.localizedDescription)\n", stderr)
            exit(1)
        }
    }

    private static func printUsage() {
        print("""
        Usage: antigravity-view-cli [--json] <command>
          doctor
          account platforms
          account list <antigravity|antigravity_ide|cli>
          account quota <target> <account_id> [--refresh]
          account switch <target> <account_id> [--launch]
          t3code instances | providers | switch <driver> <account_id>
          mcp
          skill
        """)
    }
}
