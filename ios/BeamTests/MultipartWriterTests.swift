import Foundation
import XCTest
@testable import Beam

final class MultipartWriterTests: XCTestCase {
    func testStreamsMultipleFilesWithRFC5987FilenamesAndBinaryIntegrity() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("beam-mp-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileA = dir.appendingPathComponent("a.jpg")
        let bytesA = Data([0xFF, 0xD8, 0xFF, 0xE0, 0x01, 0x02, 0x03])
        try bytesA.write(to: fileA)

        let fileB = dir.appendingPathComponent("b.png")
        let bytesB = Data("hello-utf8-content".utf8)
        try bytesB.write(to: fileB)

        let output = try MultipartWriter.write(
            files: [
                MultipartFilePart(fileURL: fileA, filename: "Kesäkuva 1.jpg", contentType: "image/jpeg", size: Int64(bytesA.count)),
                MultipartFilePart(fileURL: fileB, filename: "note;test.png", contentType: "image/png", size: Int64(bytesB.count))
            ],
            boundary: "TestBoundary123",
            directory: dir
        )
        defer { output.cleanup() }

        XCTAssertEqual(output.contentType, "multipart/form-data; boundary=TestBoundary123")
        let payload = try Data(contentsOf: output.fileURL)
        XCTAssertEqual(Int64(payload.count), output.byteCount)

        let latin = String(data: payload, encoding: .isoLatin1)!
        XCTAssertTrue(latin.contains("--TestBoundary123\r\n"))
        XCTAssertTrue(latin.contains("filename=\"Kes_kuva 1.jpg\""))
        XCTAssertTrue(latin.contains("filename*=UTF-8''Kes%C3%A4kuva%201.jpg"))
        XCTAssertTrue(latin.contains("filename=\"note_test.png\""))
        XCTAssertTrue(latin.contains("Content-Type: image/jpeg\r\n\r\n"))
        XCTAssertTrue(latin.contains("hello-utf8-content\r\n"))
        XCTAssertTrue(latin.hasSuffix("--TestBoundary123--\r\n"))
        XCTAssertNotNil(payload.range(of: bytesA))
    }
}
