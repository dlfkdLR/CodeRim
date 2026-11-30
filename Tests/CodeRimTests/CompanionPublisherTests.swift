import CodeRimUsageCore
import CodeRimShared
import Foundation
import XCTest
@testable import CodeRim

@MainActor
final class CompanionPublisherTests: XCTestCase {
    func testCompanionCatalogMatchesEveryAppProvider() {
        XCTAssertEqual(CompanionProviderID.allCases.map(\.rawValue), NotchProviderCatalog.all.map(\.id))
        XCTAssertEqual(CompanionProviderID.allCases.map(\.name), NotchProviderCatalog.all.map(\.name))
    }

    func testMonetaryProviderValuesSurviveExportWithoutFakePercentage() throws {
        let source = ProviderSnapshot(id: "deepseek", displayName: "DeepSeek", glyph: .third,
            fidelity: .official, status: .ok, windows: [
                LimitWindow(id: "balance", label: "Balance", displayValue: "12.345 CNY")
            ], headlineID: "balance")
        let result = CompanionSnapshotPublisher.provider(.deepseek, snapshot: source, updatedAt: Date())
        let encoded = try JSONEncoder().encode(result)
        let decoded = try JSONDecoder().decode(CompanionProvider.self, from: encoded)
        XCTAssertEqual(decoded.limits.headline?.displayValue, "12.345 CNY")
        XCTAssertNil(decoded.limits.headline?.remainingPercent)
    }

    func testCodexPlanFilterMatchesTheApp() {
        let snapshot = AccountLimitsSnapshot(windows: [
            AccountLimitWindow(id: "session", limitID: "codex", displayName: "Codex",
                windowDurationMinutes: 300, usedPercent: 40, resetsAt: nil),
            AccountLimitWindow(id: "weekly", limitID: "codex", displayName: "Codex",
                windowDurationMinutes: 10080, usedPercent: 60, resetsAt: nil)
        ], resetCredits: nil, fetchedAt: Date())
        let pro = CompanionSnapshotPublisher.limitUsage(snapshot, state: .ready, codexPlan: "pro")
        XCTAssertEqual(pro.windows.map(\.id), ["weekly"])
        XCTAssertEqual(pro.headlineID, "weekly")
        XCTAssertEqual(CompanionSnapshotPublisher.limitUsage(snapshot, state: .ready, codexPlan: "plus").windows.count, 2)
        XCTAssertTrue(CompanionSnapshotPublisher.limitUsage(snapshot, state: .loading, codexPlan: "pro").windows.isEmpty)
    }

    func testCountOnlyReadingsKeepCountsWithoutInventingPercentages() {
        let source = ProviderSnapshot(id: "ollama-local", displayName: "Ollama", glyph: .ollamaLocal,
            fidelity: .official, status: .ok, windows: [
                LimitWindow(id: "loaded", label: "Loaded models", used: 2),
                LimitWindow(id: "model.local", group: "Loaded models", label: "Local model", used: 4096)
            ], headlineID: "loaded")
        let result = CompanionSnapshotPublisher.provider(.ollamaLocal, snapshot: source, updatedAt: Date())
        XCTAssertNil(result.limits.headline?.usedPercent)
        XCTAssertNil(result.limits.headline?.remainingPercent)
        XCTAssertEqual(result.limits.headline?.usedCount, 2)
        XCTAssertEqual(result.limits.headline?.unit, "models")
        XCTAssertEqual(result.limits.windows[1].unit, "MB")
    }

    func testProviderValuesFidelityAndDeclaredHeadlineSurviveExport() {
        let source = ProviderSnapshot(id: "cursor", displayName: "Cursor", glyph: .cursor,
            fidelity: .derived, status: .ok, windows: [
                LimitWindow(id: "requests", label: "Requests", used: 42),
                LimitWindow(id: "credits", label: "Credits", remaining: 99),
                LimitWindow(id: "weekly", label: "Weekly", usedFraction: 0.45)
            ], headlineID: "weekly")
        let result = CompanionSnapshotPublisher.provider(.cursor, snapshot: source, updatedAt: Date())
        XCTAssertEqual(result.fidelity, "derived")
        XCTAssertEqual(result.limits.headline?.remainingPercent ?? -1, 55, accuracy: 0.00001)
        XCTAssertEqual(result.limits.windows[0].usedCount, 42)
        XCTAssertEqual(result.limits.windows[1].remainingCount, 99)
    }

