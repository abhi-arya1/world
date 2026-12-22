import AppKit
import ApplicationServices
import CoreGraphics
import SwiftUI

// MARK: - Inspected Element Model

struct OSInspectedElement {
    let clickPointQuartz: CGPoint
    let appName: String
    let bundleId: String
    let pid: pid_t
    let appIcon: NSImage?
    let windowTitle: String
    let role: String
    let subrole: String
    let title: String
    let axDescription: String
    let value: String
    let identifier: String
    let frameQuartz: CGRect?
    let ancestors: [String]
    var screenshotPath: String?
    var screenshotImage: NSImage?
    var screenshotBase64: String?

    var summaryBadge: String {
        let shortRole = role.replacingOccurrences(of: "AX", with: "")
        let label = [title, axDescription, value].first(where: { !$0.isEmpty }) ?? ""
        if label.isEmpty {
            return shortRole.isEmpty ? "Element" : shortRole
        }
        let clipped = label.count > 36 ? String(label.prefix(36)) + "…" : label
        return shortRole.isEmpty ? clipped : "\(shortRole) · \(clipped)"
    }
}

// MARK: - Floating Highlight Ring Window

@MainActor
private final class ElementHighlightWindow: NSWindow {
    init(quartzRect: CGRect) {
        let cocoaRect = Self.quartzToCocoa(quartzRect)
        let padded = cocoaRect.insetBy(dx: -4, dy: -4)
        super.init(
            contentRect: padded,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        self.isOpaque = false
        self.backgroundColor = .clear
        self.hasShadow = false
        self.ignoresMouseEvents = true
        self.level = .floating
        self.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]

        let box = NSView(frame: NSRect(origin: .zero, size: padded.size))
        box.wantsLayer = true
        box.layer?.cornerRadius = 8
        box.layer?.borderWidth = 2.5
        box.layer?.borderColor = NSColor.controlAccentColor.cgColor
        box.layer?.backgroundColor = NSColor.controlAccentColor.withAlphaComponent(0.08).cgColor
        self.contentView = box
    }

    static func quartzToCocoa(_ rect: CGRect) -> NSRect {
        let primaryHeight = NSScreen.screens.first?.frame.height ?? 1080
        let cocoaY = primaryHeight - rect.origin.y - rect.size.height
        return NSRect(x: rect.origin.x, y: cocoaY, width: rect.size.width, height: rect.size.height)
    }
}

// MARK: - Inspector HUD SwiftUI Content

private final class InspectorHUDModel: ObservableObject {
    @Published var element: OSInspectedElement
    @Published var prompt: String = ""
    @Published var status: String = ""
    @Published var isSending: Bool = false
    @Published var didSend: Bool = false

    init(element: OSInspectedElement) {
        self.element = element
    }
}

