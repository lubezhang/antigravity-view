import AppKit
import SwiftUI

// MARK: - Custom Brand Shapes (Gemini 4-Point Sparkle & Claude Starburst)

/// Gemini 经典四芒星矢量路径。
struct GeminiSparkleShape: Shape {
    func path(in rect: CGRect) -> Path {
        let cx = rect.midX
        let cy = rect.midY
        let rx = rect.width * 0.5
        let ry = rect.height * 0.5
        let k: CGFloat = 0.22 // 凹弧控制系数

        var p = Path()
        p.move(to: CGPoint(x: cx, y: cy - ry))
        p.addQuadCurve(to: CGPoint(x: cx + rx, y: cy), control: CGPoint(x: cx + rx * k, y: cy - ry * k))
        p.addQuadCurve(to: CGPoint(x: cx, y: cy + ry), control: CGPoint(x: cx + rx * k, y: cy + ry * k))
        p.addQuadCurve(to: CGPoint(x: cx - rx, y: cy), control: CGPoint(x: cx - rx * k, y: cy + ry * k))
        p.addQuadCurve(to: CGPoint(x: cx, y: cy - ry), control: CGPoint(x: cx - rx * k, y: cy - ry * k))
        p.closeSubpath()
        return p
    }
}

/// Claude 经典八芒星徽矢量路径。
struct ClaudeStarburstShape: Shape {
    func path(in rect: CGRect) -> Path {
        let cx = rect.midX
        let cy = rect.midY
        let outerR = min(rect.width, rect.height) * 0.5
        let innerR = outerR * 0.36
        let points = 8

        var p = Path()
        for i in 0..<(points * 2) {
            let angle = (Double(i) * .pi / Double(points)) - (.pi / 2)
            let r = (i % 2 == 0) ? outerR : innerR
            let pt = CGPoint(x: cx + CGFloat(cos(angle)) * r, y: cy + CGFloat(sin(angle)) * r)
            if i == 0 { p.move(to: pt) } else { p.addLine(to: pt) }
        }
        p.closeSubpath()
        return p
    }
}

/// 模型家族定制徽标（替代普通圆点）。
struct ModelFamilyGlyph: View {
    let familyId: String
    let color: Color
    var size: CGFloat = 10

    var body: some View {
        Group {
            switch familyId {
            case "gemini":
                GeminiSparkleShape().fill(color)
            case "claude":
                ClaudeStarburstShape().fill(color)
            case "carbon":
                Image(systemName: "diamond.fill")
                    .font(.system(size: size * 0.78, weight: .semibold))
                    .foregroundStyle(color)
            default:
                Circle().fill(color).frame(width: size * 0.6, height: size * 0.6)
            }
        }
        .frame(width: size, height: size)
    }
}

// MARK: - Account Action Icon System

/// 账号核心操作图标语义定义。
enum AccountActionKind {
    case refresh
    case vault
    case copyEmail
    case delete
    case error

    var symbol: String {
        switch self {
        case .refresh: return "arrow.clockwise"
        case .vault: return "key.viewfinder"
        case .copyEmail: return "doc.on.doc"
        case .delete: return "trash"
        case .error: return "exclamationmark.triangle.fill"
        }
    }

    var tint: Color {
        switch self {
        case .refresh: return Color(nsColor: .systemBlue)
        case .vault: return Color(nsColor: .systemPurple)
        case .copyEmail: return Color(nsColor: .systemTeal)
        case .delete: return Color(nsColor: .systemRed)
        case .error: return Color(nsColor: .systemOrange)
        }
    }

    var tooltip: String {
        switch self {
        case .refresh: return "刷新配额"
        case .vault: return "备注 / 2FA / 取件码"
        case .copyEmail: return "复制邮箱"
        case .delete: return "移入回收站"
        case .error: return "错误与诊断详情"
        }
    }
}

private struct AccountActionPressStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.92 : 1.0)
            .animation(.easeOut(duration: 0.10), value: configuration.isPressed)
    }
}

/// 持续平滑 360° 旋转图标（停止时无缝切回静止，绝不倒转）。
struct ContinuousSpinningIcon: View {
    let symbol: String
    let fontSize: CGFloat
    var weight: Font.Weight = .medium
    let color: Color
    var duration: Double = 0.82

    @State private var rotating = false

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: fontSize, weight: weight))
            .foregroundStyle(color)
            .rotationEffect(.degrees(rotating ? 360 : 0))
            .onAppear {
                rotating = false
                withAnimation(.linear(duration: duration).repeatForever(autoreverses: false)) {
                    rotating = true
                }
            }
    }
}

/// 统一设计的账号功能图标按钮（柔和圆角微底 + 悬停语义高亮 + 指示点/连续旋转动效）。
struct AccountActionIconButton: View {
    let kind: AccountActionKind
    var size: CGFloat = 27
    var showBadgeDot: Bool = false
    var activeOverrideSymbol: String? = nil
    var activeOverrideTint: Color? = nil
    var tooltipOverride: String? = nil
    var highlighted: Bool = false
    var spinning: Bool = false
    var disabled: Bool = false
    let action: () -> Void

    @State private var hovering = false

    private var effectiveTint: Color { activeOverrideTint ?? kind.tint }
    private var effectiveSymbol: String { activeOverrideSymbol ?? kind.symbol }
    private var isAccented: Bool { hovering || highlighted || spinning || activeOverrideTint != nil }

