import Foundation
import os
import XCTest
@testable import Beam

private final class MockURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (URLRequest) throws -> (HTTPURLResponse, Data)

    private static let handlerLock = OSAllocatedUnfairLock<Handler?>(initialState: nil)

    static func setHandler(_ handler: Handler?) {
        handlerLock.withLock { $0 = handler }
    }

    override class func canInit(with request: URLRequest) -> Bool {
        true
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    override func startLoading() {
        guard let handler = Self.handlerLock.withLock({ $0 }) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        do {
            let (response, data) = try handler(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

final class BeamClientTests: XCTestCase {
    private func makeClient() -> BeamClient {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.protocolClasses = [MockURLProtocol.self]
        return BeamClient(configuration: cfg)
    }

    private static func makeResponse(url: URL, status: Int) -> HTTPURLResponse {
        HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: nil)!
    }

    override func tearDown() {
        MockURLProtocol.setHandler(nil)
        super.tearDown()
    }

    func testAutoPairDiscoversTokenAndHostFromStatus() async throws {
        MockURLProtocol.setHandler { request in
            XCTAssertEqual(request.url?.path, "/api/status")
            let json = """
            {"ok":true,"host":"workbox","port":8771,"url":"https://workbox.ts.net:8771","token":"autotok999","beam_url":"https://workbox.ts.net:8771/beam/autotok999","save_dir":"/home/alice/Downloads","recent_count":0,"outbox_count":0}
            """
            return (Self.makeResponse(url: request.url!, status: 200), Data(json.utf8))
        }

        let client = makeClient()
        let input = try BeamTarget.parsePairingInput("https://workbox.ts.net:8771/")
        let target = try await client.pair(input: input)
        XCTAssertEqual(target.name, "workbox")
        XCTAssertEqual(target.token, "autotok999")
    }

    func testSingleFileUploadSendsBeamTokenAndFilenameHeader() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("beam-client-single-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("photo.jpg")
        try Data([0xFF, 0xD8, 0xFF, 0xE0]).write(to: fileURL)

        MockURLProtocol.setHandler { request in
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(request.url?.path, "/beam")
            XCTAssertEqual(request.value(forHTTPHeaderField: "X-Beam-Token"), "tok-abc")
            XCTAssertEqual(request.value(forHTTPHeaderField: "X-Filename"), "my%20photo.jpg")
            XCTAssertEqual(request.value(forHTTPHeaderField: "Content-Type"), "image/jpeg")
            let body = #"{"ok":true,"count":1,"files":[{"filename":"my photo.jpg","size":4,"kind":"photo"}]}"#
            return (Self.makeResponse(url: request.url!, status: 200), Data(body.utf8))
        }

        let client = makeClient()
        let target = BeamTarget(name: "box", baseURL: URL(string: "https://box.ts.net:8771")!, token: "tok-abc")
        let res = try await client.uploadFiles(
            [MultipartFilePart(fileURL: fileURL, filename: "my photo.jpg", contentType: "image/jpeg", size: 4)],
            to: target
        )
        XCTAssertTrue(res.ok)
        XCTAssertEqual(res.count, 1)
    }

    func testMultipleFileUploadUsesMultipart() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("beam-client-multi-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let f1 = dir.appendingPathComponent("1.png")
        let f2 = dir.appendingPathComponent("2.png")
        try Data("one".utf8).write(to: f1)
        try Data("two".utf8).write(to: f2)

        MockURLProtocol.setHandler { request in
            XCTAssertEqual(request.url?.path, "/beam")
            let ct = request.value(forHTTPHeaderField: "Content-Type") ?? ""
            XCTAssertTrue(ct.hasPrefix("multipart/form-data; boundary="))
            let body = #"{"ok":true,"count":2,"files":[{"filename":"1.png","size":3,"kind":"photo"},{"filename":"2.png","size":3,"kind":"photo"}]}"#
            return (Self.makeResponse(url: request.url!, status: 200), Data(body.utf8))
        }

        let client = makeClient()
        let target = BeamTarget(name: "box", baseURL: URL(string: "https://box.ts.net:8771")!, token: "tok-abc")
        let res = try await client.uploadFiles(
            [
                MultipartFilePart(fileURL: f1, filename: "1.png", contentType: "image/png", size: 3),
                MultipartFilePart(fileURL: f2, filename: "2.png", contentType: "image/png", size: 3)
            ],
            to: target
        )
        XCTAssertEqual(res.count, 2)
    }

    func testSendTextMapsUnauthorizedAndForbiddenErrors() async {
        let target = BeamTarget(name: "box", baseURL: URL(string: "https://box.ts.net:8771")!, token: "bad")
        let client = makeClient()

        MockURLProtocol.setHandler { request in
            (Self.makeResponse(url: request.url!, status: 401), Data(#"{"error":"unauthorized"}"#.utf8))
        }
        do {
            _ = try await client.sendText("https://example.com", to: target)
            XCTFail("expected unauthorized error")
        } catch {
            XCTAssertEqual(error as? BeamClientError, .unauthorized)
        }

        MockURLProtocol.setHandler { request in
            (Self.makeResponse(url: request.url!, status: 403), Data(#"{"error":"forbidden"}"#.utf8))
        }
        do {
            _ = try await client.sendText("https://example.com", to: target)
            XCTFail("expected forbidden error")
        } catch {
            XCTAssertEqual(error as? BeamClientError, .forbidden)
        }
    }
}
