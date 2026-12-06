import Foundation
import XCTest
@testable import Beam

@MainActor
final class BeamStoreTests: XCTestCase {
    private var suiteName = ""
    private var defaults: UserDefaults!

    override func setUp() {
        super.setUp()
        suiteName = "com.perkelelabs.beam.tests.\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suiteName)!
    }

    override func tearDown() {
        defaults.removePersistentDomain(forName: suiteName)
        defaults = nil
        super.tearDown()
    }

    func testUpsertDeduplicatesByBaseURLAndPersistsDefault() {
        let store = BeamStore(userDefaults: defaults)
        XCTAssertTrue(store.targets.isEmpty)
        XCTAssertTrue(store.autoSendInShareSheet)

        let first = store.upsert(
            BeamTarget(name: "alpha", baseURL: URL(string: "https://alpha.example.ts.net:8771/")!, token: "tok1")
        )
        XCTAssertEqual(store.targets.count, 1)
        XCTAssertEqual(store.defaultTarget?.id, first.id)

        // Updating same host with new token updates in place instead of duplicating.
        let updated = store.upsert(
            BeamTarget(name: "alpha-renamed", baseURL: URL(string: "https://alpha.example.ts.net:8771")!, token: "tok2")
        )
        XCTAssertEqual(store.targets.count, 1)
        XCTAssertEqual(updated.id, first.id)
        XCTAssertEqual(store.defaultTarget?.token, "tok2")
        XCTAssertEqual(store.defaultTarget?.name, "alpha-renamed")
    }

    func testRemoveDefaultFallsBackToRemainingTarget() {
        let store = BeamStore(userDefaults: defaults)
        let a = store.upsert(BeamTarget(name: "a", baseURL: URL(string: "https://a.ts.net:8771")!, token: "t1"))
        let b = store.upsert(BeamTarget(name: "b", baseURL: URL(string: "https://b.ts.net:8771")!, token: "t2"))
        XCTAssertEqual(store.defaultTarget?.id, b.id)

        store.removeTarget(b.id)
        XCTAssertEqual(store.targets.count, 1)
        XCTAssertEqual(store.defaultTarget?.id, a.id)

        store.setAutoSendInShareSheet(false)
        let reloaded = BeamStore(userDefaults: defaults)
        XCTAssertFalse(reloaded.autoSendInShareSheet)
        XCTAssertEqual(reloaded.defaultTarget?.id, a.id)
    }
}
