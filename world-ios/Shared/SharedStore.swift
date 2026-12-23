import Foundation
import Security

/// Shared App Group storage accessed by both the main iOS app and the WidgetKit extension.
public final class SharedStore {
    public static let appGroupID = "group.group.dev.abhia.world"
    public static let shared = SharedStore()

    private let defaults: UserDefaults
    private let serversKey = "world.paired.servers.v1"
    private let activeServerKey = "world.active.server.id.v1"
    private let appearanceKey = "world.appearance.mode.v1"
    private let themePresetKey = "world.theme.preset.v1"
    private let snapshotPrefix = "world.widget.snapshot.v1."

    private init() {
        if let groupDefaults = UserDefaults(suiteName: Self.appGroupID) {
            self.defaults = groupDefaults
            // One-time migration: earlier builds without an App Group entitlement fell back
            // to UserDefaults.standard, so paired servers lived only in the main app's container.
            // Copy them into the shared App Group container so WidgetKit can see them immediately.
            if groupDefaults.data(forKey: serversKey) == nil,
               let legacyServers = UserDefaults.standard.data(forKey: serversKey) {
                groupDefaults.set(legacyServers, forKey: serversKey)
                if let active = UserDefaults.standard.string(forKey: activeServerKey) {
                    groupDefaults.set(active, forKey: activeServerKey)
                }
                if let appearance = UserDefaults.standard.string(forKey: appearanceKey) {
                    groupDefaults.set(appearance, forKey: appearanceKey)
                }
                if let theme = UserDefaults.standard.string(forKey: themePresetKey) {
                    groupDefaults.set(theme, forKey: themePresetKey)
                }
                if let list = try? JSONDecoder().decode([WorldServer].self, from: legacyServers) {
                    for srv in list {
                        let key = snapshotPrefix + srv.id
                        if let snap = UserDefaults.standard.data(forKey: key) {
                            groupDefaults.set(snap, forKey: key)
                        }
                    }
                }
            }
        } else {
            self.defaults = .standard
        }
    }

    public func loadServers() -> [WorldServer] {
        guard let data = defaults.data(forKey: serversKey),
              let list = try? JSONDecoder().decode([WorldServer].self, from: data) else {
            return []
        }
        return list
    }

    public func saveServers(_ servers: [WorldServer]) {
        if let data = try? JSONEncoder().encode(servers) {
            defaults.set(data, forKey: serversKey)
        }
    }

    public func homeServer() -> WorldServer? {
        let list = loadServers()
        return list.first(where: { $0.isHome }) ?? list.first
    }

    public func loadActiveServerID() -> String? {
        defaults.string(forKey: activeServerKey)
    }

    public func saveActiveServerID(_ id: String?) {
        if let id {
            defaults.set(id, forKey: activeServerKey)
        } else {
            defaults.removeObject(forKey: activeServerKey)
        }
    }

    public func loadAppearance() -> AppearanceMode {
        guard let raw = defaults.string(forKey: appearanceKey),
              let mode = AppearanceMode(rawValue: raw) else {
            return .system
        }
        return mode
    }

    public func saveAppearance(_ mode: AppearanceMode) {
        defaults.set(mode.rawValue, forKey: appearanceKey)
    }

    public func loadThemePreset() -> ThemePreset {
        guard let raw = defaults.string(forKey: themePresetKey),
              let preset = ThemePreset(rawValue: raw) else {
            return .obsidian
        }
        return preset
    }

    public func saveThemePreset(_ preset: ThemePreset) {
        defaults.set(preset.rawValue, forKey: themePresetKey)
    }

    public func saveSnapshot(_ snapshot: WidgetSnapshot) {
        if let data = try? JSONEncoder().encode(snapshot) {
            defaults.set(data, forKey: snapshotPrefix + snapshot.serverID)
        }
    }

    public func loadSnapshot(serverID: String) -> WidgetSnapshot? {
        guard let data = defaults.data(forKey: snapshotPrefix + serverID),
              let snap = try? JSONDecoder().decode(WidgetSnapshot.self, from: data) else {
            return nil
        }
        return snap
    }

    public func loadAllSnapshots() -> [WidgetSnapshot] {
        loadServers().compactMap { loadSnapshot(serverID: $0.id) }
    }

    private func seenNotifKey(for serverID: String) -> String {
        "world.notifications.seen.\(serverID)"
    }

    public func loadSeenNotificationIDs(serverID: String) -> Set<String> {
        let arr = defaults.stringArray(forKey: seenNotifKey(for: serverID)) ?? []
        return Set(arr)
    }

    public func saveSeenNotificationIDs(_ ids: Set<String>, serverID: String) {
        let capped = Array(ids.sorted().suffix(200))
        defaults.set(capped, forKey: seenNotifKey(for: serverID))
    }

    private let notifEnabledKey = "world.notifications.enabled.v1"

    public func loadNotificationsEnabled() -> Bool {
        if defaults.object(forKey: notifEnabledKey) == nil { return true }
        return defaults.bool(forKey: notifEnabledKey)
    }

    public func saveNotificationsEnabled(_ enabled: Bool) {
        defaults.set(enabled, forKey: notifEnabledKey)
    }

    private let pushSecretKey = "world.push.secret.v1"

    /// Returns a stable per-device 32-byte random hex secret persisted in App Group UserDefaults.
    /// Used to bind APNs & ActivityKit tokens on the stateless push relay (world.abhia.dev/push/register).
    public func loadOrCreatePushSecret() -> String {
        if let existing = defaults.string(forKey: pushSecretKey), existing.count >= 32 {
            return existing
        }
        var bytes = [UInt8](repeating: 0, count: 32)
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        let secret: String
        if status == errSecSuccess {
            secret = bytes.map { String(format: "%02x", $0) }.joined()
        } else {
            let fallback = (UUID().uuidString + UUID().uuidString).replacingOccurrences(of: "-", with: "").lowercased()
            secret = String(fallback.prefix(64))
        }
        defaults.set(secret, forKey: pushSecretKey)
        return secret
    }
}
