import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct HomeView: View {
    @Environment(BeamModel.self) private var model

    @State private var selectedPhotos: [PhotosPickerItem] = []
    @State private var showingFileImporter = false
    @State private var textDraft = ""
    @State private var showingManualPair = false
    @State private var manualURL = ""
    @State private var manualToken = ""

    var body: some View {
        @Bindable var bindableModel = model
        NavigationStack {
            Group {
                if let target = model.activeTarget {
                    pairedContent(target: target)
                } else {
                    onboardingContent
                }
            }
            .navigationTitle("Beam")
            .toolbar {
                if model.activeTarget != nil {
                    ToolbarItem(placement: .topBarLeading) {
                        hostMenu
                    }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        model.showingSettings = true
                    } label: {
                        Image(systemName: "gearshape")
                    }
                    .accessibilityLabel("Settings")
                }
            }
            .sheet(isPresented: $bindableModel.showingSettings) {
                SettingsView()
            }
            .sheet(isPresented: $bindableModel.showingScanner) {
                QRScannerView(
                    isPairing: model.isPairing,
                    errorMessage: model.pairingError,
                    onClearError: { model.pairingError = nil }
                ) { scanned in
                    Task {
                        let ok = await model.pair(rawInput: scanned)
                        if ok {
                            model.showingScanner = false
                        }
                    }
                }
            }
            .sheet(isPresented: $showingManualPair) {
                ManualPairSheet(
                    url: $manualURL,
                    token: $manualToken,
                    errorMessage: model.pairingError,
                    isPairing: model.isPairing
                ) {
                    Task {
                        let ok = await model.pair(rawInput: manualURL, tokenOverride: manualToken)
                        if ok {
                            showingManualPair = false
                            manualURL = ""
                            manualToken = ""
                        }
                    }
                }
            }
            .sheet(isPresented: Binding(
                get: { model.shareFileURL != nil },
                set: { if !$0 { model.clearDownloadedFile() } }
            )) {
                if let url = model.shareFileURL {
                    ActivityView(activityItems: [url])
                }
            }
            .fileImporter(
                isPresented: $showingFileImporter,
                allowedContentTypes: [.item],
                allowsMultipleSelection: true
            ) { result in
                if case let .success(urls) = result {
                    Task {
                        await model.sendPickedFiles(urls)
                    }
                }
            }
            .onChange(of: selectedPhotos) { _, items in
                guard !items.isEmpty else { return }
                selectedPhotos = []
                Task {
                    await model.sendPhotos(items)
                }
            }
            .task {
                await model.refresh()
            }
        }
    }

    private var hostMenu: some View {
        Menu {
            ForEach(model.targets) { target in
                Button {
                    Task {
                        await model.selectTarget(target.id)
                    }
                } label: {
                    if target.id == model.activeTarget?.id {
                        Label(target.hostDisplay, systemImage: "checkmark")
                    } else {
                        Text(target.hostDisplay)
                    }
                }
            }
            Divider()
            Button {
                model.pairingError = nil
                model.showingScanner = true
            } label: {
                Label("Add Host via QR", systemImage: "qrcode.viewfinder")
            }
        } label: {
            HStack(spacing: 6) {
                Circle()
                    .fill(model.isConnected ? Color.green : Color.orange)
                    .frame(width: 8, height: 8)
                Text(model.activeTarget?.hostDisplay ?? "Host")
                    .font(.subheadline.weight(.semibold))
            }
        }
    }

    private var onboardingContent: some View {
        ContentUnavailableView {
            Label("Pair Your Linux Host", systemImage: "dot.radiowaves.up.forward")
        } description: {
            Text("Run 'beam setup' on Linux and scan the QR code. Once paired, Beam also appears in the iOS Share Sheet.")
        } actions: {
            VStack(spacing: 12) {
                Button {
                    model.pairingError = nil
                    model.showingScanner = true
                } label: {
                    Label("Scan QR Code", systemImage: "qrcode.viewfinder")
                        .frame(maxWidth: 240)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)

                Button("Enter Address Manually") {
                    model.pairingError = nil
                    showingManualPair = true
                }
                .buttonStyle(.bordered)
            }
        }
    }

    private func pairedContent(target: BeamTarget) -> some View {
        List {
            Section("Quick Send") {
                PhotosPicker(
                    selection: $selectedPhotos,
                    maxSelectionCount: 100,
                    matching: .any(of: [.images, .videos])
                ) {
                    Label("Photos & Videos", systemImage: "photo.on.rectangle.angled")
                }
                .disabled(model.isSending)

                Button {
                    showingFileImporter = true
                } label: {
                    Label("Files", systemImage: "folder")
                }
                .disabled(model.isSending)

                Button {
                    Task {
                        await model.sendClipboard()
                    }
                } label: {
                    Label("Send Clipboard", systemImage: "doc.on.clipboard")
                }
                .disabled(model.isSending)

                VStack(alignment: .leading, spacing: 8) {
                    TextField("Link or note for \(target.hostDisplay)...", text: $textDraft, axis: .vertical)
                        .lineLimit(1 ... 4)
                    HStack {
                        Spacer()
                        Button("Send Text") {
                            let draft = textDraft
                            textDraft = ""
                            Task {
                                await model.sendText(draft)
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(model.isSending || textDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }
                .padding(.vertical, 4)

                if model.isSending || model.uploadMessage != nil {
                    VStack(alignment: .leading, spacing: 6) {
                        if model.isSending {
                            ProgressView(value: model.uploadProgress)
                                .progressViewStyle(.linear)
                        }
                        if let msg = model.uploadMessage {
                            Text(msg)
                                .font(.footnote)
                                .foregroundStyle(model.uploadIsError ? .red : .secondary)
                        }
                    }
                    .padding(.vertical, 2)
                }
            }

            if !model.outbox.isEmpty {
                Section("From \(target.hostDisplay)") {
                    ForEach(model.outbox) { item in
                        Button {
                            Task {
                                await model.downloadOutbox(item)
                            }
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(item.filename)
                                        .font(.body.weight(.medium))
                                        .foregroundStyle(.primary)
                                        .lineLimit(1)
                                    Text(formatByteCount(item.size))
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                                Image(systemName: "arrow.down.circle.fill")
                                    .foregroundStyle(.tint)
                            }
                        }
                    }
                }
            }

            Section("Recent on \(target.hostDisplay)") {
                if model.recent.isEmpty {
                    Text("No drops yet in this session.")
                        .foregroundStyle(.secondary)
                        .font(.subheadline)
                } else {
                    ForEach(model.recent) { item in
                        HStack(spacing: 10) {
                            Image(systemName: iconName(for: item.kind))
                                .foregroundStyle(.tint)
                                .frame(width: 22)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(item.title)
                                    .font(.subheadline.weight(.medium))
                                    .lineLimit(1)
                                Text("\(item.kind) - \(formatByteCount(item.size))")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }

            Section {
                Text("Tip: Select any photo, video, file, or link on iPhone, tap Share, and choose Beam.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .refreshable {
            await model.refresh()
        }
    }

    private func iconName(for kind: String) -> String {
        switch kind {
        case "photo": "photo"
        case "video": "film"
        case "url": "link"
        case "text": "text.alignleft"
        default: "doc"
        }
    }
}

struct ManualPairSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Binding var url: String
    @Binding var token: String
    let errorMessage: String?
    let isPairing: Bool
    let onPair: () -> Void

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("https://host.ts.net:8771 or http://x.wg:8771", text: $url)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    SecureField("Token (required for WireGuard HTTP)", text: $token)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                } header: {
                    Text("Beam Host")
                } footer: {
                    Text("Leave the token empty to auto-pair over Tailscale HTTPS. For WireGuard HTTP, paste the token from 'beam token' or scan 'beam setup --pair-qr'.")
                }

                if let errorMessage {
                    Section {
                        Text(errorMessage)
                            .foregroundStyle(.red)
                            .font(.footnote)
                    }
                }

                Section {
                    Button {
                        onPair()
                    } label: {
                        HStack {
                            Spacer()
                            if isPairing {
                                ProgressView()
                            } else {
                                Text("Pair Host")
                                    .fontWeight(.semibold)
                            }
                            Spacer()
                        }
                    }
                    .disabled(isPairing || url.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .navigationTitle("Add Host")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
    }
}

private struct ActivityView: UIViewControllerRepresentable {
    let activityItems: [Any]

    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: activityItems, applicationActivities: nil)
    }

    func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}
