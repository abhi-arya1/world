import SwiftUI

// MARK: - World Design System (1:1 port of world-app/src/design.rs)
//
// Shared across the iOS app and WidgetKit extension so mobile, widgets, and desktop
// feel like one unified World surface:
// - 3-tier elevation: deep rail (bgDeep) -> elevated canvas (canvas) -> lifted card (surface)
// - Overhead top-lit 0.5pt gradient rim (rimTop -> rimBottom) on every raised surface
// - Concentric continuous squircle radii (card 14pt, panel 12pt, control 8pt, pill 999pt)
// - Monochrome high-contrast primary buttons (dark ink on light, near-white on dark)
// - 6 exact desktop ThemePresets (Default / Nord / Solarized / Everforest / Dracula / Monochrome)

public enum ThemePreset: String, Codable, CaseIterable, Identifiable {
    case obsidian
    case abyssal
    case amber
    case emerald
    case dusk
    case paper

    public var id: String { rawValue }

    public var name: String {
        switch self {
        case .obsidian: return "Default"
        case .abyssal: return "Nord"
        case .amber: return "Solarized"
        case .emerald: return "Everforest"
        case .dusk: return "Dracula"
        case .paper: return "Monochrome"
        }
    }

    public var subtitle: String {
        switch self {
        case .obsidian: return "Clean neutral with blue accent"
        case .abyssal: return "Cool slate & arctic blue"
        case .amber: return "Warm charcoal & soft amber"
        case .emerald: return "Muted forest & sage green"
        case .dusk: return "Deep purple & violet accent"
        case .paper: return "High-contrast neutral grayscale"
        }
    }
}

public struct WorldPalette: Equatable {
    public let dark: Bool
    public let bgDeep: Color
    public let canvas: Color
    public let surface: Color
    public let hover: Color
    public let press: Color
    public let rimTop: Color
    public let rimBottom: Color
    public let hairline: Color
    public let hairlineStrong: Color
    public let ink: Color
    public let inkSecondary: Color
    public let inkTertiary: Color
    public let accent: Color
    public let accentWash: Color
    public let primaryBg: Color
    public let primaryInk: Color
    public let live: Color
    public let pending: Color
    public let danger: Color

