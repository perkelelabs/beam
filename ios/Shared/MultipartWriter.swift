import Foundation

/// Metadata describing a single file staged on disk for streaming upload.
struct MultipartFilePart: Sendable, Equatable {
    let fileURL: URL
    let filename: String
    let contentType: String
    let size: Int64
}

/// Streams multiple staged files into a temporary `multipart/form-data` file on disk
/// using fixed 64 KB chunks so large uploads stay well within iOS Share Extension memory limits.
enum MultipartWriter {
    private static let chunkSize = 64 * 1024

    struct Output: Sendable {
        let fileURL: URL
        let contentType: String
        let byteCount: Int64

        func cleanup() {
            try? FileManager.default.removeItem(at: fileURL)
        }
    }

    static func write(
        files: [MultipartFilePart],
        boundary: String = "BeamBoundary-\(UUID().uuidString.replacingOccurrences(of: "-", with: ""))",
        directory: URL = FileManager.default.temporaryDirectory
    ) throws -> Output {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let outputURL = directory.appendingPathComponent("beam-multipart-\(UUID().uuidString).tmp")
        guard FileManager.default.createFile(atPath: outputURL.path, contents: nil) else {
            throw CocoaError(.fileWriteUnknown)
        }

        do {
            let writer = try FileHandle(forWritingTo: outputURL)
            defer { try? writer.close() }
            var totalWritten: Int64 = 0

            func writeData(_ data: Data) throws {
                try writer.write(contentsOf: data)
                totalWritten += Int64(data.count)
            }

            for part in files {
                let asciiName = asciiFallbackFilename(part.filename)
                let encodedName = percentEncodeRFC5987(part.filename)
                let partHeader = [
                    "--\(boundary)",
                    "Content-Disposition: form-data; name=\"file\"; filename=\"\(asciiName)\"; filename*=UTF-8''\(encodedName)",
                    "Content-Type: \(part.contentType)",
                    "",
                    ""
                ].joined(separator: "\r\n")
                try writeData(Data(partHeader.utf8))

                let reader = try FileHandle(forReadingFrom: part.fileURL)
                defer { try? reader.close() }
                while true {
                    let chunk = try reader.read(upToCount: chunkSize) ?? Data()
                    if chunk.isEmpty {
                        break
                    }
                    try writeData(chunk)
                }

                try writeData(Data("\r\n".utf8))
            }

            try writeData(Data("--\(boundary)--\r\n".utf8))

            return Output(
                fileURL: outputURL,
                contentType: "multipart/form-data; boundary=\(boundary)",
                byteCount: totalWritten
            )
        } catch {
            try? FileManager.default.removeItem(at: outputURL)
            throw error
        }
    }

    static func asciiFallbackFilename(_ name: String) -> String {
        var result = String()
        result.reserveCapacity(name.utf8.count)
        for scalar in name.unicodeScalars {
            if scalar.isASCII && scalar.value >= 0x20 && scalar.value <= 0x7E
                && scalar != "\"" && scalar != "\\" && scalar != ";" {
                result.unicodeScalars.append(scalar)
            } else {
                result.append("_")
            }
        }
        return result.isEmpty ? "file.bin" : result
    }

    static func percentEncodeRFC5987(_ input: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-_.~")
        return input.addingPercentEncoding(withAllowedCharacters: allowed) ?? "file.bin"
    }
}
