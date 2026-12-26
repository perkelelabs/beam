import AVFoundation
import SwiftUI
import UIKit
import VisionKit

enum CameraAccess: Equatable {
    case ready
    case undetermined
    case unsupported
    case denied

    static func of(supported: Bool, authorization: AVAuthorizationStatus) -> CameraAccess {
        guard supported else { return .unsupported }
        switch authorization {
        case .authorized: return .ready
        case .notDetermined: return .undetermined
        default: return .denied
        }
    }

    @MainActor static var now: CameraAccess {
        of(
            supported: DataScannerViewController.isSupported,
            authorization: AVCaptureDevice.authorizationStatus(for: .video)
        )
    }

    init(_ error: DataScannerViewController.ScanningUnavailable) {
        self = error == .cameraRestricted ? .denied : .unsupported
    }

    var message: String? {
        switch self {
        case .ready, .undetermined:
            nil
        case .unsupported:
            "This device does not support QR scanning. Enter your Beam address manually instead."
        case .denied:
            "Camera access is denied. Enable it in Settings or enter your Beam address manually."
        }
    }
}

struct QRScannerView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var access = CameraAccess.now
    @State private var statusMessage: String?
    @State private var scanGeneration = 0
    @State private var pendingHost: String?

    let isPairing: Bool
    let errorMessage: String?
    let onClearError: () -> Void
    let onScan: (String) -> Void

    var body: some View {
        NavigationStack {
            Group {
                if let message = access.message {
                    ContentUnavailableView(
                        "Cannot Scan QR Code",
                        systemImage: "qrcode.viewfinder",
                        description: Text(message)
                    )
                } else {
                    ZStack(alignment: .bottom) {
                        QRScannerRepresentable(
                            access: $access,
                            isPaused: isPairing || errorMessage != nil,
                            scanGeneration: scanGeneration
                        ) { payload in
                            if let parsed = try? BeamTarget.parsePairingInput(payload) {
                                statusMessage = nil
                                pendingHost = parsed.name ?? parsed.baseURL.host ?? parsed.baseURL.absoluteString
                                UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                                onScan(payload)
                            } else {
                                statusMessage = "Not a Beam pairing QR code."
                            }
                        }
                        .ignoresSafeArea()

                        bottomOverlay
                            .padding(.horizontal, 16)
                            .padding(.bottom, 24)
                    }
                }
            }
            .navigationTitle("Scan QR Code")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
            .task {
                if access == .undetermined {
                    _ = await AVCaptureDevice.requestAccess(for: .video)
                    access = .now
                }
            }
        }
    }

    @ViewBuilder
    private var bottomOverlay: some View {
        if isPairing {
            HStack(spacing: 10) {
                ProgressView()
                Text("Connecting to \(pendingHost ?? "host")...")
                    .font(.footnote.weight(.medium))
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(.ultraThinMaterial, in: Capsule())
        } else if let errorMessage {
            VStack(spacing: 10) {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.red)
                    Text(errorMessage)
                        .font(.footnote.weight(.medium))
                        .multilineTextAlignment(.leading)
                }
                Button("Try Again") {
                    onClearError()
                    statusMessage = nil
                    pendingHost = nil
                    scanGeneration += 1
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
            }
            .padding(14)
            .frame(maxWidth: 360)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        } else if let statusMessage {
            Text(statusMessage)
                .font(.footnote.weight(.medium))
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(.ultraThinMaterial, in: Capsule())
        } else {
            Text("Point camera at the QR code from 'beam setup'")
                .font(.footnote.weight(.medium))
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(.ultraThinMaterial, in: Capsule())
        }
    }
}

private struct QRScannerRepresentable: UIViewControllerRepresentable {
    @Binding var access: CameraAccess
    let isPaused: Bool
    let scanGeneration: Int
    let onCode: (String) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(onCode: onCode)
    }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let controller = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])],
            qualityLevel: .balanced,
            recognizesMultipleItems: false,
            isHighFrameRateTrackingEnabled: false,
            isPinchToZoomEnabled: true,
            isGuidanceEnabled: true,
            isHighlightingEnabled: true
        )
        controller.delegate = context.coordinator
        return controller
    }

    func updateUIViewController(_ controller: DataScannerViewController, context: Context) {
        let coordinator = context.coordinator
        coordinator.isPaused = isPaused
        if coordinator.scanGeneration != scanGeneration {
            coordinator.scanGeneration = scanGeneration
            coordinator.resetLastPayload()
        }
        guard access == .ready, !controller.isScanning else { return }
        do {
            try controller.startScanning()
        } catch let unavailable as DataScannerViewController.ScanningUnavailable {
            let mapped = CameraAccess(unavailable)
            Task { @MainActor in
                access = mapped
            }
        } catch {
            Task { @MainActor in
                access = .unsupported
            }
        }
    }

    static func dismantleUIViewController(_ controller: DataScannerViewController, coordinator: Coordinator) {
        controller.stopScanning()
    }

    @MainActor
    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        private let onCode: (String) -> Void
        private var lastPayload: String?
        var isPaused = false
        var scanGeneration = 0

        init(onCode: @escaping (String) -> Void) {
            self.onCode = onCode
        }

        func resetLastPayload() {
            lastPayload = nil
        }

        func dataScanner(
            _ dataScanner: DataScannerViewController,
            didAdd addedItems: [RecognizedItem],
            allItems: [RecognizedItem]
        ) {
            process(addedItems, force: false)
        }

        func dataScanner(
            _ dataScanner: DataScannerViewController,
            didUpdate updatedItems: [RecognizedItem],
            allItems: [RecognizedItem]
        ) {
            process(updatedItems, force: false)
        }

        func dataScanner(
            _ dataScanner: DataScannerViewController,
            didTapOn item: RecognizedItem
        ) {
            process([item], force: true)
        }

        private func process(_ items: [RecognizedItem], force: Bool) {
            guard !isPaused || force else { return }
            for item in items {
                if case let .barcode(barcode) = item,
                   let payload = barcode.payloadStringValue,
                   !payload.isEmpty,
                   force || payload != lastPayload {
                    lastPayload = payload
                    onCode(payload)
                    return
                }
            }
        }
    }
}
