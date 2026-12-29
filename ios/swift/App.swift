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
    let content = Follow.content(new.reading, new.theme, live: true)
    if let activity = running.first(where: { $0.attributes.name == new.name }) {
        next { await activity.update(content) }
        return true
    }
    unfollow()
    return (try? Activity.request(attributes: Follow(name: new.name, color: new.color), content: content)) != nil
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
        let now = activity.content.state
        next { await activity.update(Follow.content(now.reading, now.theme, live: false)) }
    }
    next { await MainActor.run { if extra != .invalid { stop() } } }
}
