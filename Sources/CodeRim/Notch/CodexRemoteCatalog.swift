import Foundation
import CSQLite
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// Desktop catalog entries identify remote tasks, not their runtime state.
/// Show a bounded recent list with an explicit unknown status until a live
/// remote collector can supply authoritative turn boundaries.
enum CodexRemoteCatalog {
    static func sessions(in url: URL, profile: CodexProfile = .default(),
                         now: Date = Date()) -> [AgentSession] {
        // The desktop catalog belongs to the default desktop profile. Alternate
        // profile databases can be copies and must not duplicate its remote rows.
        guard profile.slug == nil, let db = SQLiteStore.open(url) else { return [] }
        defer { sqlite3_close(db) }
        #if CODERIM_RUST_ACCOUNTING
        var output = Output(profileID: profile.id)
        let lower = String(now.addingTimeInterval(-6 * 3600).timeIntervalSince1970)
        let upper = String(now.timeIntervalSince1970)
        withUnsafeMutablePointer(to: &output) { context in
            cr_read_remote_session_catalog(UnsafeMutableRawPointer(db), lower, upper, context) { context, row in
                guard let context, let timestamp = Double(String(cString: row.timestamp)), timestamp.isFinite else { return }
                let result = context.assumingMemoryBound(to: Output.self)
                let host = String(cString: row.host), thread = String(cString: row.thread)
                let title = CodexRemoteCatalog.string(row.title), project = CodexRemoteCatalog.string(row.project)
                let names = row.formatted != 0
                    ? (title.isEmpty ? "Task \(thread.prefix(8))" : title, project)
                    : CodexRemoteCatalog.displayNames(thread: thread, title: title, cwd: project)
                result.pointee.sessions.append(CodexRemoteCatalog.session(profileID: result.pointee.profileID, host: host,
                    thread: thread, timestamp: timestamp, title: names.0, project: names.1))
            }
        }
        return output.sessions
        #else
        let rows = SQLiteStore.rows(in: db, sql: """
            SELECT c.host_id, c.thread_id, substr(c.display_title, 1, 161),
                   substr(c.cwd, 1, 4097), c.source_updated_at
            FROM local_thread_catalog c
            JOIN local_thread_catalog_hosts h ON h.host_id = c.host_id
            WHERE h.host_kind IN ('remote-control', 'ssh', 'wsl')
              AND c.missing_candidate = 0
              AND c.source_kind != 'subagent'
              AND c.source_updated_at >= CAST(? AS REAL)
              AND c.source_updated_at <= CAST(? AS REAL)
            ORDER BY c.source_updated_at DESC, c.host_id, c.thread_id
            LIMIT 6
            """, columns: 5, bindings: [String(now.addingTimeInterval(-6 * 3600).timeIntervalSince1970),
                                       String(now.timeIntervalSince1970)])
        return rows.compactMap { row in
            let host = row[0], thread = row[1]
            guard !host.isEmpty, host != "local", UUID(uuidString: thread) != nil,
                  let timestamp = Double(row[4]), timestamp.isFinite else { return nil }
            let (title, project) = displayNames(thread: thread, title: row[2], cwd: row[3])
            return session(profileID: profile.id, host: host, thread: thread, timestamp: timestamp,
                           title: title, project: project)
        }
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private struct Output {
        let profileID: String
        var sessions: [AgentSession] = []
    }

    private static func string(_ value: CRRemoteCatalogText) -> String {
        String(decoding: UnsafeBufferPointer(start: value.bytes, count: value.count), as: UTF8.self)
    }
    #endif

    private static func session(profileID: String, host: String, thread: String, timestamp: Double,
                                title: String, project: String) -> AgentSession {
        AgentSession(id: "\(profileID).remote.\(host).\(thread)", name: project,
                     detail: title, state: .unavailable, waitingFor: nil,
                     since: Date(timeIntervalSince1970: timestamp), codexThreadID: thread,
                     remoteHostID: host)
    }

    private static func displayNames(thread: String, title: String, cwd: String) -> (String, String) {
        let title = label(title) ?? "Task \(thread.prefix(8))"
        // Windows paths are not POSIX file URLs on this Mac.
        let folder = cwd.replacingOccurrences(of: "\\", with: "/")
            .split(separator: "/").last.map(String.init)
        let project = folder.flatMap(label).flatMap { CodexStore.Thread.isGeneric($0) ? nil : $0 }
            ?? "Remote task"
        return (title, CodexStore.Thread.isProjectlessWorkspace(cwd) ? "" : project)
    }

    private static func label(_ value: String) -> String? {
        let value = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty, value.count <= 160,
              !value.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) })
        else { return nil }
        return value
    }
}