private struct InspectorHUDView: View {
    @ObservedObject var model: InspectorHUDModel
    var onSend: (String) -> Void
    var onDismiss: () -> Void
    @FocusState private var inputFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            // Header: App icon + name + AX badge + close
            HStack(spacing: 8) {
                if let icon = model.element.appIcon {
                    Image(nsImage: icon)
                        .resizable()
                        .frame(width: 20, height: 20)
                        .cornerRadius(4)
                } else {
                    Image(systemName: "macwindow")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundStyle(.secondary)
                }

                VStack(alignment: .leading, spacing: 1) {
                    Text(model.element.appName)
                        .font(.system(size: 12, weight: .semibold))
                        .lineLimit(1)
                    Text(model.element.summaryBadge)
                        .font(.system(size: 10.5))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                Spacer(minLength: 6)

                Text("⌥⇧Click")
                    .font(.system(size: 9.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 2)
                    .background(Color.primary.opacity(0.06))
                    .cornerRadius(4)

                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 20, height: 20)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }

            // Optional crop preview thumbnail
            if let img = model.element.screenshotImage {
                Image(nsImage: img)
                    .resizable()
                    .aspectRatio(contentMode: .fit)
                    .frame(maxWidth: .infinity, maxHeight: 108)
                    .background(Color.black.opacity(0.08))
                    .cornerRadius(7)
                    .overlay(
                        RoundedRectangle(cornerRadius: 7)
                            .strokeBorder(Color.primary.opacity(0.1), lineWidth: 0.75)
                    )
            }

            // Prompt input row
            HStack(spacing: 8) {
                TextField("Ask your agent about this…", text: $model.prompt)
                    .textFieldStyle(.plain)
                    .font(.system(size: 13))
                    .focused($inputFocused)
                    .disabled(model.isSending || model.didSend)
                    .onSubmit {
                        let trimmed = model.prompt.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !trimmed.isEmpty {
                            onSend(trimmed)
                        }
                    }

                Button(action: {
                    let trimmed = model.prompt.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !trimmed.isEmpty {
                        onSend(trimmed)
                    }
                }) {
                    if model.isSending {
                        ProgressView()
                            .controlSize(.small)
                            .frame(width: 24, height: 24)
                    } else if model.didSend {
                        Image(systemName: "checkmark.circle.fill")
                            .font(.system(size: 16))
                            .foregroundStyle(.green)
                    } else {
                        Image(systemName: "arrow.up.circle.fill")
                            .font(.system(size: 18))
                            .foregroundStyle(
                                model.prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                    ? Color.secondary.opacity(0.4)
                                    : Color.accentColor
                            )
                    }
                }
                .buttonStyle(.plain)
                .disabled(model.isSending || model.didSend || model.prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(Color(nsColor: .textBackgroundColor).opacity(0.65))
            .cornerRadius(8)
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(Color.primary.opacity(0.12), lineWidth: 0.75)
            )

            if !model.status.isEmpty {
                Text(model.status)
                    .font(.system(size: 11))
                    .foregroundStyle(model.didSend ? Color.green : Color.secondary)
            }
        }
        .padding(12)
        .frame(width: 340, alignment: .topLeading)
        .fixedSize(horizontal: false, vertical: true)
        .onAppear {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
                inputFocused = true
            }
        }
    }
}

// MARK: - Keyable Floating HUD Panel

private final class InspectorPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    override func cancelOperation(_ sender: Any?) {
        close()
    }
}

// MARK: - Global OS-Wide Inspector (CGEventTap + AX + Crop + HUD)

@MainActor
final class GlobalInspector: NSObject, NSWindowDelegate {
    static let shared = GlobalInspector()

    var isEnabled: Bool = true {
        didSet {
            if isEnabled { start() } else { stop() }
        }
    }

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var retryTimer: Timer?
    private var hudPanel: InspectorPanel?
    private var hudModel: InspectorHUDModel?
    private var highlightWindow: ElementHighlightWindow?
    private var escMonitor: Any?

    func start() {
        guard isEnabled else { return }
        if eventTap != nil { return }
        if installEventTap() {
            retryTimer?.invalidate()
            retryTimer = nil
        } else if retryTimer == nil {
            // Accessibility might be granted slightly after launch; retry every 2s until tap installs.
            retryTimer = Timer.scheduledTimer(withTimeInterval: 2.0, repeats: true) { [weak self] _ in
                Task { @MainActor in
                    guard let self = self, self.isEnabled, self.eventTap == nil else { return }
                    if self.installEventTap() {
                        self.retryTimer?.invalidate()
                        self.retryTimer = nil
                    }
                }
            }
        }
    }

