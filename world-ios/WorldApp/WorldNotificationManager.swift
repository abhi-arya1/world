import Foundation
import UIKit
import UserNotifications

/// Delivers non-critical World & widget notifications locally on iOS (never critical alerts).
@MainActor
final class WorldNotificationManager: NSObject, ObservableObject, UNUserNotificationCenterDelegate {
    static let shared = WorldNotificationManager()

    @Published var authorizationStatus: UNAuthorizationStatus = .notDetermined

    private let center = UNUserNotificationCenter.current()

    override private init() {
        super.init()
        center.delegate = self
        Task { await refreshAuthorizationStatus() }
    }

    func refreshAuthorizationStatus() async {
        let settings = await center.notificationSettings()
        authorizationStatus = settings.authorizationStatus
    }

    func requestPermissionIfNeeded() async {
        let settings = await center.notificationSettings()
        authorizationStatus = settings.authorizationStatus
        if settings.authorizationStatus == .notDetermined {
            _ = try? await center.requestAuthorization(options: [.alert, .sound, .badge])
            await refreshAuthorizationStatus()
        }
        if authorizationStatus == .authorized || authorizationStatus == .provisional {
            UIApplication.shared.registerForRemoteNotifications()
        }
    }

    /// Deliver any unseen non-critical notifications from a computer.
    func deliverNew(_ items: [WorldNotification], from server: WorldServer) async {
        guard !items.isEmpty else { return }
        let seen = SharedStore.shared.loadSeenNotificationIDs(serverID: server.id)
        let unseen = items.filter { !seen.contains($0.id) }
        guard !unseen.isEmpty else { return }

        var updatedSeen = seen
        for item in unseen {
            updatedSeen.insert(item.id)
        }
        SharedStore.shared.saveSeenNotificationIDs(updatedSeen, serverID: server.id)

        // Avoid spamming old history on the very first sync
        if seen.isEmpty && unseen.count > 3 {
            return
        }

        let settings = await center.notificationSettings()
        guard settings.authorizationStatus == .authorized || settings.authorizationStatus == .provisional else {
            return
        }

        for item in unseen.prefix(5) {
            let content = UNMutableNotificationContent()
            content.title = item.title
            content.body = item.body
            content.subtitle = server.name
            content.threadIdentifier = item.widgetID ?? server.id
            // Non-critical only: passive when silent, active otherwise
            let isSilent = item.silent ?? false
            content.interruptionLevel = isSilent ? .passive : .active
            content.sound = isSilent ? nil : .default

            let req = UNNotificationRequest(
                identifier: "world.\(server.id).\(item.id)",
                content: content,
                trigger: nil
            )
            try? await center.add(req)
        }
    }

    // Show banners gently even while the app is open
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list]
    }
}
