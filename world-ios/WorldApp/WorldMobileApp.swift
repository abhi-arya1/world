import SwiftUI
import UIKit
import UserNotifications

final class WorldAppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    static let apnsTokenDidUpdate = Notification.Name("WorldAPNsTokenDidUpdate")
    static var latestDeviceToken: String?

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        return true
    }

    func application(
        _ application: UIApplication,
        didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data
    ) {
        let hex = deviceToken.map { String(format: "%02x", $0) }.joined()
        Self.latestDeviceToken = hex
        NotificationCenter.default.post(name: Self.apnsTokenDidUpdate, object: hex)
    }

    func application(
        _ application: UIApplication,
        didFailToRegisterForRemoteNotificationsWithError error: Error
    ) {
        // Simulator or unsigned builds will land here; local polling remains as fallback.
    }

    // Show banners + sound even when World is in the foreground.
    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completionHandler([.banner, .sound, .badge])
    }
}

@main
struct WorldMobileApp: App {
    @UIApplicationDelegateAdaptor(WorldAppDelegate.self) private var appDelegate
    @StateObject private var state = AppState()

    var body: some Scene {
        WindowGroup {
            WorldRootContainer()
                .environmentObject(state)
                .preferredColorScheme(state.preferredColorScheme)
                .onOpenURL { url in
                    state.handleIncomingURL(url)
                }
                .task {
                    state.bootstrapNotificationsIfEnabled()
                }
                .onReceive(NotificationCenter.default.publisher(for: WorldAppDelegate.apnsTokenDidUpdate)) { note in
                    if let hex = note.object as? String {
                        state.handleAPNsToken(hex)
                    }
                }
        }
    }
}

private struct WorldRootContainer: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.colorScheme) private var colorScheme

    private var palette: WorldPalette {
        WorldPalette.themed(dark: colorScheme == .dark, preset: state.themePreset)
    }

    var body: some View {
        ContentView()
            .environment(\.worldPalette, palette)
            .tint(palette.accent)
    }
}
