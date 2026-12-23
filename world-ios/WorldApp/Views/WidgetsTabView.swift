import SwiftUI

struct WidgetsTabView: View {
    @EnvironmentObject private var state: AppState
    @Binding var showServersSheet: Bool

    var body: some View {
        NavigationStack {
            Group {
                if state.widgets.isEmpty {
                    ContentUnavailableView {
                        Label(
                            state.isOffline ? "Computer Offline" : "No Widgets Yet",
                            systemImage: state.isOffline ? "wifi.slash" : "rectangle.3.group"
                        )
                    } description: {
                        Text(
                            state.isOffline
                                ? "No cached widgets for this computer yet."
                                : "Create widgets from your computer or agent with `world widgets set` and add them to your iPhone Home Screen."
                        )
                    } actions: {
                        Button("Refresh") {
                            Task { await state.refreshAll() }
                        }
                        .buttonStyle(.bordered)
                    }
                } else {
                    ScrollView {
                        LazyVStack(spacing: 14) {
                            if state.isOffline {
                                HStack(spacing: 8) {
                                    Image(systemName: "wifi.slash")
                                        .foregroundStyle(.orange)
                                    Text("Showing last cached widgets while this computer is offline.")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                    Spacer()
                                }
                                .padding(12)
                                .background(Color.orange.opacity(0.1), in: RoundedRectangle(cornerRadius: 12))
                            }

                            if let banner = state.statusBanner {
                                HStack(spacing: 8) {
                                    Image(systemName: "checkmark.circle.fill")
                                        .foregroundStyle(.green)
                                    Text(banner)
                                        .font(.caption.weight(.medium))
                                    Spacer()
                                }
                                .padding(10)
                                .background(Color.green.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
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
                                .padding(16)
                                .background(
                                    RoundedRectangle(cornerRadius: 18, style: .continuous)
                                        .fill(Color(uiColor: .secondarySystemGroupedBackground))
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: 18, style: .continuous)
                                        .strokeBorder(Color.primary.opacity(0.06), lineWidth: 1)
                                )
                            }
                        }
                        .padding(16)
                    }
                    .background(Color(uiColor: .systemGroupedBackground))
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
                    }
                }
            }
        }
    }
}
