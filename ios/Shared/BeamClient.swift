import Foundation
import os

struct BeamStatus: Codable, Sendable, Equatable {
    let ok: Bool
    let host: String
    let port: Int
    let url: String
    let token: String?
    let beamURL: String?
    let saveDir: String
    let nanEnabled: Bool?
    let nanPort: Int?
    let nanService: String?
    let recentCount: Int
    let outboxCount: Int

    enum CodingKeys: String, CodingKey {
        case ok
        case host
        case port
        case url
        case token
        case beamURL = "beam_url"
        case saveDir = "save_dir"
        case nanEnabled = "nan_enabled"
        case nanPort = "nan_port"
        case nanService = "nan_service"
        case recentCount = "recent_count"
        case outboxCount = "outbox_count"
    }
}

struct BeamRecentItem: Codable, Identifiable, Sendable, Equatable {
    let id: Int
    let kind: String
    let title: String
    let size: Int64
    let sender: String
    let receivedUnix: Int64

    enum CodingKeys: String, CodingKey {
        case id
        case kind
        case title
        case size
        case sender
        case receivedUnix = "received_unix"
    }
}

struct BeamOutboxItem: Codable, Identifiable, Sendable, Equatable {
    let id: String
    let filename: String
    let size: Int64
    let mime: String
    let createdUnix: Int64

    enum CodingKeys: String, CodingKey {
        case id
        case filename
        case size
        case mime
        case createdUnix = "created_unix"
    }
}

struct BeamUploadedFile: Codable, Sendable, Equatable {
    let filename: String
    let size: Int64
    let kind: String
}

struct BeamUploadResponse: Codable, Sendable, Equatable {
    let ok: Bool
    let count: Int?
    let kind: String?
    let files: [BeamUploadedFile]?
}

struct BeamUploadProgress: Sendable, Equatable {
    let bytesSent: Int64
    let totalBytes: Int64

    var fractionCompleted: Double {
        guard totalBytes > 0 else { return 0 }
        return min(1.0, max(0.0, Double(bytesSent) / Double(totalBytes)))
    }
}

enum BeamClientError: LocalizedError, Equatable, Sendable {
    case unauthorized
    case forbidden
    case missingTokenForAutoPair
    case serverError(statusCode: Int, message: String)
    case invalidResponse
    case emptyPayload

    var errorDescription: String? {
        switch self {
        case .unauthorized:
            "Authentication failed. Re-scan the QR code from 'beam setup --pair-qr' or check your token."
        case .forbidden:
            "This Tailscale account is not allowed to access this Beam host."
        case .missingTokenForAutoPair:
            "Could not auto-discover the upload token. Scan 'beam setup --pair-qr' instead."
        case let .serverError(statusCode, message):
            message.isEmpty ? "Server returned HTTP \(statusCode)." : "HTTP \(statusCode): \(message)"
        case .invalidResponse:
            "Received an invalid response from the Beam server."
        case .emptyPayload:
            "Nothing to send."
        }
    }
}

private struct BeamAPIErrorPayload: Decodable {
    let error: String
}

private final class UploadProgressDelegate: NSObject, URLSessionTaskDelegate, Sendable {
    private let onProgress: OSAllocatedUnfairLock<(@Sendable (BeamUploadProgress) -> Void)?>

    init(onProgress: (@Sendable (BeamUploadProgress) -> Void)?) {
        self.onProgress = OSAllocatedUnfairLock(initialState: onProgress)
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didSendBodyData bytesSent: Int64,
        totalBytesSent: Int64,
        totalBytesExpectedToSend: Int64
    ) {
        let handler = onProgress.withLock { $0 }
        handler?(BeamUploadProgress(bytesSent: totalBytesSent, totalBytes: totalBytesExpectedToSend))
    }
}

/// HTTP client for communicating with the Beam Rust daemon over Tailscale HTTPS.
final class BeamClient: Sendable {
    private let configuration: URLSessionConfiguration

    init(configuration: URLSessionConfiguration? = nil) {
        if let configuration {
            self.configuration = configuration
        } else {
            let cfg = URLSessionConfiguration.ephemeral
            cfg.timeoutIntervalForRequest = 60
            cfg.timeoutIntervalForResource = 600
            cfg.waitsForConnectivity = false
            self.configuration = cfg
        }
    }

    func fetchStatus(baseURL: URL, token: String?) async throws -> BeamStatus {
        let url = endpoint(baseURL, path: "/api/status")
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 8
        if let token, !token.isEmpty {
            request.setValue(token, forHTTPHeaderField: "X-Beam-Token")
        }
        let data = try await performDataRequest(request)
        return try JSONDecoder().decode(BeamStatus.self, from: data)
    }

    func pair(input: BeamPairingInput) async throws -> BeamTarget {
        let status = try await fetchStatus(baseURL: input.baseURL, token: input.token)
        let resolvedToken: String
        if let explicit = input.token, !explicit.isEmpty {
            resolvedToken = explicit
        } else if let discovered = status.token, !discovered.isEmpty {
            resolvedToken = discovered
        } else {
            throw BeamClientError.missingTokenForAutoPair
        }
        let resolvedName: String
        if let explicitName = input.name, !explicitName.isEmpty {
            resolvedName = explicitName
        } else {
            resolvedName = status.host
        }
        return BeamTarget(name: resolvedName, baseURL: input.baseURL, token: resolvedToken)
    }

    func fetchRecent(target: BeamTarget) async throws -> [BeamRecentItem] {
        var request = URLRequest(url: endpoint(target.baseURL, path: "/api/recent"))
        request.httpMethod = "GET"
        request.setValue(target.token, forHTTPHeaderField: "X-Beam-Token")
        let data = try await performDataRequest(request)
        return try JSONDecoder().decode([BeamRecentItem].self, from: data)
    }

