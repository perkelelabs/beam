import AVFoundation
import SwiftUI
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
                        QRScannerRepresentable(access: $access) { payload in
                            if (try? BeamTarget.parsePairingInput(payload)) != nil {
                                statusMessage = nil
                                onScan(payload)
                            } else {
                                statusMessage = "Not a Beam pairing QR code."
                            }
                        }
                        .ignoresSafeArea()

                        if let statusMessage {
                            Text(statusMessage)
                                .font(.footnote.weight(.medium))
                                .padding(.horizontal, 14)
                                .padding(.vertical, 8)
                                .background(.ultraThinMaterial, in: Capsule())
                                .padding(.bottom, 24)
                        }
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
}

private struct QRScannerRepresentable: UIViewControllerRepresentable {
    @Binding var access: CameraAccess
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

        init(onCode: @escaping (String) -> Void) {
            self.onCode = onCode
        }

        func dataScanner(
            _ dataScanner: DataScannerViewController,
            didAdd addedItems: [RecognizedItem],
            allItems: [RecognizedItem]
        ) {
            for item in addedItems {
                if case let .barcode(barcode) = item,
                   let payload = barcode.payloadStringValue,
                   payload != lastPayload {
                    lastPayload = payload
                    onCode(payload)
                    return
                }
            }
        }
    }
}
