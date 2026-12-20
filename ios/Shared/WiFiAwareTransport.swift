import Foundation

#if canImport(WiFiAware)
import Network
import WiFiAware

@available(iOS 26.0, *)
extension WASubscribableService {
    static var beamService: WASubscribableService? {
        allServices[WiFiAwareTransport.serviceName]
    }
}

enum WiFiAwareError: LocalizedError, Sendable {
    case unsupported
    case notPaired
    case peerNotFound
    case serviceUnavailable

    var errorDescription: String? {
        switch self {
        case .unsupported:
            "Wi-Fi Aware is not supported on this device."
        case .notPaired:
            "No Wi-Fi Aware host is paired yet."
        case .peerNotFound:
            "Paired Wi-Fi Aware host is not nearby."
        case .serviceUnavailable:
            "Wi-Fi Aware service _beam._tcp is not configured."
        }
    }
}

/// Streams HTTP/1.1 Beam requests directly over an iOS 26 Wi-Fi Aware (NAN) TCP connection.
enum WiFiAwareTransport {
    static let serviceName = "_beam._tcp"
    private static let chunkSize = 64 * 1024

    static var isSupportedOnDevice: Bool {
        if #available(iOS 26.0, *) {
            return WACapabilities.supportedFeatures.contains(.wifiAware)
                && WASubscribableService.beamService != nil
        }
        return false
    }

    @available(iOS 26.0, *)
    static func uploadFiles(
        _ files: [MultipartFilePart],
        to target: BeamTarget,
        timeoutSeconds: Double = 2.5,
        onProgress: (@Sendable (BeamUploadProgress) -> Void)? = nil
    ) async throws -> BeamUploadResponse {
        guard !files.isEmpty else {
            throw BeamClientError.emptyPayload
        }
        let endpoint = try await discoverEndpoint(
            matchingDeviceID: target.wifiAwareDeviceID,
            timeoutSeconds: timeoutSeconds
        )

        let connection = NetworkConnection(
            to: endpoint,
            using: .parameters {
                TCP()
            }
            .wifiAware { $0.performanceMode = .bulk }
        )

        let responseData: Data
        if files.count == 1 {
            let file = files[0]
            let header = RawHTTPWire.buildSingleFileRequestHeader(
                filename: file.filename,
                contentType: file.contentType,
                contentLength: file.size,
                token: target.token
            )
            try await connection.send(header)
            try await streamFile(file.fileURL, totalBytes: file.size, over: connection, onProgress: onProgress)
            responseData = try await readAllResponse(from: connection)
        } else {
            let multipart = try MultipartWriter.write(files: files)
            defer { multipart.cleanup() }
            let header = RawHTTPWire.buildMultipartRequestHeader(
                contentType: multipart.contentType,
                contentLength: multipart.byteCount,
                token: target.token
            )
            try await connection.send(header)
            try await streamFile(multipart.fileURL, totalBytes: multipart.byteCount, over: connection, onProgress: onProgress)
            responseData = try await readAllResponse(from: connection)
        }

        let (statusCode, body) = try RawHTTPWire.parseResponse(responseData)
        return try decodeUploadResponse(statusCode: statusCode, body: body)
    }

    @available(iOS 26.0, *)
    static func sendText(
        _ text: String,
        to target: BeamTarget,
        timeoutSeconds: Double = 2.5
    ) async throws -> BeamUploadResponse {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw BeamClientError.emptyPayload
        }
        let endpoint = try await discoverEndpoint(
            matchingDeviceID: target.wifiAwareDeviceID,
            timeoutSeconds: timeoutSeconds
        )

        let connection = NetworkConnection(
            to: endpoint,
            using: .parameters {
                TCP()
            }
            .wifiAware { $0.performanceMode = .bulk }
        )

        let payload = RawHTTPWire.buildTextRequest(text: trimmed, token: target.token)
        try await connection.send(payload)
        let responseData = try await readAllResponse(from: connection)
        let (statusCode, body) = try RawHTTPWire.parseResponse(responseData)
        return try decodeUploadResponse(statusCode: statusCode, body: body)
    }

    @available(iOS 26.0, *)
    private static func discoverEndpoint(
        matchingDeviceID: String?,
        timeoutSeconds: Double
    ) async throws -> WAEndpoint {
        guard WACapabilities.supportedFeatures.contains(.wifiAware) else {
            throw WiFiAwareError.unsupported
        }
        guard let service = WASubscribableService.beamService else {
            throw WiFiAwareError.serviceUnavailable
        }

        let browser = NetworkBrowser(
            for: .wifiAware(.connecting(to: .allPairedDevices, from: service)),
            using: .applicationService.wifiAware { $0.performanceMode = .bulk }
        )

        return try await withThrowingTaskGroup(of: WAEndpoint?.self) { group in
            group.addTask {
                try await browser.run { endpoints in
                    if let targetID = matchingDeviceID, !targetID.isEmpty {
                        if let match = endpoints.first(where: { "\($0.device.id)" == targetID }) {
                            return .finish(match)
                        }
                    } else if let first = endpoints.first {
                        return .finish(first)
                    }
                    return .continue
                }
            }
            group.addTask {
                try await Task.sleep(for: .seconds(timeoutSeconds))
                return nil
            }
            defer { group.cancelAll() }

            if let first = try await group.next(), let endpoint = first {
                return endpoint
            }
            throw WiFiAwareError.peerNotFound
        }
    }

    @available(iOS 26.0, *)
    private static func streamFile(
        _ fileURL: URL,
        totalBytes: Int64,
        over connection: NetworkConnection<TCP>,
        onProgress: (@Sendable (BeamUploadProgress) -> Void)?
    ) async throws {
        let reader = try FileHandle(forReadingFrom: fileURL)
        defer { try? reader.close() }
        var sent: Int64 = 0

        while true {
            let chunk = try reader.read(upToCount: chunkSize) ?? Data()
            if chunk.isEmpty {
                break
            }
            try await connection.send(chunk)
            sent += Int64(chunk.count)
            onProgress?(BeamUploadProgress(bytesSent: sent, totalBytes: totalBytes))
        }
    }

    @available(iOS 26.0, *)
    private static func readAllResponse(from connection: NetworkConnection<TCP>) async throws -> Data {
        var collected = Data()
        let separator = Data("\r\n\r\n".utf8)
        for _ in 0 ..< 64 {
            do {
                let result = try await connection.receive(atLeast: 1, atMost: 16 * 1024)
                if result.content.isEmpty {
                    break
                }
                collected.append(result.content)
                if let sepRange = collected.range(of: separator) {
                    let headerText = String(data: collected[..<sepRange.lowerBound], encoding: .utf8) ?? ""
                    let bodyLen = collected.count - sepRange.upperBound
                    if let expectedLen = parseContentLength(headerText), bodyLen >= expectedLen {
                        break
                    }
                }
            } catch {
                if !collected.isEmpty {
                    break
                }
                throw error
            }
        }
        return collected
    }

    private static func parseContentLength(_ header: String) -> Int? {
        for line in header.components(separatedBy: "\r\n") {
            let parts = line.split(separator: ":", maxSplits: 1)
            if parts.count == 2,
               parts[0].trimmingCharacters(in: .whitespaces).lowercased() == "content-length",
               let len = Int(parts[1].trimmingCharacters(in: .whitespaces)) {
                return len
            }
        }
        return nil
    }

    private static func decodeUploadResponse(statusCode: Int, body: Data) throws -> BeamUploadResponse {
        if statusCode == 401 {
            throw BeamClientError.unauthorized
        }
        if statusCode == 403 {
            throw BeamClientError.forbidden
        }
        guard (200 ..< 300).contains(statusCode) else {
            struct ErrPayload: Decodable { let error: String }
            let msg = (try? JSONDecoder().decode(ErrPayload.self, from: body).error) ?? ""
            throw BeamClientError.serverError(statusCode: statusCode, message: msg)
        }
        return try JSONDecoder().decode(BeamUploadResponse.self, from: body)
    }
}
#else
enum WiFiAwareTransport {
    static let serviceName = "_beam._tcp"
    static var isSupportedOnDevice: Bool { false }
}
#endif
