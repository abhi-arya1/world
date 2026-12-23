import AVFoundation
import SwiftUI

struct OnboardingPairView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showPairSheet: Bool

    var body: some View {
        NavigationStack {
            ZStack {
                p.bgDeep.ignoresSafeArea()

                VStack(spacing: 24) {
                    Spacer()

                    Image("WorldLogo")
                        .resizable()
                        .interpolation(.high)
                        .scaledToFit()
                        .frame(width: 72, height: 72)
                        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                        .shadow(color: Color.black.opacity(p.dark ? 0.45 : 0.14), radius: 14, x: 0, y: 6)

                    VStack(spacing: 8) {
                        Text("World")
                            .font(.system(size: 26, weight: .semibold))
                            .tracking(-0.4)
                            .foregroundStyle(p.ink)

                        Text("Pair with your Mac or Linux computer to watch live displays, open spaces, and pin live widgets.")
                            .font(.system(size: 14.5))
                            .foregroundStyle(p.inkSecondary)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, 12)
                    }

                    VStack(alignment: .leading, spacing: 8) {
                        Text("ON YOUR COMPUTER, RUN")
                            .worldSectionHeader(p)

                        HStack(spacing: 10) {
                            Text("$")
                                .font(.system(size: 13.5, weight: .medium, design: .monospaced))
                                .foregroundStyle(p.inkTertiary)
                            Text("world pair")
                                .font(.system(size: 14, weight: .medium, design: .monospaced))
                                .foregroundStyle(p.ink)
                            Spacer()
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 12)
                        .worldSurface(p, radius: WorldRadius.panel, fill: p.canvas)
                    }
                    .padding(16)
                    .worldSurface(p, radius: WorldRadius.frame)

                    Button {
                        showPairSheet = true
                    } label: {
                        Text("Pair a Computer")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(WorldPrimaryButtonStyle(p))

                    Spacer()
                }
                .padding(.horizontal, 24)
            }
            .toolbar(.hidden, for: .navigationBar)
        }
    }
}

