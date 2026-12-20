import Foundation

enum RawHTTPWireError: LocalizedError, Equatable, Sendable {
    case malformedResponse
    case invalidStatusCode

    var errorDescription: String? {
        switch self {
        case .malformedResponse:
            "Received a malformed HTTP response over Wi-Fi Aware."
        case .invalidStatusCode:
            "Received an invalid HTTP status code over Wi-Fi Aware."
        }
    }
}

/// Pure HTTP/1.1 request framing and response parsing for streaming over raw TCP (Wi-Fi Aware NDP).
enum RawHTTPWire {
    static func buildSingleFileRequestHeader(
        filename: String,
        contentType: String,
        contentLength: Int64,
        token: String
    ) -> Data {
        let encodedName = MultipartWriter.percentEncodeRFC5987(filename)
        let lines = [
            "POST /beam HTTP/1.1",
            "Host: beam.local",
            "X-Beam-Token: \(token)",
            "X-Filename: \(encodedName)",
            "Content-Type: \(contentType)",
            "Content-Length: \(contentLength)",
            "Connection: close",
            "",
            ""
        ]
        return Data(lines.joined(separator: "\r\n").utf8)
    }

    static func buildMultipartRequestHeader(
        contentType: String,
        contentLength: Int64,
        token: String
    ) -> Data {
        let lines = [
            "POST /beam HTTP/1.1",
            "Host: beam.local",
            "X-Beam-Token: \(token)",
            "Content-Type: \(contentType)",
            "Content-Length: \(contentLength)",
            "Connection: close",
            "",
            ""
        ]
        return Data(lines.joined(separator: "\r\n").utf8)
    }

    static func buildTextRequest(text: String, token: String) -> Data {
        let body = Data(text.utf8)
        let lines = [
            "POST /api/text HTTP/1.1",
            "Host: beam.local",
            "X-Beam-Token: \(token)",
            "Content-Type: text/plain; charset=utf-8",
            "Content-Length: \(body.count)",
            "Connection: close",
            "",
            ""
        ]
        var data = Data(lines.joined(separator: "\r\n").utf8)
        data.append(body)
        return data
    }

    static func parseResponse(_ raw: Data) throws -> (statusCode: Int, body: Data) {
        let separator = Data("\r\n\r\n".utf8)
        guard let range = raw.range(of: separator) else {
            throw RawHTTPWireError.malformedResponse
        }
        let headerData = raw[..<range.lowerBound]
        let bodyData = raw[range.upperBound...]
        guard let headerString = String(data: headerData, encoding: .utf8),
              let statusLine = headerString.components(separatedBy: "\r\n").first else {
            throw RawHTTPWireError.malformedResponse
        }
        let parts = statusLine.split(separator: " ")
        guard parts.count >= 2,
              parts[0].hasPrefix("HTTP/1."),
              let statusCode = Int(parts[1]),
              (100 ... 599).contains(statusCode) else {
            throw RawHTTPWireError.invalidStatusCode
        }
        return (statusCode, Data(bodyData))
    }
}
