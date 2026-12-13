import CSQLite
import CodeRimUsageCore
import Foundation
import XCTest
@testable import CodeRim

final class AnalyticsConsistencyTests: XCTestCase {
    func testProjectMembershipFiltersStillReportLateReadErrors() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = directory.appendingPathComponent("usage.sqlite")
        let database = try SQLiteDatabase(url: url)
        let instant = Date(timeIntervalSince1970: 1_800_000_000)
        let first = String(repeating: "a", count: 64)
        let other = String(repeating: "b", count: 64)
        var writer: OpaquePointer?
        defer { sqlite3_close(writer) }
        XCTAssertEqual(sqlite3_open(url.path, &writer), SQLITE_OK)
        let connection = try XCTUnwrap(writer)
        // Use a view in this private store so the last row can fail at step time.
        let fixture = """
            ALTER TABLE usage_events RENAME TO saved_events;
            CREATE TABLE inputs(project_path TEXT, session TEXT, fail INTEGER);
            INSERT INTO inputs VALUES ('\(first)', 'one', 0), ('\(first)', 'one', 0),
                                      ('\(other)', 'two', 0);
            CREATE VIEW usage_events AS
                SELECT project_path, 1800000000 AS occurred_at,
                       CASE WHEN fail THEN json_extract('broken', '$') ELSE session END AS session_id
                FROM inputs;
            """
        XCTAssertEqual(sqlite3_exec(connection, fixture, nil, nil, nil), SQLITE_OK)
        let all = try await database.projectSessionIDs(from: instant, through: instant)
        let selected = try await database.projectSessionIDs(from: instant, through: instant, matching: [first])
        let empty = try await database.projectSessionIDs(from: instant, through: instant, matching: [])
        XCTAssertEqual(all, [first: ["one"], other: ["two"]])
        XCTAssertEqual(selected, [first: ["one"]])
        XCTAssertTrue(empty.isEmpty)

