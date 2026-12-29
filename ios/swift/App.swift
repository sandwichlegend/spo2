// What the Rust app asks of iOS through Swift. The other side is src/live.rs.

import ActivityKit
import CryptoKit
import os
import UIKit
import UserNotifications
import WidgetKit

private func decode<T: Decodable>(_ text: UnsafePointer<CChar>) -> T? {
    try? JSONDecoder().decode(T.self, from: Data(String(cString: text).utf8))
}

private var running: [Activity<Follow>] {
    Activity<Follow>.activities.filter { $0.activityState == .active || $0.activityState == .stale }
}

/// `Follow` in engine/src/direct_client.rs.
private struct Asked: Encodable, Hashable {
    var token: String, key: String, graph: Metric, look: Style
    /// The user removed the activity, so the computer can stop.
    var ended = false

    init?(_ activity: Activity<Follow>, look: Style, ended: Bool = false) {
        guard let token = activity.pushToken else { return nil }
        self.token = token.hex
        (key, graph, self.look, self.ended) = (activity.attributes.key, look.main, look, ended)
    }
}

/// `Alerts` there.
private struct Alerting: Encodable, Equatable {
    var token = "", key = "", rules: [Rule] = []
}

/// `Greeting` there. A paired computer needs no name.
private struct Greeting: Encodable {
    var name = "", follow: Asked?, alerts: Alerting?
}

/// What came of a greeting. An older computer doesn't do all of it.
private struct Answer: OptionSet {
    let rawValue: UInt8
    static let heard = Answer(rawValue: 1), follows = Answer(rawValue: 2), alerts = Answer(rawValue: 4)
}

extension Paired {
    fileprivate func ask(_ greeting: Greeting) async -> Answer {
        guard let server = try? JSONEncoder().encode(server), let greeting = try? JSONEncoder().encode(greeting) else { return [] }
        return await withCheckedContinuation { done in
            DispatchQueue.global().async { done.resume(returning: Answer(rawValue: spo2_ask(String(decoding: server, as: UTF8.self), String(decoding: greeting, as: UTF8.self)))) }
        }
    }
}

/// Changes to the Live Activities, one after another. Only the thread that looks after the connections makes any.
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
    private var stopped: Set<String> = []
    private var before: [Server: Task<Answer, Never>] = [:]

    /// Whether the computer will.
    func keeps(_ activity: Activity<Follow>) -> Bool { kept.contains(activity.id) }

    /// Asks again every few minutes, in case the computer forgot.
    func ask(_ activity: Activity<Follow>) async {
        if watched.insert(activity.id).inserted {
            // iOS gives the token a moment after the activity begins, and may change it.
            Task { for await _ in activity.pushTokenUpdates { await ask(activity) } }
        }
        let shared = Shared.load()
        guard !stopped.contains(activity.id), running.contains(where: { $0.id == activity.id }) else { return }
        guard let new = Asked(activity, look: shared.look), let computer = shared.computers.first(where: { $0.name == activity.attributes.name }) else { return }
        guard asked[new].map({ $0 < .now }) ?? true else { return }
        asked[new] = .now + 15
        if await say(Greeting(follow: new), to: computer).contains(.follows) {
            asked[new] = .now + 5 * 60
            kept.insert(activity.id)
        } else {
            kept.remove(activity.id)
        }
    }

    func stop(_ activity: Activity<Follow>, with ended: Asked, on computer: Paired) async {
        stopped.insert(activity.id)
        _ = await say(Greeting(follow: ended), to: computer)
    }

    /// One after another, so that the last word is the one that counts.
    func say(_ greeting: Greeting, to computer: Paired) async -> Answer {
        let task = Task { [last = before[computer.server]] in
            _ = await last?.value
            return await computer.ask(greeting)
        }
        before[computer.server] = task
        return await task.value
    }
}

private let asker = Asker()

/// Why a computer sends no alerts yet. `alert_trouble` in src/live.rs has the words.
private enum Trouble: UInt8 { case none, refused, waiting, old }

private let troubles = OSAllocatedUnfairLock<[String: Trouble]>(initialState: [:])

