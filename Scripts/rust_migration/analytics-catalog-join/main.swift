import CodeRimUsageCore
import Foundation

// The driver provides only synthetic profile URLs. Unused default profile access is an error.
struct CodexProfile {
    let stateURL: URL
    let desktopStoreURL: URL
    static func `default`() -> Self { fatalError("The fixture requires explicit catalog paths") }
}

actor CatalogCollector {
    let roots: [URL]
    let database: SQLiteDatabase
    let provider: UsageProvider

    init(_ database: SQLiteDatabase, root: URL, provider: UsageProvider) {
        roots = [root.appendingPathComponent("sessions")]
        self.database = database
        self.provider = provider
    }

    // PRODUCT_ANALYTICS_METHOD
}

let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let database = try SQLiteDatabase(url: root.appendingPathComponent("usage.sqlite"))
private func capture(_ collector: CatalogCollector, provider: UsageProvider, range: AnalyticsRange) async throws -> Data {
    let end = Date(timeIntervalSince1970: 1_793_530_800)
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(secondsFromGMT: 0)!
    let value = try await collector.analyticsSnapshot(range: range, through: end, calendar: calendar)
    let result: [String: Any] = [
        "provider": provider.rawValue, "range": range.rawValue, "tokens": value.usage.totalTokens,
        "projects": value.projects.map { [$0.id, $0.name] },
        "sessions": value.sessions.map { [$0.id, $0.projectName] },
        "indexed": value.indexedChats.map {
            [$0.id, $0.title, String($0.totalTokens),
             $0.updatedAt.map { String($0.timeIntervalSinceReferenceDate.bitPattern) } ?? ""]
        }
    ]
    return try JSONSerialization.data(withJSONObject: result, options: [.sortedKeys]) + Data([10])
}

if CommandLine.arguments.count > 2 {
    let codex = CatalogCollector(database, root: root, provider: .codex)
    let claude = CatalogCollector(database, root: root, provider: .claude)
    let ranges: [AnalyticsRange] = [.allTime, .sevenDays, .thirtyDays, .today]
    if CommandLine.arguments[2] == "parallel" {
        // Both collectors share the database actor. Several all-time requests
        // can suspend at importCutoff while another request builds a different catalog.
        let rows = try await withThrowingTaskGroup(of: (Int, Data).self) { group in
            let count = ranges.count * 2 * 6
            for index in 0..<count {
                group.addTask {
                    let isCodex = (index / ranges.count) % 2 == 0
                    let data = try await capture(isCodex ? codex : claude, provider: isCodex ? .codex : .claude,
                                                 range: ranges[index % ranges.count])
                    return (index, data)
                }
            }
            var results = [Data](repeating: Data(), count: count)
            for try await (index, data) in group { results[index] = data }
            return results
        }
        for data in rows { FileHandle.standardOutput.write(data) }
    } else {
        for provider in [UsageProvider.codex, .claude] {
            for range in ranges {
                FileHandle.standardOutput.write(try await capture(provider == .codex ? codex : claude,
                                                                  provider: provider, range: range))
            }
        }
    }
}
