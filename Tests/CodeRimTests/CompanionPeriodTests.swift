import CodeRimShared
import CSQLite
import Foundation
import XCTest
@testable import CodeRim

@MainActor
final class CompanionPeriodTests: XCTestCase {
    private func projected(_ store: UsageStore) throws -> CompanionLocalUsage {
        try XCTUnwrap(CompanionSnapshotPublisher.localUsage(store, calculatedAt: store.localPeriods?.asOf))
    }

    func testYesterdayCannotBePublishedAsTodayAfterRefreshOrReadFailure() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        let store = fixture.store
        await store.refresh()
        let refresh = try XCTUnwrap(store.lastSourceRefreshAt)
        let current = try projected(store)
        XCTAssertEqual(current.totals["today"]?.totalTokens, 0)
        XCTAssertEqual(current.totals["all-time"]?.totalTokens, 117)
        XCTAssertLessThanOrEqual(current.periodsAsOf, refresh)
        XCTAssertEqual(current.evaluated(at: refresh).state, .ready)

        let beforeMidnight = fixture.midnight.addingTimeInterval(-1)
        await store.recalculateVisiblePeriods(now: beforeMidnight)
        let yesterday = try projected(store)
        XCTAssertEqual(yesterday.periodsAsOf, beforeMidnight)
        XCTAssertEqual(yesterday.updatedAt, refresh)
        XCTAssertEqual(yesterday.totals["today"]?.totalTokens, 117)
        XCTAssertEqual(yesterday.evaluated(at: refresh).state, .stale)

        var db: OpaquePointer?
        XCTAssertEqual(sqlite3_open_v2(fixture.database.path, &db, SQLITE_OPEN_READWRITE, nil), SQLITE_OK)
        defer { sqlite3_close(db) }
        XCTAssertEqual(sqlite3_exec(db, "DROP TABLE usage_events", nil, nil, nil), SQLITE_OK)
        await store.recalculateVisiblePeriods()
        let failed = try projected(store)
        XCTAssertEqual(failed.state, .stale)
        XCTAssertEqual(failed.periodsAsOf, beforeMidnight)
        XCTAssertEqual(failed.updatedAt, refresh)
        XCTAssertEqual(failed.totals, yesterday.totals)
    }

    func testUnchangedTotalsKeepTheLatestSuccessfulCalendarAndSourceAge() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        let store = fixture.store
        await store.refresh()
        let refresh = try XCTUnwrap(store.lastSourceRefreshAt)
        var other = Calendar.current
        other.timeZone = try XCTUnwrap(TimeZone(identifier: other.timeZone.identifier == "Asia/Seoul"
            ? "America/New_York" : "Asia/Seoul"))
        await store.recalculateVisiblePeriods(now: refresh, calendar: other)
        let first = store.snapshot
        let later = refresh.addingTimeInterval(0.01)
        await store.recalculateVisiblePeriods(now: later, calendar: other)
        let local = try projected(store)
        XCTAssertEqual(store.snapshot, first)
        XCTAssertEqual(local.periodsAsOf, later)
        XCTAssertEqual(local.updatedAt, refresh)
        XCTAssertEqual(local.timeZoneIdentifier, other.timeZone.identifier)
        XCTAssertEqual(local.evaluated(at: later, calendar: other).state, .ready)
        XCTAssertEqual(local.evaluated(at: later).state, .stale)
        await store.rebuildStatistics()
        XCTAssertEqual(try projected(store).timeZoneIdentifier, Calendar.current.timeZone.identifier)
        await store.clearLocalHistory()
        XCTAssertEqual(try projected(store).totals["all-time"]?.totalTokens, 0)
    }

    func testHistoryKeepsCalculationZoneInBothProjectionPaths() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        await fixture.store.refresh()
        let today = try XCTUnwrap(fixture.store.analyticsSnapshot(for: .today))
        XCTAssertEqual(today.quality, .unavailable)
        XCTAssertNil(CompanionSnapshotPublisher.history(today))
        for range: AnalyticsRange in [.sevenDays, .thirtyDays] {
            await fixture.store.refreshAnalytics(range: range)
            let snapshot = try XCTUnwrap(fixture.store.analyticsSnapshot(for: range))
            XCTAssertEqual(fixture.store.analyticsCalendars[range]?.timeZone, Calendar.current.timeZone)
            XCTAssertEqual(snapshot.buckets.count, range == .sevenDays ? 7 : 30)
            let zone = Calendar.current.timeZone.identifier == "Asia/Seoul" ? "America/New_York" : "Asia/Seoul"
            let exported = try XCTUnwrap(CompanionSnapshotPublisher.history(snapshot, timeZoneIdentifier: zone))
            XCTAssertEqual(exported.timeZoneIdentifier, zone)
            XCTAssertEqual(exported.totalTokens, snapshot.usage.totalTokens)
            XCTAssertEqual(exported.evaluated(at: snapshot.through).state, .stale)
        }
    }

    @MainActor
    private struct Fixture {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let midnight = Calendar.current.startOfDay(for: Date())
        let database: URL
        let store: UsageStore

        init() throws {
            let sources = root.appendingPathComponent("projects")
            try FileManager.default.createDirectory(at: sources, withIntermediateDirectories: true)
            let stamp = midnight.addingTimeInterval(-30).formatted(.iso8601)
            let row = """
            {"type":"assistant","timestamp":"\(stamp)","sessionId":"fixture","message":{"id":"fixture","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":100,"output_tokens":17}}}
            """
            try Data((row + "\n").utf8).write(to: sources.appendingPathComponent("session.jsonl"))
            database = root.appendingPathComponent("Claude.sqlite")
            let collector = CodexUsageCollector(database: try SQLiteDatabase(url: database),
                                                roots: [sources], provider: .claude)
            store = UsageStore(provider: .claude, automaticallyRefresh: false, collector: collector)
        }

        func remove() { try? FileManager.default.removeItem(at: root) }
    }
}