    var body: some View {
        Button(action: action) {
            ZStack(alignment: .topTrailing) {
                Group {
                    if spinning {
                        ContinuousSpinningIcon(
                            symbol: effectiveSymbol,
                            fontSize: size * 0.45,
                            weight: .semibold,
                            color: effectiveTint
                        )
                    } else {
                        Image(systemName: effectiveSymbol)
                            .font(.system(size: size * 0.45, weight: .medium))
                            .foregroundStyle(isAccented ? effectiveTint : Color.primary.opacity(0.68))
                            .contentTransition(.symbolEffect(.replace))
                    }
                }
                .frame(width: size, height: size)
                .background(
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .fill(isAccented ? effectiveTint.opacity(spinning ? 0.18 : 0.14) : Color.primary.opacity(0.05))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .strokeBorder(
                            isAccented ? effectiveTint.opacity(spinning ? 0.46 : 0.32) : Color.hairline,
                            lineWidth: spinning ? 1.0 : 0.8
                        )
                )

                if showBadgeDot {
                    Circle()
                        .fill(kind.tint)
                        .frame(width: 5, height: 5)
                        .offset(x: -3, y: 3)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(AccountActionPressStyle())
        .disabled(disabled || spinning)
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.16), value: hovering)
        .animation(.easeOut(duration: 0.18), value: spinning)
        .help(tooltipOverride ?? kind.tooltip)
    }
}

/// 账号唯一切换主操作图标按钮（合并一键切号与选择客户端 / 重启入口）。
/// - 非当前账号：直接点击按默认客户端一键切换；按住 ⌥ (Option) 点击弹出客户端选择窗口。
/// - 当前账号：点击弹出重启 / 选择客户端窗口。
struct AccountPrimaryActionIconButton: View {
    let isCurrent: Bool
    var defaultClientName: String = "Antigravity Desktop"
    var isSwitching: Bool = false
    var disabled: Bool = false
    var size: CGFloat = 27
    let onQuickSwitch: () -> Void
    let onChooseClient: () -> Void

    @State private var hovering = false

    private var baseTint: Color {
        isCurrent ? Color(nsColor: .systemGreen) : Color.accentColor
    }

    private var symbol: String {
        isCurrent ? "arrow.triangle.2.circlepath" : "arrow.left.arrow.right"
    }

    private var tooltip: String {
        if isCurrent {
            return "重启或选择客户端…"
        }
        return "一键切换（\(defaultClientName)）· 按住 ⌥ 可选择客户端"
    }

    var body: some View {
        Button {
            if isCurrent || NSEvent.modifierFlags.contains(.option) {
                onChooseClient()
            } else {
                onQuickSwitch()
            }
        } label: {
            Group {
                if isSwitching {
                    ProgressView()
                        .controlSize(.mini)
                        .tint(.white)
                } else {
                    Image(systemName: symbol)
                        .font(.system(size: size * 0.45, weight: .semibold))
                        .foregroundStyle(.white)
                }
            }
            .frame(width: size, height: size)
            .background(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(baseTint.opacity(hovering ? 1.0 : 0.88))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .strokeBorder(.white.opacity(hovering ? 0.25 : 0.14), lineWidth: 0.7)
            )
            .shadow(color: baseTint.opacity(hovering ? 0.34 : 0.18), radius: hovering ? 5 : 2, y: 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(AccountActionPressStyle())
        .disabled(disabled || isSwitching)
        .opacity(disabled ? 0.45 : 1)
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.14), value: hovering)
        .help(tooltip)
    }
}

/// 账号辅助功能图标组（错误诊断 / 刷新 / 2FA备注 / 复制邮箱 / 移入回收站）。
struct AccountActionDock: View {
    let hasError: Bool
    let hasVaultMeta: Bool
    var isRefreshing: Bool = false
    var justRefreshed: Bool = false
    var buttonSize: CGFloat = 27
    var spacing: CGFloat = 5
    let onError: () -> Void
    let onRefresh: () -> Void
    let onNotes: () -> Void
    let onCopyEmail: () -> Void
    let onDelete: () -> Void

    @State private var copied = false

    var body: some View {
        HStack(spacing: spacing) {
            if hasError {
                AccountActionIconButton(kind: .error, size: buttonSize, highlighted: true, action: onError)
            }

            AccountActionIconButton(
                kind: .refresh,
                size: buttonSize,
                activeOverrideSymbol: (!isRefreshing && justRefreshed) ? "checkmark" : nil,
                activeOverrideTint: (!isRefreshing && justRefreshed) ? Color(nsColor: .systemGreen) : nil,
                tooltipOverride: isRefreshing ? "正在刷新配额…" : (justRefreshed ? "配额已更新" : nil),
                spinning: isRefreshing,
                action: onRefresh
            )

            AccountActionIconButton(kind: .vault, size: buttonSize, showBadgeDot: hasVaultMeta, action: onNotes)

            AccountActionIconButton(
                kind: .copyEmail,
                size: buttonSize,
                activeOverrideSymbol: copied ? "checkmark" : nil,
                activeOverrideTint: copied ? Color(nsColor: .systemGreen) : nil
            ) {
                onCopyEmail()
                copied = true
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) {
                    copied = false
                }
            }

            AccountActionIconButton(kind: .delete, size: buttonSize, action: onDelete)
        }
        .fixedSize()
    }
}
