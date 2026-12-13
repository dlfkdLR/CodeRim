import CodeRimUsageCore
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
import CSQLite

private func probe(_ path: String, interrupted: Bool, projects: Bool, sessions: Bool, bucketLimit: Bool) throws {
    var connection: OpaquePointer?
    // A newly copied WAL database can lack its shared-memory sidecar. The product
    // uses a writable connection. query_only prevents database changes during the probe.
    let opened = sqlite3_open_v2(path, &connection, SQLITE_OPEN_READWRITE | SQLITE_OPEN_FULLMUTEX, nil)
    guard opened == SQLITE_OK else { throw NSError(domain: "Open existing fixture", code: Int(opened)) }
    defer { sqlite3_close(connection) }
    let restricted = sqlite3_exec(connection, "PRAGMA query_only=ON", nil, nil, nil)
    guard restricted == SQLITE_OK else { throw NSError(domain: "Set query-only mode", code: Int(restricted)) }
    let query = projects || sessions ? """
        SELECT occurred_at, model, high_context_pricing, input_tokens, cached_input_tokens, output_tokens,
               cache_write_input_tokens, project_path, session_id
        FROM usage_events
        ORDER BY occurred_at
        """ : """
        SELECT occurred_at, model, high_context_pricing, input_tokens, cached_input_tokens,
               output_tokens, cache_write_input_tokens FROM usage_events ORDER BY occurred_at
        """
    var statement: OpaquePointer?
    let prepared = sqlite3_prepare_v2(connection, query, -1, &statement, nil)
    guard prepared == SQLITE_OK else { throw NSError(domain: String(cString: sqlite3_errmsg(connection)), code: Int(prepared)) }
    defer { sqlite3_finalize(statement) }
    if interrupted { sqlite3_progress_handler(connection, 1, { _ in 1 }, nil) }
    if bucketLimit {
        // The fixture places one row for each model on every integer second.
        let ends = (1...16).map { Double($0) }
        var observed = (models: 0, pairs: 0, input: Int64(0))
        let status = cr_read_apple_analytics(UnsafeMutableRawPointer(statement), ends, ends.count,
                                             PricingContext.highContextInputThreshold, &observed) { context, row in
            let model = row.model.map { String(decoding: UnsafeBufferPointer(start: $0, count: row.length), as: UTF8.self) }
            print(row.bucket, model.map { "text:" + $0 } ?? "null", row.usage.input)
            let result = context!.assumingMemoryBound(to: (Int, Int, Int64).self)
            if row.bucket < 0 {
                result.pointee.0 += 1
            } else {
                result.pointee.1 += 1
                result.pointee.2 += row.usage.input
            }
        }
        print(status, observed.models, observed.pairs, observed.input)
        return
    }
    var end = Double.greatestFiniteMagnitude
    #if PROJECT_ANALYTICS_PROBE
    if sessions {
        var metadata: OpaquePointer?
        let sql = "SELECT project_name, started_at, parent_session_id, COALESCE(image_attachment_count,0) FROM session_metadata WHERE session_id=?1"
        let result = sqlite3_prepare_v2(connection, sql, -1, &metadata, nil)
        guard result == SQLITE_OK else { throw NSError(domain: "Prepare session lookup", code: Int(result)) }
        defer { sqlite3_finalize(metadata) }
        typealias Counts = (models: Int, sessions: Int, projects: Int)
        var callbacks: Counts = (0, 0, 0)
        let visitProject: cr_visit_project?
        if projects {
            visitProject = { context, _ in
                context!.assumingMemoryBound(to: Counts.self).pointee.projects += 1
            }
        } else {
            visitProject = nil
        }
        var complete: Int32 = -1
        let status = cr_read_apple_session_analytics(UnsafeMutableRawPointer(statement), UnsafeMutableRawPointer(metadata), &end, 1,
            PricingContext.highContextInputThreshold, &callbacks, { context, _ in
                context!.assumingMemoryBound(to: Counts.self).pointee.models += 1
            }, visitProject, { context, _ in
                context!.assumingMemoryBound(to: Counts.self).pointee.sessions += 1
            }, &complete)
        if projects {
            let lookups = sqlite3_stmt_status(metadata, SQLITE_STMTSTATUS_RUN, 0)
            print(status, complete, callbacks.models, callbacks.sessions, callbacks.projects, lookups)
        } else {
            print(status, complete, callbacks.models, callbacks.sessions)
        }
        return
    }
    if projects {
        var metadata: OpaquePointer?
        let result = sqlite3_prepare_v2(connection, "SELECT project_name FROM session_metadata WHERE session_id=?1", -1, &metadata, nil)
        guard result == SQLITE_OK else { throw NSError(domain: "Prepare project lookup", code: Int(result)) }
        defer { sqlite3_finalize(metadata) }
        var callbacks = (models: 0, projects: 0)
        let status = cr_read_apple_project_analytics(UnsafeMutableRawPointer(statement), UnsafeMutableRawPointer(metadata), &end, 1,
            PricingContext.highContextInputThreshold, &callbacks, { context, _ in
                context!.assumingMemoryBound(to: (Int, Int).self).pointee.0 += 1
            }, { context, _ in
                context!.assumingMemoryBound(to: (Int, Int).self).pointee.1 += 1
            })
        print(status, callbacks.models, callbacks.projects)
        return
    }
    #endif
    do {
        var callbacks = 0
        let status = cr_read_apple_analytics(UnsafeMutableRawPointer(statement), &end, 1,
                                            PricingContext.highContextInputThreshold, &callbacks) { context, _ in
            context!.assumingMemoryBound(to: Int.self).pointee += 1
        }
        print(status, callbacks)
    }
}
#endif

