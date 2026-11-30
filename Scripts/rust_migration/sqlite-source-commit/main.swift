import CSQLite
import CodeRimUsageCore
import Darwin
import Foundation

let args = CommandLine.arguments
let url = URL(fileURLWithPath: args[1])
let limit = args.count > 3 ? Int64(args[3])! : Int64.max
let db = try SQLiteDatabase(url: url, maximumDatabaseBytes: limit)
let base = Date(timeIntervalSince1970: 1_790_000_000.125)
struct Step: Decodable {
    let number: Int
    let count: Int
    let mode: String
    let expected: String?
    let epoch: Int64?
    let setup: String?
}

func stateFields(_ state: UsageNormalizationState?) -> [String] {
    guard let s = state else { return [] }
    let h = s.cumulativeHighWaterMark
    return [h?.inputTokens, h?.cachedInputTokens, h?.cacheWriteInputTokens, h?.outputTokens].map { $0.map(String.init) ?? "nil" } +
        [s.lastObservedAt.map { String($0.timeIntervalSinceReferenceDate.bitPattern) } ?? "nil", s.quality.rawValue]
}

func perform(_ step: Step, on db: SQLiteDatabase, saved: UsageNormalizationState?) async -> [String] {
    let claude = step.mode.contains("claude")
    let n = Int64(step.number)
    var cp = SourceCheckpoint.fresh(sourcePath: step.mode == "bad-source" ? "bad\0key" : "fixture", fileIdentity: "file", generation: n / 13)
    cp.sessionID = step.mode == "anonymous" ? nil : step.mode == "empty-id" ? "" : "session"
    cp.parentSessionID = "parent"; cp.projectPath = "project"; cp.projectName = "가"
    cp.model = step.mode == "bad-checkpoint" ? "bad\0model" : "gpt-5"
    cp.committedOffset = n*100; cp.observedSize = step.mode == "pending" ? n*100+1 : n*100
    cp.historyReplayComplete = n%2 == 0; cp.inheritsHistory = n%3 == 0
    cp.hasPendingImport = step.mode == "pending"
    cp.imageAttachmentCount = n
    cp.sessionStartedAt = base.addingTimeInterval(Double(n))
    cp.inheritedHistoryEndOrdinal = n%3 == 0 ? nil : n
    let events = (0..<step.count).map { i in
        UsageEvent(eventKey: step.mode == "bad-event" && i == step.count-1 ? "bad\0event" : "k-\(n%8)-\(i)",
            occurredAt: base.addingTimeInterval(Double(n)), sessionID: n%2 == 0 ? "parent" : cp.sessionID,
            model: cp.model, projectPath: cp.projectPath, usage: TokenUsage(inputTokens: n + 3,
              cachedInputTokens: n/2, cacheWriteInputTokens: n%2 == 0 ? nil : 1, outputTokens: n+1),
            sourcePath: cp.sourcePath, sourcePosition: n*10000+Int64(i), pricingContext: n%2 == 0 ? nil : .standard,
            importParentSessionID: "parent")
    }
    let counter: UsageNormalizationState? = step.mode == "no-counter" ? nil : UsageNormalizationState(
        cumulativeHighWaterMark: step.mode == "partial" ? nil : .init(inputTokens: n*100+Int64(events.count),
            cachedInputTokens: n, cacheWriteInputTokens: n%2 == 0 ? nil : n, outputTokens: n+1),
        lastObservedAt: step.mode == "no-time" ? nil : base.addingTimeInterval(Double(n)),
        quality: step.mode == "partial" || step.mode == "anonymous" ? .partial : .exact)
    let expected: UsageNormalizationState? = step.expected == "saved" ? saved : step.expected == "empty" ? .empty : nil
    let evidence: [PartialEvidence] = step.mode.contains("evidence") || step.mode == "partial" ? [
        .init(source: "e", position: n, observedAt: base),
        .init(source: step.mode == "bad-evidence" ? "bad\0e" : "e", position: n+100, observedAt: base)] : []
    let exclusions: Set<String> = step.mode == "bad-claude-key" ? ["bad\0x"] :
        step.mode == "claude-exclude" ? Set(events.prefix(2).map(\.eventKey)) : []
    do {
        let state = try await db.commit(events: events, checkpoint: cp, normalizationState: counter,
            expectedEpoch: step.epoch, expectedNormalizationState: expected, mergesMessageUsage: claude,
            excludedEventKeys: exclusions, partialEvidence: evidence)
        return ["ok"] + stateFields(state)
    } catch { return ["error",error.localizedDescription] }
}
if args[2] != "init" {
    let steps = try JSONDecoder().decode([Step].self, from: FileHandle.standardInput.readDataToEndOfFile())
    let start = DispatchTime.now().uptimeNanoseconds
    let cpu = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
    var rows = [[String]]()
    var external: OpaquePointer?
    guard sqlite3_open_v2(url.path, &external, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK else {
        throw NSError(domain: "fixture database could not open", code: 1)
    }
    defer { sqlite3_close(external) }
    for step in steps {
        if let sql = step.setup {
            guard sqlite3_exec(external, sql, nil, nil, nil) == SQLITE_OK else {
                throw NSError(domain: String(cString: sqlite3_errmsg(external)), code: 1)
            }
        }
        let saved = step.expected == "saved" ? try await db.normalizationState(for: "session") : nil
        if args[2] == "race" {
            let other = try SQLiteDatabase(url: url)
            async let a = perform(step, on: db, saved: saved)
            async let b = perform(step, on: other, saved: saved)
            rows += await [a,b].sorted { $0.lexicographicallyPrecedes($1) }
        } else { rows.append(await perform(step, on: db, saved: saved)) }
    }
    let wall = DispatchTime.now().uptimeNanoseconds - start
    let used = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - cpu
    let result: [String:Any] = args[2] == "bench" ? ["last": rows.last as Any, "wallNs": wall, "cpuNs": used] : ["rows":rows]
    FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: result, options: .sortedKeys))
}
