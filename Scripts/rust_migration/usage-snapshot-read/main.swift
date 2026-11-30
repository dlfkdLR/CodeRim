import CodeRimUsageCore
import CSQLite
import Darwin
import Foundation

struct Read: Decodable {
    var utc: Double
    var zone: String? = nil
    var monday: Bool? = nil
    var sql: String? = nil
    var write: Int? = nil
    var clear: Bool? = nil
    var count: Int? = nil
    var stride: Double? = nil
}
let path = URL(fileURLWithPath: CommandLine.arguments[1])
let database = try SQLiteDatabase(url: path)
var external: OpaquePointer?
precondition(sqlite3_open_v2(path.path, &external, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK)
defer { sqlite3_close(external) }

func fields(_ snapshot: UsageSnapshot) -> [String] {
    let counts = [snapshot.today, snapshot.week, snapshot.month, snapshot.allTime].map { t in
        "\(t.inputTokens),\(t.cachedInputTokens),\(t.cacheWriteInputTokens.map(String.init) ?? "_"),\(t.outputTokens)"
    }
    return counts + [snapshot.quality.rawValue, snapshot.historyIncomplete ? "yes" : "no",
        snapshot.updatedAt.map { String($0.timeIntervalSinceReferenceDate.bitPattern) } ?? "_"]
}
while let line = readLine() {
    let r = try JSONDecoder().decode(Read.self, from: Data(line.utf8))
    if let sql = r.sql {
        precondition(sqlite3_exec(external, sql, nil, nil, nil) == SQLITE_OK, String(cString: sqlite3_errmsg(external)))
    }
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: r.zone ?? "UTC")!
    let monday: WeekStart = r.monday == false ? .sunday : .monday
    let now = Date(timeIntervalSince1970: r.utc)
    var output: [String] = []
    var elapsed: UInt64 = 0, cpu: UInt64 = 0
    do {
        if let id = r.write {
            let n = Int64(id)
            var cp = SourceCheckpoint.fresh(sourcePath: "live-source", fileIdentity: "synth", generation: 0)
            cp.committedOffset = n; cp.observedSize = n
            let event = UsageEvent(eventKey: "live-\(n)", occurredAt: now, sessionID: nil, model: nil, projectPath: nil,
                usage: TokenUsage(inputTokens: n, cachedInputTokens: 0, cacheWriteInputTokens: n.isMultiple(of: 2) ? nil : 0, outputTokens: 1),
                sourcePath: cp.sourcePath, sourcePosition: n)
            _ = try await database.commit(events: [event], checkpoint: cp, normalizationState: nil)
        }
        if r.clear == true { _ = try await database.clearLocalHistory(at: now) }
        let start = DispatchTime.now().uptimeNanoseconds
        let used = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
        var last: UsageSnapshot?
        for n in 0..<(r.count ?? 1) {
            last = try await database.usageSnapshot(now: now.addingTimeInterval(Double(n) * (r.stride ?? 0)),
                                                    calendar: calendar, weekStart: monday)
        }
        cpu = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - used
        elapsed = DispatchTime.now().uptimeNanoseconds - start
        if let last { output = fields(last) }
    } catch { output = ["error", error.localizedDescription] }
    let response: [String: Any] = ["snapshot": output, "ns": elapsed, "cpu":cpu]
    FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: response, options: .sortedKeys))
    FileHandle.standardOutput.write(Data([10]))
}
