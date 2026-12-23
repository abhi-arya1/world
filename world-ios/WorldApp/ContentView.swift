import SwiftUI

enum WorldTab: Hashable {
    case displays
    case spaces
    case widgets
    case settings
}

struct ContentView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Environment(\.scenePhase) private var scenePhase
    @State private var selectedTab: WorldTab = .displays
    @State private var showPairSheet = false

    var body: some View {
        Group {
            if state.servers.isEmpty {
                OnboardingPairView(showPairSheet: $showPairSheet)
            } else {
                TabView(selection: $selectedTab) {
                    DisplaysTabView(showPairSheet: $showPairSheet)
                        .tag(WorldTab.displays)
                        .tabItem {
                            Label("Displays", systemImage: "rectangle.on.rectangle")
                        }

                    SpacesTabView(showPairSheet: $showPairSheet)
                        .tag(WorldTab.spaces)
                        .tabItem {
                            Label("Spaces", systemImage: "square.grid.2x2")
                        }

                    WidgetsTabView(showPairSheet: $showPairSheet)
                        .tag(WorldTab.widgets)
                        .tabItem {
                            Label("Widgets", systemImage: "rectangle.3.group")
                        }

                    SettingsTabView(showPairSheet: $showPairSheet)
                        .tag(WorldTab.settings)
                        .tabItem {
                            Label("Settings", systemImage: "gearshape")
                        }
                }
                .tint(p.ink)
                .task {
                    await state.refreshAll()
                }
                .onChange(of: scenePhase) { _, newPhase in
                    if newPhase == .active {
                        Task { await state.refreshAll() }
                    }
                }
                .onChange(of: state.requestedTab) { _, tab in
                    if let tab {
                        selectedTab = tab
                        state.requestedTab = nil
                    }
                }
            }
        }
        .sheet(isPresented: $showPairSheet) {
            PairComputerSheet()
                .environmentObject(state)
                .environment(\.worldPalette, p)
        }
    }
}

/// Native Liquid Glass dropdown Menu in the navigation toolbar for 1-tap computer switching.
struct ServerPickerToolbarMenu: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showPairSheet: Bool

    var body: some View {
        Menu {
            ForEach(state.servers) { server in
                let isActive = state.activeServer?.id == server.id
                let status = state.serverIsOnline[server.id]
                Button {
                    state.selectServer(server)
                } label: {
                    let suffix = status == false ? " (Offline)" : (server.isHome ? " · Home" : "")
                    Label(
                        "\(server.name)\(suffix)",
                        systemImage: isActive ? "checkmark" : "desktopcomputer"
                    )
                }
            }

            Divider()

            Button {
                showPairSheet = true
            } label: {
                Label("Pair Computer…", systemImage: "plus")
            }
        } label: {
            let server = state.activeServer
            HStack(spacing: 6) {
                if let server {
                    ServerStatusDot(isOnline: state.serverIsOnline[server.id])
                }
                Text(server?.name ?? "Pair Computer")
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                    .frame(maxWidth: 150)
                Image(systemName: "chevron.down")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(p.inkSecondary)
            }
            .padding(.horizontal, 2)
            .fixedSize(horizontal: true, vertical: false)
        }
        .task(id: state.servers.map(\.id)) {
            let servers = state.servers
            await withTaskGroup(of: Void.self) { group in
                for server in servers {
                    group.addTask {
                        await state.refreshServerStatus(server)
                    }
                }
            }
        }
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
