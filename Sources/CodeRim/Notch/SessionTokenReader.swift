import CSQLite
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// Reuse imported, deduplicated usage rather than summing cumulative transcript counters.
enum SessionTokenReader {
    static func totals(for sessions: [AgentSession], provider: UsageProvider,
                       databaseURL: URL) -> [String: Int64] {
        #if CODERIM_RUST_ACCOUNTING
        return nativeTotals(for: sessions, provider: provider, databaseURL: databaseURL)
        #else
        let roots = ActivitySummary(sessions: sessions)?.displayRows.filter { $0.depth == 0 } ?? []
        let identities: [(row: String, stored: String)] = roots.compactMap { row in
            let session = row.session
            guard !session.isRemote else { return nil }
            let raw = provider == .codex ? session.codexThreadID : session.usageSessionID
            guard let raw, !raw.isEmpty, raw.utf8.count <= 256 else { return nil }
            let material = provider == .codex ? raw : "claude-session|\(raw)"
            return (session.id, UsageStorageIdentity.digest(material))
        }
        guard !identities.isEmpty, let db = openAccountingReader(databaseURL) else { return [:] }
        defer { sqlite3_close(db) }
        sqlite3_busy_timeout(db, 100)
        let ids = Array(Set(identities.map(\.stored))).sorted()
        var measured: [String: Int64] = [:]
        for start in stride(from: 0, to: ids.count, by: 128) {
            let chunk = Array(ids[start..<min(start + 128, ids.count)])
            let marks = Array(repeating: "(?)", count: chunk.count).joined(separator: ",")
            let rows = SQLiteStore.rows(in: db, sql: """
                WITH RECURSIVE family(root_id, session_id) AS (
                    SELECT column1, column1 FROM (VALUES \(marks))
                    WHERE NOT EXISTS (
                        SELECT 1 FROM session_metadata m WHERE m.session_id = column1
                          AND m.parent_session_id IS NOT NULL AND m.parent_session_id != ''
                    )
                    UNION
                    SELECT f.root_id, m.session_id FROM family f
                    JOIN session_metadata m ON m.parent_session_id = f.session_id
                )
                SELECT f.root_id, SUM(e.input_tokens), SUM(e.output_tokens)
                FROM family f JOIN usage_events e ON e.session_id = f.session_id
                GROUP BY f.root_id
                """, columns: 3, bindings: chunk)
            for row in rows {
                guard let input = Int64(row[1]), let output = Int64(row[2]), input >= 0, output >= 0 else { continue }
                let sum = input.addingReportingOverflow(output)
                guard !sum.overflow else { continue }
                measured[row[0]] = sum.partialValue
            }
        }
        return Dictionary(identities.compactMap { identity in
            measured[identity.stored].map { (identity.row, $0) }
        }, uniquingKeysWith: { first, _ in first })
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func nativeTotals(for sessions: [AgentSession], provider: UsageProvider,
                                     databaseURL: URL) -> [String: Int64] {
        guard !sessions.isEmpty else { return [:] }
        var rows: [String] = []
        var lengths: [UInt16] = []
        var bytes: [UInt8] = []
        func appendRoot(_ session: AgentSession) {
            guard !session.isRemote else { return }
            let raw = provider == .codex ? session.codexThreadID : session.usageSessionID
            guard let raw else { return }
            let size = raw.utf8.count
            guard (1...256).contains(size) else { return }
            rows.append(session.id)
            lengths.append(UInt16(size))
            bytes.append(contentsOf: raw.utf8)
        }
        if sessions.allSatisfy({ $0.parentThread == nil || $0.parentThread?.id == $0.codexThreadID }) {
            // All nodes are roots. The presentation's ordering cannot change a sum.
            // Keep the first row even if a later duplicate would qualify for a total.
            if sessions.count == 1 { appendRoot(sessions[0]) }
            else {
                var seen = Set<String>()
                for session in sessions where seen.insert(session.id).inserted { appendRoot(session) }
            }
        } else if let summary = ActivitySummary(sessions: sessions) {
            for row in summary.displayRows where row.depth == 0 { appendRoot(row.session) }
        }
        guard !rows.isEmpty else { return [:] }
        var totals = [Int64](repeating: -1, count: rows.count)
        let status = withUnsafePointer(to: databaseURL) { url in
            cr_read_session_family_totals(bytes, bytes.count, lengths, lengths.count,
                                          provider == .claude ? 1 : 0, UnsafeMutableRawPointer(mutating: url), {
                guard let raw = $0, let db = SessionTokenReader.openAccountingReader(raw.assumingMemoryBound(to: URL.self).pointee)
                else { return nil }
                sqlite3_busy_timeout(db, 100)
                return UnsafeMutableRawPointer(db)
            }, &totals)
        }
        guard status == 1 else { return [:] }
        var result: [String: Int64] = [:]
        for (row, value) in zip(rows, totals) where value >= 0 { result[row] = value }
        return result
    }
    #endif

    private static func openAccountingReader(_ url: URL) -> OpaquePointer? {
        // A restored WAL database can be missing its -wal and -shm. Normal
        // SQLite locking can recreate them and see later commits from the collector.
        var handle: OpaquePointer?
        guard sqlite3_open_v2(url.path, &handle, SQLITE_OPEN_READWRITE, nil) == SQLITE_OK,
              let handle, coderim_disable_usage_reader_close_checkpoint(handle) == SQLITE_OK,
              sqlite3_exec(handle, "PRAGMA query_only = ON", nil, nil, nil) == SQLITE_OK else {
            sqlite3_close(handle)
            return nil
        }
        return handle
    }

    static func text(_ total: Int64?, enabled: Bool) -> String? {
        guard enabled, let total, total >= 0 else { return nil }
        return TokenFormatter().string(from: total, style: .compact) + " tokens"
    }
}