    func stop() {
        retryTimer?.invalidate()
        retryTimer = nil
        if let src = runLoopSource {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), src, .commonModes)
            runLoopSource = nil
        }
        if let tap = eventTap {
            CGEvent.tapEnable(tap: tap, enable: false)
            eventTap = nil
        }
        dismissHUD()
    }

    private func installEventTap() -> Bool {
        let mask: CGEventMask = (1 << CGEventType.leftMouseDown.rawValue)
        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        guard let tap = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: { proxy, type, event, refcon -> Unmanaged<CGEvent>? in
                guard let refcon = refcon else { return Unmanaged.passUnretained(event) }
                let inspector = Unmanaged<GlobalInspector>.fromOpaque(refcon).takeUnretainedValue()
                return inspector.handleTapEvent(proxy: proxy, type: type, event: event)
            },
            userInfo: selfPtr
        ) else {
            return false
        }

        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
        self.eventTap = tap
        self.runLoopSource = source
        return true
    }

    nonisolated private func handleTapEvent(
        proxy: CGEventTapProxy,
        type: CGEventType,
        event: CGEvent
    ) -> Unmanaged<CGEvent>? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            Task { @MainActor in
                if let tap = self.eventTap {
                    CGEvent.tapEnable(tap: tap, enable: true)
                }
            }
            return Unmanaged.passUnretained(event)
        }
        guard type == .leftMouseDown else {
            return Unmanaged.passUnretained(event)
        }

        let flags = event.flags
        let hasOpt = flags.contains(.maskAlternate)
        let hasShift = flags.contains(.maskShift)
        let hasCmdOrCtrl = flags.contains(.maskCommand) || flags.contains(.maskControl)

        guard hasOpt && hasShift && !hasCmdOrCtrl else {
            return Unmanaged.passUnretained(event)
        }

        let loc = event.location // Quartz coordinates (top-left origin)

        // Check if click is inside our own HUD panel (always allow interacting with HUD)
        let isInsideOwnHUD = MainActor.assumeIsolated { () -> Bool in
            guard let panel = self.hudPanel, panel.isVisible else { return false }
            let cocoaPt = Self.quartzPointToCocoa(loc)
            return panel.frame.contains(cocoaPt)
        }
        if isInsideOwnHUD {
            return Unmanaged.passUnretained(event)
        }

        // Swallow the click so we don't trigger buttons in Slack/Finder/etc., and inspect!
        Task { @MainActor in
            self.inspectAt(quartzPoint: loc)
        }
        return nil
    }

    // MARK: - Inspect & Capture

    func inspectAt(quartzPoint pt: CGPoint) {
        dismissHUD()

        let elem = readAXElement(at: pt)
        let model = InspectorHUDModel(element: elem)
        self.hudModel = model

        // Start clean crop capture BEFORE ordering highlight/HUD on screen
        let cropRect = computeCropRect(elementFrame: elem.frameQuartz, clickPoint: pt)
        let elementFrameQuartz = elem.frameQuartz
        captureCropAsync(rect: cropRect) { [weak self, weak model] path, image, base64 in
            Task { @MainActor in
                guard let self = self, let model = model, self.hudModel === model else { return }
                model.element.screenshotPath = path
                model.element.screenshotImage = image
                model.element.screenshotBase64 = base64
                self.resizeHUDToFit(nearQuartzPoint: pt, avoidingQuartzRect: elementFrameQuartz)
            }
        }

        // Show subtle highlight ring around the inspected element (below HUD panel)
        if let frame = elementFrameQuartz, frame.width >= 4, frame.height >= 4 {
            let hl = ElementHighlightWindow(quartzRect: frame)
            hl.orderFrontRegardless()
            self.highlightWindow = hl
        }

        // Open floating HUD positioned cleanly outside the highlighted element
        showHUD(model: model, nearQuartzPoint: pt, avoidingQuartzRect: elementFrameQuartz)
    }

    private func readAXElement(at pt: CGPoint) -> OSInspectedElement {
        let sysWide = AXUIElementCreateSystemWide()
        var axElem: AXUIElement?
        let err = AXUIElementCopyElementAtPosition(sysWide, Float(pt.x), Float(pt.y), &axElem)

        var pid: pid_t = 0
        var role = ""
        var subrole = ""
        var title = ""
        var desc = ""
        var value = ""
        var identifier = ""
        var windowTitle = ""
        var frame: CGRect?
        var ancestors: [String] = []

        if err == .success, let el = axElem {
            AXUIElementGetPid(el, &pid)
            role = axString(el, kAXRoleAttribute)
            subrole = axString(el, kAXSubroleAttribute)
            title = axString(el, kAXTitleAttribute)
            desc = axString(el, kAXDescriptionAttribute)
            value = String(axString(el, kAXValueAttribute).prefix(400))
            identifier = axString(el, kAXIdentifierAttribute)
            frame = axFrame(el)

            // Walk up parents for window title + lightweight breadcrumb
            var cur: AXUIElement = el
            for _ in 0..<6 {
                var parentRef: CFTypeRef?
                guard AXUIElementCopyAttributeValue(cur, kAXParentAttribute as CFString, &parentRef) == .success,
                      let p = parentRef, CFGetTypeID(p) == AXUIElementGetTypeID() else { break }
                let parent = p as! AXUIElement
                let pRole = axString(parent, kAXRoleAttribute)
                let pTitle = axString(parent, kAXTitleAttribute)
                if pRole == "AXWindow" && windowTitle.isEmpty {
                    windowTitle = pTitle
                }
                if !pRole.isEmpty {
                    ancestors.append(pTitle.isEmpty ? pRole : "\(pRole):\(String(pTitle.prefix(40)))")
                }
                cur = parent
            }
        }

        let runningApp = pid > 0 ? NSRunningApplication(processIdentifier: pid) : NSWorkspace.shared.frontmostApplication
        let appName = runningApp?.localizedName ?? "Screen"
        let bundleId = runningApp?.bundleIdentifier ?? ""
        let appIcon = runningApp?.icon

        return OSInspectedElement(
            clickPointQuartz: pt,
            appName: appName,
            bundleId: bundleId,
            pid: pid,
            appIcon: appIcon,
            windowTitle: windowTitle,
            role: role,
            subrole: subrole,
            title: title,
            axDescription: desc,
            value: value,
            identifier: identifier,
            frameQuartz: frame,
            ancestors: ancestors,
            screenshotPath: nil,
            screenshotImage: nil,
            screenshotBase64: nil
        )
    }

    private func axString(_ el: AXUIElement, _ attr: String) -> String {
        var ref: CFTypeRef?
        guard AXUIElementCopyAttributeValue(el, attr as CFString, &ref) == .success, let val = ref else {
            return ""
        }
        if let s = val as? String { return s }
        if let n = val as? NSNumber { return n.stringValue }
        return ""
    }

    private func axFrame(_ el: AXUIElement) -> CGRect? {
        var posRef: CFTypeRef?
        var sizeRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(el, kAXPositionAttribute as CFString, &posRef) == .success,
              AXUIElementCopyAttributeValue(el, kAXSizeAttribute as CFString, &sizeRef) == .success,
              let pVal = posRef, let sVal = sizeRef,
              CFGetTypeID(pVal) == AXValueGetTypeID(),
              CFGetTypeID(sVal) == AXValueGetTypeID() else { return nil }
        var pos = CGPoint.zero
        var size = CGSize.zero
        AXValueGetValue(pVal as! AXValue, .cgPoint, &pos)
        AXValueGetValue(sVal as! AXValue, .cgSize, &size)
        guard size.width > 0, size.height > 0 else { return nil }
        return CGRect(origin: pos, size: size)
    }

    private func computeCropRect(elementFrame: CGRect?, clickPoint: CGPoint) -> CGRect {
        let pad: CGFloat = 44
        if let f = elementFrame, f.width >= 8, f.height >= 8, f.width <= 1200, f.height <= 900 {
            let x = max(0, f.origin.x - pad)
            let y = max(0, f.origin.y - pad)
            let w = min(960, f.width + pad * 2)
            let h = min(720, f.height + pad * 2)
            return CGRect(x: x, y: y, width: w, height: h)
        }
        let w: CGFloat = 440
        let h: CGFloat = 280
        return CGRect(x: max(0, clickPoint.x - w / 2), y: max(0, clickPoint.y - h / 2), width: w, height: h)
    }

    nonisolated private func captureCropAsync(
        rect: CGRect,
        completion: @escaping @Sendable (String?, NSImage?, String?) -> Void
    ) {
        DispatchQueue.global(qos: .userInitiated).async {
            let fm = FileManager.default
            let dir = fm.homeDirectoryForCurrentUser
                .appendingPathComponent(".local/state/world/captures/screens", isDirectory: true)
            try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
            let ts = Int(Date().timeIntervalSince1970 * 1000)
            let outURL = dir.appendingPathComponent("inspect-\(ts).png")

            let rx = Int(rect.origin.x.rounded())
            let ry = Int(rect.origin.y.rounded())
            let rw = max(32, Int(rect.size.width.rounded()))
            let rh = max(32, Int(rect.size.height.rounded()))

            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
            proc.arguments = ["-x", "-t", "png", "-R", "\(rx),\(ry),\(rw),\(rh)", outURL.path]
            do {
                try proc.run()
                proc.waitUntilExit()
            } catch {
                completion(nil, nil, nil)
                return
            }

            guard proc.terminationStatus == 0,
                  let data = try? Data(contentsOf: outURL),
                  let image = NSImage(data: data) else {
                completion(nil, nil, nil)
                return
            }
            // Only embed base64 if reasonably sized (< 450KB), otherwise path is always included
            let b64 = data.count <= 450_000 ? "data:image/png;base64," + data.base64EncodedString() : nil
            completion(outURL.path, image, b64)
        }
    }

    // MARK: - HUD Window Presentation

    private var hudHosting: NSHostingView<InspectorHUDView>?

    private func showHUD(
        model: InspectorHUDModel,
        nearQuartzPoint pt: CGPoint,
        avoidingQuartzRect elementQuartz: CGRect?
    ) {
        let contentView = InspectorHUDView(
            model: model,
            onSend: { [weak self] prompt in
                self?.submitInspectAsk(prompt: prompt)
            },
            onDismiss: { [weak self] in
                self?.dismissHUD()
            }
        )

        let hosting = NSHostingView(rootView: contentView)
        hosting.layoutSubtreeIfNeeded()
        let fit = hosting.fittingSize
        let panelSize = NSSize(width: 340, height: max(108, ceil(fit.height)))

        let visual = NSVisualEffectView(frame: NSRect(origin: .zero, size: panelSize))
        visual.material = .popover
        visual.blendingMode = .behindWindow
        visual.state = .active
        visual.wantsLayer = true
        visual.layer?.cornerRadius = 12
        visual.layer?.masksToBounds = true
        visual.layer?.borderWidth = 0.75
        visual.layer?.borderColor = NSColor.separatorColor.withAlphaComponent(0.45).cgColor

        hosting.translatesAutoresizingMaskIntoConstraints = false
        visual.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: visual.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: visual.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: visual.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: visual.bottomAnchor),
        ])

        let cocoaPt = Self.quartzPointToCocoa(pt)
        let avoidCocoa = elementQuartz.map { ElementHighlightWindow.quartzToCocoa($0).insetBy(dx: -4, dy: -4) }
        let origin = clampedOrigin(near: cocoaPt, avoiding: avoidCocoa, panelSize: panelSize)

        let panel = InspectorPanel(
            contentRect: NSRect(origin: origin, size: panelSize),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        // Strictly above ElementHighlightWindow (.floating)
        panel.level = .popUpMenu
        panel.isMovableByWindowBackground = true
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.contentView = visual
        panel.delegate = self

        self.hudHosting = hosting
        self.hudPanel = panel
        panel.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        escMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] ev in
            if ev.keyCode == 53 { // Escape
                self?.dismissHUD()
                return nil
            }
            return ev
        }
    }

    private func resizeHUDToFit(nearQuartzPoint pt: CGPoint, avoidingQuartzRect elementQuartz: CGRect?) {
        guard let panel = hudPanel, let hosting = hudHosting else { return }
        hosting.layoutSubtreeIfNeeded()
        let newHeight = max(108, ceil(hosting.fittingSize.height))
        let newSize = NSSize(width: 340, height: newHeight)
        let cocoaPt = Self.quartzPointToCocoa(pt)
        let avoidCocoa = elementQuartz.map { ElementHighlightWindow.quartzToCocoa($0).insetBy(dx: -4, dy: -4) }
        let newOrigin = clampedOrigin(near: cocoaPt, avoiding: avoidCocoa, panelSize: newSize)
        panel.setFrame(NSRect(origin: newOrigin, size: newSize), display: true, animate: false)
    }

    func dismissHUD() {
        if let mon = escMonitor {
            NSEvent.removeMonitor(mon)
            escMonitor = nil
        }
        hudPanel?.orderOut(nil)
        hudPanel = nil
        hudHosting = nil
        hudModel = nil
        highlightWindow?.orderOut(nil)
        highlightWindow = nil
    }

    func windowDidResignKey(_ notification: Notification) {
        // Keep HUD open briefly if user is just clicking? Dismiss cleanly on resign so it feels like Spotlight.
        if (notification.object as? NSWindow) === hudPanel {
            dismissHUD()
        }
    }

    private func clampedOrigin(near pt: NSPoint, avoiding elementRect: NSRect?, panelSize: NSSize) -> NSPoint {
        let screen = NSScreen.screens.first(where: { $0.frame.contains(pt) }) ?? NSScreen.main
        let vf = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let pad: CGFloat = 12
        let gap: CGFloat = 12

        // Prefer placing cleanly below (or above / beside) the highlighted element so it never overlaps it
        if let el = elementRect, el.height < vf.height * 0.72 {
            let centeredX = max(vf.minX + pad, min(pt.x - panelSize.width / 2, vf.maxX - panelSize.width - pad))
            let belowY = el.minY - panelSize.height - gap
            if belowY >= vf.minY + pad {
                return NSPoint(x: centeredX, y: belowY)
            }
            let aboveY = el.maxY + gap
            if aboveY + panelSize.height <= vf.maxY - pad {
                return NSPoint(x: centeredX, y: aboveY)
            }
            // Try right or left of element if vertically tight
            let rightX = el.maxX + gap
            let midY = max(vf.minY + pad, min(pt.y - panelSize.height / 2, vf.maxY - panelSize.height - pad))
            if rightX + panelSize.width <= vf.maxX - pad {
                return NSPoint(x: rightX, y: midY)
            }
            let leftX = el.minX - panelSize.width - gap
            if leftX >= vf.minX + pad {
                return NSPoint(x: leftX, y: midY)
            }
        }

        // Fallback for full-window elements: offset cleanly from cursor
        var x = pt.x + 18
        var y = pt.y - panelSize.height - 14
        if x + panelSize.width > vf.maxX - pad {
            x = pt.x - panelSize.width - 18
        }
        if y < vf.minY + pad {
            y = pt.y + 18
        }
        x = max(vf.minX + pad, min(x, vf.maxX - panelSize.width - pad))
        y = max(vf.minY + pad, min(y, vf.maxY - panelSize.height - pad))
        return NSPoint(x: x, y: y)
    }

    private static func quartzPointToCocoa(_ pt: CGPoint) -> NSPoint {
        let primaryHeight = NSScreen.screens.first?.frame.height ?? 1080
        return NSPoint(x: pt.x, y: primaryHeight - pt.y)
    }

    // MARK: - Dispatch POST /ask to World Daemon

    private func submitInspectAsk(prompt: String) {
        guard let model = hudModel else { return }
        model.isSending = true
        model.status = "Sending to World…"

        let el = model.element
        var elDict: [String: Any] = [
            "role": el.role,
            "subrole": el.subrole,
            "title": el.title,
            "description": el.axDescription,
            "value": el.value,
            "identifier": el.identifier,
            "ancestors": el.ancestors,
        ]
        if let f = el.frameQuartz {
            elDict["frame"] = [
                "x": Int(f.origin.x.rounded()),
                "y": Int(f.origin.y.rounded()),
                "w": Int(f.size.width.rounded()),
                "h": Int(f.size.height.rounded()),
            ]
        }

        var ctx: [String: Any] = [
            "kind": "os_inspect_element",
            "point": ["x": Int(el.clickPointQuartz.x.rounded()), "y": Int(el.clickPointQuartz.y.rounded())],
            "target_app": [
                "name": el.appName,
                "bundle_id": el.bundleId,
                "pid": Int(el.pid),
            ],
            "window_title": el.windowTitle,
            "element": elDict,
        ]
        if let path = el.screenshotPath {
            ctx["screenshot_path"] = path
        }
        if let b64 = el.screenshotBase64 {
            ctx["screenshot_data_url"] = b64
        }

        let payload: [String: Any] = [
            "app": "os-inspector",
            "prompt": prompt,
            "context": ctx,
        ]

        guard let url = URL(string: "http://127.0.0.1:47832/ask"),
              let body = try? JSONSerialization.data(withJSONObject: payload) else {
            model.isSending = false
            model.status = "Failed to encode payload"
            return
        }

        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = body
        req.timeoutInterval = 6.0

        Task { @MainActor [weak self, weak model] in
            do {
                let (_, resp) = try await URLSession.shared.data(for: req)
                guard let model = model else { return }
                model.isSending = false
                let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                if (200..<300).contains(code) {
                    model.didSend = true
                    model.status = "Sent to agent"
                    try? await Task.sleep(nanoseconds: 650_000_000)
                    self?.dismissHUD()
                } else {
                    model.status = "Daemon returned HTTP \(code)"
                }
            } catch {
                guard let model = model else { return }
                model.isSending = false
                model.status = "Error: \(error.localizedDescription)"
            }
        }
    }
}
