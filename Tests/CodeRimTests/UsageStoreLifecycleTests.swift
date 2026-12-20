import AppKit
import CSQLite
import Foundation
import XCTest
import os
@testable import CodeRim

@MainActor
final class UsageStoreLifecycleTests: XCTestCase {
    func testRefreshUpdatesPreviouslyLoadedRanges() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        await fixture.store.refresh()
        for range in AnalyticsRange.allCases {
            await fixture.store.refreshAnalytics(range: range)
        }
        try fixture.write(output: 25)
        await fixture.store.refresh()
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 125)
        for range in AnalyticsRange.allCases {
            XCTAssertEqual(fixture.store.analyticsSnapshot(for: range)?.usage.totalTokens, 125,
                           "An open \(range.title) view must receive the new counters")
        }
    }

    func testClearAndRebuildDoNotRetainOldAnalyticsOrAffectAnotherProvider() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        await fixture.store.refresh()
        for range in AnalyticsRange.allCases {
            await fixture.store.refreshAnalytics(range: range)
        }
        let otherDB = try SQLiteDatabase(url: fixture.root.appendingPathComponent("Codex.sqlite"))
        let codexSources = fixture.root.appendingPathComponent("codex-sessions")
        try FileManager.default.createDirectory(at: codexSources, withIntermediateDirectories: true)
        let codexRow = """
        {"timestamp":"\(fixture.timestamp)","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":80,"cached_input_tokens":10,"output_tokens":20,"total_tokens":100},"last_token_usage":{"input_tokens":80,"cached_input_tokens":10,"output_tokens":20,"total_tokens":100}}}}
        """
        try Data((codexRow + "\n").utf8).write(to: codexSources.appendingPathComponent("session.jsonl"))
        let other = CodexUsageCollector(database: otherDB, roots: [codexSources])
        _ = try await other.refresh(weekStart: .monday)
        let otherBefore = try await other.cachedSnapshot(weekStart: .monday)
        XCTAssertEqual(otherBefore.allTime.totalTokens, 100)

        await fixture.store.clearLocalHistory()
        XCTAssertFalse(fixture.store.dataOperationFailed)
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 0)
        for range in AnalyticsRange.allCases {
            XCTAssertEqual(fixture.store.analyticsSnapshot(for: range)?.usage.totalTokens, 0,
                           "Cleared usage must not remain in cached \(range.title) analysis")
        }
        await fixture.store.rebuildStatistics()
        XCTAssertFalse(fixture.store.dataOperationFailed)
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 0)
        let otherAfter = try await other.cachedSnapshot(weekStart: .monday)
        XCTAssertEqual(otherBefore, otherAfter)
        XCTAssertTrue(FileManager.default.fileExists(atPath: fixture.source.path))
    }

    func testRebuildRefreshesEveryLoadedRange() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        await fixture.store.refresh()
        for range in AnalyticsRange.allCases {
            await fixture.store.refreshAnalytics(range: range)
        }
        try fixture.write(output: 30)
        await fixture.store.rebuildStatistics()
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 130)
        for range in AnalyticsRange.allCases {
            XCTAssertEqual(fixture.store.analyticsSnapshot(for: range)?.usage.totalTokens, 130)
        }
    }

    func testRebuildPreservesHistoryWhenSourcesAreMissingEmptyOrUnusable() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        await fixture.store.refresh()
        let url = fixture.root.appendingPathComponent("Claude.sqlite")
        let original = try SQLiteDatabase(url: url)
        let epoch = try await original.dataEpoch()
        for bytes in [nil, Data(), Data("{bad}\n".utf8)] as [Data?] {
            if let bytes { try bytes.write(to: fixture.source) }
            else { try FileManager.default.removeItem(at: fixture.source) }
            await fixture.store.rebuildStatistics()
            XCTAssertTrue(fixture.store.dataOperationFailed)
            XCTAssertEqual(fixture.store.dataOperationMessage, "Unable to rebuild statistics")
            XCTAssertEqual(fixture.store.snapshot.quality, .stale)
            let reopened = try SQLiteDatabase(url: url)
            let after = try await reopened.dataEpoch()
            let snapshot = try await reopened.usageSnapshot(now: Date(), calendar: .current, weekStart: .monday)
            XCTAssertEqual(after, epoch)
            XCTAssertEqual(snapshot.allTime.totalTokens, 110)
        }
        try fixture.write(output: 30)
        await fixture.store.rebuildStatistics()
        XCTAssertFalse(fixture.store.dataOperationFailed)
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 130)
        let next = try await original.dataEpoch()
        XCTAssertEqual(next, epoch + 1)
    }

    func testRebuildCancellationAfterFirstSourceRollsBackAllBatches() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        await fixture.store.refresh()
        let url = fixture.root.appendingPathComponent("Claude.sqlite")
        let original = try SQLiteDatabase(url: url)
        let epoch = try await original.dataEpoch()
        try fixture.write(output: 30)
        let second = fixture.sources.appendingPathComponent("z.jsonl")
        try Data("{}".utf8).write(to: second)
        do {
            _ = try await CodexUsageCollector.$afterSourceReadForTesting.withValue({ url, _ in
                if url == second { throw CancellationError() }
            }) {
                try await fixture.collector.rebuild(weekStart: .monday)
            }
            XCTFail("Expected the second source to abort the rebuild")
        } catch is CancellationError {}
        let reopened = try SQLiteDatabase(url: url)
        let after = try await reopened.dataEpoch()
        let snapshot = try await reopened.usageSnapshot(now: Date(), calendar: .current, weekStart: .monday)
        XCTAssertEqual(after, epoch)
        XCTAssertEqual(snapshot.allTime.totalTokens, 110)
        await fixture.store.rebuildStatistics()
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 130)
    }

    func testRebuildCommitsLastLineAcrossOverlappingReads() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        let first = try String(contentsOf: fixture.source, encoding: .utf8)
        let last = first.replacingOccurrences(of: "test-message", with: "last-message")
        let budget = 1_048_577
        func padding(_ size: Int) -> String {
            let suffix = "{}\n"
            return String(repeating: " ", count: size - suffix.utf8.count) + suffix
        }
        let input = first + padding(budget - 1024 - first.utf8.count) + padding(budget) + last
        try Data(input.utf8).write(to: fixture.source)
        let database = try SQLiteDatabase(url: fixture.root.appendingPathComponent("Claude.sqlite"))
        let collector = CodexUsageCollector(database: database, roots: [fixture.sources], provider: .claude,
                                            maximumBytesPerRefresh: Int64(budget * 2))
        let rebuilt = try await collector.rebuild(weekStart: .monday)
        XCTAssertFalse(rebuilt.hasMoreWork)
        XCTAssertEqual(rebuilt.snapshot.allTime.totalTokens, 220)
        let replay = try await collector.refresh(weekStart: .monday)
        XCTAssertEqual(replay.snapshot.allTime.totalTokens, 220)
    }

    func testRefreshQueuedDuringRebuildObservesLaterChangeToFirstSource() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        let store = fixture.store
        try await pauseAtSecondSource(fixture, rebuilding: true) { await store.refresh() }
        let refreshed = ContinuousClock.now + .seconds(5)
        while store.snapshot.allTime.totalTokens != 145 {
            guard ContinuousClock.now < refreshed else { return XCTFail("Dropped the queued refresh") }
            try await Task.sleep(for: .milliseconds(15))
        }
    }

    func testWeekChangeDuringCollectionUsesPersistedUsageOnly() async throws {
        for rebuilding in [true, false] {
            let fixture = try Fixture()
            defer { fixture.remove() }
            let store = fixture.store
            let calendar = Calendar.current
            let now = Date()
            let weekday = calendar.component(.weekday, from: now)
            // The most recent Sunday (Saturday on Sundays) belongs to only one of the two weeks.
            let offset = weekday == 1 ? -1 : 1 - weekday
            let date = try XCTUnwrap(calendar.date(byAdding: .day, value: offset, to: now))
            try fixture.write(output: 10, timestamp: date.formatted(.iso8601))
            try await pauseAtSecondSource(fixture, rebuilding: rebuilding) {
                fixture.defaults.set(1, forKey: "weekStart")
                await store.recalculateVisiblePeriods()
            }
            let expected: Int64 = weekday == 1 ? 0 : 110
            let deadline = ContinuousClock.now + .seconds(3)
            while store.snapshot.week.totalTokens != expected && store.snapshot.allTime.totalTokens == 110 {
                guard ContinuousClock.now < deadline else { return XCTFail("Week change was dropped") }
                try await Task.sleep(for: .milliseconds(15))
            }
            XCTAssertEqual(store.snapshot.week.totalTokens, expected)
            XCTAssertEqual(store.snapshot.allTime.totalTokens, 110, "Unexpected import during calendar update, rebuild = \(rebuilding)")
            await store.refresh()
            XCTAssertEqual(store.snapshot.allTime.totalTokens, 145)
        }
    }

    func testBudgetedRefreshFinishesAfterOneStableRotation() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        let collector = try await twoCachedSources(fixture)
        let first = try await collector.refresh(weekStart: .monday)
        XCTAssertTrue(first.hasMoreWork)
        let last = try await collector.refresh(weekStart: .monday)
        XCTAssertFalse(last.hasMoreWork)
        XCTAssertEqual(last.snapshot.allTime.totalTokens, 220)
        XCTAssertEqual(first.processedBytes + last.processedBytes, 0)

        // A later explicit refresh still checks the entire inventory.
        let restarted = try await collector.refresh(weekStart: .monday)
        XCTAssertTrue(restarted.hasMoreWork)
        let completed = try await collector.refresh(weekStart: .monday)
        XCTAssertFalse(completed.hasMoreWork)
    }

    func testBudgetedRefreshRevisitsAnEarlierSourceThatGrewBetweenPasses() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        let collector = try await twoCachedSources(fixture)
        let first = try await collector.refresh(weekStart: .monday)
        XCTAssertTrue(first.hasMoreWork)
        let line = try String(contentsOf: fixture.source, encoding: .utf8)
        let file = try FileHandle(forWritingTo: fixture.source)
        try file.seekToEnd()
        try file.write(contentsOf: Data(line.replacingOccurrences(of: "test-message", with: "new-message").utf8))
        try file.close()

        var next = try await collector.refresh(weekStart: .monday)
        XCTAssertTrue(next.hasMoreWork)
        for _ in 0..<6 where next.hasMoreWork {
            next = try await collector.refresh(weekStart: .monday)
        }
        XCTAssertFalse(next.hasMoreWork)
        XCTAssertEqual(next.snapshot.allTime.totalTokens, 330)
        XCTAssertEqual(next.snapshot.quality, .exact)
    }

    private func twoCachedSources(_ fixture: Fixture) async throws -> CodexUsageCollector {
        try fixture.write(output: 10)
        let first = try String(contentsOf: fixture.source, encoding: .utf8)
        let second = first.replacingOccurrences(of: "test-message", with: "other-message")
        try Data(second.utf8).write(to: fixture.sources.appendingPathComponent("z.jsonl"))
        let seed = try await fixture.collector.refresh(weekStart: .monday)
        XCTAssertFalse(seed.hasMoreWork)
        XCTAssertEqual(seed.snapshot.allTime.totalTokens, 220)
        let database = try SQLiteDatabase(url: fixture.root.appendingPathComponent("Claude.sqlite"))
        return CodexUsageCollector(database: database, roots: [fixture.sources], provider: .claude,
                                   maximumRefreshDuration: .zero)
    }

    func testSkippedSourceStaysPartialAcrossUnrelatedPass() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        let first = try String(contentsOf: fixture.source, encoding: .utf8)
        let second = first.replacingOccurrences(of: "test-message", with: "other-message")
        try Data(second.utf8).write(to: fixture.sources.appendingPathComponent("z.jsonl"))
        let database = try SQLiteDatabase(url: fixture.root.appendingPathComponent("Claude.sqlite"))
        // A zero time budget still allows the first source in each pass.
        let collector = CodexUsageCollector(database: database, roots: [fixture.sources], provider: .claude,
                                            maximumRefreshDuration: .zero)
        let skipped = try await CodexUsageCollector.$afterSourceReadForTesting.withValue({ _, _ in
            throw SourceReadError.sourceUnavailable
        }) {
            try await collector.refresh(weekStart: .monday)
        }
        XCTAssertTrue(skipped.hasMoreWork)
        XCTAssertEqual(skipped.snapshot.quality, .partial)
        let next = try await collector.refresh(weekStart: .monday)
        XCTAssertEqual(next.snapshot.allTime.totalTokens, 110)
        XCTAssertEqual(next.snapshot.quality, .partial)
        let cached = try await collector.cachedSnapshot(weekStart: .sunday)
        XCTAssertEqual(cached.quality, .partial)
        let retry = try await collector.refresh(weekStart: .monday)
        XCTAssertEqual(retry.snapshot.allTime.totalTokens, 220)
        XCTAssertEqual(retry.snapshot.quality, .exact)
    }

    func testSkippedSourceStaysPartialUntilLastChunkCommits() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        let first = try String(contentsOf: fixture.source, encoding: .utf8)
        let last = first.replacingOccurrences(of: "test-message", with: "last-message")
        let padding = String(repeating: " ", count: 256 * 1024 - first.utf8.count - 3) + "{}\n"
        try Data((first + padding + last).utf8).write(to: fixture.source)
        let database = try SQLiteDatabase(url: fixture.root.appendingPathComponent("Claude.sqlite"))
        let collector = CodexUsageCollector(database: database, roots: [fixture.sources], provider: .claude,
                                            maximumRefreshDuration: .zero)
        let skipped = try await CodexUsageCollector.$afterSourceReadForTesting.withValue({ _, _ in
            throw SourceReadError.sourceUnavailable
        }) {
            try await collector.refresh(weekStart: .monday)
        }
        XCTAssertEqual(skipped.snapshot.quality, .partial)
        let chunk = try await collector.refresh(weekStart: .monday)
        XCTAssertTrue(chunk.hasMoreWork)
        XCTAssertEqual(chunk.snapshot.allTime.totalTokens, 110)
        XCTAssertEqual(chunk.snapshot.quality, .partial)
        let end = try await collector.refresh(weekStart: .monday)
        XCTAssertEqual(end.snapshot.allTime.totalTokens, 220)
        XCTAssertEqual(end.snapshot.quality, .exact)
        let cached = try await collector.cachedSnapshot(weekStart: .sunday)
        XCTAssertEqual(cached.quality, .exact)
        let confirmation = try await collector.refresh(weekStart: .monday)
        XCTAssertFalse(confirmation.hasMoreWork)
        XCTAssertEqual(confirmation.snapshot.allTime.totalTokens, 220)
        XCTAssertEqual(confirmation.snapshot.quality, .exact)
    }

    func testCalendarChangeKeepsSkippedSourcePartialUntilSuccessfulRead() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        let store = fixture.store
        try fixture.write(output: 10)
        try await pauseAtSecondSource(fixture, rebuilding: false, skipSecond: true) {
            await store.recalculateVisiblePeriods()
        }
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 110)
        XCTAssertEqual(store.snapshot.quality, .partial)
        await store.recalculateVisiblePeriods()
        XCTAssertEqual(store.snapshot.quality, .partial)
        await store.refresh()
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 145)
        XCTAssertEqual(store.snapshot.quality, .exact)
    }

    private func pauseAtSecondSource(
        _ fixture: Fixture, rebuilding: Bool, skipSecond: Bool = false, queued: () async -> Void
    ) async throws {
        let second = fixture.sources.appendingPathComponent("z.jsonl")
        try Data("{}\n".utf8).write(to: second)
        let entered = OSAllocatedUnfairLock(initialState: false)
        let resume = DispatchSemaphore(value: 0)
        let store = fixture.store
        let operation = Task {
            await CodexUsageCollector.$afterSourceReadForTesting.withValue({ url, _ in
                if url == second, entered.withLock({ value in defer { value = true }; return !value }) {
                    guard resume.wait(timeout: .now() + 5) == .success else { throw CancellationError() }
                    if skipSecond { throw SourceReadError.sourceUnavailable }
                }
            }) {
                if rebuilding { await store.rebuildStatistics() } else { await store.refresh() }
            }
        }
        defer { resume.signal() }
        let deadline = ContinuousClock.now + .seconds(5)
        while !entered.withLock({ $0 }) {
            guard ContinuousClock.now < deadline else { return XCTFail("Second source was never read") }
            try await Task.sleep(for: .milliseconds(10))
        }
        try fixture.write(output: 45)
        await queued()
        resume.signal()
        await operation.value
        XCTAssertFalse(store.dataOperationFailed)
    }

    func testFailedMaintenanceKeepsCachedUsageAndReleasesMaintenanceState() async throws {
        for rebuilding in [false, true] {
            let fixture = try Fixture()
            defer { fixture.remove() }
            try fixture.write(output: 10)
            await fixture.store.refresh()
            let original = fixture.store.snapshot
            try fixture.dropUsageTable()
            if rebuilding { await fixture.store.rebuildStatistics() }
            else { await fixture.store.clearLocalHistory() }
            XCTAssertEqual(fixture.store.snapshot.allTime, original.allTime)
            XCTAssertEqual(fixture.store.snapshot.quality, .stale)
            XCTAssertTrue(fixture.store.dataOperationFailed)
            XCTAssertFalse(fixture.store.isMaintainingData)
            XCTAssertEqual(fixture.store.dataOperationMessage,
                           rebuilding ? "Unable to rebuild statistics" : "Unable to clear local history")
        }
    }

    func testCalendarRecalculationUpdatesLoadedAnalyticsWithoutReadingNewSourceBytes() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        await fixture.store.refresh()
        for range in AnalyticsRange.allCases {
            await fixture.store.refreshAnalytics(range: range)
        }
        // Simulate a refreshed DB from another window before a calendar/wake event.
        try fixture.write(output: 30)
        _ = try await fixture.collector.refresh(weekStart: .monday)
        try fixture.write(output: 60)
        await fixture.store.recalculateVisiblePeriods()
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 130)
        for range in AnalyticsRange.allCases {
            XCTAssertEqual(fixture.store.analyticsSnapshot(for: range)?.usage.totalTokens, 130)
        }
    }

    private final class WatcherDefaults: UserDefaults {
        var policyReads = 0

        override func string(forKey key: String) -> String? {
            guard key == "refreshMode" else { return super.string(forKey: key) }
            policyReads += 1
            return RefreshMode.automatic.rawValue
        }
    }

    func testStoppingDuringRefreshDoesNotReconfigureFileObservation() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 17)
        let defaults = try XCTUnwrap(WatcherDefaults(suiteName: fixture.defaultsDomain))
        let store = UsageStore(provider: .claude, automaticallyRefresh: false,
                               collector: fixture.collector, defaults: defaults)
        store.startAutomaticRefresh()
        defer { store.stopAutomaticRefresh() }
        var readsAtStop: Int?
        let observation = store.$isRefreshing.sink { refreshing in
            guard refreshing, readsAtStop == nil else { return }
            store.stopAutomaticRefresh()
            readsAtStop = defaults.policyReads
        }
        defer { observation.cancel() }

        await store.refresh()
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)
        let stopped = try XCTUnwrap(readsAtStop)
        XCTAssertEqual(defaults.policyReads, stopped)

        store.startAutomaticRefresh()
        await store.refresh()
        XCTAssertGreaterThan(defaults.policyReads, stopped)
    }

    func testFileChangesAfterStopAreIgnoredUntilObservationRestarts() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 17)
        fixture.defaults.set(RefreshMode.automatic.rawValue, forKey: "refreshMode")
        let store = fixture.store
        store.startAutomaticRefresh()
        defer { store.stopAutomaticRefresh() }
        let stop = store.$isRefreshing.sink { active in
            if active { store.stopAutomaticRefresh() }
        }
        await store.refresh()
        stop.cancel()
        let lastRead = try XCTUnwrap(store.lastSourceRefreshAt)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)

        try fixture.write(output: 456)
        // Allow both the file stream latency and the store debounce to elapse.
        try await Task.sleep(for: .milliseconds(1500))
        XCTAssertEqual(store.lastSourceRefreshAt, lastRead)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)

        store.startAutomaticRefresh()
        try await Task.sleep(for: .milliseconds(200))
        try fixture.write(output: 789)
        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(5)
        while store.lastSourceRefreshAt == lastRead || store.isRefreshing {
            guard clock.now < deadline else { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertNotEqual(store.lastSourceRefreshAt, lastRead)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 889)
    }

    func testRemovingObservedSessionRefreshesWithoutErasingUsage() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 17)
        fixture.defaults.set(RefreshMode.automatic.rawValue, forKey: "refreshMode")
        let store = fixture.store
        await store.refresh()
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)

        XCTAssertEqual(store.sourceCount, 1)
        store.startAutomaticRefresh()
        defer { store.stopAutomaticRefresh() }
        // Let setup events and the debounce settle before measuring the deletion.
        try await Task.sleep(for: .milliseconds(1500))
        XCTAssertFalse(store.isRefreshing)
        XCTAssertEqual(store.sourceCount, 1)
        let initial = try XCTUnwrap(store.lastSourceRefreshAt)
        try FileManager.default.removeItem(at: fixture.source)

        let clock = ContinuousClock()
        let deadline = clock.now + .seconds(5)
        while store.lastSourceRefreshAt == initial || store.isRefreshing {
            guard clock.now < deadline else { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertNotEqual(store.lastSourceRefreshAt, initial)
        XCTAssertFalse(store.isRefreshing)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)
        XCTAssertEqual(store.sourceCount, 0)
        let cached = try await fixture.collector.cachedSnapshot(weekStart: .monday)
        XCTAssertEqual(cached.allTime.totalTokens, 117)

        store.stopAutomaticRefresh()
        try fixture.write(output: 17)
        await store.refresh()
        XCTAssertEqual(store.sourceCount, 1)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)
        try fixture.write(output: 789)
        await store.refresh()
        XCTAssertEqual(store.sourceCount, 1)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 889)
    }

    func testManualWakeAndChangedRefreshPreferenceSurviveReopen() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 17)
        fixture.store.startAutomaticRefresh()
        defer { fixture.store.stopAutomaticRefresh() }
        let wakeCenter = NSWorkspace.shared.notificationCenter
        let clock = ContinuousClock()
        let manualDeadline = clock.now + .seconds(3)
        repeat {
            wakeCenter.post(name: NSWorkspace.didWakeNotification, object: nil)
            try await Task.sleep(for: .milliseconds(25))
        } while !fixture.store.hasLoadedSnapshot && clock.now < manualDeadline
        XCTAssertTrue(fixture.store.hasLoadedSnapshot)
        XCTAssertNil(fixture.store.lastSourceRefreshAt)
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 0)

        fixture.defaults.set(RefreshMode.oneMinute.rawValue, forKey: "refreshMode")
        NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: fixture.defaults)
        let changedDeadline = clock.now + .seconds(3)
        while fixture.store.isRefreshing || fixture.store.lastSourceRefreshAt == nil {
            if clock.now >= changedDeadline { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 117)
        fixture.store.stopAutomaticRefresh()

        let reopenedDefaults = try XCTUnwrap(UserDefaults(suiteName: fixture.defaultsDomain))
        let reopened = UsageStore(provider: .claude, automaticallyRefresh: false,
                                  collector: fixture.collector, defaults: reopenedDefaults)
        try fixture.write(output: 456)
        reopened.startAutomaticRefresh()
        defer { reopened.stopAutomaticRefresh() }
        let reopenedDeadline = clock.now + .seconds(3)
        repeat {
            wakeCenter.post(name: NSWorkspace.didWakeNotification, object: nil)
            try await Task.sleep(for: .milliseconds(25))
        } while !reopened.isRefreshing && reopened.lastSourceRefreshAt == nil && clock.now < reopenedDeadline
        while reopened.isRefreshing && clock.now < reopenedDeadline {
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertNotNil(reopened.lastSourceRefreshAt)
        XCTAssertEqual(reopened.snapshot.allTime.totalTokens, 556)
    }

    func testWeekChangeRecalculatesPersistedUsageWithoutImportingPendingRows() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        let domain = "dev.coderim.week-start-test." + UUID().uuidString
        let defaults = try XCTUnwrap(SplitWeekDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        defaults.set("manual", forKey: "refreshMode")
        defaults.set(1, forKey: "fixtureWeekStart")
        let store = UsageStore(provider: .claude, automaticallyRefresh: false,
                               collector: fixture.collector, defaults: defaults)
        store.startAutomaticRefresh()
        defer { store.stopAutomaticRefresh() }

        // On Sunday, Saturday belongs only to the Monday-based week. On other
        // days the most recent Sunday belongs only to the Sunday-based week.
        let calendar = Calendar.current
        let now = Date()
        let weekday = calendar.component(.weekday, from: now)
        let daysAgo = weekday == 1 ? 1 : weekday - 1
        let date = try XCTUnwrap(calendar.date(byAdding: .day, value: -daysAgo, to: now))
        try fixture.write(output: 17, timestamp: date.formatted(.iso8601))
        await store.refresh()
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)
        XCTAssertEqual(store.snapshot.week.totalTokens, weekday == 1 ? 0 : 117)
        let lastRead = try XCTUnwrap(store.lastSourceRefreshAt)

        try fixture.write(output: 456)
        defaults.set(2, forKey: "fixtureWeekStart")
        NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: defaults)
        let clock = ContinuousClock()
        let recalcDeadline = clock.now + .seconds(3)
        let mondayTotal: Int64 = weekday == 1 ? 117 : 0
        while store.snapshot.week.totalTokens != mondayTotal && clock.now < recalcDeadline {
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(store.snapshot.week.totalTokens, mondayTotal)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)
        XCTAssertEqual(store.lastSourceRefreshAt, lastRead)

        defaults.set("60", forKey: "refreshMode")
        NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: defaults)
        let scanDeadline = clock.now + .seconds(3)
        while (store.snapshot.allTime.totalTokens != 556 || store.isRefreshing) && clock.now < scanDeadline {
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 556)
        XCTAssertNotEqual(store.lastSourceRefreshAt, lastRead)
    }

    private final class SplitWeekDefaults: UserDefaults {
        override func object(forKey key: String) -> Any? {
            if key == "weekStart" { return 2 }
            return super.object(forKey: key)
        }

        override func integer(forKey key: String) -> Int {
            super.integer(forKey: key == "weekStart" ? "fixtureWeekStart" : key)
        }
    }

    func testCancelledFirstReadAndClearShareCollectorSetup() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 17)
        let collector = fixture.collector
        _ = try await collector.refresh(weekStart: .monday)
        let attempts = OSAllocatedUnfairLock(initialState: 0)
        let gate = DispatchSemaphore(value: 0)
        defer { gate.signal() }
        let store = UsageStore(provider: .claude, automaticallyRefresh: false, defaults: fixture.defaults) { _ in
            let first = attempts.withLock { $0 += 1; return $0 == 1 }
            if first, gate.wait(timeout: .now() + 5) != .success { throw CancellationError() }
            return collector
        }

        let history = Task { await store.refreshAnalytics(range: .thirtyDays) }
        let deadline = ContinuousClock.now + .seconds(5)
        while attempts.withLock({ $0 == 0 }) {
            guard ContinuousClock.now < deadline else { return XCTFail("Collector setup never started") }
            try await Task.sleep(for: .milliseconds(5))
        }
        history.cancel()
        // The main actor can release setup once the clear has suspended awaiting its collector.
        Task { @MainActor in gate.signal() }
        await store.clearLocalHistory()
        await history.value

        XCTAssertFalse(store.dataOperationFailed)
        XCTAssertEqual(store.analyticsSnapshot(for: .thirtyDays)?.usage.totalTokens, 0)
        XCTAssertEqual(attempts.withLock { $0 }, 1)
    }

    func testFailedCollectorSetupCanRetryAndReuseTheResult() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 17)
        let collector = fixture.collector
        let attempts = OSAllocatedUnfairLock(initialState: 0)
        let store = UsageStore(provider: .claude, automaticallyRefresh: false, defaults: fixture.defaults) { _ in
            if attempts.withLock({ $0 += 1; return $0 == 1 }) { throw CocoaError(.fileReadUnknown) }
            return collector
        }

        await store.refreshAnalytics(range: .thirtyDays)
        XCTAssertNil(store.analyticsSnapshot(for: .thirtyDays))
        await store.refresh()
        await store.refreshAnalytics(range: .thirtyDays)
        XCTAssertEqual(store.snapshot.allTime.totalTokens, 117)
        XCTAssertEqual(store.analyticsSnapshot(for: .thirtyDays)?.usage.totalTokens, 117)
        XCTAssertEqual(attempts.withLock { $0 }, 2)
    }

    func testConcurrentRequestsCannotRestoreClearedAnalysis() async throws {
        let fixture = try Fixture()
        defer { fixture.remove() }
        try fixture.write(output: 10)
        await fixture.store.refresh()
        let requests = (0..<20).map { index in
            Task { await fixture.store.refreshAnalytics(range: AnalyticsRange.allCases[index % AnalyticsRange.allCases.count]) }
        }
        await Task.yield()
        await fixture.store.clearLocalHistory()
        for request in requests { await request.value }
        XCTAssertFalse(fixture.store.isAnalyticsRefreshing)
        XCTAssertEqual(fixture.store.snapshot.allTime.totalTokens, 0)
        for range in AnalyticsRange.allCases {
            XCTAssertEqual(fixture.store.analyticsSnapshot(for: range)?.usage.totalTokens, 0)
        }
    }

    @MainActor
    private struct Fixture {
        let root: URL
        let sources: URL
        let source: URL
        let store: UsageStore
        let collector: CodexUsageCollector
        let defaults: UserDefaults
        let defaultsDomain: String
        let timestamp: String

        init() throws {
            root = FileManager.default.temporaryDirectory.appendingPathComponent("usage-lifecycle-\(UUID())")
            sources = root.appendingPathComponent("projects")
            source = sources.appendingPathComponent("session.jsonl")
            try FileManager.default.createDirectory(at: sources, withIntermediateDirectories: true)
            let database = try SQLiteDatabase(url: root.appendingPathComponent("Claude.sqlite"))
            collector = CodexUsageCollector(database: database, roots: [sources], provider: .claude)
            defaultsDomain = "dev.coderim.lifecycle-test.\(UUID())"
            defaults = try XCTUnwrap(UserDefaults(suiteName: defaultsDomain))
            defaults.set(RefreshMode.manual.rawValue, forKey: "refreshMode")
            store = UsageStore(provider: .claude, automaticallyRefresh: false,
                               collector: collector, defaults: defaults)
            timestamp = Date().formatted(.iso8601)
        }

        func write(output: Int, timestamp: String? = nil) throws {
            let row = """
            {"type":"assistant","timestamp":"\(timestamp ?? self.timestamp)","sessionId":"test-session","message":{"id":"test-message","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":100,"output_tokens":\(output)}}}
            """
            try Data((row + "\n").utf8).write(to: source)
        }

        func remove() {
            defaults.removePersistentDomain(forName: defaultsDomain)
            try? FileManager.default.removeItem(at: root)
        }

        func dropUsageTable() throws {
            var connection: OpaquePointer?
            let url = root.appendingPathComponent("Claude.sqlite")
            guard sqlite3_open_v2(url.path, &connection, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK else {
                if let connection { sqlite3_close(connection) }
                throw NSError(domain: "UsageStoreLifecycleTests", code: 1)
            }
            defer { sqlite3_close(connection) }
            XCTAssertEqual(sqlite3_exec(connection, "DROP TABLE usage_events", nil, nil, nil), SQLITE_OK)
        }
    }
}
