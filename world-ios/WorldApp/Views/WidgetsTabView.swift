import SwiftUI

struct WidgetsTabView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showServersSheet: Bool

    var body: some View {
        NavigationStack {
            ZStack {
                p.bgDeep.ignoresSafeArea()

                if state.widgets.isEmpty {
                    ScrollView {
                        VStack(spacing: 16) {
                            Spacer(minLength: 48)
                            WorldEmptyCard(
                                icon: state.isOffline ? "wifi.slash" : "rectangle.3.group",
                                title: state.isOffline ? "Computer Offline" : "No Widgets Yet",
                                message: state.isOffline
                                    ? "No cached widgets for this computer yet."
                                    : "Create widgets from your computer or agent with `world widgets set` and pin them to your Home Screen.",
                                actionLabel: "Refresh"
                            ) {
                                Task { await state.refreshAll() }
                            }
                        }
                    }
                    .refreshable {
                        await state.refreshAll()
                    }
                } else {
                    ScrollView {
                        LazyVStack(spacing: 12) {
                            if state.isOffline {
                                HStack(spacing: 8) {
                                    WorldStatusDot(color: p.pending, size: 7)
                                    Text("Showing cached widgets while this computer is offline.")
                                        .font(.system(size: 12.5))
                                        .foregroundStyle(p.inkSecondary)
                                    Spacer()
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                .worldSurface(p, radius: WorldRadius.panel, fill: p.canvas, border: p.pending.opacity(0.45))
                            }

                            if let banner = state.statusBanner {
                                HStack(spacing: 8) {
                                    WorldStatusDot(color: p.live, size: 7)
                                    Text(banner)
                                        .font(.system(size: 12.5, weight: .medium))
                                        .foregroundStyle(p.ink)
                                    Spacer()
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                                .worldSurface(p, radius: WorldRadius.panel, fill: p.canvas, border: p.live.opacity(0.45))
                            }

                            ForEach(state.widgets) { spec in
                                WidgetCardView(
                                    spec: spec,
                                    serverURL: state.activeServer?.baseURL ?? "",
                                    serverName: state.activeServer?.name,
                                    isOffline: state.isOffline,
                                    compact: false
                                ) { action in
                                    Task { await state.triggerWidgetAction(widget: spec, action: action) }
                                }
                                .padding(15)
                                .worldSurface(p, radius: WorldRadius.frame)
                            }
                        }
                        .padding(.horizontal, 16)
                        .padding(.top, 12)
                        .padding(.bottom, 24)
                    }
                    .refreshable {
                        await state.refreshAll()
                    }
                }
            }
            .navigationTitle("Widgets")
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    ServerPickerToolbarButton(showServersSheet: $showServersSheet)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        Task { await state.refreshAll() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: 14, weight: .medium))
                            .foregroundStyle(p.inkSecondary)
                    }
                }
            }
        }
    }
}
