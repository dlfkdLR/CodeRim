import CodeRimUsageCore
import Foundation

private func sessions(_ count: Int, seed: Int, tied: Bool, asciiIDs: Bool = false) -> [SessionUsageSummary] {
    var state = UInt64(seed + 1)
    let text = ["é", "e\u{301}", "사용", "X01", "X1", "Å", "A\u{30A}", "", "x\0x", "🧑‍💻"]
    return (0..<count).map { i in
        state = state &* 6364136223846793005 &+ 1442695040888963407
        let n = Int(state >> 32)
        let id = !asciiIDs && i % 4 == 0 ? text[n % text.count] : "id-\(n % (count / 2 + 1))"
        let input: Int64 = tied ? 1 : [Int64(n % 203), .max, .min, 0, 778][i % 5]
        let usage = TokenUsage(inputTokens: input, cachedInputTokens: 0, cacheWriteInputTokens: nil,
                               outputTokens: tied ? 0 : Int64(n % 5))
        return SessionUsageSummary(id: id, projectID: String(i), projectName: i % 4 == 0 ? nil : "Lab \(text[i % text.count])",
            startedAt: nil, lastActivityAt: Date(timeIntervalSince1970: 1_733_505_600 + Double(i % 17) * 86_400),
            usage: usage, models: [], directSubagentCount: 0, imageAttachmentCount: i % 3, parentSessionID: nil)
    }
}

private func visible(_ all: [SessionUsageSummary], _ query: String, _ limit: Int) -> ([SessionUsageSummary], Int) {
#if RELEASE_RANKING
    let matches = UsageAnalyticsPresentation.matchingSessions(UsageAnalyticsPresentation.rankedSessions(all), query: query)
    return (Array(matches.prefix(limit)), matches.count)
#else
    return UsageAnalyticsPresentation.visibleSessions(all, query: query, limit: limit)
#endif
}

struct Observation: Encodable {
    var count: Int
    var rowIDs: [String]
}
if CommandLine.arguments.dropFirst().first == "measure" {
    let args = Array(CommandLine.arguments.dropFirst(2))
    let all = sessions(Int(args[0])!, seed: 20, tied: args[2] == "ties" || args[2] == "ascii-ties",
                       asciiIDs: args[2].hasPrefix("ascii-"))
    let rounds = Int(args[3])!, limit = Int(args[1])!
    var checksum = 0
    let begin = DispatchTime.now().uptimeNanoseconds
    for _ in 0..<rounds {
        let (rows, count) = visible(all, "", limit)
        checksum &+= count + rows.reduce(0) { $0 + Int($1.projectID!)! }
    }
    print("\((DispatchTime.now().uptimeNanoseconds - begin) / UInt64(rounds)) \(checksum)")
} else {
    var results: [Observation] = []
    for size in [0, 1, 4, 5, 6, 17, 99, 100, 101, 276] {
        for tied in [false, true] {
            let all = sessions(size, seed: 20 + size, tied: tied)
            let stamp = all.first?.lastActivityAt ?? Date(timeIntervalSince1970: 0)
            for query in ["", "  \t", "É", "id-1", "Lab", "unmatched", stamp.formatted(date: .abbreviated, time: .omitted), stamp.formatted(.iso8601)] {
                for limit in [0, 5, 100] {
                    let (rows, count) = visible(all, query, limit)
                    results.append(Observation(count: count, rowIDs: rows.map { $0.projectID! }))
                }
            }
        }
    }
    // One non-ASCII ID routes an entire history through the public Swift sort.
    // Exercise the Rust prefix as well, including ties and a filtered history.
    for size in [4, 5, 6, 101, 276] {
        for tied in [false, true] {
            let all = sessions(size, seed: 20 + size, tied: tied, asciiIDs: true)
            for query in ["", "id-1"] {
                for limit in [0, 1, 4, 5, 6, 100] {
                    let (rows, count) = visible(all, query, limit)
                    results.append(Observation(count: count, rowIDs: rows.map { $0.projectID! }))
                }
            }
        }
    }
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    FileHandle.standardOutput.write(try encoder.encode(results))
}
