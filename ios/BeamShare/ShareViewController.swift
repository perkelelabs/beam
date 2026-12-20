import Observation
import SwiftUI
import UIKit

@objc(ShareViewController)
final class ShareViewController: UIViewController {
    private var hostingController: UIHostingController<ShareExtensionView>?
    private var state: ShareSessionModel?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear

        let model = ShareSessionModel(
            extensionContextProvider: { [weak self] in self?.extensionContext }
        )
        self.state = model

        let rootView = ShareExtensionView(model: model)
        let host = UIHostingController(rootView: rootView)
        addChild(host)
        host.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.topAnchor.constraint(equalTo: view.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor)
        ])
        host.didMove(toParent: self)
        self.hostingController = host

        model.start()
    }
}

@MainActor
@Observable
final class ShareSessionModel {
    enum Phase: Equatable {
        case loading
        case ready
        case sending
        case succeeded(host: String, summary: String)
        case needsPairing
        case failed(String)
    }

    let store: BeamStore
    let client: BeamClient
    private let extensionContextProvider: @MainActor () -> NSExtensionContext?

    var phase: Phase = .loading
    var selectedTargetID: UUID?
    var progress: Double = 0
    var summaryText = "Preparing..."

    private var batch: StagedShareBatch?
    private var workTask: Task<Void, Never>?
    private var didFinish = false

    init(
        store: BeamStore? = nil,
        client: BeamClient? = nil,
        extensionContextProvider: @escaping @MainActor () -> NSExtensionContext?
    ) {
        self.store = store ?? BeamStore()
        self.client = client ?? BeamClient()
        self.extensionContextProvider = extensionContextProvider
        self.selectedTargetID = self.store.defaultTarget?.id
    }

    var targets: [BeamTarget] {
        store.targets
    }

    var selectedTarget: BeamTarget? {
        if let selectedTargetID, let found = store.targets.first(where: { $0.id == selectedTargetID }) {
            return found
        }
        return store.defaultTarget
    }

    func start() {
        store.reload()
        selectedTargetID = store.defaultTarget?.id

        guard !store.targets.isEmpty else {
            phase = .needsPairing
            return
        }

        let items = (extensionContextProvider()?.inputItems as? [NSExtensionItem]) ?? []
        guard !items.isEmpty else {
            phase = .failed("No shared items found.")
            return
        }

        workTask = Task {
            let loaded = await SharedItemLoader.load(from: items)
            guard !Task.isCancelled else {
                loaded.cleanup()
                return
            }
            if loaded.isEmpty {
                loaded.cleanup()
                phase = .failed("Could not read any supported files, links, or text.")
                return
            }
            self.batch = loaded
            self.summaryText = loaded.summaryLabel

            if store.targets.count == 1 || store.autoSendInShareSheet {
                await sendNow()
            } else {
                phase = .ready
            }
        }
    }

    func sendNow() async {
        guard let batch, let target = selectedTarget else {
            phase = .failed("No Beam host selected.")
            return
        }

        phase = .sending
        progress = 0.02

        do {
            var transport: BeamTransportUsed?
            if !batch.files.isEmpty {
                let (_, via) = try await BeamTransportRouter.uploadFiles(batch.files, to: target, client: client) { [weak self] prog in
                    Task { @MainActor [weak self] in
                        self?.progress = prog.fractionCompleted
                    }
                }
                transport = via
            }
            for text in batch.texts {
                let (_, via) = try await BeamTransportRouter.sendText(text, to: target, client: client)
                if transport == nil {
                    transport = via
                }
            }
            progress = 1
            batch.cleanup()
            self.batch = nil
            let viaLabel = transport.map { " via \($0.rawValue)" } ?? ""
            phase = .succeeded(host: target.hostDisplay + viaLabel, summary: summaryText)

            try? await Task.sleep(for: .milliseconds(750))
            completeRequest()
        } catch is CancellationError {
            cleanupAndCancel()
        } catch {
            phase = .failed(error.localizedDescription)
        }
    }

    func retry() {
        workTask?.cancel()
        workTask = Task {
            await sendNow()
        }
    }

    func cancel() {
        workTask?.cancel()
        cleanupAndCancel()
    }

    private func completeRequest() {
        guard !didFinish else { return }
        didFinish = true
        batch?.cleanup()
        batch = nil
        extensionContextProvider()?.completeRequest(returningItems: [], completionHandler: nil)
    }

    private func cleanupAndCancel() {
        guard !didFinish else { return }
        didFinish = true
        batch?.cleanup()
        batch = nil
        let err = NSError(domain: "com.perkelelabs.beam.share", code: NSUserCancelledError)
        extensionContextProvider()?.cancelRequest(withError: err)
    }
}

private struct ShareExtensionView: View {
    let model: ShareSessionModel

    var body: some View {
        NavigationStack {
            VStack(spacing: 20) {
                Spacer()
                content
                Spacer()
                footer
            }
            .padding(24)
            .navigationTitle("Beam")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        model.cancel()
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .loading:
            ProgressView("Preparing items...")
                .controlSize(.large)

        case .needsPairing:
            ContentUnavailableView(
                "No Host Paired",
                systemImage: "qrcode.viewfinder",
                description: Text("Open the Beam app and scan the QR code from 'beam setup' first.")
            )

        case .ready:
            VStack(spacing: 16) {
                Image(systemName: "arrow.up.circle.fill")
                    .font(.system(size: 52))
                    .foregroundStyle(.tint)
                Text("Beam \(model.summaryText)")
                    .font(.headline)
                    .multilineTextAlignment(.center)
                if model.targets.count > 1 {
                    Picker("Host", selection: Binding(
                        get: { model.selectedTarget?.id ?? model.targets[0].id },
                        set: { model.selectedTargetID = $0 }
                    )) {
                        ForEach(model.targets) { target in
                            Text(target.hostDisplay).tag(target.id)
                        }
                    }
                    .pickerStyle(.segmented)
                }
            }

        case .sending:
            VStack(spacing: 14) {
                Image(systemName: "dot.radiowaves.up.forward")
                    .font(.system(size: 46))
                    .foregroundStyle(.tint)
                Text("Beaming to \(model.selectedTarget?.hostDisplay ?? "host")...")
                    .font(.headline)
                Text(model.summaryText)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                ProgressView(value: model.progress)
                    .progressViewStyle(.linear)
                    .frame(maxWidth: 260)
                Text("\(Int((model.progress * 100).rounded()))%")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }

        case let .succeeded(host, summary):
            VStack(spacing: 12) {
                Image(systemName: "checkmark.circle.fill")
                    .font(.system(size: 56))
                    .foregroundStyle(.green)
                Text("Beamed to \(host)")
                    .font(.headline)
                Text(summary)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

        case let .failed(message):
            VStack(spacing: 12) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.system(size: 48))
                    .foregroundStyle(.red)
                Text("Beam Failed")
                    .font(.headline)
                Text(message)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
        }
    }

    @ViewBuilder
    private var footer: some View {
        switch model.phase {
        case .ready:
            Button {
                Task {
                    await model.sendNow()
                }
            } label: {
                Text("Send to \(model.selectedTarget?.hostDisplay ?? "Host")")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)

        case .failed:
            Button {
                model.retry()
            } label: {
                Text("Retry")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)

        case .needsPairing:
            Button {
                model.cancel()
            } label: {
                Text("Close")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)

        default:
            EmptyView()
        }
    }
}