    func testUnavailableOrDisabledProviderDoesNotKeepAccountReadings() {
        for id in CompanionProviderID.allCases {
            let disabled = CompanionSnapshotPublisher.disabled(id)
            XCTAssertFalse(disabled.enabled)
            XCTAssertEqual(disabled.limits.state, .disabled)
            XCTAssertTrue(disabled.limits.windows.isEmpty)
            XCTAssertNil(disabled.localUsage)
            let missing = CompanionSnapshotPublisher.provider(id, snapshot: nil, updatedAt: nil)
            XCTAssertEqual(missing.limits.state, .unavailable)
            XCTAssertTrue(missing.limits.windows.isEmpty)
        }
        let source = ProviderSnapshot(id: "copilot", displayName: "Copilot", glyph: .copilot,
            fidelity: .official, status: .needsAuth,
            windows: [LimitWindow(id: "old-account", label: "Old account", usedFraction: 0.5)])
        XCTAssertTrue(CompanionSnapshotPublisher.provider(.copilot, snapshot: source, updatedAt: Date()).limits.windows.isEmpty)
    }

    func testUnsupportedProviderKeepsActionableSetupInstructions() {
        let source = ProviderSnapshot(id: "fireworks", displayName: "Fireworks", glyph: .third,
            fidelity: .official, status: .unsupported("Set FIREWORKS_ACCOUNT_SLUG in provider settings."), windows: [])
        let result = CompanionSnapshotPublisher.provider(.fireworks, snapshot: source, updatedAt: Date())
        XCTAssertEqual(result.limits.state, .unsupported)
        XCTAssertEqual(result.limits.message, "Set FIREWORKS_ACCOUNT_SLUG in provider settings.")
    }

    func testAggregationTimestampDoesNotUseLastEventDate() {
        let now = Date()
        let yesterday = now.addingTimeInterval(-86400)
        let store = UsageStore(initialSnapshot: UsageSnapshot(today: .zero, week: .zero, month: .zero,
            allTime: TokenUsage(inputTokens: 100, cachedInputTokens: 0, outputTokens: 20),
            quality: .exact, updatedAt: yesterday), automaticallyRefresh: false)
        let result = CompanionSnapshotPublisher.localUsage(store, calculatedAt: now)
        XCTAssertEqual(result?.periodsAsOf, now)
        XCTAssertEqual(result?.totals["today"]?.totalTokens, 0)
        XCTAssertEqual(result?.totals["all-time"]?.totalTokens, 120)
        XCTAssertNil(CompanionSnapshotPublisher.localUsage(store, calculatedAt: nil))
    }

    func testCLIInstallerIsIdempotentAndPreservesConflictingFiles() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = root.appendingPathComponent("Example App.app")
        let helper = app.appendingPathComponent("Contents/Helpers/CodeRimCLI")
        try FileManager.default.createDirectory(at: helper.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("#!/bin/sh\nexit 0\n".utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: helper.path)
        let bin = root.appendingPathComponent("bin")
        let link = try CLIInstaller.install(appURL: app, binDirectory: bin)
        XCTAssertTrue(FileManager.default.isExecutableFile(atPath: link.path))
        XCTAssertEqual(try CLIInstaller.install(appURL: app, binDirectory: bin), link)
        try FileManager.default.removeItem(at: link)
        try Data("keep me".utf8).write(to: link)
        XCTAssertThrowsError(try CLIInstaller.install(appURL: app, binDirectory: bin))
        XCTAssertEqual(try String(contentsOf: link, encoding: .utf8), "keep me")
    }
    func testExportedDailyCostUsesRangeCoverageAndKeepsAllTokens() throws {
        let date = Date(timeIntervalSince1970: 1_800_000_000)
        let count = TokenUsage(inputTokens: 1_000_000, cachedInputTokens: 0,
                               cacheWriteInputTokens: 0, outputTokens: 0)
        let priced = ModelUsageSummary(modelID: "gpt-5.4-mini", usage: count)
        let invalid = ModelUsageSummary(modelID: "gpt-5.4", usage: TokenUsage(
            inputTokens: 1, cachedInputTokens: 2, outputTokens: 0))
        let ordinarilyPriced = ModelUsageSummary(modelID: "gpt-5.4", usage: count)
        let days = (0..<8).map { index in
            let start = date.addingTimeInterval(Double(index) * 86_400)
            return UsageBucket(start: start, end: start.addingTimeInterval(86_400), models: [ordinarilyPriced, priced])
        }
        let snapshot = AnalyticsSnapshot(range: .thirtyDays, interval: .init(start: date, end: days[7].end),
            through: days[7].end, usage: count, quality: .partial, buckets: days, models: [invalid, priced],
            projects: [], sessions: [])
        let history = try XCTUnwrap(CompanionSnapshotPublisher.history(snapshot))
        XCTAssertEqual(history.totalTokens, 1_000_000)
        XCTAssertEqual(history.estimatedCostUSD, 0.75)
        XCTAssertTrue(history.costIsPartial)
        XCTAssertEqual(history.days.map(\.tokens), Array(repeating: 2_000_000, count: 8))
        XCTAssertEqual(history.days.map(\.estimatedCostUSD), Array(repeating: 0.75, count: 8))
        XCTAssertTrue(history.days.allSatisfy(\.costIsPartial))
    }