/// 4th bottom tab: Appearance, Color Theme, and Paired Computers management.
struct SettingsTabView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.worldPalette) private var p
    @Binding var showPairSheet: Bool

    var body: some View {
        NavigationStack {
            ZStack {
                p.bgDeep.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 22) {
                        appearanceSection
                        colorThemeSection
                        notificationsSection
                        pairedComputersSection
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 12)
                    .padding(.bottom, 108)
                }
            }
            .navigationTitle("Settings")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        showPairSheet = true
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(p.ink)
                    }
                    .accessibilityLabel("Pair Computer")
                }
            }
        }
    }

    // MARK: - Appearance

    private var appearanceSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Appearance")
                .worldSectionHeader(p)
                .padding(.horizontal, 4)

            HStack(spacing: 4) {
                ForEach(AppearanceMode.allCases) { mode in
                    let active = state.appearance == mode
                    Button {
                        state.setAppearance(mode)
                    } label: {
                        Text(mode.label)
                            .font(.system(size: 13, weight: active ? .semibold : .medium))
                            .foregroundStyle(active ? p.ink : p.inkSecondary)
                            .frame(maxWidth: .infinity)
                            .frame(height: 32)
                            .background {
                                if active {
                                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                                        .fill(p.surface)
                                        .overlay {
                                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                                .strokeBorder(
                                                    LinearGradient(
                                                        colors: [p.rimTop, p.rimBottom],
                                                        startPoint: .top,
                                                        endPoint: .bottom
                                                    ),
                                                    lineWidth: 0.75
                                                )
                                        }
                                }
                            }
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(4)
            .background(p.canvas, in: RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: WorldRadius.panel, style: .continuous)
                    .strokeBorder(p.hairline, lineWidth: 0.75)
            }
        }
    }

    // MARK: - Color Theme

    private var colorThemeSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Color Theme")
                    .worldSectionHeader(p)
                Spacer()
                Text("Applies to app & widgets")
                    .font(.system(size: 11))
                    .foregroundStyle(p.inkTertiary)
            }
            .padding(.horizontal, 4)

            LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
                ForEach(ThemePreset.allCases) { preset in
                    themeCard(preset)
                }
            }
        }
    }

    private func themeCard(_ preset: ThemePreset) -> some View {
        let active = state.themePreset == preset
        let preview = WorldPalette.themed(dark: p.dark, preset: preset)
        let dots: [Color] = [preview.accent, preview.live, preview.pending, preview.danger, preview.inkSecondary]

        return Button {
            state.setThemePreset(preset)
        } label: {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 5) {
                    ForEach(Array(dots.enumerated()), id: \.offset) { _, color in
                        Circle()
                            .fill(color)
                            .frame(width: 7, height: 7)
                    }
                    Spacer()
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .background(preview.bgDeep, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                .overlay {
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(preview.hairline, lineWidth: 0.5)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(preset.name)
                        .font(.system(size: 13.5, weight: .semibold))
                        .foregroundStyle(p.ink)
                    Text(preset.subtitle)
                        .font(.system(size: 11))
                        .foregroundStyle(p.inkTertiary)
                        .lineLimit(1)
                }
            }
            .padding(11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .worldSurface(
                p,
                radius: WorldRadius.card,
                border: active ? p.accent : nil,
                borderWidth: active ? 1.5 : 0.75
            )
        }
        .buttonStyle(.plain)
    }

    // MARK: - Notifications (Non-Critical)

    private var notificationsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Notifications")
                .worldSectionHeader(p)
                .padding(.horizontal, 4)

            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Widget & Agent Updates")
                        .font(.system(size: 14.5, weight: .semibold))
                        .foregroundStyle(p.ink)
                    Text("Standard non-critical alerts from your paired computers")
                        .font(.system(size: 12))
                        .foregroundStyle(p.inkSecondary)
                }
                Spacer(minLength: 8)
                Toggle("", isOn: Binding(
                    get: { state.notificationsEnabled },
                    set: { state.setNotificationsEnabled($0) }
                ))
                .labelsHidden()
                .tint(p.accent)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .worldSurface(p, radius: WorldRadius.card)
        }
    }

    // MARK: - Paired Computers

    private var pairedComputersSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Paired Computers")
                    .worldSectionHeader(p)
                Spacer()
                Button {
                    showPairSheet = true
                } label: {
                    Text("Pair New")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(p.inkSecondary)
                }
            }
            .padding(.horizontal, 4)

            VStack(spacing: 0) {
                ForEach(Array(state.servers.enumerated()), id: \.element.id) { idx, server in
                    if idx > 0 {
                        Rectangle()
                            .fill(p.hairline)
                            .frame(height: 0.5)
                            .padding(.leading, 14)
                    }
                    serverRow(server)
                }
            }
            .worldSurface(p, radius: WorldRadius.card)
        }
    }

    private func serverRow(_ server: WorldServer) -> some View {
        let isActive = state.activeServer?.id == server.id
        return HStack(spacing: 10) {
            Button {
                state.selectServer(server)
            } label: {
                HStack(spacing: 10) {
                    ServerStatusDot(isOnline: state.serverIsOnline[server.id])

                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(server.name)
                                .font(.system(size: 14.5, weight: .semibold))
                                .foregroundStyle(p.ink)
                                .lineLimit(1)
                            if server.isHome {
                                Text("Home")
                                    .font(.system(size: 10, weight: .semibold))
                                    .foregroundStyle(p.accent)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(p.accentWash, in: Capsule())
                            }
                        }
                        Text(server.baseURL)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(p.inkTertiary)
                            .lineLimit(1)
                    }

                    Spacer(minLength: 4)

                    if isActive {
                        Image(systemName: "checkmark")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.ink)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            Menu {
                if !server.isHome {
                    Button {
                        state.setHomeServer(server)
                    } label: {
                        Label("Set as Home", systemImage: "house")
                    }
                }
                Button(role: .destructive) {
                    state.removeServer(server)
                } label: {
                    Label("Remove Computer", systemImage: "trash")
                }
            } label: {
                Image(systemName: "ellipsis")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(p.inkTertiary)
                    .frame(width: 28, height: 28)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
        .task {
            await state.refreshServerStatus(server)
        }
    }
}

/// Focused sheet for pairing a new Mac or Linux computer via QR or direct URL.
struct PairComputerSheet: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss

    @State private var manualName = ""
    @State private var manualURL = ""
    @State private var showQRScanner = false
    @State private var scanError: String?

    private var p: WorldPalette {
        WorldPalette.themed(dark: colorScheme == .dark, preset: state.themePreset)
    }

    var body: some View {
        NavigationStack {
            ZStack {
                p.bgDeep.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        Button {
                            showQRScanner = true
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: "qrcode.viewfinder")
                                    .font(.system(size: 15, weight: .medium))
                                Text("Scan QR from `world pair`")
                                Spacer()
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(p.inkTertiary)
                            }
                            .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(WorldQuietButtonStyle(p))

                        VStack(spacing: 10) {
                            TextField("Name (e.g. MacBook Pro)", text: $manualName)
                                .font(.system(size: 14))
                                .foregroundStyle(p.ink)
                                .textInputAutocapitalization(.words)
                                .padding(.horizontal, 12)
                                .frame(minHeight: 40)
                                .background(p.canvas, in: RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous))
                                .overlay {
                                    RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                                        .strokeBorder(p.hairline, lineWidth: 0.75)
                                }

                            TextField("Server URL (https://world-mac.tail….ts.net)", text: $manualURL)
                                .font(.system(size: 13.5, design: .monospaced))
                                .foregroundStyle(p.ink)
                                .keyboardType(.URL)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                                .padding(.horizontal, 12)
                                .frame(minHeight: 40)
                                .background(p.canvas, in: RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous))
                                .overlay {
                                    RoundedRectangle(cornerRadius: WorldRadius.control, style: .continuous)
                                        .strokeBorder(p.hairline, lineWidth: 0.75)
                                }

                            Button {
                                let trimmed = manualURL.trimmingCharacters(in: .whitespacesAndNewlines)
                                guard !trimmed.isEmpty else { return }
                                if let parsedURL = URL(string: trimmed),
                                   let pair = WorldServer.parsePairingURL(parsedURL) {
                                    state.addOrUpdateServer(name: pair.name, baseURL: pair.url)
                                } else {
                                    state.addOrUpdateServer(name: manualName, baseURL: trimmed)
                                }
                                manualName = ""
                                manualURL = ""
                                dismiss()
                            } label: {
                                Text("Add Computer")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(WorldPrimaryButtonStyle(p))
                            .disabled(manualURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                            .opacity(manualURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0.45 : 1.0)

                            if let scanError {
                                Text(scanError)
                                    .font(.system(size: 12))
                                    .foregroundStyle(p.danger)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                        .padding(14)
                        .worldSurface(p, radius: WorldRadius.card)
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 16)
                    .padding(.bottom, 32)
                }
            }
            .navigationTitle("Pair Computer")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Cancel") { dismiss() }
                        .font(.system(size: 14, weight: .medium))
                        .foregroundStyle(p.inkSecondary)
                }
            }
            .sheet(isPresented: $showQRScanner) {
                QRScannerSheet { code in
                    showQRScanner = false
                    if let url = URL(string: code), let parsed = WorldServer.parsePairingURL(url) {
                        state.addOrUpdateServer(name: parsed.name, baseURL: parsed.url)
                        dismiss()
                    } else if code.hasPrefix("http://") || code.hasPrefix("https://") {
                        state.addOrUpdateServer(name: "", baseURL: code)
                        dismiss()
                    } else {
                        scanError = "QR code is not a World pairing link."
                    }
                }
            }
        }
        .preferredColorScheme(state.preferredColorScheme)
        .environment(\.worldPalette, p)
    }
}

