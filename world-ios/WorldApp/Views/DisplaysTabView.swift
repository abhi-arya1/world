import SwiftUI
import UIKit

struct DisplaysTabView: View {
    @EnvironmentObject private var state: AppState
    @Binding var showServersSheet: Bool

    var body: some View {
        NavigationStack {
            Group {
                if state.displays.isEmpty {
                    ContentUnavailableView {
                        Label(
                            state.isOffline ? "Computer Offline" : "No Live Displays",
                            systemImage: state.isOffline ? "wifi.slash" : "rectangle.on.rectangle"
                        )
                    } description: {
                        Text(
                            state.isOffline
                                ? "Reconnect your computer or check Tailscale."
                                : "When an agent opens a display on this computer, you can watch it live and take over here."
                        )
                    } actions: {
                        Button("Refresh") {
                            Task { await state.refreshAll() }
                        }
                        .buttonStyle(.bordered)
                    }
                } else {
                    List(state.displays) { display in
                        NavigationLink {
                            DisplayDetailView(display: display)
                                .environmentObject(state)
                        } label: {
                            HStack(spacing: 12) {
                                RoundedRectangle(cornerRadius: 8)
                                    .fill(Color.secondary.opacity(0.14))
                                    .frame(width: 44, height: 32)
                                    .overlay {
                                        Image(systemName: display.isHumanTakeover ? "hand.raised.fill" : "sparkles")
                                            .font(.caption.weight(.semibold))
                                            .foregroundStyle(display.isHumanTakeover ? Color.orange : Color.accentColor)
                                    }

                                VStack(alignment: .leading, spacing: 2) {
                                    Text(display.name)
                                        .font(.body.weight(.medium))
                                    Text("\(display.width) × \(display.height) · \(display.isHumanTakeover ? "You are in control" : "Agent active")")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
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
                    }
                }
            }
        }
    }
}

struct DisplayDetailView: View {
    @EnvironmentObject private var state: AppState
    @State var display: DisplayInfo

    @State private var frameImage: UIImage?
    @State private var typeText: String = ""
    @State private var isBusy: Bool = false
    @State private var errorMessage: String?

    var body: some View {
        VStack(spacing: 14) {
            frameCanvas
                .padding(.horizontal, 12)

            controlBar
                .padding(.horizontal, 16)

            if display.isHumanTakeover {
                inputBar
                    .padding(.horizontal, 16)
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .padding(.horizontal, 16)
            }

            Spacer(minLength: 8)
        }
        .padding(.top, 12)
        .navigationTitle(display.name)
        .navigationBarTitleDisplayMode(.inline)
        .task {
            while !Task.isCancelled {
                await pollFrame()
                try? await Task.sleep(for: .milliseconds(display.isHumanTakeover ? 450 : 900))
            }
        }
    }

    private var frameCanvas: some View {
        GeometryReader { geo in
            ZStack {
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .fill(Color.black.opacity(0.92))

                if let frameImage {
                    Image(uiImage: frameImage)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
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
                        .tint(.white)
                }
            }
        }
        .aspectRatio(CGFloat(max(display.width, 1)) / CGFloat(max(display.height, 1)), contentMode: .fit)
        .overlay(alignment: .topLeading) {
            Text(display.isHumanTakeover ? "Your turn" : "Agent active")
                .font(.caption2.weight(.semibold))
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .foregroundStyle(.white)
                .background((display.isHumanTakeover ? Color.orange : Color.black.opacity(0.65)), in: Capsule())
                .padding(10)
        }
    }

    private var controlBar: some View {
        HStack(spacing: 10) {
            if display.isHumanTakeover {
                Button {
                    Task { await toggleControl(takeover: false) }
                } label: {
                    Label("Hand Back", systemImage: "arrow.uturn.backward")
                        .font(.subheadline.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                }
                .buttonStyle(.borderedProminent)
                .tint(.green)
                .disabled(isBusy)
            } else {
                Button {
                    Task { await toggleControl(takeover: true) }
                } label: {
                    Label("Take Over", systemImage: "hand.raised.fill")
                        .font(.subheadline.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                }
                .buttonStyle(.borderedProminent)
                .disabled(isBusy)
            }
        }
    }

    private var inputBar: some View {
        HStack(spacing: 8) {
            TextField("Type into display…", text: $typeText)
                .textFieldStyle(.roundedBorder)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.send)
                .onSubmit {
                    Task { await sendTypedText() }
                }

            Button("Send") {
                Task { await sendTypedText() }
            }
            .buttonStyle(.bordered)
            .disabled(typeText.isEmpty)

            Button {
                Task { await sendKey("Return") }
            } label: {
                Image(systemName: "return")
            }
            .buttonStyle(.bordered)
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
