import Foundation
import AppKit
import ApplicationServices
import CoreGraphics

/// Hosts the local `world server run` daemon as a direct child process of World.app.
///
/// Why this matters on macOS:
/// macOS TCC attributes Accessibility and Screen Recording permissions to the
/// **responsible process** (the top-level .app bundle that spawned the daemon).
/// By letting `/Applications/World.app` own the `world` daemon as a child process,
/// the user only ever has to toggle **World** (with its globe icon right in /Applications)
/// in System Settings -> Privacy & Security — never hunting for `/opt/homebrew/bin/world`.
@MainActor
final class WorldDaemonHost: ObservableObject {
    static let shared = WorldDaemonHost()

    @Published var serverRunning: Bool = false
    @Published var serverHostedByApp: Bool = false
    @Published var serverPID: Int32? = nil
    @Published var accessibilityGranted: Bool = false
    @Published var screenRecordingGranted: Bool = false
    @Published var lastError: String? = nil

    private var daemonProcess: Process?
    private var shouldKeepRunning: Bool = true
    private var restartWorkItem: DispatchWorkItem?
    private var permTimer: Timer?

    private init() {
        refreshPermissions()
    }

    var allPermissionsGranted: Bool {
        accessibilityGranted && screenRecordingGranted
    }

    func refreshPermissions() {
        accessibilityGranted = AXIsProcessTrusted()
        screenRecordingGranted = CGPreflightScreenCaptureAccess()
    }

    func startPermissionPolling() {
        permTimer?.invalidate()
        permTimer = Timer.scheduledTimer(withTimeInterval: 2.0, repeats: true) { [weak self] _ in
            Task { @MainActor in
                guard let self else { return }
                let oldAX = self.accessibilityGranted
                let oldSR = self.screenRecordingGranted
                self.refreshPermissions()
                if (!oldAX && self.accessibilityGranted) || (!oldSR && self.screenRecordingGranted) {
                    // Permissions just flipped to granted — restart daemon so it picks up fresh TCC state if needed
                    await self.refreshDaemonStatus()
                }
            }
        }
    }

    /// Triggers macOS's native prompt for Accessibility attributed to World.app, and opens System Settings.
    func requestAccessibility() {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        let opts = [key: true] as CFDictionary
        _ = AXIsProcessTrustedWithOptions(opts)
        refreshPermissions()
        openPrivacyPane("Privacy_Accessibility")
    }

    /// Triggers macOS's native prompt for Screen Recording attributed to World.app, and opens System Settings.
    func requestScreenRecording() {
        _ = CGRequestScreenCaptureAccess()
        refreshPermissions()
        openPrivacyPane("Privacy_ScreenCapture")
    }

