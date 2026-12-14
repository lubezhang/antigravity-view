import AntigravityCore
import AntigravityServices
import AppKit
import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
import UniformTypeIdentifiers
import Vision

struct MfaVaultView: View {
    @Bindable var appState: AppState
    @State private var search = ""
    @State private var newLabel = ""
    @State private var newIssuer = "Antigravity"
    @State private var newSecret = ""
    @State private var qrExportEntry: MfaVaultEntry?
    @State private var checkpoints: [MfaCheckpointMeta] = []
    @State private var showCheckpoints = false
    @State private var tickDate = Date()

    private let timer = Timer.publish(every: 1, on: .main, in: .common).autoconnect()

    private var filteredEntries: [MfaVaultEntry] {
        appState.mfaEntries.filter { search.isEmpty || $0.label.localizedCaseInsensitiveContains(search) || ($0.issuer ?? "").localizedCaseInsensitiveContains(search) }
    }

    var body: some View {
        PageScaffold(title: "2FA 保险库", subtitle: "AES-256-GCM 本地加密 · Apple Vision 扫码导入 · CoreImage 二维码导出") {
            PillButton(title: "扫码导入", icon: "qrcode.viewfinder", prominent: false) { importQRFromFile() }
            PillButton(title: "检查点", icon: "clock.arrow.circlepath", prominent: false) {
                checkpoints = appState.mfaStore.listCheckpoints()
                showCheckpoints = true
            }
        } content: {
            VStack(alignment: .leading, spacing: DS.Space.m) {
                FormCard(title: "添加条目", icon: "plus.circle") {
                    HStack(spacing: 8) {
                        TextField("账号 / 标签", text: $newLabel).textFieldStyle(.roundedBorder).frame(width: 170)
                        TextField("签发方", text: $newIssuer).textFieldStyle(.roundedBorder).frame(width: 120)
                        TextField("Base32 密钥或 otpauth:// URI", text: $newSecret).textFieldStyle(.roundedBorder)
                        PillButton(title: "保存", icon: "checkmark") {
                            let trimmed = newSecret.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !trimmed.isEmpty else { return }
                            let entry = TotpGenerator.parseOtpauthURI(trimmed)
                                ?? MfaVaultEntry(label: newLabel.isEmpty ? "TOTP" : newLabel, issuer: newIssuer, secret: trimmed)
                            try? appState.mfaStore.upsert(entry)
                            newLabel = ""; newSecret = ""
                            appState.reloadAllData()
                        }
                    }
                }

                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass").font(.system(size: 12)).foregroundStyle(.secondary)
                    TextField("搜索 2FA 条目", text: $search).textFieldStyle(.plain)
                }
                .padding(.horizontal, 10).padding(.vertical, 6).frame(maxWidth: 280)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.primary.opacity(0.06)))

