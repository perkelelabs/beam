import Foundation
import XCTest
@testable import Beam

final class BeamTargetTests: XCTestCase {
    func testParsesBeamPairDeepLink() throws {
        let raw = "beam://pair?url=https%3A%2F%2Fbox.example.ts.net%3A8771&token=abc123def456&name=box"
        let input = try BeamTarget.parsePairingInput(raw)
        XCTAssertEqual(input.baseURL.absoluteString, "https://box.example.ts.net:8771")
        XCTAssertEqual(input.token, "abc123def456")
        XCTAssertEqual(input.name, "box")
    }

    func testParsesCanonicalBeamURLWithToken() throws {
        let input = try BeamTarget.parsePairingInput("https://box.example.ts.net:8771/beam/secret999")
        XCTAssertEqual(input.baseURL.absoluteString, "https://box.example.ts.net:8771")
        XCTAssertEqual(input.token, "secret999")
        XCTAssertNil(input.name)
    }

    func testParsesLegacyDropURLWithToken() throws {
        let input = try BeamTarget.parsePairingInput("https://box.example.ts.net:8771/drop/legacy123")
        XCTAssertEqual(input.baseURL.absoluteString, "https://box.example.ts.net:8771")
        XCTAssertEqual(input.token, "legacy123")
    }

    func testParsesBaseURLWithoutTokenForAutoPair() throws {
        let input = try BeamTarget.parsePairingInput("https://box.example.ts.net:8771/")
        XCTAssertEqual(input.baseURL.absoluteString, "https://box.example.ts.net:8771")
        XCTAssertNil(input.token)
    }

    func testParsesBareHostPortAsHTTPS() throws {
        let input = try BeamTarget.parsePairingInput("box.example.ts.net:8771")
        XCTAssertEqual(input.baseURL.absoluteString, "https://box.example.ts.net:8771")
        XCTAssertNil(input.token)
    }

    func testRejectsEmptyAndInvalidInputs() {
        XCTAssertThrowsError(try BeamTarget.parsePairingInput("   ")) { error in
            XCTAssertEqual(error as? BeamPairingError, .empty)
        }
        XCTAssertThrowsError(try BeamTarget.parsePairingInput("beam://wrong?url=https://a")) { error in
            XCTAssertEqual(error as? BeamPairingError, .invalidURL)
        }
        XCTAssertThrowsError(try BeamTarget.parsePairingInput("ftp://example.com")) { error in
            XCTAssertEqual(error as? BeamPairingError, .invalidURL)
        }
    }

    func testCodableBackwardCompatibilityAndWiFiAwareFields() throws {
        let legacyJSON = #"{"id":"00000000-0000-0000-0000-000000000001","name":"box","baseURL":"https://box.example.ts.net:8771/","token":"tok"}"#
        let decoded = try JSONDecoder().decode(BeamTarget.self, from: Data(legacyJSON.utf8))
        XCTAssertNil(decoded.wifiAwareDeviceID)
        XCTAssertNil(decoded.wifiAwareDeviceName)
        XCTAssertTrue(decoded.preferWiFiAware)

        var updated = decoded
        updated.wifiAwareDeviceID = "nan-dev-1"
        updated.wifiAwareDeviceName = "Linux Box"
        updated.preferWiFiAware = false
        let roundTrip = try JSONDecoder().decode(BeamTarget.self, from: JSONEncoder().encode(updated))
        XCTAssertEqual(roundTrip.wifiAwareDeviceID, "nan-dev-1")
        XCTAssertEqual(roundTrip.wifiAwareDeviceName, "Linux Box")
        XCTAssertFalse(roundTrip.preferWiFiAware)
    }

    func testParsesWireGuardHTTPPairingURLs() throws {
        let ipInput = try BeamTarget.parsePairingInput("http://10.99.0.2:8771")
        XCTAssertEqual(ipInput.baseURL.absoluteString, "http://10.99.0.2:8771")
        XCTAssertNil(ipInput.token)

        let wgHostInput = try BeamTarget.parsePairingInput("http://x.wg:8771")
        XCTAssertEqual(wgHostInput.baseURL.absoluteString, "http://x.wg:8771")
        XCTAssertNil(wgHostInput.token)

        let queryInput = try BeamTarget.parsePairingInput("http://10.99.0.2:8771/?token=tok123")
        XCTAssertEqual(queryInput.baseURL.absoluteString, "http://10.99.0.2:8771")
        XCTAssertEqual(queryInput.token, "tok123")

        let deepLink = try BeamTarget.parsePairingInput("beam://pair?url=http%3A%2F%2F10.99.0.2%3A8771&token=tok123&name=x")
        XCTAssertEqual(deepLink.baseURL.absoluteString, "http://10.99.0.2:8771")
        XCTAssertEqual(deepLink.token, "tok123")
        XCTAssertEqual(deepLink.name, "x")
    }

    func testNetworkTransportClassification() {
        let ts = BeamTarget(name: "box", baseURL: URL(string: "https://box.example.ts.net:8771")!, token: "tok")
        XCTAssertEqual(BeamTransportRouter.networkTransport(for: ts), .tailscale)

        let wgIP = BeamTarget(name: "x", baseURL: URL(string: "http://10.99.0.2:8771")!, token: "tok")
        XCTAssertEqual(BeamTransportRouter.networkTransport(for: wgIP), .direct)

        let wgDNS = BeamTarget(name: "x", baseURL: URL(string: "http://x.wg:8771")!, token: "tok")
        XCTAssertEqual(BeamTransportRouter.networkTransport(for: wgDNS), .direct)
    }
}
