import AppIntents
import SwiftUI

/// Shared declarative widget renderer used identically in the iOS app and the WidgetKit extension.
public struct WidgetCardView: View {
    public let spec: WidgetSpec
    public let serverURL: String
    public let serverName: String?
    public let isOffline: Bool
    public let compact: Bool
    public let onInAppAction: ((WidgetAction) -> Void)?

    public init(
        spec: WidgetSpec,
        serverURL: String,
        serverName: String? = nil,
        isOffline: Bool = false,
        compact: Bool = false,
        onInAppAction: ((WidgetAction) -> Void)? = nil
    ) {
        self.spec = spec
        self.serverURL = serverURL
        self.serverName = serverName
        self.isOffline = isOffline
        self.compact = compact
        self.onInAppAction = onInAppAction
    }

    private var accentColor: Color {
        switch spec.accent?.lowercased() {
        case "green": return .green
        case "orange": return .orange
        case "red": return .red
        case "purple": return .purple
        case "neutral": return .secondary
        default: return .accentColor
        }
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: compact ? 8 : 10) {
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
        HStack(spacing: 6) {
            if let icon = spec.icon, !icon.isEmpty {
                Image(systemName: icon)
                    .font(.system(size: compact ? 12 : 13, weight: .semibold))
                    .foregroundStyle(accentColor)
            }
            Text(spec.title)
                .font(.system(size: compact ? 13 : 15, weight: .semibold))
                .lineLimit(1)

            if let subtitle = spec.subtitle, !subtitle.isEmpty {
                Text(subtitle)
                    .font(.system(size: compact ? 11 : 12))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            Spacer(minLength: 4)

            if isOffline {
                Label("Offline", systemImage: "wifi.slash")
                    .font(.system(size: 10, weight: .medium))
                    .foregroundStyle(.orange)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Color.orange.opacity(0.14), in: Capsule())
            } else if let serverName, !compact {
                Text(serverName)
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
    }

    @ViewBuilder
    private func itemView(_ item: WidgetItem) -> some View {
        switch item {
        case let .stat(label, value, delta, tone):
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(value)
                    .font(.system(size: compact ? 22 : 28, weight: .semibold, design: .rounded))
                    .monospacedDigit()
                VStack(alignment: .leading, spacing: 1) {
                    Text(label)
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                    if let delta, !delta.isEmpty {
                        Text(delta)
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(toneColor(tone))
                    }
                }
            }

        case let .row(label, value, badge, tone):
            HStack(spacing: 8) {
                Text(label)
                    .font(.system(size: compact ? 12 : 13))
                    .lineLimit(1)
                Spacer(minLength: 4)
                if let value, !value.isEmpty {
                    Text(value)
                        .font(.system(size: compact ? 12 : 13, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                if let badge, !badge.isEmpty {
                    Text(badge)
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(toneColor(tone))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(toneColor(tone).opacity(0.14), in: Capsule())
                }
            }

        case let .list(heading, items):
            VStack(alignment: .leading, spacing: 3) {
                if let heading, !heading.isEmpty {
                    Text(heading)
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.secondary)
                }
                ForEach(Array(items.prefix(compact ? 3 : 6).enumerated()), id: \.offset) { _, line in
                    HStack(alignment: .top, spacing: 6) {
                        Circle()
                            .fill(accentColor.opacity(0.75))
                            .frame(width: 4, height: 4)
                            .padding(.top, 6)
                        Text(line)
                            .font(.system(size: compact ? 12 : 13))
                            .lineLimit(1)
                    }
                }
            }

        case let .status(label, state, detail, tone):
            HStack(spacing: 8) {
                Circle()
                    .fill(toneColor(tone))
                    .frame(width: 7, height: 7)
                Text(label)
                    .font(.system(size: compact ? 12 : 13, weight: .medium))
                    .lineLimit(1)
                Spacer(minLength: 4)
                Text(state)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(toneColor(tone))
                if let detail, !detail.isEmpty, !compact {
                    Text(detail)
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }

        case let .progress(label, value, detail):
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(label)
                        .font(.system(size: compact ? 12 : 13))
                        .lineLimit(1)
                    Spacer()
                    Text(detail ?? "\(Int(min(max(value, 0), 1) * 100))%")
                        .font(.system(size: 11, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                ProgressView(value: min(max(value, 0), 1))
                    .tint(accentColor)
            }

        case let .text(text, muted):
            Text(text)
                .font(.system(size: compact ? 12 : 13))
                .foregroundStyle((muted ?? false) ? .secondary : .primary)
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
        HStack(spacing: 4) {
            if let icon = action.icon, !icon.isEmpty {
                Image(systemName: icon)
                    .font(.system(size: 11, weight: .semibold))
            }
            Text(action.label)
                .font(.system(size: 12, weight: .semibold))
                .lineLimit(1)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .foregroundStyle(actionForeground(action.style))
        .background(actionBackground(action.style), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func actionForeground(_ style: String?) -> Color {
        switch style?.lowercased() {
        case "primary": return .white
        case "destructive": return .red
        default: return .primary
        }
    }

    private func actionBackground(_ style: String?) -> Color {
        switch style?.lowercased() {
        case "primary": return accentColor
        case "destructive": return Color.red.opacity(0.14)
        default: return Color.secondary.opacity(0.14)
        }
    }

    private func toneColor(_ tone: String?) -> Color {
        switch tone?.lowercased() {
        case "ok", "good", "green", "success": return .green
        case "warn", "warning", "orange": return .orange
        case "err", "error", "red", "bad": return .red
        default: return accentColor
        }
    }
}
