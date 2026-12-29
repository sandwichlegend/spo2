// The app's three themes, as a widget can have them. The colours are those of app/src/ui.

import SwiftUI
import WidgetKit

func hex(_ rgb: UInt32) -> Color {
    Color(red: Double(rgb >> 16 & 255) / 255, green: Double(rgb >> 8 & 255) / 255, blue: Double(rgb & 255) / 255)
}

struct Look {
    var theme: Theme
    /// Whether iOS leaves the colours alone. If not, it takes the background away and tints the rest.
    var plain = true

    var ink: Color { hex([.instrument: 0xeef9ff, .aqua: 0x2b2f1e, .classic: 0x000000][theme]!) }
    var mute: Color { hex([.instrument: 0xa2b6bf, .aqua: 0x5c6349, .classic: 0x444444][theme]!) }
    var cpu: Color { theme == .instrument ? hex(0x55efd0) : ink }
    /// The filled part of a bar, and the rest of it.
    var bar: Color { hex([.instrument: 0x6fbcff, .aqua: 0x4d543a, .classic: 0x333399][theme]!) }
    var track: Color { ink.opacity(0.16) }

    /// Like `busy` in app/src/ui/readout.rs.
    func cpu(at value: Double?) -> Color { value ?? 0 >= 90 ? hex(theme == .instrument ? 0xffb256 : 0xae5108) : cpu }
    var rule: Color { [.instrument: hex(0xb0d4dc).opacity(0.14), .aqua: hex(0x5a6140).opacity(0.24), .classic: .black][theme]! }

    func words(_ size: CGFloat, strong: Bool = false) -> Font {
        switch theme {
        case .instrument: .system(size: size, weight: strong ? .semibold : .medium).monospacedDigit()
        case .aqua: .custom(strong ? "HelveticaNeue-Bold" : "HelveticaNeue", fixedSize: size)
        case .classic: .custom(strong ? "ChicagoFLF" : "Verdana", fixedSize: strong ? size : size - 1)
        }
    }

    func figure(_ size: CGFloat) -> Font {
        switch theme {
        case .instrument: .system(size: size, weight: .medium).monospacedDigit()
        case .aqua: .custom("HelveticaNeue", fixedSize: size)
        case .classic: .custom("ChicagoFLF", fixedSize: size * 0.88)
        }
    }

    @ViewBuilder var background: some View {
        switch theme {
        case .instrument: LinearGradient(colors: [hex(0x122329), hex(0x081217)], startPoint: .top, endPoint: .bottom)
        case .aqua:
            LinearGradient(stops: [.init(color: hex(0xdfe5c4), location: 0), .init(color: hex(0xeef2d8), location: 0.22),
                                   .init(color: hex(0xf4f7e4), location: 0.6), .init(color: hex(0xe9eed2), location: 1)],
                           startPoint: .top, endPoint: .bottom)
        case .classic: Color.white
        }
    }

    /// The grey behind the first and last line in Classic.
    @ViewBuilder var edge: some View {
        if theme == .classic, plain { hex(0xdddddd) } else { Color.clear }
    }
}

/// CPU until now, from 0 to 100%.
struct Graph: View {
    var line: [Double?]
    var look: Look
    /// What the figure beside it says.
    var now: Double?

    var body: some View {
        Canvas { context, size in
            switch look.theme {
            case .instrument: trace(context, size)
            case .aqua: cells(context, size)
            case .classic: steps(context, size)
            }
        }
        .accessibilityHidden(true)
    }

    private func share(_ value: Double) -> CGFloat { min(max(value / 100, 0), 1) }

    private func trace(_ context: GraphicsContext, _ size: CGSize) {
        let step = size.width / CGFloat(max(line.count - 1, 1))
        var path = Path(), last: CGPoint?
        for (i, value) in line.enumerated() {
            guard let value else { last = nil; continue }
            let point = CGPoint(x: CGFloat(i) * step, y: 1 + (1 - share(value)) * (size.height - 2))
            if last == nil { path.move(to: point) } else { path.addLine(to: point) }
            last = point
        }
        for i in 0...2 {
            let y = 0.5 + CGFloat(i) * (size.height - 1) / 2
            context.stroke(Path { $0.move(to: CGPoint(x: 0, y: y)); $0.addLine(to: CGPoint(x: size.width, y: y)) }, with: .color(hex(0x96bac3).opacity(0.12)), lineWidth: 1)
        }
        context.stroke(path, with: .color(look.cpu(at: now)), style: StrokeStyle(lineWidth: 1.5, lineJoin: .round))
        if let last {
            context.fill(Path(ellipseIn: CGRect(x: min(last.x, size.width - 2.5) - 2.5, y: last.y - 2.5, width: 5, height: 5)), with: .color(look.cpu(at: now)))
        }
    }

