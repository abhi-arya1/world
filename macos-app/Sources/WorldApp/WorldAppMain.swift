import SwiftUI
import AppKit

@MainActor
final class WorldWindowEntry: NSObject, NSWindowDelegate {
    let key: String
    let appId: String?
    let window: NSWindow
    let controller: WorldShellController
    var onClose: ((String) -> Void)?

    init(key: String, appId: String?, window: NSWindow, controller: WorldShellController) {
        self.key = key
        self.appId = appId
        self.window = window
        self.controller = controller
        super.init()
        self.window.delegate = self
    }

    func windowWillClose(_ notification: Notification) {
        controller.stop()
        onClose?(key)
    }
}

@MainActor
final class WorldAppDelegate: NSObject, NSApplicationDelegate {
    let daemon = WorldDaemonHost.shared
    private var windows: [String: WorldWindowEntry] = [:]
    private var apps: [WorldAppSpec] = []
    private var statusItem: NSStatusItem?
    private var pollTimer: Timer?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        buildAppMenu()
        buildStatusItem()
        daemon.startPermissionPolling()
        daemon.startHostedServer()
        GlobalInspector.shared.start()

        // Fetch apps as soon as daemon is up and open the primary app window
        fetchAppsAndBootstrap()
        pollTimer = Timer.scheduledTimer(withTimeInterval: 3.0, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.refreshAppsMenuOnly()
            }
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            if let first = apps.first {
                openAppWindow(spec: first)
            } else {
                openAppWindow(appId: nil, title: "World", spec: nil)
            }
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        pollTimer?.invalidate()
        GlobalInspector.shared.stop()
        daemon.stopHostedServer(permanently: true)
    }

    // MARK: - Spatial Multi-Window Manager

    private func fetchAppsAndBootstrap() {
        fetchApps { [weak self] list in
            guard let self = self else { return }
            self.apps = list
            self.rebuildStatusMenu()
            if self.windows.isEmpty {
                if let first = list.first {
                    self.openAppWindow(spec: first)
                } else {
                    self.openAppWindow(appId: nil, title: "World", spec: nil)
                }
            }
        }
        // Fallback if daemon takes >0.8s on cold start
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.9) { [weak self] in
            guard let self = self, self.windows.isEmpty else { return }
            self.openAppWindow(appId: nil, title: "World", spec: nil)
        }
    }

    private func refreshAppsMenuOnly() {
        fetchApps { [weak self] list in
            guard let self = self else { return }
            if list != self.apps {
                self.apps = list
                self.rebuildStatusMenu()
            }
        }
    }

    private func fetchApps(completion: @escaping ([WorldAppSpec]) -> Void) {
        guard let url = URL(string: "http://127.0.0.1:47832/apps") else { return }
        var req = URLRequest(url: url)
        req.timeoutInterval = 1.2
        URLSession.shared.dataTask(with: req) { data, resp, _ in
            guard let http = resp as? HTTPURLResponse, http.statusCode == 200,
                  let data = data,
                  let env = try? JSONDecoder().decode(WorldAppsEnvelope.self, from: data),
                  let list = env.apps else { return }
            Task { @MainActor in
                completion(list)
            }
        }.resume()
    }

    func openAppById(_ id: String, forceNewWindow: Bool = false) {
        let spec = apps.first(where: { $0.id == id })
        if let existing = windows[id], !forceNewWindow {
            existing.window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }
        openAppWindow(appId: id, title: spec?.title ?? id, spec: spec)
    }

    func openAppWindow(spec: WorldAppSpec) {
        openAppWindow(appId: spec.id, title: spec.title, spec: spec)
    }

    private func openAppWindow(appId: String?, title: String, spec: WorldAppSpec?) {
        let key = appId ?? "__world_home__"
        if let existing = windows[key] {
            existing.window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }

        let style = spec?.effectiveStyle ?? "window"
        let isPanel = style == "panel"
        let isFrameless = style == "frameless"
        let size = spec?.defaultSize ?? NSSize(width: 1100, height: 760)

        var mask: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        if isPanel {
            mask.insert(.utilityWindow)
        } else if isFrameless {
            mask = [.borderless, .resizable]
        }

        let frame = NSRect(origin: .zero, size: size)
        let win: NSWindow = isPanel
            ? NSPanel(contentRect: frame, styleMask: mask, backing: .buffered, defer: false)
            : NSWindow(contentRect: frame, styleMask: mask, backing: .buffered, defer: false)

        win.title = title
        win.titlebarAppearsTransparent = false
        win.titleVisibility = .visible
        win.toolbarStyle = .unifiedCompact
        win.minSize = NSSize(width: 340, height: 260)
        win.isReleasedWhenClosed = false
        win.collectionBehavior.insert(.fullScreenPrimary)
        if spec?.isFloating == true {
            win.level = .floating
        }

        // Remember each app's exact position and size independently
        let autosave = "World.AppWindow.\(key)"
        if !win.setFrameUsingName(autosave) {
            win.center()
            // Subtle cascade offset when opening multiple windows
            if !windows.isEmpty {
                let offset = CGFloat(windows.count * 26)
                let orig = win.frame.origin
                win.setFrameOrigin(NSPoint(x: orig.x + offset, y: orig.y - offset))
            }
        }
        win.setFrameAutosaveName(autosave)

        let controller = WorldShellController(appId: appId)
        controller.onOpenApp = { [weak self] targetId, newWin in
            self?.openAppById(targetId, forceNewWindow: newWin)
        }
        controller.onSyncApps = { [weak self] list in
            guard let self = self else { return }
            self.apps = list
            self.rebuildStatusMenu()
        }

        let view = WorldShellView(daemon: daemon, controller: controller)
        win.contentViewController = NSHostingController(rootView: view)

        let entry = WorldWindowEntry(key: key, appId: appId, window: win, controller: controller)
        entry.onClose = { [weak self] closedKey in
            self?.windows.removeValue(forKey: closedKey)
            self?.rebuildStatusMenu()
        }
        windows[key] = entry
        rebuildStatusMenu()

        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func activeController() -> WorldShellController? {
        if let keyWin = NSApp.keyWindow,
           let entry = windows.values.first(where: { $0.window === keyWin }) {
            return entry.controller
        }
        return windows.values.first?.controller
    }

    // MARK: - Menu Bar Extra (Direct App Launcher)

    private func buildStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let btn = item.button {
            btn.image = NSImage(systemSymbolName: "globe", accessibilityDescription: "World")
            btn.image?.isTemplate = true
        }
        self.statusItem = item
        rebuildStatusMenu()
    }

    private func rebuildStatusMenu() {
        let menu = NSMenu()

        if !apps.isEmpty {
            let header = NSMenuItem(title: "Apps", action: nil, keyEquivalent: "")
            header.isEnabled = false
            menu.addItem(header)

            for app in apps {
                let isOpen = windows[app.id] != nil
                let label = isOpen ? "●  \(app.title)" : "    \(app.title)"
                let mi = NSMenuItem(title: label, action: #selector(menuOpenApp(_:)), keyEquivalent: "")
                mi.target = self
                mi.representedObject = app.id
                menu.addItem(mi)
            }
            menu.addItem(.separator())
        }

        let cmdk = NSMenuItem(title: "Command Palette…", action: #selector(openCommandPalette), keyEquivalent: "k")
        cmdk.target = self
        menu.addItem(cmdk)

        let customize = NSMenuItem(title: "Customize Current App…", action: #selector(customizeCurrentApp), keyEquivalent: "")
        customize.target = self
        menu.addItem(customize)

        let inspectToggle = NSMenuItem(
            title: "OS-Wide Inspector (⌥⇧Click)",
            action: #selector(toggleGlobalInspector),
            keyEquivalent: ""
        )
        inspectToggle.target = self
        inspectToggle.state = GlobalInspector.shared.isEnabled ? .on : .off
        menu.addItem(inspectToggle)

        menu.addItem(.separator())

        let browser = NSMenuItem(title: "Open in Browser", action: #selector(openInBrowser), keyEquivalent: "")
        browser.target = self
        menu.addItem(browser)

        let restart = NSMenuItem(title: "Restart World Daemon", action: #selector(restartDaemon), keyEquivalent: "")
        restart.target = self
        menu.addItem(restart)

        menu.addItem(.separator())

        let quit = NSMenuItem(title: "Quit World", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(quit)

        statusItem?.menu = menu
    }

    // MARK: - App Menu Bar

    private func buildAppMenu() {
        let mainMenu = NSMenu()

        let appItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "About World", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        let restartItem = NSMenuItem(title: "Restart World Daemon", action: #selector(restartDaemon), keyEquivalent: "")
        restartItem.target = self
        appMenu.addItem(restartItem)
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide World", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: "Quit World", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        mainMenu.addItem(appItem)

        let editItem = NSMenuItem()
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        editMenu.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu
        mainMenu.addItem(editItem)

        let viewItem = NSMenuItem()
        let viewMenu = NSMenu(title: "View")
        let cmdK = NSMenuItem(title: "Command Palette…", action: #selector(openCommandPalette), keyEquivalent: "k")
        cmdK.target = self
        viewMenu.addItem(cmdK)
        let custom = NSMenuItem(title: "Customize This App…", action: #selector(customizeCurrentApp), keyEquivalent: "e")
        custom.keyEquivalentModifierMask = [.command, .shift]
        custom.target = self
        viewMenu.addItem(custom)
        let reload = NSMenuItem(title: "Reload App", action: #selector(reloadApp), keyEquivalent: "r")
        reload.target = self
        viewMenu.addItem(reload)
        viewMenu.addItem(.separator())
        let openBrowser = NSMenuItem(title: "Open in Browser", action: #selector(openInBrowser), keyEquivalent: "")
        openBrowser.target = self
        viewMenu.addItem(openBrowser)
        viewItem.submenu = viewMenu
        mainMenu.addItem(viewItem)

        let winItem = NSMenuItem()
        let winMenu = NSMenu(title: "Window")
        winMenu.addItem(withTitle: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        winMenu.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        winItem.submenu = winMenu
        mainMenu.addItem(winItem)

        NSApp.mainMenu = mainMenu
        NSApp.windowsMenu = winMenu
    }

    // MARK: - Actions

    @objc private func menuOpenApp(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        openAppById(id, forceNewWindow: false)
    }

    @objc private func openCommandPalette() {
        if windows.isEmpty {
            if let first = apps.first { openAppWindow(spec: first) }
            else { openAppWindow(appId: nil, title: "World", spec: nil) }
        }
        NSApp.activate(ignoringOtherApps: true)
        activeController()?.openCommandPalette(mode: "default")
    }

    @objc private func customizeCurrentApp() {
        NSApp.activate(ignoringOtherApps: true)
        activeController()?.openCommandPalette(mode: "customize")
    }

    @objc private func toggleGlobalInspector() {
        GlobalInspector.shared.isEnabled.toggle()
        rebuildStatusMenu()
    }

    @objc private func reloadApp() {
        activeController()?.reload()
    }

    @objc private func openInBrowser() {
        if let url = URL(string: "http://127.0.0.1:47832/") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func restartDaemon() {
        daemon.restartHostedServer()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in
            self?.windows.values.forEach { $0.controller.reload() }
        }
    }
}

@main
struct WorldMain {
    static func main() {
        let app = NSApplication.shared
        let delegate = WorldAppDelegate()
        app.delegate = delegate
        app.run()
    }
}
