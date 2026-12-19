import Foundation
import UIKit
import UniformTypeIdentifiers

/// Files and text items staged safely in a temporary directory for beaming.
struct StagedShareBatch: Sendable {
    let stagingDir: URL
    let files: [MultipartFilePart]
    let texts: [String]

    var isEmpty: Bool {
        files.isEmpty && texts.isEmpty
    }

    var totalBytes: Int64 {
        files.reduce(0) { $0 + $1.size }
    }

    var summaryLabel: String {
        let f = files.count
        let t = texts.count
        if f > 0 && t > 0 {
            return "\(f) file\(f == 1 ? "" : "s") & \(t) note\(t == 1 ? "" : "s")"
        }
        if f == 1 {
            return files[0].filename
        }
        if f > 1 {
            return "\(f) files"
        }
        if t == 1 {
            return texts[0].hasPrefix("http") ? "1 link" : "1 text snippet"
        }
        if t > 1 {
            return "\(t) items"
        }
        return "Nothing to send"
    }

    func cleanup() {
        try? FileManager.default.removeItem(at: stagingDir)
    }
}

/// Loads `NSExtensionItem` attachments strictly to disk in safe priority order,
/// avoiding in-memory duplication for large photos and videos.
enum SharedItemLoader {
    private static let preferredImageTypes: [UTType] = [
        .heic,
        .heif,
        .jpeg,
        .png,
        .gif,
        .webP,
        .tiff,
        .bmp,
        .image
    ]

    @MainActor
    static func load(from extensionItems: [NSExtensionItem]) async -> StagedShareBatch {
        let stagingDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("beam-stage-\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: stagingDir, withIntermediateDirectories: true)

        var files: [MultipartFilePart] = []
        var texts: [String] = []
        var seenURLs = Set<String>()
        var fileIndex = 0

        for item in extensionItems {
            let providers = item.attachments ?? []
            for provider in providers {
                if let file = await resolveFileProvider(provider, stagingDir: stagingDir, index: fileIndex) {
                    fileIndex += 1
                    files.append(file)
                    continue
                }
                if let text = await resolveTextProvider(provider) {
                    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !trimmed.isEmpty && seenURLs.insert(trimmed).inserted {
                        texts.append(trimmed)
                    }
                }
            }
        }

        // Fall back to attributedContentText only when no attachment produced a payload.
        if files.isEmpty && texts.isEmpty {
            for item in extensionItems {
                if let text = item.attributedContentText?.string.trimmingCharacters(in: .whitespacesAndNewlines),
                   !text.isEmpty {
                    texts.append(text)
                }
            }
        }

        return StagedShareBatch(stagingDir: stagingDir, files: files, texts: texts)
    }

    @MainActor
    private static func resolveFileProvider(
        _ provider: NSItemProvider,
        stagingDir: URL,
        index: Int
    ) async -> MultipartFilePart? {
        // 1. Concrete file URL (Files app, AirDrop documents, downloads).
        if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
            if let part = await loadFileRepresentation(
                from: provider,
                typeIdentifier: UTType.fileURL.identifier,
                stagingDir: stagingDir,
                index: index,
                fallbackExt: nil
            ) {
                return part
            }
            if let part = await loadFileURLItemFallback(
                from: provider,
                stagingDir: stagingDir,
                index: index
            ) {
                return part
            }
        }

        // 2. Video (Photos movies, Screen recordings).
        if provider.hasItemConformingToTypeIdentifier(UTType.movie.identifier) {
            let movieID = preferredTypeIdentifier(from: provider, conformingTo: .movie) ?? UTType.movie.identifier
            if let part = await loadFileRepresentation(
                from: provider,
                typeIdentifier: movieID,
                stagingDir: stagingDir,
                index: index,
                fallbackExt: UTType(movieID)?.preferredFilenameExtension ?? "mov"
            ) {
                return part
            }
        }

        // 3. Images (Photos, Safari images, Screenshot editor UIImage).
        if provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
            let imageType = preferredImageTypes.first {
                provider.hasItemConformingToTypeIdentifier($0.identifier)
            } ?? .image
            if let part = await loadFileRepresentation(
                from: provider,
                typeIdentifier: imageType.identifier,
                stagingDir: stagingDir,
                index: index,
                fallbackExt: imageType.preferredFilenameExtension ?? "jpg"
            ) {
                return part
            }
            if let part = await loadUIImageOrDataFallback(
                from: provider,
                typeIdentifier: imageType.identifier,
                stagingDir: stagingDir,
                index: index
            ) {
                return part
            }
        }