    func fetchOutbox(target: BeamTarget) async throws -> [BeamOutboxItem] {
        var request = URLRequest(url: endpoint(target.baseURL, path: "/api/outbox"))
        request.httpMethod = "GET"
        request.setValue(target.token, forHTTPHeaderField: "X-Beam-Token")
        let data = try await performDataRequest(request)
        return try JSONDecoder().decode([BeamOutboxItem].self, from: data)
    }

    func deleteOutbox(target: BeamTarget, id: String) async throws {
        var request = URLRequest(url: endpoint(target.baseURL, path: "/api/outbox/\(encodePathSegment(id))"))
        request.httpMethod = "DELETE"
        request.setValue(target.token, forHTTPHeaderField: "X-Beam-Token")
        _ = try await performDataRequest(request)
    }

    func downloadOutboxFile(target: BeamTarget, item: BeamOutboxItem) async throws -> URL {
        var components = URLComponents(url: endpoint(target.baseURL, path: "/outbox/\(encodePathSegment(item.id))"), resolvingAgainstBaseURL: false)
        components?.queryItems = [URLQueryItem(name: "token", value: target.token)]
        guard let url = components?.url else {
            throw BeamClientError.invalidResponse
        }
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.setValue(target.token, forHTTPHeaderField: "X-Beam-Token")

        let session = URLSession(configuration: configuration)
        defer { session.finishTasksAndInvalidate() }
        let (tempURL, response) = try await session.download(for: request)
        guard let http = response as? HTTPURLResponse else {
            try? FileManager.default.removeItem(at: tempURL)
            throw BeamClientError.invalidResponse
        }
        guard (200 ..< 300).contains(http.statusCode) else {
            try? FileManager.default.removeItem(at: tempURL)
            throw mapHTTPError(statusCode: http.statusCode, data: Data())
        }

        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("beam-download-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let safeName = item.filename.isEmpty ? "download.bin" : item.filename
        let dest = dir.appendingPathComponent(safeName)
        try? FileManager.default.removeItem(at: dest)
        try FileManager.default.moveItem(at: tempURL, to: dest)
        return dest
    }

    @discardableResult
    func sendText(_ text: String, to target: BeamTarget) async throws -> BeamUploadResponse {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw BeamClientError.emptyPayload
        }
        var request = URLRequest(url: endpoint(target.baseURL, path: "/api/text"))
        request.httpMethod = "POST"
        request.setValue(target.token, forHTTPHeaderField: "X-Beam-Token")
        request.setValue("text/plain; charset=utf-8", forHTTPHeaderField: "Content-Type")
        request.httpBody = Data(trimmed.utf8)

        let data = try await performDataRequest(request)
        return try JSONDecoder().decode(BeamUploadResponse.self, from: data)
    }

    @discardableResult
    func uploadFiles(
        _ files: [MultipartFilePart],
        to target: BeamTarget,
        onProgress: (@Sendable (BeamUploadProgress) -> Void)? = nil
    ) async throws -> BeamUploadResponse {
        guard !files.isEmpty else {
            throw BeamClientError.emptyPayload
        }

        let delegate = UploadProgressDelegate(onProgress: onProgress)
        let session = URLSession(configuration: configuration, delegate: delegate, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }

        var request = URLRequest(url: endpoint(target.baseURL, path: "/beam"))
        request.httpMethod = "POST"
        request.setValue(target.token, forHTTPHeaderField: "X-Beam-Token")

        let data: Data
        let response: URLResponse

        if files.count == 1 {
            let file = files[0]
            request.setValue(file.contentType, forHTTPHeaderField: "Content-Type")
            let encodedName = MultipartWriter.percentEncodeRFC5987(file.filename)
            request.setValue(encodedName, forHTTPHeaderField: "X-Filename")
            (data, response) = try await session.upload(for: request, fromFile: file.fileURL)
        } else {
            let multipart = try MultipartWriter.write(files: files)
            defer { multipart.cleanup() }
            request.setValue(multipart.contentType, forHTTPHeaderField: "Content-Type")
            (data, response) = try await session.upload(for: request, fromFile: multipart.fileURL)
        }

        try validateHTTPResponse(response, data: data)
        return try JSONDecoder().decode(BeamUploadResponse.self, from: data)
    }

    private func performDataRequest(_ request: URLRequest) async throws -> Data {
        let session = URLSession(configuration: configuration)
        defer { session.finishTasksAndInvalidate() }
        let (data, response) = try await session.data(for: request)
        try validateHTTPResponse(response, data: data)
        return data
    }

    private func validateHTTPResponse(_ response: URLResponse, data: Data) throws {
        guard let http = response as? HTTPURLResponse else {
            throw BeamClientError.invalidResponse
        }
        guard (200 ..< 300).contains(http.statusCode) else {
            throw mapHTTPError(statusCode: http.statusCode, data: data)
        }
    }

    private func mapHTTPError(statusCode: Int, data: Data) -> BeamClientError {
        if statusCode == 401 {
            return .unauthorized
        }
        if statusCode == 403 {
            return .forbidden
        }
        let message = (try? JSONDecoder().decode(BeamAPIErrorPayload.self, from: data).error) ?? ""
        return .serverError(statusCode: statusCode, message: message)
    }

    private func endpoint(_ baseURL: URL, path: String) -> URL {
        guard var components = URLComponents(url: baseURL, resolvingAgainstBaseURL: false) else {
            return baseURL.appendingPathComponent(path)
        }
        components.path = path
        components.query = nil
        components.fragment = nil
        return components.url ?? baseURL
    }

    private func encodePathSegment(_ raw: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return raw.addingPercentEncoding(withAllowedCharacters: allowed) ?? raw
    }
}
