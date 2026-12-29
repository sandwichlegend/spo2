// Puts an alert into words before iOS shows it. iOS starts this for each one, as only the iPhone can open them.

import Foundation
import UserNotifications

/// `Alert` in engine/src/alerts.rs.
private struct Alert: Decodable {
    var metric: Metric, value: Double, limit: Double

    var words: String {
        let name = switch metric {
        case .cpu, .gpu: metric.rawValue.uppercased()
        case .pressure: "Memory pressure"
        default: metric.rawValue.capitalized
        }
        return "\(name) is \(metric.words(value) ?? "–"), \(metric == .battery ? "under" : "over") your limit of \(metric.words(limit) ?? "–")."
    }
}

@objc(Service) final class Service: UNNotificationServiceExtension {
    override func didReceive(_ request: UNNotificationRequest, withContentHandler show: @escaping (UNNotificationContent) -> Void) {
        let content = request.content.mutableCopy() as! UNMutableNotificationContent
        let sealed = content.userInfo["sealed"] as? String ?? ""
        for computer in Shared.load().computers {
            guard let alert = unseal(sealed, computer.server.alertKey).flatMap({ try? JSONDecoder().decode(Alert.self, from: $0) }) else { continue }
            (content.title, content.body, content.threadIdentifier) = (computer.name, alert.words, computer.name)
            content.userInfo = ["computer": computer.name]
            break
        }
        show(content)
    }
}
