import CodeRimUsageCore
import Darwin
import Foundation

struct Input: Decodable {
  struct Row: Decodable {
    let id: String
    let title: String?
    let time: Double?
    let tokens: Int64
  }
  struct Step: Decodable {
    let rows: [Row]
    let query: String
    let limit: Int
  }
  let steps: [Step]?
  let rows: [Row]
  let queries: [String]
  let limit: Int
  let rounds: Int?
  let memory: Bool?
}
struct Outcome: Encodable {
  let source: [String]
  let sourceCount: Int
  let indexed: [Int64]
  let indexedCount: Int
  let ranked: [String]
  let rankedCount: Int
}
let input = try JSONDecoder().decode(
  Input.self, from: FileHandle.standardInput.readDataToEndOfFile())
func sessions(_ rows: [Input.Row]) -> [SessionUsageSummary] {
  rows.enumerated().map { i, r in
    SessionUsageSummary(
      id: r.id, projectID: String(i), projectName: r.title, startedAt: nil,
      lastActivityAt: Date(timeIntervalSinceReferenceDate: r.time ?? 0),
      usage: TokenUsage(
        inputTokens: r.tokens, cachedInputTokens: 0, cacheWriteInputTokens: nil, outputTokens: 0),
      models: [], directSubagentCount: 0, imageAttachmentCount: 0, parentSessionID: nil)
  }
}
func chats(_ rows: [Input.Row]) -> [IndexedChatUsage] {
  rows.enumerated().map { i, r in
    IndexedChatUsage(
      id: r.id, title: r.title ?? "", totalTokens: Int64(i),
      updatedAt: r.time.map(Date.init(timeIntervalSinceReferenceDate:)))
  }
}
let allSessions = sessions(input.rows)
let allChats = chats(input.rows)
#if CANDIDATE_SEARCH
  let sessionIndex = AnalyticsSessionSearch()
  let chatIndex = AnalyticsSessionSearch()
  let rankedIndex = AnalyticsSessionSearch()
#endif
@MainActor func search(
  _ query: String, _ sessions: [SessionUsageSummary], _ chats: [IndexedChatUsage],
  _ requestedLimit: Int
) -> Outcome {
  let visible: [SessionUsageSummary]
  let indexed: [IndexedChatUsage]
  let ranked: [SessionUsageSummary]
  let sourceCount: Int
  let indexedCount: Int
  let rankedCount: Int
  let limit = max(0, requestedLimit)
  #if CANDIDATE_SEARCH
    let matches = sessionIndex.sessions(sessions, query: query, limit: limit)
    let index = chatIndex.indexedChats(chats, query: query, limit: limit)
    (visible, sourceCount, indexed, indexedCount) = (
      matches.rows, matches.count, index.rows, index.count
    )
    (ranked, rankedCount) = UsageAnalyticsPresentation.visibleSessions(
      sessions, query: query, limit: limit, search: rankedIndex)
  #else
    let m = UsageAnalyticsPresentation.matchingSessions(sessions, query: query)
    let c = UsageAnalyticsPresentation.matchingIndexedChats(chats, query: query)
    (visible, sourceCount, indexed, indexedCount) = (
      Array(m.prefix(limit)), m.count, Array(c.prefix(limit)), c.count
    )
    #if RELEASE_RANKING
      let r = UsageAnalyticsPresentation.matchingSessions(
        UsageAnalyticsPresentation.rankedSessions(sessions), query: query)
      (ranked, rankedCount) = (Array(r.prefix(limit)), r.count)
    #else
      (ranked, rankedCount) = UsageAnalyticsPresentation.visibleSessions(
        sessions, query: query, limit: limit)
    #endif
  #endif
  return Outcome(
    source: visible.map { $0.projectID! }, sourceCount: sourceCount,
    indexed: indexed.map(\.totalTokens), indexedCount: indexedCount,
    ranked: ranked.map { $0.projectID! }, rankedCount: rankedCount)
}
if input.memory == true {
  func liveBytes() -> Int {
    var statistics = malloc_statistics_t()
    malloc_zone_statistics(nil, &statistics)
    return Int(statistics.size_in_use)
  }
  // Initialize the OS formatter and locale caches before measuring the corpus.
  autoreleasepool {
    _ = search("unmatched", Array(allSessions.prefix(1)), Array(allChats.prefix(1)), 5)
    _ = search("", [], [], 5)
  }
  let baseline = liveBytes()
  var samples: [Int] = []
  for q in input.queries {
    autoreleasepool { _ = search(q, allSessions, allChats, input.limit) }
    samples.append(liveBytes() - baseline)
  }
  autoreleasepool { _ = search("", [], [], 5) }
  samples.append(liveBytes() - baseline)
  let data = try JSONEncoder().encode(samples)
  FileHandle.standardOutput.write(data)
} else if let rounds = input.rounds {
  var checksum = 0
  let begin = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
  for _ in 0..<rounds {
    for query in input.queries {
      let result = search(query, allSessions, allChats, input.limit)
      checksum &+= result.rankedCount + result.source.count + result.indexed.count
    }
  }
  let dt = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - begin
  print("\(dt) \(checksum)")
} else {
  let result =
    input.steps?.map { search($0.query, sessions($0.rows), chats($0.rows), $0.limit) }
    ?? input.queries.map { search($0, allSessions, allChats, input.limit) }
  let encoder = JSONEncoder()
  encoder.outputFormatting = [.sortedKeys]
  FileHandle.standardOutput.write(try encoder.encode(result))
}