private func usage(_ value: TokenUsage) -> [Int64?] {
    [value.inputTokens, value.cachedInputTokens, value.outputTokens, value.cacheWriteInputTokens]
}
private func models(_ rows: [ModelUsageSummary]) -> [[String: Any]] {
    rows.map { ["model": $0.modelID as Any, "usage": usage($0.usage), "high": usage($0.highContextUsage),
                "unknown": $0.hasUnknownPricingContext] }
}
private func buckets(_ rows: [UsageBucket]) -> [[String: Any]] {
    rows.map { ["from": String($0.start.timeIntervalSince1970.bitPattern), "until": String($0.end.timeIntervalSince1970.bitPattern),
                "models": models($0.models)] }
}
private func run() async throws {
    let args = CommandLine.arguments
    let source = URL(fileURLWithPath: args[1])
    #if CODERIM_RUST_ACCOUNTING
    if ["probe", "bucket-limit", "interrupt", "projects", "projects-interrupted", "sessions", "sessions-interrupted", "combined"].contains(args[2]) {
        try probe(source.path, interrupted: args[2] == "interrupt" || args[2].hasSuffix("-interrupted"),
                  projects: args[2].hasPrefix("projects") || args[2] == "combined",
                  sessions: args[2].hasPrefix("sessions") || args[2] == "combined",
                  bucketLimit: args[2] == "bucket-limit")
        return
    }
    #endif
    let db = try SQLiteDatabase(url: source)
    if args[2] == "init" { return }
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: args[4])!
    let end = Date(timeIntervalSince1970: Double(args[3])!)
    let range = AnalyticsRange(rawValue: args[5])!
    if args[2] == "bench" {
        let loops = Int(args[6])!
        let clock = DispatchTime.now().uptimeNanoseconds
        var sum: Int64 = 0
        for _ in 0..<loops {
            let snapshot = try await db.analyticsSnapshot(range: range, through: end, calendar: calendar)
            sum &+= snapshot.usage.totalTokens
        }
        print(sum, (DispatchTime.now().uptimeNanoseconds - clock) / UInt64(loops))
        return
    }
    let s = try await db.analyticsSnapshot(range: range, through: end, calendar: calendar)
    let results: [String: Any] = [
        "usage": usage(s.usage), "quality": s.quality.rawValue, "models": models(s.models), "buckets": buckets(s.buckets),
        "projects": s.projects.map { ["id": $0.id, "name": $0.name, "usage": usage($0.usage), "models": models($0.models),
                                      "count": $0.sessionCount] as [String: Any] },
        "sessions": s.sessions.map { ["id": $0.id, "usage": usage($0.usage), "models": models($0.models),
            "project": $0.projectID as Any, "projectName": $0.projectName as Any,
            "started": $0.startedAt.map { String($0.timeIntervalSince1970.bitPattern) } as Any,
            "last": String($0.lastActivityAt.timeIntervalSince1970.bitPattern),
            "parent": $0.parentSessionID as Any, "children": $0.directSubagentCount, "images": $0.imageAttachmentCount] as [String: Any] }]
    FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: results, options: [.sortedKeys]))
}
do { try await run() } catch { print("error", error.localizedDescription) }
