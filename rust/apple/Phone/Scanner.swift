import AVFoundation
import SwiftUI
import VisionKit

struct PairingScanner: View {
    let connect: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var invalid = false
    @State private var scanningFailed = false
    @State private var delivered = false
    private var denied: Bool {
        [.restricted, .denied].contains(AVCaptureDevice.authorizationStatus(for: .video))
    }
    private func receive(_ payload: String) {
        guard !delivered else { return }
        guard Client.valid(payload) else { invalid = true; return }
        delivered = true
        dismiss()
        connect(payload)
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 18) {
                if DataScannerViewController.isSupported, DataScannerViewController.isAvailable, !scanningFailed {
                    CodeCamera(found: receive, failed: { scanningFailed = true })
                        .clipShape(RoundedRectangle(cornerRadius: 24))
                        .frame(maxHeight: 420)
                } else if denied {
                    ContentUnavailableView {
                        Label("Camera access is off", systemImage: "camera.fill")
                    } description: {
                        Text("Allow camera access in Settings, or paste your pairing code.")
                    } actions: {
                        Button("Open Settings") {
                            if let settings = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(settings) }
                        }
                    }
                } else {
                    ContentUnavailableView("Camera unavailable", systemImage: "camera",
                        description: Text("Copy the pairing code from your computer and paste it here."))
                }
                Text("In CodeRim on your computer, open Settings → iPhone → Connect iPhone. Each code expires in five minutes.")
                    .font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
                PasteButton(payloadType: String.self) { values in
                    Task { @MainActor in receive(values.first ?? "") }
                }
                .controlSize(.large).accessibilityIdentifier("pastePairingLink")
                if invalid {
                    Text("That is not a CodeRim pairing code.").font(.footnote).foregroundStyle(.red)
                        .accessibilityIdentifier("invalidPairing")
                }
                Spacer(minLength: 12)
            }
            .padding(24)
            .navigationTitle("Scan QR code").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
            }
        }
    }
}

private struct CodeCamera: UIViewControllerRepresentable {
    let found: (String) -> Void
    let failed: () -> Void

    @MainActor
    final class Delegate: NSObject, DataScannerViewControllerDelegate {
        let owner: CodeCamera
        init(_ owner: CodeCamera) { self.owner = owner }
        func dataScanner(_ dataScanner: DataScannerViewController, didAdd items: [RecognizedItem],
                         allItems: [RecognizedItem]) {
            for case .barcode(let code) in items {
                if let payload = code.payloadStringValue { owner.found(payload); break }
            }
        }
        func dataScanner(_ dataScanner: DataScannerViewController, becameUnavailableWithError error: DataScannerViewController.ScanningUnavailable) {
            owner.failed()
        }
    }

    func makeCoordinator() -> Delegate { Delegate(self) }
    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])],
                                                qualityLevel: .balanced, isHighlightingEnabled: true)
        scanner.delegate = context.coordinator
        do { try scanner.startScanning() }
        catch { Task { @MainActor in failed() } }
        return scanner
    }
    func updateUIViewController(_ controller: DataScannerViewController, context: Context) {}
    static func dismantleUIViewController(_ controller: DataScannerViewController, coordinator: Delegate) {
        controller.stopScanning()
    }
}
