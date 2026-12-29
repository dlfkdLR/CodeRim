// This reference executable is a test-only bridge to the original Swift implementation.
// All reads and writes target a new synthetic tree created by verify.py.
import CodeRimUsageCore
import Foundation

@main
struct Reference {
    private static let now = try! Date.ISO8601FormatStyle().parse("2026-01-15T12:00:00Z")
    private static let calendar: Calendar = {
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(secondsFromGMT: 0)!
        return utc
    }()

    static func main() async throws {
        let args = CommandLine.arguments
        guard args.count >= 2 else { throw CocoaError(.fileNoSuchFile) }
        let work = URL(fileURLWithPath: args[1], isDirectory: true)
        // Never open or modify an existing database, even if called directly.
        try FileManager.default.createDirectory(at: work, withIntermediateDirectories: false)
        if args.count == 3, let count = Int(args[2]), [10_000, 100_000].contains(count) {
            try await benchmark(in: work, count: count)
        } else {
            var providers = [CompanionProvider]()
            for provider in UsageProvider.allCases {
                let dir = work.deletingLastPathComponent().appendingPathComponent(provider.rawValue)
                let url = work.appendingPathComponent(provider == .codex ? "CodexMeter.sqlite" : "Claude.sqlite")
                // A fixed fixture-only key makes opaque project IDs deterministic.
                try Data(0..<32).write(to: url.appendingPathExtension("fingerprint-key"), options: .withoutOverwriting)
                let db = try SQLiteDatabase(url: url)
                let cutoff = try Date.ISO8601FormatStyle().parse("2025-12-20T00:00:00Z")
                _ = try await db.clearLocalHistory(at: cutoff, preservesMessageExclusions: provider == .claude)
                let collector = CodexUsageCollector(database: db, roots: [dir], provider: provider)
                let initial = try await refresh(collector)
                let replay = try await refresh(collector)
                precondition(initial.snapshot == replay.snapshot && replay.processedBytes == 0)
                let analysis = try await db.analyticsSnapshot(range: .allTime, through: now, calendar: calendar)
                precondition(analysis.usage == replay.snapshot.allTime)
                precondition(analysis.sessions.reduce(0) { $0 + $1.usage.totalTokens } == analysis.usage.totalTokens)
                precondition(analysis.projects.reduce(0) { $0 + $1.usage.totalTokens } == analysis.usage.totalTokens)
                providers.append(project(provider, snapshot: replay.snapshot))
            }
            let snapshot = CompanionSnapshot(generatedAt: now, providers: providers)
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys, .prettyPrinted]
            encoder.dateEncodingStrategy = .iso8601
            try encoder.encode(snapshot).write(to: work.appendingPathComponent("snapshot.json"))
        }
    }

    private static func refresh(_ collector: CodexUsageCollector) async throws -> CollectorRefreshResult {
        var iterations = 0
        while iterations < 100 {
            let result = try await collector.refresh(now: now, calendar: calendar, weekStart: .monday)
            if !result.hasMoreWork { return result }
            iterations += 1
        }
        throw CocoaError(.fileReadUnknown)
    }

    private static func project(_ source: UsageProvider, snapshot: UsageSnapshot) -> CompanionProvider {
        var totals = [String: CompanionTokens]()
        for period in UsagePeriod.allCases {
            let amount = snapshot.totals(for: period)
            totals[period == .allTime ? "all-time" : period.rawValue] = CompanionTokens(
                inputTokens: amount.inputTokens, cachedInputTokens: amount.cachedInputTokens,
                outputTokens: amount.outputTokens)
        }
        let usage = CompanionLocalUsage(state: snapshot.quality == .exact ? .ready : .partial,
            updatedAt: now.addingTimeInterval(-5), periodsAsOf: now,
            timeZoneIdentifier: "UTC", totals: totals, historyComplete: !snapshot.historyIncomplete)
        let limits = source == .codex
            ? CompanionLimits(state: .ready, updatedAt: now.addingTimeInterval(-15), windows: [
                CompanionLimitWindow(id: "weekly", name: "Weekly", durationMinutes: 10080,
                    usedPercent: 79, resetsAt: now.addingTimeInterval(86_400))
            ], headlineID: "weekly")
            : CompanionLimits(state: .needsAuth, updatedAt: nil, windows: [])
        return CompanionProvider(id: source.rawValue, name: source.title, localUsage: usage, limits: limits)
    }

    private static func benchmark(in dir: URL, count: Int) async throws {
        let root = dir.appendingPathComponent("codex")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        let file = root.appendingPathComponent("stress.jsonl")
        let input = dir.deletingLastPathComponent().appendingPathComponent("codex/stress.jsonl")
        let attrs = try FileManager.default.attributesOfItem(atPath: input.path)
        guard attrs[.type] as? FileAttributeType == .typeRegular else { throw CocoaError(.fileReadUnknown) }
        try FileManager.default.copyItem(at: input, to: file)
        let db = try SQLiteDatabase(url: dir.appendingPathComponent("usage.sqlite"))
        let collector = CodexUsageCollector(database: db, roots: [root])
        let clock = ContinuousClock()
        var measurements = [String: Double]()
        for step in ["initial", "replay", "append"] {
            if step == "append" {
                let handle = try FileHandle(forWritingTo: root.appendingPathComponent("stress.jsonl"))
                defer { try? handle.close() }
                try handle.seekToEnd()
                try handle.write(contentsOf: Data(contentsOf: dir.deletingLastPathComponent().appendingPathComponent("append")))
            }
            let start = clock.now
            let result = try await refresh(collector)
            let elapsed = start.duration(to: clock.now).components
            measurements[step + "_seconds"] = Double(elapsed.seconds) + Double(elapsed.attoseconds) / 1e18
            let expected = Int64(count + (step == "append" ? 1 : 0))
            precondition(result.snapshot.allTime.inputTokens == expected)
            precondition(result.snapshot.allTime.cachedInputTokens == expected / 2)
            precondition(result.snapshot.allTime.outputTokens == expected / 4)
            if step == "replay" { precondition(result.processedBytes == 0) }
            if step != "initial" {
                measurements[step + "_processed_bytes"] = Double(result.processedBytes)
                measurements[step + "_fingerprint_bytes"] = Double(result.fingerprintBytesRead)
            }
        }
        var resource = rusage()
        precondition(getrusage(RUSAGE_SELF, &resource) == 0)
        measurements["peak_rss_bytes"] = Double(resource.ru_maxrss)
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        print(String(decoding: try encoder.encode(measurements), as: UTF8.self))
    }
}
