// What the app and the widgets both have: how to read a computer, and the Live Activity.

import ActivityKit
import AppIntents
import CryptoKit
import Foundation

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
    /// Its reading now, or nil without an answer. The graph goes back `hours`, or with 0 only a few minutes.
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
        unseal(state.sealed, secret).flatMap { try? JSONDecoder().decode(Shown.self, from: $0) }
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
        // At once, as one that is off takes a while.
        var updates: [Task<Void, Never>] = []
        for activity in Activity<Follow>.activities {
            guard let computer = shared.computers.first(where: { $0.name == activity.attributes.name }) else { continue }
            updates.append(Task {
                guard let reading = await computer.read(hours: 0, graph: shared.look.main) else { return }
                await activity.update(activity.attributes.content(reading, shared.look, live: false))
            })
        }
        for update in updates { await update.value }
        return .result()
    }
}
