import SwiftUI

struct ContentView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @State private var showServersSheet = false

    var body: some View {
        Group {
            if state.servers.isEmpty {
                OnboardingPairView(showServersSheet: $showServersSheet)
            } else {
                TabView {
                    DisplaysTabView(showServersSheet: $showServersSheet)
                        .tabItem {
                            Label("Displays", systemImage: "rectangle.on.rectangle")
                        }

                    SpacesTabView(showServersSheet: $showServersSheet)
                        .tabItem {
                            Label("Spaces", systemImage: "square.grid.2x2")
                        }

                    WidgetsTabView(showServersSheet: $showServersSheet)
                        .tabItem {
                            Label("Widgets", systemImage: "rectangle.3.group")
                        }
                }
                .tint(p.ink)
                .task {
                    await state.refreshAll()
                }
            }
        }
        .sheet(isPresented: $showServersSheet) {
            ServersSheet()
                .environmentObject(state)
                .environment(\.worldPalette, p)
        }
    }
}

struct ServerPickerToolbarButton: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showServersSheet: Bool

    var body: some View {
        Button {
            showServersSheet = true
        } label: {
            let server = state.activeServer
            HStack(spacing: 6) {
                if let server {
                    ServerStatusDot(isOnline: state.serverIsOnline[server.id])
                }
                Text(server?.name ?? "Pair Computer")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                    .frame(maxWidth: 140)
                Image(systemName: "chevron.down")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(p.inkTertiary)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(p.surface, in: Capsule())
            .overlay {
                Capsule()
                    .strokeBorder(
                        LinearGradient(
                            colors: [p.rimTop, p.rimBottom],
                            startPoint: .top,
                            endPoint: .bottom
                        ),
                        lineWidth: 0.75
                    )
            }
            .fixedSize(horizontal: true, vertical: false)
        }
        .buttonStyle(.plain)
    }
}

struct ServerStatusDot: View {
    @Environment(\.worldPalette) private var p
    let isOnline: Bool?

    var body: some View {
        let (color, label): (Color, LocalizedStringKey) = switch isOnline {
        case true?: (p.live, "Online")
        case false?: (p.pending, "Offline")
        case nil: (p.inkTertiary, "Status unknown")
        }
        WorldStatusDot(color: color, size: 7)
            .accessibilityLabel(Text(label))
    }
}

struct WorldEmptyCard: View {
    @Environment(\.worldPalette) private var p
    let icon: String
    let title: String
    let message: String
    let actionLabel: String
    let action: () -> Void

    var body: some View {
        VStack(spacing: 14) {
            ZStack {
                RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)
                    .fill(p.canvas)
                    .frame(width: 44, height: 44)
                    .overlay {
                        RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)
                            .strokeBorder(p.hairline, lineWidth: 0.75)
                    }
                Image(systemName: icon)
                    .font(.system(size: 18, weight: .medium))
                    .foregroundStyle(p.inkSecondary)
            }

            VStack(spacing: 5) {
                Text(title)
                    .font(.system(size: 16, weight: .semibold))
                    .tracking(-0.2)
                    .foregroundStyle(p.ink)

                Text(message)
                    .font(.system(size: 13.5))
                    .foregroundStyle(p.inkSecondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Button(actionLabel, action: action)
                .buttonStyle(WorldQuietButtonStyle(p, compact: true))
                .padding(.top, 2)
        }
        .padding(.horizontal, 24)
        .padding(.vertical, 28)
        .frame(maxWidth: .infinity)
        .worldSurface(p, radius: WorldRadius.frame)
        .padding(.horizontal, 16)
    }
}
