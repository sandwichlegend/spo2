// What the app, the widgets and the alerts all have: the paired computers, and words for readings.
// Swift is only for what iOS offers to nothing else. See docs/adr/0006-swift-only-for-widgets.md.

import CryptoKit
import Foundation
import Security

enum Theme: String, Codable { case instrument = "native", aqua, classic }

/// `Metric` in app/src/config.rs, without the clock.
enum Metric: String, Codable { case cpu, gpu, memory, pressure, temperature, power, fan, network, disk, battery }

/// How the Live Activity looks, as chosen in the app.
struct Style: Codable, Hashable {
    var theme: Theme
    /// The large reading, with the graph, and the small ones.
    var main = Metric.cpu, others = [Metric.memory, .temperature, .power, .network]
}

struct Server: Codable, Hashable {
    var `private`: String, server: String, port: Int, addresses: [String]
}

/// `Alert` in app/src/config.rs. The battery's limit is the least, the others' the most.
struct Rule: Codable, Hashable {
    var metric: Metric, limit: Int
}

struct Paired: Codable, Hashable {
    var name: String, color: UInt32?, server: Server, alerts: [Rule]
}

/// What the app tells the widgets. It holds keys, so it is in the keychain, which both can open. This needs no
/// App Group, and it can be read once the iPhone was unlocked after it started.
struct Shared: Codable, Equatable {
    var look = Style(theme: .instrument)
    var computers: [Paired] = []
    /// Those removed here that may still send alerts, until they heard. Only the app sets it.
    var leaving: [Paired]?

    private static let item: [CFString: Any] = [
        kSecClass: kSecClassGenericPassword, kSecAttrService: "computers", kSecAttrAccount: "SpO2",
        kSecUseDataProtectionKeychain: true,
    ]

    static func load() -> Shared {
        var found: CFTypeRef?
        SecItemCopyMatching(item.merging([kSecReturnData: true]) { $1 } as CFDictionary, &found)
        return (found as? Data).flatMap { try? JSONDecoder().decode(Shared.self, from: $0) } ?? Shared()
    }

    func save() {
        guard let data = try? JSONEncoder().encode(self) else { return }
        let new: [CFString: Any] = [kSecValueData: data, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        var status = SecItemUpdate(Shared.item as CFDictionary, new as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(Shared.item.merging(new) { $1 } as CFDictionary, nil)
        }
        if status != errSecSuccess { NSLog("spo2: can't share the computers with the widgets: %d", status) }
    }
}

extension Data {
    var hex: String { map { String(format: "%02x", $0) }.joined() }

    init?(hex: String) {
        let digits = Array(hex.utf8)
        let bytes = stride(from: 0, to: digits.count - 1, by: 2).compactMap { UInt8(String(decoding: digits[$0...$0 + 1], as: UTF8.self), radix: 16) }
        guard bytes.count * 2 == digits.count else { return nil }
        self.init(bytes)
    }
}

/// What only someone with the key can have sealed.
func unseal(_ sealed: String, _ key: SymmetricKey) -> Data? {
    Data(hex: sealed).flatMap { try? ChaChaPoly.open(ChaChaPoly.SealedBox(combined: $0), using: key) }
}

extension Server {
    /// Seals its alerts. It is made from the key that this iPhone has for the computer, which it doesn't give away.
    var alertKey: SymmetricKey {
        SymmetricKey(data: HMAC<SHA256>.authenticationCode(for: Data("spo2 alerts".utf8), using: SymmetricKey(data: Data(hex: `private`) ?? Data())))
    }
}

func perSecond(_ value: Double?) -> String {
    guard var value else { return "–" }
    for unit in ["KB/s", "MB/s"] {
        value /= 1000
        if value < 999.5 { return String(format: value < 9.95 && unit != "KB/s" ? "%.1f " : "%.0f ", value) + unit }
    }
    return String(format: "%.1f GB/s", value / 1000)
}

extension Metric {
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

/// Opens the app at one computer. See `opened` in app/src/ui/phone.rs.
func link(_ name: String) -> URL? {
    name.addingPercentEncoding(withAllowedCharacters: .alphanumerics).flatMap { URL(string: "spo2://computer/" + $0) }
}