    /// Small squares, as on a liquid crystal display.
    private func cells(_ context: GraphicsContext, _ size: CGSize) {
        let each: CGFloat = 3, columns = Int((size.width + 1) / each), rows = Int((size.height + 1) / each)
        var lit = Path(), unlit = Path()
        for column in 0..<columns {
            let value = line.isEmpty ? nil : line[column * line.count / columns]
            let high = value.map { max(1, Int((share($0) * CGFloat(rows)).rounded())) } ?? 0
            for row in 0..<rows {
                let cell = CGRect(x: CGFloat(column) * each, y: size.height - CGFloat(row + 1) * each + 1, width: 2, height: 2)
                if row < high { lit.addRect(cell) } else { unlit.addRect(cell) }
            }
        }
        context.fill(lit, with: .color(hex(0x4d543a)))
        context.fill(unlit, with: .color(hex(0x4d543a).opacity(0.075)))
    }

    /// Whole columns with nothing smoothed.
    private func steps(_ context: GraphicsContext, _ size: CGSize) {
        let wide = size.width / CGFloat(max(line.count, 1))
        var under = Path(), edge = Path(), before: CGFloat?
        for (i, value) in line.enumerated() {
            guard let value else { before = nil; continue }
            let x = CGFloat(i) * wide, y = 1 + ((1 - share(value)) * (size.height - 3)).rounded()
            under.addRect(CGRect(x: x, y: y, width: wide, height: size.height - y))
            if let before { edge.addRect(CGRect(x: x, y: min(before, y), width: 1, height: abs(before - y) + 1)) }
            edge.addRect(CGRect(x: x, y: y, width: wide, height: 1))
            before = y
        }
        // Tinted, only how opaque it is tells the two apart.
        context.fill(under, with: .color(look.plain ? hex(0xccccff) : hex(0xccccff).opacity(0.3)))
        context.fill(edge, with: .color(hex(0x333399)))
        context.fill(Path(CGRect(x: 0, y: 0, width: 1, height: size.height)), with: .color(.black))
        context.fill(Path(CGRect(x: 0, y: size.height - 1, width: size.width, height: 1)), with: .color(.black))
    }
}

func percent(_ value: Double?) -> String { value.map { "\(Int($0.rounded()))%" } ?? "–" }

func perSecond(_ value: Double?) -> String {
    guard var value else { return "–" }
    for unit in ["KB/s", "MB/s"] {
        value /= 1000
        if value < 999.5 { return String(format: value < 9.95 && unit != "KB/s" ? "%.1f " : "%.0f ", value) + unit }
    }
    return String(format: "%.1f GB/s", value / 1000)
}

/// "3 h ago", where a graph begins.
func ago(_ span: Double) -> String { span >= 3600 ? "\(Int(span / 3600)) h ago" : span >= 60 ? "\(Int(span / 60)) min ago" : "\(Int(span)) s ago" }

extension Metric {
    var name: String {
        switch self {
        case .cpu: "CPU"
        case .gpu: "GPU"
        case .temperature: "Temp"
        default: rawValue.capitalized
        }
    }

    /// Before a small reading, unless its unit says enough.
    var sign: String {
        switch self {
        case .temperature, .power, .fan: ""
        case .network: "↓"
        case .memory: "Mem"
        default: name
        }
    }

    func words(_ value: Double?) -> String? {
        guard let value else { return nil }
        let whole = Int(value.rounded())
        switch self {
        case .temperature: return "\(whole)°"
        case .power: return whole > 0 ? "\(whole) W" : nil
        case .fan: return "\(whole) rpm"
        case .network, .disk: return perSecond(value)
        default: return "\(whole)%"
        }
    }
}

extension Reading {
    subscript(metric: Metric) -> Double? {
        switch metric {
        case .cpu: cpu
        case .gpu: gpu
        case .memory: memory
        case .pressure: pressure
        case .temperature: temperature
        case .power: watts
        case .fan: fan
        case .network: down
        case .disk: disk
        case .battery: battery
        }
    }
}

/// "71° · 42 W", of what there is.
func facts(_ reading: Reading) -> String {
    [reading.temperature.map { "\(Int($0.rounded()))°" }, reading.watts.flatMap { $0 > 0 ? "\(Int($0.rounded())) W" : nil }]
        .compactMap { $0 }.joined(separator: " · ")
}

/// Opens the app at one computer. See `opened` in app/src/ui/phone.rs.
func link(_ name: String) -> URL? {
    name.addingPercentEncoding(withAllowedCharacters: .alphanumerics).flatMap { URL(string: "spo2://computer/" + $0) }
}