        // 4. Generic binary data (PDF, ZIP, audio, arbitrary document).
        let isPlainTextOrWebURL =
            (provider.hasItemConformingToTypeIdentifier(UTType.url.identifier)
                && !provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier))
            || provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier)

        if !isPlainTextOrWebURL,
           provider.hasItemConformingToTypeIdentifier(UTType.data.identifier) {
            let concreteID = preferredTypeIdentifier(from: provider, conformingTo: .data) ?? UTType.data.identifier
            let fallbackExt = UTType(concreteID)?.preferredFilenameExtension ?? "bin"
            if let part = await loadFileRepresentation(
                from: provider,
                typeIdentifier: concreteID,
                stagingDir: stagingDir,
                index: index,
                fallbackExt: fallbackExt
            ) {
                return part
            }
        }

        return nil
    }

    @MainActor
    private static func resolveTextProvider(_ provider: NSItemProvider) async -> String? {
        // 5. Web URL.
        if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
            if let url = await loadObjectURL(from: provider), !url.isFileURL {
                return url.absoluteString
            }
        }

        // 6. Plain text.
        if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
            if let text = await loadObjectString(from: provider) {
                return text
            }
        }

        return nil
    }

    @MainActor
    private static func preferredTypeIdentifier(from provider: NSItemProvider, conformingTo base: UTType) -> String? {
        for id in provider.registeredTypeIdentifiers {
            if let ut = UTType(id), ut != .data && ut != .content && ut != .item && ut.conforms(to: base) {
                return id
            }
        }
        return nil
    }

    @MainActor
    private static func loadFileRepresentation(
        from provider: NSItemProvider,
        typeIdentifier: String,
        stagingDir: URL,
        index: Int,
        fallbackExt: String?
    ) async -> MultipartFilePart? {
        let suggestedName = provider.suggestedName
        return await withCheckedContinuation { continuation in
            provider.loadFileRepresentation(forTypeIdentifier: typeIdentifier) { ephemeralURL, _ in
                guard let ephemeralURL else {
                    continuation.resume(returning: nil)
                    return
                }
                let ext = !ephemeralURL.pathExtension.isEmpty
                    ? ephemeralURL.pathExtension
                    : (fallbackExt ?? UTType(typeIdentifier)?.preferredFilenameExtension)
                let baseName = sanitizeBaseName(
                    suggestedName ?? ephemeralURL.deletingPathExtension().lastPathComponent,
                    defaultPrefix: "beam_\(index + 1)"
                )
                let filename = makeFilename(base: baseName, ext: ext)
                let dest = uniqueURL(in: stagingDir, filename: filename)
                do {
                    try FileManager.default.copyItem(at: ephemeralURL, to: dest)
                    let size = fileSize(at: dest)
                    let mime = mimeType(for: dest.pathExtension, fallbackTypeIdentifier: typeIdentifier)
                    continuation.resume(returning: MultipartFilePart(
                        fileURL: dest,
                        filename: dest.lastPathComponent,
                        contentType: mime,
                        size: size
                    ))
                } catch {
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    @MainActor
    private static func loadFileURLItemFallback(
        from provider: NSItemProvider,
        stagingDir: URL,
        index: Int
    ) async -> MultipartFilePart? {
        let suggestedName = provider.suggestedName
        return await withCheckedContinuation { continuation in
            provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                guard let sourceURL = item as? URL, sourceURL.isFileURL else {
                    continuation.resume(returning: nil)
                    return
                }
                let scoped = sourceURL.startAccessingSecurityScopedResource()
                defer {
                    if scoped {
                        sourceURL.stopAccessingSecurityScopedResource()
                    }
                }
                let ext = sourceURL.pathExtension.isEmpty ? nil : sourceURL.pathExtension
                let baseName = sanitizeBaseName(
                    suggestedName ?? sourceURL.deletingPathExtension().lastPathComponent,
                    defaultPrefix: "beam_\(index + 1)"
                )
                let dest = uniqueURL(in: stagingDir, filename: makeFilename(base: baseName, ext: ext))
                do {
                    try FileManager.default.copyItem(at: sourceURL, to: dest)
                    let size = fileSize(at: dest)
                    let mime = mimeType(for: dest.pathExtension, fallbackTypeIdentifier: UTType.data.identifier)
                    continuation.resume(returning: MultipartFilePart(
                        fileURL: dest,
                        filename: dest.lastPathComponent,
                        contentType: mime,
                        size: size
                    ))
                } catch {
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    @MainActor
    private static func loadUIImageOrDataFallback(
        from provider: NSItemProvider,
        typeIdentifier: String,
        stagingDir: URL,
        index: Int
    ) async -> MultipartFilePart? {
        let suggestedName = provider.suggestedName
        return await withCheckedContinuation { continuation in
            provider.loadItem(forTypeIdentifier: typeIdentifier, options: nil) { item, _ in
                let baseName = sanitizeBaseName(suggestedName, defaultPrefix: "photo_\(index + 1)")
                if let url = item as? URL, url.isFileURL {
                    let ext = url.pathExtension.isEmpty ? "jpg" : url.pathExtension
                    let dest = uniqueURL(in: stagingDir, filename: makeFilename(base: baseName, ext: ext))
                    if (try? FileManager.default.copyItem(at: url, to: dest)) != nil {
                        let size = fileSize(at: dest)
                        let mime = mimeType(for: dest.pathExtension, fallbackTypeIdentifier: typeIdentifier)
                        continuation.resume(returning: MultipartFilePart(
                            fileURL: dest,
                            filename: dest.lastPathComponent,
                            contentType: mime,
                            size: size
                        ))
                        return
                    }
                }
                if let image = item as? UIImage {
                    let data: Data?
                    let ext: String
                    let mime: String
                    if let jpeg = image.jpegData(compressionQuality: 0.92) {
                        data = jpeg
                        ext = "jpg"
                        mime = "image/jpeg"
                    } else if let png = image.pngData() {
                        data = png
                        ext = "png"
                        mime = "image/png"
                    } else {
                        data = nil
                        ext = "jpg"
                        mime = "image/jpeg"
                    }
                    if let data {
                        let dest = uniqueURL(in: stagingDir, filename: makeFilename(base: baseName, ext: ext))
                        if (try? data.write(to: dest, options: .atomic)) != nil {
                            continuation.resume(returning: MultipartFilePart(
                                fileURL: dest,
                                filename: dest.lastPathComponent,
                                contentType: mime,
                                size: Int64(data.count)
                            ))
                            return
                        }
                    }
                }
                if let rawData = item as? Data, !rawData.isEmpty {
                    let ext = UTType(typeIdentifier)?.preferredFilenameExtension ?? "jpg"
                    let dest = uniqueURL(in: stagingDir, filename: makeFilename(base: baseName, ext: ext))
                    if (try? rawData.write(to: dest, options: .atomic)) != nil {
                        let mime = mimeType(for: dest.pathExtension, fallbackTypeIdentifier: typeIdentifier)
                        continuation.resume(returning: MultipartFilePart(
                            fileURL: dest,
                            filename: dest.lastPathComponent,
                            contentType: mime,
                            size: Int64(rawData.count)
                        ))
                        return
                    }
                }
                continuation.resume(returning: nil)
            }
        }
    }

    @MainActor
    private static func loadObjectURL(from provider: NSItemProvider) async -> URL? {
        await withCheckedContinuation { continuation in
            provider.loadItem(forTypeIdentifier: UTType.url.identifier, options: nil) { item, _ in
                if let url = item as? URL {
                    continuation.resume(returning: url)
                } else if let data = item as? Data,
                          let str = String(data: data, encoding: .utf8),
                          let url = URL(string: str.trimmingCharacters(in: .whitespacesAndNewlines)) {
                    continuation.resume(returning: url)
                } else if let str = item as? String,
                          let url = URL(string: str.trimmingCharacters(in: .whitespacesAndNewlines)) {
                    continuation.resume(returning: url)
                } else {
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    @MainActor
    private static func loadObjectString(from provider: NSItemProvider) async -> String? {
        await withCheckedContinuation { continuation in
            provider.loadItem(forTypeIdentifier: UTType.plainText.identifier, options: nil) { item, _ in
                if let str = item as? String {
                    continuation.resume(returning: str)
                } else if let data = item as? Data,
                          let str = String(data: data, encoding: .utf8) {
                    continuation.resume(returning: str)
                } else {
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    private static func sanitizeBaseName(_ raw: String?, defaultPrefix: String) -> String {
        let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let candidate = trimmed.isEmpty ? defaultPrefix : trimmed
        let invalid = CharacterSet(charactersIn: "/\\:*?\"<>|\0")
        let cleaned = candidate.components(separatedBy: invalid).joined(separator: "_")
        return cleaned.isEmpty ? defaultPrefix : cleaned
    }

    private static func makeFilename(base: String, ext: String?) -> String {
        guard let ext, !ext.isEmpty else { return base }
        let lowerExt = ext.lowercased()
        if base.lowercased().hasSuffix(".\(lowerExt)") {
            return base
        }
        return "\(base).\(ext)"
    }

    private static func uniqueURL(in directory: URL, filename: String) -> URL {
        let fm = FileManager.default
        var candidate = directory.appendingPathComponent(filename)
        if !fm.fileExists(atPath: candidate.path) {
            return candidate
        }
        let stem = candidate.deletingPathExtension().lastPathComponent
        let ext = candidate.pathExtension
        for idx in 1 ..< 1000 {
            let nextName = ext.isEmpty ? "\(stem) (\(idx))" : "\(stem) (\(idx)).\(ext)"
            candidate = directory.appendingPathComponent(nextName)
            if !fm.fileExists(atPath: candidate.path) {
                return candidate
            }
        }
        return directory.appendingPathComponent("\(UUID().uuidString)-\(filename)")
    }

    private static func fileSize(at url: URL) -> Int64 {
        let attrs = try? FileManager.default.attributesOfItem(atPath: url.path)
        return (attrs?[.size] as? NSNumber)?.int64Value ?? 0
    }

    static func mimeType(for pathExtension: String, fallbackTypeIdentifier: String) -> String {
        if !pathExtension.isEmpty, let ut = UTType(filenameExtension: pathExtension), let mime = ut.preferredMIMEType {
            return mime
        }
        if let ut = UTType(fallbackTypeIdentifier), let mime = ut.preferredMIMEType {
            return mime
        }
        return "application/octet-stream"
    }
}