    public static func themed(dark: Bool, preset: ThemePreset = .obsidian) -> WorldPalette {
        // Exact sRGB ports of world-app/src/design.rs (incl. OKLCH accents/status)
        var bgDeep: Color
        var canvas: Color
        var surface: Color

        if dark {
            switch preset {
            case .obsidian:
                bgDeep = Color(hex: 0x111113)
                canvas = Color(hex: 0x161618)
                surface = Color(hex: 0x1D1D20)
            case .abyssal:
                bgDeep = Color(hex: 0x0C1118)
                canvas = Color(hex: 0x101722)
                surface = Color(hex: 0x16202F)
            case .amber:
                bgDeep = Color(hex: 0x13110E)
                canvas = Color(hex: 0x191612)
                surface = Color(hex: 0x221E18)
            case .emerald:
                bgDeep = Color(hex: 0x0D1310)
                canvas = Color(hex: 0x121A16)
                surface = Color(hex: 0x18231D)
            case .dusk:
                bgDeep = Color(hex: 0x120E17)
                canvas = Color(hex: 0x181320)
                surface = Color(hex: 0x211A2C)
            case .paper:
                bgDeep = Color(hex: 0x141415)
                canvas = Color(hex: 0x1A1A1C)
                surface = Color(hex: 0x232326)
            }
        } else {
            switch preset {
            case .obsidian:
                bgDeep = Color(hex: 0xF2F2F4)
                canvas = Color(hex: 0xFAFAFB)
                surface = .white
            case .abyssal:
                bgDeep = Color(hex: 0xECF1F6)
                canvas = Color(hex: 0xF6F9FC)
                surface = .white
            case .amber:
                bgDeep = Color(hex: 0xF4F0E8)
                canvas = Color(hex: 0xFBF8F2)
                surface = .white
            case .emerald:
                bgDeep = Color(hex: 0xEDF3EF)
                canvas = Color(hex: 0xF7FBF8)
                surface = .white
            case .dusk:
                bgDeep = Color(hex: 0xF2EEF7)
                canvas = Color(hex: 0xF9F6FC)
                surface = .white
            case .paper:
                bgDeep = Color(hex: 0xEEEEF0)
                canvas = Color(hex: 0xF8F8F9)
                surface = .white
            }
        }

        let accent: Color = {
            switch (preset, dark) {
            case (.obsidian, true):  return Color(hex: 0x5B9BF8) // oklch(0.66, 0.16, 252)
            case (.obsidian, false): return Color(hex: 0x2F6FE4) // oklch(0.55, 0.18, 254)
            case (.abyssal, true):   return Color(hex: 0x4FB4E6) // oklch(0.68, 0.16, 218)
            case (.abyssal, false):  return Color(hex: 0x237CA8) // oklch(0.54, 0.16, 218)
            case (.amber, true):     return Color(hex: 0xE29B3E) // oklch(0.68, 0.16, 64)
            case (.amber, false):    return Color(hex: 0xB86D14) // oklch(0.54, 0.16, 64)
            case (.emerald, true):   return Color(hex: 0x4BC188) // oklch(0.68, 0.16, 154)
            case (.emerald, false):  return Color(hex: 0x228C5A) // oklch(0.54, 0.16, 154)
            case (.dusk, true):      return Color(hex: 0xB87CF2) // oklch(0.68, 0.16, 305)
            case (.dusk, false):     return Color(hex: 0x7E46B8) // oklch(0.54, 0.16, 305)
            case (.paper, true):     return Color(hex: 0x989BA3) // oklch(0.68, 0.03, 250)
            case (.paper, false):    return Color(hex: 0x676B73) // oklch(0.54, 0.03, 250)
            }
        }()

        if dark {
            return WorldPalette(
                dark: true,
                bgDeep: bgDeep,
                canvas: canvas,
                surface: surface,
                hover: Color.white.opacity(0.065),
                press: Color.white.opacity(0.105),
                rimTop: Color.white.opacity(0.14),
                rimBottom: Color.white.opacity(0.06),
                hairline: Color.white.opacity(0.075),
                hairlineStrong: Color.white.opacity(0.16),
                ink: Color.white.opacity(0.92),
                inkSecondary: Color.white.opacity(0.56),
                inkTertiary: Color.white.opacity(0.36),
                accent: accent,
                accentWash: accent.opacity(0.16),
                primaryBg: Color.white.opacity(0.93),
                primaryInk: Color(hex: 0x121214),
                live: Color(hex: 0x4DC78A),    // oklch(0.72, 0.15, 152)
                pending: Color(hex: 0xE5B24C), // oklch(0.78, 0.14, 78)
                danger: Color(hex: 0xE55B4E)   // oklch(0.65, 0.19, 25)
            )
        } else {
            return WorldPalette(
                dark: false,
                bgDeep: bgDeep,
                canvas: canvas,
                surface: surface,
                hover: Color.black.opacity(0.05),
                press: Color.black.opacity(0.085),
                rimTop: Color.black.opacity(0.065),
                rimBottom: Color.black.opacity(0.115),
                hairline: Color.black.opacity(0.075),
                hairlineStrong: Color.black.opacity(0.15),
                ink: Color.black.opacity(0.88),
                inkSecondary: Color.black.opacity(0.54),
                inkTertiary: Color.black.opacity(0.36),
                accent: accent,
                accentWash: accent.opacity(0.12),
                primaryBg: Color(hex: 0x18181B),
                primaryInk: Color.white.opacity(0.96),
                live: Color(hex: 0x269960),    // oklch(0.60, 0.16, 152)
                pending: Color(hex: 0xC4841D), // oklch(0.66, 0.15, 74)
                danger: Color(hex: 0xCC3B2E)   // oklch(0.56, 0.20, 25)
            )
        }
    }

    public func widgetColor(_ token: String?, fallback: Color? = nil) -> Color {
        guard let raw = token?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
            return fallback ?? accent
        }
        if let hexColor = Color(hexString: raw) {
            return hexColor
        }
        switch raw.lowercased() {
        case "ok", "good", "green", "success": return live
        case "warn", "warning", "pending", "orange", "amber": return pending
        case "err", "error", "red", "bad", "danger": return danger
        case "purple", "violet": return dark ? Color(hex: 0xB87CF2) : Color(hex: 0x7E46B8)
        case "info", "blue", "accent": return accent
        case "neutral", "muted": return inkSecondary
        default: return fallback ?? accent
        }
    }

    public func widgetTone(_ tone: String?, fallback: Color? = nil) -> Color {
        widgetColor(tone, fallback: fallback)
    }

    public func widgetAccent(_ name: String?) -> Color {
        widgetColor(name, fallback: accent)
    }
}

public enum WorldRadius {
    public static let frame: CGFloat = 14
    public static let card: CGFloat = 12
    public static let panel: CGFloat = 10
    public static let control: CGFloat = 8
    public static let row: CGFloat = 8
    public static let pill: CGFloat = 999
}

// MARK: - Environment Key

private struct WorldPaletteKey: EnvironmentKey {
    static let defaultValue: WorldPalette = .themed(dark: false, preset: .obsidian)
}

