import XCTest
@testable import CodeRim

final class NotchUsageArchiveTests: XCTestCase {
    private var suite = ""
    private var defaults: UserDefaults!

    override func setUpWithError() throws {
        suite = "notch-archive-\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    }

    override func tearDownWithError() throws {
        defaults.removePersistentDomain(forName: suite)
    }

    private func reading(_ id: String, fetchedAt: Date) -> (snapshot: ProviderSnapshot, fetchedAt: Date) {
        let snapshot = ProviderSnapshot(
            id: id, displayName: id.capitalized, glyph: .third,
            fidelity: .official, status: .ok,
            windows: [LimitWindow(id: "w", label: "W", usedFraction: 0.4)],
            headlineID: "w"
        )
        return (snapshot, fetchedAt)
    }

    /// The regression this exists for: every provider fetch calls `save`, and a
    /// write to `UserDefaults.standard` posts `didChangeNotification` app-wide —
    /// which `AccountLimitStore` reacts to by re-publishing, which re-fetched
    /// the notch, which called `save` again. An unchanged `save` must not write.
    func testAnUnchangedSaveDoesNotTouchDefaults() {
        let archive = UsageArchive(defaults: defaults)
        let now = Date()
        archive.save(["codex": reading("codex", fetchedAt: now)])
        let first = defaults.data(forKey: "notchLastGoodReadings")
        XCTAssertNotNil(first)

        // Same readings, same timestamps → identical bytes → no write.
        archive.save(["codex": reading("codex", fetchedAt: now)])
        XCTAssertEqual(defaults.data(forKey: "notchLastGoodReadings"), first)
    }

    /// Dictionary iteration order is unstable; the byte compare must survive it.
    func testKeyOrderDoesNotDefeatTheDedup() {
        let archive = UsageArchive(defaults: defaults)
        let now = Date()
        archive.save(["codex": reading("codex", fetchedAt: now),
                      "claude": reading("claude", fetchedAt: now)])
        let first = defaults.data(forKey: "notchLastGoodReadings")

        archive.save(["claude": reading("claude", fetchedAt: now),
                      "codex": reading("codex", fetchedAt: now)])
        XCTAssertEqual(defaults.data(forKey: "notchLastGoodReadings"), first)
    }

    func testAChangedReadingIsWritten() {
        let archive = UsageArchive(defaults: defaults)
        archive.save(["codex": reading("codex", fetchedAt: Date())])
        let first = defaults.data(forKey: "notchLastGoodReadings")

        archive.save(["codex": reading("codex", fetchedAt: Date().addingTimeInterval(120)),
                      "claude": reading("claude", fetchedAt: Date())])
        XCTAssertNotEqual(defaults.data(forKey: "notchLastGoodReadings"), first)
        XCTAssertEqual(archive.load().count, 2)
    }

    func testOwnedRestoreUsesTheSameSnapshotAndOwner() throws {
        let archive = UsageArchive(defaults: defaults), now = Date()
        archive.save(["codex": reading("codex", fetchedAt: now)], owners: ["codex": "owner-a"])
        let owned = try XCTUnwrap(archive.loadOwned()["codex"])
        XCTAssertEqual(owned.accountIdentity, "owner-a")
        XCTAssertEqual(owned.snapshot.accountIdentity, owned.accountIdentity)
        XCTAssertEqual(owned.fetchedAt, now)
        archive.save(["codex": reading("codex", fetchedAt: now)])
        XCTAssertNil(archive.loadOwned()["codex"]?.accountIdentity)
    }

    func testLaunchArchiveUsesReplacedPreferencesAndRejectsOneInvalidReading() throws {
        let archive = UsageArchive(defaults: defaults)
        let interval = Date(timeIntervalSinceReferenceDate: 60.125)
        archive.save(["codex": reading("codex", fetchedAt: interval)], owners: ["codex": "first"])
        let launch = archive.restore()
        XCTAssertEqual(launch.readings["codex"]?.snapshot.accountIdentity, "first")

        let secondWriter = UsageArchive(defaults: try XCTUnwrap(UserDefaults(suiteName: suite)))
        secondWriter.save(["claude": reading("claude", fetchedAt: interval)], owners: ["claude": "second"])
        let restored = archive.restore(reusing: launch)
        XCTAssertEqual(Set(restored.readings.keys), ["claude"])
        XCTAssertEqual(restored.readings["claude"]?.snapshot.accountIdentity, "second")
        XCTAssertEqual(restored.readings["claude"]?.snapshot.glyph, .claude)
        XCTAssertEqual(restored.readings["claude"]?.fetchedAt, interval)

        let key = "notchLastGoodReadings"
        let bytes = try XCTUnwrap(defaults.data(forKey: key))
        let malformed = Data(bytes.dropLast()) + Data(",{}]".utf8)
        defaults.set(malformed, forKey: key)
        XCTAssertTrue(archive.restore(reusing: restored).readings.isEmpty)
        XCTAssertEqual(defaults.data(forKey: key), malformed)
        // Codable requires keyed objects for both entries and window values.
        let positional = [
            #"[["codex","test","third","official",null,null,10,[]]]"#,
            #"[{"id":"codex","displayName":"test","glyph":"third","fidelity":"official","fetchedAt":2,"windows":[["id",null,"name",null,0.25,null,null,null,null]]}]"#
        ]
        for json in positional {
            defaults.set(Data(json.utf8), forKey: key)
            XCTAssertTrue(archive.load().isEmpty)
        }
        archive.forget("claude")
        XCTAssertEqual(defaults.data(forKey: key), Data("[]".utf8))
    }

}
