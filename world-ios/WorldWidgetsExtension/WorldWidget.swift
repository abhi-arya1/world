import AppIntents
import SwiftUI
import WidgetKit

struct SelectWorldWidgetIntent: WidgetConfigurationIntent {
    static var title: LocalizedStringResource = "Choose World Widget"
    static var description = IntentDescription("Pick a widget from one of your paired World computers.")

    @Parameter(title: "Widget ID")
    var widgetID: String?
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
        guard let server = SharedStore.shared.homeServer() else {
            return WorldWidgetEntry(date: Date(), spec: nil, serverURL: "", serverName: "World", isOffline: false, themePreset: preset)
        }

        let desiredID = configuration.widgetID?.trimmingCharacters(in: .whitespacesAndNewlines)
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
