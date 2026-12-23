import SwiftUI
import UIKit

struct DisplaysTabView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showPairSheet: Bool

    var body: some View {
        NavigationStack {
            ZStack {
                p.bgDeep.ignoresSafeArea()

                if state.displays.isEmpty {
                    ScrollView {
                        VStack(spacing: 16) {
                            Spacer(minLength: 48)
                            WorldEmptyCard(
                                icon: state.isOffline ? "wifi.slash" : "rectangle.on.rectangle",
                                title: state.isOffline ? "Computer Offline" : "No Live Displays",
                                message: state.isOffline
                                    ? "Reconnect your computer or check Tailscale."
                                    : "When an agent opens a display on this computer, you can watch it live and take over here.",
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
                        LazyVStack(spacing: 14) {
                            ForEach(state.displays) { display in
                                NavigationLink {
                                    DisplayDetailView(display: display)
                                        .environmentObject(state)
                                } label: {
                                    DisplayPreviewCard(display: display)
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
            .navigationTitle("Displays")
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
}

/// Off-MainActor image decoding so JPEG/PNG decompression never stalls UI rendering.
private enum DisplayImageDecoder {
    nonisolated static func decode(_ data: Data) -> UIImage? {
        UIImage(data: data)
    }

    static func decodeOffMain(_ data: Data) async -> UIImage? {
        await Task.detached(priority: .userInitiated) {
            decode(data)
        }.value
    }
}

/// Live-preview card in the Displays tab — shows the actual screen thumbnail instead of a generic icon.
struct DisplayPreviewCard: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Environment(\.scenePhase) private var scenePhase
    let display: DisplayInfo

    @State private var thumbnail: UIImage?

    var body: some View {
        let human = display.isHumanTakeover
        VStack(spacing: 0) {
            // Live 16:10 frame preview
            ZStack(alignment: .topLeading) {
                Rectangle()
                    .fill(p.bgDeep)

                if let thumbnail {
                    Image(uiImage: thumbnail)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .clipped()
                } else {
                    VStack(spacing: 6) {
                        Image(systemName: "display")
                            .font(.system(size: 20, weight: .regular))
                            .foregroundStyle(p.inkTertiary)
                        Text("Loading preview…")
                            .font(.system(size: 11.5))
                            .foregroundStyle(p.inkTertiary)
                    }
                }

                // Subtle floating status pill in top-left of preview
                HStack(spacing: 5) {
                    WorldStatusDot(color: human ? p.pending : p.live, size: 6)
                    Text(human ? "You have control" : "Live")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Color.white.opacity(0.95))
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(Color.black.opacity(0.58), in: Capsule())
                .overlay {
                    Capsule().strokeBorder(Color.white.opacity(0.14), lineWidth: 0.5)
                }
                .padding(10)
            }
            .aspectRatio(16.0 / 10.0, contentMode: .fit)
            .clipped()

            Rectangle()
                .fill(p.hairline)
                .frame(height: 0.5)

            // Compact footer
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(display.name)
                        .font(.system(size: 15, weight: .semibold))
                        .tracking(-0.15)
                        .foregroundStyle(p.ink)
                        .lineLimit(1)
                    Text("\(display.width) × \(display.height) · \(human ? "Tap to interact" : "Agent in control")")
                        .font(.system(size: 12))
                        .foregroundStyle(human ? p.pending : p.inkSecondary)
                        .lineLimit(1)
                }

                Spacer(minLength: 4)

                Image(systemName: "chevron.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.inkTertiary)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 11)
        }
        .clipShape(RoundedRectangle(cornerRadius: WorldRadius.frame, style: .continuous))
        .worldSurface(
            p,
            radius: WorldRadius.frame,
            border: human ? p.pending : nil,
            borderWidth: human ? 1.25 : 0.75
        )
        .task(id: "\(display.id)-\(scenePhase == .active)") {
            guard scenePhase == .active else { return }
            while !Task.isCancelled && scenePhase == .active {
                if let client = state.activeClient,
                   let data = try? await client.fetchDisplayFrame(displayID: display.id),
                   let img = await DisplayImageDecoder.decodeOffMain(data) {
                    thumbnail = img
                }
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }
}

/// Focused, zero-dead-space display screen view.
/// Hides the bottom tab bar so the live canvas + docked controls fill the viewport cleanly.
struct DisplayDetailView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Environment(\.scenePhase) private var scenePhase
    @State var display: DisplayInfo

    @State private var frameImage: UIImage?
    @State private var typeText: String = ""
    @State private var isBusy: Bool = false
    @State private var errorMessage: String?
    @State private var zoomScale: CGFloat = 1.0
    @State private var lastZoomScale: CGFloat = 1.0

    var body: some View {
        ZStack {
            p.bgDeep.ignoresSafeArea()

            VStack(spacing: 0) {
                // Slim status strip
                statusStrip
                    .padding(.horizontal, 16)
                    .padding(.top, 6)
                    .padding(.bottom, 10)

                // Edge-to-edge centered live display stage (fills all available vertical space)
                GeometryReader { outer in
                    ZStack {
                        frameCanvas
                            .scaleEffect(zoomScale)
                            .gesture(
                                MagnificationGesture()
                                    .onChanged { value in
                                        zoomScale = min(max(lastZoomScale * value, 1.0), 3.0)
                                    }
                                    .onEnded { _ in
                                        if zoomScale < 1.08 { zoomScale = 1.0 }
                                        lastZoomScale = zoomScale
                                    }
                            )
                            .onTapGesture(count: 2) {
                                withAnimation(.spring(response: 0.25, dampingFraction: 0.85)) {
                                    zoomScale = zoomScale > 1.05 ? 1.0 : 2.0
                                    lastZoomScale = zoomScale
                                }
                            }
                    }
                    .frame(width: outer.size.width, height: outer.size.height)
                }
                .padding(.horizontal, 10)

                if let errorMessage {
                    HStack(spacing: 8) {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .font(.system(size: 12))
                            .foregroundStyle(p.danger)
                        Text(errorMessage)
                            .font(.system(size: 12))
                            .foregroundStyle(p.danger)
                            .lineLimit(2)
                        Spacer()
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .background(p.danger.opacity(0.12), in: RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous))
                    .padding(.horizontal, 14)
                    .padding(.top, 8)
                }

                // Bottom docked control deck (no dead space below)
                bottomDeck
                    .padding(.horizontal, 14)
                    .padding(.top, 10)
                    .padding(.bottom, 14)
            }
        }
        .navigationTitle(display.name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.hidden, for: .tabBar)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    Task { await toggleControl(takeover: !display.isHumanTakeover) }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: display.isHumanTakeover ? "arrow.uturn.backward" : "hand.raised.fill")
                            .font(.system(size: 11.5, weight: .semibold))
                        Text(display.isHumanTakeover ? "Hand Back" : "Take Over")
                            .font(.system(size: 13, weight: .semibold))
                    }
                    .foregroundStyle(display.isHumanTakeover ? p.pending : p.ink)
                }
                .disabled(isBusy)
            }
        }
        .task(id: "\(display.id)-\(scenePhase == .active)") {
            guard scenePhase == .active else { return }
            var consecutiveErrors = 0
            while !Task.isCancelled && scenePhase == .active {
                let ok = await pollFrame()
                let delayMs: Int
                if ok {
                    consecutiveErrors = 0
                    delayMs = display.isHumanTakeover ? 200 : 450
                } else {
                    consecutiveErrors = min(consecutiveErrors + 1, 4)
                    delayMs = min(500 << (consecutiveErrors - 1), 4000)
                }
                try? await Task.sleep(for: .milliseconds(delayMs))
            }
        }
    }

    private var statusStrip: some View {
        let human = display.isHumanTakeover
        return HStack(spacing: 8) {
            WorldStatusDot(color: human ? p.pending : p.live, size: 7)
            Text(human ? "You have control · Tap screen to click" : "Agent in control · Live view")
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(human ? p.pending : p.inkSecondary)
                .lineLimit(1)
            Spacer(minLength: 6)
            Text("\(display.width)×\(display.height)")
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(p.inkTertiary)
        }
    }

    private var frameCanvas: some View {
        GeometryReader { geo in
            ZStack {
                RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)
                    .fill(p.canvas)

                if let frameImage {
                    Image(uiImage: frameImage)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous))
                        .contentShape(Rectangle())
                        .gesture(
                            SpatialTapGesture()
                                .onEnded { value in
                                    guard display.isHumanTakeover else { return }
                                    let mapped = mapTap(value.location, in: geo.size)
                                    Task { await sendClick(x: mapped.x, y: mapped.y) }
                                }
                        )
                } else {
                    ProgressView()
                        .tint(p.inkSecondary)
                }
            }
        }
        .aspectRatio(CGFloat(max(display.width, 1)) / CGFloat(max(display.height, 1)), contentMode: .fit)
        .overlay {
            RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)
                .strokeBorder(
                    display.isHumanTakeover ? p.pending : p.hairlineStrong,
                    lineWidth: display.isHumanTakeover ? 1.5 : 0.75
                )
        }
        .shadow(color: Color.black.opacity(p.dark ? 0.35 : 0.08), radius: 14, x: 0, y: 6)
    }

    @ViewBuilder
    private var bottomDeck: some View {
        if display.isHumanTakeover {
            VStack(spacing: 10) {
                // Quick key & scroll bar
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 7) {
                        quickKey("Esc", key: "Escape")
                        quickKey("Tab", key: "Tab")
                        quickKey("⌫", key: "BackSpace")
                        quickKey("↑", icon: "arrow.up") { await sendScroll(dy: 280) }
                        quickKey("↓", icon: "arrow.down") { await sendScroll(dy: -280) }
                        if zoomScale > 1.05 {
                            Button {
                                withAnimation(.spring(response: 0.25, dampingFraction: 0.85)) {
                                    zoomScale = 1.0
                                    lastZoomScale = 1.0
                                }
                            } label: {
                                Text("Reset Zoom")
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundStyle(p.ink)
                                    .padding(.horizontal, 10)
                                    .frame(height: 30)
                                    .worldSurface(p, radius: WorldRadius.control)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }

                // Type + send bar
                HStack(spacing: 8) {
                    TextField("Type into display…", text: $typeText)
                        .font(.system(size: 14))
                        .foregroundStyle(p.ink)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .submitLabel(.send)
                        .onSubmit {
                            Task { await sendTypedText() }
                        }
                        .padding(.horizontal, 12)
                        .frame(minHeight: 40)
                        .worldSurface(p, radius: WorldRadius.control)

                    Button {
                        Task { await sendKey("Return") }
                    } label: {
                        Image(systemName: "return")
                            .font(.system(size: 13, weight: .medium))
                    }
                    .buttonStyle(WorldQuietButtonStyle(p, compact: true))

                    Button {
                        Task { await sendTypedText() }
                    } label: {
                        Image(systemName: "arrow.up")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(typeText.isEmpty ? p.inkTertiary : Color.white)
                            .frame(width: 36, height: 36)
                            .background(typeText.isEmpty ? p.surface : p.accent, in: Circle())
                            .overlay {
                                if typeText.isEmpty {
                                    Circle().strokeBorder(p.hairlineStrong, lineWidth: 0.75)
                                }
                            }
                    }
                    .buttonStyle(.plain)
                    .disabled(typeText.isEmpty)
                }
            }
        } else {
            HStack(spacing: 10) {
                Text("Pinch or double-tap to zoom")
                    .font(.system(size: 12.5))
                    .foregroundStyle(p.inkTertiary)
                Spacer()
                Button {
                    Task { await toggleControl(takeover: true) }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "hand.raised.fill")
                            .font(.system(size: 12, weight: .semibold))
                        Text("Take Over")
                    }
                }
                .buttonStyle(WorldPrimaryButtonStyle(p, compact: true))
                .disabled(isBusy)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .worldSurface(p, radius: WorldRadius.card)
        }
    }

    private func quickKey(_ label: String, key: String) -> some View {
        Button {
            Task { await sendKey(key) }
        } label: {
            Text(label)
                .font(.system(size: 12, weight: .medium, design: .monospaced))
                .foregroundStyle(p.inkSecondary)
                .padding(.horizontal, 11)
                .frame(height: 30)
                .worldSurface(p, radius: WorldRadius.control)
        }
        .buttonStyle(.plain)
    }

    private func quickKey(_ label: String, icon: String, action: @escaping () async -> Void) -> some View {
        Button {
            Task { await action() }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: icon)
                    .font(.system(size: 11, weight: .semibold))
                Text("Scroll")
                    .font(.system(size: 12, weight: .medium))
            }
            .foregroundStyle(p.inkSecondary)
            .padding(.horizontal, 10)
            .frame(height: 30)
            .worldSurface(p, radius: WorldRadius.control)
        }
        .buttonStyle(.plain)
    }

    private func mapTap(_ point: CGPoint, in container: CGSize) -> (x: Int, y: Int) {
        let w = max(container.width, 1)
        let h = max(container.height, 1)
        let rx = min(max(point.x / w, 0), 1)
        let ry = min(max(point.y / h, 0), 1)
        return (Int(rx * Double(display.width)), Int(ry * Double(display.height)))
    }

    @discardableResult
    private func pollFrame() async -> Bool {
        guard let client = state.activeClient else { return false }
        do {
            let data = try await client.fetchDisplayFrame(displayID: display.id)
            if let img = await DisplayImageDecoder.decodeOffMain(data) {
                frameImage = img
                errorMessage = nil
                return true
            }
            return false
        } catch {
            if WorldAPIClient.isCancellation(error) || Task.isCancelled { return false }
            errorMessage = error.localizedDescription
            return false
        }
    }

    private func toggleControl(takeover: Bool) async {
        guard let client = state.activeClient else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            display = takeover
                ? try await client.takeoverDisplay(displayID: display.id)
                : try await client.handbackDisplay(displayID: display.id)
            errorMessage = nil
            await state.refreshAll()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func sendClick(x: Int, y: Int) async {
        guard let client = state.activeClient else { return }
        do {
            try await client.sendDisplayInput(displayID: display.id, op: "click", x: x, y: y, human: true)
            await pollFrame()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func sendTypedText() async {
        guard let client = state.activeClient, !typeText.isEmpty else { return }
        let payload = typeText
        typeText = ""
        do {
            try await client.sendDisplayInput(displayID: display.id, op: "type", text: payload, human: true)
            await pollFrame()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func sendKey(_ key: String) async {
        guard let client = state.activeClient else { return }
        do {
            try await client.sendDisplayInput(displayID: display.id, op: "key", key: key, human: true)
            await pollFrame()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func sendScroll(dy: Int) async {
        guard let client = state.activeClient else { return }
        do {
            try await client.sendDisplayInput(displayID: display.id, op: "scroll", x: display.width / 2, y: display.height / 2, dy: dy, human: true)
            await pollFrame()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
