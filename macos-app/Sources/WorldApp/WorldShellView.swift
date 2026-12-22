import SwiftUI
import AppKit
import WebKit

struct WorldAppSpec: Codable, Identifiable, Equatable {
    struct WindowSpec: Codable, Equatable {
        let width: Double?
        let height: Double?
        let style: String?
        let floating: Bool?
    }
    let id: String
    let title: String
    let description: String?
    let icon: String?
    let order: Int?
    let style: String?
    let window: WindowSpec?
    let shortcut: String?
    let unstyled: Bool?

    var effectiveStyle: String {
        (window?.style ?? style ?? "window").lowercased()
    }
    var isFloating: Bool {
        if let f = window?.floating { return f }
        return effectiveStyle == "panel"
    }
    var defaultSize: NSSize {
        let w = window?.width ?? (effectiveStyle == "panel" ? 420 : 1100)
        let h = window?.height ?? (effectiveStyle == "panel" ? 560 : 760)
        return NSSize(width: max(320, w), height: max(240, h))
    }
}

struct WorldAppsEnvelope: Codable {
    let apps: [WorldAppSpec]?
}

@MainActor
final class WorldShellController: NSObject, ObservableObject {
    @Published var isLoaded = false
    @Published var lastError: String?

    let appId: String?
    let baseURL: URL
    weak var webView: WKWebView?
    var onOpenApp: ((String, Bool) -> Void)?
    var onSyncApps: (([WorldAppSpec]) -> Void)?

    private var healthTimer: Timer?

    init(appId: String?, baseURL: URL = URL(string: "http://127.0.0.1:47832/")!) {
        self.appId = appId
        self.baseURL = baseURL
        super.init()
    }

    var targetURL: URL {
        guard let appId = appId, !appId.isEmpty else { return baseURL }
        var comps = URLComponents(url: baseURL, resolvingAgainstBaseURL: false)
        comps?.queryItems = [URLQueryItem(name: "app", value: appId)]
        return comps?.url ?? baseURL
    }

    func attach(_ wv: WKWebView) {
        self.webView = wv
        loadWhenReady()
    }

    func loadWhenReady() {
        healthTimer?.invalidate()
        checkAndLoad()
        healthTimer = Timer.scheduledTimer(withTimeInterval: 0.45, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.checkAndLoad()
            }
        }
    }

    private func checkAndLoad() {
        if isLoaded {
            healthTimer?.invalidate()
            healthTimer = nil
            return
        }
        var req = URLRequest(url: baseURL.appendingPathComponent("me"))
        req.timeoutInterval = 1.0
        URLSession.shared.dataTask(with: req) { [weak self] _, resp, _ in
            guard let http = resp as? HTTPURLResponse, http.statusCode == 200 else { return }
            Task { @MainActor in
                guard let self = self, !self.isLoaded else { return }
                self.isLoaded = true
                self.lastError = nil
                self.healthTimer?.invalidate()
                self.healthTimer = nil
                self.webView?.load(URLRequest(url: self.targetURL, cachePolicy: .reloadIgnoringLocalCacheData))
            }
        }.resume()
    }

    func reload() {
        if isLoaded {
            webView?.reload()
        } else {
            loadWhenReady()
        }
    }

    func openCommandPalette(mode: String = "default") {
        let escaped = mode.replacingOccurrences(of: "'", with: "\\'")
        webView?.evaluateJavaScript("window.__worldShell && window.__worldShell.openPalette('\(escaped)')", completionHandler: nil)
    }

    func stop() {
        healthTimer?.invalidate()
        healthTimer = nil
    }
}

struct WorldWebView: NSViewRepresentable {
    @ObservedObject var controller: WorldShellController

    func makeCoordinator() -> Coordinator {
        Coordinator(controller: controller)
    }

    func makeNSView(context: Context) -> WKWebView {
        let cfg = WKWebViewConfiguration()
        cfg.preferences.setValue(true, forKey: "developerExtrasEnabled")
        cfg.userContentController.add(context.coordinator, name: "worldHost")

        let wv = WKWebView(frame: .zero, configuration: cfg)
        wv.navigationDelegate = context.coordinator
        wv.uiDelegate = context.coordinator
        wv.setValue(false, forKey: "drawsBackground")
        wv.allowsBackForwardNavigationGestures = false

        controller.attach(wv)
        return wv
    }

    func updateNSView(_ nsView: WKWebView, context: Context) {}

    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
        let controller: WorldShellController

        init(controller: WorldShellController) {
            self.controller = controller
        }

        func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
            guard message.name == "worldHost",
                  let dict = message.body as? [String: Any],
                  let action = dict["action"] as? String else { return }

            Task { @MainActor in
                switch action {
                case "openApp":
                    if let id = dict["id"] as? String, !id.isEmpty {
                        let newWin = (dict["newWindow"] as? Bool) ?? false
                        self.controller.onOpenApp?(id, newWin)
                    }
                case "syncApps":
                    if let raw = dict["apps"],
                       let data = try? JSONSerialization.data(withJSONObject: raw),
                       let apps = try? JSONDecoder().decode([WorldAppSpec].self, from: data) {
                        self.controller.onSyncApps?(apps)
                    }
                default:
                    break
                }
            }
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            webView.evaluateJavaScript("document.body.classList.add('mac-app');", completionHandler: nil)
        }

        func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            guard let url = navigationAction.request.url else {
                decisionHandler(.allow)
                return
            }
            let host = url.host ?? ""
            let isLocal = host == "127.0.0.1" || host == "localhost" || url.scheme == "about"
            if !isLocal && (url.scheme == "http" || url.scheme == "https") {
                NSWorkspace.shared.open(url)
                decisionHandler(.cancel)
                return
            }
            decisionHandler(.allow)
        }

        func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
            if let url = navigationAction.request.url {
                NSWorkspace.shared.open(url)
            }
            return nil
        }
    }
}

struct WorldShellView: View {
    @ObservedObject var daemon: WorldDaemonHost
    @ObservedObject var controller: WorldShellController

    var body: some View {
        ZStack(alignment: .top) {
            WorldWebView(controller: controller)
                .frame(maxWidth: .infinity, maxHeight: .infinity)

            if !controller.isLoaded {
                VStack(spacing: 12) {
                    ProgressView()
                        .controlSize(.small)
                    Text("Connecting to World…")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(.secondary)
                    if let err = daemon.lastError {
                        Text(err)
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(.red)
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, 24)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Color(nsColor: .windowBackgroundColor))
            }

            if !daemon.accessibilityGranted || !daemon.screenRecordingGranted {
                HStack(spacing: 10) {
                    Image(systemName: "hand.raised.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(.orange)
                    Text(permissionSummary)
                        .font(.system(size: 12, weight: .medium))
                    Spacer()
                    if !daemon.accessibilityGranted {
                        Button("Accessibility") { daemon.requestAccessibility() }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                    }
                    if !daemon.screenRecordingGranted {
                        Button("Screen Recording") { daemon.requestScreenRecording() }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(.ultraThinMaterial)
                .overlay(alignment: .bottom) { Divider() }
                .padding(.top, 2)
            }
        }
        .background(Color(nsColor: .windowBackgroundColor))
    }

    private var permissionSummary: String {
        switch (daemon.accessibilityGranted, daemon.screenRecordingGranted) {
        case (false, false): return "Grant Accessibility & Screen Recording for OS automation"
        case (false, true): return "Grant Accessibility for OS automation"
        case (true, false): return "Grant Screen Recording for screenshots"
        case (true, true): return ""
        }
    }
}
