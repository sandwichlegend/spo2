// What the app and the widgets both have: the paired computers, how to read one, and the Live Activity.
// Swift is only for what iOS offers to nothing else. See docs/adr/0006-swift-only-for-widgets.md.

import ActivityKit
import AppIntents
import Foundation
import Security

enum Theme: String, Codable { case instrument = "native", aqua, classic }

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
    var computers: [Paired] = []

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
    var cpu, memory, gpu, temperature, watts, down, up: Double?
    var line: [Double?]
    /// How many seconds the line goes back.
    var span: Double?

    var date: Date { Date(timeIntervalSince1970: at) }
}

extension Paired {
    /// Its reading now, or nil without an answer. The graph goes back `hours`, or with 0 only a few minutes.
    func read(hours: UInt32) async -> Reading? {
        guard let json = try? JSONEncoder().encode(server) else { return nil }
        let text = String(decoding: json, as: UTF8.self)
        return await withCheckedContinuation { done in
            DispatchQueue.global().async {
                guard let said = spo2_read(text, hours) else { return done.resume(returning: nil) }
                defer { spo2_free(said) }
                done.resume(returning: try? JSONDecoder().decode(Reading.self, from: Data(String(cString: said).utf8)))
            }
        }
    }
}

/// The Live Activity.
struct Follow: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var reading: Reading
        var theme: Theme
        /// Whether more readings follow by themselves.
        var live: Bool
    }

    var name: String
    var color: UInt32?

    static func content(_ reading: Reading, _ theme: Theme, live: Bool) -> ActivityContent<ContentState> {
        // The date is for when the app ends without a word. iOS may take a while to act on it.
        ActivityContent(state: ContentState(reading: reading, theme: theme, live: live), staleDate: live ? reading.date + 15 : nil)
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
            if let reading = await computer.read(hours: 0) {
                await activity.update(Follow.content(reading, shared.theme, live: false))
            }
        }
        return .result()
    }
}
