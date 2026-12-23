import Foundation

public struct WorldServer: Identifiable, Codable, Equatable, Hashable {
    public var id: String
    public var name: String
    public var baseURL: String
    public var isHome: Bool
    public var addedAt: Date

    public init(id: String = UUID().uuidString, name: String, baseURL: String, isHome: Bool = false, addedAt: Date = Date()) {
        self.id = id
        self.name = name
        self.baseURL = Self.normalizeURL(baseURL)
        self.isHome = isHome
        self.addedAt = addedAt
    }

    public static func normalizeURL(_ raw: String) -> String {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        while s.hasSuffix("/") { s.removeLast() }
        if !s.hasPrefix("http://") && !s.hasPrefix("https://") {
            s = "https://\(s)"
        }
        return s
    }

    public static func parsePairingURL(_ url: URL) -> (url: String, name: String)? {
        guard url.scheme?.lowercased() == "world",
              url.host?.lowercased() == "pair",
              let comps = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let items = comps.queryItems,
              let rawURL = items.first(where: { $0.name == "url" })?.value,
              !rawURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        let cleaned = normalizeURL(rawURL)
        let rawName = items.first(where: { $0.name == "name" })?.value?.trimmingCharacters(in: .whitespacesAndNewlines)
        let fallbackName = URL(string: cleaned)?.host ?? "World Server"
        return (cleaned, (rawName?.isEmpty == false ? rawName! : fallbackName))
    }
}

public enum AppearanceMode: String, Codable, CaseIterable, Identifiable {
    case system
    case light
    case dark

    public var id: String { rawValue }
    public var label: String {
        switch self {
        case .system: return "System"
        case .light: return "Light"
        case .dark: return "Dark"
        }
    }
}

// MARK: - Server Status & Displays

public struct ServerStatusResponse: Codable {
    public let ok: Bool
    public let version: String?
    public let platform: String?
    public let hostname: String?
    public let tailscaleURL: String?

    enum CodingKeys: String, CodingKey {
        case ok, version, platform, hostname
        case tailscaleURL = "tailscale_url"
    }
}

public struct DisplayInfo: Identifiable, Codable, Equatable {
    public let id: String
    public let name: String
    public let width: Int
    public let height: Int
    public let control: String
    public let backend: String?

    public var isHumanTakeover: Bool { control.lowercased() == "human" }
}

public struct DisplaysListResponse: Codable {
    public let ok: Bool
    public let displays: [DisplayInfo]
}

public struct DisplaySingleResponse: Codable {
    public let ok: Bool
    public let display: DisplayInfo
}

// MARK: - Spaces (/apps)

public struct WorldSpace: Identifiable, Codable, Equatable {
    public let id: String
    public let title: String
    public let description: String?
    public let icon: String?

    enum CodingKeys: String, CodingKey {
        case id, title, name, description, icon
    }

    public init(id: String, title: String, description: String? = nil, icon: String? = nil) {
        self.id = id
        self.title = title
        self.description = description
        self.icon = icon
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try c.decode(String.self, forKey: .id)
        self.title = try c.decodeIfPresent(String.self, forKey: .title)
            ?? c.decodeIfPresent(String.self, forKey: .name)
            ?? self.id
        self.description = try c.decodeIfPresent(String.self, forKey: .description)
        self.icon = try c.decodeIfPresent(String.self, forKey: .icon)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(title, forKey: .title)
        try c.encodeIfPresent(description, forKey: .description)
        try c.encodeIfPresent(icon, forKey: .icon)
    }
}

public struct AppsListResponse: Codable {
    public let ok: Bool
    public let apps: [WorldSpace]
}

// MARK: - Widgets (/widgets)

public struct WidgetSpec: Identifiable, Codable, Equatable {
    public let id: String
    public let title: String
    public let subtitle: String?
    public let icon: String?
    public let accent: String?
    public let sizes: [String]?
    public let items: [WidgetItem]
    public let actions: [WidgetAction]
    public let openTarget: String?
    public let refreshSecs: Int?
    public let updatedAtMs: UInt64?

    enum CodingKeys: String, CodingKey {
        case id, title, subtitle, icon, accent, sizes, items, actions
        case openTarget = "open_target"
        case refreshSecs = "refresh_secs"
        case updatedAtMs = "updated_at_ms"
    }
}

public struct WidgetAction: Identifiable, Codable, Equatable {
    public let id: String
    public let label: String
    public let icon: String?
    public let style: String?
}

public enum WidgetItem: Codable, Equatable, Identifiable {
    case stat(label: String, value: String, delta: String?, tone: String?)
    case row(label: String, value: String?, badge: String?, tone: String?)
    case list(heading: String?, items: [String])
    case status(label: String, state: String, detail: String?, tone: String?)
    case progress(label: String, value: Double, detail: String?)
    case text(text: String, muted: Bool?)

