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
    public let hideHeader: Bool?
    public let surface: String?
    public let accent: String?
    public let bg: String?
    public let bgEnd: String?
    public let sizes: [String]?
    public let items: [WidgetItem]
    public let actions: [WidgetAction]
    public let openTarget: String?
    public let refreshSecs: Int?
    public let updatedAtMs: UInt64?

    public init(
        id: String,
        title: String = "",
        subtitle: String? = nil,
        icon: String? = nil,
        hideHeader: Bool? = nil,
        surface: String? = nil,
        accent: String? = nil,
        bg: String? = nil,
        bgEnd: String? = nil,
        sizes: [String]? = nil,
        items: [WidgetItem] = [],
        actions: [WidgetAction] = [],
        openTarget: String? = nil,
        refreshSecs: Int? = nil,
        updatedAtMs: UInt64? = nil
    ) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.icon = icon
        self.hideHeader = hideHeader
        self.surface = surface
        self.accent = accent
        self.bg = bg
        self.bgEnd = bgEnd
        self.sizes = sizes
        self.items = items
        self.actions = actions
        self.openTarget = openTarget
        self.refreshSecs = refreshSecs
        self.updatedAtMs = updatedAtMs
    }

    enum CodingKeys: String, CodingKey {
        case id, title, subtitle, icon, surface, accent, bg, sizes, items, actions
        case hideHeader = "hide_header"
        case bgEnd = "bg_end"
        case openTarget = "open_target"
        case refreshSecs = "refresh_secs"
        case updatedAtMs = "updated_at_ms"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try c.decode(String.self, forKey: .id)
        self.title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.subtitle = try c.decodeIfPresent(String.self, forKey: .subtitle)
        self.icon = try c.decodeIfPresent(String.self, forKey: .icon)
        self.hideHeader = try c.decodeIfPresent(Bool.self, forKey: .hideHeader)
        self.surface = try c.decodeIfPresent(String.self, forKey: .surface)
        self.accent = try c.decodeIfPresent(String.self, forKey: .accent)
        self.bg = try c.decodeIfPresent(String.self, forKey: .bg)
        self.bgEnd = try c.decodeIfPresent(String.self, forKey: .bgEnd)
        self.sizes = try c.decodeIfPresent([String].self, forKey: .sizes)
        self.items = try c.decodeIfPresent([WidgetItem].self, forKey: .items) ?? []
        self.actions = try c.decodeIfPresent([WidgetAction].self, forKey: .actions) ?? []
        self.openTarget = try c.decodeIfPresent(String.self, forKey: .openTarget)
        self.refreshSecs = try c.decodeIfPresent(Int.self, forKey: .refreshSecs)
        self.updatedAtMs = try c.decodeIfPresent(UInt64.self, forKey: .updatedAtMs)
    }
}

public struct WidgetAction: Identifiable, Codable, Equatable {
    public let id: String
    public let label: String
    public let icon: String?
    public let style: String?
}

public struct WidgetColumn: Codable, Equatable {
    public let label: String
    public let value: String
    public let delta: String?
    public let tone: String?
    public let color: String?
    public let progress: Double?
}

public struct WidgetPill: Codable, Equatable {
    public let label: String
    public let icon: String?
    public let tone: String?
    public let color: String?
}