/// Tells the computers which alerts the user wants, until each has heard.
private actor Alerter {
    private var token: String?
    /// What each was sent last, unless that failed.
    private var told: [Server: Alerting] = [:]
    /// The computers that may still send some, also after the app was closed.
    private var armed = Set(UserDefaults.standard.stringArray(forKey: "alerting") ?? []) {
        didSet { UserDefaults.standard.set(Array(armed), forKey: "alerting") }
    }
    private var next: Task<Void, Never>?

    func receive(_ token: String) {
        self.token = token
        tell()
    }

    /// Waits for a moment, as the user may press more than once.
    func tell(after seconds: Double = 1) {
        next?.cancel()
        next = Task {
            guard (try? await Task.sleep(for: .seconds(seconds))) != nil else { return }
            // From here on, a later change doesn't stop it but follows it.
            Task { if await run() { tell(after: 15) } }
        }
    }

    /// Whether to try again.
    private func run() async -> Bool {
        let shared = Shared.load()
        for gone in shared.leaving ?? [] {
            Task {
                guard await asker.say(Greeting(alerts: Alerting()), to: gone).contains(.heard) else { return }
                sharing.withLock {
                    var shared = Shared.load()
                    shared.leaving?.removeAll { $0 == gone }
                    shared.save()
                }
            }
        }
        let computers = shared.computers.filter { !$0.alerts.isEmpty || armed.contains($0.server.server) }
        guard !computers.isEmpty else { return false }
        // It asks the user only the first time.
        let allowed = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) ?? false
        if allowed, token == nil { await UIApplication.shared.registerForRemoteNotifications() }
        var again = false
        // At once, as one that is off takes a while.
        for (name, said) in computers.map({ computer in (computer.name, Task { await tell(computer, allowed) }) }) {
            let trouble = await said.value
            troubles.withLock { $0[name] = trouble }
            again = again || trouble == .waiting
        }
        return again
    }

    private func tell(_ computer: Paired, _ allowed: Bool) async -> Trouble {
        var new = Alerting()
        if !computer.alerts.isEmpty {
            guard allowed else { return .refused }
            guard let token else { return .waiting }
            new = Alerting(token: token, key: computer.server.alertKey.withUnsafeBytes { Data($0).hex }, rules: computer.alerts)
        }
        guard told[computer.server] != new else { return .none }
        // The user may have removed it meanwhile.
        let isPaired = sharing.withLock {
            armed.insert(computer.server.server)
            return Shared.load().computers.contains { $0.server == computer.server }
        }
        guard isPaired else { return .none }
        told[computer.server] = new
        let answer = await asker.say(Greeting(alerts: new), to: computer)
        // Something newer was sent.
        guard told[computer.server] == new else { return .none }
        if answer.contains(.alerts) {
            if new.rules.isEmpty { armed.remove(computer.server.server) }
            return .none
        }
        told[computer.server] = nil
        return answer.contains(.heard) ? .old : .waiting
    }
}

private let alerter = Alerter()

@_cdecl("spo2_alert_trouble")
public func alertTrouble(_ name: UnsafePointer<CChar>) -> UInt8 {
    let name = String(cString: name)
    return troubles.withLock { $0[name] ?? .none }.rawValue
}

@_cdecl("spo2_token")
public func receive(_ token: UnsafePointer<CChar>) {
    let token = String(cString: token)
    Task { await alerter.receive(token) }
}

/// What becomes of an alert that the user taps, or that comes while the app is open.
private final class Taps: NSObject, UNUserNotificationCenterDelegate {
    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions { [.banner, .list, .sound] }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        guard let name = response.notification.request.content.userInfo["computer"] as? String, let link = link(name) else { return }
        _ = await UIApplication.shared.open(link)
    }
}

private let taps = Taps()

/// Before the app runs, or iOS doesn't say which alert started it.
@_cdecl("spo2_start")
public func start() { UNUserNotificationCenter.current().delegate = taps }

/// Held to change what is shared.
private let sharing = NSLock()

@_cdecl("spo2_share")
public func share(_ text: UnsafePointer<CChar>) {
    guard var shared: Shared = decode(text) else { return }
    sharing.withLock {
        let armed = UserDefaults.standard.stringArray(forKey: "alerting") ?? []
        let old = Shared.load()
        shared.leaving = ((old.leaving ?? []) + old.computers).filter { gone in
            armed.contains(gone.server.server) && !shared.computers.contains { $0.server == gone.server }
        }
        guard shared != old else { return }
        shared.save()
        WidgetCenter.shared.reloadAllTimelines()
    }
    Task { await alerter.tell() }
}

private struct Followed: Decodable {
    var name: String, color: UInt32?, look: Style, reading: Reading
    /// The user just asked for it. Without that, one that is gone was removed on the Lock Screen.
    var begins: Bool
}

/// What came of it. `follow` in src/live.rs has the words.
private enum Began: UInt8 { case shown, gone, off, full, failed }

@_cdecl("spo2_follow")
public func follow(_ text: UnsafePointer<CChar>) -> UInt8 { began(text).rawValue }

private func began(_ text: UnsafePointer<CChar>) -> Began {
    guard let new: Followed = decode(text) else { return .shown }
    if let activity = running.first(where: { $0.attributes.name == new.name }) {
        next { await activity.update(activity.attributes.content(new.reading, new.look, live: true)) }
        Task { await asker.ask(activity) }
        return .shown
    }
    guard new.begins else { return .gone }
    let follow = Follow(name: new.name, color: new.color)
    do {
        let activity = try Activity.request(attributes: follow, content: follow.content(new.reading, new.look, live: true), pushType: .token)
        Task { await asker.ask(activity) }
        return .shown
    } catch ActivityAuthorizationError.denied {
        return .off
    } catch ActivityAuthorizationError.targetMaximumExceeded, ActivityAuthorizationError.globalMaximumExceeded {
        return .full
    } catch {
        NSLog("spo2: can't start a Live Activity: %@", "\(error)")
        return .failed
    }
}

@_cdecl("spo2_followed")
public func followed(_ name: UnsafePointer<CChar>) -> Bool {
    let name = String(cString: name)
    return running.contains { $0.attributes.name == name }
}

@_cdecl("spo2_unfollow")
public func unfollow(_ name: UnsafePointer<CChar>) {
    let name = String(cString: name)
    for activity in Activity<Follow>.activities where activity.attributes.name == name {
        next { await activity.end(nil, dismissalPolicy: .immediate) }
        let shared = Shared.load()
        guard let ended = Asked(activity, look: shared.look, ended: true), let computer = shared.computers.first(where: { $0.name == activity.attributes.name }) else { continue }
        Task { await asker.stop(activity, with: ended, on: computer) }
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
            await activity.update(activity.attributes.content(now.reading, now.look, live: await asker.keeps(activity), patience: 120))
        }
    }
    next { await MainActor.run { if extra != .invalid { stop() } } }
}
