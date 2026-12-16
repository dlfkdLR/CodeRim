import CodeRimUsageCore
import CSQLite
import Darwin
import Foundation
import XCTest
@testable import CodeRim

final class SQLiteDatabaseTests: XCTestCase {
    func testPeriodTotalsKeepUnknownWritesLocalToTheAffectedWindows() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let db = try SQLiteDatabase(url: directory.appendingPathComponent("usage.sqlite"))
        let checkpoint = SourceCheckpoint.fresh(sourcePath: "period-fixture", fileIdentity: "1:2")
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(secondsFromGMT: 0))
        func day(_ month: Int, _ number: Int) throws -> Date {
            try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: month, day: number)))
        }
        let rows: [(Date, Int64, Int64?)] = try [
            (day(5, 30), 10, 2), (day(6, 2), 20, 5), (day(6, 8), 30, nil),
            (day(6, 12), 40, 7), (day(6, 13), 256, 10)
        ]
        let events = rows.enumerated().map { index, row in
            UsageEvent(eventKey: "period-\(index)", occurredAt: row.0, sessionID: nil, model: nil,
                       projectPath: nil, usage: TokenUsage(inputTokens: row.1, cachedInputTokens: 0,
                                                           cacheWriteInputTokens: row.2, outputTokens: 0),
                       sourcePath: checkpoint.sourcePath, sourcePosition: Int64(index))
        }
        try await db.commit(events: events, checkpoint: checkpoint, normalizationState: nil)
        let active = try await db.usageSnapshot(now: day(6, 12), calendar: calendar, weekStart: .monday)
        XCTAssertEqual([active.today, active.week, active.month, active.allTime].map(\.inputTokens), [40, 70, 90, 100])
        XCTAssertEqual([active.today, active.week, active.month, active.allTime].map(\.cacheWriteInputTokens),
                       [7, nil, nil, nil])
        let dormant = try await db.usageSnapshot(now: day(9, 21), calendar: calendar, weekStart: .monday)
        XCTAssertEqual([dormant.today, dormant.week, dormant.month], [.zero, .zero, .zero])
        XCTAssertEqual(dormant.allTime.inputTokens, 356)
        XCTAssertNil(dormant.allTime.cacheWriteInputTokens)
        XCTAssertEqual(dormant.updatedAt, try day(6, 13))
    }

    func testReadFailuresRollbackAfterSQLiteAndRowAggregationErrors() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("usage.sqlite"))
        let date = Date(timeIntervalSince1970: 1_800_000_000)
        let checkpoint = SourceCheckpoint.fresh(sourcePath: "overflow-fixture", fileIdentity: "1:2")
        let events = [Int64.max, 1].enumerated().map { index, input in
            UsageEvent(eventKey: "event-\(index)", occurredAt: date, sessionID: "session", model: "model",
                       projectPath: "project", usage: TokenUsage(inputTokens: input, cachedInputTokens: 0,
                                                                 cacheWriteInputTokens: 0, outputTokens: 0),
                       sourcePath: checkpoint.sourcePath, sourcePosition: Int64(index), pricingContext: .standard)
        }
        try await database.commit(events: events, checkpoint: checkpoint, normalizationState: nil)
        let calendar = Calendar(identifier: .gregorian)
        do {
            _ = try await database.analyticsSnapshot(range: .today, through: date, calendar: calendar)
            XCTFail("SQLite SUM overflow must fail the read")
        } catch SQLiteDatabaseError.step(let message) {
            XCTAssertFalse(message.isEmpty)
        }
        do {
            _ = try await database.usageSnapshot(now: date, calendar: calendar, weekStart: .monday)
            XCTFail("Row aggregation overflow must fail the read")
        } catch SQLiteDatabaseError.step(let message) {
            XCTAssertEqual(message, "token aggregate exceeds the supported range")
        }
        _ = try await database.clearLocalHistory(at: date.addingTimeInterval(1))
        let empty = try await database.usageSnapshot(now: date.addingTimeInterval(2), calendar: calendar,
                                                   weekStart: .monday)
        XCTAssertEqual(empty.allTime, .zero)
    }

    /// A database saved at schema 17 gains the partial-evidence table and keeps its usage.
    func testSchema17ReopenPreservesSavedUsage() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("usage.sqlite")
        try await writeSchemaRecoveryFixture(at: url)
        try executeRecoverySQL("DROP TABLE partial_evidence", at: url)
        try executeRecoverySQL("PRAGMA user_version = 17", at: url)

        let reopened = try SQLiteDatabase(url: url)
        let count = try await reopened.eventCount()
        let snapshot = try await reopened.usageSnapshot(
            now: Date(timeIntervalSince1970: 1_800_000_060),
            calendar: Calendar(identifier: .gregorian), weekStart: .monday
        )
        XCTAssertEqual(count, 1)
        XCTAssertEqual(snapshot.allTime, TokenUsage(inputTokens: 100, cachedInputTokens: 60, outputTokens: 35))
        XCTAssertEqual(snapshot.quality, .exact)
        XCTAssertEqual(try recoveryScalar("PRAGMA user_version", at: url), 18)
        XCTAssertEqual(try recoveryScalar("SELECT COUNT(*) FROM partial_evidence", at: url), 0)
        XCTAssertEqual(try recoveryScalar("SELECT committed_offset FROM parsing_state", at: url), 100)
    }

    func testFutureSchemaRejectionPreservesSavedUsage() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("usage.sqlite")
        try await writeSchemaRecoveryFixture(at: url)
        try executeRecoverySQL("PRAGMA user_version = 19", at: url)

        do {
            _ = try SQLiteDatabase(url: url)
            XCTFail("A newer usage schema must require an app update")
        } catch let SQLiteDatabaseError.unsupportedSchema(found, supported) {
            XCTAssertEqual(found, 19)
            XCTAssertEqual(supported, 18)
        }
        XCTAssertEqual(try recoveryScalar("PRAGMA user_version", at: url), 19)
        XCTAssertEqual(try recoveryScalar("SELECT COUNT(*) FROM usage_events", at: url), 1)
        XCTAssertEqual(try recoveryScalar("SELECT SUM(input_tokens + output_tokens) FROM usage_events", at: url), 135)
        XCTAssertEqual(try recoveryScalar("SELECT SUM(cached_input_tokens) FROM usage_events", at: url), 60)
        XCTAssertEqual(try recoveryScalar("SELECT committed_offset FROM parsing_state", at: url), 100)
    }

    func testNegativePersistedCounterRebaselinesWithoutChargingOrReplayingTheGap() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let sessions = directory.appendingPathComponent("sessions")
        try FileManager.default.createDirectory(at: sessions, withIntermediateDirectories: true)
        let source = sessions.appendingPathComponent("checkpoint.jsonl")
        let url = directory.appendingPathComponent("usage.sqlite")
        let now = try Date.ISO8601FormatStyle().parse("2026-11-24T11:00:00Z")
        let sessionID = UsageStorageIdentity.digest("checkpoint-recovery")
        func token(second: Int, cumulative: Int?) -> String {
            let timestamp = String(format: "2026-11-24T10:00:%02dZ", second)
            let counts = #"{"input_tokens":\#(cumulative ?? 5),"cached_input_tokens":0,"output_tokens":0}"#
            return #"{"type":"event_msg","timestamp":"\#(timestamp)","payload":{"type":"token_count","info":{"last_token_usage":\#(counts),"total_token_usage":\#(cumulative == nil ? "null" : counts)}}}"#
        }
        func append(_ rows: [String]) throws {
            let handle = try FileHandle(forWritingTo: source)
            defer { try? handle.close() }
            try handle.seekToEnd()
            try handle.write(contentsOf: Data((rows.joined(separator: "\n") + "\n").utf8))
        }
        func refresh(_ db: SQLiteDatabase) async throws -> UsageSnapshot {
            let collector = CodexUsageCollector(database: db, roots: [sessions])
            return try await collector.refresh(now: now, calendar: Calendar(identifier: .gregorian), weekStart: .monday).snapshot
        }
        try Data((#"{"type":"session_meta","payload":{"id":"checkpoint-recovery"}}"# + "\n").utf8).write(to: source)
        try append([token(second: 10, cumulative: 100)])
        let original = try SQLiteDatabase(url: url)
        let initial = try await refresh(original)
        XCTAssertEqual(initial.allTime.inputTokens, 100)
        try executeRecoverySQL("UPDATE session_counters SET input_tokens = -100", at: url)

        // A complete source can be skipped entirely on reopening. Its stored damage still affects quality.
        let untouched = try SQLiteDatabase(url: url)
        let beforeAppend = try await refresh(untouched)
        XCTAssertEqual(beforeAppend.allTime.inputTokens, 100)
        XCTAssertEqual(beforeAppend.quality, .partial)

        // Older, equal-time and partial observations can arrive together before a restart.
        try append([token(second: 9, cumulative: 110), token(second: 10, cumulative: 111),
                    token(second: 11, cumulative: nil)])
        let reopened = try SQLiteDatabase(url: url)
        let waiting = try await refresh(reopened)
        XCTAssertEqual(waiting.allTime.inputTokens, 100)
        XCTAssertEqual(waiting.quality, .partial)
        let damaged = try await reopened.normalizationState(for: sessionID)
        XCTAssertEqual(damaged.cumulativeHighWaterMark?.inputTokens, -100)
        XCTAssertEqual(damaged.lastObservedAt, try Date.ISO8601FormatStyle().parse("2026-11-24T10:00:10Z"))

        // A matching last/cumulative would usually be charged in full. After damage it is only a baseline.
        try append([token(second: 12, cumulative: 120)])
        let resumed = try SQLiteDatabase(url: url)
        let baseline = try await refresh(resumed)
        XCTAssertEqual(baseline.allTime.inputTokens, 100)
        XCTAssertEqual(baseline.quality, .partial)
        let repaired = try await resumed.normalizationState(for: sessionID)
        XCTAssertEqual(repaired.cumulativeHighWaterMark?.inputTokens, 120)
        XCTAssertEqual(try recoveryScalar("SELECT COUNT(*) FROM usage_events", at: url), 1)
        XCTAssertEqual(try recoveryScalar("SELECT COUNT(*) FROM partial_evidence", at: url), 1)

        try append([token(second: 13, cumulative: 127)])
        let final = try SQLiteDatabase(url: url)
        let increment = try await refresh(final)
        XCTAssertEqual(increment.allTime.inputTokens, 107)
        XCTAssertEqual(increment.quality, .partial)
        let repeated = try await refresh(final)
        XCTAssertEqual(repeated.allTime, increment.allTime)
        XCTAssertEqual(try recoveryScalar("SELECT COUNT(*) FROM usage_events", at: url), 2)
        XCTAssertEqual(try recoveryScalar("SELECT COUNT(*) FROM partial_evidence", at: url), 1)
    }

    private func writeSchemaRecoveryFixture(at url: URL) async throws {
        let database = try SQLiteDatabase(url: url)
        let checkpoint = SourceCheckpoint(
            sourcePath: "synthetic-source", fileIdentity: "1:2", generation: 0,
            committedOffset: 100, sessionID: "synthetic-session", inheritsHistory: false,
            model: nil, projectPath: nil
        )
        let usage = TokenUsage(inputTokens: 100, cachedInputTokens: 60, outputTokens: 35)
        let event = UsageEvent(
            eventKey: "synthetic-event", occurredAt: Date(timeIntervalSince1970: 1_800_000_000),
            sessionID: checkpoint.sessionID, model: nil, projectPath: nil, usage: usage,
            sourcePath: checkpoint.sourcePath, sourcePosition: 10
        )
        try await database.commit(events: [event], checkpoint: checkpoint,
                                  normalizationState: UsageNormalizationState(cumulativeHighWaterMark: usage, quality: .exact))
    }

    private func recoveryScalar(_ sql: String, at url: URL) throws -> Int64 {
        var connection: OpaquePointer?
        guard sqlite3_open_v2(url.path, &connection, SQLITE_OPEN_READONLY, nil) == SQLITE_OK,
              let connection else {
            if let connection { sqlite3_close(connection) }
            throw NSError(domain: "SchemaRecoveryTests", code: 2)
        }
        defer { sqlite3_close(connection) }
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(connection, sql, -1, &statement, nil) == SQLITE_OK,
              let statement else {
            throw NSError(domain: "SchemaRecoveryTests", code: 3)
        }
        defer { sqlite3_finalize(statement) }
        guard sqlite3_step(statement) == SQLITE_ROW else {
            throw NSError(domain: "SchemaRecoveryTests", code: 4)
        }
        return sqlite3_column_int64(statement, 0)
    }

    private func executeRecoverySQL(_ sql: String, at url: URL) throws {
        var connection: OpaquePointer?
        guard sqlite3_open_v2(url.path, &connection, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK,
              let connection else {
            if let connection { sqlite3_close(connection) }
            throw NSError(domain: "SchemaRecoveryTests", code: 5)
        }
        defer { sqlite3_close(connection) }
        guard sqlite3_exec(connection, sql, nil, nil, nil) == SQLITE_OK else {
            throw NSError(domain: "SchemaRecoveryTests", code: 6)
        }
    }

    func testMigrationReopenDuplicateInsertAndSnapshot() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("CodexMeter.sqlite")
        let database = try SQLiteDatabase(url: url)
        let checkpoint = SourceCheckpoint(
            sourcePath: "/fixture.jsonl",
            fileIdentity: "1:2",
            generation: 0,
            committedOffset: 100,
            sessionID: "session",
            inheritsHistory: false,
            model: "model",
            projectPath: "/project"
        )
        let date = Date(timeIntervalSince1970: 1_800_000_000)
        let event = UsageEvent(
            eventKey: "stable-event",
            occurredAt: date,
            sessionID: "session",
            model: "model",
            projectPath: "/project",
            usage: TokenUsage(inputTokens: 100, cachedInputTokens: 60, outputTokens: 20),
            sourcePath: checkpoint.sourcePath,
            sourcePosition: 10
        )
        let normalization = UsageNormalizationState(
            cumulativeHighWaterMark: event.usage,
            quality: .exact
        )

        try await database.commit(events: [event], checkpoint: checkpoint, normalizationState: normalization)
        try await database.commit(events: [event], checkpoint: checkpoint, normalizationState: normalization)
        let eventCount = try await database.eventCount()
        let savedCheckpoint = try await database.checkpoint(for: checkpoint.sourcePath)
        XCTAssertEqual(eventCount, 1)
        XCTAssertEqual(savedCheckpoint, checkpoint)

        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let snapshot = try await database.usageSnapshot(
            now: date.addingTimeInterval(60),
            calendar: calendar,
            weekStart: .monday
        )
        XCTAssertEqual(snapshot.allTime, event.usage)
        XCTAssertEqual(snapshot.quality, .exact)

        let reopened = try SQLiteDatabase(url: url)
        let reopenedEventCount = try await reopened.eventCount()
        let reopenedCutoff = try await reopened.importCutoff()
        XCTAssertEqual(reopenedEventCount, 1)
        XCTAssertNil(reopenedCutoff)
    }

    /// An inconsistent row used to fail the whole batch, roll back its checkpoint and fail again on every
    /// refresh. It is stored as its closest valid value instead, and the source moves on.
    func testInvalidEventIsStoredAsItsValidPartAndTheCheckpointAdvances() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let checkpoint = SourceCheckpoint.fresh(sourcePath: "/invalid", fileIdentity: "1:1")
        let invalid = UsageEvent(
            eventKey: "invalid",
            occurredAt: Date(),
            sessionID: nil,
            model: nil,
            projectPath: nil,
            usage: TokenUsage(inputTokens: 1, cachedInputTokens: 2, outputTokens: 0),
            sourcePath: checkpoint.sourcePath,
            sourcePosition: 0
        )

        try await database.commit(events: [invalid], checkpoint: checkpoint, normalizationState: nil)
        let eventCount = try await database.eventCount()
        let savedCheckpoint = try await database.checkpoint(for: checkpoint.sourcePath)
        XCTAssertEqual(eventCount, 1)
        XCTAssertNotNil(savedCheckpoint)
    }

    func testClearHistoryAfterClockRollbackKeepsTheLatestBoundaryOnReopen() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        for excludesMessages in [false, true] {
            let url = directory.appendingPathComponent(excludesMessages ? "claude.sqlite" : "codex.sqlite")
            let latest = Date(timeIntervalSince1970: 1_800_000_000.375)
            let initialEpoch: Int64
            do {
                let database = try SQLiteDatabase(url: url)
                initialEpoch = try await database.dataEpoch()
                for offset in [-600.0, 0, -0.125] {
                    _ = try await database.clearLocalHistory(
                        at: latest.addingTimeInterval(offset), preservesMessageExclusions: excludesMessages
                    )
                }
                try await database.rebuildStatistics()
            }
            let reopened = try SQLiteDatabase(url: url)
            let policy = try await reopened.importPolicy()
            XCTAssertEqual(policy.cutoff, latest)
            XCTAssertEqual(policy.dataEpoch, initialEpoch + 4)
        }
    }

    func testClearHistoryReplacesUnreadableWhitespaceInRestoredCutoff() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")
        let database = try SQLiteDatabase(url: url)
        try executeRecoverySQL("INSERT OR REPLACE INTO app_metadata VALUES('import_cutoff',' 1800000000.375 ')", at: url)
        let cutoff = Date(timeIntervalSince1970: 1_800_000_000.25)
        _ = try await database.clearLocalHistory(at: cutoff)
        let policy = try await database.importPolicy()
        XCTAssertEqual(policy.cutoff, cutoff)
    }

    func testClearHistoryPersistsCutoffAndRebuildPreservesIt() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let cutoff = Date(timeIntervalSince1970: 1_800_000_000)

        let compactionStatus = try await database.clearLocalHistory(at: cutoff)
        XCTAssertEqual(compactionStatus, .complete)
        let savedCutoff = try await database.importCutoff()
        XCTAssertEqual(savedCutoff, cutoff)
        try await database.rebuildStatistics()
        let cutoffAfterRebuild = try await database.importCutoff()
        XCTAssertEqual(cutoffAfterRebuild, cutoff)
    }

    func testDuplicateEventCannotRegressNormalizationCursor() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let checkpoint = SourceCheckpoint(
            sourcePath: "/fixture.jsonl",
            fileIdentity: "1:2",
            generation: 0,
            committedOffset: 100,
            sessionID: "session",
            inheritsHistory: false,
            model: nil,
            projectPath: nil
        )
        let event = UsageEvent(
            eventKey: "same-event",
            occurredAt: Date(timeIntervalSince1970: 1_800_000_100),
            sessionID: "session",
            model: nil,
            projectPath: nil,
            usage: TokenUsage(inputTokens: 150, cachedInputTokens: 90, outputTokens: 30),
            sourcePath: "source",
            sourcePosition: 10
        )
        let latest = UsageNormalizationState(
            cumulativeHighWaterMark: event.usage,
            lastObservedAt: event.occurredAt,
            quality: .exact
        )
        let stale = UsageNormalizationState(
            cumulativeHighWaterMark: TokenUsage(inputTokens: 100, cachedInputTokens: 60, outputTokens: 20),
            lastObservedAt: event.occurredAt.addingTimeInterval(-60),
            quality: .partial
        )

        try await database.commit(events: [event], checkpoint: checkpoint, normalizationState: latest)
        try await database.commit(events: [event], checkpoint: checkpoint, normalizationState: stale)

        let saved = try await database.normalizationState(for: "session")
        XCTAssertEqual(saved, latest)
    }

    func testMaintenanceEpochRejectsAnOlderInFlightScan() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let oldEpoch = try await database.dataEpoch()
        _ = try await database.clearLocalHistory(at: Date(timeIntervalSince1970: 1_800_000_000))
        let checkpoint = SourceCheckpoint.fresh(sourcePath: "/stale.jsonl", fileIdentity: "1:1")

        do {
            try await database.commit(
                events: [],
                checkpoint: checkpoint,
                normalizationState: nil,
                expectedEpoch: oldEpoch
            )
            XCTFail("Expected stale scan rejection")
        } catch SQLiteDatabaseError.staleScan {
            let savedCheckpoint = try await database.checkpoint(for: checkpoint.sourcePath)
            XCTAssertNil(savedCheckpoint)
        }
    }

    func testVersion2MigrationRebuildsDerivedAccountingAndPreservesCutoff() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")
        let database = try SQLiteDatabase(url: url)
        let cutoff = Date(timeIntervalSince1970: 1_799_999_000)
        _ = try await database.clearLocalHistory(at: cutoff)

        let rawSessionID = "raw-session-id"
        let checkpoint = SourceCheckpoint(
            sourcePath: "/Users/example/.codex/sessions/fixture.jsonl",
            fileIdentity: "1:2",
            generation: 0,
            committedOffset: 100,
            sessionID: rawSessionID,
            inheritsHistory: false,
            model: "private-model",
            projectPath: "/private/project"
        )
        let usage = TokenUsage(
            inputTokens: 100,
            cachedInputTokens: 60,
            cacheWriteInputTokens: 0,
            outputTokens: 20
        )
        let eventDate = Date(timeIntervalSince1970: 1_800_000_000)
        let event = UsageEvent(
            eventKey: "stable-event",
            occurredAt: eventDate,
            sessionID: rawSessionID,
            model: "private-model",
            projectPath: "/private/project",
            usage: usage,
            sourcePath: checkpoint.sourcePath,
            sourcePosition: 10
        )
        try await database.commit(
            events: [event],
            checkpoint: checkpoint,
            normalizationState: UsageNormalizationState(
                cumulativeHighWaterMark: usage,
                lastObservedAt: eventDate,
                quality: .exact
            )
        )
        try await database.prepareVersion2FixtureForTesting()

        let migrated = try SQLiteDatabase(url: url)
        let migratedCount = try await migrated.eventCount()
        let migratedCutoff = try await migrated.importCutoff()
        XCTAssertEqual(migratedCount, 0)
        XCTAssertEqual(migratedCutoff, cutoff)
        let snapshot = try await migrated.usageSnapshot(
            now: eventDate.addingTimeInterval(60),
            calendar: Calendar(identifier: .gregorian),
            weekStart: .monday
        )
        XCTAssertEqual(snapshot.allTime, .zero)

        let rawState = try await migrated.normalizationState(for: rawSessionID)
        XCTAssertEqual(rawState, .empty)
        let migratedCheckpoint = try await migrated.checkpoint(for: checkpoint.sourcePath)
        XCTAssertNil(migratedCheckpoint)
    }

    func testVersion11MigrationRebuildsDerivedAccountingAndPreservesCutoff() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")
        let rootUsage = TokenUsage(inputTokens: 100, cachedInputTokens: 60, outputTokens: 20)
        let inheritedUsage = TokenUsage(inputTokens: 5_000, cachedInputTokens: 4_000, outputTokens: 500)
        let occurredAt = Date(timeIntervalSince1970: 1_800_000_000)
        let cutoff = occurredAt.addingTimeInterval(-60)
        var previousEpoch: Int64 = 0

        do {
            let database = try SQLiteDatabase(url: url)
            _ = try await database.clearLocalHistory(at: cutoff)
            for (path, sessionID, inheritsHistory, usage) in [
                ("root-source", "root-session", false, rootUsage),
                ("child-source", "child-session", true, inheritedUsage)
            ] {
                let checkpoint = SourceCheckpoint(
                    sourcePath: path,
                    fileIdentity: path,
                    generation: 0,
                    committedOffset: 100,
                    sessionID: sessionID,
                    inheritsHistory: inheritsHistory,
                    model: nil,
                    projectPath: nil
                )
                let event = UsageEvent(
                    eventKey: path,
                    occurredAt: occurredAt,
                    sessionID: sessionID,
                    model: nil,
                    projectPath: nil,
                    usage: usage,
                    sourcePath: path,
                    sourcePosition: 10
                )
                try await database.commit(
                    events: [event],
                    checkpoint: checkpoint,
                    normalizationState: UsageNormalizationState(
                        cumulativeHighWaterMark: usage,
                        lastObservedAt: occurredAt,
                        quality: .exact
                    )
                )
            }
            previousEpoch = try await database.importPolicy().dataEpoch
            try await database.prepareVersion10FixtureForTesting()
        }

        let migrated = try SQLiteDatabase(url: url)
        let eventCount = try await migrated.eventCount()
        let rootCheckpoint = try await migrated.checkpoint(for: "root-source")
        let childCheckpoint = try await migrated.checkpoint(for: "child-source")
        let rootState = try await migrated.normalizationState(for: "root-session")
        let childState = try await migrated.normalizationState(for: "child-session")
        let policy = try await migrated.importPolicy()
        XCTAssertEqual(eventCount, 0)
        XCTAssertNil(rootCheckpoint)
        XCTAssertNil(childCheckpoint)
        XCTAssertEqual(rootState, .empty)
        XCTAssertEqual(childState, .empty)
        XCTAssertEqual(policy.cutoff, cutoff)
        XCTAssertGreaterThan(policy.dataEpoch, previousEpoch)
    }

    func testVersion15MigrationPreservesAccountingAndResetsDerivedCursors() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")
        let occurredAt = Date(timeIntervalSince1970: 1_800_000_000)
        let usage = TokenUsage(
            inputTokens: 100,
            cachedInputTokens: 60,
            cacheWriteInputTokens: 0,
            outputTokens: 20
        )
        let checkpoint = SourceCheckpoint(
            sourcePath: "/fixture.jsonl",
            fileIdentity: "1:2",
            generation: 0,
            committedOffset: 100,
            sessionID: "session",
            inheritsHistory: false,
            model: "gpt-5.6-sol",
            projectPath: "project-id"
        )
        var previousEpoch: Int64 = 0

        do {
            let database = try SQLiteDatabase(url: url)
            let event = UsageEvent(
                eventKey: "stable-event",
                occurredAt: occurredAt,
                sessionID: "session",
                model: "gpt-5.6-sol",
                projectPath: "project-id",
                usage: usage,
                sourcePath: checkpoint.sourcePath,
                sourcePosition: 10
            )
            try await database.commit(
                events: [event],
                checkpoint: checkpoint,
                normalizationState: UsageNormalizationState(
                    cumulativeHighWaterMark: usage,
                    lastObservedAt: occurredAt,
                    quality: .exact
                )
            )
            previousEpoch = try await database.dataEpoch()
            try await database.prepareVersion13FixtureForTesting()
        }

        let migrated = try SQLiteDatabase(url: url)
        let migratedEventCount = try await migrated.eventCount()
        let migratedEpoch = try await migrated.dataEpoch()
        let migratedCheckpoint = try await migrated.checkpoint(for: checkpoint.sourcePath)
        let migratedNormalizationState = try await migrated.normalizationState(for: "session")
        XCTAssertEqual(migratedEventCount, 1)
        XCTAssertGreaterThan(migratedEpoch, previousEpoch)
        XCTAssertEqual(migratedCheckpoint?.generation, 1)
        XCTAssertEqual(migratedCheckpoint?.committedOffset, 0)
        XCTAssertNil(migratedCheckpoint?.sessionID)
        XCTAssertEqual(migratedNormalizationState, .empty)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let snapshot = try await migrated.usageSnapshot(
            now: occurredAt.addingTimeInterval(60),
            calendar: calendar,
            weekStart: .monday
        )
        XCTAssertEqual(snapshot.allTime, usage)
        let analytics = try await migrated.analyticsSnapshot(
            range: .today,
            through: occurredAt.addingTimeInterval(60),
            calendar: calendar
        )
        XCTAssertFalse(try XCTUnwrap(analytics.models.first).hasUnknownPricingContext)
        XCTAssertNotNil(
            CostEstimator().estimate(
                analytics.models.map {
                    ModelTokenUsageSample(
                        modelID: $0.modelID ?? "unknown",
                        usage: $0.usage,
                        highContextUsage: $0.highContextUsage,
                        hasUnknownPricingContext: $0.hasUnknownPricingContext,
                        occurredAt: occurredAt
                    )
                }
            ).amountUSD
        )
    }

    func testVersion15MigrationKeepsMissingLegacyPartialHistoryConservative() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")
        let occurredAt = Date(timeIntervalSince1970: 1_800_000_000)
        let usage = TokenUsage(inputTokens: 100, cachedInputTokens: 50, outputTokens: 20)

        do {
            let database = try SQLiteDatabase(url: url)
            let checkpoint = SourceCheckpoint(
                sourcePath: "missing-source",
                fileIdentity: "missing-identity",
                generation: 0,
                committedOffset: 100,
                sessionID: "partial-session",
                inheritsHistory: false,
                model: nil,
                projectPath: nil
            )
            try await database.commit(
                events: [
                    UsageEvent(
                        eventKey: "partial-event",
                        occurredAt: occurredAt,
                        sessionID: "partial-session",
                        model: nil,
                        projectPath: nil,
                        usage: usage,
                        sourcePath: checkpoint.sourcePath,
                        sourcePosition: 10
                    )
                ],
                checkpoint: checkpoint,
                normalizationState: UsageNormalizationState(
                    cumulativeHighWaterMark: usage,
                    lastObservedAt: occurredAt,
                    quality: .partial
                )
            )
            try await database.prepareVersion14FixtureForTesting()
        }

        let migrated = try SQLiteDatabase(url: url)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let snapshot = try await migrated.usageSnapshot(
            now: occurredAt.addingTimeInterval(60),
            calendar: calendar,
            weekStart: .monday
        )
        XCTAssertEqual(snapshot.allTime, usage)
        XCTAssertEqual(snapshot.quality, .partial)
        let analytics = try await migrated.analyticsSnapshot(
            range: .today,
            through: occurredAt.addingTimeInterval(60),
            calendar: calendar
        )
        XCTAssertEqual(analytics.usage, usage)
        XCTAssertEqual(analytics.quality, .partial)
        let migratedEventCount = try await migrated.eventCount()
        XCTAssertEqual(migratedEventCount, 1)
    }

    func testDatabaseFilesUseOwnerOnlyPermissions() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")
        _ = try SQLiteDatabase(url: url)

        let directoryMode = try XCTUnwrap(
            FileManager.default.attributesOfItem(atPath: directory.path)[.posixPermissions] as? NSNumber
        ).intValue & 0o777
        let databaseMode = try XCTUnwrap(
            FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? NSNumber
        ).intValue & 0o777
        let startupLockMode = try XCTUnwrap(
            FileManager.default.attributesOfItem(atPath: url.path + ".startup.lock")[.posixPermissions] as? NSNumber
        ).intValue & 0o777
        let fingerprintKeyMode = try XCTUnwrap(
            FileManager.default.attributesOfItem(atPath: url.path + ".fingerprint-key")[.posixPermissions] as? NSNumber
        ).intValue & 0o777
        XCTAssertEqual(directoryMode, 0o700)
        XCTAssertEqual(databaseMode, 0o600)
        XCTAssertEqual(startupLockMode, 0o600)
        XCTAssertEqual(fingerprintKeyMode, 0o600)
    }

    func testPartialFingerprintKeyWriteDoesNotPreventRetry() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("usage.sqlite")
        let keyURL = URL(fileURLWithPath: url.path + ".fingerprint-key")

        XCTAssertThrowsError(try SQLiteDatabase.$beforeFingerprintKeyWriteForTesting.withValue({ descriptor in
            let partial = Data(repeating: 7, count: 8)
            let count = partial.withUnsafeBytes { Darwin.write(descriptor, $0.baseAddress!, $0.count) }
            XCTAssertEqual(count, partial.count)
            throw POSIXError(.ENOSPC)
        }) {
            try SQLiteDatabase(url: url)
        })
        XCTAssertFalse(FileManager.default.fileExists(atPath: keyURL.path))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: directory.path), ["usage.sqlite.startup.lock"])

        let database = try SQLiteDatabase(url: url)
        let key = await database.sourceFingerprintKey()
        XCTAssertEqual(key.count, 32)
        XCTAssertEqual(try Data(contentsOf: keyURL), key)
        let reopened = try SQLiteDatabase(url: url)
        let reopenedKey = await reopened.sourceFingerprintKey()
        XCTAssertEqual(reopenedKey, key)
    }

    func testInvalidExistingFingerprintKeyIsNeverRegenerated() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("usage.sqlite")
        let keyURL = URL(fileURLWithPath: url.path + ".fingerprint-key")
        let invalidKey = Data(repeating: 7, count: 8)
        try invalidKey.write(to: keyURL)

        XCTAssertThrowsError(try SQLiteDatabase(url: url))
        XCTAssertEqual(try Data(contentsOf: keyURL), invalidKey)
    }

    func testFingerprintKeyPublishNeverReplacesConcurrentKey() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("usage.sqlite")
        let keyURL = URL(fileURLWithPath: url.path + ".fingerprint-key")
        let concurrentKey = Data(repeating: 9, count: 32)

        XCTAssertThrowsError(try SQLiteDatabase.$beforeFingerprintKeyWriteForTesting.withValue({ _ in
            try concurrentKey.write(to: keyURL)
        }) {
            try SQLiteDatabase(url: url)
        })
        XCTAssertEqual(try Data(contentsOf: keyURL), concurrentKey)
        XCTAssertFalse(try FileManager.default.contentsOfDirectory(atPath: directory.path).contains { $0.hasSuffix(".tmp") })

        let database = try SQLiteDatabase(url: url)
        let key = await database.sourceFingerprintKey()
        XCTAssertEqual(key, concurrentKey)
    }

    func testFutureOnlyEventsDoNotMakeTheCurrentSnapshotLookAvailable() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let future = now.addingTimeInterval(3_600)
        let checkpoint = SourceCheckpoint(
            sourcePath: "/future.jsonl",
            fileIdentity: "1:1",
            generation: 0,
            committedOffset: 1,
            sessionID: "future-session",
            inheritsHistory: false,
            model: nil,
            projectPath: nil
        )
        let event = UsageEvent(
            eventKey: "future-event",
            occurredAt: future,
            sessionID: "future-session",
            model: nil,
            projectPath: nil,
            usage: TokenUsage(inputTokens: 100, cachedInputTokens: 50, outputTokens: 20),
            sourcePath: "future-source",
            sourcePosition: 0
        )
        try await database.commit(
            events: [event],
            checkpoint: checkpoint,
            normalizationState: UsageNormalizationState(
                cumulativeHighWaterMark: event.usage,
                lastObservedAt: future,
                quality: .exact
            )
        )

        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let snapshot = try await database.usageSnapshot(now: now, calendar: calendar, weekStart: .monday)
        XCTAssertEqual(snapshot.today, .zero)
        XCTAssertEqual(snapshot.week, .zero)
        XCTAssertEqual(snapshot.month, .zero)
        XCTAssertEqual(snapshot.allTime, .zero)
        XCTAssertNil(snapshot.updatedAt)
        XCTAssertEqual(snapshot.quality, .unavailable)
    }

    func testStaleNormalizationComputationRollsBackBeforeInsert() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let sessionID = "session"
        let initialCursor = UsageNormalizationState.empty
        let newerDate = Date(timeIntervalSince1970: 1_800_000_200)
        let newer = UsageNormalizationState(
            cumulativeHighWaterMark: TokenUsage(inputTokens: 200, cachedInputTokens: 100, outputTokens: 40),
            lastObservedAt: newerDate,
            quality: .exact
        )
        let stale = UsageNormalizationState(
            cumulativeHighWaterMark: TokenUsage(inputTokens: 150, cachedInputTokens: 75, outputTokens: 30),
            lastObservedAt: newerDate.addingTimeInterval(-50),
            quality: .exact
        )
        let newerCheckpoint = SourceCheckpoint(
            sourcePath: "/newer.jsonl", fileIdentity: "1:1", generation: 0, committedOffset: 10,
            sessionID: sessionID, inheritsHistory: false, model: nil, projectPath: nil
        )
        let staleCheckpoint = SourceCheckpoint(
            sourcePath: "/stale.jsonl", fileIdentity: "1:2", generation: 0, committedOffset: 10,
            sessionID: sessionID, inheritsHistory: false, model: nil, projectPath: nil
        )
        let newerEvent = UsageEvent(
            eventKey: "newer", occurredAt: newerDate, sessionID: sessionID, model: nil, projectPath: nil,
            usage: newer.cumulativeHighWaterMark!, sourcePath: "newer", sourcePosition: 0
        )
        let staleEvent = UsageEvent(
            eventKey: "stale", occurredAt: newerDate.addingTimeInterval(-50), sessionID: sessionID, model: nil, projectPath: nil,
            usage: TokenUsage(inputTokens: 150, cachedInputTokens: 75, outputTokens: 30), sourcePath: "stale", sourcePosition: 0
        )

        try await database.commit(
            events: [newerEvent], checkpoint: newerCheckpoint, normalizationState: newer,
            expectedNormalizationState: initialCursor
        )
        do {
            try await database.commit(
                events: [staleEvent], checkpoint: staleCheckpoint, normalizationState: stale,
                expectedNormalizationState: initialCursor
            )
            XCTFail("Expected stale cursor rejection")
        } catch SQLiteDatabaseError.staleScan {
            let eventCount = try await database.eventCount()
            let savedState = try await database.normalizationState(for: sessionID)
            let staleCheckpointState = try await database.checkpoint(for: staleCheckpoint.sourcePath)
            XCTAssertEqual(eventCount, 1)
            XCTAssertEqual(savedState, newer)
            XCTAssertNil(staleCheckpointState)
        }
    }

    func testDatabaseSafetyLimitRejectsAnEventWithoutAdvancingCheckpoint() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(
            url: directory.appendingPathComponent("db.sqlite"),
            maximumDatabaseBytes: 1
        )
        let checkpoint = SourceCheckpoint.fresh(sourcePath: "source", fileIdentity: "1:1")
        let event = UsageEvent(
            eventKey: "event",
            occurredAt: Date(),
            sessionID: nil,
            model: nil,
            projectPath: nil,
            usage: TokenUsage(inputTokens: 1, cachedInputTokens: 0, outputTokens: 0),
            sourcePath: "source",
            sourcePosition: 0
        )

        do {
            try await database.commit(events: [event], checkpoint: checkpoint, normalizationState: nil)
            XCTFail("Expected the database safety limit to reject the event")
        } catch SQLiteDatabaseError.resourceLimit {
            let count = try await database.eventCount()
            let savedCheckpoint = try await database.checkpoint(for: checkpoint.sourcePath)
            XCTAssertEqual(count, 0)
            XCTAssertNil(savedCheckpoint)
        }
    }

    func testConcurrentColdStartInitializationIsSerialized() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")

        try await withThrowingTaskGroup(of: Int64.self) { group in
            for _ in 0..<8 {
                group.addTask {
                    let database = try SQLiteDatabase(url: url)
                    return try await database.eventCount()
                }
            }
            for try await count in group {
                XCTAssertEqual(count, 0)
            }
        }
    }

    func testSnapshotPeriodsComeFromOneReadTransaction() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("db.sqlite")
        let reader = try SQLiteDatabase(url: url)
        let writer = try SQLiteDatabase(url: url)
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!

        let writerTask = Task {
            for index in 0..<200 {
                let checkpoint = SourceCheckpoint(
                    sourcePath: "/writer-\(index).jsonl", fileIdentity: "1:\(index)", generation: 0,
                    committedOffset: 1, sessionID: nil, inheritsHistory: false, model: nil, projectPath: nil
                )
                let event = UsageEvent(
                    eventKey: "event-\(index)", occurredAt: now.addingTimeInterval(-1), sessionID: nil,
                    model: nil, projectPath: nil,
                    usage: TokenUsage(inputTokens: 1, cachedInputTokens: 0, outputTokens: 0),
                    sourcePath: "source-\(index)", sourcePosition: 0
                )
                try await writer.commit(events: [event], checkpoint: checkpoint, normalizationState: nil)
            }
        }

        for _ in 0..<50 {
            let snapshot = try await reader.usageSnapshot(now: now, calendar: calendar, weekStart: .monday)
            XCTAssertEqual(snapshot.today, snapshot.week)
            XCTAssertEqual(snapshot.week, snapshot.month)
            XCTAssertEqual(snapshot.month, snapshot.allTime)
        }
        try await writerTask.value
    }
}
