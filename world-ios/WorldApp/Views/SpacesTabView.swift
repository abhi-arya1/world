import SwiftUI
import WebKit

struct SpacesTabView: View {
    @EnvironmentObject private var state: AppState
    @Binding var showServersSheet: Bool

    var body: some View {
        NavigationStack {
            Group {
                if state.spaces.isEmpty {
                    ContentUnavailableView {
                        Label(
                            state.isOffline ? "Computer Offline" : "No Spaces Yet",
                            systemImage: state.isOffline ? "wifi.slash" : "square.grid.2x2"
                        )
                    } description: {
                        Text(
                            state.isOffline
                                ? "Reconnect your computer to open its spaces."
                                : "Spaces created on this computer show up here automatically."
                        )
                    } actions: {
                        Button("Refresh") {
                            Task { await state.refreshAll() }
                        }
                        .buttonStyle(.bordered)
                    }
                } else {
                    List(state.spaces) { space in
                        NavigationLink {
                            if let url = state.activeClient?.spaceURL(id: space.id) {
                                SpaceWebView(title: space.title, url: url)
                            } else {
                                Text("Invalid space URL")
                            }
                        } label: {
                            HStack(spacing: 12) {
                                Image(systemName: space.icon ?? "app.fill")
                                    .font(.title3)
                                    .foregroundStyle(Color.accentColor)
                                    .frame(width: 28)

                                VStack(alignment: .leading, spacing: 2) {
                                    Text(space.title)
                                        .font(.body.weight(.medium))
                                    if let desc = space.description, !desc.isEmpty {
                                        Text(desc)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(2)
                                    }
                                }
                            }
                            .padding(.vertical, 2)
                        }
                    }
                    .listStyle(.insetGrouped)
                    .refreshable {
                        await state.refreshAll()
                    }
                }
            }
            .navigationTitle("Spaces")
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

struct SpaceWebView: View {
    let title: String
    let url: URL
    @State private var reloadToken = UUID()

    var body: some View {
        WebViewRepresentable(url: url, reloadToken: reloadToken)
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        reloadToken = UUID()
                    } label: {
                        Image(systemName: "arrow.clockwise")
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
