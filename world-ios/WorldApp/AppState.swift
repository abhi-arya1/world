import Foundation
import SwiftUI
import UIKit
import WidgetKit

@MainActor
final class AppState: ObservableObject {
    @Published var servers: [WorldServer] = []
    @Published var activeServerID: String?
    @Published var appearance: AppearanceMode = .system
    @Published var themePreset: ThemePreset = .obsidian
    @Published var notificationsEnabled: Bool = true
    @Published var notifications: [WorldNotification] = []

    @Published var displays: [DisplayInfo] = []
    @Published var spaces: [WorldSpace] = []
    @Published var widgets: [WidgetSpec] = []
    @Published var isOffline: Bool = false
    @Published var lastError: String?
    @Published var isLoading: Bool = false
    @Published var statusBanner: String?
    @Published var requestedTab: WorldTab?
    @Published private(set) var serverIsOnline: [WorldServer.ID: Bool] = [:]

    private var activeRefreshTask: Task<Void, Never>?

    init() {
        self.servers = SharedStore.shared.loadServers()
        self.appearance = SharedStore.shared.loadAppearance()
        self.themePreset = SharedStore.shared.loadThemePreset()
        self.notificationsEnabled = SharedStore.shared.loadNotificationsEnabled()
        let savedActive = SharedStore.shared.loadActiveServerID()
        if let savedActive, servers.contains(where: { $0.id == savedActive }) {
            self.activeServerID = savedActive
        } else {
            self.activeServerID = servers.first(where: { $0.isHome })?.id ?? servers.first?.id
        }
        loadCachedWidgetsForActiveServer()
    }

    var activeServer: WorldServer? {
        if let id = activeServerID, let s = servers.first(where: { $0.id == id }) {
            return s
        }
        return servers.first(where: { $0.isHome }) ?? servers.first
    }

    var activeClient: WorldAPIClient? {
        guard let server = activeServer else { return nil }
        return WorldAPIClient(baseURL: server.baseURL)
    }

    var preferredColorScheme: ColorScheme? {
        switch appearance {
        case .system: return nil
        case .light: return .light
        case .dark: return .dark
        }
    }

    func setAppearance(_ mode: AppearanceMode) {
        appearance = mode
        SharedStore.shared.saveAppearance(mode)
        WidgetCenter.shared.reloadAllTimelines()
    }

    func setThemePreset(_ preset: ThemePreset) {
        themePreset = preset
        SharedStore.shared.saveThemePreset(preset)
        WidgetCenter.shared.reloadAllTimelines()
    }

    private var apnsDeviceToken: String? = WorldAppDelegate.latestDeviceToken

    func bootstrapNotificationsIfEnabled() {
        LiveActivityManager.shared.startObservingPushToStart { [weak self] in
            self?.servers ?? SharedStore.shared.loadServers()
        }
        guard notificationsEnabled else { return }
        Task {
            await WorldNotificationManager.shared.requestPermissionIfNeeded()
            if let tok = apnsDeviceToken ?? WorldAppDelegate.latestDeviceToken {
                await registerAPNsTokenWithAllServers(tok)
            }
        }
    }

    func handleAPNsToken(_ hex: String) {
        apnsDeviceToken = hex
        guard notificationsEnabled else { return }
        Task { await registerAPNsTokenWithAllServers(hex) }
    }

    private func registerAPNsTokenWithAllServers(_ token: String) async {
        let pushSecret = SharedStore.shared.loadOrCreatePushSecret()
        await WorldAPIClient.registerPushSecretOnRelay(token: token, pushSecret: pushSecret)

        #if DEBUG
        let sandbox = true
        #else
        let sandbox = false
        #endif
        let deviceName = UIDevice.current.name
        let targets = servers
        for srv in targets {
            let client = WorldAPIClient(baseURL: srv.baseURL)
            try? await client.registerPushDevice(
                token: token,
                sandbox: sandbox,
                deviceName: deviceName,
                pushSecret: pushSecret
            )
        }
    }

    func setNotificationsEnabled(_ enabled: Bool) {
        notificationsEnabled = enabled
        SharedStore.shared.saveNotificationsEnabled(enabled)
        if enabled {
            bootstrapNotificationsIfEnabled()
        }
    }

    func selectServer(_ server: WorldServer) {
        activeServerID = server.id
        SharedStore.shared.saveActiveServerID(server.id)
        loadCachedWidgetsForActiveServer()
        Task { await refreshAll() }
    }

    func addOrUpdateServer(name: String, baseURL: String, makeHome: Bool = false) {
        let normalized = WorldServer.normalizeURL(baseURL)
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalName = trimmedName.isEmpty ? (URL(string: normalized)?.host ?? "World Server") : trimmedName

        if let idx = servers.firstIndex(where: { $0.baseURL.caseInsensitiveCompare(normalized) == .orderedSame }) {
            servers[idx].name = finalName
            if makeHome { setHomeServer(servers[idx]) }
            activeServerID = servers[idx].id
        } else {
            let shouldBeHome = makeHome || servers.isEmpty
            if shouldBeHome {
                for i in servers.indices { servers[i].isHome = false }
            }
            let server = WorldServer(name: finalName, baseURL: normalized, isHome: shouldBeHome)
            servers.append(server)
            activeServerID = server.id
        }
        persistServers()
        bootstrapNotificationsIfEnabled()
        Task { await refreshAll() }
    }

    func setHomeServer(_ server: WorldServer) {
        for i in servers.indices {
            servers[i].isHome = (servers[i].id == server.id)
        }
        persistServers()
    }