                if filteredEntries.isEmpty {
                    EmptyStateView(icon: "key.fill", title: "保险库为空", message: "粘贴密钥、otpauth 链接或扫描二维码来添加第一个条目。").card()
                } else {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 320, maximum: 440), spacing: DS.Space.m)], spacing: DS.Space.m) {
                        ForEach(filteredEntries) { entry in mfaCard(entry) }
                    }
                }
            }
        }
        .onReceive(timer) { tickDate = $0 }
        .sheet(item: $qrExportEntry) { entry in
            VStack(spacing: 14) {
                Text("导出 2FA 二维码 — \(entry.label)").font(.headline)
                if let img = generateQRImage(from: TotpGenerator.buildOtpauthURI(entry)) {
                    Image(nsImage: img).interpolation(.none).resizable().frame(width: 220, height: 220)
                }
                Button("关闭") { qrExportEntry = nil }
            }
            .padding(24)
        }
        .sheet(isPresented: $showCheckpoints) {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text("2FA 保险库恢复检查点").font(.headline)
                    Spacer()
                    Button("创建检查点") {
                        _ = try? appState.mfaStore.createCheckpoint(note: "手动创建")
                        checkpoints = appState.mfaStore.listCheckpoints()
                    }.buttonStyle(.borderedProminent)
                }
                List(checkpoints) { cp in
                    HStack {
                        VStack(alignment: .leading) {
                            Text("条目数：\(cp.entryCount) · SHA-256: \(cp.sha256.prefix(12))...").font(.callout)
                            Text(Date(timeIntervalSince1970: Double(cp.createdAt)), style: .date).font(.caption2).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("校验并还原") {
                            if let cnt = try? appState.mfaStore.restoreCheckpoint(id: cp.id) {
                                appState.reloadAllData()
                                appState.showToast("已校验并还原 \(cnt) 条 2FA 记录")
                                showCheckpoints = false
                            }
                        }
                    }
                }
                HStack { Spacer(); Button("关闭") { showCheckpoints = false } }
            }
            .padding(20)
            .frame(width: 500, height: 360)
        }
    }

    private func mfaCard(_ entry: MfaVaultEntry) -> some View {
        let totp = TotpGenerator.generate(secret: entry.secret, digits: entry.digits, period: entry.period, now: tickDate)
        let remaining = totp?.remainingSeconds ?? 0
        let urgent = remaining <= 5
        return HStack(spacing: 12) {
            ZStack {
                Circle().stroke(Color.primary.opacity(0.09), lineWidth: 3.5)
                Circle().trim(from: 0, to: CGFloat(remaining) / CGFloat(max(1, entry.period)))
                    .stroke(urgent ? Color.red : Color.green, style: StrokeStyle(lineWidth: 3.5, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                    .animation(.linear(duration: 1), value: remaining)
                Text("\(remaining)").font(.system(size: 11, weight: .semibold, design: .rounded).monospacedDigit())
            }
            .frame(width: 36, height: 36)

            VStack(alignment: .leading, spacing: 3) {
                Text(entry.label).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                Text(entry.issuer ?? "TOTP").font(.system(size: 11.5)).foregroundStyle(.secondary)
                if let t = totp {
                    Text(formatCode(t.code))
                        .font(.system(size: 22, weight: .bold, design: .monospaced))
                        .foregroundStyle(urgent ? Color.red : Color.primary)
                }
            }
            Spacer(minLength: 4)
            VStack(spacing: 2) {
                if let t = totp {
                    Button {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(t.code, forType: .string)
                        appState.showToast("已复制验证码 \(t.code)")
                    } label: { Image(systemName: "doc.on.doc") }.buttonStyle(.icon).help("复制验证码")
                }
                Button { qrExportEntry = entry } label: { Image(systemName: "qrcode") }.buttonStyle(.icon).help("导出二维码")
                Button(role: .destructive) {
                    try? appState.mfaStore.remove(entry)
                    appState.reloadAllData()
                } label: { Image(systemName: "trash") }.buttonStyle(.icon(tint: .red)).help("删除")
            }
        }
        .card(padding: 12, interactive: true)
    }

    private func formatCode(_ code: String) -> String {
        guard code.count == 6 else { return code }
        return code.prefix(3) + " " + code.suffix(3)
    }

    private func importQRFromFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.png, .jpeg, .image]
        if panel.runModal() == .OK, let url = panel.url,
           let nsImg = NSImage(contentsOf: url),
           let cgImg = nsImg.cgImage(forProposedRect: nil, context: nil, hints: nil) {
            let req = VNDetectBarcodesRequest()
            let handler = VNImageRequestHandler(cgImage: cgImg)
            try? handler.perform([req])
            var count = 0
            for obs in (req.results ?? []) {
                if let payload = obs.payloadStringValue, let entry = TotpGenerator.parseOtpauthURI(payload) {
                    try? appState.mfaStore.upsert(entry)
                    count += 1
                }
            }
            appState.reloadAllData()
            appState.showToast(count > 0 ? "已扫码导入 \(count) 条 2FA 记录" : "未在图片中识别到有效 otpauth:// 二维码")
        }
    }

    private func generateQRImage(from text: String) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.setValue(Data(text.utf8), forKey: "inputMessage")
        guard let output = filter.outputImage else { return nil }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 8, y: 8))
        let rep = NSCIImageRep(ciImage: scaled)
        let img = NSImage(size: rep.size)
        img.addRepresentation(rep)
        return img
    }
}
