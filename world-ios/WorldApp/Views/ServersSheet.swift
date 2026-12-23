import AVFoundation
import SwiftUI

struct OnboardingPairView: View {
    @EnvironmentObject private var state: AppState
    @Binding var showServersSheet: Bool

    var body: some View {
        NavigationStack {
            VStack(spacing: 24) {
                Spacer()

                Image(systemName: "globe")
                    .font(.system(size: 48, weight: .light))
                    .foregroundStyle(Color.accentColor)

                VStack(spacing: 8) {
                    Text("World")
                        .font(.title.weight(.semibold))
                    Text("Pair with your Mac or Linux computer to watch live displays, open spaces, and pin live widgets.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 28)
                }

                VStack(alignment: .leading, spacing: 6) {
                    Text("On your computer, run:")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Text("world pair")
                        .font(.system(.callout, design: .monospaced))
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
                }
                .padding(.horizontal, 28)

                Button {
                    showServersSheet = true
                } label: {
                    Text("Pair a Computer")
                        .font(.headline)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 12)
                }
                .buttonStyle(.borderedProminent)
                .padding(.horizontal, 28)

                Spacer()
            }
            .navigationTitle("Welcome")
            .navigationBarTitleDisplayMode(.inline)
        }
    }
}

struct ServersSheet: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.dismiss) private var dismiss

    @State private var manualName = ""
    @State private var manualURL = ""
    @State private var showQRScanner = false
    @State private var scanError: String?

    var body: some View {
        NavigationStack {
            List {
                if !state.servers.isEmpty {
                    Section("Paired Computers") {
                        ForEach(state.servers) { server in
                            HStack(spacing: 12) {
                                Button {
                                    state.selectServer(server)
                                    dismiss()
                                } label: {
                                    HStack {
                                        VStack(alignment: .leading, spacing: 2) {
                                            HStack(spacing: 6) {
                                                ServerStatusDot(isOnline: state.serverIsOnline[server.id])
                                                Text(server.name)
                                                    .font(.body.weight(.medium))
                                                    .foregroundStyle(.primary)
                                                if server.isHome {
                                                    Text("Home")
                                                        .font(.caption2.weight(.semibold))
                                                        .padding(.horizontal, 6)
                                                        .padding(.vertical, 2)
                                                        .background(Color.accentColor.opacity(0.14), in: Capsule())
                                                        .foregroundStyle(Color.accentColor)
                                                }
                                            }
                                            Text(server.baseURL)
                                                .font(.caption)
                                                .foregroundStyle(.secondary)
                                                .lineLimit(1)
                                        }
                                        Spacer()
                                        if state.activeServer?.id == server.id {
                                            Image(systemName: "checkmark")
                                                .font(.subheadline.weight(.semibold))
                                                .foregroundStyle(Color.accentColor)
                                        }
                                    }
                                }
                                .buttonStyle(.plain)
                            }
                            .task {
                                await state.refreshServerStatus(server)
                            }
                            .swipeActions(edge: .trailing) {
                                Button(role: .destructive) {
                                    state.removeServer(server)
                                } label: {
                                    Label("Remove", systemImage: "trash")
                                }
                                if !server.isHome {
                                    Button {
                                        state.setHomeServer(server)
                                    } label: {
                                        Label("Set Home", systemImage: "house")
                                    }
                                    .tint(.blue)
                                }
                            }
                        }
                    }
                }

                Section("Pair Directly") {
                    Button {
                        showQRScanner = true
                    } label: {
                        Label("Scan QR Code from `world pair`", systemImage: "qrcode.viewfinder")
                    }

                    TextField("Name (e.g. MacBook Pro)", text: $manualName)
                        .textInputAutocapitalization(.words)
                    TextField("Server URL (https://world-mac.tail….ts.net)", text: $manualURL)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()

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
                    .disabled(manualURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                    if let scanError {
                        Text(scanError)
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                }

                Section("Appearance") {
                    Picker("Theme", selection: Binding(
                        get: { state.appearance },
                        set: { state.setAppearance($0) }
                    )) {
                        ForEach(AppearanceMode.allCases) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                    .pickerStyle(.segmented)
                }
            }
            .navigationTitle("Computers")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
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
