import AppIntents
import SwiftUI
import WidgetKit

struct WorldWidgetEntity: AppEntity, Identifiable {
    /// Encoded as "<serverID>::<widgetID>" so widgets from any paired computer can be picked by name.
    let id: String
    let serverID: String
    let serverName: String
    let widgetID: String
    let title: String
    let subtitle: String?
    let icon: String?

    static var typeDisplayRepresentation: TypeDisplayRepresentation = "World Widget"
    static var defaultQuery = WorldWidgetEntityQuery()

    var displayRepresentation: DisplayRepresentation {
        let sub: String = {
            if let subtitle, !subtitle.isEmpty {
                return "\(subtitle) · \(serverName)"
            }
            return serverName
        }()
        if let icon, !icon.isEmpty {
            return DisplayRepresentation(
                title: LocalizedStringResource(stringLiteral: title),
                subtitle: LocalizedStringResource(stringLiteral: sub),
                image: .init(systemName: icon)
            )
        }
        return DisplayRepresentation(
            title: LocalizedStringResource(stringLiteral: title),
            subtitle: LocalizedStringResource(stringLiteral: sub)
        )
    }

    static func compositeID(serverID: String, widgetID: String) -> String {
        "\(serverID)::\(widgetID)"
    }
}

struct WorldWidgetEntityQuery: EntityQuery {
    func entities(for identifiers: [WorldWidgetEntity.ID]) async throws -> [WorldWidgetEntity] {
        let all = await loadAllEntities()
        let set = Set(identifiers)
        return all.filter { set.contains($0.id) }
    }

    func suggestedEntities() async throws -> [WorldWidgetEntity] {
        await loadAllEntities()
    }

    func defaultResult() async -> WorldWidgetEntity? {
        await loadAllEntities().first
    }

    private func loadAllEntities() async -> [WorldWidgetEntity] {
        let servers = SharedStore.shared.loadServers()
        guard !servers.isEmpty else { return [] }

        // Return cached snapshots immediately so the Edit Widget picker opens in <20ms
        // instead of timing out on network calls (which makes iOS immediately dismiss the picker).
        var cachedResults: [WorldWidgetEntity] = []
        for server in servers {
            if let cached = SharedStore.shared.loadSnapshot(serverID: server.id) {
                for spec in cached.widgets {
                    cachedResults.append(WorldWidgetEntity(
                        id: WorldWidgetEntity.compositeID(serverID: server.id, widgetID: spec.id),
                        serverID: server.id,
                        serverName: server.name,
                        widgetID: spec.id,
                        title: spec.title,
                        subtitle: spec.subtitle,
                        icon: spec.icon
                    ))
                }
            }
        }
        if !cachedResults.isEmpty {
            return cachedResults
        }

        // Cold cache fallback: fetch all servers concurrently with a tight 2s timeout.
        return await withTaskGroup(of: [WorldWidgetEntity].self) { group in
            for server in servers {
                group.addTask {
                    let client = WorldAPIClient(baseURL: server.baseURL, timeout: 2)
                    guard let live = try? await client.listWidgets(), !live.isEmpty else {
                        return []
                    }
                    let snapshot = WidgetSnapshot(
                        serverID: server.id,
                        serverName: server.name,
                        serverURL: server.baseURL,
                        widgets: live,
                        fetchedAt: Date(),
                        isOffline: false
                    )
                    SharedStore.shared.saveSnapshot(snapshot)
                    return live.map { spec in
                        WorldWidgetEntity(
                            id: WorldWidgetEntity.compositeID(serverID: server.id, widgetID: spec.id),
                            serverID: server.id,
                            serverName: server.name,
                            widgetID: spec.id,
                            title: spec.title,
                            subtitle: spec.subtitle,
                            icon: spec.icon
                        )
                    }
                }
            }
            var all: [WorldWidgetEntity] = []
            for await batch in group {
                all.append(contentsOf: batch)
            }
            return all
        }
    }
}

struct SelectWorldWidgetIntent: WidgetConfigurationIntent {
    static var title: LocalizedStringResource = "Choose World Widget"
    static var description = IntentDescription("Pick a widget by name from any of your paired World computers.")

    @Parameter(title: "Widget")
    var widget: WorldWidgetEntity?
}

struct WorldWidgetEntry: TimelineEntry {
    let date: Date
    let spec: WidgetSpec?
    let serverURL: String
    let serverName: String
    let isOffline: Bool
    let themePreset: ThemePreset
}

