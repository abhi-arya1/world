import SwiftUI
import UIKit

struct DisplaysTabView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showServersSheet: Bool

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
                        LazyVStack(spacing: 10) {
                            ForEach(state.displays) { display in
                                NavigationLink {
                                    DisplayDetailView(display: display)
                                        .environmentObject(state)
                                } label: {
                                    displayRow(display)
                                }
                                .buttonStyle(.plain)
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
            .navigationTitle("Displays")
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

    private func displayRow(_ display: DisplayInfo) -> some View {
        let human = display.isHumanTakeover
        return HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                    .fill(p.bgDeep)
                    .frame(width: 48, height: 34)
                    .overlay {
                        RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                            .strokeBorder(human ? p.pending : p.hairlineStrong, lineWidth: human ? 1.25 : 0.75)
                    }
                Image(systemName: human ? "hand.raised.fill" : "display")
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(human ? p.pending : p.inkSecondary)
            }

            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    WorldStatusDot(color: human ? p.pending : p.live, size: 7)
                    Text(display.name)
                        .font(.system(size: 15, weight: .semibold))
                        .tracking(-0.15)
                        .foregroundStyle(p.ink)
                        .lineLimit(1)
                }
                Text("\(display.width) × \(display.height) · \(human ? "You have control" : "Agent in control")")
                    .font(.system(size: 12.5))
                    .foregroundStyle(human ? p.pending : p.inkSecondary)
                    .lineLimit(1)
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

struct DisplayDetailView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @State var display: DisplayInfo

    @State private var frameImage: UIImage?
    @State private var typeText: String = ""
    @State private var isBusy: Bool = false
    @State private var errorMessage: String?

    var body: some View {
        ZStack {
            p.bgDeep.ignoresSafeArea()

            ScrollView {
                VStack(spacing: 14) {
                    // Desktop-matched header + stage card
                    VStack(spacing: 0) {
                        stageHeader
                            .padding(.horizontal, 14)
                            .padding(.vertical, 11)

                        Rectangle()
                            .fill(p.hairline)
                            .frame(height: 0.5)

                        frameCanvas
                            .padding(10)
                    }
                    .worldSurface(
                        p,
                        radius: WorldRadius.frame,
                        fill: p.canvas,
                        border: display.isHumanTakeover ? p.pending : nil,
                        borderWidth: display.isHumanTakeover ? 1.25 : 0.75
                    )
                    .padding(.horizontal, 14)

                    if display.isHumanTakeover {
                        inputBar
                            .padding(.horizontal, 14)
                    }

                    if let errorMessage {
                        HStack(spacing: 8) {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .font(.system(size: 12))
                                .foregroundStyle(p.danger)
                            Text(errorMessage)
                                .font(.system(size: 12.5))
                                .foregroundStyle(p.danger)
                            Spacer()
                        }
                        .padding(12)
                        .background(p.danger.opacity(0.12), in: RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous))
                        .padding(.horizontal, 14)
                    }
                }
                .padding(.top, 12)
                .padding(.bottom, 24)
            }
        }
        .navigationTitle(display.name)
        .navigationBarTitleDisplayMode(.inline)
        .task {
            while !Task.isCancelled {
                await pollFrame()
                try? await Task.sleep(for: .milliseconds(display.isHumanTakeover ? 450 : 900))
            }
        }
    }

    private var stageHeader: some View {
        let human = display.isHumanTakeover
        return HStack(spacing: 10) {
            WorldStatusDot(color: human ? p.pending : p.live, size: 8)

            VStack(alignment: .leading, spacing: 1) {
                Text(human ? "You have control" : "Agent in control")
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(human ? p.pending : p.ink)
                Text("\(display.width) × \(display.height)\(human ? " · Tap screen to click" : " · Live view")")
                    .font(.system(size: 11.5))
                    .foregroundStyle(p.inkTertiary)
            }

            Spacer(minLength: 6)

            if human {
                Button {
                    Task { await toggleControl(takeover: false) }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "arrow.uturn.backward")
                            .font(.system(size: 11.5, weight: .semibold))
                        Text("Hand Back")
                    }
                }
                .buttonStyle(WorldPrimaryButtonStyle(p, compact: true))
                .disabled(isBusy)
            } else {
                Button {
                    Task { await toggleControl(takeover: true) }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "hand.raised.fill")
                            .font(.system(size: 11.5, weight: .semibold))
                        Text("Take Over")
                    }
                }
                .buttonStyle(WorldQuietButtonStyle(p, compact: true))
                .disabled(isBusy)
            }
        }
    }

    private var frameCanvas: some View {
        GeometryReader { geo in
            ZStack {
                RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                    .fill(p.bgDeep)

                if let frameImage {
                    Image(uiImage: frameImage)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous))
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
            RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                .strokeBorder(
                    display.isHumanTakeover ? p.pending : p.hairline,
                    lineWidth: display.isHumanTakeover ? 1.5 : 0.75
                )
        }
    }

    private var inputBar: some View {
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
                .frame(minHeight: 38)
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
                    .frame(width: 34, height: 34)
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

    private func mapTap(_ point: CGPoint, in container: CGSize) -> (x: Int, y: Int) {
        let w = max(container.width, 1)
        let h = max(container.height, 1)
        let rx = min(max(point.x / w, 0), 1)
        let ry = min(max(point.y / h, 0), 1)
        return (Int(rx * Double(display.width)), Int(ry * Double(display.height)))
    }

    private func pollFrame() async {
        guard let client = state.activeClient else { return }
        do {
            let data = try await client.fetchDisplayFrame(displayID: display.id)
            if let img = UIImage(data: data) {
                frameImage = img
                errorMessage = nil
            }
        } catch {
            errorMessage = error.localizedDescription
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
}
