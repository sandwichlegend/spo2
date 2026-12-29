// What the app and the widgets both have: the paired computers, how to read one, and the Live Activity.
// Swift is only for what iOS offers to nothing else. See docs/adr/0006-swift-only-for-widgets.md.

import ActivityKit
import AppIntents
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

struct Paired: Codable, Hashable {
    var name: String, color: UInt32?, server: Server
}

/// What the app tells the widgets. It holds keys, so it is in the keychain, which both can open. This needs no
/// App Group, and it can be read once the iPhone was unlocked after it started.
struct Shared: Codable, Equatable {
    var theme = Theme.instrument
    /// Nil from an earlier version, until the app opens.
    var look: Style?
    var computers: [Paired] = []

    var style: Style { look ?? Style(theme: theme) }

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

/// `Reading` in src/reading.rs.
struct Reading: Codable, Hashable {
    var at: Double
    var cpu, memory, gpu, pressure, temperature, watts, fan, battery, down, up, disk: Double?
    var line: [Double?]
    /// How many seconds the line goes back.
    var span: Double?

    var date: Date { Date(timeIntervalSince1970: at) }
}

extension Paired {
    /// Its reading now, or nil without an answer. The graph goes back `hours`, or with 0 only a few minutes. Then it can be of something else than CPU.
    func read(hours: UInt32, graph: Metric = .cpu) async -> Reading? {
        guard let json = try? JSONEncoder().encode(server) else { return nil }
        let text = String(decoding: json, as: UTF8.self)
        return await withCheckedContinuation { done in
            DispatchQueue.global().async {
                guard let said = spo2_read(text, hours, graph.rawValue) else { return done.resume(returning: nil) }
                defer { spo2_free(said) }
                done.resume(returning: try? JSONDecoder().decode(Reading.self, from: Data(String(cString: said).utf8)))
            }
        }
    }
}

/// `Follow` in engine/src/direct_client.rs.
struct Asked: Encodable, Hashable {
    var token: String, key: String, graph: Metric, look: Style
    /// The user removed the activity, so the computer can stop.
    var ended = false

    init?(_ activity: Activity<Follow>, look: Style, ended: Bool = false) {
        guard let token = activity.pushToken else { return nil }
        self.token = token.hex
        (key, graph, self.look, self.ended) = (activity.attributes.key, look.main, look, ended)
    }
}

extension Paired {
    /// Has the computer send its readings to a Live Activity itself, through Apple. Returns whether it will.
    func ask(_ asked: Asked) async -> Bool {
        guard let server = try? JSONEncoder().encode(server), let asked = try? JSONEncoder().encode(asked) else { return false }
        return await withCheckedContinuation { done in
            DispatchQueue.global().async { done.resume(returning: spo2_ask(String(decoding: server, as: UTF8.self), String(decoding: asked, as: UTF8.self))) }
        }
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

/// The Live Activity. What it shows comes sealed, as most of it goes through SpO2's relay and Apple. Only the iPhone and
/// the computer have the key.
struct Follow: ActivityAttributes {
    struct ContentState: Codable, Hashable { var sealed: String }

    struct Shown: Codable {
        var reading: Reading
        var look: Style
        /// Whether more readings follow by themselves.
        var live: Bool
    }

    var name: String
    var color: UInt32?
    var key = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0).hex }

    private var secret: SymmetricKey { SymmetricKey(data: Data(hex: key) ?? Data()) }

    /// No figures at all if someone without the key made it.
    func open(_ state: ContentState) -> Shown {
        let plain = Data(hex: state.sealed).flatMap { try? ChaChaPoly.open(ChaChaPoly.SealedBox(combined: $0), using: secret) }
        return plain.flatMap { try? JSONDecoder().decode(Shown.self, from: $0) }
            ?? Shown(reading: Reading(at: Date.now.timeIntervalSince1970, line: []), look: Style(theme: .instrument), live: false)
    }

    func content(_ reading: Reading, _ look: Style, live: Bool, patience: TimeInterval = 15) -> ActivityContent<ContentState> {
        let plain = try? JSONEncoder().encode(Shown(reading: reading, look: look, live: live))
        let sealed = plain.flatMap { try? ChaChaPoly.seal($0, using: secret).combined.hex } ?? ""
        // The date is for when the readings stop without a word. iOS may take a while to act on it.
        return ActivityContent(state: ContentState(sealed: sealed), staleDate: live ? reading.date + patience : nil)
    }
}

/// The button on the Live Activity. iOS runs this in the app, which it starts for it.
struct RefreshFollowed: LiveActivityIntent {
    static let title: LocalizedStringResource = "Read the Computer Again"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        let shared = Shared.load()
        for activity in Activity<Follow>.activities {
            guard let computer = shared.computers.first(where: { $0.name == activity.attributes.name }) else { continue }
            if let reading = await computer.read(hours: 0, graph: shared.style.main) {
                await activity.update(activity.attributes.content(reading, shared.style, live: false))
            }
        }
        return .result()
    }
}
