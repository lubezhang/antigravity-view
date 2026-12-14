import AppKit
import CoreGraphics
import SwiftUI

/// 原生 macOS 菜单栏单色矢量模板图标（反重力 A 棱体 + 倾斜星环 + 顶部微星点）。
/// 设 `isTemplate = true` 以自动跟随系统浅色/深色菜单栏。
public enum MenuBarBrandIcon {
    @MainActor
    public static func makeTemplateImage() -> NSImage {
        let size = NSSize(width: 18, height: 18)
        let image = NSImage(size: size, flipped: false) { rect in
            guard let ctx = NSGraphicsContext.current?.cgContext else { return false }
            ctx.saveGState()
            ctx.setAllowsAntialiasing(true)
            ctx.setShouldAntialias(true)
            ctx.setStrokeColor(NSColor.labelColor.cgColor)
            ctx.setFillColor(NSColor.labelColor.cgColor)

            // 1. 中心抽象「A」棱体（上窄下宽的稳定悬浮三角轮廓 + 中间横镂空感）
            let apex = CGPoint(x: rect.midX, y: rect.maxY - 2.4)
            let leftFoot = CGPoint(x: rect.minX + 3.4, y: rect.minY + 2.6)
            let rightFoot = CGPoint(x: rect.maxX - 3.4, y: rect.minY + 2.6)

            let aPath = CGMutablePath()
            aPath.move(to: leftFoot)
            aPath.addLine(to: apex)
            aPath.addLine(to: rightFoot)
            ctx.addPath(aPath)
            ctx.setLineWidth(1.85)
            ctx.setLineCap(.round)
            ctx.setLineJoin(.round)
            ctx.strokePath()

            // A 内部横梁（微微上拱，营造悬浮势能感）
            let barPath = CGMutablePath()
            barPath.move(to: CGPoint(x: rect.midX - 2.8, y: rect.midY - 1.6))
            barPath.addQuadCurve(
                to: CGPoint(x: rect.midX + 2.8, y: rect.midY - 1.6),
                control: CGPoint(x: rect.midX, y: rect.midY - 0.8)
            )
            ctx.addPath(barPath)
            ctx.setLineWidth(1.55)
            ctx.strokePath()

            // 2. 倾斜的反重力星环轨道（绕中心旋转约 -22°）
            ctx.saveGState()
            ctx.translateBy(x: rect.midX, y: rect.midY - 0.6)
            ctx.rotate(by: -22.0 * .pi / 180.0)
            let orbitRect = CGRect(x: -7.4, y: -2.4, width: 14.8, height: 4.8)
            ctx.addEllipse(in: orbitRect)
            ctx.setLineWidth(1.25)
            ctx.strokePath()
            ctx.restoreGState()

            // 3. 右上轨道微星点
            let dotRect = CGRect(x: rect.maxX - 4.1, y: rect.maxY - 6.3, width: 2.3, height: 2.3)
            ctx.fillEllipse(in: dotRect)

            ctx.restoreGState()
            return true
        }
        image.isTemplate = true
        return image
    }
}

/// 应用内嵌小尺寸品牌图标视图（悬浮窗/弹窗等场景）：
/// 优先加载 `Bundle.main` 的 `AppIcon.icns`，找不到时优雅回退为 SwiftUI 渐变矢量徽标。
public struct AppBrandIconView: View {
    public var size: CGFloat = 20

    public init(size: CGFloat = 20) {
        self.size = size
    }

    public var body: some View {
        if let url = Bundle.main.url(forResource: "AppIcon", withExtension: "icns"),
           let nsImg = NSImage(contentsOf: url) {
            Image(nsImage: nsImg)
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fit)
                .frame(width: size, height: size)
        } else {
            ZStack {
                RoundedRectangle(cornerRadius: size * 0.24, style: .continuous)
                    .fill(
                        LinearGradient(
                            colors: [Color(red: 0.14, green: 0.30, blue: 0.72), Color(red: 0.05, green: 0.10, blue: 0.24)],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    )
                Image(nsImage: MenuBarBrandIcon.makeTemplateImage())
                    .renderingMode(.template)
                    .resizable()
                    .aspectRatio(contentMode: .fit)
                    .foregroundStyle(.white)
                    .padding(size * 0.16)
            }
            .frame(width: size, height: size)
        }
    }
}
