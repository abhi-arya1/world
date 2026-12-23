import SwiftUI
import WebKit

struct SpacesTabView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showPairSheet: Bool

    var body: some View {
        NavigationStack {
            ZStack {
                p.bgDeep.ignoresSafeArea()

                if state.spaces.isEmpty {
                    ScrollView {
                        VStack(spacing: 16) {
                            Spacer(minLength: 48)
                            WorldEmptyCard(
                                icon: state.isOffline ? "wifi.slash" : "square.grid.2x2",
                                title: state.isOffline ? "Computer Offline" : "No Spaces Yet",
                                message: state.isOffline
                                    ? "Reconnect your computer to open its spaces."
                                    : "Spaces built on this computer appear here automatically.",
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
                        LazyVStack(spacing: 10) {
                            ForEach(state.spaces) { space in
                                NavigationLink {
                                    if let url = state.activeClient?.spaceURL(id: space.id) {
                                        SpaceWebView(title: space.title, url: url)
                                    } else {
                                        Text("Invalid space URL")
                                            .foregroundStyle(p.inkSecondary)
                                    }
                                } label: {
                                    spaceRow(space)
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.horizontal, 16)
                        .padding(.top, 10)
                        .padding(.bottom, 108)
                    }
                    .refreshable {
                        await state.refreshAll()
                    }
                }
            }
            .navigationTitle("Spaces")
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    ServerPickerToolbarMenu(showPairSheet: $showPairSheet)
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

    private func spaceRow(_ space: WorldSpace) -> some View {
        HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                    .fill(p.canvas)
                    .frame(width: 38, height: 38)
                    .overlay {
                        RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                            .strokeBorder(p.hairline, lineWidth: 0.75)
                    }
                Image(systemName: space.icon ?? "square.grid.2x2")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(p.ink)
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(space.title)
                    .font(.system(size: 15, weight: .semibold))
                    .tracking(-0.15)
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                if let desc = space.description, !desc.isEmpty {
                    Text(desc)
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.inkSecondary)
                        .lineLimit(2)
                }
            }

            Spacer(minLength: 4)

            Image(systemName: "chevron.right")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(p.inkTertiary)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .worldSurface(p, radius: WorldRadius.card)
    }
}

struct SpaceWebView: View {
    @Environment(\.worldPalette) private var p
    let title: String
    let url: URL
    @State private var reloadToken = UUID()

    var body: some View {
        WebViewRepresentable(url: url, reloadToken: reloadToken)
            .background(p.bgDeep)
            .ignoresSafeArea(edges: .bottom)
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar(.hidden, for: .tabBar)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        reloadToken = UUID()
                    } label: {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: 14, weight: .medium))
                            .foregroundStyle(p.inkSecondary)
                    }
                }
            }
    }
}

struct WebViewRepresentable: UIViewRepresentable {
    let url: URL
    let reloadToken: UUID

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.allowsInlineMediaPlayback = true
        let webView = WKWebView(frame: .zero, configuration: config)
        webView.allowsBackForwardNavigationGestures = true
        webView.load(URLRequest(url: url))
        return webView
    }

    func updateUIView(_ webView: WKWebView, context: Context) {
        if webView.url?.absoluteString != url.absoluteString {
            webView.load(URLRequest(url: url))
        }
    }
}
