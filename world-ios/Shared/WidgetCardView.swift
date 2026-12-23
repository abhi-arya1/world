import AppIntents
import SwiftUI

/// Shared declarative widget renderer used identically in the iOS app and the WidgetKit extension,
/// styled with the exact desktop World Design System tokens (WorldPalette).
public struct WidgetCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.worldPalette) private var envPalette

    public let spec: WidgetSpec
    public let serverURL: String
    public let serverName: String?
    public let isOffline: Bool
    public let compact: Bool
    public let explicitPalette: WorldPalette?
    public let onInAppAction: ((WidgetAction) -> Void)?

    public init(
        spec: WidgetSpec,
        serverURL: String,
        serverName: String? = nil,
        isOffline: Bool = false,
        compact: Bool = false,
        palette: WorldPalette? = nil,
        onInAppAction: ((WidgetAction) -> Void)? = nil
    ) {
        self.spec = spec
        self.serverURL = serverURL
        self.serverName = serverName
        self.isOffline = isOffline
        self.compact = compact
        self.explicitPalette = palette
        self.onInAppAction = onInAppAction
    }

    private var p: WorldPalette {
        explicitPalette ?? envPalette
    }

    private var accentColor: Color {
        p.widgetAccent(spec.accent)
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: compact ? 8 : 11) {
            header

            VStack(alignment: .leading, spacing: compact ? 6 : 8) {
                ForEach(Array(spec.items.prefix(compact ? 3 : 8).enumerated()), id: \.offset) { _, item in
                    itemView(item)
                }
            }

            if !spec.actions.isEmpty {
                Spacer(minLength: 2)
                actionBar
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var header: some View {
        HStack(spacing: 7) {
            if let icon = spec.icon, !icon.isEmpty {
                Image(systemName: icon)
                    .font(.system(size: compact ? 12 : 13, weight: .semibold))
                    .foregroundStyle(accentColor)
            }
            Text(spec.title)
                .font(.system(size: compact ? 13 : 14.5, weight: .semibold))
                .tracking(-0.15)
                .foregroundStyle(p.ink)
                .lineLimit(1)

            if let subtitle = spec.subtitle, !subtitle.isEmpty {
                Text(subtitle)
                    .font(.system(size: compact ? 11 : 12))
                    .foregroundStyle(p.inkTertiary)
                    .lineLimit(1)
            }

            Spacer(minLength: 4)

            if isOffline {
                HStack(spacing: 4) {
                    WorldStatusDot(color: p.pending, size: 6)
                    Text("Offline")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(p.pending)
                }
                .padding(.horizontal, 7)
                .padding(.vertical, 2.5)
                .background(p.pending.opacity(0.14), in: Capsule())
            } else if let serverName, !compact {
                Text(serverName)
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(p.inkTertiary)
                    .lineLimit(1)
            }
        }
    }

    @ViewBuilder
    private func itemView(_ item: WidgetItem) -> some View {
        switch item {
        case let .stat(label, value, delta, tone):
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(value)
                    .font(.system(size: compact ? 22 : 28, weight: .semibold))
                    .tracking(-0.5)
                    .monospacedDigit()
                    .foregroundStyle(p.ink)
                VStack(alignment: .leading, spacing: 1) {
                    Text(label)
                        .font(.system(size: 12))
                        .foregroundStyle(p.inkSecondary)
                    if let delta, !delta.isEmpty {
                        Text(delta)
                            .font(.system(size: 11, weight: .medium, design: .monospaced))
                            .foregroundStyle(p.widgetTone(tone, fallback: accentColor))
                    }
                }
            }

        case let .row(label, value, badge, tone):
            HStack(spacing: 8) {
                Text(label)
                    .font(.system(size: compact ? 12 : 13))
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                Spacer(minLength: 4)
                if let value, !value.isEmpty {
                    Text(value)
                        .font(.system(size: compact ? 12 : 12.5, weight: .medium, design: .monospaced))
                        .monospacedDigit()
                        .foregroundStyle(p.inkSecondary)
                        .lineLimit(1)
                }
                if let badge, !badge.isEmpty {
                    let c = p.widgetTone(tone, fallback: accentColor)
                    Text(badge)
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(c)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(c.opacity(0.14), in: Capsule())
                }
            }

        case let .list(heading, items):
            VStack(alignment: .leading, spacing: 4) {
                if let heading, !heading.isEmpty {
                    Text(heading)
                        .worldSectionHeader(p)
                }
                ForEach(Array(items.prefix(compact ? 3 : 6).enumerated()), id: \.offset) { _, line in
                    HStack(alignment: .top, spacing: 7) {
                        Circle()
                            .fill(accentColor.opacity(0.8))
                            .frame(width: 4.5, height: 4.5)
                            .padding(.top, 5.5)
                        Text(line)
                            .font(.system(size: compact ? 12 : 13))
                            .foregroundStyle(p.ink)
                            .lineLimit(1)
                    }
                }
            }

        case let .status(label, state, detail, tone):
            let c = p.widgetTone(tone, fallback: accentColor)
            HStack(spacing: 7) {
                WorldStatusDot(color: c, size: 7)
                Text(label)
                    .font(.system(size: compact ? 12 : 13, weight: .medium))
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Text(state)
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(c)
                if let detail, !detail.isEmpty, !compact {
                    Text(detail)
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.inkTertiary)
                        .lineLimit(1)
                }
            }

        case let .progress(label, value, detail):
            let clamped = min(max(value, 0), 1)
            VStack(alignment: .leading, spacing: 5) {
                HStack {
                    Text(label)
                        .font(.system(size: compact ? 12 : 13))
                        .foregroundStyle(p.ink)
                        .lineLimit(1)
                    Spacer()
                    Text(detail ?? "\(Int(clamped * 100))%")
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .monospacedDigit()
                        .foregroundStyle(p.inkSecondary)
                }
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(p.hairline)
                        Capsule()
                            .fill(accentColor)
                            .frame(width: max(4, geo.size.width * clamped))
                    }
                }
                .frame(height: 5)
            }

        case let .text(text, muted):
            Text(text)
                .font(.system(size: compact ? 12 : 13))
                .foregroundStyle((muted ?? false) ? p.inkSecondary : p.ink)
                .lineLimit(compact ? 2 : 4)
        }
    }

    private var actionBar: some View {
        HStack(spacing: 8) {
            ForEach(spec.actions.prefix(compact ? 2 : 4)) { action in
                if let onInAppAction {
                    Button {
                        onInAppAction(action)
                    } label: {
                        actionLabel(action)
                    }
                    .buttonStyle(.plain)
                } else {
                    Button(intent: TriggerWorldWidgetActionIntent(
                        serverURL: serverURL,
                        widgetID: spec.id,
                        actionID: action.id
                    )) {
                        actionLabel(action)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private func actionLabel(_ action: WidgetAction) -> some View {
        let style = action.style?.lowercased()
        let isPrimary = style == "primary"
        let isDestructive = style == "destructive"
        let shape = RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)

        let fg: Color = isPrimary ? p.primaryInk : (isDestructive ? p.danger : p.ink)
        let bg: Color = isPrimary ? p.primaryBg : (isDestructive ? p.danger.opacity(0.14) : p.canvas)

        return HStack(spacing: 5) {
            if let icon = action.icon, !icon.isEmpty {
                Image(systemName: icon)
                    .font(.system(size: 11, weight: .semibold))
            }
            Text(action.label)
                .font(.system(size: 12.5, weight: .medium))
                .tracking(-0.05)
                .lineLimit(1)
        }
        .padding(.horizontal, 11)
        .frame(height: 30)
        .foregroundStyle(fg)
        .background(bg, in: shape)
        .overlay {
            if !isPrimary {
                shape.strokeBorder(isDestructive ? p.danger.opacity(0.35) : p.hairlineStrong, lineWidth: 0.75)
            }
        }
    }
}
