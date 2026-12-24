// Draws the app icon: a pulse on a dark tile. Usage: swift icon.swift OUT.iconset
import AppKit

let folder = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)

func draw(_ side: CGFloat) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(side), pixelsHigh: Int(side), bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    let tile = NSRect(x: 0, y: 0, width: side, height: side).insetBy(dx: side * 0.098, dy: side * 0.098)
    let shape = NSBezierPath(roundedRect: tile, xRadius: side * 0.18, yRadius: side * 0.18)
    NSGradient(
        starting: NSColor(red: 0.13, green: 0.15, blue: 0.14, alpha: 1),
        ending: NSColor(red: 0.04, green: 0.05, blue: 0.04, alpha: 1))!.draw(in: shape, angle: -90)
    let beat: [(CGFloat, CGFloat)] = [
        (0.2, 0.47), (0.35, 0.47), (0.41, 0.57), (0.47, 0.3), (0.55, 0.72), (0.61, 0.47), (0.8, 0.47),
    ]
    let line = NSBezierPath()
    line.move(to: NSPoint(x: beat[0].0 * side, y: beat[0].1 * side))
    beat.dropFirst().forEach { line.line(to: NSPoint(x: $0.0 * side, y: $0.1 * side)) }
    line.lineWidth = side * 0.042
    line.lineJoinStyle = .round
    line.lineCapStyle = .round
    NSColor(red: 0.56, green: 0.84, blue: 0.58, alpha: 1).setStroke()
    line.stroke()
    return bitmap.representation(using: .png, properties: [:])!
}

for size in [16, 32, 128, 256, 512] {
    try draw(CGFloat(size)).write(to: folder.appendingPathComponent("icon_\(size)x\(size).png"))
    try draw(CGFloat(size * 2)).write(to: folder.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
