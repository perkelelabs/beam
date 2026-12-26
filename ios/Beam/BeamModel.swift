import Foundation
import Observation
import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

@MainActor
@Observable
final class BeamModel {
    let store: BeamStore
    let client: BeamClient

    var status: BeamStatus?
    var recent: [BeamRecentItem] = []
    var outbox: [BeamOutboxItem] = []
    var isRefreshing = false
    var isConnected = false

    var isSending = false
    var uploadProgress: Double = 0
    var uploadMessage: String?
    var uploadIsError = false

    var pairingError: String?
    var isPairing = false
    var showingSettings = false
    var showingScanner = false

    var shareFileURL: URL?

    init(store: BeamStore? = nil, client: BeamClient? = nil) {
        self.store = store ?? BeamStore()
        self.client = client ?? BeamClient()
    }

    var activeTarget: BeamTarget? {
        store.defaultTarget
    }

    var targets: [BeamTarget] {
        store.targets
    }

    var autoSendInShareSheet: Bool {
        get { store.autoSendInShareSheet }
        set { store.setAutoSendInShareSheet(newValue) }
    }

    func refresh() async {
        guard let target = activeTarget else {
            status = nil
            recent = []
            outbox = []
            isConnected = false
            return
        }
        isRefreshing = true
        defer { isRefreshing = false }

        do {
            async let statusTask = client.fetchStatus(baseURL: target.baseURL, token: target.token)
            async let recentTask = client.fetchRecent(target: target)
            async let outboxTask = client.fetchOutbox(target: target)
            let (st, rec, out) = try await (statusTask, recentTask, outboxTask)
            status = st
            recent = rec
            outbox = out
            isConnected = true
        } catch {
            isConnected = false
        }
    }

    func pair(rawInput: String, tokenOverride: String? = nil) async -> Bool {
        pairingError = nil
        isPairing = true
        defer { isPairing = false }

        var parsedURL: URL?
        do {
            var input = try BeamTarget.parsePairingInput(rawInput)
            if let override = tokenOverride?.trimmingCharacters(in: .whitespacesAndNewlines), !override.isEmpty {
                input = BeamPairingInput(baseURL: input.baseURL, token: override, name: input.name)
            }
            parsedURL = input.baseURL
            let target = try await client.pair(input: input)
            store.upsert(target, makeDefault: true)
            await refresh()
            return true
        } catch let error as BeamClientError {
            pairingError = error.localizedDescription
            return false
        } catch let error as BeamPairingError {
            pairingError = error.localizedDescription
            return false
        } catch {
            if let parsedURL {
                pairingError = "Could not reach \(parsedURL.absoluteString): \(error.localizedDescription)"
            } else {
                pairingError = error.localizedDescription
            }
            return false
        }
    }

    func handleIncomingURL(_ url: URL) async {
        guard url.scheme?.lowercased() == "beam" else { return }
        _ = await pair(rawInput: url.absoluteString)
    }

    func selectTarget(_ id: UUID) async {
        store.setDefaultTarget(id)
        await refresh()
    }

    func removeTarget(_ id: UUID) async {
        store.removeTarget(id)
        await refresh()
    }

    func linkWiFiAwareDevice(targetID: UUID, deviceID: String?, deviceName: String?) {
        store.linkWiFiAwareDevice(targetID: targetID, deviceID: deviceID, deviceName: deviceName)
    }

    func setPreferWiFiAware(_ preferred: Bool, for targetID: UUID) {
        store.setPreferWiFiAware(targetID: targetID, preferred: preferred)
    }

    func sendText(_ rawText: String) async {
        guard let target = activeTarget else { return }
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        isSending = true
        uploadProgress = 0
        uploadIsError = false
        uploadMessage = "Beaming text..."
        defer { isSending = false }

        do {
            let (_, via) = try await BeamTransportRouter.sendText(trimmed, to: target, client: client)
            uploadProgress = 1
            uploadMessage = "Copied to \(target.hostDisplay) clipboard via \(via.rawValue)."
            await refresh()
        } catch {
            uploadIsError = true
            uploadMessage = error.localizedDescription
        }
    }