    func removeServer(_ server: WorldServer) {
        servers.removeAll { $0.id == server.id }
        serverIsOnline.removeValue(forKey: server.id)
        if !servers.contains(where: { $0.isHome }), let firstIdx = servers.indices.first {
            servers[firstIdx].isHome = true
        }
        if activeServerID == server.id {
            activeServerID = servers.first(where: { $0.isHome })?.id ?? servers.first?.id
        }
        persistServers()
        loadCachedWidgetsForActiveServer()
    }

    func handleIncomingURL(_ url: URL) {
        if let parsed = WorldServer.parsePairingURL(url) {
            addOrUpdateServer(name: parsed.name, baseURL: parsed.url, makeHome: servers.isEmpty)
            statusBanner = "Paired with \(parsed.name)"
            return
        }
        if url.scheme?.lowercased() == "world", url.host?.lowercased() == "activity" {
            let activityID = url.pathComponents.dropFirst().first ?? ""
            requestedTab = .displays
            if !activityID.isEmpty {
                statusBanner = "Opened activity \(activityID)"
            }
            Task { await refreshAll() }
        }
    }

    private func persistServers() {
        SharedStore.shared.saveServers(servers)
        SharedStore.shared.saveActiveServerID(activeServerID)
        WidgetCenter.shared.reloadAllTimelines()
    }

    private func loadCachedWidgetsForActiveServer() {
        guard let server = activeServer,
              let snap = SharedStore.shared.loadSnapshot(serverID: server.id) else {
            widgets = []
            return
        }
        widgets = snap.widgets
    }

    func refreshServerStatus(_ server: WorldServer) async {
        do {
            _ = try await WorldAPIClient(baseURL: server.baseURL).status()
            if servers.contains(where: { $0.id == server.id }) {
                serverIsOnline[server.id] = true
            }
        } catch {
            if WorldAPIClient.isCancellation(error) || Task.isCancelled { return }
            if servers.contains(where: { $0.id == server.id }) {
                serverIsOnline[server.id] = false
            }
        }
    }

    func refreshAll() async {
        // Coalesce concurrent refreshes and detach from SwiftUI .refreshable cancellation
        // so releasing a pull-to-refresh gesture or switching tabs never falsely flips isOffline.
        if let existing = activeRefreshTask {
            await existing.value
            return
        }
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            await self.performRefreshAll()
        }
        activeRefreshTask = task
        await task.value
        activeRefreshTask = nil
    }

    private func performRefreshAll() async {
        guard let server = activeServer, let client = activeClient else {
            displays = []
            spaces = []
            widgets = []
            isOffline = false
            return
        }

        let targetServerID = server.id
        isLoading = true
        defer { isLoading = false }

        do {
            async let d = client.listDisplays()
            async let s = client.listSpaces()
            async let w = client.listWidgets()
            let (newDisplays, newSpaces, newWidgets) = try await (d, s, w)

            guard activeServer?.id == targetServerID else { return }
            displays = newDisplays
            spaces = newSpaces
            widgets = newWidgets
            isOffline = false
            lastError = nil
            if servers.contains(where: { $0.id == targetServerID }) {
                serverIsOnline[targetServerID] = true
            }

            let snapshot = WidgetSnapshot(
                serverID: server.id,
                serverName: server.name,
                serverURL: server.baseURL,
                widgets: newWidgets,
                fetchedAt: Date(),
                isOffline: false
            )
            SharedStore.shared.saveSnapshot(snapshot)
            WidgetCenter.shared.reloadAllTimelines()

            // Also warm widget snapshots for other paired servers so Edit Widget picker
            // can list all widgets from every computer instantaneously from the App Group cache.
            let otherServers = servers.filter { $0.id != server.id }
            if !otherServers.isEmpty {
                Task.detached(priority: .utility) {
                    for srv in otherServers {
                        let otherClient = WorldAPIClient(baseURL: srv.baseURL, timeout: 4)
                        if let list = try? await otherClient.listWidgets() {
                            let snap = WidgetSnapshot(
                                serverID: srv.id,
                                serverName: srv.name,
                                serverURL: srv.baseURL,
                                widgets: list,
                                fetchedAt: Date(),
                                isOffline: false
                            )
                            SharedStore.shared.saveSnapshot(snap)
                        }
                    }
                }
            }

            if let incoming = try? await client.listNotifications() {
                notifications = incoming
                if notificationsEnabled {
                    await WorldNotificationManager.shared.deliverNew(incoming, from: server)
                }
            }

            if let activities = try? await client.listActivities() {
                await LiveActivityManager.shared.syncActivities(activities, server: server)
            }
        } catch {
            if WorldAPIClient.isCancellation(error) || Task.isCancelled {
                return
            }
            guard activeServer?.id == targetServerID else { return }
            isOffline = true
            lastError = error.localizedDescription
            if servers.contains(where: { $0.id == targetServerID }) {
                serverIsOnline[targetServerID] = false
            }
            if let snap = SharedStore.shared.loadSnapshot(serverID: server.id) {
                widgets = snap.widgets
                let offlineSnap = WidgetSnapshot(
                    serverID: snap.serverID,
                    serverName: snap.serverName,
                    serverURL: snap.serverURL,
                    widgets: snap.widgets,
                    fetchedAt: snap.fetchedAt,
                    isOffline: true
                )
                SharedStore.shared.saveSnapshot(offlineSnap)
            }
        }
    }

    func triggerWidgetAction(widget: WidgetSpec, action: WidgetAction) async {
        guard let client = activeClient else { return }
        do {
            try await client.triggerWidgetAction(widgetID: widget.id, actionID: action.id, device: "ios-app")
            statusBanner = "Sent \(action.label)"
            await refreshAll()
        } catch {
            lastError = error.localizedDescription
        }
    }
}
