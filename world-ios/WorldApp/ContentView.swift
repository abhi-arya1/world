import SwiftUI

struct ContentView: View {
    @EnvironmentObject private var state: AppState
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
                .task {
                    await state.refreshAll()
                }
            }
        }
        .sheet(isPresented: $showServersSheet) {
            ServersSheet()
                .environmentObject(state)
        }
    }
}

struct ServerPickerToolbarButton: View {
    @EnvironmentObject private var state: AppState
    @Binding var showServersSheet: Bool

    var body: some View {
        Button {
            showServersSheet = true
        } label: {
            HStack(spacing: 6) {
                Circle()
                    .fill(state.isOffline ? Color.orange : Color.green)
                    .frame(width: 7, height: 7)
                Text(state.activeServer?.name ?? "Pair Server")
                    .font(.subheadline.weight(.medium))
                    .lineLimit(1)
                Image(systemName: "chevron.down")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(Color.secondary.opacity(0.12), in: Capsule())
        }
        .buttonStyle(.plain)
    }
}