public extension EnvironmentValues {
    var worldPalette: WorldPalette {
        get { self[WorldPaletteKey.self] }
        set { self[WorldPaletteKey.self] = newValue }
    }
}

// MARK: - Color Hex Helper

public extension Color {
    init(hex: UInt32, opacity: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: opacity)
    }

    init?(hexString: String) {
        let trimmed = hexString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("#") else { return nil }
        let hex = String(trimmed.dropFirst())
        guard hex.count == 6 || hex.count == 8, let value = UInt64(hex, radix: 16) else {
            return nil
        }
        if hex.count == 6 {
            let r = Double((value >> 16) & 0xFF) / 255.0
            let g = Double((value >> 8) & 0xFF) / 255.0
            let b = Double(value & 0xFF) / 255.0
            self.init(.sRGB, red: r, green: g, blue: b, opacity: 1.0)
        } else {
            let r = Double((value >> 24) & 0xFF) / 255.0
            let g = Double((value >> 16) & 0xFF) / 255.0
            let b = Double((value >> 8) & 0xFF) / 255.0
            let a = Double(value & 0xFF) / 255.0
            self.init(.sRGB, red: r, green: g, blue: b, opacity: a)
        }
    }
}

// MARK: - Overhead Top-Lit Surface Modifiers (Desktop World Parity)

public struct WorldSurfaceModifier: ViewModifier {
    let palette: WorldPalette
    let radius: CGFloat
    let fill: Color?
    let borderColor: Color?
    let borderWidth: CGFloat

    public func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .background(fill ?? palette.surface, in: shape)
            .overlay {
                if let borderColor {
                    shape.strokeBorder(borderColor, lineWidth: borderWidth)
                } else {
                    shape.strokeBorder(
                        LinearGradient(
                            colors: [palette.rimTop, palette.rimBottom],
                            startPoint: .top,
                            endPoint: .bottom
                        ),
                        lineWidth: 0.75
                    )
                }
            }
            .shadow(
                color: Color.black.opacity(palette.dark ? 0.30 : 0.045),
                radius: palette.dark ? 6 : 3,
                x: 0,
                y: 1
            )
    }
}

public extension View {
    /// Lifted World card / panel with continuous corners and overhead top-lit rim.
    func worldSurface(
        _ palette: WorldPalette,
        radius: CGFloat = WorldRadius.card,
        fill: Color? = nil,
        border: Color? = nil,
        borderWidth: CGFloat = 0.75
    ) -> some View {
        modifier(WorldSurfaceModifier(
            palette: palette,
            radius: radius,
            fill: fill,
            borderColor: border,
            borderWidth: borderWidth
        ))
    }

    /// Quiet inline section header matching desktop World's SECTION typography.
    func worldSectionHeader(_ palette: WorldPalette) -> some View {
        self
            .font(.system(size: 11, weight: .semibold))
            .tracking(0.4)
            .textCase(.uppercase)
            .foregroundStyle(palette.inkTertiary)
    }
}

// MARK: - Unified World Button Styles (Matches desktop primary_button / quiet_button)

public struct WorldPrimaryButtonStyle: ButtonStyle {
    let palette: WorldPalette
    var compact: Bool = false

    public init(_ palette: WorldPalette, compact: Bool = false) {
        self.palette = palette
        self.compact = compact
    }

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: compact ? 13 : 14, weight: .medium))
            .tracking(-0.05)
            .foregroundStyle(palette.primaryInk)
            .padding(.horizontal, compact ? 12 : 16)
            .frame(minHeight: compact ? 34 : 42)
            .background(
                palette.primaryBg.opacity(configuration.isPressed ? 0.84 : 1.0),
                in: RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
            )
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

public struct WorldQuietButtonStyle: ButtonStyle {
    let palette: WorldPalette
    var compact: Bool = false

    public init(_ palette: WorldPalette, compact: Bool = false) {
        self.palette = palette
        self.compact = compact
    }

    public func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
        configuration.label
            .font(.system(size: compact ? 13 : 14, weight: .medium))
            .tracking(-0.05)
            .foregroundStyle(palette.ink)
            .padding(.horizontal, compact ? 12 : 16)
            .frame(minHeight: compact ? 34 : 42)
            .background(
                configuration.isPressed ? palette.press : palette.surface,
                in: shape
            )
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: [palette.rimTop, palette.rimBottom],
                        startPoint: .top,
                        endPoint: .bottom
                    ),
                    lineWidth: 0.75
                )
            }
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

// MARK: - World Status Pill

public struct WorldStatusDot: View {
    let color: Color
    var size: CGFloat = 7

    public init(color: Color, size: CGFloat = 7) {
        self.color = color
        self.size = size
    }

    public var body: some View {
        Circle()
            .fill(color)
            .frame(width: size, height: size)
    }
}