struct QRScannerSheet: View {
    let onCode: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            QRScannerRepresentable(onCode: onCode)
                .ignoresSafeArea()
                .navigationTitle("Scan Pairing QR")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        Button("Cancel") { dismiss() }
                    }
                }
        }
    }
}

struct QRScannerRepresentable: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeUIViewController(context: Context) -> QRScannerViewController {
        let vc = QRScannerViewController()
        vc.onCode = onCode
        return vc
    }

    func updateUIViewController(_ uiViewController: QRScannerViewController, context: Context) {}
}

final class QRScannerViewController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var onCode: ((String) -> Void)?
    private let session = AVCaptureSession()
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var handled = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black

        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device),
              session.canAddInput(input) else {
            return
        }
        session.addInput(input)

        let output = AVCaptureMetadataOutput()
        guard session.canAddOutput(output) else { return }
        session.addOutput(output)
        output.setMetadataObjectsDelegate(self, queue: .main)
        output.metadataObjectTypes = [.qr]

        let layer = AVCaptureVideoPreviewLayer(session: session)
        layer.videoGravity = .resizeAspectFill
        layer.frame = view.bounds
        view.layer.addSublayer(layer)
        self.previewLayer = layer

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            self?.session.startRunning()
        }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        if session.isRunning {
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                self?.session.stopRunning()
            }
        }
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !handled,
              let obj = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              let value = obj.stringValue else { return }
        handled = true
        session.stopRunning()
        onCode?(value)
    }
}
