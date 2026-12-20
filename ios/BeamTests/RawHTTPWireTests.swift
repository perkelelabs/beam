import Foundation
import XCTest
@testable import Beam

final class RawHTTPWireTests: XCTestCase {
    func testBuildsSingleFileAndMultipartHeaders() {
        let single = String(
            data: RawHTTPWire.buildSingleFileRequestHeader(
                filename: "Kesä kuva.jpg",
                contentType: "image/jpeg",
                contentLength: 1234,
                token: "tok123"
            ),
            encoding: .utf8
        )!
        XCTAssertTrue(single.hasPrefix("POST /beam HTTP/1.1\r\n"))
        XCTAssertTrue(single.contains("X-Beam-Token: tok123\r\n"))
        XCTAssertTrue(single.contains("X-Filename: Kes%C3%A4%20kuva.jpg\r\n"))
        XCTAssertTrue(single.contains("Content-Type: image/jpeg\r\n"))
        XCTAssertTrue(single.contains("Content-Length: 1234\r\n"))
        XCTAssertTrue(single.hasSuffix("\r\n\r\n"))

        let mp = String(
            data: RawHTTPWire.buildMultipartRequestHeader(
                contentType: "multipart/form-data; boundary=B1",
                contentLength: 99,
                token: "tok123"
            ),
            encoding: .utf8
        )!
        XCTAssertTrue(mp.contains("Content-Type: multipart/form-data; boundary=B1\r\n"))
        XCTAssertTrue(mp.contains("Content-Length: 99\r\n"))
    }

    func testBuildsTextRequest() {
        let req = String(
            data: RawHTTPWire.buildTextRequest(text: "https://example.com", token: "tok123"),
            encoding: .utf8
        )!
        XCTAssertTrue(req.hasPrefix("POST /api/text HTTP/1.1\r\n"))
        XCTAssertTrue(req.contains("Content-Length: 19\r\n"))
        XCTAssertTrue(req.hasSuffix("\r\n\r\nhttps://example.com"))
    }

    func testParsesHTTPResponsesAndRejectsMalformed() throws {
        let okRaw = Data("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true}".utf8)
        let ok = try RawHTTPWire.parseResponse(okRaw)
        XCTAssertEqual(ok.statusCode, 200)
        XCTAssertEqual(String(data: ok.body, encoding: .utf8), "{\"ok\":true}")

        let errRaw = Data("HTTP/1.1 401 Unauthorized\r\n\r\n{\"error\":\"unauthorized\"}".utf8)
        let err = try RawHTTPWire.parseResponse(errRaw)
        XCTAssertEqual(err.statusCode, 401)

        XCTAssertThrowsError(try RawHTTPWire.parseResponse(Data("not-http".utf8)))
        XCTAssertThrowsError(try RawHTTPWire.parseResponse(Data("HTTP/1.1 abc\r\n\r\n".utf8)))
    }
}