struct WorldWidgetProvider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> WorldWidgetEntry {
        WorldWidgetEntry(
            date: Date(),
            spec: Self.sampleSpec,
            serverURL: "",
            serverName: "Home",
            isOffline: false,
            themePreset: SharedStore.shared.loadThemePreset()
        )
    }

    func snapshot(for configuration: SelectWorldWidgetIntent, in context: Context) async -> WorldWidgetEntry {
        await loadEntry(for: configuration)
    }

    func timeline(for configuration: SelectWorldWidgetIntent, in context: Context) async -> Timeline<WorldWidgetEntry> {
        let entry = await loadEntry(for: configuration)
        let interval = max(entry.spec?.refreshSecs ?? 300, 60)
        let nextRefresh = Date().addingTimeInterval(TimeInterval(interval))
        return Timeline(entries: [entry], policy: .after(nextRefresh))
    }

    private func loadEntry(for configuration: SelectWorldWidgetIntent) async -> WorldWidgetEntry {
        let preset = SharedStore.shared.loadThemePreset()
        let servers = SharedStore.shared.loadServers()
        let selectedServer: WorldServer? = {
            if let sid = configuration.widget?.serverID,
               let match = servers.first(where: { $0.id == sid }) {
                return match
            }
            return SharedStore.shared.homeServer()
        }()
        guard let server = selectedServer else {
            return WorldWidgetEntry(date: Date(), spec: nil, serverURL: "", serverName: "World", isOffline: false, themePreset: preset)
        }

        let desiredID = configuration.widget?.widgetID.trimmingCharacters(in: .whitespacesAndNewlines)
        let client = WorldAPIClient(baseURL: server.baseURL, timeout: 8)

        do {
            let liveWidgets = try await client.listWidgets()
            let snapshot = WidgetSnapshot(
                serverID: server.id,
                serverName: server.name,
                serverURL: server.baseURL,
                widgets: liveWidgets,
                fetchedAt: Date(),
                isOffline: false
            )
            SharedStore.shared.saveSnapshot(snapshot)

            let chosen = pickWidget(from: liveWidgets, preferredID: desiredID)
            return WorldWidgetEntry(
                date: Date(),
                spec: chosen,
                serverURL: server.baseURL,
                serverName: server.name,
                isOffline: false,
                themePreset: preset
            )
        } catch {
            if let cached = SharedStore.shared.loadSnapshot(serverID: server.id) {
                let chosen = pickWidget(from: cached.widgets, preferredID: desiredID)
                return WorldWidgetEntry(
                    date: Date(),
                    spec: chosen,
                    serverURL: cached.serverURL,
                    serverName: cached.serverName,
                    isOffline: true,
                    themePreset: preset
                )
            }
            return WorldWidgetEntry(
                date: Date(),
                spec: nil,
                serverURL: server.baseURL,
                serverName: server.name,
                isOffline: true,
                themePreset: preset
            )
        }
    }

    private func pickWidget(from list: [WidgetSpec], preferredID: String?) -> WidgetSpec? {
        if let preferredID, !preferredID.isEmpty,
           let exact = list.first(where: { $0.id == preferredID }) {
            return exact
        }
        return list.first
    }

    private static let sampleSpec = WidgetSpec(
        id: "sample",
        title: "Deploys",
        subtitle: "prod",
        icon: "bolt.fill",
        accent: "green",
        sizes: ["small", "medium"],
        items: [
            .stat(label: "Healthy", value: "4/4", delta: "100%", tone: "ok"),
            .row(label: "world.abhia.dev", value: "200", badge: "live", tone: "ok"),
        ],
        actions: [],
        openTarget: nil,
        refreshSecs: 300,
        updatedAtMs: nil
    )
}

struct WorldWidgetEntryView: View {
    @Environment(\.widgetFamily) private var family
    @Environment(\.colorScheme) private var colorScheme
    let entry: WorldWidgetEntry

    private var palette: WorldPalette {
        WorldPalette.themed(dark: colorScheme == .dark, preset: entry.themePreset)
    }

    var body: some View {
        Group {
            if let spec = entry.spec {
                WidgetCardView(
                    spec: spec,
                    serverURL: entry.serverURL,
                    serverName: entry.serverName,
                    isOffline: entry.isOffline,
                    compact: family == .systemSmall,
                    palette: palette
                )
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        WorldStatusDot(color: entry.isOffline ? palette.pending : palette.accent, size: 7)
                        Text("World")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(palette.ink)
                    }
                    Text(entry.isOffline ? "\(entry.serverName) is offline." : "Open World to pair a computer and pin widgets.")
                        .font(.system(size: 12))
                        .foregroundStyle(palette.inkSecondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            }
        }
        .containerBackground(palette.canvas, for: .widget)
    }
}

struct WorldDynamicWidget: Widget {
    let kind = "WorldDynamicWidget"

    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: kind, intent: SelectWorldWidgetIntent.self, provider: WorldWidgetProvider()) { entry in
            WorldWidgetEntryView(entry: entry)
        }
        .configurationDisplayName("World")
        .description("Live cards and 1-tap actions from your paired Mac or Linux computer.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
    }
}