public indirect enum WidgetItem: Codable, Equatable, Identifiable {
    case stat(
        label: String,
        value: String,
        delta: String?,
        tone: String?,
        color: String? = nil,
        size: String? = nil,
        mono: Bool? = nil,
        bold: Bool? = nil,
        align: String? = nil
    )
    case row(label: String, value: String?, badge: String?, tone: String?)
    case list(heading: String?, items: [String])
    case status(label: String, state: String, detail: String?, tone: String?)
    case progress(label: String, value: Double, detail: String?, tone: String? = nil, color: String? = nil)
    case text(
        text: String,
        muted: Bool?,
        size: String? = nil,
        mono: Bool? = nil,
        bold: Bool? = nil,
        align: String? = nil,
        color: String? = nil
    )
    case columns(columns: [WidgetColumn], children: [WidgetItem], spacing: Int?)
    case vstack(children: [WidgetItem], spacing: Int?, align: String?)
    case card(title: String?, children: [WidgetItem], bg: String?, border: String?, padding: Int?)
    case divider
    case spacer(minLength: Int?)
    case pills(items: [WidgetPill])
    case sparkline(label: String?, values: [Double], value: String?, delta: String?, tone: String?, color: String?, style: String?)
    case gauge(label: String, value: Double, display: String?, subtitle: String?, tone: String?, color: String?)
    case image(displayID: String?, dataURL: String?, url: String?, caption: String?, height: Int?)

    public var id: String {
        switch self {
        case let .stat(label, value, _, _, _, _, _, _, _): return "stat:\(label):\(value)"
        case let .row(label, value, _, _): return "row:\(label):\(value ?? "")"
        case let .list(heading, items): return "list:\(heading ?? ""):" + items.joined(separator: "|")
        case let .status(label, state, _, _): return "status:\(label):\(state)"
        case let .progress(label, value, _, _, _): return "progress:\(label):\(value)"
        case let .text(text, _, _, _, _, _, _): return "text:\(text)"
        case let .columns(cols, children, _): return "cols:\(cols.count):\(children.count)"
        case let .vstack(children, _, _): return "vstack:\(children.count)"
        case let .card(title, children, _, _, _): return "card:\(title ?? ""):(children.count)"
        case .divider: return "divider"
        case let .spacer(minLength): return "spacer:\(minLength ?? 0)"
        case let .pills(items): return "pills:" + items.map(\.label).joined(separator: "|")
        case let .sparkline(label, values, _, _, _, _, _): return "spark:\(label ?? ""):(values.count)"
        case let .gauge(label, value, _, _, _, _): return "gauge:\(label):\(value)"
        case let .image(displayID, _, url, caption, _): return "image:\(displayID ?? url ?? caption ?? "")"
        }
    }

    enum CodingKeys: String, CodingKey {
        case kind, label, value, delta, tone, color, size, mono, bold, align
        case badge, heading, items, state, detail, text, muted
        case columns, children, spacing, title, bg, border, padding
        case minLength = "min_length"
        case pills, values, style, display, subtitle
        case displayID = "display_id"
        case dataURL = "data_url"
        case url, caption, height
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
                tone: try c.decodeIfPresent(String.self, forKey: .tone),
                color: try c.decodeIfPresent(String.self, forKey: .color),
                size: try c.decodeIfPresent(String.self, forKey: .size),
                mono: try c.decodeIfPresent(Bool.self, forKey: .mono),
                bold: try c.decodeIfPresent(Bool.self, forKey: .bold),
                align: try c.decodeIfPresent(String.self, forKey: .align)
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
                detail: try c.decodeIfPresent(String.self, forKey: .detail),
                tone: try c.decodeIfPresent(String.self, forKey: .tone),
                color: try c.decodeIfPresent(String.self, forKey: .color)
            )
        case "columns", "hstack":
            let cols = try c.decodeIfPresent([WidgetColumn].self, forKey: .columns) ?? []
            let kids = (try c.decodeIfPresent([WidgetItem].self, forKey: .children))
                ?? (try c.decodeIfPresent([WidgetItem].self, forKey: .items))
                ?? []
            self = .columns(
                columns: cols,
                children: kids,
                spacing: try c.decodeIfPresent(Int.self, forKey: .spacing)
            )
        case "vstack":
            let kids = (try c.decodeIfPresent([WidgetItem].self, forKey: .children))
                ?? (try c.decodeIfPresent([WidgetItem].self, forKey: .items))
                ?? []
            self = .vstack(
                children: kids,
                spacing: try c.decodeIfPresent(Int.self, forKey: .spacing),
                align: try c.decodeIfPresent(String.self, forKey: .align)
            )
        case "card":
            let kids = (try c.decodeIfPresent([WidgetItem].self, forKey: .children))
                ?? (try c.decodeIfPresent([WidgetItem].self, forKey: .items))
                ?? []
            self = .card(
                title: try c.decodeIfPresent(String.self, forKey: .title),
                children: kids,
                bg: try c.decodeIfPresent(String.self, forKey: .bg),
                border: try c.decodeIfPresent(String.self, forKey: .border),
                padding: try c.decodeIfPresent(Int.self, forKey: .padding)
            )
        case "divider":
            self = .divider
        case "spacer":
            self = .spacer(minLength: try c.decodeIfPresent(Int.self, forKey: .minLength))
        case "pills", "badge", "badges":
            let list = (try c.decodeIfPresent([WidgetPill].self, forKey: .items))
                ?? (try c.decodeIfPresent([WidgetPill].self, forKey: .pills))
                ?? []
            self = .pills(items: list)
        case "sparkline":
            self = .sparkline(
                label: try c.decodeIfPresent(String.self, forKey: .label),
                values: try c.decodeIfPresent([Double].self, forKey: .values) ?? [],
                value: try c.decodeIfPresent(String.self, forKey: .value),
                delta: try c.decodeIfPresent(String.self, forKey: .delta),
                tone: try c.decodeIfPresent(String.self, forKey: .tone),
                color: try c.decodeIfPresent(String.self, forKey: .color),
                style: try c.decodeIfPresent(String.self, forKey: .style)
            )
        case "gauge":
            self = .gauge(
                label: try c.decode(String.self, forKey: .label),
                value: try c.decode(Double.self, forKey: .value),
                display: try c.decodeIfPresent(String.self, forKey: .display),
                subtitle: try c.decodeIfPresent(String.self, forKey: .subtitle),
                tone: try c.decodeIfPresent(String.self, forKey: .tone),
                color: try c.decodeIfPresent(String.self, forKey: .color)
            )
        case "image":
            self = .image(
                displayID: try c.decodeIfPresent(String.self, forKey: .displayID),
                dataURL: try c.decodeIfPresent(String.self, forKey: .dataURL),
                url: try c.decodeIfPresent(String.self, forKey: .url),
                caption: try c.decodeIfPresent(String.self, forKey: .caption),
                height: try c.decodeIfPresent(Int.self, forKey: .height)
            )
        default:
            self = .text(
                text: try c.decodeIfPresent(String.self, forKey: .text)
                    ?? (try c.decodeIfPresent(String.self, forKey: .label))
                    ?? "",
                muted: try c.decodeIfPresent(Bool.self, forKey: .muted),
                size: try c.decodeIfPresent(String.self, forKey: .size),
                mono: try c.decodeIfPresent(Bool.self, forKey: .mono),
                bold: try c.decodeIfPresent(Bool.self, forKey: .bold),
                align: try c.decodeIfPresent(String.self, forKey: .align),
                color: try c.decodeIfPresent(String.self, forKey: .color)
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .stat(label, value, delta, tone, color, size, mono, bold, align):
            try c.encode("stat", forKey: .kind)
            try c.encode(label, forKey: .label)
            try c.encode(value, forKey: .value)
            try c.encodeIfPresent(delta, forKey: .delta)
            try c.encodeIfPresent(tone, forKey: .tone)
            try c.encodeIfPresent(color, forKey: .color)
            try c.encodeIfPresent(size, forKey: .size)
            try c.encodeIfPresent(mono, forKey: .mono)
            try c.encodeIfPresent(bold, forKey: .bold)
            try c.encodeIfPresent(align, forKey: .align)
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
        case let .progress(label, value, detail, tone, color):
            try c.encode("progress", forKey: .kind)
            try c.encode(label, forKey: .label)
            try c.encode(value, forKey: .value)
            try c.encodeIfPresent(detail, forKey: .detail)
            try c.encodeIfPresent(tone, forKey: .tone)
            try c.encodeIfPresent(color, forKey: .color)
        case let .text(text, muted, size, mono, bold, align, color):
            try c.encode("text", forKey: .kind)
            try c.encode(text, forKey: .text)
            try c.encodeIfPresent(muted, forKey: .muted)
            try c.encodeIfPresent(size, forKey: .size)
            try c.encodeIfPresent(mono, forKey: .mono)
            try c.encodeIfPresent(bold, forKey: .bold)
            try c.encodeIfPresent(align, forKey: .align)
            try c.encodeIfPresent(color, forKey: .color)
        case let .columns(columns, children, spacing):
            try c.encode("columns", forKey: .kind)
            if !columns.isEmpty { try c.encode(columns, forKey: .columns) }
            if !children.isEmpty { try c.encode(children, forKey: .children) }
            try c.encodeIfPresent(spacing, forKey: .spacing)
        case let .vstack(children, spacing, align):
            try c.encode("vstack", forKey: .kind)
            try c.encode(children, forKey: .children)
            try c.encodeIfPresent(spacing, forKey: .spacing)
            try c.encodeIfPresent(align, forKey: .align)
        case let .card(title, children, bg, border, padding):
            try c.encode("card", forKey: .kind)
            try c.encodeIfPresent(title, forKey: .title)
            try c.encode(children, forKey: .children)
            try c.encodeIfPresent(bg, forKey: .bg)
            try c.encodeIfPresent(border, forKey: .border)
            try c.encodeIfPresent(padding, forKey: .padding)
        case .divider:
            try c.encode("divider", forKey: .kind)
        case let .spacer(minLength):
            try c.encode("spacer", forKey: .kind)
            try c.encodeIfPresent(minLength, forKey: .minLength)
        case let .pills(items):
            try c.encode("pills", forKey: .kind)
            try c.encode(items, forKey: .items)
        case let .sparkline(label, values, value, delta, tone, color, style):
            try c.encode("sparkline", forKey: .kind)
            try c.encodeIfPresent(label, forKey: .label)
            try c.encode(values, forKey: .values)
            try c.encodeIfPresent(value, forKey: .value)
            try c.encodeIfPresent(delta, forKey: .delta)
            try c.encodeIfPresent(tone, forKey: .tone)
            try c.encodeIfPresent(color, forKey: .color)
            try c.encodeIfPresent(style, forKey: .style)
        case let .gauge(label, value, display, subtitle, tone, color):
            try c.encode("gauge", forKey: .kind)
            try c.encode(label, forKey: .label)
            try c.encode(value, forKey: .value)
            try c.encodeIfPresent(display, forKey: .display)
            try c.encodeIfPresent(subtitle, forKey: .subtitle)
            try c.encodeIfPresent(tone, forKey: .tone)
            try c.encodeIfPresent(color, forKey: .color)
        case let .image(displayID, dataURL, url, caption, height):
            try c.encode("image", forKey: .kind)
            try c.encodeIfPresent(displayID, forKey: .displayID)
            try c.encodeIfPresent(dataURL, forKey: .dataURL)
            try c.encodeIfPresent(url, forKey: .url)
            try c.encodeIfPresent(caption, forKey: .caption)
            try c.encodeIfPresent(height, forKey: .height)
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