    func testExportedHistoryKeepsUnpricedUsageWithoutInventingZeroCost() throws {
        let now = Date()
        let model = ModelUsageSummary(modelID: "unknown-private-model", usage: .init(inputTokens: 100, cachedInputTokens: 40, outputTokens: 20))
        let value = AnalyticsSnapshot(range: .thirtyDays, interval: .init(start: now.addingTimeInterval(-86400), end: now),
            through: now, usage: model.usage, quality: .exact,
            buckets: [.init(start: now.addingTimeInterval(-86400), end: now, models: [model])],
            models: [model], projects: [], sessions: [])
        let result = try XCTUnwrap(CompanionSnapshotPublisher.history(value))
        XCTAssertEqual(result.totalTokens, 120)
        XCTAssertNil(result.estimatedCostUSD)
        XCTAssertTrue(result.costIsPartial)
        XCTAssertNil(result.days.first?.estimatedCostUSD)
        let json = String(decoding: try JSONEncoder().encode(result), as: UTF8.self)
        XCTAssertFalse(json.contains("unknown-private-model"))
        XCTAssertTrue(json.contains("this-mac"))
    }


    /// Copilot can report 1e307 used of an allowance of 1: finite as a fraction, infinite as a percentage.
    /// That window is unknown; the provider and everyone else's numbers are still written. Overuse stays.
    func testANumberJSONCannotHoldMakesOnlyThatValueUnknown() throws {
        let source = ProviderSnapshot(id: "copilot", displayName: "Copilot", glyph: .copilot, fidelity: .official, status: .ok,
            windows: [LimitWindow(id: "premium", label: "Premium", usedFraction: 1e307, duration: 1e300),
                      LimitWindow(id: "chat", label: "Chat", usedFraction: 1.25, duration: 30 * 86_400)],
            headlineID: "premium")
        let copilot = CompanionSnapshotPublisher.provider(.copilot, snapshot: source, updatedAt: Date())
        XCTAssertNil(copilot.limits.windows[0].usedPercent)
        XCTAssertEqual(copilot.limits.windows[0].durationMinutes, 0)
        XCTAssertEqual(copilot.limits.windows[1].usedPercent ?? 0, 125, accuracy: 0.001, "overuse is not cut to 100")
        let other = CompanionSnapshotPublisher.disabled(.cursor)
        let snapshot = CompanionSnapshot(providers: [copilot, other].map(CompanionSnapshotPublisher.encodable))
        XCTAssertNoThrow(try CompanionSnapshotFile.encode(snapshot))

        // Anything else no JSON holds takes only its own provider out.
        let broken = CompanionProvider(id: "copilot", name: "Copilot", localUsage: nil,
            limits: CompanionLimits(state: .ready, updatedAt: Date(), windows: [CompanionLimitWindow(id: "x", name: "X", usedPercent: .infinity)]))
        let kept = [broken, other].map(CompanionSnapshotPublisher.encodable)
        XCTAssertEqual(kept[0].limits.state, .unavailable)
        XCTAssertEqual(kept[1].id, other.id)
        XCTAssertNoThrow(try CompanionSnapshotFile.encode(CompanionSnapshot(providers: kept)))
    }
}
