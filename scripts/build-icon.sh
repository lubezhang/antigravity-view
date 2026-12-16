#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SOURCE_IMG="${1:-$ROOT_DIR/docs/design/assets/AppIcon-source.png}"
PREVIEW_OUT="$ROOT_DIR/docs/design/assets/AppIcon-preview.png"
ICNS_OUT="$ROOT_DIR/docs/design/assets/AppIcon.icns"

if [ ! -f "$SOURCE_IMG" ]; then
    echo "❌ 未找到图标源图: $SOURCE_IMG" >&2
    exit 1
fi

TMP_ICONSET="$(mktemp -d "${TMPDIR:-/tmp}/AppIcon.XXXXXX").iconset"
trap 'rm -rf "$TMP_ICONSET"' EXIT
mkdir -p "$TMP_ICONSET"

swift - "$SOURCE_IMG" "$PREVIEW_OUT" "$TMP_ICONSET" <<'SWIFT'
import AppKit
import CoreGraphics
import Foundation

let args = CommandLine.arguments
let srcPath = args[1]
let previewPath = args[2]
let iconsetPath = args[3]

guard let nsImg = NSImage(contentsOfFile: srcPath),
      let cgSrc = nsImg.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    fputs("❌ 无法读取源图片: \(srcPath)\n", stderr)
    exit(1)
}

func makeSquirclePath(in rect: CGRect, exponent p: Double = 4.6, segments: Int = 256) -> CGPath {
    let path = CGMutablePath()
    let cx = rect.midX
    let cy = rect.midY
    let a = Double(rect.width) / 2.0
    let b = Double(rect.height) / 2.0
    let invExp = 2.0 / p

    for i in 0..<segments {
        let theta = (Double(i) / Double(segments)) * 2.0 * Double.pi
        let ct = cos(theta)
        let st = sin(theta)
        let x = cx + CGFloat(a * (ct >= 0 ? 1.0 : -1.0) * pow(abs(ct), invExp))
        let y = cy + CGFloat(b * (st >= 0 ? 1.0 : -1.0) * pow(abs(st), invExp))
        if i == 0 {
            path.move(to: CGPoint(x: x, y: y))
        } else {
            path.addLine(to: CGPoint(x: x, y: y))
        }
    }
    path.closeSubpath()
    return path
}

func writePNG(_ image: CGImage, to url: URL) {
    let rep = NSBitmapImageRep(cgImage: image)
    rep.size = NSSize(width: image.width, height: image.height)
    guard let data = rep.representation(using: .png, properties: [:]) else {
        fputs("❌ PNG 编码失败: \(url.path)\n", stderr)
        exit(1)
    }
    try! data.write(to: url)
}

func renderMaster1024(from src: CGImage) -> CGImage {
    let dim = 1024
    let cs = CGColorSpaceCreateDeviceRGB()
    let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue
    guard let ctx = CGContext(
        data: nil,
        width: dim,
        height: dim,
        bitsPerComponent: 8,
        bytesPerRow: dim * 4,
        space: cs,
        bitmapInfo: bitmapInfo
    ) else {
        fputs("❌ 无法创建 1024x1024 位图上下文\n", stderr)
        exit(1)
    }

    ctx.interpolationQuality = .high
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)
    ctx.clear(CGRect(x: 0, y: 0, width: dim, height: dim))

    // Apple macOS Big Sur / Sequoia 标准尺寸：1024x1024 画布内居中 824x824（略偏上留出底部阴影空间）
    let iconRect = CGRect(x: 100, y: 112, width: 824, height: 824)
    let squircle = makeSquirclePath(in: iconRect)

    // 1. 柔和 macOS 底部投影
    ctx.saveGState()
    ctx.setShadow(
        offset: CGSize(width: 0, height: -14),
        blur: 28,
        color: CGColor(red: 0, green: 0, blue: 0, alpha: 0.28)
    )
    ctx.setFillColor(CGColor(red: 0.05, green: 0.08, blue: 0.16, alpha: 1.0))
    ctx.addPath(squircle)
    ctx.fillPath()
    ctx.restoreGState()

    // 2. 在 Squircle 内按 aspect-fill 居中裁剪并绘制源图
    ctx.saveGState()
    ctx.addPath(squircle)
    ctx.clip()
    let sw = CGFloat(src.width)
    let sh = CGFloat(src.height)
    let scale = max(iconRect.width / sw, iconRect.height / sh)
    let drawW = sw * scale
    let drawH = sh * scale
    let drawRect = CGRect(
        x: iconRect.midX - drawW / 2.0,
        y: iconRect.midY - drawH / 2.0,
        width: drawW,
        height: drawH
    )
    ctx.draw(src, in: drawRect)

    // 3. 顶部微光玻璃内描边（提升 Apple 拟物微立体边框质感）
    let innerRect = iconRect.insetBy(dx: 1.0, dy: 1.0)
    let innerSquircle = makeSquirclePath(in: innerRect)
    ctx.addPath(innerSquircle)
    ctx.setLineWidth(2.0)
    ctx.replacePathWithStrokedPath()
    ctx.clip()
    if let strokeGrad = CGGradient(
        colorsSpace: cs,
        colors: [
            CGColor(red: 1, green: 1, blue: 1, alpha: 0.38),
            CGColor(red: 1, green: 1, blue: 1, alpha: 0.10),
            CGColor(red: 1, green: 1, blue: 1, alpha: 0.06)
        ] as CFArray,
        locations: [0.0, 0.45, 1.0]
    ) {
        ctx.drawLinearGradient(
            strokeGrad,
            start: CGPoint(x: iconRect.midX, y: iconRect.maxY),
            end: CGPoint(x: iconRect.midX, y: iconRect.minY),
            options: []
        )
    }
    ctx.restoreGState()

    guard let out = ctx.makeImage() else {
        fputs("❌ 生成主图失败\n", stderr)
        exit(1)
    }
    return out
}

func resize(_ image: CGImage, pixels: Int) -> CGImage {
    let cs = CGColorSpaceCreateDeviceRGB()
    let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue
    guard let ctx = CGContext(
        data: nil,
        width: pixels,
        height: pixels,
        bitsPerComponent: 8,
        bytesPerRow: pixels * 4,
        space: cs,
        bitmapInfo: bitmapInfo
    ) else {
        fputs("❌ 缩放失败 \(pixels)px\n", stderr)
        exit(1)
    }
    ctx.interpolationQuality = .high
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: pixels, height: pixels))
    return ctx.makeImage()!
}

let master = renderMaster1024(from: cgSrc)
writePNG(master, to: URL(fileURLWithPath: previewPath))

let targets: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024)
]

let setURL = URL(fileURLWithPath: iconsetPath)
for (filename, px) in targets {
    let scaled = (px == 1024) ? master : resize(master, pixels: px)
    writePNG(scaled, to: setURL.appendingPathComponent(filename))
}
SWIFT

/usr/bin/iconutil -c icns "$TMP_ICONSET" -o "$ICNS_OUT"
echo "✅ 已生成预览图: $PREVIEW_OUT"
echo "✅ 已生成 macOS 图标: $ICNS_OUT"