        XCTAssertEqual(sqlite3_exec(connection, "UPDATE inputs SET fail = 1 WHERE session = 'two'", nil, nil, nil), SQLITE_OK)
        for filter: Set<String>? in [nil, [first], []] {
            do {
                _ = try await database.projectSessionIDs(from: instant, through: instant, matching: filter)
                XCTFail("A project filter hid a SQLite read error")
            } catch SQLiteDatabaseError.step {
                // Even a filter that returns no projects must finish the read.
            }
        }
        XCTAssertEqual(sqlite3_exec(connection, "UPDATE inputs SET fail = 0", nil, nil, nil), SQLITE_OK)
        let recovered = try await database.projectSessionIDs(from: instant, through: instant)
        XCTAssertEqual(recovered, all)
    }

    func testAstraAndSolCostsAgreeAcrossTotalsAndChartBuckets() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "Asia/Seoul"))
        let through = try XCTUnwrap(
            calendar.date(from: DateComponents(year: 2026, month: 9, day: 14, hour: 15))
        )

        for (index, model) in ["gpt-6-astra", "gpt-5.6-sol"].enumerated() {
            try await insert(
                database,
                sessionID: "session-\(index)",
                parentID: nil,
                source: "/source-\(index).jsonl",
                projectID: "project",
                projectName: "Project",
                model: model,
                usage: usage(input: 100_000, cached: 50_000, output: 10_000),
                at: through.addingTimeInterval(TimeInterval(-3_600 * (index + 1))),
                images: 0
            )
        }

        let expected = try XCTUnwrap(Decimal(string: "1.47"))
        for range in [AnalyticsRange.today, .sevenDays, .thirtyDays] {
            let snapshot = try await database.analyticsSnapshot(
                range: range,
                through: through,
                calendar: calendar
            )
            XCTAssertEqual(snapshot.quality, .exact)
            XCTAssertEqual(cost(snapshot.models, at: through), expected)
            let bucketCosts = try snapshot.buckets.map {
                try XCTUnwrap(cost($0.models, at: $0.end))
            }
            XCTAssertEqual(bucketCosts.reduce(0, +), expected)
            XCTAssertEqual(cost(try XCTUnwrap(snapshot.projects.first).models, at: through), expected)
        }

        try await insert(
            database,
            sessionID: "spark",
            parentID: nil,
            source: "/spark.jsonl",
            projectID: "project",
            projectName: "Project",
            model: "gpt-5.3-codex-spark",
            usage: usage(input: 100_000, cached: 50_000, output: 10_000),
            at: through.addingTimeInterval(-10_800),
            images: 0
        )
        for range in [AnalyticsRange.today, .sevenDays, .thirtyDays] {
            let snapshot = try await database.analyticsSnapshot(range: range, through: through, calendar: calendar)
            let chart = CostChartSummary(snapshot: snapshot)
            XCTAssertEqual(snapshot.usage.totalTokens, 330_000)
            XCTAssertEqual(chart.total.amountUSD, expected)
            XCTAssertEqual(chart.total.excludedModelIDs, ["gpt-5.3-codex-spark"])
            XCTAssertEqual(chart.total.excludedTokens, 110_000)
            XCTAssertFalse(chart.isUnavailable)
            XCTAssertEqual(chart.buckets.compactMap(\.cost.amountUSD).reduce(0, +), expected)
        }
    }

    func testUsageProjectSessionAndAgentTotalsShareOneDataset() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let through = Date(timeIntervalSince1970: 1_800_000_000)

        try await insert(
            database,
            sessionID: "parent",
            parentID: nil,
            source: "/parent.jsonl",
            projectID: "project-hash",
            projectName: "CodeRim",
            usage: usage(input: 1_000_000, cached: 500_000, output: 100_000),
            at: through.addingTimeInterval(-300),
            images: 2
        )
        try await insert(
            database,
            sessionID: "child",
            parentID: "parent",
            source: "/child.jsonl",
            projectID: "project-hash",
            projectName: "CodeRim",
            usage: usage(input: 500_000, cached: 250_000, output: 50_000),
            at: through.addingTimeInterval(-200),
            images: 1
        )
        try await insert(
            database,
            sessionID: "orphan",
            parentID: "missing-parent",
            source: "/orphan.jsonl",
            projectID: "other-hash",
            projectName: "Other",
            usage: usage(input: 100_000, cached: 0, output: 10_000),
            at: through.addingTimeInterval(-100),
            images: 0
        )
        try await insert(
            database,
            sessionID: "second-child",
            parentID: "parent",
            source: "/second-child.jsonl",
            projectID: "project-hash",
            projectName: "CodeRim",
            usage: usage(input: 200_000, cached: 100_000, output: 20_000),
            at: through.addingTimeInterval(-80),
            images: 0
        )
        try await insert(
            database,
            sessionID: "grandchild",
            parentID: "child",
            source: "/grandchild.jsonl",
            projectID: "project-hash",
            projectName: "CodeRim",
            usage: usage(input: 50_000, cached: 25_000, output: 5_000),
            at: through.addingTimeInterval(-60),
            images: 0
        )

        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let snapshot = try await database.analyticsSnapshot(
            range: .thirtyDays,
            through: through,
            calendar: calendar
        )

        let projectTotal = snapshot.projects.reduce(TokenUsage.zero) { $0.adding($1.usage) }
        let sessionTotal = snapshot.sessions.reduce(TokenUsage.zero) { $0.adding($1.usage) }
        let bucketTotal = snapshot.buckets.reduce(TokenUsage.zero) { $0.adding($1.usage) }
        XCTAssertEqual(snapshot.usage, projectTotal)
        XCTAssertEqual(snapshot.usage, sessionTotal)
        XCTAssertEqual(snapshot.usage, bucketTotal)
        XCTAssertEqual(snapshot.usage.totalTokens, 2_035_000)
        XCTAssertEqual(snapshot.quality, .exact)

        let parent = try XCTUnwrap(snapshot.sessions.first(where: { $0.id == "parent" }))
        let child = try XCTUnwrap(snapshot.sessions.first(where: { $0.id == "child" }))
        let orphan = try XCTUnwrap(snapshot.sessions.first(where: { $0.id == "orphan" }))
        let grandchild = try XCTUnwrap(snapshot.sessions.first(where: { $0.id == "grandchild" }))
        XCTAssertEqual(parent.directSubagentCount, 2)
        XCTAssertEqual(child.directSubagentCount, 1)
        XCTAssertEqual(parent.imageAttachmentCount, 2)
        XCTAssertEqual(child.parentSessionID, "parent")
        XCTAssertEqual(grandchild.parentSessionID, "child")
        XCTAssertEqual(orphan.directSubagentCount, 0)

        let globalCost = try XCTUnwrap(cost(snapshot.models, at: through))
        let projectCost = snapshot.projects.compactMap { cost($0.models, at: through) }.reduce(0, +)
        let sessionCost = snapshot.sessions.compactMap { cost($0.models, at: through) }.reduce(0, +)
        XCTAssertEqual(globalCost, projectCost)
        XCTAssertEqual(globalCost, sessionCost)
    }

    func testAnalyticsRangesUseCalendarBoundariesAcrossDST() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "America/Los_Angeles"))
        let through = try XCTUnwrap(
            calendar.date(from: DateComponents(year: 2026, month: 3, day: 8, hour: 23, minute: 30))
        )

        let today = AnalyticsRange.today
        let sevenDays = AnalyticsRange.sevenDays
        let thirtyDays = AnalyticsRange.thirtyDays
        XCTAssertEqual(today.bucketIntervals(through: through, calendar: calendar).count, 23)
        XCTAssertEqual(sevenDays.bucketIntervals(through: through, calendar: calendar).count, 7)
        XCTAssertEqual(thirtyDays.bucketIntervals(through: through, calendar: calendar).count, 30)
        XCTAssertEqual(today.interval(through: through, calendar: calendar).start, calendar.startOfDay(for: through))
        XCTAssertEqual(
            sevenDays.interval(through: through, calendar: calendar).start,
            calendar.date(byAdding: .day, value: -6, to: calendar.startOfDay(for: through))
        )
        XCTAssertEqual(
            thirtyDays.interval(through: through, calendar: calendar).start,
            calendar.date(byAdding: .day, value: -29, to: calendar.startOfDay(for: through))
        )
    }

    func testAllTimeIncludesChatsOlderThanThirtyDaysAndMonthlyBuckets() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "Asia/Seoul"))
        let oldDate = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 7, day: 12, hour: 12)))
        let recentDate = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 11, day: 18, hour: 12)))
        let through = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 11, day: 20, hour: 12)))
        try await insert(database, sessionID: "old-chat", parentID: nil, source: "/old.jsonl",
                         projectID: "project", projectName: "Old chat", usage: usage(input: 100, cached: 40, output: 20),
                         at: oldDate, images: 0)
        try await insert(database, sessionID: "new-chat", parentID: nil, source: "/new.jsonl",
                         projectID: "project", projectName: "New chat", usage: usage(input: 200, cached: 50, output: 30),
                         at: recentDate, images: 0)

        let thirtyDays = try await database.analyticsSnapshot(range: .thirtyDays, through: through, calendar: calendar)
        let history = try await database.analyticsSnapshot(range: .allTime, through: through, calendar: calendar)
        XCTAssertEqual(thirtyDays.sessions.map(\.id), ["new-chat"])
        XCTAssertEqual(Set(history.sessions.map(\.id)), ["old-chat", "new-chat"])
        XCTAssertEqual(history.usage.totalTokens, 350)
        XCTAssertEqual(history.buckets.count, 5)
        XCTAssertEqual(history.buckets.reduce(TokenUsage.zero) { $0.adding($1.usage) }, history.usage)
        XCTAssertEqual(history.sessions.reduce(TokenUsage.zero) { $0.adding($1.usage) }, history.usage)
    }

    func testLongAllTimeHistoryUsesCalendarYears() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "Asia/Seoul"))
        let oldest = try XCTUnwrap(calendar.date(from: DateComponents(year: 2010, month: 7, day: 12)))
        let through = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 11, day: 20)))
        let range = AnalyticsRange.allTime
        let interval = range.interval(through: through, calendar: calendar, oldestEvent: oldest)
        let buckets = range.bucketIntervals(through: through, calendar: calendar, oldestEvent: oldest)
        XCTAssertEqual(interval.start, calendar.date(from: DateComponents(year: 2010, month: 1, day: 1)))
        XCTAssertEqual(buckets.first?.start, interval.start)
        XCTAssertEqual(buckets.first?.end, calendar.date(from: DateComponents(year: 2011, month: 1, day: 1)))
        XCTAssertEqual(buckets.count, 17)

        let boundaryOldest = try XCTUnwrap(calendar.date(from: DateComponents(
            year: 2016, month: 3, day: 31, hour: 12)))
        let boundaryEnd = try XCTUnwrap(calendar.date(from: DateComponents(
            year: 2026, month: 4, day: 1, hour: 12)))
        let boundaryBuckets = range.bucketIntervals(through: boundaryEnd, calendar: calendar,
                                                    oldestEvent: boundaryOldest)
        XCTAssertEqual(boundaryBuckets.first?.start,
                       calendar.date(from: DateComponents(year: 2016, month: 1, day: 1)))
        XCTAssertEqual(boundaryBuckets.first?.end,
                       calendar.date(from: DateComponents(year: 2017, month: 1, day: 1)))
    }

    func testLegacyStandardRowsStayPriceableWhenTheirAggregateExceedsHighContextThreshold() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let database = try SQLiteDatabase(url: directory.appendingPathComponent("db.sqlite"))
        let through = Date(timeIntervalSince1970: 1_800_000_000)

        for index in 0..<2 {
            try await insert(
                database,
                sessionID: "legacy-\(index)",
                parentID: nil,
                source: "/legacy-\(index).jsonl",
                projectID: "legacy-project",
                projectName: "Legacy",
                model: "gpt-5.5",
                usage: usage(input: 150_000, cached: 100_000, output: 1_000),
                at: through.addingTimeInterval(TimeInterval(-index * 60)),
                images: 0,
                pricingContext: nil
            )
        }

        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let snapshot = try await database.analyticsSnapshot(
            range: .today,
            through: through,
            calendar: calendar
        )

        let model = try XCTUnwrap(snapshot.models.first)
        XCTAssertEqual(model.usage.inputTokens, 300_000)
        XCTAssertFalse(model.hasUnknownPricingContext)
        XCTAssertNotNil(cost(snapshot.models, at: through))
        XCTAssertFalse(try XCTUnwrap(snapshot.projects.first?.models.first).hasUnknownPricingContext)
        XCTAssertTrue(snapshot.sessions.allSatisfy { $0.models.allSatisfy { !$0.hasUnknownPricingContext } })
        XCTAssertTrue(
            snapshot.buckets
                .flatMap(\.models)
                .allSatisfy { !$0.hasUnknownPricingContext }
        )
    }

    private func insert(
        _ database: SQLiteDatabase,
        sessionID: String,
        parentID: String?,
        source: String,
        projectID: String,
        projectName: String,
        model: String = "gpt-5.6-sol",
        usage: TokenUsage,
        at date: Date,
        images: Int64,
        pricingContext: PricingContext? = .standard
    ) async throws {
        let checkpoint = SourceCheckpoint(
            sourcePath: source,
            fileIdentity: sessionID,
            generation: 0,
            committedOffset: 1,
            sessionID: sessionID,
            inheritsHistory: parentID != nil,
            sessionStartedAt: date.addingTimeInterval(-60),
            historyReplayComplete: true,
            model: model,
            projectPath: projectID,
            parentSessionID: parentID,
            projectName: projectName,
            imageAttachmentCount: images
        )
        let event = UsageEvent(
            eventKey: "event-\(sessionID)",
            occurredAt: date,
            sessionID: sessionID,
            model: model,
            projectPath: projectID,
            usage: usage,
            sourcePath: source,
            sourcePosition: 1,
            pricingContext: pricingContext
        )
        try await database.commit(
            events: [event],
            checkpoint: checkpoint,
            normalizationState: UsageNormalizationState(
                cumulativeHighWaterMark: usage,
                lastObservedAt: date,
                quality: .exact
            )
        )
    }

    private func usage(input: Int64, cached: Int64, output: Int64) -> TokenUsage {
        TokenUsage(
            inputTokens: input,
            cachedInputTokens: cached,
            cacheWriteInputTokens: 0,
            outputTokens: output
        )
    }

    private func cost(_ models: [ModelUsageSummary], at date: Date) -> Decimal? {
        CostEstimator().estimate(
            models.map {
                ModelTokenUsageSample(
                    modelID: $0.modelID ?? "unknown",
                    usage: $0.usage,
                    highContextUsage: $0.highContextUsage,
                    hasUnknownPricingContext: $0.hasUnknownPricingContext,
                    occurredAt: date
                )
            }
        ).amountUSD
    }
}
