import AppIntents
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// Shared declarative widget renderer used identically in the iOS app and the WidgetKit extension.
/// Supports flexible WidgetSpec v2 composition (columns/hstack, vstack, card, divider, spacer,
/// pills, sparkline, gauge, image, hide_header, hex colors) while enforcing World's design system
/// (WorldPalette tokens, WorldRadius corners, SF typography scale, consistent spacing rhythm).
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

    private static let maxDepth = 4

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

    private var surfaceMode: String {
        spec.surface?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? "default"
    }

    private var isTerminal: Bool {
        surfaceMode == "terminal"
    }

    private var shouldShowHeader: Bool {
        if spec.hideHeader == true { return false }
        return !spec.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: compact ? 8 : 10) {
            if shouldShowHeader {
                header
            }

            VStack(alignment: .leading, spacing: compact ? 6 : 8) {
                ForEach(Array(spec.items.enumerated()), id: \.offset) { _, item in
                    itemView(item, depth: 1)
                }
            }

            if !spec.actions.isEmpty {
                Spacer(minLength: 2)
                actionBar
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(surfacePadding)
        .background { surfaceBackground }
        .overlay { surfaceBorder }
        .clipShape(RoundedRectangle(cornerRadius: WorldRadius.card, style: .continuous))
    }

    private var surfacePadding: CGFloat {
        let hasCustomBg = (spec.bg != nil && !spec.bg!.isEmpty)
        if hasCustomBg || surfaceMode == "tinted" || surfaceMode == "gradient" || surfaceMode == "terminal" {
            return compact ? 8 : 10
        }
        return 0
    }

    @ViewBuilder
    private var surfaceBackground: some View {
        let shape = RoundedRectangle(cornerRadius: WorldRadius.card, style: .continuous)
        if let bgToken = spec.bg, !bgToken.isEmpty {
            let start = p.widgetColor(bgToken, fallback: p.surface)
            if let endToken = spec.bgEnd, !endToken.isEmpty {
                let end = p.widgetColor(endToken, fallback: start)
                shape.fill(LinearGradient(colors: [start, end], startPoint: .topLeading, endPoint: .bottomTrailing))
            } else if surfaceMode == "gradient" {
                shape.fill(LinearGradient(colors: [start, start.opacity(0.65)], startPoint: .topLeading, endPoint: .bottomTrailing))
            } else {
                shape.fill(start)
            }
        } else {
            switch surfaceMode {
            case "tinted":
                shape.fill(
                    LinearGradient(
                        colors: [accentColor.opacity(p.dark ? 0.16 : 0.10), accentColor.opacity(p.dark ? 0.05 : 0.03)],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                )
            case "gradient":
                shape.fill(
                    LinearGradient(
                        colors: [accentColor.opacity(p.dark ? 0.24 : 0.16), p.surface.opacity(p.dark ? 0.6 : 0.4)],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                )
            case "terminal":
                shape.fill(p.dark ? Color(hex: 0x0C0D10) : Color(hex: 0xF3F4F6))
            default:
                Color.clear
            }
        }
    }

    @ViewBuilder
    private var surfaceBorder: some View {
        let shape = RoundedRectangle(cornerRadius: WorldRadius.card, style: .continuous)
        switch surfaceMode {
        case "tinted", "gradient":
            shape.strokeBorder(accentColor.opacity(p.dark ? 0.26 : 0.20), lineWidth: 0.75)
        case "terminal":
            shape.strokeBorder(p.hairlineStrong, lineWidth: 0.75)
        default:
            EmptyView()
        }
    }

    private var header: some View {
        HStack(spacing: 7) {
            if let icon = spec.icon, !icon.isEmpty {
                Image(systemName: icon)
                    .font(.system(size: compact ? 12 : 13, weight: .semibold))
                    .foregroundStyle(accentColor)
            }
            Text(spec.title)
                .font(.system(size: compact ? 13 : 14.5, weight: .semibold, design: isTerminal ? .monospaced : .default))
                .tracking(-0.15)
                .foregroundStyle(p.ink)
                .lineLimit(1)

            if let subtitle = spec.subtitle, !subtitle.isEmpty {
                Text(subtitle)
                    .font(.system(size: compact ? 11 : 12, design: isTerminal ? .monospaced : .default))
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
            } else if let serverName, !compact, surfaceMode != "minimal" {
                Text(serverName)
                    .font(.system(size: 11, weight: .medium, design: isTerminal ? .monospaced : .default))
                    .foregroundStyle(p.inkTertiary)
                    .lineLimit(1)
            }
        }
    }

    // MARK: - Design System Helpers

    private func fontSize(for token: String?, defaultCompact: CGFloat, defaultFull: CGFloat) -> CGFloat {
        switch token?.lowercased() {
        case "xs": return 10.5
        case "sm": return 12
        case "md": return 13.5
        case "lg": return 17
        case "xl": return 22
        case "hero": return compact ? 26 : 32
        default: return compact ? defaultCompact : defaultFull
        }
    }

    private func frameAlignment(for align: String?) -> Alignment {
        switch align?.lowercased() {
        case "center": return .center
        case "trailing": return .trailing
        default: return .leading
        }
    }

    private func horizontalAlignment(for align: String?) -> HorizontalAlignment {
        switch align?.lowercased() {
        case "center": return .center
        case "trailing": return .trailing
        default: return .leading
        }
    }

    private func textAlignment(for align: String?) -> TextAlignment {
        switch align?.lowercased() {
        case "center": return .center
        case "trailing": return .trailing
        default: return .leading
        }
    }

    private func resolvedColor(color: String?, tone: String?, fallback: Color? = nil) -> Color {
        if let color, !color.isEmpty {
            return p.widgetColor(color, fallback: fallback ?? accentColor)
        }
        return p.widgetTone(tone, fallback: fallback ?? accentColor)
    }

    // MARK: - Recursive Item Renderer

    @ViewBuilder
    private func itemView(_ item: WidgetItem, depth: Int) -> some View {
        switch item {
        case let .stat(label, value, delta, tone, color, size, mono, bold, align):
            let valFont = fontSize(for: size, defaultCompact: 22, defaultFull: 28)
            let useMono = (mono ?? false) || isTerminal
            let weight: Font.Weight = (bold ?? true) ? .semibold : .regular
            let valueColor = color != nil ? p.widgetColor(color, fallback: p.ink) : p.ink
            let deltaColor = resolvedColor(color: nil, tone: tone, fallback: accentColor)

            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(value)
                    .font(.system(size: valFont, weight: weight, design: useMono ? .monospaced : .default))
                    .tracking(-0.5)
                    .monospacedDigit()
                    .foregroundStyle(valueColor)
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
                VStack(alignment: .leading, spacing: 1) {
                    Text(label)
                        .font(.system(size: 12, design: isTerminal ? .monospaced : .default))
                        .foregroundStyle(p.inkSecondary)
                        .lineLimit(1)
                    if let delta, !delta.isEmpty {
                        Text(delta)
                            .font(.system(size: 11, weight: .medium, design: .monospaced))
                            .foregroundStyle(deltaColor)
                            .lineLimit(1)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: frameAlignment(for: align))

        case let .row(label, value, badge, tone):
            HStack(spacing: 8) {
                Text(label)
                    .font(.system(size: compact ? 12 : 13, design: isTerminal ? .monospaced : .default))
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
                ForEach(Array(items.prefix(compact ? 4 : 8).enumerated()), id: \.offset) { _, line in
                    HStack(alignment: .top, spacing: 7) {
                        Circle()
                            .fill(accentColor.opacity(0.8))
                            .frame(width: 4.5, height: 4.5)
                            .padding(.top, 5.5)
                        Text(line)
                            .font(.system(size: compact ? 12 : 13, design: isTerminal ? .monospaced : .default))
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
                    .font(.system(size: compact ? 12 : 13, weight: .medium, design: isTerminal ? .monospaced : .default))
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Text(state)
                    .font(.system(size: 11.5, weight: .semibold, design: isTerminal ? .monospaced : .default))
                    .foregroundStyle(c)
                if let detail, !detail.isEmpty, !compact {
                    Text(detail)
                        .font(.system(size: 11.5, design: isTerminal ? .monospaced : .default))
                        .foregroundStyle(p.inkTertiary)
                        .lineLimit(1)
                }
            }

        case let .progress(label, value, detail, tone, color):
            let clamped = min(max(value, 0), 1)
            let barColor = resolvedColor(color: color, tone: tone, fallback: accentColor)
            VStack(alignment: .leading, spacing: 5) {
                HStack {
                    Text(label)
                        .font(.system(size: compact ? 12 : 13, design: isTerminal ? .monospaced : .default))
                        .foregroundStyle(p.ink)
                        .lineLimit(1)
                    Spacer()
                    Text(detail ?? "\(Int((clamped * 100).rounded()))%")
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .monospacedDigit()
                        .foregroundStyle(p.inkSecondary)
                }
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(p.hairline)
                        Capsule()
                            .fill(barColor)
                            .frame(width: max(4, geo.size.width * clamped))
                    }
                }
                .frame(height: 5)
            }

        case let .text(text, muted, size, mono, bold, align, color):
            let pt = fontSize(for: size, defaultCompact: 12, defaultFull: 13)
            let useMono = (mono ?? false) || isTerminal
            let weight: Font.Weight = (bold ?? false) ? .semibold : .regular
            let fg: Color = {
                if let color, !color.isEmpty {
                    return p.widgetColor(color, fallback: p.ink)
                }
                return (muted ?? false) ? p.inkSecondary : p.ink
            }()
            Text(text)
                .font(.system(size: pt, weight: weight, design: useMono ? .monospaced : .default))
                .foregroundStyle(fg)
                .multilineTextAlignment(textAlignment(for: align))
                .lineLimit(compact ? 3 : 5)
                .frame(maxWidth: .infinity, alignment: frameAlignment(for: align))

        case let .columns(columns, children, spacing):
            let gap = CGFloat(min(max(spacing ?? 8, 2), 20))
            VStack(alignment: .leading, spacing: 6) {
                if !columns.isEmpty {
                    HStack(alignment: .top, spacing: gap) {
                        ForEach(Array(columns.enumerated()), id: \.offset) { _, col in
                            columnTile(col)
                        }
                    }
                }
                if !children.isEmpty && depth < Self.maxDepth {
                    HStack(alignment: .top, spacing: gap) {
                        ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                            AnyView(itemView(child, depth: depth + 1))
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
            }

        case let .vstack(children, spacing, align):
            if depth < Self.maxDepth {
                let gap = CGFloat(min(max(spacing ?? 6, 2), 20))
                VStack(alignment: horizontalAlignment(for: align), spacing: gap) {
                    ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                        AnyView(itemView(child, depth: depth + 1))
                    }
                }
                .frame(maxWidth: .infinity, alignment: frameAlignment(for: align))
            }

        case let .card(title, children, bg, border, padding):
            if depth < Self.maxDepth {
                let pad = CGFloat(min(max(padding ?? (compact ? 8 : 10), 6), 16))
                let shape = RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)
                let fillColor: Color = bg.map { p.widgetColor($0, fallback: p.canvas) }
                    ?? (p.dark ? Color.white.opacity(0.05) : Color.black.opacity(0.035))
                let strokeColor: Color = border.map { p.widgetColor($0, fallback: p.hairlineStrong) }
                    ?? p.hairline
                VStack(alignment: .leading, spacing: compact ? 5 : 6) {
                    if let title, !title.isEmpty {
                        Text(title)
                            .worldSectionHeader(p)
                            .lineLimit(1)
                    }
                    ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                        AnyView(itemView(child, depth: depth + 1))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(pad)
                .background(fillColor, in: shape)
                .overlay(shape.strokeBorder(strokeColor, lineWidth: 0.75))
            }

        case .divider:
            Rectangle()
                .fill(p.hairline)
                .frame(height: 0.75)

        case let .spacer(minLength):
            Spacer(minLength: CGFloat(minLength ?? 4))

        case let .pills(items):
            HStack(spacing: 6) {
                ForEach(Array(items.prefix(compact ? 3 : 5).enumerated()), id: \.offset) { _, pill in
                    let c = resolvedColor(color: pill.color, tone: pill.tone, fallback: accentColor)
                    HStack(spacing: 4) {
                        if let icon = pill.icon, !icon.isEmpty {
                            Image(systemName: icon)
                                .font(.system(size: 9.5, weight: .semibold))
                        }
                        Text(pill.label)
                            .font(.system(size: 10.5, weight: .semibold, design: isTerminal ? .monospaced : .default))
                            .lineLimit(1)
                    }
                    .foregroundStyle(c)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(c.opacity(0.14), in: Capsule())
                }
                Spacer(minLength: 0)
            }

        case let .sparkline(label, values, value, delta, tone, color, style):
            sparklineView(
                label: label,
                values: values,
                value: value,
                delta: delta,
                color: resolvedColor(color: color, tone: tone, fallback: accentColor),
                isBars: style?.lowercased() == "bars"
            )

        case let .gauge(label, value, display, subtitle, tone, color):
            gaugeView(
                label: label,
                value: value,
                display: display,
                subtitle: subtitle,
                color: resolvedColor(color: color, tone: tone, fallback: accentColor)
            )

        case let .image(displayID, dataURL, url, caption, height):
            imageView(displayID: displayID, dataURL: dataURL, url: url, caption: caption, height: height)
        }
    }

    // MARK: - v2 Primitive Views

    private func columnTile(_ col: WidgetColumn) -> some View {
        let shape = RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)
        let c = resolvedColor(color: col.color, tone: col.tone, fallback: accentColor)
        return VStack(alignment: .leading, spacing: 3) {
            Text(col.label)
                .font(.system(size: 10.5, weight: .medium, design: isTerminal ? .monospaced : .default))
                .foregroundStyle(p.inkSecondary)
                .lineLimit(1)
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(col.value)
                    .font(.system(size: compact ? 15 : 17, weight: .semibold, design: isTerminal ? .monospaced : .default))
                    .monospacedDigit()
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
                if let delta = col.delta, !delta.isEmpty {
                    Text(delta)
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .foregroundStyle(c)
                        .lineLimit(1)
                }
            }
            if let prog = col.progress {
                let clamped = min(max(prog, 0), 1)
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(p.hairline)
                        Capsule()
                            .fill(c)
                            .frame(width: max(3, geo.size.width * clamped))
                    }
                }
                .frame(height: 3.5)
                .padding(.top, 2)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .background(p.dark ? Color.white.opacity(0.05) : Color.black.opacity(0.035), in: shape)
        .overlay(shape.strokeBorder(p.hairline, lineWidth: 0.75))
    }

    private func sparklineView(
        label: String?,
        values: [Double],
        value: String?,
        delta: String?,
        color: Color,
        isBars: Bool
    ) -> some View {
        let finite = values.filter(\.isFinite)
        let minVal = finite.min() ?? 0
        let maxVal = finite.max() ?? 1
        let span = max(maxVal - minVal, 1e-9)

        return VStack(alignment: .leading, spacing: 4) {
            if (label != nil && !label!.isEmpty) || (value != nil && !value!.isEmpty) || (delta != nil && !delta!.isEmpty) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    if let label, !label.isEmpty {
                        Text(label)
                            .font(.system(size: 11, weight: .medium, design: isTerminal ? .monospaced : .default))
                            .foregroundStyle(p.inkSecondary)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    if let value, !value.isEmpty {
                        Text(value)
                            .font(.system(size: 12, weight: .semibold, design: .monospaced))
                            .monospacedDigit()
                            .foregroundStyle(p.ink)
                            .lineLimit(1)
                    }
                    if let delta, !delta.isEmpty {
                        Text(delta)
                            .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                            .foregroundStyle(color)
                            .lineLimit(1)
                    }
                }
            }

            if finite.count >= 2 {
                GeometryReader { geo in
                    let w = geo.size.width
                    let h = geo.size.height
                    if isBars {
                        let gap: CGFloat = 2
                        let count = CGFloat(finite.count)
                        let barW = max(2, (w - gap * (count - 1)) / count)
                        HStack(alignment: .bottom, spacing: gap) {
                            ForEach(Array(finite.enumerated()), id: \.offset) { idx, v in
                                let norm = (v - minVal) / span
                                let barH = max(3, h * CGFloat(norm))
                                RoundedRectangle(cornerRadius: 2, style: .continuous)
                                    .fill(idx == finite.count - 1 ? color : color.opacity(0.45))
                                    .frame(width: barW, height: barH)
                            }
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                    } else {
                        let pts: [CGPoint] = finite.enumerated().map { idx, v in
                            let x = w * CGFloat(idx) / CGFloat(finite.count - 1)
                            let norm = (v - minVal) / span
                            let y = h - max(2, min(h - 2, h * CGFloat(norm)))
                            return CGPoint(x: x, y: y)
                        }
                        ZStack {
                            Path { path in
                                guard let first = pts.first, let last = pts.last else { return }
                                path.move(to: CGPoint(x: first.x, y: h))
                                for pt in pts { path.addLine(to: pt) }
                                path.addLine(to: CGPoint(x: last.x, y: h))
                                path.closeSubpath()
                            }
                            .fill(
                                LinearGradient(
                                    colors: [color.opacity(0.28), color.opacity(0.02)],
                                    startPoint: .top,
                                    endPoint: .bottom
                                )
                            )

                            Path { path in
                                guard let first = pts.first else { return }
                                path.move(to: first)
                                for pt in pts.dropFirst() { path.addLine(to: pt) }
                            }
                            .stroke(color, style: StrokeStyle(lineWidth: 1.75, lineCap: .round, lineJoin: .round))
                        }
                    }
                }
                .frame(height: compact ? 26 : 36)
            }
        }
    }

    private func gaugeView(
        label: String,
        value: Double,
        display: String?,
        subtitle: String?,
        color: Color
    ) -> some View {
        let clamped = value.isFinite ? min(max(value, 0), 1) : 0
        let ringSize: CGFloat = compact ? 42 : 50
        let lineW: CGFloat = compact ? 4.5 : 5.5
        let centerText = display ?? "\(Int((clamped * 100).rounded()))%"

        return HStack(spacing: 10) {
            ZStack {
                Circle()
                    .stroke(p.hairlineStrong, lineWidth: lineW)
                Circle()
                    .trim(from: 0, to: clamped)
                    .stroke(color, style: StrokeStyle(lineWidth: lineW, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                Text(centerText)
                    .font(.system(size: compact ? 11 : 12.5, weight: .semibold, design: .monospaced))
                    .monospacedDigit()
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .padding(.horizontal, 4)
            }
            .frame(width: ringSize, height: ringSize)

            VStack(alignment: .leading, spacing: 2) {
                Text(label)
                    .font(.system(size: compact ? 12.5 : 13.5, weight: .semibold, design: isTerminal ? .monospaced : .default))
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.system(size: 11, design: isTerminal ? .monospaced : .default))
                        .foregroundStyle(p.inkSecondary)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 0)
        }
    }

    @ViewBuilder
    private func imageView(
        displayID: String?,
        dataURL: String?,
        url: String?,
        caption: String?,
        height: Int?
    ) -> some View {
        let targetH = CGFloat(min(max(height ?? (compact ? 64 : 104), 32), 220))
        let shape = RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)

        ZStack(alignment: .bottomLeading) {
            #if canImport(UIKit)
            if let uiImage = Self.decodeDataURLImage(dataURL) {
                Image(uiImage: uiImage)
                    .resizable()
                    .scaledToFill()
                    .frame(maxWidth: .infinity)
                    .frame(height: targetH)
                    .clipped()
            } else if let remoteURL = Self.resolvedImageURL(displayID: displayID, url: url, serverURL: serverURL) {
                AsyncImage(url: remoteURL) { phase in
                    switch phase {
                    case let .success(img):
                        img.resizable().scaledToFill()
                    default:
                        imagePlaceholder(displayID: displayID)
                    }
                }
                .frame(maxWidth: .infinity)
                .frame(height: targetH)
                .clipped()
            } else {
                imagePlaceholder(displayID: displayID)
                    .frame(maxWidth: .infinity)
                    .frame(height: targetH)
            }
            #else
            imagePlaceholder(displayID: displayID)
                .frame(maxWidth: .infinity)
                .frame(height: targetH)
            #endif

            if let caption, !caption.isEmpty {
                Text(caption)
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(.white)
                    .lineLimit(1)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(.black.opacity(0.58), in: Capsule())
                    .padding(6)
            }
        }
        .clipShape(shape)
        .overlay(shape.strokeBorder(p.hairline, lineWidth: 0.75))
    }

    private func imagePlaceholder(displayID: String?) -> some View {
        ZStack {
            p.canvas
            HStack(spacing: 6) {
                Image(systemName: displayID != nil ? "display" : "photo")
                    .font(.system(size: 13, weight: .medium))
                Text(displayID.map { "Live · \($0)" } ?? "Image")
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
            }
            .foregroundStyle(p.inkTertiary)
        }
    }

    #if canImport(UIKit)
    private static func decodeDataURLImage(_ raw: String?) -> UIImage? {
        guard let raw, !raw.isEmpty,
              raw.hasPrefix("data:image/"),
              let comma = raw.firstIndex(of: ",") else {
            return nil
        }
        let b64 = String(raw[raw.index(after: comma)...])
        guard let data = Data(base64Encoded: b64, options: .ignoreUnknownCharacters) else {
            return nil
        }
        return UIImage(data: data)
    }
    #endif

    private static func resolvedImageURL(displayID: String?, url: String?, serverURL: String) -> URL? {
        if let displayID, !displayID.isEmpty {
            let base = serverURL.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            return URL(string: "\(base)/displays/\(displayID)/frame")
        }
        if let url, !url.isEmpty {
            return URL(string: url)
        }
        return nil
    }

    // MARK: - Actions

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