    public var id: String {
        switch self {
        case let .stat(label, value, _, _): return "stat:\(label):\(value)"
        case let .row(label, value, _, _): return "row:\(label):\(value ?? "")"
        case let .list(heading, items): return "list:\(heading ?? ""):" + items.joined(separator: "|")
        case let .status(label, state, _, _): return "status:\(label):\(state)"
        case let .progress(label, value, _): return "progress:\(label):\(value)"
        case let .text(text, _): return "text:\(text)"
        }
    }

    enum CodingKeys: String, CodingKey {
        case kind, label, value, delta, tone, badge, heading, items, state, detail, text, muted
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind).lowercased()
        switch kind {
        case "stat", "metric":
            self = .stat(
                label: try c.decode(String.self, forKey: .label),
                value: try c.decode(String.self, forKey: .value),
                delta: try c.decodeIfPresent(String.self, forKey: .delta),
                tone: try c.decodeIfPresent(String.self, forKey: .tone)
            )
        case "row", "key_value", "kv":
            self = .row(
                label: try c.decode(String.self, forKey: .label),
                value: try c.decodeIfPresent(String.self, forKey: .value),
                badge: try c.decodeIfPresent(String.self, forKey: .badge),
                tone: try c.decodeIfPresent(String.self, forKey: .tone)
            )
        case "list":
            self = .list(
                heading: try c.decodeIfPresent(String.self, forKey: .heading),
                items: try c.decodeIfPresent([String].self, forKey: .items) ?? []
            )
        case "status":
            self = .status(
                label: try c.decode(String.self, forKey: .label),
                state: try c.decode(String.self, forKey: .state),
                detail: try c.decodeIfPresent(String.self, forKey: .detail),
                tone: try c.decodeIfPresent(String.self, forKey: .tone)
            )
        case "progress":
            self = .progress(
                label: try c.decode(String.self, forKey: .label),
                value: try c.decode(Double.self, forKey: .value),
                detail: try c.decodeIfPresent(String.self, forKey: .detail)
            )
        default:
            self = .text(
                text: try c.decodeIfPresent(String.self, forKey: .text)
                    ?? (try c.decodeIfPresent(String.self, forKey: .label))
                    ?? "",
                muted: try c.decodeIfPresent(Bool.self, forKey: .muted)
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .stat(label, value, delta, tone):
            try c.encode("stat", forKey: .kind)
            try c.encode(label, forKey: .label)
            try c.encode(value, forKey: .value)
            try c.encodeIfPresent(delta, forKey: .delta)
            try c.encodeIfPresent(tone, forKey: .tone)
        case let .row(label, value, badge, tone):
            try c.encode("row", forKey: .kind)
            try c.encode(label, forKey: .label)
            try c.encodeIfPresent(value, forKey: .value)
            try c.encodeIfPresent(badge, forKey: .badge)
            try c.encodeIfPresent(tone, forKey: .tone)
        case let .list(heading, items):
            try c.encode("list", forKey: .kind)
            try c.encodeIfPresent(heading, forKey: .heading)
            try c.encode(items, forKey: .items)
        case let .status(label, state, detail, tone):
            try c.encode("status", forKey: .kind)
            try c.encode(label, forKey: .label)
            try c.encode(state, forKey: .state)
            try c.encodeIfPresent(detail, forKey: .detail)
            try c.encodeIfPresent(tone, forKey: .tone)
        case let .progress(label, value, detail):
            try c.encode("progress", forKey: .kind)
            try c.encode(label, forKey: .label)
            try c.encode(value, forKey: .value)
            try c.encodeIfPresent(detail, forKey: .detail)
        case let .text(text, muted):
            try c.encode("text", forKey: .kind)
            try c.encode(text, forKey: .text)
            try c.encodeIfPresent(muted, forKey: .muted)
        }
    }
}

public struct WidgetsListResponse: Codable {
    public let ok: Bool
    public let widgets: [WidgetSpec]
}

public struct WorldNotification: Identifiable, Codable, Equatable {
    public let id: String
    public let title: String
    public let body: String
    public let source: String?
    public let widgetID: String?
    public let target: String?
    public let silent: Bool?
    public let createdAtMs: UInt64

    enum CodingKeys: String, CodingKey {
        case id, title, body, source, target, silent
        case widgetID = "widget_id"
        case createdAtMs = "created_at_ms"
    }
}

public struct NotificationsListResponse: Codable {
    public let ok: Bool
    public let notifications: [WorldNotification]
}

public struct WidgetSnapshot: Codable, Equatable {
    public let serverID: String
    public let serverName: String
    public let serverURL: String
    public let widgets: [WidgetSpec]
    public let fetchedAt: Date
    public let isOffline: Bool

    public init(serverID: String, serverName: String, serverURL: String, widgets: [WidgetSpec], fetchedAt: Date, isOffline: Bool) {
        self.serverID = serverID
        self.serverName = serverName
        self.serverURL = serverURL
        self.widgets = widgets
        self.fetchedAt = fetchedAt
        self.isOffline = isOffline
    }
}