    func sendClipboard() async {
        let pb = UIPasteboard.general
        if pb.hasURLs, let url = pb.url {
            await sendText(url.absoluteString)
            return
        }
        if pb.hasStrings, let str = pb.string?.trimmingCharacters(in: .whitespacesAndNewlines), !str.isEmpty {
            await sendText(str)
            return
        }
        if pb.hasImages, let image = pb.image, let jpeg = image.jpegData(compressionQuality: 0.92) {
            let dir = FileManager.default.temporaryDirectory
                .appendingPathComponent("beam-clip-\(UUID().uuidString)", isDirectory: true)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let fileURL = dir.appendingPathComponent("clipboard.jpg")
            defer { try? FileManager.default.removeItem(at: dir) }
            do {
                try jpeg.write(to: fileURL, options: .atomic)
                let part = MultipartFilePart(
                    fileURL: fileURL,
                    filename: "clipboard.jpg",
                    contentType: "image/jpeg",
                    size: Int64(jpeg.count)
                )
                await sendFiles([part])
            } catch {
                uploadIsError = true
                uploadMessage = error.localizedDescription
            }
            return
        }
        uploadIsError = true
        uploadMessage = "Clipboard is empty."
    }

    func sendPhotos(_ items: [PhotosPickerItem]) async {
        guard !items.isEmpty else { return }
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("beam-photos-\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        isSending = true
        uploadIsError = false
        uploadProgress = 0
        uploadMessage = "Preparing \(items.count) item\(items.count == 1 ? "" : "s")..."

        var parts: [MultipartFilePart] = []
        for (idx, item) in items.enumerated() {
            do {
                if let data = try await item.loadTransferable(type: Data.self) {
                    let contentType = item.supportedContentTypes.first ?? .jpeg
                    let ext = contentType.preferredFilenameExtension ?? "jpg"
                    let filename = "photo_\(idx + 1).\(ext)"
                    let dest = dir.appendingPathComponent(filename)
                    try data.write(to: dest, options: .atomic)
                    parts.append(MultipartFilePart(
                        fileURL: dest,
                        filename: filename,
                        contentType: contentType.preferredMIMEType ?? "application/octet-stream",
                        size: Int64(data.count)
                    ))
                }
            } catch {
                continue
            }
        }

        if parts.isEmpty {
            isSending = false
            uploadIsError = true
            uploadMessage = "Could not load selected media."
            return
        }

        await sendFiles(parts)
    }

    func sendPickedFiles(_ urls: [URL]) async {
        guard !urls.isEmpty else { return }
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("beam-files-\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        var parts: [MultipartFilePart] = []
        for url in urls {
            let scoped = url.startAccessingSecurityScopedResource()
            defer {
                if scoped {
                    url.stopAccessingSecurityScopedResource()
                }
            }
            let dest = dir.appendingPathComponent(url.lastPathComponent)
            try? FileManager.default.removeItem(at: dest)
            do {
                try FileManager.default.copyItem(at: url, to: dest)
                let attrs = try? FileManager.default.attributesOfItem(atPath: dest.path)
                let size = (attrs?[.size] as? NSNumber)?.int64Value ?? 0
                let mime = SharedItemLoader.mimeType(
                    for: dest.pathExtension,
                    fallbackTypeIdentifier: UTType.data.identifier
                )
                parts.append(MultipartFilePart(
                    fileURL: dest,
                    filename: dest.lastPathComponent,
                    contentType: mime,
                    size: size
                ))
            } catch {
                continue
            }
        }

        if parts.isEmpty {
            uploadIsError = true
            uploadMessage = "Could not access selected file(s)."
            return
        }

        await sendFiles(parts)
    }

    func sendFiles(_ parts: [MultipartFilePart]) async {
        guard let target = activeTarget else { return }
        isSending = true
        uploadIsError = false
        uploadProgress = 0.02
        uploadMessage = parts.count == 1
            ? "Beaming \(parts[0].filename)..."
            : "Beaming \(parts.count) files..."
        defer { isSending = false }

        do {
            let (_, via) = try await BeamTransportRouter.uploadFiles(parts, to: target, client: client) { progress in
                Task { @MainActor [weak self] in
                    self?.uploadProgress = progress.fractionCompleted
                }
            }
            uploadProgress = 1
            uploadMessage = parts.count == 1
                ? "Beamed \(parts[0].filename) to \(target.hostDisplay) via \(via.rawValue)."
                : "Beamed \(parts.count) files to \(target.hostDisplay) via \(via.rawValue)."
            await refresh()
        } catch {
            uploadIsError = true
            uploadMessage = error.localizedDescription
        }
    }

    func downloadOutbox(_ item: BeamOutboxItem) async {
        guard let target = activeTarget else { return }
        uploadIsError = false
        uploadMessage = "Downloading \(item.filename)..."
        do {
            let localURL = try await client.downloadOutboxFile(target: target, item: item)
            uploadMessage = nil
            shareFileURL = localURL
        } catch {
            uploadIsError = true
            uploadMessage = error.localizedDescription
        }
    }

    func clearDownloadedFile() {
        if let url = shareFileURL {
            try? FileManager.default.removeItem(at: url.deletingLastPathComponent())
            shareFileURL = nil
        }
    }
}

func formatByteCount(_ bytes: Int64) -> String {
    ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
}
