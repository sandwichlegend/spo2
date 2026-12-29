// What the Rust app asks of iOS through Swift. The other side is src/live.rs.

import ActivityKit
import UIKit
import WidgetKit

private func decode<T: Decodable>(_ text: UnsafePointer<CChar>) -> T? {
    try? JSONDecoder().decode(T.self, from: Data(String(cString: text).utf8))
}

private var running: [Activity<Follow>] {
    Activity<Follow>.activities.filter { $0.activityState == .active || $0.activityState == .stale }
}

/// Changes to the Live Activity, one after another. Only the thread that looks after the connections makes any.
nonisolated(unsafe) private var last: Task<Void, Never>?

private func next(_ change: @escaping @Sendable () async -> Void) {
    last = Task { [last] in
        await last?.value
        await change()
    }
}

/// Has the computer that an activity follows go on with it when iOS stops the app.
private actor Asker {
    private var asked: [Asked: Date] = [:]
    private var watched: Set<String> = []
    private var kept: Set<String> = []

    /// Whether the computer will.
    func keeps(_ activity: Activity<Follow>) -> Bool { kept.contains(activity.id) }

    /// Asks again every few minutes, in case the computer forgot.
    func ask(_ activity: Activity<Follow>) async {
        if watched.insert(activity.id).inserted {
            // iOS gives the token a moment after the activity begins, and may change it.
            Task { for await _ in activity.pushTokenUpdates { await ask(activity) } }
        }
        let shared = Shared.load()
        guard let new = Asked(activity, theme: shared.theme), let computer = shared.computers.first(where: { $0.name == activity.attributes.name }) else { return }
        guard asked[new].map({ $0 < .now }) ?? true else { return }
        asked[new] = .now + 15
        if await computer.ask(new) {
            asked[new] = .now + 5 * 60
            kept.insert(activity.id)
        } else {
            kept.remove(activity.id)
        }
    }
}

private let asker = Asker()

@_cdecl("spo2_share")
public func share(_ text: UnsafePointer<CChar>) {
    guard let shared: Shared = decode(text), shared != Shared.load() else { return }
    shared.save()
    WidgetCenter.shared.reloadAllTimelines()
}

private struct Followed: Decodable {
    var name: String, color: UInt32?, theme: Theme, reading: Reading
}

@_cdecl("spo2_follow")
public func follow(_ text: UnsafePointer<CChar>) -> Bool {
    guard let new: Followed = decode(text) else { return true }
    if let activity = running.first(where: { $0.attributes.name == new.name }) {
        next { await activity.update(activity.attributes.content(new.reading, new.theme, live: true)) }
        Task { await asker.ask(activity) }
        return true
    }
    unfollow()
    let follow = Follow(name: new.name, color: new.color)
    guard let activity = try? Activity.request(attributes: follow, content: follow.content(new.reading, new.theme, live: true), pushType: .token) else { return false }
    Task { await asker.ask(activity) }
    return true
}

@_cdecl("spo2_followed")
public func followed(_ name: UnsafePointer<CChar>) -> Bool {
    let name = String(cString: name)
    return running.contains { $0.attributes.name == name }
}

@_cdecl("spo2_unfollow")
public func unfollow() {
    for activity in Activity<Follow>.activities {
        next { await activity.end(nil, dismissalPolicy: .immediate) }
        let shared = Shared.load()
        guard let ended = Asked(activity, theme: shared.theme, ended: true), let computer = shared.computers.first(where: { $0.name == activity.attributes.name }) else { continue }
        Task { _ = await computer.ask(ended) }
    }
}

@MainActor private var extra = UIBackgroundTaskIdentifier.invalid

@MainActor private func stop() {
    UIApplication.shared.endBackgroundTask(extra)
    extra = .invalid
}

@_cdecl("spo2_linger")
public func linger() {
    MainActor.assumeIsolated {
        guard extra == .invalid else { return }
        extra = UIApplication.shared.beginBackgroundTask { MainActor.assumeIsolated { stop() } }
    }
}

@_cdecl("spo2_rest")
public func rest() {
    WidgetCenter.shared.reloadAllTimelines()
    for activity in running {
        next {
            let now = activity.attributes.open(activity.content.state)
            // Long enough for the computer's own readings to arrive.
            await activity.update(activity.attributes.content(now.reading, now.theme, live: await asker.keeps(activity), patience: 120))
        }
    }
    next { await MainActor.run { if extra != .invalid { stop() } } }
}