    func openPrivacyPane(_ anchor: String) {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(anchor)") {
            NSWorkspace.shared.open(url)
        }
    }

    /// Stops any stray terminal-launched world server, then spawns `world server run --tailscale`
    /// directly as a child process of World.app so it inherits World.app's TCC grants.
    func startHostedServer() {
        shouldKeepRunning = true
        restartWorkItem?.cancel()

        if let existing = daemonProcess, existing.isRunning {
            serverRunning = true
            serverHostedByApp = true
            serverPID = existing.processIdentifier
            return
        }

        let bin = findWorldBinary()
        guard FileManager.default.isExecutableFile(atPath: bin) else {
            lastError = "world binary not found at \(bin)"
            serverRunning = false
            return
        }

        // First unload any legacy LaunchAgent (which has KeepAlive=true and would fight World.app
        // for port 47831 + run outside World.app's TCC bundle) and stop any standalone CLI server.
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let uid = getuid()
            let plistPath = FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Library/LaunchAgents/dev.world.server.plist").path
            if FileManager.default.fileExists(atPath: plistPath) {
                let bootout = Process()
                bootout.executableURL = URL(fileURLWithPath: "/bin/launchctl")
                bootout.arguments = ["bootout", "gui/\(uid)/dev.world.server"]
                bootout.standardOutput = Pipe()
                bootout.standardError = Pipe()
                try? bootout.run()
                bootout.waitUntilExit()
            }

            let stopProc = Process()
            stopProc.executableURL = URL(fileURLWithPath: bin)
            stopProc.arguments = ["server", "stop"]
            stopProc.standardOutput = Pipe()
            stopProc.standardError = Pipe()
            try? stopProc.run()
            stopProc.waitUntilExit()

            // Brief pause for socket cleanup
            usleep(200_000)

            Task { @MainActor in
                self?.spawnChildServer(binaryPath: bin)
            }
        }
    }

    private func spawnChildServer(binaryPath: String) {
        guard shouldKeepRunning else { return }

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: binaryPath)
        proc.arguments = [
            "server", "run",
            "--tailscale",
            "--port", "47831",
            "--tailscale-mode", "auto",
            "--no-prompt",
        ]

        var env = ProcessInfo.processInfo.environment
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        env["PATH"] = "/opt/homebrew/bin:/usr/local/bin:/Applications/Tailscale.app/Contents/MacOS:\(home)/.local/bin:" + (env["PATH"] ?? "/usr/bin:/bin")
        env["WORLD_NO_PROMPT"] = "1"
        proc.environment = env

        // Redirect daemon logs to ~/.local/state/world/run/server.log
        let runDir = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".local/state/world/run", isDirectory: true)
        try? FileManager.default.createDirectory(at: runDir, withIntermediateDirectories: true)
        let logURL = runDir.appendingPathComponent("server.log")
        if !FileManager.default.fileExists(atPath: logURL.path) {
            FileManager.default.createFile(atPath: logURL.path, contents: nil)
        }
        if let fh = try? FileHandle(forWritingTo: logURL) {
            _ = try? fh.seekToEnd()
            proc.standardOutput = fh
            proc.standardError = fh
        }

        proc.terminationHandler = { [weak self] finished in
            Task { @MainActor in
                guard let self else { return }
                if self.daemonProcess === finished {
                    self.daemonProcess = nil
                    self.serverPID = nil
                    self.serverRunning = false
                    self.serverHostedByApp = false
                }
                if self.shouldKeepRunning {
                    let item = DispatchWorkItem { [weak self] in
                        Task { @MainActor in
                            self?.spawnChildServer(binaryPath: binaryPath)
                        }
                    }
                    self.restartWorkItem = item
                    DispatchQueue.main.asyncAfter(deadline: .now() + 2.0, execute: item)
                }
            }
        }

        do {
            try proc.run()
            self.daemonProcess = proc
            self.serverPID = proc.processIdentifier
            self.serverRunning = true
            self.serverHostedByApp = true
            self.lastError = nil
        } catch {
            self.lastError = "Failed to start world daemon: \(error.localizedDescription)"
            self.serverRunning = false
            self.serverHostedByApp = false
        }
    }

    func restartHostedServer() {
        stopHostedServer(permanently: false)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in
            self?.startHostedServer()
        }
    }

    func stopHostedServer(permanently: Bool = true) {
        if permanently {
            shouldKeepRunning = false
        }
        restartWorkItem?.cancel()
        restartWorkItem = nil
        if let proc = daemonProcess, proc.isRunning {
            proc.terminate()
        }
        daemonProcess = nil
        serverPID = nil
        serverRunning = false
        serverHostedByApp = false
    }

    func refreshDaemonStatus() async {
        refreshPermissions()
        if let proc = daemonProcess, proc.isRunning {
            serverRunning = true
            serverHostedByApp = true
            serverPID = proc.processIdentifier
        } else {
            serverRunning = false
            serverHostedByApp = false
            serverPID = nil
        }
    }

    func findWorldBinary() -> String {
        let candidates = [
            "/opt/homebrew/bin/world",
            "/usr/local/bin/world",
            FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin/world").path,
        ]
        for c in candidates where FileManager.default.isExecutableFile(atPath: c) {
            return c
        }
        return "/opt/homebrew/bin/world"
    }
}
